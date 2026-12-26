//! The menu bar's commands, the letter keys and the Dock, through
//! `PenguinMail`, against the demo core.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::{
    CommandId, DockRowKind, FlagColorKind, KeyPlanData, KeyPressData, LetterAction,
    MenuCommandData, MenuKind, UpdateRestart,
};

fn press(key_code: u16, characters: &str, command: bool, shift: bool) -> KeyPressData {
    KeyPressData {
        key_code,
        characters: characters.into(),
        command,
        shift,
        option: false,
        control: false,
    }
}

fn of(commands: &[MenuCommandData], id: CommandId) -> &MenuCommandData {
    commands.iter().find(|c| c.id == id).expect("the command")
}

fn letter(running: &Running, press: KeyPressData, typing: bool) -> Option<LetterAction> {
    running.mail.letter(press, typing, false)
}

#[test]
fn a_recorded_key_reaches_the_menu_commands() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let before = running.mail.menu_commands();
        let archive = of(&before, CommandId::Archive);
        assert_eq!(archive.menu, MenuKind::Message, "{mode:?}");
        let key = archive.key.clone().expect("Archive has a chord");
        assert_eq!(
            (key.key.as_str(), key.command, key.option),
            ("a", true, true),
            "{mode:?}"
        );
        let mail = Arc::clone(&running.mail);
        let settings = running.wait(30, mail.open_settings()).unwrap();
        let s = Arc::clone(&settings);
        let pane = running.wait(30, async move { s.keyboard().await }).unwrap();
        let row = pane
            .sections
            .iter()
            .flat_map(|s| &s.rows)
            .position(|r| r.title.to_lowercase().contains("archive"))
            .expect("an Archive row") as u32;
        let s = Arc::clone(&settings);
        let plan = running
            .wait(30, async move {
                s.record_key(row, press(16, "y", true, false)).await
            })
            .unwrap();
        assert!(matches!(plan, KeyPlanData::Set), "{mode:?}: {plan:?}");
        let after = running.mail.menu_commands();
        let key = of(&after, CommandId::Archive).key.clone().expect("a chord");
        assert_eq!(
            (key.key.as_str(), key.command, key.shift, key.option),
            ("y", true, false, false),
            "{mode:?}"
        );
        let s = Arc::clone(&settings);
        running
            .wait(30, async move { s.reset_keys().await })
            .unwrap();
        let reset = running.mail.menu_commands();
        assert_eq!(
            of(&reset, CommandId::Archive).key,
            of(&before, CommandId::Archive).key
        );
        running.mail.close();
    }
}

#[test]
fn the_gmail_preset_gives_the_letters_and_typing_keeps_them() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        // Gmail's `e` archives, and `u` goes back to the list.
        let mail = Arc::clone(&running.mail);
        let settings = running.wait(30, mail.open_settings()).unwrap();
        let s = Arc::clone(&settings);
        running
            .wait(30, async move {
                s.set_choice("shortcut-preset".into(), 1).await
            })
            .unwrap();
        assert_eq!(
            letter(&running, press(14, "e", false, false), false),
            Some(LetterAction::Command {
                id: CommandId::Archive
            }),
            "{mode:?}"
        );
        // While typing, the letter is the text's.
        assert_eq!(
            letter(&running, press(14, "e", false, false), true),
            None,
            "{mode:?}"
        );
        let s = Arc::clone(&settings);
        running
            .wait(30, async move {
                s.set_choice("shortcut-preset".into(), 0).await
            })
            .unwrap();
        running.mail.close();
    }
}

#[test]
fn g_then_i_goes_to_the_inbox() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let settings = running.wait(30, mail.open_settings()).unwrap();
        let s = Arc::clone(&settings);
        running
            .wait(30, async move {
                s.set_choice("shortcut-preset".into(), 1).await
            })
            .unwrap();
        assert_eq!(
            letter(&running, press(5, "g", false, false), false),
            Some(LetterAction::Wait),
            "{mode:?}"
        );
        assert_eq!(
            letter(&running, press(34, "i", false, false), false),
            Some(LetterAction::GoTo {
                mailbox: "inbox".into()
            }),
            "{mode:?}"
        );
        let s = Arc::clone(&settings);
        running
            .wait(30, async move {
                s.set_choice("shortcut-preset".into(), 0).await
            })
            .unwrap();
        running.mail.close();
    }
}

#[test]
fn the_dock_menu_lists_each_inbox_and_the_badge_counts_all_of_them() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        // The first count arrives on its own once the accounts are known.
        let mut rows = Vec::new();
        for _ in 0..100 {
            let mail = Arc::clone(&running.mail);
            rows = running
                .wait(30, async move { mail.dock_menu().await })
                .unwrap();
            if rows.iter().any(|r| r.kind == DockRowKind::Inbox) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(
            rows.iter()
                .any(|r| r.kind == DockRowKind::Inbox && r.account.is_some()),
            "{mode:?}: no inbox in the Dock menu: {rows:?}"
        );
        let kinds: Vec<_> = rows.iter().map(|r| r.kind).collect();
        assert!(
            kinds.ends_with(&[
                DockRowKind::MarkAllRead,
                DockRowKind::NewMessage,
                DockRowKind::CheckMail
            ]),
            "{mode:?}: {kinds:?}"
        );
        running.mail.close();
    }
}

#[test]
fn the_badge_counts_all_inboxes_unread() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let events = running.events.clone();
        let count = running.wait_for(60, "the unread count", async move {
            while let Ok(event) = events.recv().await {
                if let mailrs_ffi::EngineEvent::UnreadChanged { all_inboxes } = event {
                    return all_inboxes;
                }
            }
            0
        });
        assert!(count > 0, "{mode:?}: the demo inboxes hold unread mail");
        running.mail.close();
    }
}

#[test]
fn a_mail_letter_does_nothing_while_the_calendar_shows() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        // `e` archives, in the table's own keys.
        let archive = press(14, "e", false, false);
        assert_eq!(
            letter(&running, archive.clone(), false),
            Some(LetterAction::Command {
                id: CommandId::Archive
            }),
            "{mode:?}"
        );
        // The calendar must be offered before it may show.
        for _ in 0..300 {
            let mail = Arc::clone(&running.mail);
            let now = running
                .wait(30, async move { mail.spaces().await })
                .unwrap();
            if now
                .toggles
                .iter()
                .any(|t| t.kind == mailrs_ffi::SpaceKind::Calendar)
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, async move {
                mail.show_space(mailrs_ffi::SpaceKind::Calendar).await
            })
            .unwrap();
        assert_eq!(letter(&running, archive, false), None, "{mode:?}");
        running.mail.close();
    }
}

#[test]
fn the_text_size_commands_carry_the_tables_keys() {
    let _demo = demo_lock();
    for mode in BOTH {
        let running = Running::open(mode);
        let commands = running.mail.text_size_commands();
        let steps: Vec<_> = commands.iter().map(|c| c.step).collect();
        assert_eq!(steps, [1, -1, 0], "{mode:?}");
        assert!(commands.iter().all(|c| !c.title.is_empty()), "{mode:?}");
        let keys: Vec<_> = commands
            .iter()
            .map(|c| {
                let key = c.key.clone().expect("every size command has a chord");
                (key.key, key.command)
            })
            .collect();
        assert_eq!(
            keys,
            [
                ("+".to_string(), true),
                ("-".to_string(), true),
                ("0".to_string(), true)
            ],
            "{mode:?}"
        );
        running.mail.close();
    }
}

#[test]
fn flag_color_carries_option_command_one_to_seven() {
    let _demo = demo_lock();
    for mode in BOTH {
        let running = Running::open(mode);
        let commands = running.mail.flag_color_commands();
        let colors: Vec<_> = commands.iter().map(|c| c.color).collect();
        assert_eq!(
            colors,
            [
                FlagColorKind::Red,
                FlagColorKind::Orange,
                FlagColorKind::Yellow,
                FlagColorKind::Green,
                FlagColorKind::Blue,
                FlagColorKind::Purple,
                FlagColorKind::Gray,
            ],
            "{mode:?}"
        );
        assert_eq!(commands[0].title, "Red", "{mode:?}");
        for (number, command) in commands.iter().enumerate() {
            let key = command.key.clone().expect("every color has a chord");
            assert_eq!(
                key.key,
                (number + 1).to_string(),
                "{mode:?}: {}",
                command.title
            );
            assert!(key.command && key.option && !key.shift, "{mode:?}: {key:?}");
        }
        running.mail.close();
    }
}

#[test]
fn the_first_nine_mailboxes_carry_command_one_to_nine() {
    let _demo = demo_lock();
    for mode in BOTH {
        let running = Running::open(mode);
        let keys = running.mail.mailbox_keys();
        assert_eq!(keys.len(), 9, "{mode:?}");
        for (place, key) in keys.into_iter().enumerate() {
            let key = key.expect("every place has a chord");
            assert_eq!(key.key, (place + 1).to_string(), "{mode:?}");
            assert!(key.command && !key.option && !key.shift, "{mode:?}: {key:?}");
        }
        running.mail.close();
    }
}

#[test]
fn the_menu_bar_icon_lists_the_inboxes_and_follows_its_setting() {
    use mailrs_ffi::MenuBarRowKind as Kind;
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        assert!(!running.mail.menu_bar_icon_at_start(), "{mode:?}");
        let mut read = || {
            let mail = Arc::clone(&running.mail);
            running
                .wait(30, async move { mail.menu_bar_menu().await })
                .unwrap()
        };
        let mut menu = read();
        for _ in 0..100 {
            if menu.rows[0].kind == Kind::Inbox {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            menu = read();
        }
        assert!(!menu.shown, "{mode:?}: off until asked for");
        assert!(menu.spoken.contains(&menu.count), "{mode:?}: {menu:?}");
        assert!(menu.rows[0].kind == Kind::Inbox && menu.rows[0].account.is_some());
        assert_eq!(menu.rows.last().unwrap().kind, Kind::Quit, "{mode:?}");
        let event = menu.rows.iter().any(|r| r.kind == Kind::Event);
        assert_eq!(event, menu.event.is_some(), "{mode:?}");
        running.mail.show_menu_bar_icon(true);
        let mail = Arc::clone(&running.mail);
        let after = running.wait(30, async move { mail.menu_bar_menu().await });
        assert!(after.unwrap().shown, "{mode:?}");
        running.mail.close();
    }
}

#[test]
fn the_demo_looks_for_no_release_and_offers_no_switch_for_it() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let status = running
            .wait(30, async move { mail.update_status().await })
            .unwrap();
        assert!(status.button.is_none() && !status.busy, "{mode:?}");
        assert!(status.menu.step.is_none(), "{mode:?}");
        assert_eq!((status.line, status.page), (None, None), "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let restart = running.wait(30, async move { mail.update_restart(false).await });
        assert_eq!(restart.unwrap(), UpdateRestart::Nothing, "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let answer = running.wait(30, async move { mail.check_for_updates().await });
        assert_eq!(answer.unwrap(), None, "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let settings = running.wait(30, mail.open_settings()).unwrap();
        let startup = running
            .wait(30, async move { settings.startup().await })
            .unwrap();
        assert_eq!(startup[0].rows.len(), 1, "{mode:?}");
        running.mail.close();
    }
}
