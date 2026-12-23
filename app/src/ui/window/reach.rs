//! What an action taken from one conversation view reaches.
//!
//! The main window's buttons and keys act on the selected rows, or on the
//! open conversation when one row or none is selected. A conversation in a
//! window of its own has no list behind it and acts on itself, in the
//! mailbox it was opened from. [`Reach::new`] holds that rule with no
//! widget in sight; [`MainWindow::reach`] feeds it what a view shows.

use std::borrow::Borrow;

use mailrs_domain::{AccountId, Target, ThreadSummary};

use super::MainWindow;
use super::gates::{self, Scene};
use super::triage::Marks;
use crate::ui::Mailbox;
use crate::ui::conversation::ConversationView;
use mailrs_client::offered::Filing;
use mailrs_client::open_thread::OpenThread;

/// The mail an action applies to and where it was picked from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Reach {
    /// The threads or messages the action changes. Empty when nothing is
    /// selected or open.
    pub targets: Vec<Target>,
    /// What the targets carry: any of them unread, all of them flagged.
    pub marks: Marks,
    /// Whether every target is muted. False when there are none.
    pub muted: bool,
    /// The mailbox the targets were picked from, which decides what
    /// Delete and Junk come to.
    pub mailbox: Mailbox,
}

/// The conversation a view has open, as far as [`Reach`] cares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Open {
    pub target: Target,
    pub marks: Marks,
    pub muted: bool,
}

impl Open {
    fn of(open: &OpenThread) -> Open {
        Open {
            target: open.target(),
            marks: Marks::from_open(open),
            muted: open.muted(),
        }
    }
}

impl Reach {
    /// One row of the list showing `mailbox`, selected or not.
    pub(super) fn row(row: &ThreadSummary, mailbox: Mailbox) -> Reach {
        Reach {
            targets: vec![Target::from_row(row)],
            marks: Marks::from_row(row),
            muted: row.muted,
            mailbox,
        }
    }

    /// Several selected rows win over the open conversation, which shows
    /// only one of them. With one row or none selected, the open
    /// conversation stands for the selection, and a lone row counts when
    /// nothing is open yet. A conversation still loading stands in place
    /// of the one being left, which a key must not reach.
    pub(super) fn new<R: Borrow<ThreadSummary>>(
        selected: &[R],
        open: Option<Open>,
        loading: Option<Target>,
        mailbox: Mailbox,
    ) -> Reach {
        let selected = || selected.iter().map(Borrow::borrow);
        let open = match loading {
            Some(target) if open.as_ref().is_none_or(|o| o.target != target) => {
                let row = selected().find(|r| Target::from_row(r) == target);
                Some(Open {
                    marks: row.map(Marks::from_row).unwrap_or_default(),
                    muted: row.is_some_and(|r| r.muted),
                    target,
                })
            }
            _ => open,
        };
        if selected().len() > 1 {
            return Reach {
                targets: selected().map(Target::from_row).collect(),
                marks: Marks {
                    unread: selected().any(|r| r.unread),
                    flagged: selected().all(|r| r.starred),
                },
                muted: selected().all(|r| r.muted),
                mailbox,
            };
        }
        match open {
            Some(open) => Reach {
                targets: vec![open.target],
                marks: open.marks,
                muted: open.muted,
                mailbox,
            },
            None => Reach {
                targets: selected().map(Target::from_row).collect(),
                marks: selected().next().map(Marks::from_row).unwrap_or_default(),
                muted: selected().next().is_some_and(|r| r.muted),
                mailbox,
            },
        }
    }
}

impl MainWindow {
    /// What an action on `view` reaches. A conversation in a window of its
    /// own ignores the main window's selection.
    pub(super) fn reach(&self, view: &ConversationView) -> Reach {
        let selected = match view.detached() {
            true => Vec::new(),
            false => self.list.selected_rows(),
        };
        Reach::new(
            &selected,
            view.read(Open::of),
            view.loading_target(),
            self.mailbox_of(view),
        )
    }

    /// Words the Labels button of `view` the way the picker it opens words
    /// itself: for `accounts`, the ones an action on it reaches, or with
    /// none, for the accounts of the mailbox `view` was opened from.
    pub(super) fn word_filing(
        &self,
        view: &ConversationView,
        accounts: impl IntoIterator<Item = AccountId>,
    ) {
        let reached: Vec<AccountId> = accounts.into_iter().collect();
        let shown = self.accounts_of(&self.mailbox_of(view));
        view.set_filing(Filing::picker(&reached, &shown, |id| self.offers(id)));
        let tags = mailrs_client::offered::tags_on(
            if reached.is_empty() { &shown } else { &reached },
            |id| self.offers(id),
        );
        view.set_tags_on(tags);
    }

    /// What the gate table reads for the main window now: the accounts
    /// the selection reaches, or with none the accounts of the mailbox.
    pub(super) fn scene(&self) -> Scene {
        let mailbox = self.shown();
        let mut ids: Vec<AccountId> = self
            .reach(&self.conversation)
            .targets
            .iter()
            .map(|t| t.account_id)
            .collect();
        if ids.is_empty() {
            ids = self.accounts_of(&mailbox);
        }
        Scene {
            space: self.space(),
            mailbox,
            detached: false,
            open: self
                .conversation
                .read(|o| o.account_id)
                .map(|id| self.offers(id)),
            reached: ids.into_iter().map(|id| (id, self.offers(id))).collect(),
            all: self
                .mail_accounts()
                .iter()
                .map(|a| self.offers(a.id))
                .collect(),
        }
    }

    /// Sets the main window's gated actions from `scene`, and tells the
    /// conversation whether Categorize Sender shows.
    pub(super) fn gate(&self, scene: &Scene) {
        let table = gates::table(scene);
        gates::apply(&self.actions, &table);
        if scene.open.is_some() {
            self.conversation
                .offer_categorize_sender(gates::allows(&table, "categorize-sender"));
        }
    }

    /// Sets again what each conversation on screen offers, from what its
    /// accounts offer now. An account offers everything until it starts,
    /// so a gate set while it was starting may be out of date once it
    /// runs.
    pub(super) fn follow_gates(&self) {
        if let Some(account_id) = self.conversation.read(|o| o.account_id) {
            self.conversation
                .set_categorize_choices(&mailrs_client::offered::categorize_choices(
                    self.offers(account_id),
                ));
        }
        let shown = self.shown();
        let accounts: Vec<AccountId> = self
            .reach(&self.conversation)
            .targets
            .iter()
            .map(|t| t.account_id)
            .collect();
        let reached = match accounts.is_empty() {
            true => self.accounts_of(&shown),
            false => accounts.clone(),
        };
        self.word_buttons(&self.conversation, &shown, reached);
        self.word_filing(&self.conversation, accounts);
        self.gate(&self.scene());
        // Collected first, so word_filing (which borrows `detached`
        // through mailbox_of) does not run while this loop holds it. A
        // window that closed between gates drops out of `detached` here,
        // the same way `views` prunes it, so the list holds one entry per
        // window opened rather than growing with every one closed.
        let mut windows = Vec::new();
        self.detached
            .borrow_mut()
            .retain(|held| match held.view.upgrade() {
                Some(view) => {
                    windows.push((
                        view,
                        held.mailbox.clone(),
                        held.account_id,
                        held.actions.clone(),
                    ));
                    true
                }
                None => false,
            });
        for (view, mailbox, account_id, actions) in windows {
            self.word_buttons(&view, &mailbox, [account_id]);
            self.word_filing(&view, [account_id]);
            self.gate_window(&actions, &view, &mailbox, account_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Standard;

    fn inbox() -> Mailbox {
        Mailbox::Unified(Standard::Inbox)
    }

    fn row(id: &str, unread: bool, starred: bool, muted: bool) -> ThreadSummary {
        ThreadSummary {
            account_id: 1,
            id: id.into(),
            unread,
            starred,
            muted,
            ..ThreadSummary::default()
        }
    }

    fn open(id: &str) -> Open {
        Open {
            target: Target::thread(1, id),
            marks: Marks {
                unread: true,
                flagged: true,
            },
            muted: true,
        }
    }

    #[test]
    fn several_selected_rows_win_over_the_open_conversation() {
        let rows = [row("a", false, true, true), row("b", true, false, true)];
        let reach = Reach::new(&rows, Some(open("a")), None, inbox());
        assert_eq!(
            reach.targets,
            vec![Target::thread(1, "a"), Target::thread(1, "b")]
        );
        assert_eq!(
            reach.marks,
            Marks {
                unread: true,
                flagged: false
            }
        );
        assert!(reach.muted);
    }

    #[test]
    fn the_open_conversation_stands_for_one_selected_row() {
        let rows = [row("a", false, false, false)];
        let reach = Reach::new(&rows, Some(open("a")), None, inbox());
        assert_eq!(reach.targets, vec![Target::thread(1, "a")]);
        assert_eq!(reach.marks, open("a").marks);
        assert!(reach.muted);
    }

    #[test]
    fn a_conversation_still_loading_stands_in_for_the_one_being_left() {
        let rows = [row("b", true, false, false)];
        let reach = Reach::new(
            &rows,
            Some(open("a")),
            Some(Target::thread(1, "b")),
            inbox(),
        );
        assert_eq!(reach.targets, vec![Target::thread(1, "b")]);
        assert_eq!(
            reach.marks,
            Marks {
                unread: true,
                flagged: false
            }
        );
    }

    #[test]
    fn a_conversation_loading_beside_the_selection_still_wins() {
        let rows = [row("a", false, false, false)];
        let reach = Reach::new(
            &rows,
            Some(open("a")),
            Some(Target::thread(1, "c")),
            inbox(),
        );
        assert_eq!(reach.targets, vec![Target::thread(1, "c")]);
    }

    #[test]
    fn a_lone_row_counts_before_its_conversation_opens() {
        let rows = [row("a", true, true, true)];
        let reach = Reach::new(&rows, None, None, inbox());
        assert_eq!(reach.targets, vec![Target::thread(1, "a")]);
        assert_eq!(
            reach.marks,
            Marks {
                unread: true,
                flagged: true
            }
        );
        assert!(reach.muted);
    }

    #[test]
    fn a_row_reaches_itself_with_its_own_marks() {
        let reach = Reach::row(&row("b", true, true, false), inbox());
        assert_eq!(reach.targets, vec![Target::thread(1, "b")]);
        assert_eq!(
            reach.marks,
            Marks {
                unread: true,
                flagged: true
            }
        );
        assert!(!reach.muted);
    }

    #[test]
    fn nothing_selected_or_open_reaches_nothing() {
        let reach = Reach::new::<ThreadSummary>(&[], None, None, Mailbox::Scheduled);
        assert!(reach.targets.is_empty());
        assert_eq!(reach.marks, Marks::default());
        assert!(!reach.muted);
        assert_eq!(reach.mailbox, Mailbox::Scheduled);
    }
}
