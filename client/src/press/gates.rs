//! The one table of the window's action gates, and the words some of them
//! take: whether each action is on, from the space, the mailbox, what the
//! accounts offer, and whether the action belongs to a conversation in a
//! window of its own. The main window, a separate window and the Mac app
//! all read it, so they cannot disagree about what a mailbox allows.

use mailrs_domain::translate::gettext;
use mailrs_domain::{AccountId, Folder};
use mailrs_sync::{Mailbox, Offers};

use crate::press::triage::deletes;
use crate::settings::Space;

/// One action's gate: its name, and whether it is on.
pub type Gate = (&'static str, bool);

/// The Outbox's own actions.
pub const OUTBOX: [&str; 3] = ["outbox-send", "outbox-edit", "outbox-delete"];

/// What the table is read for.
pub struct Scene {
    pub space: Space,
    pub tasks_enabled: bool,
    pub mailbox: Mailbox,
    /// A separate window holds one conversation and none of the main
    /// window's list, calendar or account actions.
    pub detached: bool,
    /// What the account of the open conversation offers, once there is one.
    pub open: Option<Offers>,
    /// The accounts an action on the conversation reaches, and what each
    /// offers. Never empty while an account exists: with nothing selected
    /// it holds the accounts of the mailbox.
    pub reached: Vec<(AccountId, Offers)>,
    /// What every account with mail offers.
    pub all: Vec<Offers>,
}

/// Whether the Outbox's actions are on over `mailbox`.
pub fn outbox(mailbox: &Mailbox) -> bool {
    *mailbox == Mailbox::Outbox
}

/// Every gate of `scene`, by action name.
pub fn table(scene: &Scene) -> Vec<Gate> {
    let mut gates = vec![("add-task", scene.tasks_enabled)];
    if let Some(open) = scene.open {
        gates.extend(crate::offered::sender_actions(open));
    }
    let erases = scene
        .reached
        .iter()
        .any(|(_, offers)| offers.delete_forever);
    let rule_context = scene.space == Space::Mail
        && !matches!(scene.mailbox, Mailbox::Outbox | Mailbox::Scheduled)
        && scene.mailbox.standard() != Some(mailrs_sync::mailbox::Standard::Drafts);
    gates.push((
        "create-rule",
        rule_context
            && if scene.detached {
                scene.open.is_some_and(|offers| offers.rules)
            } else {
                scene.reached.len() == 1 && scene.reached[0].1.rules
            },
    ));
    gates.push((
        "message-create-rule",
        scene.open.is_some_and(|offers| offers.rules),
    ));
    gates.push(("trash", deletes(&scene.mailbox, erases)));
    gates.extend(OUTBOX.map(|name| (name, outbox(&scene.mailbox))));
    if !scene.detached {
        gates.push(("show-tasks", scene.tasks_enabled));
        let ids: Vec<AccountId> = scene.reached.iter().map(|(id, _)| *id).collect();
        let tags = crate::offered::tags_on(&ids, |id| {
            scene
                .reached
                .iter()
                .find(|(reached, _)| *reached == id)
                .map_or(Offers::EVERYTHING, |(_, offers)| *offers)
        });
        gates.push(("tag", tags));
        gates.push(("dismiss-follow-up", scene.mailbox == Mailbox::FollowUp));
        for name in ["show-declined-events", "refresh-calendar", "print-week"] {
            gates.push((name, scene.space == Space::Calendar));
        }
        gates.extend(crate::offered::account_actions(&scene.all));
    }
    gates
}

/// Whether the table turns `name` on.
pub fn allows(gates: &[Gate], name: &str) -> bool {
    gates.iter().any(|(gate, on)| *gate == name && *on)
}

/// What the rows an action reaches are marked as.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Marks {
    pub muted: bool,
    pub flagged: bool,
    pub unread: bool,
}

/// The words the toolbar's and the menus' entries take from the mailbox and
/// the marks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    pub trash: String,
    pub junk: String,
    pub mute: String,
    pub flag: String,
    pub read: String,
}

/// The words for actions in `mailbox`, on rows marked `marks`.
pub fn words(mailbox: Option<&Mailbox>, marks: Marks) -> Words {
    words_in(mailbox.and_then(Mailbox::folder), marks)
}

/// The words for actions in `folder`, on rows marked `marks`.
pub fn words_in(folder: Option<Folder>, marks: Marks) -> Words {
    Words {
        trash: match folder {
            Some(Folder::Trash) => gettext("Delete Forever"),
            _ => gettext("Move to Trash"),
        },
        junk: match folder {
            Some(Folder::Junk) => gettext("Not Junk"),
            _ => gettext("Junk"),
        },
        mute: if marks.muted {
            gettext("Unmute")
        } else {
            gettext("Mute")
        },
        flag: if marks.flagged {
            gettext("Unflag")
        } else {
            gettext("Flag")
        },
        read: if marks.unread {
            gettext("Mark as Read")
        } else {
            gettext("Mark as Unread")
        },
    }
}

#[cfg(test)]
mod tests {
    use mailrs_domain::Folder;
    use mailrs_sync::mailbox::Standard;

    use super::*;
    use crate::press::triage::deletes;

    fn folder(folder: Folder) -> Mailbox {
        Mailbox::Folder {
            account_id: Some(1),
            folder,
        }
    }

    fn mailboxes() -> Vec<Mailbox> {
        vec![
            Mailbox::Unified(Standard::Inbox),
            Mailbox::Standard {
                account_id: 1,
                which: Standard::Inbox,
            },
            folder(Folder::Trash),
            folder(Folder::Archive),
            Mailbox::Outbox,
            Mailbox::FollowUp,
            Mailbox::Scheduled,
        ]
    }

    /// Gmail, an Outlook account that keeps tags, and an account that
    /// offers none of what the table asks.
    fn kinds() -> Vec<Offers> {
        vec![
            Offers::EVERYTHING,
            Offers {
                categories: false,
                focused: true,
                tags: true,
                ..Offers::EVERYTHING
            },
            Offers {
                categories: false,
                delete_forever: false,
                rules: false,
                focused: false,
                tags: false,
                auto_reply: false,
                ..Offers::EVERYTHING
            },
        ]
    }

    fn scene(space: Space, mailbox: &Mailbox, offers: Offers, detached: bool) -> Scene {
        Scene {
            space,
            tasks_enabled: true,
            mailbox: mailbox.clone(),
            detached,
            open: Some(offers),
            reached: vec![(1, offers)],
            all: vec![offers],
        }
    }

    fn on(gates: &[Gate], name: &str) -> bool {
        gates
            .iter()
            .find(|(gate, _)| *gate == name)
            .unwrap_or_else(|| panic!("no gate for {name}"))
            .1
    }

    #[test]
    fn main_and_detached_agree_on_what_both_hold() {
        for space in [Space::Mail, Space::Calendar, Space::Tasks, Space::Contacts] {
            for mailbox in mailboxes() {
                for offers in kinds() {
                    let main = table(&scene(space, &mailbox, offers, false));
                    let apart = table(&scene(space, &mailbox, offers, true));
                    for (name, enabled) in &apart {
                        assert_eq!(on(&main, name), *enabled, "{name} in {mailbox:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_separate_window_holds_none_of_the_main_windows_own_actions() {
        let apart = table(&scene(
            Space::Mail,
            &Mailbox::Outbox,
            Offers::EVERYTHING,
            true,
        ));
        for name in [
            "tag",
            "dismiss-follow-up",
            "refresh-calendar",
            "account-rules",
        ] {
            assert!(apart.iter().all(|(gate, _)| *gate != name), "{name}");
        }
    }

    #[test]
    fn each_gate_follows_its_own_inputs() {
        for mailbox in mailboxes() {
            for offers in kinds() {
                let main = table(&scene(Space::Mail, &mailbox, offers, false));
                assert_eq!(on(&main, "block-sender"), offers.rules);
                assert_eq!(
                    on(&main, "categorize-sender"),
                    (offers.categories || offers.focused) && offers.rules
                );
                assert_eq!(on(&main, "trash"), deletes(&mailbox, offers.delete_forever));
                assert_eq!(on(&main, "tag"), offers.tags);
                assert_eq!(on(&main, "dismiss-follow-up"), mailbox == Mailbox::FollowUp);
                for name in OUTBOX {
                    assert_eq!(on(&main, name), mailbox == Mailbox::Outbox);
                }
                assert!(!on(&main, "refresh-calendar"));
                assert_eq!(on(&main, "account-rules"), offers.rules);
                assert_eq!(on(&main, "account-vacation"), offers.auto_reply);
            }
        }
    }

    #[test]
    fn the_calendar_actions_follow_the_space() {
        let inbox = Mailbox::Unified(Standard::Inbox);
        for (space, shown) in [
            (Space::Mail, false),
            (Space::Calendar, true),
            (Space::Tasks, false),
            (Space::Contacts, false),
        ] {
            let main = table(&scene(space, &inbox, Offers::EVERYTHING, false));
            assert_eq!(on(&main, "refresh-calendar"), shown);
            assert_eq!(on(&main, "show-declined-events"), shown);
            assert_eq!(on(&main, "print-week"), shown);
        }
    }

    #[test]
    fn the_task_actions_go_with_tasks() {
        for enabled in [true, false] {
            let mut scene = scene(
                Space::Mail,
                &Mailbox::Unified(Standard::Inbox),
                Offers::EVERYTHING,
                false,
            );
            scene.tasks_enabled = enabled;
            let gates = table(&scene);
            assert_eq!(on(&gates, "add-task"), enabled);
            assert_eq!(on(&gates, "show-tasks"), enabled);
        }
    }

    #[test]
    fn tags_need_exactly_one_account_that_keeps_them() {
        let inbox = Mailbox::Unified(Standard::Inbox);
        let keeps = Offers {
            tags: true,
            ..Offers::EVERYTHING
        };
        let lacks = Offers::EVERYTHING;
        let mut two = scene(Space::Mail, &inbox, keeps, false);
        two.reached = vec![(1, keeps), (2, keeps)];
        assert!(!on(&table(&two), "tag"));
        let mut twice_one = scene(Space::Mail, &inbox, keeps, false);
        twice_one.reached = vec![(1, keeps), (1, keeps)];
        assert!(on(&table(&twice_one), "tag"));
        let mut one = scene(Space::Mail, &inbox, lacks, false);
        one.reached = vec![(1, lacks)];
        assert!(!on(&table(&one), "tag"));
    }

    #[test]
    fn delete_forever_needs_one_reached_account_that_erases() {
        let trash = folder(Folder::Trash);
        let erases = Offers::EVERYTHING;
        let keeps = Offers {
            delete_forever: false,
            ..Offers::EVERYTHING
        };
        let mut mixed = scene(Space::Mail, &trash, keeps, false);
        mixed.reached = vec![(1, keeps), (2, erases)];
        assert!(on(&table(&mixed), "trash"));
        mixed.reached = vec![(1, keeps)];
        assert!(!on(&table(&mixed), "trash"));
    }

    #[test]
    fn the_outbox_turns_its_own_actions_on_and_trash_follows_the_press_rules() {
        let table = table(&scene(
            Space::Mail,
            &Mailbox::Outbox,
            Offers::EVERYTHING,
            false,
        ));
        for name in OUTBOX {
            assert!(on(&table, name), "{name}");
        }
        assert_eq!(
            on(&table, "trash"),
            deletes(&Mailbox::Outbox, true),
            "the gate asks the same rule the press does"
        );
        let inbox = scene(
            Space::Mail,
            &Mailbox::Unified(Standard::Inbox),
            Offers::EVERYTHING,
            false,
        );
        assert!(OUTBOX.iter().all(|name| !on(&super::table(&inbox), name)));
    }

    #[test]
    fn junk_in_junk_reads_not_junk() {
        let in_junk = Mailbox::Folder {
            account_id: Some(1),
            folder: Folder::Junk,
        };
        assert_eq!(words(Some(&in_junk), Marks::default()).junk, "Not Junk");
        let inbox = Mailbox::Unified(Standard::Inbox);
        assert_eq!(words(Some(&inbox), Marks::default()).junk, "Junk");
    }

    #[test]
    fn trash_in_trash_deletes_forever() {
        let trash = folder(Folder::Trash);
        assert_eq!(
            words(Some(&trash), Marks::default()).trash,
            "Delete Forever"
        );
        let inbox = Mailbox::Unified(Standard::Inbox);
        assert_eq!(words(Some(&inbox), Marks::default()).trash, "Move to Trash");
    }

    #[test]
    fn the_marks_turn_the_words_over() {
        let inbox = Mailbox::Unified(Standard::Inbox);
        let off = words(Some(&inbox), Marks::default());
        assert_eq!((off.mute.as_str(), off.flag.as_str()), ("Mute", "Flag"));
        assert_eq!(off.read, "Mark as Unread");
        let on = words(
            Some(&inbox),
            Marks {
                muted: true,
                flagged: true,
                unread: true,
            },
        );
        assert_eq!((on.mute.as_str(), on.flag.as_str()), ("Unmute", "Unflag"));
        assert_eq!(on.read, "Mark as Read");
    }

    #[test]
    fn create_rule_needs_one_account_with_rules() {
        let inbox = Mailbox::Unified(Standard::Inbox);
        let rules = Offers::EVERYTHING;
        let none = Offers {
            rules: false,
            ..Offers::EVERYTHING
        };
        let mut two = scene(Space::Mail, &inbox, rules, false);
        two.reached = vec![(1, rules), (2, rules)];
        assert!(!on(&table(&two), "create-rule"), "two accounts: which one?");
        let one = scene(Space::Mail, &inbox, rules, false);
        assert!(on(&table(&one), "create-rule"));
        let without = scene(Space::Mail, &inbox, none, false);
        assert!(!on(&table(&without), "create-rule"));
        let drafts = Mailbox::Standard {
            account_id: 1,
            which: Standard::Drafts,
        };
        let in_drafts = scene(Space::Mail, &drafts, rules, false);
        assert!(
            !on(&table(&in_drafts), "create-rule"),
            "a draft is not mail to make a rule from"
        );
    }

    #[test]
    fn delete_forever_shows_only_where_the_trash_erases() {
        let trash = folder(Folder::Trash);
        let keeps = Offers {
            delete_forever: false,
            ..Offers::EVERYTHING
        };
        assert!(!on(
            &table(&scene(Space::Mail, &trash, keeps, false)),
            "trash"
        ));
        assert!(on(
            &table(&scene(Space::Mail, &trash, Offers::EVERYTHING, false)),
            "trash"
        ));
    }
}
