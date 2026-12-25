//! Seasonal touches through `PenguinMail`, against the demo core with
//! `PENGUIN_MAIL_TODAY` standing in for the date.

use std::sync::Arc;

use mailrs_ffi::{
    EffectKind, EngineEvent, HolidayKind, MailCommand, MailboxKey, PaneRow, SeasonData, SeasonStep,
    StandardBox, season_corner, season_corner_sunk, season_icon, season_scene,
};

use crate::common::list::{Heard, Shown, key};
use crate::common::{BOTH, DemoVar, Running, demo_lock};

const TODAY: &str = "PENGUIN_MAIL_TODAY";

const ALL: [HolidayKind; 6] = [
    HolidayKind::Christmas,
    HolidayKind::NewYear,
    HolidayKind::LunarNewYear,
    HolidayKind::Valentines,
    HolidayKind::Easter,
    HolidayKind::Halloween,
];

fn season(running: &mut Running, less_motion: bool) -> Option<SeasonData> {
    let mail = Arc::clone(&running.mail);
    running.wait(30, async move { mail.season(less_motion).await.unwrap() })
}

#[test]
fn a_holiday_dresses_the_window_in_its_words_and_color() {
    let _demo = demo_lock();
    let _today = DemoVar::set(TODAY, "2026-12-24");
    for mode in BOTH {
        let mut running = Running::open(mode);
        let dressed = season(&mut running, false).expect("Christmas Eve is in season");
        assert_eq!(dressed.holiday, HolidayKind::Christmas);
        assert_eq!(dressed.reading.heading, "Merry Christmas");
        assert_eq!(dressed.reading.line, "Pick a conversation to read it.");
        assert_eq!(dressed.zero.heading, "All caught up for Christmas");
        assert_eq!(dressed.accent.unwrap().fill, "#c01c28");
        assert!(dressed.moves);
        let still = season(&mut running, true).unwrap();
        assert!(!still.moves, "the system asks for less motion");
        running.mail.close();
    }
}

#[test]
fn a_day_outside_every_window_has_no_season_and_no_greeting() {
    let _demo = demo_lock();
    let _today = DemoVar::set(TODAY, "2026-07-01");
    let mut running = Running::open(BOTH[0]);
    assert_eq!(season(&mut running, false), None);
    let mail = Arc::clone(&running.mail);
    let greeting = running.wait(30, async move { mail.greet_season().await.unwrap() });
    assert_eq!(greeting, None);
    running.mail.close();
}

#[test]
fn the_greeting_shows_once_and_turn_off_strips_the_window() {
    let _demo = demo_lock();
    let _today = DemoVar::set(TODAY, "2026-10-31");
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let (first, second) = running.wait(30, async move {
            (
                mail.greet_season().await.unwrap(),
                mail.greet_season().await.unwrap(),
            )
        });
        let first = first.expect("the greeting is owed");
        assert_eq!(first.line, "Happy Halloween from Penguin Mail");
        assert_eq!(first.button, "Turn Off");
        assert_eq!(second, None, "once per holiday and year");

        let mail = Arc::clone(&running.mail);
        running.wait(30, async move { mail.turn_season_off().await.unwrap() });
        assert_eq!(season(&mut running, false), None);
        let events = running.events.clone();
        running.wait(30, async move {
            loop {
                if let EngineEvent::SettingsChanged { effects } = events.recv().await.unwrap()
                    && effects.contains(&EffectKind::Seasonal)
                {
                    return;
                }
            }
        });
        running.mail.close();
    }
}

#[test]
fn settings_lists_the_switches_and_a_tile_for_each_holiday() {
    let _demo = demo_lock();
    let _today = DemoVar::set(TODAY, "2026-12-20");
    let mut running = Running::open(BOTH[0]);
    let mail = Arc::clone(&running.mail);
    running.wait(30, async move {
        let settings = Arc::clone(&mail).open_settings().await.unwrap();
        let groups = settings.appearance_rows().await.unwrap();
        let group = groups
            .iter()
            .find(|g| g.title.as_deref() == Some("Seasonal Touches"))
            .expect("the group");
        assert_eq!(group.rows.len(), 3);
        let holidays = settings.holidays().await.unwrap();
        let shown: Vec<(&str, &str)> = holidays
            .tiles
            .iter()
            .map(|t| (t.name.as_str(), t.dates.as_str()))
            .collect();
        assert_eq!(shown[0], ("Christmas", "1 to 26 Dec"));
        assert_eq!(shown[4], ("Easter", "21 to 29 Mar 2027"));
        assert!(holidays.enabled && holidays.tiles.iter().all(|t| t.on));

        // A tile's switch takes the holiday off the window.
        let key = holidays.tiles[0].key.clone();
        settings.set_switch(key, false).await.unwrap();
        assert!(!settings.holidays().await.unwrap().tiles[0].on);
        assert_eq!(mail.season(false).await.unwrap(), None);

        // The first switch turns the rest off with it.
        let PaneRow::Switch { key, .. } = group.rows[0].clone() else {
            panic!("the first row is a switch")
        };
        settings.set_switch(key, false).await.unwrap();
        assert!(!settings.holidays().await.unwrap().enabled);
    });
    running.mail.close();
}

#[test]
fn every_scene_lays_out_and_its_frames_name_only_pictures_it_has() {
    for holiday in ALL {
        for (dark, still) in [(false, false), (true, false), (false, true)] {
            let scene = season_scene(holiday, dark, 1.0, still).expect("the art reads");
            let sheet = scene.sheet();
            assert!(sheet.svg.starts_with("<svg"));
            for frame in [
                scene.frame(None, None),
                scene.frame(Some(2.5), Some(0.5)),
                scene.frame(Some(60.0), None),
            ] {
                let mut open = 0;
                for step in &frame.steps {
                    match step {
                        SeasonStep::Picture { picture, .. } => {
                            assert!((*picture as usize) < sheet.cells.len(), "{holiday:?}");
                        }
                        SeasonStep::Open { .. } => open += 1,
                        SeasonStep::Close => open -= 1,
                    }
                    assert!(open >= 0);
                }
                assert_eq!(open, 0, "{holiday:?}");
            }
        }
        assert!(season_icon(holiday).contains("<svg"));
    }
}

#[test]
fn a_scene_plays_for_eight_seconds_and_lets_a_burst_finish() {
    let scene = season_scene(HolidayKind::NewYear, false, 1.0, false).unwrap();
    assert!(!scene.frame(None, None).playing, "still art owes no frames");
    let first = scene.frame(Some(0.0), None);
    assert!(first.playing && first.opacity < 0.01, "it fades in");
    assert!(!scene.frame(Some(8.0), None).playing);
    assert_eq!(scene.frame(Some(8.0), None), scene.frame(Some(500.0), None));
    assert!(scene.frame(Some(8.5), Some(1.0)).playing);
    assert!(!scene.frame(Some(12.0), Some(2.5)).playing);
}

#[test]
fn the_corner_penguin_starts_below_its_place_and_lands() {
    let corner = season_corner();
    assert!(corner.height > corner.width);
    assert!(season_corner_sunk(0.0) > 20.0);
    assert!(season_corner_sunk(1.0).abs() < 1e-6);
}

#[test]
fn only_the_last_row_to_leave_an_inbox_earns_confetti() {
    let _demo = demo_lock();
    let _today = DemoVar::set(TODAY, "2026-12-24");
    let mut running = Running::open(BOTH[0]);
    let mut shown = Shown::open(&running);
    let inbox = MailboxKey::Unified {
        standard: StandardBox::Inbox,
    };
    shown.list.show(inbox.clone());
    shown.until(&mut running, "the inbox", |s| !s.rows.is_empty());
    let mut emptied = false;
    for _ in 0..20 {
        let keys: Vec<_> = shown.rows.iter().map(key).collect();
        if keys.is_empty() {
            break;
        }
        assert!(!emptied, "rows are left: {}", keys.len());
        let mail = Arc::clone(&running.mail);
        let from = inbox.clone();
        let left = shown.rows.len();
        running.wait(30, async move {
            mail.act(MailCommand::Archive, keys, from).await.unwrap()
        });
        shown.until(&mut running, "the rows to go", |s| s.rows.len() < left);
        emptied = shown.log.iter().any(|h| matches!(h, Heard::Emptied));
    }
    shown.until(&mut running, "the emptied inbox", |s| {
        s.log.iter().any(|h| matches!(h, Heard::Emptied))
    });
    let header = shown.log.iter().rev().find_map(|h| match h {
        Heard::Header { header } => Some(header.empty.inbox),
        _ => None,
    });
    assert_eq!(header, Some(true));
    running.mail.close();
}
