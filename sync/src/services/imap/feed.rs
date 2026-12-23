//! The IMAP change feed. Each look selects the synced mailboxes and asks
//! what changed since the state the last look wrote, the cheapest way the
//! server allows. QRESYNC answers changed flags and expunged UIDs in the
//! SELECT itself (RFC 7162). CONDSTORE alone answers changed flags for a
//! FETCH with CHANGEDSINCE, and a UID SEARCH says which messages remain.
//! A server with neither names no flag change, so the look hands the
//! engine the UIDs to compare, and the engine, which can read the store,
//! asks for their keywords a window at a time and compares them with
//! what is stored, rather than this adapter keeping a copy of its last
//! look. New mail is every UID from the UIDNEXT seen last.
//!
//! Every search and flags fetch over a mailbox goes in UID ranges of at
//! most [`WINDOW`](super::window::WINDOW), so a mailbox of any size stays inside what the client
//! takes from one command, and a look holds one window's answer at a
//! time.

use std::ops::RangeInclusive;

use mailrs_domain::Location;
use mailrs_imap::{Capabilities, FlagsOf, ImapError, Selected, Since, UidSet};

use super::keywords::{flag_changes, is_deleted, keywords_of};
use super::state::{ImapState, Kept};
use super::window::window_keys;
use super::{Imap, ImapApi, Submit};
use crate::BackendError;
use crate::services::{Changes, KeywordsOf, KeywordsPage, MailBackend, RemoteChange, SyncState};

impl<I: ImapApi, S: Submit> Imap<I, S> {
    /// With no state, where every synced mailbox stands now. With one,
    /// every change since it in the mailboxes this look covers, and the
    /// state after. A mailbox the state names is followed from then on,
    /// so a folder opened before a restart stays in step after it.
    pub(super) async fn feed(&self, since: Option<&SyncState>) -> Result<Changes, BackendError> {
        let Some(since) = since else {
            return self.feed_start().await;
        };
        let mut state = ImapState::read(since)?;
        {
            let mut known = self.known();
            known.follow_renames(&mut state);
            known.followed.extend(state.mailboxes.keys().cloned());
        }
        let capabilities = self.capabilities_now().await?;
        let (due, slow, requested) = self.due().await?;
        let mut changes = Vec::new();
        for mailbox in due {
            let gathered = changes.len();
            // A window listing done for this mailbox already, such as a
            // person following it, left where it stood right then, so
            // mail that arrived since counts as a change here too. That
            // starting point goes only once a look has gone past it. A
            // mailbox neither the state nor a listing has met before, such
            // as an Archive another client made, brings its window as new.
            let recent = self.known().recent.get(&mailbox).cloned();
            let kept = match state.mailboxes.get(&mailbox).cloned().or(recent) {
                Some(kept) => {
                    self.mailbox_changes(&mailbox, kept, &capabilities, &mut changes)
                        .await
                }
                None => self.first_look(&mailbox, &mut changes).await,
            };
            match kept {
                Ok(kept) => {
                    let mut known = self.known();
                    known.recent.remove(&mailbox);
                    known.refused.remove(&mailbox);
                    drop(known);
                    state.mailboxes.insert(mailbox, kept);
                }
                // A server refuses to select a mailbox deleted elsewhere,
                // which `ImapError::NoMailbox` reports as `NotFound`. A
                // role mailbox (Archive, Sent) answers the same way, so
                // the listing is refreshed too, or `synced` keeps
                // offering its stale id at every later look. Letting it
                // go keeps the rest of the account in step; the next
                // listing takes it out of the store.
                Err(BackendError::NotFound) if !mailbox.eq_ignore_ascii_case("INBOX") => {
                    tracing::warn!(%mailbox, "the server has no such synced mailbox; no longer following it");
                    state.mailboxes.remove(&mailbox);
                    self.reset_follow(&mailbox);
                    self.list_mailboxes().await?;
                }
                // Any other refusal of a folder other than the Inbox (a
                // BAD, a NO the client has no word for, a shared folder
                // whose rights were taken away) must not hide the mail of
                // the others. The folder keeps its old place in the state
                // and is tried again at the next slow poll. The listing
                // says whether it is gone.
                Err(BackendError::Refused(why)) if !mailbox.eq_ignore_ascii_case("INBOX") => {
                    changes.truncate(gathered);
                    if self.known().refused.insert(mailbox.clone()) {
                        tracing::warn!(%mailbox, %why, "the server will not open this mailbox; trying again later");
                    }
                    let listed = self.list_mailboxes().await?;
                    if listed.iter().all(|m| m.id != mailbox) {
                        state.mailboxes.remove(&mailbox);
                        self.reset_follow(&mailbox);
                    }
                }
                Err(err) => return Err(err),
            }
        }
        if slow {
            self.slow_poll_done(requested);
        }
        Ok(Changes {
            changes,
            state: state.written(),
        })
    }

    /// Where every synced mailbox stands now, with no changes: the start
    /// of the feed.
    pub(super) async fn feed_start(&self) -> Result<Changes, BackendError> {
        let mut state = ImapState::default();
        for mailbox in self.synced().await? {
            let kept = self.kept_now(&mailbox).await?;
            state.mailboxes.insert(mailbox, kept);
        }
        Ok(Changes {
            changes: Vec::new(),
            state: state.written(),
        })
    }

    /// The window of a mailbox the feed meets for the first time, as new
    /// mail in `changes`, and where the listing left the mailbox. Mail the
    /// store holds already resolves to its stored message.
    async fn first_look(
        &self,
        mailbox: &str,
        changes: &mut Vec<RemoteChange>,
    ) -> Result<Kept, BackendError> {
        let selected = self.select(mailbox, None).await?;
        let top = self.top_uid(mailbox, &selected).await?;
        let today = chrono::Local::now().date_naive();
        let keys = window_keys(mailbox, self.settings.window_days, today);
        let mut uids = Vec::new();
        self.search_windows(mailbox, (1, top), &keys, |found| uids.extend(found))
            .await?;
        changes.extend(uids.into_iter().map(|uid| {
            let id = Location {
                mailbox: mailbox.to_string(),
                uidvalidity: selected.uidvalidity,
                uid,
            }
            .to_string();
            RemoteChange::Added {
                thread_id: id.clone(),
                id,
            }
        }));
        Ok(Kept::of(&selected, top))
    }

    /// Where `mailbox` stands now.
    pub(super) async fn kept_now(&self, mailbox: &str) -> Result<Kept, BackendError> {
        let selected = self.select(mailbox, None).await?;
        let top = self.top_uid(mailbox, &selected).await?;
        Ok(Kept::of(&selected, top))
    }

    /// What changed in `mailbox` since `kept`, added to `changes`, and
    /// where the mailbox stands after.
    async fn mailbox_changes(
        &self,
        mailbox: &str,
        kept: Kept,
        capabilities: &Capabilities,
        changes: &mut Vec<RemoteChange>,
    ) -> Result<Kept, BackendError> {
        // QRESYNC's SELECT parameter takes a MODSEQ of 1 or more.
        let since = match (capabilities.qresync, kept.modseq) {
            (true, Some(modseq)) if modseq > 0 => Some(Since {
                uidvalidity: kept.uidvalidity,
                modseq,
                // The server reports every UID it expunged since `modseq`,
                // as a set the engine tests stored UIDs against.
                known: None,
            }),
            _ => None,
        };
        let selected = self.select_for_feed(mailbox, since).await?;
        let top = self.top_uid(mailbox, &selected).await?;
        if selected.uidvalidity != kept.uidvalidity {
            // Every UID the store holds for this mailbox is void, and no
            // other mailbox's. The engine lists this one again, and its
            // state starts over from here.
            changes.push(RemoteChange::StateLost {
                mailbox: mailbox.to_string(),
                uidvalidity: selected.uidvalidity,
            });
            return Ok(Kept::of(&selected, top));
        }
        // The messages met before this look; the ones above arrive as new
        // mail, flags and all.
        let met = (1, top.min(kept.uidnext.saturating_sub(1)));
        let look = Look {
            mailbox,
            uidvalidity: selected.uidvalidity,
            uidnext: kept.uidnext,
            stored: self.stored_keywords(mailbox),
        };
        // QRESYNC's report counts only when the server applied QRESYNC to
        // this SELECT. A plain SELECT, and a QRESYNC SELECT that fell back
        // to one, report `qresync: false`, and the look then compares by
        // CONDSTORE or in full. Either way the look covers every change up
        // to the HIGHESTMODSEQ this SELECT reports, so the state after
        // takes that MODSEQ.
        let mut fresh = Vec::new();
        self.search_windows(mailbox, (kept.uidnext, top), "UNDELETED", |found| {
            fresh.extend(found)
        })
        .await?;
        // The server's set goes to the engine whole, cut to the UIDs met
        // before; the engine tests each stored UID against it.
        let vanished = match (selected.qresync, met.1 >= met.0) {
            (true, true) => selected.vanished.intersection(&UidSet::range(met.0, met.1)),
            _ => UidSet::new(),
        };
        // Purelymail can expunge without naming the UID in VANISHED or
        // raising HIGHESTMODSEQ (issue #356). The messages met before,
        // less those reported gone, must be what the SELECT counts below
        // the new mail; when they are not, the look lists the mailbox.
        let trusted = selected.qresync
            && kept.exists.is_some_and(|before| {
                u64::from(before).saturating_sub(vanished.len())
                    == u64::from(selected.exists).saturating_sub(fresh.len() as u64)
            });
        let path = match (trusted, capabilities.condstore, kept.modseq) {
            (true, _, _) => "qresync",
            (false, true, Some(_)) => "condstore",
            _ => "full",
        };
        tracing::debug!(
            %mailbox,
            path,
            qresync = selected.qresync,
            exists = selected.exists,
            exists_before = ?kept.exists,
            vanished = vanished.len(),
            new = fresh.len(),
            "IMAP look"
        );
        // The UIDs another client marked `\Deleted`, which the store let go
        // at an earlier look, and those of them undeleted since, which
        // come back as new mail does.
        let (deleted, undeleted) = match (trusted, capabilities.condstore, kept.modseq) {
            (true, _, _) => {
                // QRESYNC names every flag change, so the report says
                // which messages gained or lost `\Deleted`.
                let mut deleted: Vec<u32> = kept
                    .deleted
                    .iter()
                    .copied()
                    .filter(|uid| !vanished.contains(*uid))
                    .collect();
                let mut undeleted = Vec::new();
                for report in selected.changed.iter().filter(|f| f.uid < kept.uidnext) {
                    match (
                        is_deleted(&report.flags),
                        deleted.binary_search(&report.uid),
                    ) {
                        (true, Err(at)) => deleted.insert(at, report.uid),
                        (false, Ok(at)) => undeleted.push(deleted.remove(at)),
                        _ => {}
                    }
                }
                look.flags(&selected.changed, changes);
                (deleted, undeleted)
            }
            (false, true, Some(modseq)) => {
                let found = self
                    .present_and_deleted(&kept, mailbox, &selected, top, changes)
                    .await?;
                if let Some(rest) = self.changed_since(&look, met, modseq, changes).await? {
                    changes.push(look.compare(rest));
                }
                found
            }
            _ => {
                let found = self
                    .present_and_deleted(&kept, mailbox, &selected, top, changes)
                    .await?;
                if met.1 >= met.0 {
                    changes.push(look.compare(met.0..=met.1));
                }
                found
            }
        };
        // What the server named gone goes even when the look listed the
        // mailbox too.
        if !vanished.is_empty() {
            changes.push(RemoteChange::Vanished {
                mailbox: mailbox.to_string(),
                uidvalidity: selected.uidvalidity,
                uids: vanished,
            });
        }
        changes.extend(undeleted.into_iter().map(|uid| {
            let id = look.name(uid);
            RemoteChange::Added {
                thread_id: id.clone(),
                id,
            }
        }));
        changes.extend(fresh.into_iter().map(|uid| {
            let id = look.name(uid);
            RemoteChange::Added {
                thread_id: id.clone(),
                id,
            }
        }));
        let mut after = Kept::of(&selected, top);
        after.remember_deleted(deleted);
        // A server that leaves UIDNEXT out: new mail counts from above the
        // highest UID met so far, even when the newest message has gone.
        if selected.uidnext.is_none() {
            after.uidnext = after.uidnext.max(kept.uidnext);
        }
        Ok(after)
    }

    /// For a server that names no expunge or flag change in its SELECT:
    /// every message `mailbox` holds now, as a change added to `changes`,
    /// and the UIDs marked `\Deleted` now, with those `kept` remembered as
    /// deleted that the server holds again undeleted. Two searches a
    /// window, the second answering only the few marked messages.
    async fn present_and_deleted(
        &self,
        kept: &Kept,
        mailbox: &str,
        selected: &Selected,
        top: u32,
        changes: &mut Vec<RemoteChange>,
    ) -> Result<(Vec<u32>, Vec<u32>), BackendError> {
        // An empty mailbox holds nothing, and Proton Bridge answers a search
        // of one with a NO.
        let held = match selected.exists {
            0 => UidSet::new(),
            _ => self.held(mailbox, top).await?,
        };
        let mut deleted = Vec::new();
        // Every message the SELECT counted is still undeleted: none is
        // marked `\Deleted`, and the second search would find nothing.
        if held.len() < u64::from(selected.exists) {
            self.search_windows(mailbox, (1, top), "DELETED", |found| {
                deleted.extend(found.into_iter().filter(|uid| *uid < kept.uidnext))
            })
            .await?;
        }
        let undeleted = kept
            .deleted
            .iter()
            .copied()
            .filter(|uid| held.contains(*uid) && deleted.binary_search(uid).is_err())
            .collect();
        changes.push(RemoteChange::Holds {
            mailbox: mailbox.to_string(),
            uidvalidity: selected.uidvalidity,
            uids: held,
        });
        Ok((deleted, undeleted))
    }

    /// The flags that changed since `modseq` among the messages in `met`,
    /// a window at a time, added to `changes`. When the client drops a
    /// window's answer past its budget, and the connection with it, the
    /// UIDs from that window up come back for the engine to compare with
    /// the store's, so the windows already read are not read twice.
    async fn changed_since(
        &self,
        look: &Look<'_>,
        met: (u32, u32),
        modseq: u64,
        changes: &mut Vec<RemoteChange>,
    ) -> Result<Option<RangeInclusive<u32>>, BackendError> {
        for window in self.spans(look.mailbox, met.0, met.1) {
            let uids = UidSet::range(*window.start(), *window.end());
            match self.api.flags(look.mailbox, &uids, Some(modseq)).await {
                Ok(flags) => look.flags(&flags, changes),
                Err(ImapError::Protocol(_)) => return Ok(Some(*window.start()..=met.1)),
                Err(err) => return Err(err.into()),
            }
        }
        Ok(None)
    }

    /// The keywords of the window's messages in `mailbox` in the first of
    /// the [`spans`](Self::spans) `uids` is asked about in, as they stand now,
    /// for the engine to compare with the store's. A mailbox whose UIDs no
    /// longer belong to `uidvalidity` answers nothing; the next look
    /// reports it renumbered.
    pub(super) async fn window_keywords(
        &self,
        mailbox: &str,
        uidvalidity: u32,
        uids: RangeInclusive<u32>,
    ) -> Result<KeywordsPage, BackendError> {
        if self.select(mailbox, None).await?.uidvalidity != uidvalidity {
            return Ok(KeywordsPage::default());
        }
        let spans = self.spans(mailbox, *uids.start(), *uids.end());
        let Some(window) = spans.into_iter().next() else {
            return Ok(KeywordsPage::default());
        };
        let keys = window_keys(
            mailbox,
            self.settings.window_days,
            chrono::Local::now().date_naive(),
        );
        let mut ranges = Vec::new();
        self.search_windows(mailbox, (*window.start(), *window.end()), &keys, |found| {
            push_runs(&mut ranges, &found)
        })
        .await?;
        let in_window = UidSet::from(ranges);
        let mut found: Vec<KeywordsOf> = match in_window.is_empty() {
            true => Vec::new(),
            false => self
                .api
                .flags(mailbox, &in_window, None)
                .await?
                .into_iter()
                .filter(|f| window.contains(&f.uid) && !is_deleted(&f.flags))
                .map(|f| KeywordsOf {
                    uid: f.uid,
                    keywords: keywords_of(&f.flags),
                })
                .collect(),
        };
        found.sort_unstable_by_key(|k| k.uid);
        Ok(KeywordsPage {
            found,
            covered: Some(window),
            storable: self.stored_keywords(mailbox),
        })
    }

    /// Selects `mailbox`, asking for QRESYNC's report when `since` gives
    /// it. A QRESYNC SELECT past its byte budget answers `Protocol` and
    /// drops the connection; the fallback is a plain SELECT, once, so
    /// this look compares by CONDSTORE or in full instead, the same as a
    /// server that never offered QRESYNC.
    async fn select_for_feed(
        &self,
        mailbox: &str,
        since: Option<Since>,
    ) -> Result<Selected, BackendError> {
        if since.is_some() {
            match self.api.select(mailbox, since).await {
                Ok(selected) => {
                    self.note_keywords(mailbox, &selected);
                    return Ok(selected);
                }
                Err(ImapError::Protocol(_)) => {}
                Err(err) => return Err(err.into()),
            }
        }
        self.select(mailbox, None).await
    }

    /// Every message `mailbox` holds now, up to `top`. A server without
    /// QRESYNC names no UID it expunged, so this is how an expunge made
    /// elsewhere reaches the store. A message marked `\Deleted` and not yet
    /// expunged counts as gone: a phone that deletes that way has taken it
    /// out of every list its owner sees. The UIDs arrive a window at a time
    /// and go into the set as runs, so a mailbox with few gaps costs a few
    /// ranges.
    pub(super) async fn held(&self, mailbox: &str, top: u32) -> Result<UidSet, BackendError> {
        let mut ranges = Vec::new();
        self.search_windows(mailbox, (1, top), "UNDELETED", |found| {
            push_runs(&mut ranges, &found)
        })
        .await?;
        Ok(UidSet::from(ranges))
    }
}

/// One mailbox's look: what names its messages and what their flags mean.
struct Look<'a> {
    mailbox: &'a str,
    uidvalidity: u32,
    /// The UIDNEXT the last look saw. A message at or above it arrives as
    /// new mail, which brings its flags along.
    uidnext: u32,
    /// The keywords the server stores.
    stored: &'static [&'static str],
}

impl Look<'_> {
    fn name(&self, uid: u32) -> String {
        Location {
            mailbox: self.mailbox.to_string(),
            uidvalidity: self.uidvalidity,
            uid,
        }
        .to_string()
    }

    /// The engine's comparison of the keywords of the messages in `uids`
    /// with the store's.
    fn compare(&self, uids: RangeInclusive<u32>) -> RemoteChange {
        RemoteChange::CompareKeywords {
            mailbox: self.mailbox.to_string(),
            uidvalidity: self.uidvalidity,
            uids,
        }
    }

    /// The changes that bring each message met before to the flags in
    /// `flags`, added to `changes`. A message now marked `\Deleted` leaves
    /// the store, as an expunged one would.
    fn flags(&self, flags: &[FlagsOf], changes: &mut Vec<RemoteChange>) {
        let mut deleted = Vec::new();
        for changed in flags.iter().filter(|f| f.uid < self.uidnext) {
            match is_deleted(&changed.flags) {
                true => push_runs(&mut deleted, &[changed.uid]),
                false => changes.extend(flag_changes(
                    &self.name(changed.uid),
                    &changed.flags,
                    self.stored,
                )),
            }
        }
        if !deleted.is_empty() {
            changes.push(RemoteChange::Vanished {
                mailbox: self.mailbox.to_string(),
                uidvalidity: self.uidvalidity,
                uids: UidSet::from(deleted),
            });
        }
    }
}

/// Adds `uids` to `ranges` a run of consecutive UIDs at a time, so a
/// mailbox with few gaps costs a few ranges rather than one per message.
/// [`UidSet::from`] sorts and merges what comes out of any order.
fn push_runs(ranges: &mut Vec<RangeInclusive<u32>>, uids: &[u32]) {
    for &uid in uids {
        match ranges.last_mut() {
            Some(last) if last.end().checked_add(1) == Some(uid) => *last = *last.start()..=uid,
            _ => ranges.push(uid..=uid),
        }
    }
}
