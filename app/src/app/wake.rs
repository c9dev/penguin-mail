//! Reconnecting every account after the computer slept or changed network.
//!
//! A suspend leaves each IMAP socket dead, and the network monitor's
//! availability flag often stays true across it, so nothing else tells the
//! app to sign in again. `network-changed` and logind's `PrepareForSleep`
//! do. Both can fire several times in a row; one reset follows the burst.

use std::cell::Cell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::gio::prelude::*;
use gtk::{gio, glib};

use super::App;

/// How long a burst of signals gathers before the reset runs.
const SETTLE: Duration = Duration::from_secs(3);

/// Lets one run through per burst.
#[derive(Default)]
struct Latch(Cell<bool>);

impl Latch {
    /// True for the first call after the last `release`.
    fn claim(&self) -> bool {
        !self.0.replace(true)
    }

    fn release(&self) {
        self.0.set(false);
    }
}

impl App {
    /// Resets every account's connections after a network change or a
    /// resume from suspend, once for a burst of signals.
    pub(super) fn watch_for_wake(self: &Rc<Self>, monitor: &gio::NetworkMonitor) {
        let latch = Rc::new(Latch::default());
        let reset = {
            let weak = Rc::downgrade(self);
            move || reconnect_soon(&weak, &latch)
        };
        let again = reset.clone();
        monitor.connect_network_changed(move |_, _| again());
        #[cfg(target_os = "linux")]
        if !self.core.demo {
            subscribe_to_resume(reset);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = reset;
    }
}

fn reconnect_soon(app: &Weak<App>, latch: &Rc<Latch>) {
    if !latch.claim() {
        return;
    }
    let (app, latch) = (app.clone(), Rc::clone(latch));
    glib::timeout_add_local_once(SETTLE, move || {
        latch.release();
        if let Some(app) = app.upgrade() {
            app.core.reconnect_all();
        }
    });
}

/// Calls `on_resume` when logind says the computer woke up.
#[cfg(target_os = "linux")]
fn subscribe_to_resume(on_resume: impl Fn() + Clone + 'static) {
    glib::spawn_future_local(async move {
        let bus = match gio::bus_get_future(gio::BusType::System).await {
            Ok(bus) => bus,
            Err(err) => {
                tracing::debug!(error = %err, "no system bus, so no resume signal");
                return;
            }
        };
        let subscription = bus.subscribe_to_signal(
            Some("org.freedesktop.login1"),
            Some("org.freedesktop.login1.Manager"),
            Some("PrepareForSleep"),
            Some("/org/freedesktop/login1"),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                // true as the computer goes to sleep, false as it wakes.
                if signal.parameters.get::<(bool,)>() == Some((false,)) {
                    on_resume();
                }
            },
        );
        // The subscription lasts as long as the process.
        std::mem::forget(subscription);
    });
}

#[cfg(test)]
mod tests {
    use super::Latch;

    #[test]
    fn a_burst_of_signals_claims_the_reset_once() {
        let latch = Latch::default();
        assert!(latch.claim());
        assert!(!latch.claim());
        assert!(!latch.claim());
        latch.release();
        assert!(latch.claim());
    }
}
