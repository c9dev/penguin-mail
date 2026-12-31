//! Mail actions: operations applied to the store at once and to the
//! server after.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Duration;

use futures::StreamExt;
use mailrs_domain::mailbox::keyword::SEEN;
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_domain::{
    AccountId, Applied, ChangeEvent, Location, MailSet, Memberships, Role, Target,
};
use mailrs_store::messages::Change;
use mailrs_store::{labels, mailboxes, messages, reminders, remote_refs, threads};

use super::store_mail::{Moves, Named};
use super::{AccountSync, FETCH_CONCURRENCY};
use crate::ops::{
    Roles, Tags, drop_protected, local_changes, moved_out_of, ops_for, reverse_changes,
    source_mailbox, split_keywords,
};
use crate::services::{Landed, Relocated, Unapplied};
use crate::{BackendError, MailOp, SyncError, TriageAction, backoff_delay, with_jitter};

/// Attempts per write before a triage gives up.
const WRITE_ATTEMPTS: u32 = 3;

impl AccountSync {
    /// Applies `action` to every message of a thread. The store changes first
    /// so the UI updates at once; Gmail follows. If Gmail refuses, the store
    /// goes back to its earlier labels and a `WriteFailed` event says so.
    /// The next history replay reconciles any messages Gmail did change.
    pub async fn triage_thread(
        &self,
        thread_id: &str,
        action: &TriageAction,
    ) -> Result<(), SyncError> {
        self.triage_all(&[Target::thread(self.account_id, thread_id)], action, None)
            .await
            .map(drop)
    }

    /// Erases the targets from Gmail and then from the store, and answers
    /// for each target in the order given. Gmail goes first because nothing
    /// can undo this: when it refuses, such as when the account has not
    /// granted the delete permission, the store keeps every row it had.
    ///
    /// The messages come from the store, or for a thread it lacks, from the
    /// Trash listing that showed the row; only a thread neither knows costs
    /// a `threads.get`. They then go out in one `batchDelete` per thousand,
    /// so erasing 200 listed conversations is one call of 50 units rather
    /// than 400 calls and 18,000 units. A target whose messages sat in a
    /// batch Gmail refused fails with that batch's error. An error in
    /// working out what to erase fails the whole call before Gmail is
    /// asked anything.
    pub async fn erase_all(
        &self,
        targets: &[Target],
    ) -> Result<Vec<Result<(), SyncError>>, SyncError> {
        // A server that cannot erase mail answers before anything is sent.
        if !self.mail.capabilities().delete_forever {
            return Err(BackendError::Unsupported.into());
        }
        let ids = self.erasable(targets).await?;
        let moves = self.mail.hold_moves().await;
        self.erase_ids(targets, ids, &moves, None).await
    }

    pub(super) async fn erase_ids(
        &self,
        targets: &[Target],
        ids: Vec<Vec<String>>,
        moves: &Moves<'_>,
        mailbox: Option<&str>,
    ) -> Result<Vec<Result<(), SyncError>>, SyncError> {
        let mut all: Vec<String> = ids.iter().flatten().cloned().collect();
        all.sort();
        all.dedup();
        let mut refused: BTreeMap<String, BackendError> = BTreeMap::new();
        let limit = self.mail.capabilities().batch_limit;
        let named = moves.named(&all).await?;
        let mut chunks = named.chunks(limit);
        while let Some(chunk) = chunks.next() {
            let results = match mailbox {
                Some(mailbox) => moves.destroy_checked(chunk, mailbox).await,
                None => match moves.apply(chunk, &[MailOp::Destroy]).await {
                    Ok(_) => vec![Ok(()); chunk.len()],
                    Err(Unapplied { taken, error, .. }) => (0..chunk.len())
                        .map(|at| {
                            if at < taken {
                                Ok(())
                            } else {
                                Err(error.clone())
                            }
                        })
                        .collect(),
                },
            };
            let needs_permission = results
                .iter()
                .any(|r| matches!(r, Err(BackendError::NeedsPermission)));
            refused.extend(chunk.iter().zip(results).filter_map(|(message, result)| {
                result.err().map(|error| (message.id().to_string(), error))
            }));
            // A missing permission stops later batches, but preserves deletions already made.
            if needs_permission {
                refused.extend(
                    chunks
                        .flatten()
                        .map(|m| (m.id().to_string(), BackendError::NeedsPermission)),
                );
                break;
            }
        }

        let erased: Vec<String> = all
            .iter()
            .filter(|id| !refused.contains_key(*id))
            .cloned()
            .collect();
        if !erased.is_empty() {
            let touched: BTreeSet<String> = targets
                .iter()
                .zip(&ids)
                .filter(|(_, ids)| ids.iter().any(|id| !refused.contains_key(id)))
                .map(|(t, _)| t.thread_id.clone())
                .collect();
            let (account_id, threads) = (self.account_id, touched.clone());
            let stored = self
                .db
                .write(move |c| {
                    let deletions: Vec<Change> = erased
                        .iter()
                        .map(|id| Change::Erase {
                            message_id: id.clone(),
                        })
                        .collect();
                    messages::apply(c, account_id, &deletions)?;
                    for thread in &threads {
                        // Nothing is left to remind anybody about.
                        if threads::get_thread(c, account_id, thread)?.is_none() {
                            reminders::remove(c, account_id, thread)?;
                        }
                    }
                    Ok(())
                })
                .await;
            self.forget_listed(&touched);
            if let Err(err) = stored {
                // Gmail has erased them, and the next history replay
                // takes them out of the store.
                tracing::warn!(error = %err, "erased at Gmail, but the store kept its copy");
            }
            self.emit_threads(touched);
        }
        Ok(ids
            .iter()
            .map(|ids| match ids.iter().find_map(|id| refused.get(id)) {
                _ if ids.is_empty() => Err(BackendError::NotFound.into()),
                Some(err) => Err(err.clone().into()),
                None => Ok(()),
            })
            .collect())
    }

    /// The ids each target names: from the store, else from what a search
    /// listed, else from Gmail, one `threads.get` per thread nothing here
    /// knows. An empty list means Gmail no longer has the thread.
    async fn erasable(&self, targets: &[Target]) -> Result<Vec<Vec<String>>, SyncError> {
        let wanted: Vec<(String, Option<String>)> = targets
            .iter()
            .map(|t| (t.thread_id.clone(), t.message_id.clone()))
            .collect();
        let mut ids = self.stored_ids(wanted.clone()).await?;
        let mut unknown: BTreeSet<String> = BTreeSet::new();
        for ((thread, only), found) in wanted.iter().zip(ids.iter_mut()) {
            if !found.is_empty() {
                continue;
            }
            match self.listed_ids(thread) {
                Some(listed) => found.extend(
                    listed
                        .into_iter()
                        .filter(|id| only.as_ref().is_none_or(|o| o == id)),
                ),
                None => {
                    unknown.insert(thread.clone());
                }
            }
        }
        if unknown.is_empty() {
            return Ok(ids);
        }
        // Neither the store nor a listing knows these threads, so fetch
        // them whole into the store and read them from there.
        self.ensure_threads(&unknown).await?;
        let again = self.stored_ids(wanted.clone()).await?;
        for (((thread, _), found), fetched) in wanted.iter().zip(ids.iter_mut()).zip(again) {
            if unknown.contains(thread) {
                *found = fetched;
            }
        }
        Ok(ids)
    }

    /// The stored ids of each thread, or of the one message named with it.
    async fn stored_ids(
        &self,
        wanted: Vec<(String, Option<String>)>,
    ) -> Result<Vec<Vec<String>>, SyncError> {
        let account_id = self.account_id;
        Ok(self
            .db
            .read(move |c| {
                let mut ids = Vec::with_capacity(wanted.len());
                for (thread, only) in &wanted {
                    ids.push(
                        messages::thread_messages(c, account_id, thread)?
                            .into_iter()
                            .filter(|m| only.as_ref().is_none_or(|id| &m.id == id))
                            .map(|m| m.id)
                            .collect::<Vec<String>>(),
                    );
                }
                Ok(ids)
            })
            .await?)
    }

    /// The account's tags, read from the store, where the last mailbox
    /// listing put them. A label account keeps none.
    pub(super) async fn tags(&self) -> Result<Tags, SyncError> {
        if !self.mail.capabilities().tags {
            return Ok(Tags::new());
        }
        let account_id = self.account_id;
        Ok(self
            .db
            .read(move |c| labels::tag_ids(c, account_id))
            .await?)
    }

    /// Applies `action` to every target at once, as the operations
    /// `ops_for` makes of it for this account. `from` is the place the
    /// person picked the mail from, if one; an action that takes mail out
    /// of a place names its own. See [`Self::change_all`].
    pub async fn triage_all(
        &self,
        targets: &[Target],
        action: &TriageAction,
        from: Option<&MailSet>,
    ) -> Result<Vec<Applied>, SyncError> {
        let mail = &self.mail;
        let set_of = |id: &str| mail.set_of(id);
        let tags = self.tags().await?;
        let ops = ops_for(action, &mail.capabilities(), &self.roles(), &tags, set_of)?;
        // With no Inbox to aim at, Untrash and Not Junk on imported mail
        // say which folder they take it out of.
        let emptied = match action {
            TriageAction::Untrash => Some(MailSet::Role(Role::Trash)),
            TriageAction::NotJunk => Some(MailSet::Role(Role::Junk)),
            _ => None,
        };
        let from = moved_out_of(action, &tags, set_of)
            .or_else(|| from.cloned())
            .or_else(|| emptied.filter(|_| self.services.is_place()));
        let what = self.describe_named(action).await;
        self.change_all(targets, &ops, &what, from.as_ref()).await
    }

    /// Whether `action` takes mail out of `place` on this account, which
    /// Run Rule Now needs to know before it acts. `Unsupported` when the
    /// account cannot do the action at all.
    pub async fn leaves(&self, action: &TriageAction, place: &MailSet) -> Result<bool, SyncError> {
        let mail = &self.mail;
        let (roles, tags) = (self.roles(), self.tags().await?);
        let ops = ops_for(action, &mail.capabilities(), &roles, &tags, |id| {
            mail.set_of(id)
        })?;
        let source = source_mailbox(place, &roles, &tags);
        Ok(ops.iter().any(|op| match op {
            MailOp::MoveToRole(_) | MailOp::MoveToMailbox(_) => true,
            MailOp::RemoveFromMailbox(id) => source.as_deref() == Some(id.as_str()),
            _ => false,
        }))
    }

    /// `action` in words, each server mailbox it names given by the name
    /// the store holds for it, or by its id where the store holds none.
    /// On IMAP that id is the server's raw mailbox name, in modified
    /// UTF-7, which a toast must never show as it is.
    async fn describe_named(&self, action: &TriageAction) -> String {
        let names_one = matches!(
            action,
            TriageAction::AddLabel(_) | TriageAction::RemoveLabel(_) | TriageAction::MoveTo(_)
        );
        if !names_one {
            return action.describe();
        }
        let account_id = self.account_id;
        let read = self
            .db
            .read(move |c| {
                let mut names: BTreeMap<String, String> = BTreeMap::new();
                for label in labels::list_labels(c, account_id)? {
                    names.entry(label.id).or_insert(label.name);
                }
                Ok(names)
            })
            .await;
        match read {
            Ok(names) => {
                action.describe_named(|id| names.get(id).cloned().unwrap_or_else(|| id.to_string()))
            }
            Err(err) => {
                tracing::warn!(account = self.account_id, error = %err, "could not read mailbox names for a toast");
                action.describe()
            }
        }
    }

    /// The server's id for each role's mailbox.
    pub(super) fn roles(&self) -> Roles {
        Role::ALL
            .into_iter()
            .filter_map(|role| self.mail.mailbox_for(role).map(|id| (role, id)))
            .collect()
    }

    /// Applies `ops` to every target at once: one store transaction, then
    /// the server. `what` names the change for the messages a person
    /// reads. Trashing 200 conversations is one `batchModify` of 50
    /// quota units this way, against 2000 one at a time.
    ///
    /// On a refusal the messages the server did not take lose this
    /// change again, a `WriteFailed` event says so, and the caller
    /// reports the failure against each target it handed in. Messages
    /// the server took keep it. The rollback reverses only what this
    /// change did rather than restoring a copy taken before it: a replay
    /// during the retries may have stored newer changes, such as an
    /// archive made in the browser, and history will not send them again.
    ///
    /// On success it returns what each message gained and lost, which is
    /// what Undo reverses: a message that already had what the change
    /// gives, or lacked what it takes, changed less than the action names.
    ///
    /// `from` is the place the mail was moved out of. On a folder account
    /// a whole thread moved from there carries only its messages there;
    /// with none, the roles decide ([`drop_protected`]).
    pub async fn change_all(
        &self,
        targets: &[Target],
        ops: &[MailOp],
        what: &str,
        from: Option<&MailSet>,
    ) -> Result<Vec<Applied>, SyncError> {
        if targets.is_empty() {
            return Ok(Vec::new());
        }
        let account_id = self.account_id;
        let wanted = messages_wanted(targets);
        let explicit: HashSet<(String, String)> = targets
            .iter()
            .filter_map(|t| {
                t.message_id
                    .as_ref()
                    .map(|id| (t.thread_id.clone(), id.clone()))
            })
            .collect();
        let threads: BTreeSet<String> = wanted.keys().cloned().collect();

        // Search results and the Trash or Spam lists show threads the store
        // may not hold yet. Fetch those first so there is something to change.
        self.ensure_threads(&threads).await?;

        let stored = self.keywords_stored(&wanted, ops).await;
        let (to_server, kept_here) = split_keywords(ops, &stored);
        let tags = self.tags().await?;
        // Held from the store's change until the server has it, so no sync
        // pass reads the server in between and writes the mail back.
        let moves = self.mail.hold_moves().await;
        let place = self.services.is_place();
        let (ids, applied) = {
            let (wanted, mut ops, roles) = (wanted.clone(), ops.to_vec(), self.roles());
            let from = from.and_then(|set| source_mailbox(set, &roles, &tags));
            self.db
                .write(move |c| {
                    let mut ids = Vec::new();
                    let mut whole_thread = HashMap::new();
                    for (thread, only) in &wanted {
                        for message in messages::thread_messages(c, account_id, thread)? {
                            if only
                                .as_ref()
                                .is_none_or(|named| named.contains(&message.id))
                            {
                                if only.is_none()
                                    && !explicit.contains(&(thread.clone(), message.id.clone()))
                                {
                                    whole_thread.insert(message.id.clone(), thread.clone());
                                }
                                ids.push(message.id);
                            }
                        }
                    }
                    let held = messages::memberships_of(c, account_id, &ids)?;
                    // Here the store holds the only copy, and mail filed in a
                    // folder since deleted would be listed nowhere.
                    if place {
                        archive_what_is_gone(c, account_id, &roles, &mut ops)?;
                    }
                    let ids = drop_protected(
                        ids,
                        &whole_thread,
                        &held,
                        &ops,
                        &roles,
                        &tags,
                        from.as_deref(),
                    );
                    let none = Memberships::default();
                    let changes: Vec<Change> = ids
                        .iter()
                        .flat_map(|id| {
                            local_changes(id, held.get(id).unwrap_or(&none), &ops, &roles, &tags)
                        })
                        .collect();
                    let applied = messages::apply(c, account_id, &changes)?.applied;
                    for keyword in &kept_here {
                        messages::mark_local(c, account_id, &ids, keyword)?;
                    }
                    Ok((ids, applied))
                })
                .await?
        };
        self.emit_threads(threads.clone());
        // Mailboxes kept only here have nothing to tell: the store write
        // above is the whole change.
        if self.mail.capabilities().local_mailboxes {
            return Ok(applied);
        }
        if to_server.is_empty() {
            return Ok(applied);
        }

        let named = moves.named(&ids).await?;
        let writing = Writing {
            what: what.to_string(),
            conversations: threads.len(),
            provider: self.mail.provider_name().to_string(),
        };
        let mut budget = Budget::new(self.retry_max, self.wait_ceiling);
        let mut progress = Progress::default();
        let written = self
            .write_ops(
                &mut budget,
                &moves,
                &named,
                &writing,
                &to_server,
                &mut progress,
            )
            .await;
        // What the server moved before any refusal has moved, so its refs
        // follow whatever else happened. A failure here still lets the
        // rollback below run for the messages the server never took.
        let relocated = self.relocate(progress.moved).await;
        drop(moves);
        self.mail_changed();
        if let Err(err) = written {
            let back: Vec<Change> = applied
                .iter()
                .filter(|a| !progress.taken.contains(&a.message_id))
                .flat_map(reverse_changes)
                .collect();
            self.db
                .write(move |c| {
                    messages::apply(c, account_id, &back)?;
                    Ok(())
                })
                .await?;
            self.emit_threads(threads);
            self.emit(ChangeEvent::WriteFailed {
                account_id,
                message: write_failure(&writing, &err, budget.waited),
            });
            if let Err(lost) = relocated {
                tracing::warn!(account = account_id, error = %lost, "could not record where the server moved mail");
            }
            return Err(err.into());
        }
        // The server took every change and the store shows it, so a failure
        // to record where the mail went is no failure of the action.
        if let Err(lost) = relocated {
            tracing::warn!(account = account_id, error = %lost, "could not record where the server moved mail");
        }
        Ok(applied)
    }

    /// The keywords the server stores for a write of `ops` on the messages
    /// `wanted` names. On a folder server each mailbox's PERMANENTFLAGS
    /// decide, so a keyword goes to the server only when every mailbox the
    /// messages sit in, and the one a move takes them to, stores it.
    /// Where the server cannot say, the account's own answer stands.
    async fn keywords_stored(
        &self,
        wanted: &BTreeMap<String, Option<BTreeSet<String>>>,
        ops: &[MailOp],
    ) -> Vec<&'static str> {
        let fallback = self.mail.capabilities().keywords.to_vec();
        // All IMAP mailboxes support the system read flag. Its write
        // needs no separate SELECT to discover optional keywords.
        if !self.renames()
            || !ops
                .iter()
                .any(|op| matches!(op, MailOp::SetKeyword { keyword, .. } if keyword != SEEN))
        {
            return fallback;
        }
        match self.keywords_in_mailboxes(wanted, ops).await {
            Ok(Some(stored)) => stored,
            Ok(None) => fallback,
            Err(err) => {
                tracing::warn!(account = self.account_id, error = %err, "could not read which keywords the server stores");
                fallback
            }
        }
    }

    /// The keywords every mailbox the write touches stores, or `None`
    /// when it names no mailbox.
    async fn keywords_in_mailboxes(
        &self,
        wanted: &BTreeMap<String, Option<BTreeSet<String>>>,
        ops: &[MailOp],
    ) -> Result<Option<Vec<&'static str>>, SyncError> {
        let (account_id, wanted) = (self.account_id, wanted.clone());
        let ids = self
            .db
            .read(move |c| {
                let mut ids = Vec::new();
                for (thread, only) in &wanted {
                    for message in messages::thread_messages(c, account_id, thread)? {
                        if only
                            .as_ref()
                            .is_none_or(|named| named.contains(&message.id))
                        {
                            ids.push(message.id);
                        }
                    }
                }
                Ok(ids)
            })
            .await?;
        let roles = self.roles();
        // A server name is the message's place, which says the mailbox.
        let mut touched: BTreeSet<String> = self
            .mail
            .server_names(&ids)
            .await?
            .iter()
            .filter_map(|name| Location::parse(name).map(|at| at.mailbox))
            .collect();
        touched.extend(ops.iter().filter_map(|op| match op {
            MailOp::MoveToMailbox(id) => Some(id.clone()),
            MailOp::MoveToRole(role) => roles.get(role).cloned(),
            _ => None,
        }));
        let mut stored: Option<Vec<&'static str>> = None;
        for mailbox in &touched {
            let here = self.mail.keywords_stored(mailbox).await?;
            stored = Some(match stored {
                None => here.to_vec(),
                Some(so_far) => so_far.into_iter().filter(|k| here.contains(k)).collect(),
            });
        }
        Ok(stored)
    }

    /// Sends `ops` over the `named` messages, waiting out what is worth
    /// waiting out and sending the
    /// rest after each wait. The waiting belongs to the action, not to each
    /// message, so a rate-limited archive of twenty threads waits its
    /// minute once rather than twenty times. `progress` collects the
    /// messages the server accepted and where it moved any, so a failure
    /// part way can tell them from the rest.
    async fn write_ops(
        &self,
        budget: &mut Budget,
        moves: &Moves<'_>,
        named: &[Named],
        writing: &Writing,
        ops: &[MailOp],
        progress: &mut Progress,
    ) -> Result<(), BackendError> {
        let taken = |messages: &[Named]| {
            messages
                .iter()
                .map(|m| m.id().to_string())
                .collect::<Vec<_>>()
        };
        let mut from = 0;
        loop {
            match moves.apply(&named[from..], ops).await {
                Ok(moved) => {
                    progress.moved.extend(moved);
                    progress.taken.extend(taken(&named[from..]));
                    return Ok(());
                }
                Err(Unapplied {
                    taken: through,
                    error,
                    relocated,
                }) => {
                    progress.moved.extend(relocated);
                    let through = through.min(named.len() - from);
                    progress.taken.extend(taken(&named[from..from + through]));
                    from += through;
                    match budget.wait(&error) {
                        Some(delay) => self.hold_on(budget, delay, writing).await,
                        None => return Err(error),
                    }
                }
            }
        }
    }

    /// Records where the server moved messages: each one's remote ref, and
    /// the mailbox it sits in now, which the store has not filed it under
    /// when the server made that mailbox for this move. A mailbox the store
    /// has not listed is listed.
    async fn relocate(&self, moved: Vec<Relocated>) -> Result<(), SyncError> {
        if moved.is_empty() {
            return Ok(());
        }
        let placed: Vec<(String, Landed)> = moved.into_iter().map(|r| (r.from, r.to)).collect();
        let account_id = self.account_id;
        let tags = self.tags().await?;
        let (touched, unknown) = self
            .db
            .write(move |c| {
                let known: HashSet<String> = mailboxes::listed(c, account_id)?
                    .into_iter()
                    .map(|m| m.id)
                    .collect();
                let ids: Vec<String> = placed.iter().map(|(id, _)| id.clone()).collect();
                let held = messages::memberships_of(c, account_id, &ids)?;
                let none = Memberships::default();
                let mut changes = Vec::new();
                let mut unknown = BTreeSet::new();
                for (id, at) in &placed {
                    if !known.contains(at.mailbox()) {
                        unknown.insert(at.mailbox().to_string());
                    }
                    changes.extend(local_changes(
                        id,
                        held.get(id).unwrap_or(&none),
                        &[MailOp::MoveToMailbox(at.mailbox().to_string())],
                        &Roles::new(),
                        &tags,
                    ));
                }
                let touched = messages::apply(c, account_id, &changes)?.threads;
                for (id, at) in &placed {
                    match at {
                        Landed::At(at) => remote_refs::locate(c, account_id, id, at)?,
                        Landed::Item { id: item, mailbox } => {
                            remote_refs::locate_item(c, account_id, id, item, mailbox)?
                        }
                    }
                }
                Ok((touched, unknown))
            })
            .await?;
        if !unknown.is_empty() {
            self.refresh_labels().await?;
            self.tell_archive_made(unknown).await?;
        }
        self.emit_threads(touched);
        Ok(())
    }

    /// Says so when a move landed in an Archive the server made for it.
    /// `new` holds the mailboxes the moves went into that the store had
    /// not listed; once listed again, one of them holding the Archive role
    /// is the one this archive made.
    async fn tell_archive_made(&self, new: BTreeSet<String>) -> Result<(), SyncError> {
        let account_id = self.account_id;
        let made = self
            .db
            .read(move |c| {
                Ok(mailboxes::listed(c, account_id)?
                    .into_iter()
                    .find(|m| m.role == Some(Role::Archive) && new.contains(&m.id)))
            })
            .await?;
        if let Some(archive) = made {
            self.emit(ChangeEvent::ArchiveMade {
                account_id,
                name: archive.name,
            });
        }
        Ok(())
    }

    /// Fetches the threads the store does not hold yet, several at a time.
    async fn ensure_threads(&self, threads: &BTreeSet<String>) -> Result<(), SyncError> {
        let account_id = self.account_id;
        let candidates: Vec<String> = threads.iter().cloned().collect();
        let missing: Vec<String> = self
            .db
            .read(move |c| {
                let mut missing = Vec::new();
                for thread in candidates {
                    if messages::thread_messages(c, account_id, &thread)?.is_empty() {
                        missing.push(thread);
                    }
                }
                Ok(missing)
            })
            .await?;
        let fetched: Vec<Result<(), SyncError>> = futures::stream::iter(missing)
            .map(|thread| async move { self.ensure_thread(&thread).await })
            .buffer_unordered(FETCH_CONCURRENCY)
            .collect()
            .await;
        fetched.into_iter().collect()
    }

    /// Sits out `delay` before trying Gmail again. The first wait of an
    /// action says so, so the window shows the work is still going rather
    /// than nothing at all, and the whole wait counts as the user waiting
    /// on Gmail, so backfill stands aside for it.
    async fn hold_on(&self, budget: &Budget, delay: Duration, writing: &Writing) {
        if budget.waits == 1 {
            self.emit(ChangeEvent::WaitingOnGmail {
                account_id: self.account_id,
                message: still_waiting(writing),
            });
        }
        self.mail.stand_by(delay).await;
    }
}

/// One mail action, as the messages about it need to name it.
struct Writing {
    what: String,
    conversations: usize,
    /// Who runs the account's server, such as "Gmail" or "Fastmail", for
    /// a message that says who is busy or who refused.
    provider: String,
}

/// What reached the server during one mail action.
#[derive(Default)]
struct Progress {
    /// The messages the server took.
    taken: BTreeSet<String>,
    /// Where the server moved messages, by the names they went under.
    moved: Vec<Relocated>,
}

/// The waiting one mail action may do, however many messages it touches
/// and however many calls it takes. A rate limit is worth sitting out, so
/// it spends the clock rather than a count of tries; anything else
/// transient still gets [`WRITE_ATTEMPTS`] goes and no more.
struct Budget {
    /// Retries left for a transient failure that is not a rate limit.
    retries: u32,
    /// Waits taken so far, which sets the backoff curve.
    waits: u32,
    /// Time spent waiting on Gmail.
    waited: Duration,
    max: Duration,
    ceiling: Duration,
}

impl Budget {
    fn new(max: Duration, ceiling: Duration) -> Self {
        Budget {
            retries: WRITE_ATTEMPTS - 1,
            waits: 0,
            waited: Duration::ZERO,
            max,
            ceiling,
        }
    }

    /// How long to wait before trying again, or `None` when `err` is not
    /// worth retrying, the action has used up its attempts, or waiting
    /// again would take it past the ceiling.
    fn wait(&mut self, err: &BackendError) -> Option<Duration> {
        if !err.is_transient() {
            return None;
        }
        let limited = matches!(err, BackendError::RateLimited(_));
        if !limited && self.retries == 0 {
            return None;
        }
        let delay = retry_delay(err, self.waits, self.max);
        if self.waited + delay > self.ceiling {
            return None;
        }
        self.waited += delay;
        self.waits += 1;
        if !limited {
            self.retries -= 1;
        }
        Some(delay)
    }
}

/// Which messages of each thread the targets name. `None` means the whole
/// thread, which wins over any single message named alongside it.
fn messages_wanted(targets: &[Target]) -> BTreeMap<String, Option<BTreeSet<String>>> {
    let mut wanted: BTreeMap<String, Option<BTreeSet<String>>> = BTreeMap::new();
    for target in targets {
        let named = wanted
            .entry(target.thread_id.clone())
            .or_insert_with(|| Some(BTreeSet::new()));
        match (&target.message_id, named) {
            (None, whole) => *whole = None,
            (Some(id), Some(ids)) => {
                ids.insert(id.clone());
            }
            (Some(_), None) => {}
        }
    }
    wanted
}

/// How long to wait before retry number `attempt`. Gmail's own `Retry-After`
/// wins where it sent one. Either way the wait moves by up to a fifth, so
/// six accounts told to come back in two seconds do not all come back on
/// the same tick and get limited again.
fn retry_delay(err: &BackendError, attempt: u32, max: Duration) -> Duration {
    match err {
        BackendError::RateLimited(Some(after)) => {
            with_jitter(*after, rand::random_range(-1.0..=1.0))
        }
        _ => backoff_delay(attempt, max, rand::random_range(-1.0..=1.0)),
    }
}

/// What the window says while an action sits out a rate limit.
fn still_waiting(writing: &Writing) -> String {
    fill(
        &gettext("{provider} is busy. Still working on {conversations}."),
        &[
            ("provider", writing.provider.as_str()),
            ("conversations", &conversations(writing.conversations)),
        ],
    )
}

/// What the toast says when a write did not land. A rate limit that
/// outlasted the waiting names how long the action held on and how much
/// of it did not go through, so nobody has to guess what to redo. The
/// action keeps its words in quotes, as the menu writes them: it can name
/// a folder, whose name lowercasing would misspell.
fn write_failure(writing: &Writing, err: &BackendError, waited: Duration) -> String {
    let many = conversations(writing.conversations);
    let values = [
        ("action", writing.what.as_str()),
        ("conversations", many.as_str()),
        ("provider", writing.provider.as_str()),
    ];
    match err {
        BackendError::RateLimited(_) if waited.is_zero() => fill(
            &gettext(
                "{provider} is busy, so “{action}” did not go through for {conversations}. \
                 Try again in a moment.",
            ),
            &values,
        ),
        BackendError::RateLimited(_) => {
            let waited = roughly(waited);
            fill(
                &gettext(
                    "{provider} stayed busy for {waited}, so “{action}” did not go through \
                     for {conversations}.",
                ),
                &[("waited", waited.as_str()), values[0], values[1], values[2]],
            )
        }
        _ => fill(
            &gettext("{action} failed: {reason}"),
            &[("action", &writing.what), ("reason", &err.to_string())],
        ),
    }
}

fn conversations(count: usize) -> String {
    fill_plural(
        "{count} conversation",
        "{count} conversations",
        count,
        &[("count", &count.to_string())],
    )
}

/// A wait in words, for a message a person reads.
fn roughly(waited: Duration) -> String {
    match waited.as_secs() {
        0..2 => gettext("a moment"),
        seconds @ 2..45 => fill_plural(
            "{count} second",
            "{count} seconds",
            seconds as usize,
            &[("count", &seconds.to_string())],
        ),
        _ => gettext("a minute"),
    }
}

/// Turns a move into a folder that is no longer listed into one into the
/// Archive.
fn archive_what_is_gone(
    c: &rusqlite::Connection,
    account_id: AccountId,
    roles: &Roles,
    ops: &mut [MailOp],
) -> mailrs_store::Result<()> {
    let Some(archive) = roles.get(&Role::Archive) else {
        return Ok(());
    };
    let listed = mailrs_store::mailboxes::listed(c, account_id)?;
    for op in ops {
        if let MailOp::AddToMailbox(id) | MailOp::MoveToMailbox(id) = op
            && !listed.iter().any(|m| m.id == *id)
        {
            id.clone_from(archive);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn writing(provider: &str) -> Writing {
        Writing {
            what: "Archive".into(),
            conversations: 1,
            provider: provider.into(),
        }
    }

    #[test]
    fn a_busy_message_names_the_accounts_own_provider() {
        assert_eq!(
            still_waiting(&writing("Fastmail")),
            "Fastmail is busy. Still working on 1 conversation."
        );
        assert_eq!(
            still_waiting(&writing("Gmail")),
            "Gmail is busy. Still working on 1 conversation."
        );
    }

    #[test]
    fn a_rate_limit_failure_names_the_accounts_own_provider() {
        let err = BackendError::RateLimited(None);
        assert_eq!(
            write_failure(&writing("Fastmail"), &err, Duration::ZERO),
            "Fastmail is busy, so “Archive” did not go through for 1 conversation. Try again in a moment."
        );
        assert_eq!(
            write_failure(&writing("Fastmail"), &err, Duration::from_secs(5)),
            "Fastmail stayed busy for 5 seconds, so “Archive” did not go through for 1 conversation."
        );
    }

    #[test]
    fn a_rate_limit_failure_keeps_the_folder_name_as_the_person_wrote_it() {
        let moving = Writing {
            what: "Move to Work Projects".into(),
            ..writing("Fastmail")
        };
        let said = write_failure(&moving, &BackendError::RateLimited(None), Duration::ZERO);
        assert!(said.contains("“Move to Work Projects”"), "{said}");
    }
}
