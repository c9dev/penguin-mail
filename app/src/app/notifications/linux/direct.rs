//! Notifications sent straight to `org.freedesktop.Notifications`, for the
//! Snap. GIO's portal route names the app by its snap ("snap.penguin-mail"),
//! which GNOME Shell does not know, so it drops the notification with
//! `InvalidApp` and GIO never says so. The `desktop` plug lets the snap
//! call the service itself, and the reply says whether it took the
//! notification.
//!
//! Clicks come back as `ActionInvoked` signals. They are only trusted for
//! ids this process was given. shortcut: a notification left in the tray
//! across an app restart no longer maps to its actions, so its buttons do
//! nothing; upgrade by putting the action in the key if that proves common.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};

use super::{Action, Actions};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// What each key does: key, app action, its target.
type Table = Vec<(String, String, String)>;

/// One notification as the service takes it.
pub(super) struct Request {
    id: String,
    summary: String,
    body: String,
    urgent: bool,
    /// The wire list: key, label, key, label...
    wire: Vec<String>,
    table: Table,
}

impl Request {
    pub fn new(id: &str, title: &str, subtitle: &str, body: &str, actions: &Actions) -> Self {
        let text = [subtitle, body]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let mut wire = Vec::new();
        let mut table = Vec::new();
        if let Some(open) = actions.open {
            let (action, target) = open.destination(&actions.target);
            wire.extend(["default".to_string(), String::new()]);
            table.push(("default".to_string(), action.to_string(), target));
        }
        for (n, button) in actions.buttons.iter().enumerate() {
            let (action, target) = button.destination(&actions.target);
            let key = format!("button-{n}");
            wire.extend([key.clone(), button.label()]);
            table.push((key, action.to_string(), target));
        }
        Self {
            id: id.to_string(),
            summary: title.to_string(),
            // The body is markup to the service: a "<" or "&" in a subject
            // would otherwise vanish or break it.
            body: glib::markup_escape_text(&text).to_string(),
            urgent: actions.open == Some(Action::OpenEvent),
            wire,
            table,
        }
    }
}

#[derive(Default)]
struct Sent {
    /// Our id for a notification to the service's number for it.
    numbers: HashMap<String, u32>,
    /// The service's number to our id and what its keys do.
    by_number: HashMap<u32, (String, Table)>,
}

#[derive(Clone)]
pub(super) struct Direct {
    app: gio::Application,
    sent: Rc<RefCell<Sent>>,
    /// Held for the life of the process, which ends the subscriptions.
    subscriptions: Rc<RefCell<Vec<gio::SignalSubscription>>>,
}

impl Direct {
    pub fn new(app: &gio::Application) -> Self {
        Self {
            app: app.clone(),
            sent: Rc::default(),
            subscriptions: Rc::default(),
        }
    }

    pub async fn send(&self, request: Request) -> Result<(), glib::Error> {
        let bus = gio::bus_get_future(gio::BusType::Session).await?;
        self.subscribe(&bus);
        let replaces = self
            .sent
            .borrow()
            .numbers
            .get(&request.id)
            .copied()
            .unwrap_or(0);
        // The desktop file snapd exports for the snap on the host.
        let mut hints = HashMap::from([(
            "desktop-entry".to_string(),
            "penguin-mail_penguin-mail".to_variant(),
        )]);
        if request.urgent {
            hints.insert("urgency".to_string(), 2u8.to_variant());
        } else {
            hints.insert("category".to_string(), "email.arrived".to_variant());
        }
        let args = (
            "Penguin Mail",
            replaces,
            crate::APP_ID,
            request.summary.as_str(),
            request.body.as_str(),
            request.wire.clone(),
            hints,
            -1i32,
        )
            .to_variant();
        let reply = bus
            .call_future(
                Some(NAME),
                PATH,
                NAME,
                "Notify",
                Some(&args),
                Some(glib::VariantTy::new("(u)").expect("a valid type")),
                gio::DBusCallFlags::NONE,
                5_000,
            )
            .await?;
        if let Some((number,)) = reply.get::<(u32,)>() {
            let mut sent = self.sent.borrow_mut();
            sent.numbers.insert(request.id.clone(), number);
            sent.by_number.insert(number, (request.id, request.table));
        }
        Ok(())
    }

    pub fn withdraw(&self, id: &str) {
        let Some(number) = self.sent.borrow().numbers.get(id).copied() else {
            return;
        };
        // Queued at once rather than on a later turn of the loop, so a flush
        // before the process ends sends it.
        let bus = match gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
            Ok(bus) => bus,
            Err(err) => {
                tracing::debug!(error = %err, "could not withdraw a notification");
                return;
            }
        };
        bus.call(
            Some(NAME),
            PATH,
            NAME,
            "CloseNotification",
            Some(&(number,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            5_000,
            gio::Cancellable::NONE,
            |closed| {
                if let Err(err) = closed {
                    tracing::debug!(error = %err, "could not withdraw a notification");
                }
            },
        );
    }

    fn subscribe(&self, bus: &gio::DBusConnection) {
        if !self.subscriptions.borrow().is_empty() {
            return;
        }
        let this = self.clone();
        let action = bus.subscribe_to_signal(
            Some(NAME),
            Some(NAME),
            Some("ActionInvoked"),
            Some(PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                if let Some((number, key)) = signal.parameters.get::<(u32, String)>() {
                    this.invoked(number, &key);
                }
            },
        );
        let this = self.clone();
        let closed = bus.subscribe_to_signal(
            Some(NAME),
            Some(NAME),
            Some("NotificationClosed"),
            Some(PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                if let Some((number, _)) = signal.parameters.get::<(u32, u32)>() {
                    this.closed(number);
                }
            },
        );
        self.subscriptions.borrow_mut().extend([action, closed]);
    }

    fn invoked(&self, number: u32, key: &str) {
        let found = self
            .sent
            .borrow()
            .by_number
            .get(&number)
            .and_then(|(_, table)| {
                table
                    .iter()
                    .find(|(k, ..)| k == key)
                    .map(|(_, action, target)| (action.clone(), target.clone()))
            });
        if let Some((action, target)) = found {
            self.app
                .activate_action(&action, Some(&target.to_variant()));
        }
    }

    fn closed(&self, number: u32) {
        let mut sent = self.sent.borrow_mut();
        if let Some((id, _)) = sent.by_number.remove(&number) {
            sent.numbers.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::notifications::Action;

    #[test]
    fn a_reminder_maps_its_click_and_buttons_and_escapes_its_body() {
        let actions = Actions {
            open: Some(Action::OpenEvent),
            shows: None,
            target: "event".into(),
            buttons: vec![Action::Snooze],
        };
        let request = Request::new("id", "Standup", "", "R&D <now>", &actions);
        assert_eq!(request.body, "R&amp;D &lt;now&gt;");
        assert!(request.urgent);
        assert_eq!(request.wire[0], "default");
        assert_eq!(request.wire[2], "button-0");
        assert_eq!(
            request.table[0].1,
            mailrs_client::event_reminders::notice::SHOW_EVENT
        );
        assert_eq!(request.table[1].0, "button-0");
        assert_eq!(request.table[1].2, "event");
    }
}

/// Run by `scripts/test-snap-notifications.sh` against a stand-in service
/// on a private bus; it needs one, so a plain `cargo test` skips it.
#[cfg(test)]
mod live {
    use std::cell::Cell;

    use super::*;

    #[test]
    #[ignore = "needs scripts/test-snap-notifications.sh"]
    fn the_stand_in_service_accepts_rejects_and_sends_a_click_back() {
        let app = gio::Application::new(
            Some("test.penguin.Direct"),
            gio::ApplicationFlags::NON_UNIQUE,
        );
        let clicked = Rc::new(Cell::new(false));
        let action = gio::SimpleAction::new(
            mailrs_client::event_reminders::notice::SNOOZE_REMINDER,
            Some(glib::VariantTy::STRING),
        );
        let seen = clicked.clone();
        action.connect_activate(move |_, p| {
            seen.set(p.and_then(|p| p.get::<String>()).as_deref() == Some("event"));
        });
        app.add_action(&action);
        app.register(gio::Cancellable::NONE).expect("registers");
        let direct = Direct::new(&app);
        let actions = Actions {
            open: None,
            shows: None,
            target: "event".into(),
            buttons: vec![Action::Snooze],
        };
        let context = glib::MainContext::default();
        let ok = Request::new("a", "accept", "", "body", &actions);
        assert!(context.block_on(direct.send(ok)).is_ok());
        let no = Request::new("b", "reject", "", "body", &actions);
        assert!(context.block_on(direct.send(no)).is_err());
        // The stand-in clicks the first button of "accept" after a moment.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !clicked.get() && std::time::Instant::now() < until {
            context.iteration(false);
        }
        assert!(clicked.get(), "the click reached the app action");
    }
}
