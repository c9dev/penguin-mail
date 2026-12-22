//! Creating, renaming, and deleting a person's server mailboxes, which
//! Gmail calls labels.

use std::collections::BTreeSet;

use mailrs_domain::{ChangeEvent, Label, LabelKind, RemoteMailbox};
use mailrs_gmail::{LabelColor, is_reserved_label_name};
use mailrs_store::messages::{self, Change};
use mailrs_store::{labels, mailboxes, remote_refs};

use super::AccountSync;
use crate::{BackendError, SyncError};

impl AccountSync {
    /// Lists the server's mailboxes and brings the stored ones in line: a
    /// mailbox made, renamed or recoloured elsewhere is stored, and one
    /// deleted elsewhere leaves the store and the mail filed under it. One
    /// call, 1 quota unit on Gmail. Says whether anything changed, and only
    /// then tells the window, since the sidebar redraws on `LabelsChanged`.
    pub async fn refresh_labels(&self) -> Result<bool, SyncError> {
        let _turn = self.labels_turn.lock().await;
        let remote = self.mail.mailboxes().await?;
        self.store_listing(remote).await
    }

    /// Lists the mailboxes once a run. The hourly relisting resumes from
    /// the last run's hour, so without this a start would show the old
    /// list for up to an hour: a folder made or subscribed to elsewhere,
    /// or a change to which folders the account shows, which restarts it.
    pub async fn list_mailboxes_once(&self) -> Result<(), SyncError> {
        use std::sync::atomic::Ordering;
        if self.mailboxes_listed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        if let Err(err) = self.refresh_labels().await {
            self.mailboxes_listed.store(false, Ordering::SeqCst);
            return Err(err);
        }
        Ok(())
    }

    /// Every folder on an IMAP account's server, for Manage Folders.
    pub async fn folder_subscriptions(
        &self,
    ) -> Result<Vec<crate::services::imap::FolderSubscription>, SyncError> {
        Ok(self.services().mail.folder_subscriptions().await?)
    }

    /// Subscribes to an IMAP folder or lets it go, then lists the folders
    /// again so the sidebar follows. The answer is the server's to the
    /// subscription alone: once it took the change, a listing that fails
    /// after leaves the sidebar a listing behind, not the change undone,
    /// and the next listing catches it up.
    pub async fn set_folder_subscribed(&self, id: &str, on: bool) -> Result<(), SyncError> {
        self.services().mail.set_folder_subscribed(id, on).await?;
        if let Err(err) = self.refresh_labels().await {
            tracing::warn!(%err, "the sidebar waits for the next listing");
        }
        Ok(())
    }

    /// Brings the stored mailboxes in line with `remote`, the server's
    /// listing.
    pub(crate) async fn store_listing(
        &self,
        remote: Vec<RemoteMailbox>,
    ) -> Result<bool, SyncError> {
        let account_id = self.account_id;
        // A store-only account's listing is a read of the store, and its
        // folders change only through the person, who stores each change
        // as they make it. A listing read before they made, renamed or
        // deleted one is out of date by the time it is stored, so only a
        // role mailbox not yet stored comes from it.
        let local = self.mail.capabilities().local_mailboxes;
        let colors_here = self.mail.keeps_colors_here();
        let (changed, threads, moved) = self
            .db
            .write(move |c| {
                let stored = mailboxes::listed(c, account_id)?;
                let mut remote = remote;
                if colors_here {
                    mailboxes::keep_colors(c, account_id, &mut remote)?;
                }
                if local {
                    let mut changed = false;
                    for mailbox in remote
                        .iter()
                        .filter(|r| r.role.is_some() && stored.iter().all(|s| s.id != r.id))
                    {
                        mailboxes::upsert(c, account_id, mailbox)?;
                        changed = true;
                    }
                    return Ok((changed, Vec::new(), false));
                }
                let mut threads = Vec::new();
                let mut changed = false;
                // A folder gone or renamed elsewhere changes what the
                // rules' script files into.
                let mut moved = false;
                for gone in stored
                    .iter()
                    .filter(|s| remote.iter().all(|r| r.id != s.id))
                {
                    if let Some(touched) = mailboxes::gone(c, account_id, &gone.id)? {
                        threads.extend(touched);
                        changed = true;
                        moved = true;
                    }
                }
                for mailbox in remote.iter().filter(|r| !stored.contains(r)) {
                    moved |= stored
                        .iter()
                        .any(|s| s.id == mailbox.id && s.name != mailbox.name);
                    mailboxes::upsert(c, account_id, mailbox)?;
                    changed = true;
                }
                Ok((changed, threads, moved))
            })
            .await?;
        if changed {
            self.emit(ChangeEvent::LabelsChanged { account_id });
            self.emit_threads(threads.into_iter().collect());
        }
        if moved {
            self.follow_folders(&[]).await;
        }
        Ok(changed)
    }

    /// Rewrites the rules' Sieve script after folders were renamed, moved
    /// or deleted, so it files into the new paths and turns off the rules
    /// whose folder is gone. A failure leaves the script as it was: the
    /// next change tries again, and the folder change itself stands.
    async fn follow_folders(&self, moved: &[(String, String)]) {
        let Some(rules) = &self.services.rules else {
            return;
        };
        if rules.follow_folders(moved).await.is_err() {
            tracing::warn!(
                account = self.account_id,
                "the rules could not follow a folder change"
            );
        }
    }

    /// Creates a label in Gmail and stores it. Slashes nest it under
    /// another label, as in Gmail: "Work/Clients".
    pub async fn create_label(&self, name: &str) -> Result<Label, SyncError> {
        let name = name.trim();
        if is_reserved_label_name(name) {
            return Err(SyncError::ReservedLabel(name.to_string()));
        }
        let _turn = self.labels_turn.lock().await;
        let remote = self.mail.create_mailbox(name).await?;
        let label = self.user_label(&remote);
        let account_id = self.account_id;
        self.db
            .write(move |c| mailboxes::upsert(c, account_id, &remote))
            .await?;
        self.emit(ChangeEvent::LabelsChanged {
            account_id: self.account_id,
        });
        Ok(label)
    }

    /// Renames a label, and the labels nested under it along with it.
    pub async fn rename_label(&self, id: &str, name: &str) -> Result<(), SyncError> {
        self.place_label(id, name, &[]).await
    }

    /// Gives label `id` the name `name`, which may put it under another
    /// label or take it out of one, and puts its new siblings in `order`,
    /// which names it by its old id. The order stays on this computer
    /// alone: neither Gmail nor IMAP keeps one. An empty `order` leaves
    /// the stored order as it is.
    pub async fn place_label(
        &self,
        id: &str,
        name: &str,
        order: &[String],
    ) -> Result<(), SyncError> {
        let account_id = self.account_id;
        let all = self
            .db
            .read(move |c| labels::list_labels(c, account_id))
            .await?;
        let Some(old) = all.iter().find(|l| l.id == id).map(|l| l.name.clone()) else {
            return Ok(());
        };
        let name = name.trim().to_string();
        if name == old {
            if order.is_empty() {
                return Ok(());
            }
            let placed_order = order.to_vec();
            let order = placed_order.clone();
            self.db
                .write(move |c| mailboxes::set_positions(c, account_id, &order))
                .await?;
            self.emit(ChangeEvent::LabelsPlaced {
                account_id,
                moved: Vec::new(),
                order: placed_order,
            });
            self.emit(ChangeEvent::LabelsChanged { account_id });
            return Ok(());
        }
        if is_reserved_label_name(&name) {
            return Err(SyncError::ReservedLabel(name));
        }
        // A look during the rename would find the old name gone and let
        // its mail go.
        let _moves = self.mail.hold_moves().await;
        let _turn = self.labels_turn.lock().await;
        let prefix = format!("{old}/");
        let mut renamed = vec![self.mail.rename_mailbox(id, &name).await?];
        let mut moved = vec![(id.to_string(), renamed[0].id.clone())];
        let children: Vec<&Label> = all.iter().filter(|l| l.name.starts_with(&prefix)).collect();
        // An IMAP RENAME moves the mailboxes nested under the one renamed,
        // so a folder server's listing already names them anew; Gmail
        // renames each label on its own.
        let renames = self.renames();
        let colors_here = self.mail.keeps_colors_here();
        let listed = match renames && !children.is_empty() {
            true => Some(self.mail.mailboxes().await?),
            false => None,
        };
        for child in children {
            let child_name = format!("{name}/{}", &child.name[prefix.len()..]);
            let mailbox = match &listed {
                Some(listed) => match listed.iter().find(|m| m.name == child_name) {
                    Some(mailbox) => mailbox.clone(),
                    None => continue,
                },
                None => self.mail.rename_mailbox(&child.id, &child_name).await?,
            };
            moved.push((child.id.clone(), mailbox.id.clone()));
            renamed.push(mailbox);
        }
        // On a folder server a mailbox's name is part of each message's
        // name, so the refs follow the rename.
        // The mail filed under each old name stays filed under the new one,
        // or the next listing takes the old row and the mail's place in it.
        let pairs = moved.clone();
        // A folder's id is its name, so the order names it anew.
        let order: Vec<String> = order
            .iter()
            .map(
                |sibling| match moved.iter().find(|(from, _)| from == sibling) {
                    Some((_, to)) => to.clone(),
                    None => sibling.clone(),
                },
            )
            .collect();
        let placed_order = order.clone();
        self.db
            .write(move |c| {
                let stored = mailboxes::listed(c, account_id)?;
                for ((from, to), mailbox) in pairs.iter().zip(&mut renamed) {
                    if colors_here && let Some(held) = stored.iter().find(|s| s.id == *from) {
                        mailbox.color.clone_from(&held.color);
                    }
                    match renames {
                        true => {
                            mailboxes::rename(c, account_id, from, mailbox)?;
                            remote_refs::rename_mailbox(c, account_id, from, to)?;
                        }
                        false => mailboxes::upsert(c, account_id, mailbox)?,
                    }
                }
                mailboxes::set_positions(c, account_id, &order)
            })
            .await?;
        self.emit(ChangeEvent::LabelsPlaced {
            account_id,
            moved: moved.clone(),
            order: placed_order,
        });
        self.emit(ChangeEvent::LabelsChanged { account_id });
        self.follow_folders(&moved).await;
        if renames {
            for (_, to) in &moved {
                self.relist_if_renumbered(to).await?;
            }
        }
        Ok(())
    }

    /// Lists `mailbox` again when the server gave it a new UIDVALIDITY, as
    /// a server may when it renames one, so its messages keep their ids.
    async fn relist_if_renumbered(&self, mailbox: &str) -> Result<(), SyncError> {
        let Some(uidvalidity) = self.mail.uidvalidity(mailbox).await? else {
            return Ok(());
        };
        let (account_id, name) = (self.account_id, mailbox.to_string());
        let void = self
            .db
            .read(move |c| {
                remote_refs::in_mailbox_where(c, account_id, &name, |v, _| v != uidvalidity)
            })
            .await?;
        match void.is_empty() {
            true => Ok(()),
            false => self.relist_mailbox(mailbox, uidvalidity).await,
        }
    }

    /// Gives a label one of Gmail's colours.
    pub async fn set_label_color(&self, id: &str, color: LabelColor) -> Result<(), SyncError> {
        let account_id = self.account_id;
        let remote = match self.mail.set_mailbox_color(id, &color).await {
            Err(BackendError::Unsupported) if self.mail.keeps_colors_here() => {
                let key = id.to_string();
                let mut held = self
                    .db
                    .read(move |c| {
                        Ok(mailboxes::listed(c, account_id)?
                            .into_iter()
                            .find(|m| m.id == key))
                    })
                    .await?
                    .ok_or(BackendError::NotFound)?;
                held.color = Some(color.background_color);
                held
            }
            other => other?,
        };
        self.db
            .write(move |c| mailboxes::upsert(c, account_id, &remote))
            .await?;
        self.emit(ChangeEvent::LabelsChanged {
            account_id: self.account_id,
        });
        Ok(())
    }

    /// How many conversations in the whole mailbox carry the label.
    pub async fn label_threads(&self, id: &str) -> Result<u64, SyncError> {
        Ok(self.mail.mailbox_threads(id).await?)
    }

    /// Deletes a label. Its mail stays, without the label.
    pub async fn delete_label(&self, id: &str) -> Result<(), SyncError> {
        let _turn = self.labels_turn.lock().await;
        self.mail.delete_mailbox(id).await?;
        let (account_id, key) = (self.account_id, id.to_string());
        // A folder server deleted the mail in the folder with it. Gmail's
        // labels leave the mail where it is.
        let folders = self.renames() && !self.mail.capabilities().labels;
        let threads = self
            .db
            .write(move |c| {
                let mut touched = Vec::new();
                if folders {
                    let held = remote_refs::in_mailbox_where(c, account_id, &key, |_, _| true)?;
                    let erase: Vec<_> = held
                        .into_iter()
                        .map(|message_id| Change::Erase { message_id })
                        .collect();
                    touched.extend(messages::apply(c, account_id, &erase)?.threads);
                }
                touched.extend(mailboxes::delete(c, account_id, &key)?);
                Ok(touched)
            })
            .await?;
        self.emit(ChangeEvent::LabelsChanged { account_id });
        self.emit_threads(threads.into_iter().collect::<BTreeSet<_>>());
        self.follow_folders(&[]).await;
        Ok(())
    }

    /// A person's mailbox as the label the window and the assistant read.
    fn user_label(&self, remote: &RemoteMailbox) -> Label {
        Label {
            role: remote.role,
            account_id: self.account_id,
            id: remote.id.clone(),
            name: remote.name.clone(),
            kind: LabelKind::User,
            color: remote.color.clone(),
        }
    }
}
