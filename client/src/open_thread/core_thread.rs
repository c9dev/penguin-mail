//! The thread run's store and server calls over the core, which the GTK
//! window and the Mac app share: the half of [`Effects`](super::run::Effects)
//! that reads and fetches the thread, with nothing of either window in
//! it. Each frontend answers the rest of the port, the changes to what it
//! shows, itself.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use mailrs_domain::invitation::{Invitation, When};
use mailrs_domain::translate::gettext;
use mailrs_domain::{AccountId, EpochMillis, FlagColor, MessageBody, MessageMeta};
use mailrs_store::calendar::CalendarScope;
use mailrs_store::outbox::Queued;
use mailrs_store::{known_senders, messages, privacy, threads, unsubscribes};
use mailrs_sync::{Opened, Spot};

use super::loose::{self, Parsed};
use super::run::Stored;
use super::{Cleaned, ToClean};
use crate::assistant;
use crate::core::{Core, Sync};
use crate::invitation::AddTo;
use crate::invitation::strip::{self, Strip};
use crate::protection::run::Installed;
use crate::protection::{Engine, Read};
use crate::sender_warning::{self, Judged, Received};
use crate::settings::{Feature, Settings};
use crate::translation;
use crate::wanted::Answer;
use crate::{pgp, smime};

/// Bodies fetched at once when a thread opens. Each one is a 60-unit Gmail
/// call and an account may spend 6,000 units a minute.
pub const BODY_FETCHES: usize = 10;

/// The core, as the thread run reads and fetches through it.
pub struct CoreThread(Rc<Core>);

impl CoreThread {
    pub fn new(core: Rc<Core>) -> CoreThread {
        CoreThread(core)
    }

    fn sync(&self, account_id: AccountId) -> Result<Arc<Sync>, String> {
        self.0
            .account(account_id)
            .ok_or_else(|| "the account has stopped syncing".to_string())
    }

    /// The thread's messages and cached bodies, from the store.
    pub fn stored(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<Stored, String>> {
        Box::pin(async move {
            self.0
                .read(move |c| {
                    let messages = messages::thread_messages(c, account_id, &thread_id)?;
                    let mut bodies = HashMap::new();
                    for meta in &messages {
                        if let Some(body) = read_cached_body(c, account_id, &meta.id)? {
                            bodies.insert(meta.id.clone(), body);
                        }
                    }
                    // The banner offers to leave the newest message's
                    // list, so that sender is the one to look up.
                    let sender = messages.iter().rev().find_map(|m| m.from.as_ref());
                    let left = match sender {
                        Some(from) => unsubscribes::left(c, account_id, &from.email)?.is_some(),
                        None => false,
                    };
                    Ok(Stored {
                        messages,
                        bodies,
                        left,
                    })
                })
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// Stores the whole thread, from the server.
    pub fn ensure_thread(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<(), String>> {
        Box::pin(async move {
            let sync = self.sync(account_id)?;
            self.0
                .call_for(
                    account_id,
                    async move { sync.open_thread(&thread_id).await },
                )
                .await
                .map(|_| ())
                .map_err(|err| err.to_string())
        })
    }

    /// The thread's messages as the store has them now.
    pub fn thread_messages(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<Vec<MessageMeta>, String>> {
        Box::pin(async move {
            self.0
                .read(move |c| messages::thread_messages(c, account_id, &thread_id))
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// Fetches these bodies.
    pub fn bodies(
        &self,
        account_id: AccountId,
        message_ids: Vec<String>,
    ) -> Answer<'_, Vec<(String, Result<MessageBody, String>)>> {
        Box::pin(async move {
            let Ok(sync) = self.sync(account_id) else {
                return Vec::new();
            };
            // A long thread would otherwise fire one Gmail call per message
            // at once, and 30 of them at 60 units each is most of 20 seconds'
            // budget. An IMAP account fetches the small bodies together.
            let asked = message_ids.clone();
            let fetched = self
                .0
                .call_for(account_id, async move {
                    Ok::<_, mailrs_sync::SyncError>(
                        sync.bodies_with_delivery(&asked, BODY_FETCHES).await,
                    )
                })
                .await;
            match fetched {
                Ok(bodies) => bodies
                    .into_iter()
                    .map(|(id, body)| (id, body.map_err(|err| err.to_string())))
                    .collect(),
                Err(err) => {
                    let reason = err.to_string();
                    message_ids
                        .into_iter()
                        .map(|id| (id, Err(reason.clone())))
                        .collect()
                }
            }
        })
    }

    /// Cleans on a worker thread. Forty newsletters take the window's
    /// thread tens of milliseconds, during which the window would not
    /// draw. A body this fails to clean comes back as a failed copy,
    /// which the page draws as its text, so it does not stay loading.
    pub fn clean(&self, html: ToClean) -> Answer<'_, HashMap<String, Cleaned>> {
        Box::pin(async move {
            if html.is_empty() {
                return HashMap::new();
            }
            let failed = html.stand_ins();
            self.0
                .call(async move { tokio::task::spawn_blocking(move || html.clean()).await })
                .await
                .unwrap_or_else(|err| {
                    tracing::warn!(error = %err, "could not clean the bodies away from the window");
                    failed.failures()
                })
        })
    }

    /// Reads a loose message's bytes away from the window.
    pub fn parse_loose(&self, raw: Arc<Vec<u8>>) -> Answer<'_, Parsed> {
        Box::pin(async move {
            let shared = Arc::clone(&raw);
            self.0
                .call(
                    async move { tokio::task::spawn_blocking(move || loose::parse(&shared)).await },
                )
                .await
                .unwrap_or_else(|err| {
                    tracing::warn!(error = %err, "could not read the message away from the window");
                    loose::parse(&raw)
                })
        })
    }

    /// The flag colour the store holds for the thread.
    pub fn flag_color(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<Option<FlagColor>, String>> {
        Box::pin(async move {
            self.0
                .read(move |c| threads::get_thread(c, account_id, &thread_id))
                .await
                .map(|summary| summary.and_then(|s| s.flag_color))
                .map_err(|err| err.to_string())
        })
    }

    /// The queued message the outbox holds under this row id.
    pub fn queued(&self, id: i64) -> Answer<'_, Result<Option<Queued>, String>> {
        let outbox = self.0.outbox();
        Box::pin(async move {
            self.0
                .call(async move { outbox.find(id).await })
                .await
                .map_err(|err| err.to_string())
        })
    }
}

fn read_cached_body(
    c: &rusqlite::Connection,
    account_id: AccountId,
    message_id: &str,
) -> mailrs_store::Result<Option<MessageBody>> {
    // Readers cannot write, so this leaves the access time alone; the body
    // fetch that follows records the access.
    // Keep old cached text visible while the thread run fills delivery headers.
    mailrs_store::bodies::peek_body(c, account_id, message_id)
}

/// What the run asks the account about read receipts, and what it asks a
/// model to translate, which both windows answer the same way.
impl CoreThread {
    /// Whether the receipt the message asks for was answered. Not
    /// connected yet counts as answered: ask later rather than twice.
    pub fn receipt_answered(
        &self,
        account_id: AccountId,
        message_id: String,
    ) -> Answer<'_, Result<bool, String>> {
        Box::pin(async move {
            let Some(sync) = self.0.account(account_id) else {
                return Ok(true);
            };
            // A receipt nobody answered still needs an address of the
            // account's that the mail came to, or the card would offer one
            // from another address; such a message counts as settled.
            self.0
                .call_for(account_id, async move {
                    sync.receipt_open(&message_id).await.map(|open| !open)
                })
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// The sender warnings for `received`, from the store.
    pub fn warnings(
        &self,
        account_id: AccountId,
        own: Vec<String>,
        received: Vec<Received>,
    ) -> Answer<'_, Result<Judged, String>> {
        Box::pin(async move {
            self.0
                .read(move |c| {
                    Ok(Judged {
                        warnings: sender_warning::of_thread(c, account_id, &own, &received)?,
                        counting: mailrs_store::contacts::counting(c)?,
                    })
                })
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// Keeps that the person knows `address`, or takes that back.
    pub fn know_sender(&self, address: String, known: bool) -> Answer<'_, Result<(), String>> {
        Box::pin(async move {
            let now = chrono::Utc::now().timestamp_millis();
            self.0
                .write(move |c| match known {
                    true => known_senders::add(c, &address, now),
                    false => known_senders::forget(c, &address),
                })
                .await
                .map_err(|err| err.to_string())
        })
    }

    pub fn pictures_seen(
        &self,
        account_id: AccountId,
        held: Vec<String>,
        loaded: Vec<String>,
    ) -> Answer<'_, ()> {
        Box::pin(async move {
            let counted = self
                .0
                .write(move |c| {
                    for id in &held {
                        privacy::pictures_held(c, account_id, id)?;
                    }
                    for id in &loaded {
                        privacy::pictures_loaded(c, account_id, id)?;
                    }
                    Ok(())
                })
                .await;
            if let Err(err) = counted {
                tracing::debug!(error = %err, "could not count the pictures held back");
            }
        })
    }

    pub fn receipt_kept(&self, account_id: AccountId, message_id: String) -> Answer<'_, ()> {
        Box::pin(async move {
            let counted = self
                .0
                .write(move |c| privacy::receipt_declined(c, account_id, &message_id))
                .await;
            if let Err(err) = counted {
                tracing::debug!(error = %err, "could not count the receipt kept back");
            }
        })
    }

    /// Sends the receipt, or declines to, and records which.
    pub fn answer_receipt(
        &self,
        account_id: AccountId,
        message_id: String,
        send: bool,
    ) -> Answer<'_, Result<(), String>> {
        Box::pin(async move {
            let sync = self
                .0
                .account(account_id)
                .ok_or_else(|| gettext("The account is not connected yet."))?;
            self.0
                .call_for(account_id, async move {
                    sync.answer_receipt(&message_id, send).await
                })
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// Everyone a message was sent to, from the copy in Sent mail.
    pub fn sent_recipients(
        &self,
        account_id: AccountId,
        rfc822_msgid: String,
    ) -> Answer<'_, Result<Vec<String>, String>> {
        Box::pin(async move {
            self.0
                .read(move |c| messages::sent_copies(c, account_id, &rfc822_msgid))
                .await
                .map(|copies| {
                    copies
                        .into_iter()
                        .flat_map(|copy| copy.to.into_iter().chain(copy.cc))
                        .map(|address| address.email)
                        .collect()
                })
                .map_err(|err| err.to_string())
        })
    }

    /// Where a message's words would go for translation, or why there is
    /// nowhere, in the words the card shows.
    pub fn translation_destination(settings: &Settings) -> Result<String, String> {
        assistant::model_for(&settings.ai, Feature::Translation)
            .map(|config| translation::goes_to(&config))
    }

    /// Sends the pieces to the translation model and reads the answers
    /// back.
    pub fn translate(
        &self,
        settings: &Settings,
        into: String,
        pieces: Vec<String>,
    ) -> Answer<'_, Result<Vec<Option<String>>, String>> {
        let chosen = assistant::model_for(&settings.ai, Feature::Translation)
            .map(|config| (config, settings.ai.translation_reasoning));
        Box::pin(async move {
            let (config, reasoning) = chosen?;
            self.0
                .call(async move {
                    let pieces: Vec<&str> = pieces.iter().map(String::as_str).collect();
                    translation::ask(config, &into, &pieces, reasoning)
                        .await
                        .map_err(anyhow::Error::msg)
                })
                .await
                .map_err(|err| err.to_string())
        })
    }
}

/// What the engine run asks of the account and of gpg, which both windows
/// answer the same way. Every `gpg` and `gpgsm` run here goes through the
/// core, whose programs never ask for a passphrase unless the person
/// decrypts.
impl CoreThread {
    /// The engines this computer has.
    pub fn installed(&self) -> Installed {
        Installed {
            pgp: self.0.has_gpg(),
            smime: self.0.has_gpgsm(),
        }
    }

    /// The message as it was sent, from the account. A loose message is
    /// its own bytes, which the window finds before it asks here.
    pub fn raw_message(
        &self,
        account_id: AccountId,
        message_id: String,
    ) -> Answer<'_, Result<Arc<Vec<u8>>, String>> {
        Box::pin(async move {
            let sync = self
                .0
                .account(account_id)
                .ok_or_else(|| "the account has stopped syncing".to_string())?;
            self.0
                .call_for(
                    account_id,
                    async move { sync.raw_message(&message_id).await },
                )
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// Runs the call the message needs against the person's gpg or gpgsm,
    /// which may hold a pinentry in front of them for as long as they take
    /// to type.
    pub fn ask_engine(
        &self,
        opening: Engine,
        raw: Arc<Vec<u8>>,
        body: MessageBody,
    ) -> Answer<'_, Result<Read, String>> {
        Box::pin(async move {
            match opening {
                Engine::Pgp(opening) => {
                    self.0
                        .gpg(move |pgp| Ok(pgp::read(pgp, opening, &raw, &body)))
                        .await
                }
                Engine::Smime(opening) => {
                    self.0
                        .gpgsm(move |smime| Ok(smime::read(smime, opening, &raw, &body)))
                        .await
                }
            }
            .map_err(|err| err.to_string())
        })
    }

    /// What the engine said about this message earlier in the run, while
    /// the keyring it read against has not changed since.
    pub fn remembered(
        &self,
        opening: Engine,
        account_id: AccountId,
        message_id: &str,
    ) -> Option<Read> {
        let keyring = self.0.keyring_stamp(opening);
        self.0
            .verdicts
            .borrow()
            .get(account_id, message_id, keyring)
    }

    /// Keeps what the engine said about a message that arrived in the clear.
    pub fn remember(
        &self,
        opening: Engine,
        account_id: AccountId,
        message_id: String,
        read: &Read,
    ) {
        let keyring = self.0.keyring_stamp(opening);
        self.0
            .verdicts
            .borrow_mut()
            .keep(account_id, message_id, keyring, read);
    }
}

/// What the invitation card asks of the calendar, which both windows
/// answer the same way.
impl CoreThread {
    /// Reads the invitation in `ics` against the account's calendar.
    pub fn open_invitation(
        &self,
        account_id: AccountId,
        message_id: String,
        ics: String,
    ) -> Answer<'_, Result<Option<Opened>, String>> {
        let invitations = self.0.invitations();
        Box::pin(async move {
            self.0
                .call_for(account_id, async move {
                    invitations
                        .open(account_id, &message_id, &ics, mailrs_sync::now_millis())
                        .await
                })
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// What else the person has on while the event runs.
    pub fn busy(
        &self,
        account_id: AccountId,
        invitation: Invitation,
    ) -> Answer<'_, Result<Vec<String>, String>> {
        let invitations = self.0.invitations();
        Box::pin(async move {
            self.0
                .call_for(account_id, async move {
                    invitations.busy(account_id, &invitation).await
                })
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// How a repeating event runs.
    pub fn series(
        &self,
        account_id: AccountId,
        invitation: Invitation,
    ) -> Answer<'_, Result<Option<String>, String>> {
        let invitations = self.0.invitations();
        Box::pin(async move {
            self.0
                .call_for(account_id, async move {
                    invitations
                        .series(account_id, &invitation, mailrs_sync::now_millis())
                        .await
                })
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// The calendars the account's file events can go on. `usable` says the
    /// account has a calendar and has not withheld it; without one the card
    /// hands the file to the desktop.
    pub fn add_targets(
        &self,
        account_id: AccountId,
        usable: bool,
    ) -> Answer<'_, Result<Vec<AddTo>, String>> {
        let calendar = self.0.calendar();
        Box::pin(async move {
            if !usable {
                return Ok(Vec::new());
            }
            let listed = self
                .0
                .call_for(
                    account_id,
                    async move { calendar.calendars(account_id).await },
                )
                .await
                .map_err(|err| err.to_string())?;
            Ok(match listed {
                mailrs_sync::Permitted::Done(list) => {
                    crate::invitation::card::targets_of(account_id, list, None)
                }
                mailrs_sync::Permitted::NeedsPermission => Vec::new(),
            })
        })
    }

    /// Where the event sits in the calendar's copy.
    pub fn on_calendar(
        &self,
        account_id: AccountId,
        invitation: Invitation,
    ) -> Answer<'_, Result<Option<Spot>, String>> {
        let invitations = self.0.invitations();
        Box::pin(async move {
            self.0
                .call_for(account_id, async move {
                    invitations
                        .on_calendar(account_id, &invitation, mailrs_sync::now_millis())
                        .await
                })
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// The hours around the event, from the calendar's copy.
    pub fn strip(
        &self,
        account_id: AccountId,
        invitation: Invitation,
        at: Option<EpochMillis>,
    ) -> Answer<'_, Result<Option<Strip>, String>> {
        Box::pin(async move {
            let Some(When::At { starts_at, ends_at }) = invitation.when else {
                return Ok(None);
            };
            // An invitation with no end runs an hour, as the clash line
            // assumes. A series keeps its length on the occurrence the
            // calendar found.
            let length = ends_at.unwrap_or(starts_at + 3_600_000) - starts_at;
            let start = at.unwrap_or(starts_at);
            let end = start + length;
            let Some(span) = strip::window(start, &chrono::Local) else {
                return Ok(None);
            };
            let read = (span.0.min(start), span.1.max(end));
            let found = self
                .0
                .read(move |c| {
                    if !mailrs_store::calendar::synced(c, account_id)? {
                        return Ok(None);
                    }
                    let around = mailrs_store::calendar::occurrences(
                        c,
                        &[account_id],
                        read.0,
                        read.1,
                        CalendarScope::Owned,
                    )?;
                    let colours: HashMap<String, String> =
                        mailrs_store::calendar::calendars(c, account_id)?
                            .into_iter()
                            .map(|calendar| (calendar.id, calendar.color))
                            .collect();
                    Ok(Some((around, colours)))
                })
                .await
                .map_err(|err| err.to_string())?;
            Ok(found.map(|(around, colours)| {
                let asked = strip::Asked {
                    uid: &invitation.uid,
                    start,
                    end,
                };
                strip::build(&asked, span, &around, &colours, &chrono::Local)
            }))
        })
    }
}

/// The booking and account cards of a thread, which both windows read
/// the same way.
impl CoreThread {
    /// The cards for the messages of the thread. `reader` is where the
    /// assistant would read a message that carries no markup, which the
    /// card names when it asks. Not connected yet: the cards come once it is.
    pub fn bookings(
        &self,
        account_id: AccountId,
        thread_id: String,
        bodies: Vec<(String, Arc<MessageBody>)>,
        reader: Option<String>,
    ) -> Answer<'_, Result<super::run::BookingCards, String>> {
        Box::pin(async move {
            let Some(sync) = self.0.account(account_id) else {
                return Ok(None);
            };
            // A boarding pass or ticket the message attaches, by its place
            // among the attachments.
            let files: HashMap<String, usize> = bodies
                .iter()
                .filter_map(|(id, body)| {
                    let at = body
                        .attachments
                        .iter()
                        .position(|a| mailrs_domain::booking::is_boarding_file(&a.filename))?;
                    Some((id.clone(), at))
                })
                .collect();
            let found = self
                .0
                .call_for(account_id, async move {
                    sync.open_bookings(&thread_id, bodies).await
                })
                .await
                .map_err(|err| err.to_string())?;
            Ok(found.map(|(message, rows)| {
                let file = files.get(&message).map(|at| (message.clone(), *at));
                let cards = rows
                    .into_iter()
                    .map(|row| crate::render::cards::Card {
                        id: row.id,
                        booking: row.booking,
                        file: file.clone(),
                        synced: row.synced,
                        reader: reader.clone(),
                        status: row.status,
                    })
                    .collect();
                (message, cards)
            }))
        })
    }
}
