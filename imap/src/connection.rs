//! One signed-in IMAP connection and the commands the client sends on it.
//! It runs over any stream, so a test drives it through an in-memory pipe.
//!
//! Commands go out through async-imap's `run_command` and their answers
//! come back through the readers in `parse`: async-imap's own command
//! methods drop the parts of an answer this client needs, such as
//! VANISHED during SELECT, COPYUID after MOVE and APPENDUID after APPEND.

use std::fmt;
use std::time::Duration;

use async_imap::extensions::idle::IdleResponse;
use async_imap::imap_proto::{Outcome, RequestId, Response, ResponseCode, Status};
use async_imap::{Authenticator, Client, Session};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::time::Instant;

use mailrs_domain::EpochMillis;

use crate::guard::{Guarded, IDLE_BYTES};
use crate::parse::{
    AppendUidReader, CapabilityReader, CopyUidReader, FlagsReader, HeadersReader, ListReader,
    MAX_ANSWERS, QuotaReader, Reads, SearchReader, SectionReader, SectionsReader, SelectReader,
    StructureReader, SubscribedReader, internal_date_text,
};
use crate::refusal::{Doing, Refusal, clipped, from_async_imap, from_io, refusal};
use crate::types::{check_label, label_text};
use crate::{
    AppendUid, BodyStructure, Capabilities, CopyUid, Fetched, FlagsOf, HEADER_FIELDS, ImapError,
    Listed, Login, QuotaUse, Selected, Since, UidSet, Woke,
};

/// What a connection runs over: TLS in the app, a pipe in tests.
pub(crate) trait Stream:
    AsyncRead + AsyncWrite + Unpin + fmt::Debug + Send + 'static
{
}

impl<T: AsyncRead + AsyncWrite + Unpin + fmt::Debug + Send + 'static> Stream for T {}

/// The tag of the commands sent before async-imap takes over the stream.
/// async-imap numbers its own `A0001` and up, so the two never meet.
/// The most a set of UIDs may print to in one command (RFC 7162 section 4).
const COMMAND_WORD: usize = 8000;

const RAW_TAG: &str = "PM0";

pub(crate) struct Conn<S: Stream> {
    session: Session<Guarded<S>>,
    pub(crate) capabilities: Capabilities,
    /// The mailbox the server has selected on this connection.
    selected: Option<String>,
    /// The UIDVALIDITY the last SELECT reported, which holds for as long as
    /// `selected` names that mailbox: a server may not change it while the
    /// mailbox stays selected (RFC 3501 section 2.3.1.1).
    uidvalidity: u32,
    /// Whether the selected mailbox keeps mod-sequences. Dovecot refuses
    /// `FETCH MODSEQ` on a mailbox SELECT reported as `NOMODSEQ`.
    modseqs: bool,
    /// When a command last went out, to tell a connection a router may
    /// have dropped in silence.
    last_used: Instant,
    /// True from the pool handing the connection back until a SELECT or
    /// a NOOP. IMAP lets a server report new mail to a connection when
    /// it chooses (RFC 3501 section 5.2), and Dovecot does so only at the
    /// end of a command on the selected mailbox. A connection that kept a
    /// mailbox selected while it sat in the pool may not see mail that
    /// another connection's later SELECT counted, so its next command on
    /// that mailbox NOOPs first.
    handed_back: bool,
}

/// SASL PLAIN (RFC 4616): no authorization identity, then the user and
/// password. It carries UTF-8, which LOGIN's quoted strings do not.
struct Plain<'a>(&'a Login);

impl Authenticator for Plain<'_> {
    type Response = String;

    fn process(&mut self, _challenge: &[u8]) -> String {
        format!("\0{}\0{}", self.0.user, self.0.password)
    }
}

/// SASL OAUTHBEARER (RFC 7628). A rejected exchange ends with one control byte.
struct Bearer<'a> {
    login: &'a Login,
    sent: bool,
}

impl Authenticator for Bearer<'_> {
    type Response = String;

    fn process(&mut self, _challenge: &[u8]) -> String {
        if self.sent {
            return "\x01".into();
        }
        self.sent = true;
        self.login.bearer_response()
    }
}

/// SASL XOAUTH2, which Google and Microsoft offer beside OAUTHBEARER. A
/// rejected exchange sends a JSON challenge, answered with an empty line.
struct XOAuth2<'a> {
    login: &'a Login,
    sent: bool,
}

impl Authenticator for XOAuth2<'_> {
    type Response = String;

    fn process(&mut self, _challenge: &[u8]) -> String {
        if self.sent {
            return String::new();
        }
        self.sent = true;
        self.login.xoauth2_response()
    }
}

impl<S: Stream> Conn<S> {
    /// Signs in on `stream`. `greeted` says the greeting was read already,
    /// as it is when STARTTLS ran before TLS. Reads the capabilities again
    /// after login, and turns QRESYNC on where the server offers it.
    pub(crate) async fn login(
        stream: S,
        greeted: bool,
        login: &Login,
    ) -> Result<Conn<S>, ImapError> {
        // A server can repeat the LOGIN or AUTHENTICATE line it was sent in
        // its refusal, and the error goes to the log and the dialog.
        Self::sign_in(stream, greeted, login)
            .await
            .map_err(|err| err.hidden(login))
    }

    async fn sign_in(stream: S, greeted: bool, login: &Login) -> Result<Conn<S>, ImapError> {
        let mut client = Client::new(Guarded::new(stream));
        let mut before = CapabilityReader::default();
        if !greeted {
            let greeting = client
                .read_response()
                .await
                .map_err(from_io)?
                .ok_or_else(closed)?;
            match greeting.parsed() {
                Response::Data {
                    status: Status::Ok, ..
                } => before.read(greeting.parsed()),
                Response::Data {
                    status: Status::Bye,
                    outcome,
                } => {
                    return Err(refusal(
                        Doing::Greeting,
                        Refusal::Bye,
                        false,
                        outcome.information.as_deref().unwrap_or_default(),
                    ));
                }
                other => {
                    return Err(ImapError::Protocol(clipped(format!(
                        "the greeting is not one this client accepts: {other:?}"
                    ))));
                }
            }
        }
        if before.atoms.is_empty() {
            raw_capability(&mut client, &mut before).await?;
        }
        let has = |atom: &str| before.atoms.iter().any(|a| a == atom);
        // XOAUTH2 first: Gmail took it with a token from Online Accounts.
        let session = if login.oauth && has("AUTH=XOAUTH2") {
            client
                .authenticate("XOAUTH2", XOAuth2 { login, sent: false })
                .await
                .map_err(|(err, _)| from_async_imap(err, Doing::Login))?
        } else if login.oauth {
            if !has("AUTH=OAUTHBEARER") {
                return Err(ImapError::Protocol(
                    "the server offers neither XOAUTH2 nor OAUTHBEARER".into(),
                ));
            }
            client
                .authenticate("OAUTHBEARER", Bearer { login, sent: false })
                .await
                .map_err(|(err, _)| from_async_imap(err, Doing::Login))?
        } else if has("AUTH=PLAIN") {
            client
                .authenticate("PLAIN", Plain(login))
                .await
                .map_err(|(err, _)| from_async_imap(err, Doing::Login))?
        } else if has("LOGINDISABLED") {
            return Err(ImapError::Protocol(
                "the server takes neither LOGIN nor AUTHENTICATE PLAIN".into(),
            ));
        } else {
            client
                .login(&login.user, &login.password)
                .await
                .map_err(|(err, _)| from_async_imap(err, Doing::Login))?
        };
        let mut conn = Conn {
            session,
            capabilities: Capabilities::default(),
            selected: None,
            uidvalidity: 0,
            modseqs: false,
            last_used: Instant::now(),
            handed_back: false,
        };
        let mut after = CapabilityReader::default();
        conn.exec("CAPABILITY", Doing::Other, &mut after).await?;
        let mut capabilities = Capabilities::from_atoms(after.atoms.iter().map(String::as_str));
        if capabilities.qresync {
            // RFC 7162 section 3.2.3: QRESYNC does nothing until enabled.
            capabilities.qresync = match conn.exec("ENABLE QRESYNC", Doing::Other, &mut ()).await {
                Ok(()) => true,
                Err(err) if err.drops_connection() => return Err(err),
                Err(_) => false,
            };
        }
        conn.capabilities = capabilities;
        Ok(conn)
    }

    /// How long since a command last went out on this connection.
    pub(crate) fn unused_for(&self) -> Duration {
        self.last_used.elapsed()
    }

    /// The pool took the connection back; its view of the selected mailbox
    /// may fall behind until a SELECT or a NOOP.
    pub(crate) fn handed_back(&mut self) {
        self.handed_back = true;
    }

    pub(crate) async fn noop(&mut self) -> Result<(), ImapError> {
        self.exec("NOOP", Doing::Other, &mut ()).await?;
        self.handed_back = false;
        Ok(())
    }

    /// Every mailbox on the server, each marked with whether the person
    /// subscribes to it, from an LSUB after the LIST.
    ///
    /// LIST-EXTENDED's `RETURN (SUBSCRIBED)` would say so in one command,
    /// but a server may answer it with extended data after the name, such
    /// as `INBOX ("CHILDINFO" ("SUBSCRIBED"))`, which imap-proto cannot
    /// read, and the whole listing fails. LSUB answers in RFC 3501's shape
    /// everywhere. A server that refuses LSUB has every mailbox counted as
    /// subscribed, so nothing goes missing from the sidebar.
    pub(crate) async fn list(&mut self) -> Result<Vec<Listed>, ImapError> {
        let mut reader = ListReader::default();
        let mut listed = false;
        // RETURN needs LIST-EXTENDED (RFC 5258) as well as SPECIAL-USE; a
        // server that lists only SPECIAL-USE answers it with BAD. If one
        // refuses it anyway, ask plainly: the sync reads roles from names.
        if self.capabilities.special_use && self.capabilities.list_extended {
            match self
                .exec(
                    "LIST \"\" \"*\" RETURN (SPECIAL-USE)",
                    Doing::Other,
                    &mut reader,
                )
                .await
            {
                Ok(()) => listed = true,
                Err(ImapError::Protocol(err)) => {
                    tracing::warn!(%err, "LIST RETURN (SPECIAL-USE) failed; asking with a plain LIST");
                    reader = ListReader::default();
                }
                Err(err) => return Err(err),
            }
        }
        if !listed {
            self.exec("LIST \"\" \"*\"", Doing::Other, &mut reader)
                .await?;
        }
        let mut subscribed = SubscribedReader::default();
        let known = match self
            .exec("LSUB \"\" \"*\"", Doing::Other, &mut subscribed)
            .await
        {
            Ok(()) => Some(subscribed.names),
            Err(err) if err.drops_connection() => return Err(err),
            Err(err) => {
                tracing::debug!(%err, "LSUB refused; every mailbox counts as subscribed");
                None
            }
        };
        Ok(reader
            .listed
            .into_iter()
            .map(|l| {
                let on = known.as_ref().is_none_or(|names| names.contains(&l.name));
                l.subscribed(on)
            })
            .collect())
    }

    pub(crate) async fn subscribe(&mut self, mailbox: &str) -> Result<(), ImapError> {
        let command = format!("SUBSCRIBE {}", quoted(mailbox)?);
        self.exec(&command, Doing::Other, &mut ()).await
    }

    pub(crate) async fn unsubscribe(&mut self, mailbox: &str) -> Result<(), ImapError> {
        let command = format!("UNSUBSCRIBE {}", quoted(mailbox)?);
        self.exec(&command, Doing::Other, &mut ()).await
    }

    pub(crate) async fn unread(&mut self, mailbox: &str) -> Result<u32, ImapError> {
        let command = format!("STATUS {} (UNSEEN)", quoted(mailbox)?);
        // Dovecot answers a STATUS of the selected mailbox from this
        // connection's view, which the NOOP brings up to date.
        if self.selected.as_deref() == Some(mailbox) && self.handed_back {
            self.noop().await?;
        }
        let mut reader = crate::parse::UnreadReader {
            mailbox,
            unread: None,
        };
        self.exec(&command, Doing::Other, &mut reader).await?;
        reader
            .unread
            .ok_or_else(|| ImapError::Protocol("STATUS omitted UNSEEN".into()))
    }

    /// The quota roots `mailbox` falls under, each resource with its use
    /// and limit.
    pub(crate) async fn quota_root(&mut self, mailbox: &str) -> Result<Vec<QuotaUse>, ImapError> {
        let command = format!("GETQUOTAROOT {}", quoted(mailbox)?);
        let mut reader = QuotaReader::default();
        self.exec(&command, Doing::Other, &mut reader).await?;
        Ok(reader.uses)
    }

    /// Selects `mailbox`. With QRESYNC on and a `since` to start from, the
    /// answer carries what changed; otherwise `since` goes unused.
    pub(crate) async fn select(
        &mut self,
        mailbox: &str,
        since: Option<&Since>,
    ) -> Result<Selected, ImapError> {
        let name = quoted(mailbox)?;
        // RFC 7162 wants a MODSEQ of at least 1 here.
        let since = since.filter(|s| self.capabilities.qresync && s.modseq > 0);
        let command = match since {
            Some(since) => {
                let known = since
                    .known
                    .as_ref()
                    .filter(|k| !k.is_empty())
                    .map(|k| format!(" {k}"))
                    .unwrap_or_default();
                format!(
                    "SELECT {name} (QRESYNC ({} {}{known}))",
                    since.uidvalidity, since.modseq
                )
            }
            None if self.capabilities.condstore => format!("SELECT {name} (CONDSTORE)"),
            None => format!("SELECT {name}"),
        };
        // A failed SELECT leaves no mailbox selected (RFC 3501 section 6.3.1).
        self.selected = None;
        let mut reader = SelectReader::new(since.and_then(|s| s.known.as_ref()));
        self.exec(&command, Doing::Mailbox(mailbox), &mut reader)
            .await?;
        let selected = Selected {
            qresync: since.is_some(),
            ..reader.finish()?
        };
        self.selected = Some(mailbox.to_string());
        self.uidvalidity = selected.uidvalidity;
        self.modseqs = selected.highestmodseq.is_some();
        self.handed_back = false;
        Ok(selected)
    }

    /// The UIDVALIDITY of `mailbox`, and the SELECT's answer when this
    /// connection had to select it to know. A mailbox already selected
    /// here costs no round trip: opening a thread checks it once for each
    /// message, and on a slow server each SELECT took as long as the
    /// fetch it guarded.
    pub(crate) async fn uidvalidity(
        &mut self,
        mailbox: &str,
    ) -> Result<(u32, Option<Selected>), ImapError> {
        if self.selected.as_deref() == Some(mailbox) {
            return Ok((self.uidvalidity, None));
        }
        let selected = self.select(mailbox, None).await?;
        Ok((selected.uidvalidity, Some(selected)))
    }

    pub(crate) async fn ensure_selected(&mut self, mailbox: &str) -> Result<(), ImapError> {
        if self.selected.as_deref() != Some(mailbox) {
            self.select(mailbox, None).await?;
        } else if self.handed_back {
            // The SELECT that would have brought the view up to date is
            // skipped, so a NOOP does it: the server reports what arrived
            // before answering, and the command after, a read or a write,
            // sees it. A STATUS brings no view up to date (`unread`).
            self.noop().await?;
        }
        Ok(())
    }

    pub(crate) async fn flags(
        &mut self,
        mailbox: &str,
        uids: &UidSet,
        changed_since: Option<u64>,
    ) -> Result<Vec<FlagsOf>, ImapError> {
        self.flags_fetch(mailbox, uids, changed_since, false).await
    }

    /// [`Conn::flags`] with Gmail's ids and labels added to each item.
    pub(crate) async fn gmail_flags(
        &mut self,
        mailbox: &str,
        uids: &UidSet,
        changed_since: Option<u64>,
    ) -> Result<Vec<FlagsOf>, ImapError> {
        if !self.capabilities.gmail {
            return Err(ImapError::Unsupported("X-GM-EXT-1"));
        }
        self.flags_fetch(mailbox, uids, changed_since, true).await
    }

    async fn flags_fetch(
        &mut self,
        mailbox: &str,
        uids: &UidSet,
        changed_since: Option<u64>,
        gmail: bool,
    ) -> Result<Vec<FlagsOf>, ImapError> {
        if changed_since.is_some() && !self.capabilities.condstore {
            return Err(ImapError::Unsupported("CONDSTORE"));
        }
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        self.ensure_selected(mailbox).await?;
        let modseq = match self.capabilities.condstore && self.modseqs {
            true => " MODSEQ",
            false => "",
        };
        let gmail = match gmail {
            true => " X-GM-MSGID X-GM-THRID X-GM-LABELS",
            false => "",
        };
        let modifier = changed_since
            .map(|m| format!(" (CHANGEDSINCE {m})"))
            .unwrap_or_default();
        // A set of many runs is one word in the command, and servers take
        // 8,000 bytes of it at most (Courier ends the connection past that).
        let mut flags = Vec::new();
        for part in uids.split(COMMAND_WORD) {
            let mut reader = FlagsReader::new(&part);
            self.exec(
                &format!("UID FETCH {part} (UID FLAGS{modseq}{gmail}){modifier}"),
                Doing::Mailbox(mailbox),
                &mut reader,
            )
            .await?;
            flags.extend(reader.finish());
        }
        Ok(flags)
    }

    pub(crate) async fn search(
        &mut self,
        mailbox: &str,
        keys: &str,
    ) -> Result<Vec<u32>, ImapError> {
        let (head, literals) = search_command(keys)?;
        self.ensure_selected(mailbox).await?;
        let literals: Vec<(&[u8], String)> = literals
            .iter()
            .map(|(bytes, after)| (bytes.as_slice(), after.clone()))
            .collect();
        let mut reader = SearchReader::default();
        match self
            .exec_with_literals(&head, &literals, Doing::Mailbox(mailbox), &mut reader)
            .await
        {
            // Proton Bridge answers a search of an empty mailbox this way.
            // Only this text counts: any other NO is a refusal, and a wrong
            // empty answer makes the store drop mail the server still has.
            Err(ImapError::Refused(text))
                if text.to_ascii_lowercase().contains("no such message") =>
            {
                Ok(Vec::new())
            }
            other => other.map(|()| reader.finish()),
        }
    }

    pub(crate) async fn headers(
        &mut self,
        mailbox: &str,
        uids: &UidSet,
    ) -> Result<Vec<Fetched>, ImapError> {
        self.header_fetch(mailbox, uids, false).await
    }

    /// [`Conn::headers`] with Gmail's ids and labels added to each item.
    pub(crate) async fn gmail_headers(
        &mut self,
        mailbox: &str,
        uids: &UidSet,
    ) -> Result<Vec<Fetched>, ImapError> {
        self.header_fetch(mailbox, uids, true).await
    }

    async fn header_fetch(
        &mut self,
        mailbox: &str,
        uids: &UidSet,
        gmail: bool,
    ) -> Result<Vec<Fetched>, ImapError> {
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        self.ensure_selected(mailbox).await?;
        let modseq = match self.capabilities.condstore && self.modseqs {
            true => " MODSEQ",
            false => "",
        };
        let gmail = match gmail {
            true => " X-GM-MSGID X-GM-THRID X-GM-LABELS",
            false => "",
        };
        let command = format!(
            "UID FETCH {uids} (UID FLAGS INTERNALDATE RFC822.SIZE{modseq}{gmail} BODY.PEEK[HEADER.FIELDS ({HEADER_FIELDS})])"
        );
        let mut reader = HeadersReader::new(uids);
        self.exec(&command, Doing::Mailbox(mailbox), &mut reader)
            .await?;
        Ok(reader.finish())
    }

    /// `BODY.PEEK[<section>]` of one message: `""` for the whole message,
    /// `"HEADER"`, or a part path such as `"1.2"`. `None` when the
    /// mailbox holds no message with that UID.
    pub(crate) async fn body(
        &mut self,
        mailbox: &str,
        uid: u32,
        section: &str,
    ) -> Result<Option<Vec<u8>>, ImapError> {
        if !section
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.')
        {
            return Err(ImapError::Invalid(format!(
                "{section:?} is not a section this client fetches"
            )));
        }
        self.ensure_selected(mailbox).await?;
        let mut reader = SectionReader::new(uid);
        self.exec(
            &format!("UID FETCH {uid} (UID BODY.PEEK[{section}])"),
            Doing::Mailbox(mailbox),
            &mut reader,
        )
        .await?;
        Ok(reader.bytes)
    }

    /// Several whole messages of `mailbox` in one `UID FETCH`, each beside
    /// its UID. A message the mailbox no longer holds is left out. One
    /// command for a thread's messages costs one round trip where a
    /// command each cost one per message.
    pub(crate) async fn bodies(
        &mut self,
        mailbox: &str,
        uids: &UidSet,
    ) -> Result<Vec<(u32, Vec<u8>)>, ImapError> {
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        self.ensure_selected(mailbox).await?;
        let mut reader = SectionsReader::new(uids);
        self.exec(
            &format!("UID FETCH {uids} (UID BODY.PEEK[])"),
            Doing::Mailbox(mailbox),
            &mut reader,
        )
        .await?;
        Ok(reader.bodies)
    }

    pub(crate) async fn structure(
        &mut self,
        mailbox: &str,
        uid: u32,
    ) -> Result<Option<BodyStructure>, ImapError> {
        self.ensure_selected(mailbox).await?;
        let mut reader = StructureReader::new(uid);
        self.exec(
            &format!("UID FETCH {uid} (UID BODYSTRUCTURE)"),
            Doing::Mailbox(mailbox),
            &mut reader,
        )
        .await?;
        Ok(reader.structure)
    }

    /// Adds or takes away `flags` on `uids`, without the server echoing
    /// every message back.
    pub(crate) async fn store(
        &mut self,
        mailbox: &str,
        uids: &UidSet,
        add: bool,
        flags: &[String],
    ) -> Result<(), ImapError> {
        if uids.is_empty() || flags.is_empty() {
            return Ok(());
        }
        let list = flag_list(flags)?;
        self.ensure_selected(mailbox).await?;
        let sign = match add {
            true => '+',
            false => '-',
        };
        self.exec(
            &format!("UID STORE {uids} {sign}FLAGS.SILENT ({list})"),
            Doing::Mailbox(mailbox),
            &mut (),
        )
        .await
    }

    /// `UID STORE` of Gmail labels. A system label (`\\Inbox`) goes as an
    /// atom, any other quoted in modified UTF-7.
    pub(crate) async fn store_labels(
        &mut self,
        mailbox: &str,
        uids: &UidSet,
        add: bool,
        labels: &[String],
    ) -> Result<(), ImapError> {
        if uids.is_empty() || labels.is_empty() {
            return Ok(());
        }
        for label in labels {
            check_label(label)?;
        }
        if !self.capabilities.gmail {
            return Err(ImapError::Unsupported("X-GM-EXT-1"));
        }
        let list = labels
            .iter()
            .map(|l| label_text(l))
            .collect::<Vec<_>>()
            .join(" ");
        self.ensure_selected(mailbox).await?;
        let sign = match add {
            true => '+',
            false => '-',
        };
        self.exec(
            &format!("UID STORE {uids} {sign}X-GM-LABELS.SILENT ({list})"),
            Doing::Mailbox(mailbox),
            &mut (),
        )
        .await
    }

    pub(crate) async fn move_to(
        &mut self,
        mailbox: &str,
        uids: &UidSet,
        to: &str,
    ) -> Result<Option<CopyUid>, ImapError> {
        if !self.capabilities.moves {
            return Err(ImapError::Unsupported("MOVE"));
        }
        self.transfer("MOVE", mailbox, uids, to).await
    }

    pub(crate) async fn copy_to(
        &mut self,
        mailbox: &str,
        uids: &UidSet,
        to: &str,
    ) -> Result<Option<CopyUid>, ImapError> {
        self.transfer("COPY", mailbox, uids, to).await
    }

    async fn transfer(
        &mut self,
        verb: &str,
        mailbox: &str,
        uids: &UidSet,
        to: &str,
    ) -> Result<Option<CopyUid>, ImapError> {
        if uids.is_empty() {
            return Ok(None);
        }
        let target = quoted(to)?;
        self.ensure_selected(mailbox).await?;
        let mut reader = CopyUidReader::new(uids);
        self.exec(
            &format!("UID {verb} {uids} {target}"),
            Doing::Into(to),
            &mut reader,
        )
        .await?;
        Ok(reader.copy_uid)
    }

    /// Expunges `uids` alone, which only UIDPLUS's `UID EXPUNGE` can do:
    /// a plain EXPUNGE would take every message anyone marked deleted.
    pub(crate) async fn expunge(&mut self, mailbox: &str, uids: &UidSet) -> Result<(), ImapError> {
        if !self.capabilities.uidplus {
            return Err(ImapError::Unsupported("UIDPLUS"));
        }
        if uids.is_empty() {
            return Ok(());
        }
        self.ensure_selected(mailbox).await?;
        self.exec(
            &format!("UID EXPUNGE {uids}"),
            Doing::Mailbox(mailbox),
            &mut (),
        )
        .await
    }

    /// Appends `raw` to `mailbox`. `at` becomes the copy's INTERNALDATE,
    /// so a message carried in from another account keeps the hour it
    /// arrived.
    pub(crate) async fn append(
        &mut self,
        mailbox: &str,
        flags: &[String],
        at: Option<EpochMillis>,
        raw: &[u8],
    ) -> Result<Option<AppendUid>, ImapError> {
        let head = match at {
            Some(at) => format!(
                "APPEND {} ({}) \"{}\" ",
                quoted(mailbox)?,
                flag_list(flags)?,
                internal_date_text(at)
            ),
            None => format!("APPEND {} ({}) ", quoted(mailbox)?, flag_list(flags)?),
        };
        let mut reader = AppendUidReader::default();
        self.exec_with_literals(
            &head,
            &[(raw, String::new())],
            Doing::Into(mailbox),
            &mut reader,
        )
        .await?;
        Ok(reader.append_uid)
    }

    pub(crate) async fn create(&mut self, mailbox: &str) -> Result<(), ImapError> {
        self.exec(
            &format!("CREATE {}", quoted(mailbox)?),
            Doing::Other,
            &mut (),
        )
        .await
    }

    pub(crate) async fn rename(&mut self, from: &str, to: &str) -> Result<(), ImapError> {
        let command = format!("RENAME {} {}", quoted(from)?, quoted(to)?);
        if self.selected.as_deref() == Some(from) {
            self.selected = None;
        }
        self.exec(&command, Doing::Mailbox(from), &mut ()).await
    }

    pub(crate) async fn delete(&mut self, mailbox: &str) -> Result<(), ImapError> {
        let command = format!("DELETE {}", quoted(mailbox)?);
        // Courier refuses to delete the folder this session has open.
        if self.selected.as_deref() == Some(mailbox) {
            self.select("INBOX", None).await?;
        }
        self.exec(&command, Doing::Mailbox(mailbox), &mut ()).await
    }

    /// Waits in IDLE on `mailbox` until the server reports a change or
    /// `limit` passes, then ends IDLE and hands the connection back.
    pub(crate) async fn idle(
        mut self,
        mailbox: &str,
        limit: Duration,
    ) -> Result<(Conn<S>, Woke), ImapError> {
        self.ensure_selected(mailbox).await?;
        self.session.get_mut().expect(IDLE_BYTES, false);
        let Conn {
            session,
            capabilities,
            selected,
            uidvalidity,
            modseqs,
            ..
        } = self;
        let mut handle = session.idle();
        handle
            .init()
            .await
            .map_err(|err| from_async_imap(err, Doing::Other))?;
        let woke = {
            // Dropping the stop source ends the wait at once, and async-imap
            // reports that as `ManualInterrupt`, the answer it also gives when
            // the server closes the connection. Held here, it never drops
            // early, so `ManualInterrupt` can only mean a closed connection.
            let (wait, _stop) = handle.wait_with_timeout(limit);
            // async-imap starts its timeout again on every response, and
            // Dovecot says `* OK Still here` every two minutes, so the
            // limit holds only from out here.
            match tokio::time::timeout(limit, wait).await {
                Err(_) => Woke::TimedOut,
                Ok(answer) => match answer.map_err(|err| from_async_imap(err, Doing::Other))? {
                    IdleResponse::NewData(data) => match data.parsed() {
                        Response::Data {
                            status: Status::Bye,
                            outcome,
                        } => {
                            return Err(ImapError::Network(clipped(
                                outcome
                                    .information
                                    .as_deref()
                                    .unwrap_or_default()
                                    .to_string(),
                            )));
                        }
                        _ => Woke::Changed,
                    },
                    IdleResponse::Timeout => Woke::TimedOut,
                    IdleResponse::ManualInterrupt => return Err(closed()),
                },
            }
        };
        let session = handle
            .done()
            .await
            .map_err(|err| from_async_imap(err, Doing::Other))?;
        // async-imap queues what arrived during IDLE for a reader this
        // client does not have; the adapter syncs the mailbox instead.
        while session.unsolicited_responses.try_recv().is_ok() {}
        Ok((
            Conn {
                session,
                capabilities,
                selected,
                uidvalidity,
                modseqs,
                last_used: Instant::now(),
                // The IDLE connection never goes through the pool, and
                // its view is as fresh as the DONE that ended the IDLE.
                handed_back: false,
            },
            woke,
        ))
    }

    /// Sends `command` and reads its answer to the end, handing every
    /// response to `reader`.
    async fn exec(
        &mut self,
        command: &str,
        doing: Doing<'_>,
        reader: &mut impl Reads,
    ) -> Result<(), ImapError> {
        self.last_used = Instant::now();
        self.session
            .get_mut()
            .expect(reader.bytes(), reader.searches());
        let tag = self
            .session
            .run_command(command)
            .await
            .map_err(|err| from_async_imap(err, doing))?;
        self.finish(&tag, doing, reader).await
    }

    /// Sends `head`, then each literal and the text after it, waiting for
    /// the server's continuation before each literal as RFC 3501 asks.
    async fn exec_with_literals(
        &mut self,
        head: &str,
        literals: &[(&[u8], String)],
        doing: Doing<'_>,
        reader: &mut impl Reads,
    ) -> Result<(), ImapError> {
        let Some((first, _)) = literals.first() else {
            return self.exec(head, doing, reader).await;
        };
        self.last_used = Instant::now();
        self.session
            .get_mut()
            .expect(reader.bytes(), reader.searches());
        let tag = self
            .session
            .run_command(format!("{head}{{{}}}", first.len()))
            .await
            .map_err(|err| from_async_imap(err, doing))?;
        for (i, (literal, after)) in literals.iter().enumerate() {
            self.wait_for_continuation(&tag, doing, reader).await?;
            let next = literals
                .get(i + 1)
                .map(|(l, _)| format!("{{{}}}", l.len()))
                .unwrap_or_default();
            let stream = self.session.get_mut();
            stream.write_all(literal).await.map_err(from_io)?;
            stream.write_all(after.as_bytes()).await.map_err(from_io)?;
            stream.write_all(next.as_bytes()).await.map_err(from_io)?;
            stream.write_all(b"\r\n").await.map_err(from_io)?;
            stream.flush().await.map_err(from_io)?;
        }
        self.finish(&tag, doing, reader).await
    }

    async fn wait_for_continuation(
        &mut self,
        tag: &RequestId,
        doing: Doing<'_>,
        reader: &mut impl Reads,
    ) -> Result<(), ImapError> {
        loop {
            let response = self
                .session
                .read_response()
                .await
                .map_err(from_io)?
                .ok_or_else(closed)?;
            match response.parsed() {
                Response::Continue { .. } => return Ok(()),
                parsed => {
                    if let Some(result) = ended(parsed, tag, doing) {
                        // The server refused before taking the literal.
                        return result.and(Err(ImapError::Protocol(
                            "the server ended the command early".into(),
                        )));
                    }
                    reader.read(parsed);
                    reader.check()?;
                    kept_within_cap(reader)?;
                }
            }
        }
    }

    /// Reads the command's answers to its tagged one.
    async fn finish(
        &mut self,
        tag: &RequestId,
        doing: Doing<'_>,
        reader: &mut impl Reads,
    ) -> Result<(), ImapError> {
        loop {
            let response = self
                .session
                .read_response()
                .await
                .map_err(from_io)?
                .ok_or_else(closed)?;
            let parsed = response.parsed();
            if matches!(parsed, Response::Done { tag: done, .. } if done == tag) {
                reader.read(parsed);
            }
            if let Some(result) = ended(parsed, tag, doing) {
                return result;
            }
            let Some(wanted) = reader.wants(parsed) else {
                reader.read(parsed);
                reader.check()?;
                kept_within_cap(reader)?;
                continue;
            };
            // The literal sits in the buffer async-imap read the answer
            // into, which the answer owns. Taking that buffer instead of
            // copying the literal out keeps one copy of a large body.
            match within(response.borrow_owner(), wanted) {
                Some(span) => {
                    let mut buffer = response.into_owner();
                    drop(buffer.split_to(span.start));
                    buffer.truncate(span.len());
                    reader.keep(Vec::from(buffer));
                }
                None => reader.keep(wanted.to_vec()),
            }
        }
    }
}

/// How `response` ends the command tagged `tag`, or `None` when it does
/// not: the tagged answer, or a BYE that closes the connection under it.
fn ended(
    response: &Response<'_>,
    tag: &RequestId,
    doing: Doing<'_>,
) -> Option<Result<(), ImapError>> {
    let text = |outcome: &Outcome<'_>| {
        outcome
            .information
            .as_deref()
            .unwrap_or_default()
            .to_string()
    };
    match response {
        // A tag has no length limit, so the text is clipped.
        Response::Done { tag: other, .. } if other != tag => {
            Some(Err(ImapError::Protocol(clipped(format!(
                "the server answered {} while {} ran",
                other.0, tag.0
            )))))
        }
        Response::Done {
            tag: done,
            status,
            outcome,
        } if done == tag => Some(match status {
            Status::Ok => Ok(()),
            Status::No => Err(refusal(
                doing,
                Refusal::No,
                matches!(outcome.code, Some(ResponseCode::TryCreate)),
                &text(outcome),
            )),
            _ => Err(refusal(doing, Refusal::Bad, false, &text(outcome))),
        }),
        Response::Data {
            status: Status::Bye,
            outcome,
        } => Some(Err(refusal(doing, Refusal::Bye, false, &text(outcome)))),
        _ => None,
    }
}

/// Asks for CAPABILITY before login, for a server whose greeting lists
/// none. async-imap has no way to ask before login, so the command goes
/// straight onto the stream.
async fn raw_capability<S: Stream>(
    client: &mut Client<Guarded<S>>,
    reader: &mut CapabilityReader,
) -> Result<(), ImapError> {
    let stream = client.get_mut();
    stream
        .write_all(format!("{RAW_TAG} CAPABILITY\r\n").as_bytes())
        .await
        .map_err(from_io)?;
    stream.flush().await.map_err(from_io)?;
    loop {
        let response = client
            .read_response()
            .await
            .map_err(from_io)?
            .ok_or_else(closed)?;
        reader.read(response.parsed());
        if let Response::Done {
            tag,
            status,
            outcome,
        } = response.parsed()
            && tag.0 == RAW_TAG
        {
            return match status {
                Status::Ok => Ok(()),
                _ => Err(ImapError::Protocol(clipped(
                    outcome
                        .information
                        .as_deref()
                        .unwrap_or_default()
                        .to_string(),
                ))),
            };
        }
    }
}

/// Refuses a command whose reader keeps more answers than one command may.
/// Answers the reader drops count for nothing here: a phone that marks
/// thousands of messages read sends news about each to every connection,
/// and the command's byte budget bounds what that costs.
fn kept_within_cap(reader: &impl Reads) -> Result<(), ImapError> {
    match reader.kept() > MAX_ANSWERS {
        true => Err(ImapError::Protocol(format!(
            "the server sent more than {MAX_ANSWERS} answers to one command"
        ))),
        false => Ok(()),
    }
}

/// Where `part` lies inside `whole`, when it is a slice of it.
fn within(whole: &[u8], part: &[u8]) -> Option<std::ops::Range<usize>> {
    let start = part.as_ptr().addr().checked_sub(whole.as_ptr().addr())?;
    let end = start.checked_add(part.len())?;
    (end <= whole.len()).then_some(start..end)
}

fn closed() -> ImapError {
    ImapError::Network("the server closed the connection".into())
}

/// A mailbox name as a quoted string. Names travel in modified UTF-7, so
/// one that is not ASCII did not come from the server or from
/// [`crate::utf7::encode`].
fn quoted(name: &str) -> Result<String, ImapError> {
    if !name.is_ascii() || name.contains(['\r', '\n', '\0']) {
        return Err(ImapError::Invalid(format!(
            "{name:?} is not a mailbox name in modified UTF-7"
        )));
    }
    Ok(format!(
        "\"{}\"",
        name.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}

/// Flags as a space-separated list, each checked to be an IMAP atom with
/// an optional leading backslash.
fn flag_list(flags: &[String]) -> Result<String, ImapError> {
    for flag in flags {
        let atom = flag.strip_prefix('\\').unwrap_or(flag);
        let bad = |c: char| !c.is_ascii_graphic() || "(){%*\"\\]".contains(c);
        if atom.is_empty() || atom.chars().any(bad) {
            return Err(ImapError::Invalid(format!("{flag:?} is not a flag")));
        }
    }
    Ok(flags.join(" "))
}

/// A command's text before its first literal, and each literal with the
/// text after it.
pub(crate) type SearchParts = (String, Vec<(Vec<u8>, String)>);

/// `UID SEARCH keys`, split for sending: IMAP's quoted strings carry
/// 7-bit text without line breaks, so each quoted string holding more
/// than ASCII, or a CR or LF, goes as a literal, and the search names
/// UTF-8 as its charset. A line break outside quotes would end the command
/// and start another, and no IMAP string carries NUL, so either fails.
/// Returns the text before the first literal and each literal with the
/// text after it.
pub(crate) fn search_command(keys: &str) -> Result<SearchParts, ImapError> {
    if keys.contains('\0') {
        return Err(ImapError::Invalid("a search holds a NUL".into()));
    }
    let mut head = String::new();
    let mut literals: Vec<(Vec<u8>, String)> = Vec::new();
    let mut chars = keys.chars().peekable();
    let push = |text: &str, head: &mut String, literals: &mut Vec<(Vec<u8>, String)>| match literals
        .last_mut()
    {
        Some((_, after)) => after.push_str(text),
        None => head.push_str(text),
    };
    while let Some(c) = chars.next() {
        if matches!(c, '\r' | '\n') {
            return Err(ImapError::Invalid(
                "a search holds a line break outside quotes".into(),
            ));
        }
        if c != '"' {
            push(c.encode_utf8(&mut [0; 4]), &mut head, &mut literals);
            continue;
        }
        let mut quoted = String::new();
        let mut value = String::new();
        quoted.push('"');
        while let Some(c) = chars.next() {
            quoted.push(c);
            match c {
                '\\' => {
                    if let Some(next) = chars.next() {
                        quoted.push(next);
                        value.push(next);
                    }
                }
                '"' => break,
                c => value.push(c),
            }
        }
        match value.is_ascii() && !value.contains(['\r', '\n']) {
            true => push(&quoted, &mut head, &mut literals),
            false => literals.push((value.into_bytes(), String::new())),
        }
    }
    let charset = match literals.is_empty() {
        true => "",
        false => "CHARSET UTF-8 ",
    };
    Ok((format!("UID SEARCH {charset}{head}"), literals))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use super::{Conn, search_command};
    use crate::testing::{pipe, selected, server};
    use crate::{CopyUid, HEADER_FIELDS, ImapError, Login, Since, UidSet, Woke};

    const GREETING: &str = "* OK [CAPABILITY IMAP4rev1 AUTH=PLAIN] ready";
    const ALL: &str = "IDLE QRESYNC CONDSTORE MOVE UIDPLUS SPECIAL-USE ENABLE";
    const ALL_LISTING: &str =
        "IDLE QRESYNC CONDSTORE MOVE UIDPLUS SPECIAL-USE ENABLE LIST-EXTENDED";

    fn log() -> Arc<Mutex<Vec<String>>> {
        Arc::new(Mutex::new(Vec::new()))
    }

    fn seen(log: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        log.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn ann() -> Login {
        Login::new("ann@example.com", "pässword")
    }

    #[tokio::test]
    async fn oauth_never_falls_back_to_sending_the_token_as_a_password() {
        let log = log();
        let stream = pipe(GREETING, server(ALL, log.clone(), |_| vec![]));
        assert!(
            Conn::login(stream, false, &Login::bearer("ann@example.com", "token"))
                .await
                .is_err()
        );
        assert!(seen(&log).is_empty(), "no password command may be sent");
    }

    #[tokio::test]
    async fn oauth_quota_connection_authenticates_with_bearer_instead_of_password() {
        let log = log();
        let stream = pipe(
            "* OK [CAPABILITY IMAP4rev1 AUTH=PLAIN AUTH=OAUTHBEARER] ready",
            server("QUOTA", log.clone(), |command| {
                if command.starts_with("AUTHENTICATE OAUTHBEARER ") {
                    vec!["{tag} OK signed in".into()]
                } else {
                    vec![]
                }
            }),
        );
        Conn::login(
            stream,
            false,
            &Login::bearer("ann@example.com", "access-token"),
        )
        .await
        .unwrap();
        let commands = seen(&log);
        assert!(
            commands[0].starts_with("AUTHENTICATE OAUTHBEARER "),
            "{commands:?}"
        );
    }

    #[tokio::test]
    async fn signs_in_with_authenticate_plain_when_offered() {
        let log = log();
        let stream = pipe(GREETING, server(ALL, log.clone(), |_| vec![]));
        Conn::login(stream, false, &ann()).await.unwrap();
        let commands = seen(&log);
        // base64 of "\0ann@example.com\0pässword"
        assert_eq!(
            commands[0],
            "AUTHENTICATE PLAIN AGFubkBleGFtcGxlLmNvbQBww6Rzc3dvcmQ="
        );
        assert!(!commands.iter().any(|c| c.starts_with("LOGIN")));
    }

    #[tokio::test]
    async fn asks_for_capabilities_when_the_greeting_has_none_and_falls_back_to_login() {
        let log = log();
        let stream = pipe("* OK ready", move |command: &str| {
            log.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(command.to_string());
            match command {
                "CAPABILITY" => vec!["* CAPABILITY IMAP4rev1 IDLE".into(), "{tag} OK done".into()],
                c if c.starts_with("LOGIN") => vec!["{tag} OK in".into()],
                _ => vec!["{tag} BAD unknown".into()],
            }
        });
        let conn = Conn::login(stream, false, &Login::new("ann", "pw"))
            .await
            .unwrap();
        assert!(conn.capabilities.idle);
        assert!(!conn.capabilities.qresync);
    }

    #[tokio::test]
    async fn a_refused_password_is_an_auth_error_in_the_servers_words() {
        let stream = pipe(GREETING, |command: &str| match command {
            c if c.starts_with("AUTHENTICATE") => {
                vec!["{tag} NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)".into()]
            }
            _ => vec!["{tag} OK".into()],
        });
        let err = Conn::login(stream, false, &ann()).await.err();
        assert_eq!(
            err,
            Some(ImapError::Auth {
                text: "[AUTHENTICATIONFAILED] Invalid credentials (Failure)".into()
            })
        );
    }

    #[tokio::test]
    async fn a_greeting_that_says_bye_over_the_limit_is_too_many_connections() {
        let stream = pipe(
            "* BYE Maximum number of connections from user+IP exceeded",
            |_: &str| vec![],
        );
        let err = Conn::login(stream, false, &ann()).await.err();
        assert!(
            matches!(err, Some(ImapError::TooManyConnections { .. })),
            "{err:?}"
        );
    }

    /// Each path that puts a server's words in an error keeps the first
    /// 200 characters: the log and the dialog read them.
    #[tokio::test]
    async fn server_text_in_an_error_is_clipped() {
        let long = "x".repeat(10_000);
        let short = |err: Option<ImapError>| {
            let text = format!("{err:?}");
            assert!(text.chars().count() < 400, "{} characters", text.len());
        };
        let bye = pipe(&format!("* BYE {long}"), |_: &str| vec![]);
        short(Conn::login(bye, false, &ann()).await.err());
        let odd = pipe(&format!("* NO {long}"), |_: &str| vec![]);
        short(Conn::login(odd, false, &ann()).await.err());
        let long_no = long.clone();
        let no_caps = pipe("* OK ready", move |command: &str| match command {
            "CAPABILITY" => vec![format!("{{tag}} NO {long_no}")],
            _ => vec!["{tag} OK".into()],
        });
        short(Conn::login(no_caps, false, &ann()).await.err());
        let tag = "A".repeat(10_000);
        let foreign = pipe(
            GREETING,
            server(ALL, log(), move |command| match command {
                c if c.starts_with("LIST") => vec![format!("{tag} OK done")],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(foreign, false, &ann()).await.unwrap();
        short(conn.list().await.err());
        let long_bye = long.clone();
        let idle_bye = pipe(
            GREETING,
            server(ALL, log(), move |command| match command {
                c if c.starts_with("SELECT") => selected(),
                "IDLE" => vec![format!("* BYE {long_bye}")],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let conn = Conn::login(idle_bye, false, &ann()).await.unwrap();
        short(conn.idle("INBOX", Duration::from_secs(5)).await.err());
    }

    #[tokio::test]
    async fn qresync_is_turned_on_when_offered() {
        let log = log();
        let stream = pipe(GREETING, server(ALL, log.clone(), |_| vec![]));
        let conn = Conn::login(stream, false, &ann()).await.unwrap();
        assert!(conn.capabilities.qresync);
        assert!(seen(&log).contains(&"ENABLE QRESYNC".to_string()));
    }

    #[tokio::test]
    async fn qresync_stays_off_when_enable_is_refused() {
        let stream = pipe(GREETING, move |command: &str| match command {
            "CAPABILITY" => vec!["* CAPABILITY IMAP4rev1 QRESYNC".into(), "{tag} OK".into()],
            "ENABLE QRESYNC" => vec!["{tag} NO not today".into()],
            _ => vec!["{tag} OK".into()],
        });
        let conn = Conn::login(stream, false, &ann()).await.unwrap();
        assert!(!conn.capabilities.qresync);
        assert!(conn.capabilities.condstore);
    }

    #[tokio::test]
    async fn select_since_sends_qresync_parameters_and_reads_what_vanished() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| match command {
                c if c.starts_with("SELECT") => {
                    let mut lines = vec![
                        "* VANISHED (EARLIER) 2".to_string(),
                        "* 1 FETCH (UID 1 FLAGS (\\Seen) MODSEQ (91))".to_string(),
                    ];
                    lines.extend(selected());
                    lines
                }
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let since = Since {
            uidvalidity: 7,
            modseq: 80,
            known: Some(UidSet::from_uids([1, 2, 3])),
        };
        let state = conn.select("INBOX", Some(&since)).await.unwrap();
        assert!(seen(&log).contains(&"SELECT \"INBOX\" (QRESYNC (7 80 1:3))".to_string()));
        assert!(state.qresync);
        assert_eq!(state.uidvalidity, 7);
        assert_eq!(state.highestmodseq, Some(90));
        assert_eq!(state.vanished, UidSet::from_uids([2]));
        assert_eq!(state.changed.len(), 1);
    }

    /// A connection whose ENABLE was refused selects without QRESYNC even
    /// when given a `Since`, and says so, so the caller keeps its MODSEQ.
    #[tokio::test]
    async fn a_select_says_whether_it_asked_for_qresync() {
        let since = Since {
            uidvalidity: 7,
            modseq: 80,
            known: None,
        };
        let refused = pipe(GREETING, |command: &str| match command {
            "CAPABILITY" => vec!["* CAPABILITY IMAP4rev1 QRESYNC".into(), "{tag} OK".into()],
            "ENABLE QRESYNC" => vec!["{tag} NO not today".into()],
            c if c.starts_with("SELECT") => selected(),
            _ => vec!["{tag} OK".into()],
        });
        let mut conn = Conn::login(refused, false, &ann()).await.unwrap();
        assert!(!conn.select("INBOX", Some(&since)).await.unwrap().qresync);
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        assert!(!conn.select("INBOX", None).await.unwrap().qresync);
        let zero = Since { modseq: 0, ..since };
        assert!(!conn.select("INBOX", Some(&zero)).await.unwrap().qresync);
    }

    #[tokio::test]
    async fn selecting_a_missing_mailbox_names_it() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => {
                    vec!["{tag} NO [NONEXISTENT] Mailbox doesn't exist: Gone".into()]
                }
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        assert_eq!(
            conn.select("Gone", None).await.err(),
            Some(ImapError::NoMailbox("Gone".into()))
        );
    }

    #[tokio::test]
    async fn an_open_ended_fetch_drops_the_message_below_its_start() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                // RFC 3501: 101:* names the highest message even at UID 100.
                c if c.starts_with("UID FETCH 101:*") => vec![
                    "* 3 FETCH (UID 100 FLAGS () BODY[HEADER.FIELDS (SUBJECT)] {12}".into(),
                    "Subject: x".into(),
                    ")".into(),
                    "{tag} OK".into(),
                ],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let fetched = conn.headers("INBOX", &UidSet::from_uid(101)).await.unwrap();
        assert!(fetched.is_empty());
    }

    #[tokio::test]
    async fn the_gmail_header_fetch_asks_for_the_three_items() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| {
                match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID FETCH") => vec![
                    "* 1 FETCH (UID 7 FLAGS () X-GM-MSGID 255 X-GM-THRID 256 X-GM-LABELS (\\Inbox) BODY[HEADER.FIELDS (SUBJECT)] {12}".into(),
                    "Subject: x".into(),
                    ")".into(),
                    "{tag} OK".into(),
                ],
                _ => vec!["{tag} OK".into()],
            }
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let fetched = conn
            .gmail_headers("INBOX", &UidSet::from_uids([7]))
            .await
            .unwrap();
        assert_eq!(fetched[0].gmail.as_ref().unwrap().id(), "ff");
        let fetch = seen(&log)
            .into_iter()
            .find(|c| c.starts_with("UID FETCH"))
            .unwrap();
        assert_eq!(
            fetch,
            format!(
                "UID FETCH 7 (UID FLAGS INTERNALDATE RFC822.SIZE MODSEQ X-GM-MSGID X-GM-THRID X-GM-LABELS BODY.PEEK[HEADER.FIELDS ({HEADER_FIELDS})])"
            )
        );
    }

    const GMAIL: &str = "IDLE QRESYNC CONDSTORE MOVE UIDPLUS SPECIAL-USE ENABLE X-GM-EXT-1";

    /// Runs `call` against a Gmail-like server and returns the first
    /// command that starts with `verb`.
    async fn gmail_command<F>(verb: &str, call: F) -> String
    where
        F: AsyncFnOnce(&mut Conn<tokio::io::DuplexStream>) -> Result<(), ImapError>,
    {
        let log = log();
        let stream = pipe(
            GREETING,
            server(GMAIL, log.clone(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        call(&mut conn).await.unwrap();
        seen(&log)
            .into_iter()
            .find(|c| c.starts_with(verb))
            .unwrap()
    }

    fn one() -> UidSet {
        UidSet::from_uids([7])
    }

    #[tokio::test]
    async fn archive_sends_minus_inbox_as_an_atom() {
        let sent = gmail_command("UID STORE", async |conn| {
            conn.store_labels("[Gmail]/All Mail", &one(), false, &["\\Inbox".to_string()])
                .await
        })
        .await;
        assert_eq!(sent, "UID STORE 7 -X-GM-LABELS.SILENT (\\Inbox)");
    }

    #[tokio::test]
    async fn a_nested_accented_label_is_quoted_in_utf7() {
        let sent = gmail_command("UID STORE", async |conn| {
            conn.store_labels(
                "INBOX",
                &one(),
                true,
                &["Fam\u{ed}lia/F\u{e9}rias 2026".to_string()],
            )
            .await
        })
        .await;
        assert_eq!(
            sent,
            "UID STORE 7 +X-GM-LABELS.SILENT (\"Fam&AO0-lia/F&AOk-rias 2026\")"
        );
    }

    #[tokio::test]
    async fn a_label_with_a_line_break_is_refused_before_sending() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(GMAIL, log.clone(), |_| vec!["{tag} OK".into()]),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let err = conn
            .store_labels("INBOX", &one(), true, &["a\r\nb".to_string()])
            .await
            .unwrap_err();
        assert!(matches!(err, ImapError::Invalid(_)));
        assert!(seen(&log).iter().all(|c| !c.starts_with("UID STORE")));
    }

    #[tokio::test]
    async fn an_empty_label_change_sends_nothing() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(GMAIL, log.clone(), |_| vec!["{tag} OK".into()]),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        conn.store_labels("INBOX", &one(), true, &[]).await.unwrap();
        conn.store_labels("INBOX", &UidSet::default(), true, &["x".to_string()])
            .await
            .unwrap();
        assert!(seen(&log).iter().all(|c| !c.starts_with("UID STORE")));
    }

    #[tokio::test]
    async fn the_gmail_flags_fetch_reads_labels_with_changedsince() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(GMAIL, log.clone(), |command| {
                match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID FETCH") => vec![
                    "* 1 FETCH (UID 7 FLAGS (\\Seen) MODSEQ (91) X-GM-MSGID 255 X-GM-THRID 256 X-GM-LABELS (\\Inbox \"Work\"))".into(),
                    "{tag} OK".into(),
                ],
                _ => vec!["{tag} OK".into()],
            }
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let flags = conn.gmail_flags("INBOX", &one(), Some(90)).await.unwrap();
        assert_eq!(flags.len(), 1);
        assert_eq!(flags[0].modseq, Some(91));
        let gmail = flags[0].gmail.as_ref().unwrap();
        assert_eq!(gmail.id(), "ff");
        assert_eq!(gmail.thread_id(), "100");
        assert_eq!(gmail.labels, ["\\Inbox", "Work"]);
        let fetch = seen(&log)
            .into_iter()
            .find(|c| c.starts_with("UID FETCH"))
            .unwrap();
        assert_eq!(
            fetch,
            "UID FETCH 7 (UID FLAGS MODSEQ X-GM-MSGID X-GM-THRID X-GM-LABELS) (CHANGEDSINCE 90)"
        );
    }

    #[tokio::test]
    async fn gmail_writes_need_x_gm_ext_1() {
        let stream = pipe(GREETING, server(ALL, log(), |_| vec!["{tag} OK".into()]));
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        assert_eq!(
            conn.store_labels("INBOX", &one(), true, &["x".to_string()])
                .await
                .unwrap_err(),
            ImapError::Unsupported("X-GM-EXT-1")
        );
    }

    #[tokio::test]
    async fn a_gmail_raw_search_with_accents_goes_as_a_literal() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(GMAIL, log.clone(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID SEARCH") => vec!["* SEARCH 4".into(), "{tag} OK".into()],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let keys = crate::types::gm_raw("from:joão").unwrap();
        assert_eq!(conn.search("INBOX", &keys).await.unwrap(), [4]);
        assert!(
            seen(&log).contains(&"UID SEARCH CHARSET UTF-8 X-GM-RAW {10}from:joão".to_string())
        );
    }

    #[tokio::test]
    async fn a_search_with_accents_sends_them_as_a_literal() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID SEARCH") => vec!["* SEARCH 4 2".into(), "{tag} OK".into()],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let uids = conn
            .search("INBOX", "FROM \"joão\" SUBJECT \"hi\"")
            .await
            .unwrap();
        assert_eq!(uids, [2, 4]);
        assert!(
            seen(&log)
                .contains(&"UID SEARCH CHARSET UTF-8 FROM {5}joão SUBJECT \"hi\"".to_string())
        );
    }

    #[tokio::test]
    async fn append_sends_the_message_as_a_literal_and_reads_appenduid() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| match command {
                c if c.starts_with("APPEND") => vec!["{tag} OK [APPENDUID 7 12] done".into()],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let raw = b"Subject: sent\r\n\r\nhello\r\n";
        let uid = conn
            .append("Sent", &["\\Seen".to_string()], None, raw)
            .await
            .unwrap();
        assert_eq!(
            uid,
            Some(crate::AppendUid {
                uidvalidity: 7,
                uid: 12
            })
        );
        assert!(
            seen(&log).contains(
                &"APPEND \"Sent\" (\\Seen) {24}Subject: sent\r\n\r\nhello\r\n".to_string()
            )
        );
    }

    #[tokio::test]
    async fn append_files_a_carried_copy_under_the_date_it_arrived_at_home() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |_| vec!["{tag} OK".into()]),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        // Noon on New Year's Day 2025, in UTC.
        let at = 1_735_732_800_000;
        conn.append(
            "Work",
            &["\\Seen".to_string(), "\\Flagged".to_string()],
            Some(at),
            b"hi\r\n",
        )
        .await
        .unwrap();
        assert!(
            seen(&log).contains(
                &"APPEND \"Work\" (\\Seen \\Flagged) \"01-Jan-2025 12:00:00 +0000\" {4}hi\r\n"
                    .to_string()
            ),
            "{:?}",
            seen(&log)
        );
    }

    #[tokio::test]
    async fn move_reads_copyuid_from_the_untagged_ok() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID MOVE") => vec![
                    "* OK [COPYUID 44 3:4 20:21] moved".into(),
                    "* VANISHED 3:4".into(),
                    "{tag} OK done".into(),
                ],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let copied = conn
            .move_to("INBOX", &UidSet::range(3, 4), "Archive")
            .await
            .unwrap();
        assert_eq!(
            copied,
            Some(CopyUid {
                uidvalidity: 44,
                pairs: vec![(3, 20), (4, 21)]
            })
        );
    }

    #[tokio::test]
    async fn move_without_the_extension_sends_nothing() {
        let log = log();
        let stream = pipe(
            GREETING,
            server("IDLE", log.clone(), |_| vec!["{tag} OK".into()]),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let err = conn
            .move_to("INBOX", &UidSet::range(3, 4), "Archive")
            .await
            .err();
        assert_eq!(err, Some(ImapError::Unsupported("MOVE")));
        assert!(!seen(&log).iter().any(|c| c.contains("MOVE")));
    }

    #[tokio::test]
    async fn a_flag_that_is_not_an_atom_is_refused_before_sending() {
        let stream = pipe(GREETING, server(ALL, log(), |_| vec!["{tag} OK".into()]));
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let err = conn
            .store(
                "INBOX",
                &UidSet::range(1, 1),
                true,
                &["bad flag)".to_string()],
            )
            .await;
        assert!(matches!(err, Err(ImapError::Invalid(_))));
    }

    #[tokio::test]
    async fn idle_wakes_when_the_server_reports_new_mail() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                "IDLE" => vec!["* 4 EXISTS".into()],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let conn = Conn::login(stream, false, &ann()).await.unwrap();
        let (mut conn, woke) = conn.idle("INBOX", Duration::from_secs(60)).await.unwrap();
        assert_eq!(woke, Woke::Changed);
        conn.noop().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn idle_times_out_when_nothing_happens() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                "IDLE" => vec![],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let conn = Conn::login(stream, false, &ann()).await.unwrap();
        let (_, woke) = conn.idle("INBOX", Duration::from_secs(60)).await.unwrap();
        assert_eq!(woke, Woke::TimedOut);
    }

    #[tokio::test(start_paused = true)]
    async fn keepalives_do_not_stretch_idle_past_its_limit() {
        // Dovecot sends `* OK Still here` every two minutes, and async-imap
        // restarts its wait on each, so its own timeout never fires.
        let mut keepalives = Vec::new();
        for _ in 0..30 {
            keepalives.push("* OK Still here".to_string());
            keepalives.push("<pause>".into());
        }
        let stream = pipe(
            GREETING,
            server(ALL, log(), move |command| match command {
                c if c.starts_with("SELECT") => selected(),
                "IDLE" => keepalives.clone(),
                _ => vec!["{tag} OK".into()],
            }),
        );
        let conn = Conn::login(stream, false, &ann()).await.unwrap();
        let started = tokio::time::Instant::now();
        let (mut conn, woke) = conn
            .idle("INBOX", Duration::from_millis(250))
            .await
            .unwrap();
        assert_eq!(woke, Woke::TimedOut);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        conn.noop().await.unwrap();
    }

    #[tokio::test]
    async fn idle_on_a_closed_connection_is_a_network_error() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                "IDLE" => vec!["<close>".into()],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let conn = Conn::login(stream, false, &ann()).await.unwrap();
        let err = conn.idle("INBOX", Duration::from_secs(60)).await.err();
        assert!(matches!(err, Some(ImapError::Network(_))), "{err:?}");
    }

    #[tokio::test]
    async fn status_counts_unread_without_selecting_or_accepting_another_mailbox() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| match command {
                c if c.starts_with("STATUS") => vec![
                    "* STATUS Other (UNSEEN 99)".into(),
                    "* STATUS \"INBOX/Lists\" (MESSAGES 20 UNSEEN 4)".into(),
                    "{tag} OK".into(),
                ],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        assert_eq!(conn.unread("INBOX/Lists").await.unwrap(), 4);
        assert!(seen(&log).contains(&"STATUS \"INBOX/Lists\" (UNSEEN)".to_string()));
        assert!(!seen(&log).iter().any(|line| line.starts_with("SELECT")));
    }

    #[tokio::test]
    async fn list_asks_for_special_use_when_the_server_has_it() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL_LISTING, log.clone(), |command| match command {
                c if c.starts_with("LIST") => vec![
                    "* LIST (\\HasNoChildren) \"/\" INBOX".into(),
                    "* LIST (\\Sent) \"/\" \"Sent Items\"".into(),
                    "{tag} OK".into(),
                ],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let listed = conn.list().await.unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[1].special_use, Some(crate::SpecialUse::Sent));
        assert!(seen(&log).contains(&"LIST \"\" \"*\" RETURN (SPECIAL-USE)".to_string()));
    }

    #[tokio::test]
    async fn list_sends_plain_list_when_the_server_lacks_list_extended() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| match command {
                c if c.starts_with("LIST") => {
                    vec!["* LIST () \"/\" INBOX".into(), "{tag} OK".into()]
                }
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        assert_eq!(conn.list().await.unwrap().len(), 1);
        let commands = seen(&log);
        assert!(commands.contains(&"LIST \"\" \"*\"".to_string()));
        assert!(!commands.iter().any(|c| c.contains("RETURN")));
    }

    #[tokio::test]
    async fn list_retries_plainly_when_the_server_refuses_return() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL_LISTING, log.clone(), |command| match command {
                c if c.contains("RETURN") => vec!["{tag} BAD Error in IMAP command LIST".into()],
                c if c.starts_with("LIST") => vec![
                    "* LIST () \"/\" INBOX".into(),
                    "* LIST () \"/\" Sent".into(),
                    "{tag} OK".into(),
                ],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        assert_eq!(conn.list().await.unwrap().len(), 2);
        let commands = seen(&log);
        assert!(commands.contains(&"LIST \"\" \"*\" RETURN (SPECIAL-USE)".to_string()));
        assert!(commands.contains(&"LIST \"\" \"*\"".to_string()));
    }

    /// A line imap-proto cannot read (a NUL byte) fails the read and the
    /// parser leaves it in its buffer, so the listing cannot skip it.
    #[tokio::test]
    async fn list_fails_on_an_unreadable_line_it_cannot_skip() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("LIST") => vec![
                    "* LIST () \"/\" a\0b".into(),
                    "* LIST () \"/\" INBOX".into(),
                    "{tag} OK".into(),
                ],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        assert!(matches!(conn.list().await, Err(ImapError::Protocol(_))));
    }

    /// The answer RETURN (SUBSCRIBED) drew from a real server, which
    /// imap-proto cannot read. Asking with LSUB instead never brings it.
    #[tokio::test]
    async fn a_server_with_list_extended_is_still_asked_with_lsub() {
        let log = log();
        let caps = "IDLE QRESYNC CONDSTORE MOVE UIDPLUS SPECIAL-USE ENABLE LIST-EXTENDED";
        let stream = pipe(
            GREETING,
            server(caps, log.clone(), |command| {
                match command {
                c if c.contains("SUBSCRIBED") => vec![
                    "* LIST (\\Subscribed \\HasChildren) \"/\" INBOX (\"CHILDINFO\" (\"SUBSCRIBED\"))".into(),
                    "{tag} OK".into(),
                ],
                c if c.starts_with("LIST") => vec![
                    "* LIST (\\HasChildren) \"/\" INBOX".into(),
                    "* LIST (\\HasNoChildren) \"/\" Archive/2019".into(),
                    "{tag} OK".into(),
                ],
                c if c.starts_with("LSUB") => {
                    vec!["* LSUB () \"/\" INBOX".into(), "{tag} OK".into()]
                }
                _ => vec!["{tag} OK".into()],
            }
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();

        let listed = conn.list().await.unwrap();

        let subscribed: Vec<_> = listed
            .iter()
            .map(|l| (l.name.as_str(), l.subscribed))
            .collect();
        assert_eq!(subscribed, [("INBOX", true), ("Archive/2019", false)]);
    }

    #[tokio::test]
    async fn a_server_that_refuses_lsub_has_every_mailbox_subscribed() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| match command {
                c if c.starts_with("LIST") => vec![
                    "* LIST () \"/\" INBOX".into(),
                    "* LIST () \"/\" Old".into(),
                    "{tag} OK".into(),
                ],
                c if c.starts_with("LSUB") => vec!["{tag} NO LSUB is not offered".into()],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();

        let listed = conn.list().await.unwrap();

        assert!(listed.iter().all(|l| l.subscribed), "{listed:?}");
    }

    /// LSUB may name a mailbox that no longer exists (RFC 3501 6.3.9); it
    /// adds nothing to the list.
    #[tokio::test]
    async fn without_list_extended_an_lsub_says_which_are_subscribed() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| match command {
                c if c.starts_with("LIST") => vec![
                    "* LIST (\\HasNoChildren) \"/\" INBOX".into(),
                    "* LIST (\\HasNoChildren) \"/\" \"Projekt/B&AOQ-r\"".into(),
                    "* LIST (\\HasNoChildren) \"/\" Old".into(),
                    "{tag} OK".into(),
                ],
                c if c.starts_with("LSUB") => vec![
                    "* LSUB () \"/\" INBOX".into(),
                    "* LSUB () \"/\" \"Projekt/B&AOQ-r\"".into(),
                    "* LSUB () \"/\" Gone".into(),
                    "{tag} OK".into(),
                ],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();

        let listed = conn.list().await.unwrap();

        let subscribed: Vec<_> = listed
            .iter()
            .map(|l| (l.display.as_str(), l.subscribed))
            .collect();
        assert_eq!(
            subscribed,
            [("INBOX", true), ("Projekt/Bär", true), ("Old", false)]
        );
        assert!(seen(&log).contains(&"LSUB \"\" \"*\"".to_string()));
    }

    #[tokio::test]
    async fn subscribing_names_the_mailbox_as_the_server_spells_it() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |_| vec!["{tag} OK".into()]),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();

        conn.subscribe("Projekt/B&AOQ-r").await.unwrap();
        conn.unsubscribe("Old Mail").await.unwrap();

        let seen = seen(&log);
        assert!(
            seen.contains(&"SUBSCRIBE \"Projekt/B&AOQ-r\"".to_string()),
            "{seen:?}"
        );
        assert!(
            seen.contains(&"UNSUBSCRIBE \"Old Mail\"".to_string()),
            "{seen:?}"
        );
    }

    #[tokio::test]
    async fn flags_changed_since_a_modseq_ask_with_changedsince() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID FETCH") => vec![
                    "* 1 FETCH (UID 1 FLAGS (\\Seen) MODSEQ (95))".into(),
                    "{tag} OK".into(),
                ],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let flags = conn
            .flags("INBOX", &UidSet::from_uid(1), Some(90))
            .await
            .unwrap();
        assert_eq!(flags[0].modseq, Some(95));
        assert!(
            seen(&log).contains(&"UID FETCH 1:* (UID FLAGS MODSEQ) (CHANGEDSINCE 90)".to_string())
        );
    }

    /// Courier ends the connection at a word of 8,192 bytes and Exchange
    /// refuses a command of 10,240: a mailbox with many gaps names too many
    /// runs for one command.
    #[tokio::test]
    async fn flags_of_a_set_with_many_runs_go_in_commands_a_server_takes() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.len() > 8200 => vec!["{tag} BAD command too long".into()],
                c if c.starts_with("UID FETCH") => vec!["{tag} OK".into()],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let every_second = UidSet::from_uids((1..=4000).step_by(2));

        conn.flags("INBOX", &every_second, None).await.unwrap();

        let fetches = seen(&log)
            .into_iter()
            .filter(|c| c.starts_with("UID FETCH"))
            .count();
        assert!(fetches > 1, "{fetches}");
    }

    /// Courier refuses to delete the folder the session has open.
    #[tokio::test]
    async fn a_folder_open_on_the_connection_is_left_before_it_is_deleted() {
        let log = log();
        let mut open = String::new();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), move |command| match command {
                c if c.starts_with("SELECT") => {
                    open = c.split('"').nth(1).unwrap_or_default().to_string();
                    selected()
                }
                c if c.starts_with("DELETE ")
                    && c.split('"').nth(1).unwrap_or_default() == open =>
                {
                    vec!["{tag} NO Cannot delete currently-open folder".into()]
                }
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        conn.select("Work", None).await.unwrap();

        conn.delete("Work").await.unwrap();
    }

    /// Dovecot 2.4 answers `FETCH MODSEQ` on a `NOMODSEQ` mailbox with a NO.
    #[tokio::test]
    async fn fetches_leave_out_modseq_on_a_mailbox_without_mod_sequences() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| match command {
                c if c.starts_with("SELECT") => vec![
                    "* 3 EXISTS".into(),
                    "* OK [UIDVALIDITY 7] ok".into(),
                    "* OK [UIDNEXT 10] ok".into(),
                    "* OK [NOMODSEQ] No permanent modsequences".into(),
                    "{tag} OK [READ-WRITE] selected".into(),
                ],
                c if c.starts_with("UID FETCH") => vec!["{tag} OK".into()],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        conn.flags("INBOX", &one(), None).await.unwrap();
        conn.headers("INBOX", &one()).await.unwrap();
        let fetches: Vec<String> = seen(&log)
            .into_iter()
            .filter(|c| c.starts_with("UID FETCH"))
            .collect();
        assert_eq!(fetches.len(), 2, "{fetches:?}");
        assert!(fetches.iter().all(|c| !c.contains("MODSEQ")), "{fetches:?}");
    }

    /// Proton Bridge answers a search of an empty mailbox with a NO.
    #[tokio::test]
    async fn a_search_answered_no_such_message_is_an_empty_answer() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.contains("UNDELETED") => vec!["{tag} NO no such message".into()],
                _ => vec!["{tag} NO try again later".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let found = conn.search("Drafts", "UID 1:41 UNDELETED").await.unwrap();
        assert!(found.is_empty());
        // Any other NO stays an error, so a refusal never reads as "empty".
        let err = conn.search("Drafts", "UID 1:41").await.unwrap_err();
        assert!(matches!(err, ImapError::Refused(_)), "{err:?}");
    }

    #[tokio::test]
    async fn flags_changed_since_need_condstore() {
        let stream = pipe(GREETING, server("IDLE", log(), |_| vec!["{tag} OK".into()]));
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let err = conn
            .flags("INBOX", &UidSet::from_uid(1), Some(90))
            .await
            .err();
        assert_eq!(err, Some(ImapError::Unsupported("CONDSTORE")));
    }

    #[tokio::test]
    async fn several_messages_come_in_one_fetch_each_under_its_uid() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                // The server answers in its own order and leaves out a
                // message it no longer holds.
                "UID FETCH 5,7:8 (UID BODY.PEEK[])" => vec![
                    "* 3 FETCH (UID 8 BODY[] {5}".into(),
                    "eight)".into(),
                    "* 1 FETCH (UID 5 BODY[] {4}".into(),
                    "five)".into(),
                    "{tag} OK".into(),
                ],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let mut bodies = conn
            .bodies("INBOX", &UidSet::from_uids([5, 7, 8]))
            .await
            .unwrap();
        bodies.sort();
        assert_eq!(
            bodies,
            [(5, b"five".to_vec()), (8, b"eight".to_vec())],
            "7 is missing, and the others are under their own UIDs"
        );
        assert!(
            conn.bodies("INBOX", &UidSet::from_uids([]))
                .await
                .unwrap()
                .is_empty()
        );
        let fetches = seen(&log)
            .iter()
            .filter(|c| c.starts_with("UID FETCH") || c.starts_with("SELECT"))
            .count();
        assert_eq!(fetches, 2, "one SELECT and one FETCH: {:?}", seen(&log));
    }

    #[tokio::test]
    async fn a_selected_mailbox_answers_its_uidvalidity_without_a_select() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let selects = || {
            seen(&log)
                .iter()
                .filter(|c| c.starts_with("SELECT"))
                .cloned()
                .collect::<Vec<_>>()
        };

        let (uidvalidity, answer) = conn.uidvalidity("INBOX").await.unwrap();
        assert_eq!(uidvalidity, 7);
        assert_eq!(answer.map(|s| s.permanent_flags.len()), Some(3));
        assert_eq!(selects().len(), 1);

        let (uidvalidity, answer) = conn.uidvalidity("INBOX").await.unwrap();
        assert_eq!(uidvalidity, 7);
        assert!(answer.is_none(), "INBOX is selected already");
        conn.body("INBOX", 5, "").await.unwrap();
        assert_eq!(selects().len(), 1, "the fetch needs no SELECT either");

        conn.uidvalidity("Sent").await.unwrap();
        assert_eq!(selects().len(), 2, "another mailbox is selected first");
        assert!(
            selects()[1].starts_with("SELECT \"Sent\""),
            "{:?}",
            selects()
        );
    }

    #[tokio::test]
    async fn body_and_structure_fetch_one_message() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| {
                match command {
            c if c.starts_with("SELECT") => selected(),
            "UID FETCH 5 (UID BODY.PEEK[1.2])" => vec![
                "* 2 FETCH (UID 5 BODY[1.2] {5}".into(),
                "hello)".into(),
                "{tag} OK".into(),
            ],
            "UID FETCH 5 (UID BODYSTRUCTURE)" => vec![
                "* 2 FETCH (UID 5 BODYSTRUCTURE (\"text\" \"plain\" NIL NIL NIL \"7bit\" 5 1 NIL NIL NIL NIL))".into(),
                "{tag} OK".into(),
            ],
            _ => vec!["{tag} OK".into()],
        }
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        assert_eq!(
            conn.body("INBOX", 5, "1.2").await.unwrap().as_deref(),
            Some(&b"hello"[..])
        );
        let structure = conn.structure("INBOX", 5).await.unwrap().unwrap();
        assert_eq!(structure.root.mime_type, "text/plain");
        assert_eq!(conn.body("INBOX", 6, "1").await.unwrap(), None);
        // One SELECT serves every command on the same mailbox.
        assert_eq!(
            seen(&log)
                .iter()
                .filter(|c| c.starts_with("SELECT"))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn a_section_with_spaces_is_refused_before_sending() {
        let stream = pipe(GREETING, server(ALL, log(), |_| vec!["{tag} OK".into()]));
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let err = conn.body("INBOX", 5, "HEADER.FIELDS (FROM)").await;
        assert!(matches!(err, Err(ImapError::Invalid(_))));
    }

    #[tokio::test]
    async fn copy_reads_copyuid_and_a_missing_target_is_named() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                "UID COPY 3 \"Archive\"" => vec!["{tag} OK [COPYUID 44 3 20] copied".into()],
                "UID COPY 3 \"Gone\"" => vec!["{tag} NO [TRYCREATE] no such mailbox".into()],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let copied = conn
            .copy_to("INBOX", &UidSet::from_uids([3]), "Archive")
            .await
            .unwrap();
        assert_eq!(
            copied,
            Some(CopyUid {
                uidvalidity: 44,
                pairs: vec![(3, 20)]
            })
        );
        let err = conn
            .copy_to("INBOX", &UidSet::from_uids([3]), "Gone")
            .await
            .err();
        assert_eq!(err, Some(ImapError::NoMailbox("Gone".into())));
    }

    #[tokio::test]
    async fn expunge_names_its_uids_and_needs_uidplus() {
        let commands = log();
        let stream = pipe(
            GREETING,
            server(ALL, commands.clone(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        conn.expunge("INBOX", &UidSet::from_uids([3, 4]))
            .await
            .unwrap();
        assert!(seen(&commands).contains(&"UID EXPUNGE 3:4".to_string()));
        let bare = pipe(GREETING, server("IDLE", log(), |_| vec!["{tag} OK".into()]));
        let mut bare = Conn::login(bare, false, &ann()).await.unwrap();
        let err = bare.expunge("INBOX", &UidSet::from_uids([3])).await.err();
        assert_eq!(err, Some(ImapError::Unsupported("UIDPLUS")));
    }

    #[tokio::test]
    async fn create_rename_and_delete_quote_their_names() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |_| vec!["{tag} OK".into()]),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        conn.create("Work/Q\"3\"").await.unwrap();
        conn.rename("Work", "Job").await.unwrap();
        conn.delete("Job").await.unwrap();
        let commands = seen(&log);
        assert!(commands.contains(&"CREATE \"Work/Q\\\"3\\\"\"".to_string()));
        assert!(commands.contains(&"RENAME \"Work\" \"Job\"".to_string()));
        assert!(commands.contains(&"DELETE \"Job\"".to_string()));
        assert!(conn.unused_for() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn a_mailbox_name_that_is_not_ascii_never_reaches_the_server() {
        let stream = pipe(GREETING, server(ALL, log(), |_| vec!["{tag} OK".into()]));
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        assert!(matches!(
            conn.create("Envoyés").await,
            Err(ImapError::Invalid(_))
        ));
        conn.create(&crate::utf7::encode("Envoyés")).await.unwrap();
    }

    #[test]
    fn a_search_in_ascii_goes_as_one_line() {
        let (head, literals) =
            search_command("OR FROM \"ann\" SUBJECT \"say \\\"hi\\\"\"").unwrap();
        assert_eq!(
            head,
            "UID SEARCH OR FROM \"ann\" SUBJECT \"say \\\"hi\\\"\""
        );
        assert!(literals.is_empty());
    }

    #[test]
    fn each_non_ascii_string_becomes_a_literal_with_the_text_after_it() {
        let (head, literals) = search_command("FROM \"joão\" TEXT \"reunião\" UNSEEN").unwrap();
        assert_eq!(head, "UID SEARCH CHARSET UTF-8 FROM ");
        assert_eq!(
            literals,
            [
                ("joão".as_bytes().to_vec(), " TEXT ".to_string()),
                ("reunião".as_bytes().to_vec(), " UNSEEN".to_string())
            ]
        );
    }

    #[tokio::test]
    async fn an_empty_uid_set_never_reaches_the_server() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |_| {
                vec!["{tag} BAD an empty set is no sequence set".into()]
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let signed_in = seen(&log).len();
        let none = UidSet::new();
        assert!(conn.flags("INBOX", &none, None).await.unwrap().is_empty());
        assert!(
            conn.flags("INBOX", &none, Some(9))
                .await
                .unwrap()
                .is_empty()
        );
        assert!(conn.headers("INBOX", &none).await.unwrap().is_empty());
        conn.store("INBOX", &none, true, &["\\Seen".to_string()])
            .await
            .unwrap();
        assert_eq!(conn.move_to("INBOX", &none, "Archive").await.unwrap(), None);
        assert_eq!(conn.copy_to("INBOX", &none, "Archive").await.unwrap(), None);
        conn.expunge("INBOX", &none).await.unwrap();
        assert_eq!(seen(&log)[signed_in..], [] as [String; 0]);
    }

    #[tokio::test]
    async fn select_since_leaves_out_an_empty_set_of_known_uids() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let since = Since {
            uidvalidity: 7,
            modseq: 80,
            known: Some(UidSet::new()),
        };
        conn.select("INBOX", Some(&since)).await.unwrap();
        assert!(seen(&log).contains(&"SELECT \"INBOX\" (QRESYNC (7 80))".to_string()));
    }

    /// A multipart BODYSTRUCTURE `levels` parentheses deep.
    fn nested_structure(levels: usize) -> String {
        let leaf = "(\"text\" \"plain\" NIL NIL NIL \"7bit\" 5 1)";
        format!(
            "* 2 FETCH (UID 5 BODYSTRUCTURE {}{leaf}{})",
            "(".repeat(levels - 1),
            " \"mixed\")".repeat(levels - 1)
        )
    }

    /// Runs `test` on an 8 MiB stack, what `mailrs_sync::WORKER_STACK`
    /// gives each thread that runs this client, so an answer that makes
    /// imap-proto recurse too deep crashes the test binary instead of
    /// passing. A debug build of imap-proto 0.17 parses only 59 levels in
    /// Tokio's default 2 MiB, below the cap; a release build parses 371.
    fn on_a_small_stack<F: std::future::Future<Output = ()>>(
        test: impl FnOnce() -> F + Send + 'static,
    ) {
        std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap()
                    .block_on(test())
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// A connection whose server answers `UID FETCH 5 (UID BODYSTRUCTURE)`
    /// with `lines`, then OK.
    async fn answering_structure(lines: Vec<String>) -> Conn<tokio::io::DuplexStream> {
        let stream = pipe(
            GREETING,
            server(ALL, log(), move |command| match command {
                c if c.starts_with("SELECT") => selected(),
                "UID FETCH 5 (UID BODYSTRUCTURE)" => {
                    let mut answer = lines.clone();
                    answer.push("{tag} OK".into());
                    answer
                }
                _ => vec!["{tag} OK".into()],
            }),
        );
        Conn::login(stream, false, &ann()).await.unwrap()
    }

    /// imap-proto parses nested lists by recursion and async-imap parses
    /// whatever arrives, so without the cap this answer overflows the
    /// stack before any depth check of this crate runs.
    #[test]
    fn a_structure_nested_past_the_cap_fails_without_overflowing_the_stack() {
        on_a_small_stack(|| async {
            // One level for the FETCH list itself.
            let at_cap = nested_structure(crate::guard::MAX_NESTING - 1);
            let mut conn = answering_structure(vec![at_cap]).await;
            assert!(conn.structure("INBOX", 5).await.unwrap().is_some());
            let mut conn = answering_structure(vec![nested_structure(10_000)]).await;
            let err = conn.structure("INBOX", 5).await.err();
            assert!(matches!(err, Some(ImapError::Protocol(_))), "{err:?}");
        });
    }

    /// Each first line ends in what the cap could take for a literal and
    /// imap-proto reads as text, so without the refusal the deep line
    /// after it reaches the parser uncounted.
    #[test]
    fn a_deep_line_behind_a_status_line_literal_is_refused() {
        on_a_small_stack(|| async {
            let hiding = [
                vec![format!("{} OK x{{200000}}", "A".repeat(30))],
                vec!["* OK [BADCHARSET ({4}".into(), "AAAA)] x{200000}".into()],
                vec!["+ [BADCHARSET ({4}".into(), "AAAA)] x{200000}".into()],
            ];
            for mut lines in hiding {
                let first = lines[0].clone();
                lines.push(nested_structure(10_000));
                let mut conn = answering_structure(lines).await;
                let err = conn.structure("INBOX", 5).await.err();
                assert!(
                    matches!(err, Some(ImapError::Protocol(_))),
                    "{first}: {err:?}"
                );
            }
        });
    }

    /// A structure as a mail client meets one: an alternative inside a
    /// mixed, a PDF whose quoted name holds parentheses and quotes, and a
    /// forwarded message whose subject is a literal full of parentheses.
    #[test]
    fn a_realistic_structure_passes_the_cap() {
        on_a_small_stack(|| async {
            let lines = vec![
                concat!(
                    "* 12 FETCH (UID 5 BODYSTRUCTURE (",
                    "((\"text\" \"plain\" (\"charset\" \"utf-8\") NIL NIL \"quoted-printable\" 1204 31 NIL NIL NIL NIL)",
                    "(\"text\" \"html\" (\"charset\" \"utf-8\") NIL NIL \"quoted-printable\" 5120 104 NIL NIL NIL NIL)",
                    " \"alternative\" (\"boundary\" \"b2\") NIL NIL NIL)",
                    "(\"application\" \"pdf\" (\"name\" \"Invoice (final) \\\"v2\\\".pdf\") NIL NIL \"base64\" 88422 NIL",
                    " (\"attachment\" (\"filename\" \"Invoice (final) \\\"v2\\\".pdf\" \"size\" \"64620\")) NIL NIL)",
                    "(\"message\" \"rfc822\" NIL NIL NIL \"7bit\" 3000 (\"Mon, 7 Feb 2026 10:00:00 +0000\" {12}",
                )
                .to_string(),
                concat!(
                    "Subj ((((( ) ((\"Ann (work)\" NIL \"ann\" \"example.com\")) ((\"Ann\" NIL \"ann\" \"example.com\"))",
                    " ((\"Ann\" NIL \"ann\" \"example.com\")) ((NIL NIL \"bob\" \"example.com\")) NIL NIL NIL \"<x@y>\")",
                    " (\"text\" \"plain\" (\"charset\" \"us-ascii\") NIL NIL \"7bit\" 10 1 NIL NIL NIL NIL) 40 NIL",
                    " (\"attachment\" (\"filename\" \"fwd (1).eml\")) NIL NIL)",
                    " \"mixed\" (\"boundary\" \"b1\") NIL (\"en\") NIL))",
                )
                .to_string(),
            ];
            let mut conn = answering_structure(lines).await;
            let structure = conn.structure("INBOX", 5).await.unwrap().unwrap();
            assert_eq!(structure.root.mime_type, "multipart/mixed");
            assert_eq!(structure.root.children.len(), 3);
        });
    }

    #[tokio::test]
    async fn an_answer_tagged_for_another_command_is_a_protocol_error() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                "NOOP" => vec!["A9999 OK not yours".into()],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        // Read as news, the stray answer would leave the client waiting for
        // its own tag forever.
        let answer = tokio::time::timeout(Duration::from_secs(5), conn.noop()).await;
        assert!(
            matches!(answer, Ok(Err(ImapError::Protocol(_)))),
            "{answer:?}"
        );
    }

    #[test]
    fn a_line_break_in_a_search_string_goes_inside_a_literal() {
        let (head, literals) = search_command("FROM \"x\r\nA9 DELETE INBOX\r\n\"").unwrap();
        assert_eq!(head, "UID SEARCH CHARSET UTF-8 FROM ");
        assert_eq!(
            literals,
            [(b"x\r\nA9 DELETE INBOX\r\n".to_vec(), String::new())]
        );
    }

    #[test]
    fn a_line_break_outside_quotes_or_a_nul_anywhere_is_refused() {
        for keys in ["ALL\r\nA9 DELETE INBOX", "ALL\nX", "FROM \"a\0b\"", "ALL\0"] {
            assert!(
                matches!(search_command(keys), Err(ImapError::Invalid(_))),
                "{keys:?}"
            );
        }
    }

    #[tokio::test]
    async fn an_injected_search_sends_one_command() {
        let log = log();
        let stream = pipe(
            GREETING,
            server(ALL, log.clone(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID SEARCH") => vec!["* SEARCH".into(), "{tag} OK".into()],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        conn.search("INBOX", "FROM \"x\r\nA9 DELETE INBOX\r\n\"")
            .await
            .unwrap();
        let commands = seen(&log);
        assert!(
            !commands.iter().any(|c| c.starts_with("DELETE")),
            "{commands:?}"
        );
        assert!(
            commands.contains(
                &"UID SEARCH CHARSET UTF-8 FROM {20}x\r\nA9 DELETE INBOX\r\n".to_string()
            )
        );
    }

    /// A phone that marks 1,500 messages read sends a FETCH about each to
    /// every connection with the mailbox open. The next command reads them
    /// and keeps none, so they cost it nothing but bytes.
    #[tokio::test]
    async fn news_about_other_messages_does_not_count_against_a_command() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID FETCH 5") => {
                    let mut lines: Vec<String> = (0..1_500)
                        .map(|n| format!("* {} FETCH (UID {} FLAGS (\\Seen))", n + 1, n + 100))
                        .collect();
                    lines.push("* 1 FETCH (UID 5 BODY[] {5}".into());
                    lines.push("hello)".into());
                    lines.push("{tag} OK".into());
                    lines
                }
                c if c.starts_with("UID FETCH") => {
                    let mut lines: Vec<String> = (0..1_500)
                        .map(|n| format!("* {} FETCH (UID {} FLAGS (\\Seen))", n + 1, n + 100))
                        .collect();
                    lines.push("{tag} OK".into());
                    lines
                }
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let body = conn.body("INBOX", 5, "").await.unwrap();
        assert_eq!(body.as_deref(), Some(&b"hello"[..]));
        let flags = conn.flags("INBOX", &UidSet::from_uids([1]), None).await;
        assert_eq!(flags, Ok(Vec::new()));
        conn.noop().await.unwrap();
    }

    /// What a command keeps is capped: an open-ended fetch keeps at most
    /// [`crate::parse::MAX_ANSWERS`] messages.
    #[tokio::test]
    async fn a_command_that_keeps_too_many_answers_is_refused() {
        let most = crate::parse::MAX_ANSWERS;
        let stream = pipe(
            GREETING,
            server(ALL, log(), move |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID FETCH") => {
                    let mut lines: Vec<String> = (1..=most + 1)
                        .map(|uid| format!("* 1 FETCH (UID {uid} FLAGS ())"))
                        .collect();
                    lines.push("{tag} OK".into());
                    lines
                }
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let err = conn.flags("INBOX", &UidSet::from_uid(1), None).await.err();
        assert!(matches!(err, Some(ImapError::Protocol(_))), "{err:?}");
    }

    #[tokio::test]
    async fn a_large_body_comes_back_whole() {
        let body: String = (0..200_000u32)
            .map(|i| char::from(b'a' + (i % 26) as u8))
            .collect();
        let answer = body.clone();
        let stream = pipe(
            GREETING,
            server(ALL, log(), move |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID FETCH 5") => vec![
                    format!("* 2 FETCH (UID 5 BODY[] {{{}}}", answer.len()),
                    format!("{answer})"),
                    // News about another message in the same read.
                    "* 3 EXISTS".into(),
                    "{tag} OK".into(),
                ],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let fetched = conn.body("INBOX", 5, "").await.unwrap().unwrap();
        assert_eq!(fetched, body.as_bytes());
        conn.noop().await.unwrap();
    }

    #[tokio::test]
    async fn a_search_of_200_000_uids_comes_back_whole() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID SEARCH") => {
                    let uids: Vec<String> = (1..=200_000).map(|u| u.to_string()).collect();
                    vec![format!("* SEARCH {}", uids.join(" ")), "{tag} OK".into()]
                }
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let uids = conn.search("INBOX", "ALL").await.unwrap();
        assert_eq!(uids.len(), 200_000);
        assert_eq!(uids.last(), Some(&200_000));
    }

    #[tokio::test]
    async fn a_literal_larger_than_the_commands_budget_is_refused_before_it_arrives() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                // 64 MiB announced during a command that may bring 32 MiB;
                // three bytes follow, then nothing.
                c if c.starts_with("UID FETCH") => {
                    vec!["* 1 FETCH (UID 1 BODY[] {67108864}".into(), "abc".into()]
                }
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let answer = tokio::time::timeout(
            Duration::from_secs(5),
            conn.flags("INBOX", &UidSet::from_uids([1]), None),
        )
        .await;
        assert!(
            matches!(answer, Ok(Err(ImapError::Protocol(_)))),
            "{answer:?}"
        );
    }

    /// Only a SEARCH command's answer may run past the line cap: a line
    /// opened with `* SEARCH` during a flags fetch is refused at the cap
    /// like any other, instead of costing the parser the square of its
    /// length.
    #[tokio::test]
    async fn a_search_line_during_another_command_keeps_the_line_cap() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID FETCH") => vec![
                    format!("* SEARCH{}", " 1".repeat(1 << 20)),
                    "{tag} OK".into(),
                ],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let err = conn
            .flags("INBOX", &UidSet::from_uids([1]), None)
            .await
            .err();
        assert!(matches!(err, Some(ImapError::Protocol(_))), "{err:?}");
    }

    /// A message of 500 attachments has a BODYSTRUCTURE of about 150 KB,
    /// which the line cap lets through and the reader parses whole.
    #[tokio::test]
    async fn a_structure_of_five_hundred_attachments_comes_back_whole() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID FETCH") => vec![
                    crate::testing::structure_of_attachments(500)
                        .trim_end()
                        .to_string(),
                    "{tag} OK".into(),
                ],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let structure = conn.structure("INBOX", 1).await.unwrap().unwrap();
        assert_eq!(structure.root.mime_type, "multipart/mixed");
        assert_eq!(structure.root.children.len(), 500);
    }

    /// A SELECT and a SEARCH run on 4 MiB each, so a literal of 5 MiB
    /// announced in either answer is refused at its announcement, where
    /// a flags fetch would take it.
    #[tokio::test]
    async fn select_and_search_refuse_a_literal_past_their_own_budgets() {
        let announce = || {
            vec![
                "* 1 FETCH (UID 1 BODY[] {5242880}".to_string(),
                "abc".into(),
            ]
        };
        let in_select = pipe(
            GREETING,
            server(ALL, log(), move |command| match command {
                c if c.starts_with("SELECT") => announce(),
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(in_select, false, &ann()).await.unwrap();
        let answer = tokio::time::timeout(Duration::from_secs(5), conn.select("INBOX", None)).await;
        assert!(
            matches!(answer, Ok(Err(ImapError::Protocol(_)))),
            "{answer:?}"
        );
        let in_search = pipe(
            GREETING,
            server(ALL, log(), move |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID SEARCH") => announce(),
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(in_search, false, &ann()).await.unwrap();
        let answer =
            tokio::time::timeout(Duration::from_secs(5), conn.search("INBOX", "ALL")).await;
        assert!(
            matches!(answer, Ok(Err(ImapError::Protocol(_)))),
            "{answer:?}"
        );
    }

    #[tokio::test]
    async fn idle_refuses_a_literal_past_its_small_budget() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                "IDLE" => vec!["* 1 FETCH (UID 1 BODY[] {8388608}".into(), "abc".into()],
                _ => vec!["{tag} OK".into()],
            }),
        );
        let conn = Conn::login(stream, false, &ann()).await.unwrap();
        let answer = tokio::time::timeout(
            Duration::from_secs(5),
            conn.idle("INBOX", Duration::from_secs(60)),
        )
        .await
        .map(|result| result.err());
        assert!(
            matches!(answer, Ok(Some(ImapError::Protocol(_)))),
            "{answer:?}"
        );
    }

    #[tokio::test]
    async fn a_flags_answer_past_the_flag_cap_is_a_protocol_error() {
        let stream = pipe(
            GREETING,
            server(ALL, log(), |command| match command {
                c if c.starts_with("SELECT") => selected(),
                c if c.starts_with("UID FETCH") => {
                    let flags: Vec<String> = (0..=crate::parse::MAX_FLAGS)
                        .map(|i| format!("k{i}"))
                        .collect();
                    vec![
                        format!("* 1 FETCH (UID 1 FLAGS ({}))", flags.join(" ")),
                        "{tag} OK".into(),
                    ]
                }
                _ => vec!["{tag} OK".into()],
            }),
        );
        let mut conn = Conn::login(stream, false, &ann()).await.unwrap();
        let err = conn
            .flags("INBOX", &UidSet::from_uids([1]), None)
            .await
            .err();
        assert!(matches!(err, Some(ImapError::Protocol(_))), "{err:?}");
    }
}
