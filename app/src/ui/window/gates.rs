//! The one table of `win.*` gates: whether each action is on, from the
//! space, the mailbox, what the accounts offer, and whether the action
//! belongs to a conversation in a window of its own. The main window and
//! a separate window both read it, so they cannot disagree about what a
//! mailbox allows.

use adw::prelude::*;
use gtk::gio;
use mailrs_domain::AccountId;
use mailrs_sync::{Mailbox, Offers};

use super::triage::deletes;
use mailrs_client::settings::Space;

/// The Outbox's own actions.
pub(super) const OUTBOX: [&str; 3] = ["outbox-send", "outbox-edit", "outbox-delete"];

/// What the table is read for.
pub(super) struct Scene {
    pub space: Space,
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
pub(super) fn outbox(mailbox: &Mailbox) -> bool {
    *mailbox == Mailbox::Outbox
}

/// Every gate of `scene`, by action name.
pub(super) fn table(scene: &Scene) -> Vec<(&'static str, bool)> {
    let mut gates = Vec::new();
    if let Some(open) = scene.open {
        gates.extend(mailrs_client::offered::sender_actions(open));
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
        let ids: Vec<AccountId> = scene.reached.iter().map(|(id, _)| *id).collect();
        let tags = mailrs_client::offered::tags_on(&ids, |id| {
            scene
                .reached
                .iter()
                .find(|(reached, _)| *reached == id)
                .map_or(Offers::EVERYTHING, |(_, offers)| *offers)
        });
        gates.push(("tag", tags));
        gates.push(("dismiss-follow-up", scene.mailbox == Mailbox::FollowUp));
        for name in ["show-declined-events", "refresh-calendar"] {
            gates.push((name, scene.space == Space::Calendar));
        }
        gates.extend(mailrs_client::offered::account_actions(&scene.all));
    }
    gates
}

/// Whether the table turns `name` on.
pub(super) fn allows(gates: &[(&'static str, bool)], name: &str) -> bool {
    gates.iter().any(|(gate, on)| *gate == name && *on)
}

/// Sets each action of `map` the table names, and only the ones that
/// change. An action the map does not hold is left out.
pub(super) fn apply(map: &impl IsA<gio::ActionMap>, gates: &[(&'static str, bool)]) {
    for (name, on) in gates {
        if let Some(action) = map.lookup_action(name).and_downcast::<gio::SimpleAction>()
            && action.is_enabled() != *on
        {
            action.set_enabled(*on);
        }
    }
}

#[cfg(test)]
mod tests {
    use mailrs_domain::Folder;
    use mailrs_sync::mailbox::Standard;

    use super::*;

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
            mailbox: mailbox.clone(),
            detached,
            open: Some(offers),
            reached: vec![(1, offers)],
            all: vec![offers],
        }
    }

    fn on(gates: &[(&'static str, bool)], name: &str) -> bool {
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
}
