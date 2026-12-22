//! What a mail action leaves stale in the window, and moving on from mail
//! that has left the list.
//!
//! The window's buttons, Undo, Delete Forever, the assistant and the
//! notification buttons all change mail, and each used to pick its own
//! refresh afterwards. [`Aftermath::of`] answers that once, with no widget
//! in sight, and [`MainWindow::after_mail`] carries it out. [`leaves`] says
//! whether an action takes mail out of a mailbox, and
//! [`MainWindow::move_on`] is the one way the window steps past it.

use std::rc::Rc;

use mailrs_domain::{FlagColor, Folder, MailSet, Role, Target, ThreadSummary};
use mailrs_sync::{History, MailAction, Outcome, TriageAction};

use super::MainWindow;
use crate::ui::conversation::ConversationView;
use crate::ui::{Mailbox, Standard};

/// What changed the mail.
#[derive(Debug, Clone, Copy)]
pub(super) enum Cause<'a> {
    /// A button, the assistant, a notification or the thread run ran the
    /// action. `History::Skip` marks one taken on the reader's behalf,
    /// such as marking a thread read or cancelling a reminder.
    Did(&'a MailAction, History),
    /// Undo reversed an action. What it puts back reaches past the
    /// action's own targets' labels: earlier flag colours and reminders.
    Undid,
    /// Delete Forever erased the mail.
    Erased,
}

/// The flag colour a conversation on screen shows after the action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Flag {
    /// The action left flags alone.
    Keep,
    /// Show this colour, or no flag, on the conversations the action changed.
    Paint(Option<FlagColor>),
    /// Read every conversation's colour from the store again. Undo puts
    /// back colours from before, which the window never knew.
    Reread,
}

/// The parts of the window a mail action leaves stale. The store's change
/// events redraw the rows of a mailbox the store lists; this names the
/// rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Aftermath {
    /// Step past the mail now. Erased mail moves on only once Gmail has
    /// taken it, since a missing permission leaves every row in place.
    /// The rest move on before Gmail answers; see [`leaves`].
    pub move_on: bool,
    /// Take the changed rows out of the list at once. No change event
    /// names erased mail or a dismissed follow-up.
    pub drop_rows: bool,
    /// Ask which changed rows have left the Gmail folder on screen.
    pub prune: bool,
    /// Forget what the server answered and list the folder, smart mailbox
    /// or search on screen again. Mail moved or put back can add rows only
    /// a fresh search shows.
    pub relist_remote: bool,
    /// Read the counts, the list and the open conversations again.
    pub refresh: bool,
    /// Read the sidebar counts again.
    pub counts: bool,
    pub flag: Flag,
    /// The Remind Me list and its count.
    pub reminders: bool,
    /// The Follow Up list and its count.
    pub follow_ups: bool,
}

impl Aftermath {
    const NOTHING: Aftermath = Aftermath {
        move_on: false,
        drop_rows: false,
        prune: false,
        relist_remote: false,
        refresh: false,
        counts: false,
        flag: Flag::Keep,
        reminders: false,
        follow_ups: false,
    };

    /// What `cause` leaves stale while `mailbox` is on screen, given what
    /// came of it.
    pub(super) fn of(cause: Cause, mailbox: &Mailbox, outcome: &Outcome) -> Aftermath {
        if outcome.done.is_empty() {
            return Aftermath::NOTHING;
        }
        match cause {
            Cause::Did(action, history) => Aftermath {
                prune: history == History::Record,
                // A read mark taken on the reader's behalf changes one row,
                // which the store's change event redraws in place; listing
                // the folder again would drop the pages scrolled to.
                relist_remote: (history == History::Skip && !is_read_mark(action))
                    || (history == History::Record && relists(action, mailbox)),
                refresh: matches!(action, MailAction::Flag(_)),
                flag: match action {
                    MailAction::Flag(color) => Flag::Paint(*color),
                    _ => Flag::Keep,
                },
                reminders: matches!(
                    action,
                    MailAction::Remind { .. } | MailAction::CancelReminder
                ),
                follow_ups: *action == MailAction::DismissFollowUp,
                drop_rows: *action == MailAction::DismissFollowUp,
                ..Aftermath::NOTHING
            },
            // The store's change events cover every mailbox the store
            // lists, so one reload is enough there; a Gmail folder needs a
            // fresh search instead.
            Cause::Undid => Aftermath {
                relist_remote: mailbox.is_remote(),
                counts: mailbox.is_remote(),
                refresh: !mailbox.is_remote(),
                flag: Flag::Reread,
                reminders: true,
                ..Aftermath::NOTHING
            },
            Cause::Erased => Aftermath {
                move_on: true,
                drop_rows: true,
                refresh: true,
                ..Aftermath::NOTHING
            },
        }
    }
}

fn is_read_mark(action: &MailAction) -> bool {
    *action == MailAction::Triage(TriageAction::MarkRead)
}

/// Whether `mailbox`, which lists through a server search, has to search
/// again after `action`. Pruning takes rows out of a folder but cannot add
/// the mail an action moved into it, and a smart mailbox or a search has
/// no way to tell which rows still match without asking again.
fn relists(action: &MailAction, mailbox: &Mailbox) -> bool {
    match mailbox {
        Mailbox::Folder { .. } => moves_mail(action) && !leaves(action, mailbox),
        Mailbox::Smart(_) | Mailbox::Search { .. } => true,
        _ => false,
    }
}

/// Whether `action` can put mail in a place it was not, rather than only
/// mark it.
fn moves_mail(action: &MailAction) -> bool {
    match action {
        MailAction::Triage(triage) => !matches!(
            triage,
            TriageAction::MarkRead
                | TriageAction::MarkUnread
                | TriageAction::Star
                | TriageAction::Unstar
        ),
        MailAction::Remind { .. }
        | MailAction::CancelReminder
        | MailAction::Mute { .. }
        | MailAction::Label { .. }
        // A carry to another account is the fullest move there is.
        | MailAction::MoveTo { .. } => true,
        MailAction::Flag(_) | MailAction::DismissFollowUp => false,
    }
}

/// Whether `action` takes its targets out of `mailbox`'s list.
pub(super) fn leaves(action: &MailAction, mailbox: &Mailbox) -> bool {
    match action {
        MailAction::Triage(triage) => leaves_list(mailbox, triage),
        MailAction::Mute { muted: true } => leaves_list(mailbox, &TriageAction::Mute),
        MailAction::Mute { muted: false } => leaves_list(mailbox, &TriageAction::Unmute),
        // A reminder archives the mail and lists it under Remind Me.
        MailAction::Remind { .. } => {
            *mailbox != Mailbox::Reminders && leaves_list(mailbox, &TriageAction::Archive)
        }
        MailAction::CancelReminder => *mailbox == Mailbox::Reminders,
        MailAction::DismissFollowUp => *mailbox == Mailbox::FollowUp,
        // A carry to another account leaves whatever list showed it:
        // the account that held the mail no longer holds it, and a mark
        // such as Flagged lists it again only as the other account's.
        // Rows of the destination account's own, which a mixed drop
        // carries along, take the ordinary label change instead and may
        // well stay in view; pruning them early is a small cost paid to
        // knowing the action, not each row, before the run.
        MailAction::MoveTo { .. } => true,
        MailAction::Flag(_) | MailAction::Label { .. } => false,
    }
}

/// Whether `action` takes the targets out of `mailbox`'s list.
fn leaves_list(mailbox: &Mailbox, action: &TriageAction) -> bool {
    let folder = mailbox.folder();
    let listed = listed_set(mailbox);
    // A change of mail sets leaves the list that shows the set it takes
    // away, and the Archive once it puts the mail back in the inbox. Sent,
    // Flagged and a search keep listing mail that only gained a label.
    let adds = |set: &MailSet| match set {
        MailSet::Role(Role::Inbox) => folder == Some(Folder::Archive),
        MailSet::Role(Role::Trash) => folder != Some(Folder::Trash),
        MailSet::Role(Role::Junk) => folder != Some(Folder::Junk),
        _ => false,
    };
    let removes = |set: &MailSet| listed.as_ref() == Some(set);
    match action {
        // The window adds and removes a person's labels by their ids.
        TriageAction::AddLabel(id) => adds(&MailSet::Mailbox(id.clone())),
        TriageAction::RemoveLabel(id) => removes(&MailSet::Mailbox(id.clone())),
        TriageAction::Relabel { add, remove } => {
            add.iter().any(adds) || remove.iter().any(|s| removes(s) && !add.contains(s))
        }
        // A move takes the mail out of every mailbox but the one it lands in.
        TriageAction::MoveTo(id) => listed.as_ref().is_some_and(|set| {
            matches!(set, MailSet::Role(_) | MailSet::Mailbox(_))
                && *set != MailSet::Mailbox(id.clone())
        }),
        TriageAction::Unstar => removes(&MailSet::flagged()),
        TriageAction::Archive => !matches!(folder, Some(Folder::AllMail | Folder::Archive)),
        TriageAction::Trash => folder != Some(Folder::Trash),
        TriageAction::Junk => folder != Some(Folder::Junk),
        TriageAction::Untrash => folder == Some(Folder::Trash),
        TriageAction::NotJunk => folder == Some(Folder::Junk),
        TriageAction::Mute => {
            !matches!(folder, Some(Folder::AllMail | Folder::Archive)) && !lists_muted(mailbox)
        }
        TriageAction::Unmute => lists_muted(mailbox),
        _ => false,
    }
}

/// The mail set a mailbox lists, when it lists one: its own, or what the
/// Trash and Junk folders stand for.
fn listed_set(mailbox: &Mailbox) -> Option<MailSet> {
    match mailbox {
        Mailbox::Unified(which) | Mailbox::Standard { which, .. } => Some(which.set()),
        Mailbox::Label { label_id, .. } => Some(MailSet::Mailbox(label_id.clone())),
        Mailbox::Set { set, .. } => Some(set.clone()),
        Mailbox::Folder {
            folder: Folder::Trash,
            ..
        } => Some(MailSet::Role(Role::Trash)),
        Mailbox::Folder {
            folder: Folder::Junk,
            ..
        } => Some(MailSet::Role(Role::Junk)),
        _ => None,
    }
}

/// Whether `mailbox` is the Muted list, unified or for one account.
fn lists_muted(mailbox: &Mailbox) -> bool {
    mailbox.standard() == Some(Standard::Muted)
}

/// Whether `row` is mail `target` names: the thread, or its one message
/// when the target names one.
pub(super) fn covers(target: &Target, row: &ThreadSummary) -> bool {
    target.account_id == row.account_id
        && target.thread_id == row.id
        && (target.message_id.is_none() || target.message_id == row.message_id)
}

impl MainWindow {
    /// Steps past the mail `view` shows. The main window opens the row
    /// in the last navigation direction when enabled in preferences, and
    /// hides the conversation pane when the list has no other row. A
    /// conversation in a window of its own has nowhere to go, so the
    /// window closes.
    pub(super) fn move_on(self: &Rc<Self>, view: &ConversationView) {
        if view.detached() {
            return view.close_detached();
        }
        let follow_direction = self.settings_with(|s| s.follow_selection_direction);
        let next = self.list.neighbour_of_selected(follow_direction);
        self.conversation.leave();
        match next {
            Some(next) => self
                .list
                .select(next.account_id, &next.id, next.message_id.as_deref()),
            None => {
                self.list.unselect();
                self.nav.set_show_content(false);
            }
        }
    }

    /// Redraws what a mail action from the assistant or a notification
    /// changed.
    pub(super) fn mail_changed(self: &Rc<Self>, action: &MailAction, outcome: &Outcome) {
        self.in_flight.forget_newest();
        self.after_mail(Cause::Did(action, History::Record), outcome, None);
    }

    /// Brings the window in line after the tray marked every inbox read.
    /// The store's change events redraw what the store lists; a listing
    /// the server answered asks again.
    pub(super) fn inboxes_read(self: &Rc<Self>) {
        if self.shown().is_remote() {
            self.core.forget_remote();
            self.listing.reload_remote();
            self.refresh_counts();
        }
    }

    /// Brings the window back in line after `cause`. `view` is the
    /// conversation the action was taken from, when there was one.
    pub(super) fn after_mail(
        self: &Rc<Self>,
        cause: Cause,
        outcome: &Outcome,
        view: Option<&ConversationView>,
    ) {
        let after = Aftermath::of(cause, &self.shown(), outcome);
        let done = &outcome.done;
        if after.move_on
            && let Some(view) = view
            && (view.detached() || self.selection_among(done))
        {
            self.move_on(view);
        }
        if after.drop_rows {
            self.list
                .retain(|row| !done.iter().any(|target| covers(target, row)));
        }
        if after.prune {
            self.listing.prune(done.to_vec());
        }
        if after.relist_remote {
            self.core.forget_remote();
            self.listing.reload_remote();
        }
        if after.refresh {
            self.listing.everything();
        }
        if after.counts {
            self.refresh_counts();
        }
        match after.flag {
            Flag::Keep => {}
            Flag::Paint(color) => {
                for view in self.views() {
                    if view.read(|o| o.among(done)) == Some(true) {
                        view.set_flag_color(color);
                    }
                }
            }
            Flag::Reread => self.refresh_flag_color(),
        }
        if after.reminders {
            self.reminders_changed();
        }
        if after.follow_ups {
            self.follow_ups_changed();
        }
    }

    /// Whether a selected row is among `done`. The reader may have moved
    /// to other mail while Gmail answered, and then there is nothing to
    /// step past.
    fn selection_among(&self, done: &[Target]) -> bool {
        self.list
            .selected_rows()
            .iter()
            .any(|row| done.iter().any(|target| covers(target, row)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_sync::Failure;

    fn inbox() -> Mailbox {
        Mailbox::Unified(Standard::Inbox)
    }

    fn folder(folder: Folder) -> Mailbox {
        Mailbox::Folder {
            account_id: None,
            folder,
        }
    }

    fn done() -> Outcome {
        Outcome {
            done: vec![Target::thread(1, "t1")],
            failed: vec![],
            recorded: None,
        }
    }

    fn after(cause: Cause, mailbox: Mailbox) -> Aftermath {
        Aftermath::of(cause, &mailbox, &done())
    }

    #[test]
    fn an_action_that_changed_nothing_leaves_nothing_stale() {
        let failed = Outcome {
            done: vec![],
            failed: vec![Failure {
                target: Target::thread(1, "t1"),
                error: "gone".into(),
            }],
            recorded: None,
        };
        let archive = MailAction::Triage(TriageAction::Archive);
        for cause in [
            Cause::Did(&archive, History::Record),
            Cause::Undid,
            Cause::Erased,
        ] {
            assert_eq!(Aftermath::of(cause, &inbox(), &failed), Aftermath::NOTHING);
        }
    }

    #[test]
    fn a_label_change_prunes_a_gmail_folder_and_leaves_the_rest_to_the_store() {
        let archive = MailAction::Triage(TriageAction::Archive);
        let after = after(Cause::Did(&archive, History::Record), inbox());
        assert_eq!(
            after,
            Aftermath {
                prune: true,
                ..Aftermath::NOTHING
            }
        );
    }

    #[test]
    fn mail_moved_into_the_folder_on_screen_lists_it_again() {
        let triage = |action| MailAction::Triage(action);
        let did = |action: &MailAction, mailbox| {
            Aftermath::of(Cause::Did(action, History::Record), &mailbox, &done())
        };
        // Trashed from another window while the Trash is on screen: only
        // a fresh listing shows it, since pruning only takes rows away.
        let trashed = did(&triage(TriageAction::Trash), folder(Folder::Trash));
        assert!(trashed.relist_remote);
        let archived = did(&triage(TriageAction::Archive), folder(Folder::AllMail));
        assert!(archived.relist_remote);
        // Mail that left the folder goes row by row, with no new search.
        let junked = did(&triage(TriageAction::Junk), folder(Folder::Trash));
        assert!(junked.prune && !junked.relist_remote);
        // Marks and a store mailbox cost no search.
        let read = did(&triage(TriageAction::MarkRead), folder(Folder::Trash));
        assert!(!read.relist_remote);
        // Nor does the read mark made on the reader's behalf.
        let shown = Aftermath::of(
            Cause::Did(&triage(TriageAction::MarkRead), History::Skip),
            &folder(Folder::Trash),
            &done(),
        );
        assert!(!shown.relist_remote);
        assert!(!did(&triage(TriageAction::Trash), inbox()).relist_remote);
    }

    #[test]
    fn a_smart_mailbox_or_a_search_lists_again_after_any_change() {
        let smart = Mailbox::Smart(mailrs_domain::SmartMailbox {
            trash_sent_without_asking: false,
            unread_count: Default::default(),
            id: "s1".into(),
            name: "Ann".into(),
            account: None,
            match_all: true,
            conditions: vec![],
        });
        let search = Mailbox::Search {
            query: "kites".into(),
            account_id: None,
        };
        for mailbox in [smart, search] {
            for action in [
                MailAction::Triage(TriageAction::Trash),
                MailAction::Triage(TriageAction::MarkRead),
            ] {
                let after = Aftermath::of(Cause::Did(&action, History::Record), &mailbox, &done());
                assert!(after.relist_remote, "{mailbox:?} after {action:?}");
            }
        }
    }

    #[test]
    fn mail_put_back_on_the_readers_behalf_lists_a_gmail_folder_again() {
        let cancel = MailAction::CancelReminder;
        let after = after(Cause::Did(&cancel, History::Skip), inbox());
        assert!(after.relist_remote);
        assert!(!after.prune);
        assert!(after.reminders);
    }

    #[test]
    fn a_flag_paints_its_colour_and_rereads_the_flag_mailboxes() {
        let red = MailAction::Flag(Some(FlagColor::Red));
        let after = after(Cause::Did(&red, History::Record), inbox());
        assert_eq!(after.flag, Flag::Paint(Some(FlagColor::Red)));
        assert!(after.refresh);
    }

    #[test]
    fn a_dismissed_follow_up_leaves_the_list_at_once() {
        let dismiss = MailAction::DismissFollowUp;
        let after = after(Cause::Did(&dismiss, History::Record), Mailbox::FollowUp);
        assert!(after.drop_rows);
        assert!(after.follow_ups);
        assert!(!after.move_on, "the caller moved on before the action");
    }

    #[test]
    fn undo_rereads_what_it_put_back_and_searches_a_gmail_folder_again() {
        let local = after(Cause::Undid, inbox());
        assert!(local.refresh && !local.relist_remote && !local.counts);
        let remote = after(Cause::Undid, folder(Folder::Trash));
        assert!(remote.relist_remote && remote.counts && !remote.refresh);
        for undone in [local, remote] {
            assert_eq!(undone.flag, Flag::Reread);
            assert!(undone.reminders);
        }
    }

    #[test]
    fn erased_mail_moves_on_and_goes_from_the_list_once_gmail_took_it() {
        let after = after(Cause::Erased, folder(Folder::Trash));
        assert!(after.move_on && after.drop_rows && after.refresh);
        assert!(!after.prune, "the rows go at once");
    }

    #[test]
    fn the_muted_list_is_the_standard_muted_mailbox() {
        assert!(lists_muted(&Mailbox::Unified(Standard::Muted)));
        assert!(lists_muted(&Mailbox::Standard {
            account_id: 1,
            which: Standard::Muted,
        }));
        assert!(!lists_muted(&inbox()));
        assert!(!lists_muted(&Mailbox::Reminders));
    }

    #[test]
    fn mail_leaves_a_list_only_when_the_action_takes_it_out_of_that_mailbox() {
        let all_mail = folder(Folder::AllMail);
        let triage = |action| MailAction::Triage(action);
        assert!(leaves(&triage(TriageAction::Archive), &inbox()));
        assert!(!leaves(&triage(TriageAction::Archive), &all_mail));
        assert!(!leaves(
            &triage(TriageAction::Archive),
            &folder(Folder::Archive)
        ));
        assert!(leaves(
            &triage(TriageAction::Trash),
            &folder(Folder::Archive)
        ));
        assert!(leaves(&triage(TriageAction::Trash), &all_mail));
        assert!(!leaves(&triage(TriageAction::MarkRead), &inbox()));
        assert!(!leaves(&MailAction::Mute { muted: true }, &all_mail));
        assert!(leaves(
            &MailAction::Mute { muted: false },
            &Mailbox::Unified(Standard::Muted)
        ));
        assert!(!leaves(&MailAction::Flag(None), &inbox()));
    }

    #[test]
    fn a_label_change_leaves_only_the_list_of_the_label_it_takes_away() {
        let triage = |action| MailAction::Triage(action);
        let work = Mailbox::Label {
            account_id: 1,
            label_id: "Work".into(),
            name: "Work".into(),
        };
        let relabel =
            |add: Vec<MailSet>, remove: Vec<MailSet>| triage(TriageAction::Relabel { add, remove });
        let named = |id: &str| MailSet::Mailbox(id.into());
        let in_inbox = || MailSet::Role(Role::Inbox);
        // Filed from Work into Travel: gone from Work.
        assert!(leaves(
            &relabel(vec![named("Travel")], vec![named("Work")]),
            &work
        ));
        assert!(leaves(
            &relabel(vec![named("Travel")], vec![in_inbox()]),
            &inbox()
        ));
        assert!(!leaves(
            &relabel(vec![named("Travel")], vec![named("Work")]),
            &inbox()
        ));
        // Out of Work into All Mail.
        assert!(leaves(
            &triage(TriageAction::RemoveLabel("Work".into())),
            &work
        ));
        assert!(!leaves(
            &triage(TriageAction::RemoveLabel("Work".into())),
            &inbox()
        ));
        // Moved into the Work folder: gone from every list but Work's.
        let move_to = |id: &str| triage(TriageAction::MoveTo(id.into()));
        assert!(leaves(&move_to("Work"), &inbox()));
        assert!(leaves(&move_to("Travel"), &work));
        assert!(!leaves(&move_to("Work"), &work));
        // Flagged and a search list mail wherever it sits.
        assert!(!leaves(
            &move_to("Work"),
            &Mailbox::Unified(Standard::Flagged)
        ));
        let search = Mailbox::Search {
            query: "kites".into(),
            account_id: None,
        };
        assert!(!leaves(&move_to("Work"), &search));
        // Sent and Starred keep mail that only gained a label.
        let sent = Mailbox::Unified(Standard::Sent);
        assert!(!leaves(
            &triage(TriageAction::AddLabel("Travel".into())),
            &sent
        ));
        assert!(!leaves(&relabel(vec![in_inbox()], vec![]), &sent));
        // Back into the inbox from the Archive, and out of Junk.
        let archive = folder(Folder::Archive);
        assert!(leaves(&relabel(vec![in_inbox()], vec![]), &archive));
        assert!(leaves(
            &relabel(vec![], vec![MailSet::Role(Role::Junk)]),
            &folder(Folder::Junk)
        ));
        assert!(!leaves(&triage(TriageAction::Star), &inbox()));
        assert!(leaves(
            &triage(TriageAction::Unstar),
            &Mailbox::Unified(Standard::Flagged)
        ));
    }

    #[test]
    fn a_reminder_takes_mail_out_of_every_list_but_its_own_and_all_mail() {
        let remind = MailAction::Remind { at: 1 };
        assert!(leaves(&remind, &inbox()));
        assert!(!leaves(&remind, &Mailbox::Reminders));
        assert!(!leaves(&remind, &folder(Folder::AllMail)));
        assert!(leaves(&MailAction::CancelReminder, &Mailbox::Reminders));
        assert!(leaves(&MailAction::DismissFollowUp, &Mailbox::FollowUp));
    }

    #[test]
    fn a_target_covers_its_thread_or_only_its_one_message() {
        let row = |message: Option<&str>| ThreadSummary {
            account_id: 1,
            id: "t1".into(),
            message_id: message.map(Into::into),
            ..ThreadSummary::default()
        };
        assert!(covers(&Target::thread(1, "t1"), &row(None)));
        assert!(covers(&Target::thread(1, "t1"), &row(Some("m1"))));
        let one = Target {
            message_id: Some("m1".into()),
            ..Target::thread(1, "t1")
        };
        assert!(covers(&one, &row(Some("m1"))));
        assert!(!covers(&one, &row(Some("m2"))));
        assert!(!covers(&Target::thread(2, "t1"), &row(None)));
    }
}
