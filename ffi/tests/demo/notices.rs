//! Lines the main window says on its own: an Archive folder an archive
//! made, Gmail holding an action up, and preferences that could not be
//! read.

use std::sync::Arc;

use futures::future::LocalBoxFuture;
use mailrs_domain::ChangeEvent;
use mailrs_ffi::EngineEvent;

use crate::common::{BOTH, DemoVar, Running, demo_lock};

/// The next notice the listener hears, skipping every other event.
fn next_notice(running: &mut Running, what: &str) -> String {
    let events = running.events.clone();
    running.wait_for(30, what, async move {
        loop {
            if let Ok(EngineEvent::Notice { line }) = events.recv().await {
                return line;
            }
        }
    })
}

fn tell(running: &mut Running, event: ChangeEvent) {
    let mail = Arc::clone(&running.mail);
    running
        .wait(
            30,
            mail.on_owner(move |core| -> LocalBoxFuture<'static, ()> {
                core.tell_for_tests(event);
                Box::pin(async {})
            }),
        )
        .unwrap();
}

#[test]
fn a_new_archive_folder_and_a_waiting_gmail_are_said() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        tell(
            &mut running,
            ChangeEvent::ArchiveMade {
                account_id: 1,
                name: "Archive".into(),
            },
        );
        let line = next_notice(&mut running, "the Archive line");
        assert!(
            line.starts_with("Made a folder called “Archive” on ")
                && line.ends_with(" for archived mail"),
            "{mode:?}: {line}"
        );
        tell(
            &mut running,
            ChangeEvent::WaitingOnGmail {
                account_id: 1,
                message: "Gmail asked to wait".into(),
            },
        );
        assert_eq!(
            next_notice(&mut running, "Gmail's wait"),
            "Gmail asked to wait",
            "{mode:?}"
        );
        // An account that went has nothing to say.
        tell(
            &mut running,
            ChangeEvent::ArchiveMade {
                account_id: 999,
                name: "Archive".into(),
            },
        );
        tell(
            &mut running,
            ChangeEvent::WaitingOnGmail {
                account_id: 1,
                message: "after".into(),
            },
        );
        assert_eq!(
            next_notice(&mut running, "the next line"),
            "after",
            "{mode:?}"
        );
    }
}

#[test]
fn unreadable_preferences_are_said_once() {
    let _demo = demo_lock();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("settings.toml");
    std::fs::write(&path, "threading = [not toml").unwrap();
    let _file = DemoVar::set("MAILRS_SETTINGS", &path);
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let first = running.wait(30, mail.settings_notice()).unwrap();
        let line = first.expect("the first window hears it");
        assert!(
            line.starts_with("Your preferences could not be read"),
            "{mode:?}: {line}"
        );
        assert!(line.contains("settings.toml.broken-"), "{mode:?}: {line}");
        assert_eq!(
            running.wait(30, mail.settings_notice()).unwrap(),
            None,
            "{mode:?}: only once"
        );
    }
}

#[test]
fn readable_preferences_say_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        assert_eq!(
            running.wait(30, mail.settings_notice()).unwrap(),
            None,
            "{mode:?}"
        );
    }
}
