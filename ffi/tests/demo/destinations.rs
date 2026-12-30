//! Settings > Accounts: Calendar for Invitations, Save New Contacts To and
//! Find Again, against the demo core.

use std::sync::Arc;

use mailrs_ffi::{AccountPane, ServiceKindData, SettingsHandle};

use crate::common::{BOTH, Running, demo_lock};

fn page(running: &mut Running, settings: &Arc<SettingsHandle>, id: i64) -> AccountPane {
    let settings = Arc::clone(settings);
    running
        .wait(30, async move { settings.account(id).await })
        .unwrap()
        .expect("the demo account is there")
}

/// The page once the demo's calendars are read, which the start may
/// still be doing.
fn with_calendars(running: &mut Running, settings: &Arc<SettingsHandle>, id: i64) -> AccountPane {
    for _ in 0..100 {
        let page = page(running, settings, id);
        if page
            .destinations
            .first()
            .is_some_and(|row| row.labels.len() > 1)
        {
            return page;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the demo's calendars never reached the invitations row");
}

#[test]
fn an_account_keeps_where_invitations_and_new_contacts_go() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let settings = running.wait(30, mail.open_settings()).unwrap();
        let first = with_calendars(&mut running, &settings, 1);
        let [invitations, contacts] = &first.destinations[..] else {
            panic!("{mode:?}: two rows, {:?}", first.destinations);
        };
        assert_eq!(invitations.title, "Calendar for Invitations", "{mode:?}");
        assert_eq!(invitations.labels[0], "Default", "{mode:?}");
        assert_eq!(invitations.selected, 0, "{mode:?}");
        assert_eq!(contacts.title, "Save New Contacts To", "{mode:?}");
        assert_eq!(contacts.labels[0], "This Account", "{mode:?}");
        assert_eq!(contacts.selected, 0, "{mode:?}");
        assert!(
            contacts.labels.len() > 1,
            "{mode:?}: the other demo accounts keep contacts"
        );

        let (calendar, other) = (invitations.labels[1].clone(), contacts.labels[1].clone());
        let kept = Arc::clone(&settings);
        let wrong = contacts.labels[1].clone();
        assert!(
            running
                .wait(30, async move {
                    kept.set_invitation_calendar(1, 1, wrong).await
                })
                .is_err(),
            "{mode:?}: a label from another list is refused"
        );
        let kept = Arc::clone(&settings);
        running
            .wait(30, async move {
                kept.set_invitation_calendar(1, 1, calendar).await
            })
            .unwrap();
        let kept = Arc::clone(&settings);
        running
            .wait(30, async move {
                kept.set_contacts_destination(1, 1, other).await
            })
            .unwrap();
        let after = page(&mut running, &settings, 1);
        assert_eq!(
            after.destinations[0].selected, 1,
            "{mode:?}: the calendar is kept"
        );
        assert_eq!(
            after.destinations[1].selected, 1,
            "{mode:?}: the contacts account is kept"
        );

        let kept = Arc::clone(&settings);
        running
            .wait(30, async move {
                kept.set_invitation_calendar(1, 0, "Default".into()).await
            })
            .unwrap();
        assert_eq!(
            page(&mut running, &settings, 1).destinations[0].selected,
            0,
            "{mode:?}: Default again"
        );

        // The demo looks for no servers; Find Again still answers.
        let kept = Arc::clone(&settings);
        running
            .wait(30, async move { kept.find_servers_again(1).await })
            .unwrap();
        // The demo keeps no server to say yes to, so Use It says why.
        let kept = Arc::clone(&settings);
        let said = running
            .wait(30, async move {
                kept.use_server(1, ServiceKindData::CalDav).await
            })
            .unwrap();
        assert!(
            said.as_deref()
                .is_some_and(|line| line.starts_with("Could not use that server: ")),
            "{mode:?}: {said:?}"
        );
        settings.close();
    }
}
