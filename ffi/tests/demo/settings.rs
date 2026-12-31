//! Settings changes through `PenguinMail`, against the demo core.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::{EffectKind, EngineEvent, SchemeKind};

/// Chooses a Style (0 follow, 1 light, 2 dark) the way the Settings window does.
fn style(running: &mut Running, index: u32) {
    let mail = Arc::clone(&running.mail);
    let settings = running.wait(30, mail.open_settings()).unwrap();
    let kept = Arc::clone(&settings);
    assert!(
        running
            .wait(
                30,
                async move { kept.set_choice("style".into(), index).await }
            )
            .unwrap()
    );
    settings.close();
}

/// Reads events until `want` says one is it, or the wait ends.
fn heard(running: &mut Running, want: impl Fn(&EngineEvent) -> bool) -> Option<EngineEvent> {
    let events = running.events.clone();
    running.wait(30, async move {
        while let Ok(event) = events.recv().await {
            if want(&event) {
                return Some(event);
            }
        }
        None
    })
}

#[test]
fn a_change_says_its_effects_to_the_listener() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        style(&mut running, 2);
        let event = heard(&mut running, |e| {
            matches!(e, EngineEvent::SettingsChanged { .. })
        })
        .expect("the style change was announced");
        assert_eq!(
            event,
            EngineEvent::SettingsChanged {
                effects: vec![EffectKind::Theme]
            }
        );
        running.mail.close();
    }
}

#[test]
fn the_appearance_follows_the_style() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        assert_eq!(
            running.wait(30, mail.appearance()).unwrap().scheme,
            SchemeKind::System
        );
        style(&mut running, 2);
        let mail = Arc::clone(&running.mail);
        assert_eq!(
            running.wait(30, mail.appearance()).unwrap().scheme,
            SchemeKind::Dark
        );
        running.mail.close();
    }
}

#[test]
fn moving_an_account_says_accounts_changed_and_reorders_them() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let before = running.wait(30, mail.accounts()).unwrap();
        let emails: Vec<String> = before.iter().map(|a| a.email.clone()).collect();
        assert!(emails.len() >= 2);
        let mail = Arc::clone(&running.mail);
        let settings = running.wait(30, mail.open_settings()).unwrap();
        let first = before[0].id;
        running
            .wait(30, async move { settings.move_account(first, 1).await })
            .unwrap();
        heard(&mut running, |e| matches!(e, EngineEvent::AccountsChanged))
            .expect("the move was announced");
        let mail = Arc::clone(&running.mail);
        let after = running.wait(30, mail.accounts()).unwrap();
        assert_eq!(after[1].email, emails[0]);
        assert_eq!(after[0].email, emails[1]);
        running.mail.close();
    }
}

#[test]
fn a_change_that_changes_nothing_is_not_announced() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        // System is what a fresh copy has.
        style(&mut running, 0);
        while let Ok(event) = running.events.try_recv() {
            assert!(
                !matches!(event, EngineEvent::SettingsChanged { .. }),
                "{event:?}"
            );
        }
        running.mail.close();
    }
}

// The Settings handle.

use mailrs_ffi::{
    KeyPlanData, KeyPressData, PaneRow, SettingsHandle, SettingsHold, TemplateData, TemplateSaved,
};

fn open_settings(running: &mut Running) -> Arc<SettingsHandle> {
    let mail = Arc::clone(&running.mail);
    running.wait(30, mail.open_settings()).unwrap()
}

fn row<'a>(groups: &'a [mailrs_ffi::PaneGroup], key: &str) -> &'a PaneRow {
    groups
        .iter()
        .flat_map(|g| &g.rows)
        .find(|r| match r {
            PaneRow::Switch { key: k, .. } | PaneRow::Choice { key: k, .. } => k == key,
        })
        .unwrap_or_else(|| panic!("no row {key}"))
}

#[test]
fn a_switch_saves_and_reads_back() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let s = Arc::clone(&settings);
        let before = running.wait(30, async move { s.reading().await }).unwrap();
        let PaneRow::Switch { on, .. } = row(&before, "threading").clone() else {
            panic!()
        };
        let s = Arc::clone(&settings);
        assert!(
            running
                .wait(
                    30,
                    async move { s.set_switch("threading".into(), !on).await }
                )
                .unwrap()
        );
        let s = Arc::clone(&settings);
        let after = running.wait(30, async move { s.reading().await }).unwrap();
        assert!(matches!(row(&after, "threading"), PaneRow::Switch { on: now, .. } if *now == !on));
        let s = Arc::clone(&settings);
        assert!(
            !running
                .wait(30, async move { s.set_switch("nope".into(), true).await })
                .unwrap()
        );
        running.mail.close();
    }
}

#[test]
fn pull_to_check_is_a_switch_that_the_list_follows() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let s = Arc::clone(&settings);
        let reading = running.wait(30, async move { s.reading().await }).unwrap();
        assert!(matches!(
            row(&reading, "pull-to-refresh"),
            PaneRow::Switch { on: false, .. }
        ));
        let s = Arc::clone(&settings);
        let hits = running
            .wait(30, async move { s.search("Pull to Check".into()).await })
            .unwrap();
        assert!(
            hits.iter().any(|h| h.title == "Pull to Check for Mail"),
            "{hits:?}"
        );
        let mail = Arc::clone(&running.mail);
        let look = running.wait(30, async move { mail.list_look().await });
        assert!(!look.unwrap().pull_to_check, "off until asked for");
        let s = Arc::clone(&settings);
        running
            .wait(30, async move {
                s.set_switch("pull-to-refresh".into(), true).await
            })
            .unwrap();
        let event = heard(&mut running, |e| {
            matches!(e, EngineEvent::SettingsChanged { .. })
        })
        .expect("announced");
        assert_eq!(
            event,
            EngineEvent::SettingsChanged {
                effects: vec![EffectKind::PullToRefresh]
            }
        );
        let mail = Arc::clone(&running.mail);
        let look = running.wait(30, async move { mail.list_look().await });
        assert!(look.unwrap().pull_to_check);
        running.mail.close();
    }
}

#[test]
fn a_slow_pull_checks_once_and_a_flick_does_not() {
    let pull = mailrs_ffi::PullGesture::new();
    assert_eq!(pull.scroll(true, 0.0, -200.0), None, "no touch yet");
    pull.begin();
    let flick = pull.scroll(true, 0.0, -200.0).unwrap();
    assert_eq!((flick.fraction, flick.check), (1.0, false));
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(pull.scroll(true, 0.0, -1.0).unwrap().check);
    assert!(!pull.scroll(true, 0.0, -1.0).unwrap().check, "once");
    pull.end();
    assert_eq!(pull.scroll(true, 0.0, -200.0), None);
}

#[test]
fn a_style_choice_announces_the_theme() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let s = Arc::clone(&settings);
        assert!(
            running
                .wait(30, async move { s.set_choice("style".into(), 2).await })
                .unwrap()
        );
        let event = heard(&mut running, |e| {
            matches!(e, EngineEvent::SettingsChanged { .. })
        })
        .expect("announced");
        assert_eq!(
            event,
            EngineEvent::SettingsChanged {
                effects: vec![EffectKind::Theme]
            }
        );
        let mail = Arc::clone(&running.mail);
        assert_eq!(
            running.wait(30, mail.appearance()).unwrap().scheme,
            SchemeKind::Dark
        );
        running.mail.close();
    }
}

#[test]
fn notification_rows_follow_the_main_switch() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let s = Arc::clone(&settings);
        running
            .wait(30, async move {
                s.set_switch("notifications".into(), false).await
            })
            .unwrap();
        let s = Arc::clone(&settings);
        let groups = running
            .wait(30, async move { s.notifications().await })
            .unwrap();
        assert!(matches!(
            row(&groups, "notification-previews"),
            PaneRow::Switch { enabled: false, .. }
        ));
        running.mail.close();
    }
}

#[test]
fn the_working_day_never_runs_backwards() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let s = Arc::clone(&settings);
        let hours = running
            .wait(30, async move { s.set_working_start(20).await })
            .unwrap();
        assert_eq!((hours.start, hours.end), (20, 21));
        let s = Arc::clone(&settings);
        let hours = running
            .wait(30, async move { s.set_working_end(8).await })
            .unwrap();
        assert_eq!((hours.start, hours.end), (7, 8));
        let s = Arc::clone(&settings);
        let hours = running
            .wait(30, async move { s.set_working_day(6, true).await })
            .unwrap();
        assert!(hours.days[6].on);
        running.mail.close();
    }
}

#[test]
fn the_sync_pane_has_no_startup_rows_and_a_choice_applies_at_once() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let s = Arc::clone(&settings);
        let groups = running.wait(30, async move { s.sync().await }).unwrap();
        let keys: Vec<&str> = groups
            .iter()
            .flat_map(|g| &g.rows)
            .map(|r| match r {
                PaneRow::Switch { key, .. } | PaneRow::Choice { key, .. } => key.as_str(),
            })
            .collect();
        assert_eq!(keys, ["poll"]);
        let s = Arc::clone(&settings);
        assert!(
            running
                .wait(30, async move { s.set_sync("window".into(), 1).await })
                .unwrap()
        );
        let s = Arc::clone(&settings);
        let groups = running.wait(30, async move { s.storage().await }).unwrap();
        assert!(matches!(
            row(&groups, "window"),
            PaneRow::Choice { selected: 1, .. }
        ));
        running.mail.close();
    }
}

#[test]
fn a_template_without_a_name_is_refused_in_rusts_words() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let s = Arc::clone(&settings);
        let refused = running
            .wait(30, async move {
                s.save_template(TemplateData {
                    id: 0,
                    name: "  ".into(),
                    subject: String::new(),
                    markdown: "Hi".into(),
                })
                .await
            })
            .unwrap();
        assert_eq!(
            refused,
            TemplateSaved::Problem {
                line: "Give the template a name".into()
            }
        );
        let s = Arc::clone(&settings);
        let saved = running
            .wait(30, async move {
                s.save_template(TemplateData {
                    id: 0,
                    name: "Thanks".into(),
                    subject: String::new(),
                    markdown: "Thank you".into(),
                })
                .await
            })
            .unwrap();
        assert_eq!(saved, TemplateSaved::Saved);
        let s = Arc::clone(&settings);
        let list = running
            .wait(30, async move { s.templates().await })
            .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].summary, "Thank you");
        let (s, id) = (Arc::clone(&settings), list[0].id);
        running
            .wait(30, async move { s.delete_template(id).await })
            .unwrap();
        let s = Arc::clone(&settings);
        assert!(
            running
                .wait(30, async move { s.templates().await })
                .unwrap()
                .is_empty()
        );
        running.mail.close();
    }
}

fn press(key_code: u16, characters: &str, command: bool) -> KeyPressData {
    KeyPressData {
        key_code,
        characters: characters.into(),
        command,
        shift: false,
        option: false,
        control: false,
    }
}

#[test]
fn recording_a_taken_key_offers_a_swap_and_resetting_empties_the_overrides() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let s = Arc::clone(&settings);
        let pane = running.wait(30, async move { s.keyboard().await }).unwrap();
        assert!(!pane.can_reset);
        let archive = pane
            .sections
            .iter()
            .flat_map(|s| &s.rows)
            .position(|r| r.title.to_lowercase().contains("archive"))
            .expect("an Archive row") as u32;
        // `r` is Reply's key.
        let s = Arc::clone(&settings);
        let plan = running
            .wait(30, async move {
                s.record_key(archive, press(15, "r", false)).await
            })
            .unwrap();
        assert!(
            matches!(&plan, KeyPlanData::Taken { can_swap: true, .. }),
            "{plan:?}"
        );
        let s = Arc::clone(&settings);
        running
            .wait(30, async move { s.swap_keys().await })
            .unwrap();
        let s = Arc::clone(&settings);
        let pane = running.wait(30, async move { s.keyboard().await }).unwrap();
        assert!(pane.can_reset);
        let s = Arc::clone(&settings);
        running
            .wait(30, async move { s.reset_keys().await })
            .unwrap();
        let s = Arc::clone(&settings);
        assert!(
            !running
                .wait(30, async move { s.keyboard().await })
                .unwrap()
                .can_reset
        );
        running.mail.close();
    }
}

/// Holds an answer until the test lets it go.
struct Hold {
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl SettingsHold for Hold {
    fn answered(&self) -> Option<futures::future::BoxFuture<'static, ()>> {
        let reached = self.reached.clone();
        let release = self.release.clone();
        Some(Box::pin(async move {
            let _ = reached.send(()).await;
            let _ = release.recv().await;
        }))
    }
}

#[test]
fn closing_the_settings_drops_a_late_answer() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (reached, reaching) = async_channel::bounded(1);
        let (let_go, release) = async_channel::bounded(1);
        let mail = Arc::clone(&running.mail);
        let settings = running
            .wait(
                30,
                mail.open_settings_holding(Arc::new(Hold { reached, release })),
            )
            .unwrap();
        let late = running.call({
            let settings = Arc::clone(&settings);
            async move { settings.reading().await }
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        settings.close();
        // The core still answers, and this answer comes after the close.
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        let _ = let_go.try_send(());
        let answer = running.wait(30, async { late.recv().await }).unwrap();
        assert!(answer.is_err(), "the answer was dropped: {answer:?}");
        running.mail.close();
    }
}

#[test]
fn a_change_made_just_before_closing_is_kept() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let s = Arc::clone(&settings);
        running
            .wait(
                30,
                async move { s.set_switch("threading".into(), false).await },
            )
            .unwrap();
        settings.close();
        let second = open_settings(&mut running);
        let s = Arc::clone(&second);
        let groups = running.wait(30, async move { s.reading().await }).unwrap();
        assert!(matches!(
            row(&groups, "threading"),
            PaneRow::Switch { on: false, .. }
        ));
        running.mail.close();
    }
}

#[test]
fn only_a_shorter_time_asks_and_the_counts_start_at_zero() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let ask = |running: &mut Running, index| {
            let s = Arc::clone(&settings);
            running
                .wait(30, async move {
                    s.storage_question("window".into(), index).await
                })
                .unwrap()
        };
        assert!(ask(&mut running, 0).is_some(), "two weeks is the least");
        assert!(ask(&mut running, 7).is_none(), "All mail keeps more");
        let s = Arc::clone(&settings);
        let counts = running
            .wait(30, async move { s.start_privacy_again().await })
            .unwrap();
        let shown: Vec<&str> = counts.rows.iter().map(|r| r.count.as_str()).collect();
        assert_eq!(shown, ["0", "0", "0"]);
        assert_eq!(counts.since, "Since today");
        running.mail.close();
    }
}

// The Accounts pane.

use mailrs_ffi::{AccountPane, GrantData, SenderData};

fn account_named(running: &mut Running, part: &str) -> i64 {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.accounts())
        .unwrap()
        .iter()
        .find(|a| a.email.contains(part))
        .unwrap_or_else(|| panic!("no demo account with {part}"))
        .id
}

fn pane_of(running: &mut Running, settings: &Arc<SettingsHandle>, id: i64) -> AccountPane {
    let s = Arc::clone(settings);
    running
        .wait(30, async move { s.account(id).await })
        .unwrap()
        .expect("the account is there")
}

#[test]
fn the_demo_lists_its_accounts_in_order_and_moves_one() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let s = Arc::clone(&settings);
        let list = running
            .wait(30, async move { s.accounts_pane().await })
            .unwrap();
        assert!(list.rows.len() >= 3, "{:?}", list.rows);
        assert!(!list.rows[0].can_move_up && list.rows[0].can_move_down);
        assert!(list.empty.is_none());
        let first = list.rows[0].clone();
        let s = Arc::clone(&settings);
        running
            .wait(30, async move { s.move_account(first.id, 1).await })
            .unwrap();
        let s = Arc::clone(&settings);
        let moved = running
            .wait(30, async move { s.accounts_pane().await })
            .unwrap();
        assert_eq!(
            moved.rows[1].id, first.id,
            "the account moved down one place"
        );
        running.mail.close();
    }
}

#[test]
fn a_default_account_choice_is_kept_and_use_for_all_turns_the_tasks_off() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let s = Arc::clone(&settings);
        let list = running
            .wait(30, async move { s.accounts_pane().await })
            .unwrap();
        assert!(list.tasks_enabled);
        let s = Arc::clone(&settings);
        assert!(
            running
                .wait(30, async move { s.set_default(None, 2).await })
                .unwrap()
        );
        let s = Arc::clone(&settings);
        assert_eq!(
            running
                .wait(30, async move { s.accounts_pane().await })
                .unwrap()
                .general
                .selected,
            2
        );
        let s = Arc::clone(&settings);
        assert!(
            !running
                .wait(30, async move { s.set_default(None, 99).await })
                .unwrap()
        );
        let s = Arc::clone(&settings);
        running
            .wait(30, async move { s.set_use_for_all(true).await })
            .unwrap();
        let s = Arc::clone(&settings);
        assert!(
            !running
                .wait(30, async move { s.accounts_pane().await })
                .unwrap()
                .tasks_enabled
        );
        running.mail.close();
    }
}

#[test]
fn the_signature_gmail_sends_shows_until_the_person_writes_one() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let id = account_named(&mut running, "");
        let gmail_s = "Dana Reyes\nSent from Penguin Mail";
        // Opening the pane asks Gmail, which answers a moment later.
        let s = Arc::clone(&settings);
        running
            .wait(30, async move { s.accounts_pane().await })
            .unwrap();
        for _ in 0..100 {
            if pane_of(&mut running, &settings, id).signature == gmail_s {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(pane_of(&mut running, &settings, id).signature, gmail_s);
        let mut preview = || {
            let s = Arc::clone(&settings);
            let list = running
                .wait(30, async move { s.accounts_pane().await })
                .unwrap();
            let row = list.rows.into_iter().find(|r| r.id == id);
            row.expect("the account").preview
        };
        assert_eq!(preview(), "Dana Reyes");
        let s = Arc::clone(&settings);
        running
            .wait(30, async move { s.set_signature(id, String::new()).await })
            .unwrap();
        // An empty signature of the person's own is their choice.
        assert_eq!(pane_of(&mut running, &settings, id).signature, "");
        running.mail.close();
    }
}

#[test]
fn a_signature_is_kept_for_the_account_and_shows_in_the_list() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let id = account_named(&mut running, "");
        let s = Arc::clone(&settings);
        running
            .wait(30, async move {
                s.set_signature(id, "Dana\nPenguin Mail".into()).await
            })
            .unwrap();
        assert_eq!(
            pane_of(&mut running, &settings, id).signature,
            "Dana\nPenguin Mail"
        );
        let s = Arc::clone(&settings);
        let list = running
            .wait(30, async move { s.accounts_pane().await })
            .unwrap();
        assert!(
            list.rows
                .iter()
                .any(|r| r.id == id && r.preview.contains("Dana"))
        );
        running.mail.close();
    }
}

#[test]
fn a_sender_already_listed_is_not_ready_and_a_new_one_saves_and_goes() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let id = account_named(&mut running, "");
        let pane = pane_of(&mut running, &settings, id);
        let own = pane
            .senders
            .rows
            .first()
            .expect("the account's own address")
            .sender
            .clone();
        let again = SenderData { ..own };
        let s = Arc::clone(&settings);
        let ready = running
            .wait(30, async move { s.sender_ready(id, None, again).await })
            .unwrap();
        assert!(!ready, "the account's own address is listed already");
        let fresh = SenderData {
            email: "dana+shop@example.org".into(),
            name: "Dana Shop".into(),
            is_default: false,
            plus: false,
            dot: false,
        };
        let (s, f) = (Arc::clone(&settings), fresh.clone());
        assert!(
            running
                .wait(30, async move { s.sender_ready(id, None, f).await })
                .unwrap()
        );
        let (s, f) = (Arc::clone(&settings), fresh.clone());
        running
            .wait(30, async move { s.save_sender(id, None, f).await })
            .unwrap();
        let listed = pane_of(&mut running, &settings, id);
        assert!(
            listed
                .senders
                .rows
                .iter()
                .any(|r| r.sender.email == "dana+shop@example.org")
        );
        let s = Arc::clone(&settings);
        running
            .wait(30, async move {
                s.remove_sender(id, "dana+shop@example.org".into()).await
            })
            .unwrap();
        let listed = pane_of(&mut running, &settings, id);
        assert!(
            !listed
                .senders
                .rows
                .iter()
                .any(|r| r.sender.email == "dana+shop@example.org")
        );
        running.mail.close();
    }
}

#[test]
fn contacts_are_kept_per_account() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).unwrap();
        let mut tried = 0;
        for a in accounts {
            let pane = pane_of(&mut running, &settings, a.id);
            let mailrs_ffi::ContactsData::Switch { on, .. } = pane.contacts else {
                continue;
            };
            let (s, id) = (Arc::clone(&settings), a.id);
            running
                .wait(30, async move { s.set_contacts(id, !on).await })
                .unwrap();
            let after = pane_of(&mut running, &settings, a.id);
            assert!(
                matches!(after.contacts, mailrs_ffi::ContactsData::Switch { on: now, .. } if now == !on),
                "{}: {:?}",
                a.email,
                after.contacts
            );
            tried += 1;
        }
        assert!(tried > 0, "some demo account reads contacts");
        running.mail.close();
    }
}

#[test]
fn granting_says_how_the_account_signs_in_again() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).unwrap();
        for a in accounts {
            let (s, id) = (Arc::clone(&settings), a.id);
            let grant = running.wait(30, async move { s.grant(id).await }).unwrap();
            assert!(
                matches!(
                    grant,
                    Some(GrantData::ConnectCalendar | GrantData::SignInAgain)
                ),
                "{}: {grant:?}",
                a.email
            );
        }
        let (s, gone) = (Arc::clone(&settings), 9999);
        assert!(
            running
                .wait(30, async move { s.grant(gone).await })
                .unwrap()
                .is_none()
        );
        running.mail.close();
    }
}

#[test]
fn the_imap_account_lists_its_servers_and_the_subscribed_switch() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).unwrap();
        let panes: Vec<AccountPane> = accounts
            .iter()
            .map(|a| pane_of(&mut running, &settings, a.id))
            .collect();
        assert!(
            panes.iter().any(|p| p.subscribed.is_some())
                == panes.iter().any(|p| p.servers.is_some()),
            "the folder switch and the servers belong to the same accounts"
        );
        for pane in &panes {
            assert!(!pane.signature_help.is_empty());
        }
        running.mail.close();
    }
}

#[test]
fn closing_the_settings_drops_an_account_answer() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (reached, reaching) = async_channel::bounded(1);
        let (let_go, release) = async_channel::bounded(1);
        let mail = Arc::clone(&running.mail);
        let settings = running
            .wait(
                30,
                mail.open_settings_holding(Arc::new(Hold { reached, release })),
            )
            .unwrap();
        let mail = Arc::clone(&running.mail);
        let id = running.wait(30, mail.accounts()).unwrap()[0].id;
        let late = running.call({
            let settings = Arc::clone(&settings);
            async move { settings.account(id).await }
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        settings.close();
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        let _ = let_go.try_send(());
        let answer = running.wait(30, async { late.recv().await }).unwrap();
        assert!(answer.is_err(), "the answer was dropped: {answer:?}");
        running.mail.close();
    }
}

#[test]
fn a_search_finds_a_row_and_says_its_pane() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = open_settings(&mut running);
        let s = Arc::clone(&settings);
        let hits = running
            .wait(30, async move { s.search("undo send".into()).await })
            .unwrap();
        assert_eq!(hits[0].pane, mailrs_ffi::PaneKind::Writing);
        assert_eq!(hits[0].title, "Undo Send");
        let s = Arc::clone(&settings);
        assert!(
            running
                .wait(30, async move { s.search("   ".into()).await })
                .unwrap()
                .is_empty()
        );
        let s = Arc::clone(&settings);
        let keys = running
            .wait(30, async move { s.search("archive".into()).await })
            .unwrap();
        assert!(
            keys.iter()
                .any(|h| h.pane == mailrs_ffi::PaneKind::Keyboard)
        );
        running.mail.close();
    }
}

// The Calendar and Contacts Servers sheet.

fn typed(url: &str, user: &str, password: &str) -> mailrs_ffi::TypedServerInput {
    mailrs_ffi::TypedServerInput {
        url: url.into(),
        user: user.into(),
        password: password.into(),
    }
}

fn sheet_of(running: &mut Running, id: i64) -> mailrs_ffi::TypedServersData {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, async move { mail.typed_servers(id).await })
        .unwrap()
        .expect("the account is there")
}

fn use_typed(
    running: &mut Running,
    id: i64,
    calendar: mailrs_ffi::TypedServerInput,
    contacts: mailrs_ffi::TypedServerInput,
) -> mailrs_ffi::TypedServersOutcome {
    let mail = Arc::clone(&running.mail);
    running
        .wait(60, async move {
            mail.use_typed_servers(id, calendar, contacts).await
        })
        .unwrap()
}

/// The demo's IMAP account at Fastmail, which lists servers.
fn fastmail(running: &mut Running) -> i64 {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.accounts())
        .unwrap()
        .into_iter()
        .find(|a| a.email == "dana@fastmail.example")
        .expect("the demo's Fastmail account")
        .id
}

/// A calendar account the store did not have, as a sign-in once added it.
fn calendar_account(running: &mut Running) -> i64 {
    let mail = Arc::clone(&running.mail);
    running
        .wait(
            30,
            mail.on_owner(|core| -> futures::future::LocalBoxFuture<'static, i64> {
                Box::pin(async move {
                    core.db
                        .write(move |c| {
                            let id = mailrs_store::accounts::insert_caldav_account(
                                c,
                                "Work calendar",
                                1,
                            )?
                            .expect("a new calendar account");
                            mailrs_store::services::save(
                                c,
                                id,
                                &mailrs_store::services::FoundService {
                                    kind: mailrs_store::services::ServiceKind::CalDav,
                                    url: "https://cal.contoso.example/dav/".into(),
                                    user_name: "dana".into(),
                                    confirmed: true,
                                    source: "typed".into(),
                                },
                            )?;
                            Ok(id)
                        })
                        .await
                        .expect("the store takes it")
                })
            }),
        )
        .unwrap()
}

#[test]
fn the_sheet_for_a_demo_caldav_account_lists_its_servers() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = calendar_account(&mut running);
        let sheet = sheet_of(&mut running, id);
        assert_eq!(sheet.title, "Calendar and Contacts Servers", "{mode:?}");
        assert!(
            sheet.calendar.is_none(),
            "a calendar account's own server is its sign-in"
        );
        assert_eq!(sheet.contacts.url_title, "Contacts (CardDAV) URL");
        // An IMAP account at Fastmail shows both, with what was found.
        let fastmail = fastmail(&mut running);
        let sheet = sheet_of(&mut running, fastmail);
        let calendar = sheet.calendar.expect("the calendar group");
        assert_eq!(calendar.url, "https://caldav.fastmail.example/");
        assert_eq!(calendar.user, "", "a found server signs in as the account");
        assert_eq!(sheet.contacts.url, "https://carddav.fastmail.example/");
        assert!(sheet.description.contains("dana@fastmail.example"));
        // The Edit button is there on the Accounts pane's servers row.
        let settings = open_settings(&mut running);
        let pane = pane_of(&mut running, &settings, fastmail);
        assert!(pane.servers.expect("the servers row").can_edit);
        let mail = Arc::clone(&running.mail);
        assert!(
            running
                .wait(30, async move { mail.typed_servers(9999).await })
                .unwrap()
                .is_none()
        );
        running.mail.close();
    }
}

#[test]
fn a_bad_address_says_could_not_use_that_server() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = fastmail(&mut running);
        let said = use_typed(
            &mut running,
            id,
            typed("", "", ""),
            typed("http://book.example/", "", ""),
        );
        let mailrs_ffi::TypedServersOutcome::Said { words } = said else {
            panic!("{mode:?}: an address that is not HTTPS was taken: {said:?}");
        };
        assert!(
            words.starts_with("Could not use that server: "),
            "{mode:?}: {words}"
        );
        // An address no demo server answers on says so, too.
        let said = use_typed(
            &mut running,
            id,
            typed("", "", ""),
            typed("https://nowhere.test/", "", ""),
        );
        assert!(
            matches!(&said, mailrs_ffi::TypedServersOutcome::Said { words } if words.starts_with("Could not use that server: ")),
            "{mode:?}: {said:?}"
        );
        assert_eq!(
            sheet_of(&mut running, id).contacts.url,
            "https://carddav.fastmail.example/",
            "a refused address changes nothing"
        );
        running.mail.close();
    }
}

#[test]
fn a_good_address_is_used_and_the_accounts_pane_redraws() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = fastmail(&mut running);
        let settings = open_settings(&mut running);
        // Nothing changed, nothing is checked.
        let same = use_typed(
            &mut running,
            id,
            typed("https://caldav.fastmail.example/", "", ""),
            typed("https://carddav.fastmail.example/", "", ""),
        );
        assert_eq!(same, mailrs_ffi::TypedServersOutcome::Done, "{mode:?}");
        // An address the person emptied stops being used.
        let emptied = use_typed(
            &mut running,
            id,
            typed("https://caldav.fastmail.example/", "", ""),
            typed("", "", ""),
        );
        assert_eq!(emptied, mailrs_ffi::TypedServersOutcome::Done, "{mode:?}");
        let sheet = sheet_of(&mut running, id);
        assert_eq!(sheet.contacts.url, "", "{mode:?}");
        assert_eq!(
            sheet.calendar.expect("the calendar group").url,
            "https://caldav.fastmail.example/"
        );
        let used = use_typed(
            &mut running,
            id,
            typed("https://caldav.fastmail.example/", "", ""),
            typed(
                "https://book.work.example/dav/",
                "dana.work",
                "app-password",
            ),
        );
        assert_eq!(used, mailrs_ffi::TypedServersOutcome::Done, "{mode:?}");
        let sheet = sheet_of(&mut running, id);
        assert_eq!(sheet.contacts.url, "https://book.work.example/dav/");
        assert_eq!(sheet.contacts.user, "dana.work", "a typed user name shows");
        let pane = pane_of(&mut running, &settings, id);
        let lines = pane.servers.expect("the servers row").lines;
        assert!(
            lines
                .iter()
                .any(|l| l.subtitle.contains("book.work.example")),
            "{mode:?}: the pane says where contacts come from: {lines:?}"
        );
        running.mail.close();
    }
}

#[test]
fn closing_the_sheet_drops_a_late_answer_and_keeps_what_was_used() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = fastmail(&mut running);
        // The sheet is closed the moment Save is pressed: nobody waits for
        // the answer, and the server is kept all the same.
        let mail = Arc::clone(&running.mail);
        let late = running.call(async move {
            mail.use_typed_servers(
                id,
                typed("https://cal.work.example/", "", ""),
                typed("", "", ""),
            )
            .await
        });
        drop(late);
        let mut kept = String::new();
        for _ in 0..100 {
            kept = sheet_of(&mut running, id).calendar.unwrap().url;
            if kept == "https://cal.work.example/" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(kept, "https://cal.work.example/", "{mode:?}");
        running.mail.close();
    }
}

/// Opens a demo core on a settings file holding `text`, the way a person's
/// saved choices are there at a start.
fn running_on(text: &str) -> (Running, super::common::DemoVar, tempfile::TempDir) {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.toml");
    std::fs::write(&file, text).unwrap();
    let var = super::common::DemoVar::set("MAILRS_SETTINGS", &file);
    (Running::open(BOTH[0]), var, folder)
}

#[test]
fn the_saved_booking_choices_reach_the_engine_at_a_start() {
    let _demo = demo_lock();
    let (mut running, _var, _folder) =
        running_on("show_booking_cards = false\nfile_away_alerts = true\n");
    // The owner has settled once it answers.
    let mail = Arc::clone(&running.mail);
    running.wait(30, mail.accounts()).unwrap();
    assert!(
        !mailrs_sync::reading(),
        "Show Booking Cards was off when the app started"
    );
    assert!(
        mailrs_sync::file_away(),
        "File Away was on when the app started"
    );
    running.mail.close();
    mailrs_sync::set_reading(true);
    mailrs_sync::set_file_away(false);
}

#[test]
fn a_booking_switch_reaches_the_engine_when_it_changes() {
    let _demo = demo_lock();
    let (mut running, _var, _folder) = running_on("");
    assert!(!mailrs_sync::file_away());
    let mail = Arc::clone(&running.mail);
    let settings = running.wait(30, mail.open_settings()).unwrap();
    let kept = Arc::clone(&settings);
    assert!(
        running
            .wait(30, async move {
                kept.set_switch("file-away-alerts".into(), true).await
            })
            .unwrap()
    );
    settings.close();
    assert!(
        mailrs_sync::file_away(),
        "the switch was on but the engine never heard"
    );
    running.mail.close();
    mailrs_sync::set_file_away(false);
}

#[test]
fn the_saved_week_start_holds_after_a_start() {
    let _demo = demo_lock();
    let mut first_days = Vec::new();
    for choice in ["monday", "sunday"] {
        let (mut running, _var, _folder) = running_on(&format!("week_start = \"{choice}\"\n"));
        let heard = Arc::new(super::calendar::Heard::default());
        let _calendar = super::calendar::open(&mut running, &heard);
        super::calendar::until("the week", &heard, |h| h.last_page().is_some());
        first_days.push(super::calendar::first_day(&heard).unwrap());
        running.mail.close();
    }
    assert_ne!(
        first_days[0], first_days[1],
        "a week that starts on Monday and one that starts on Sunday began on the same day"
    );
}
