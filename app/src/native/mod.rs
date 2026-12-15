//! The macOS host's side of the SwiftUI windows, built with the
//! `native-mac` feature. `ffi` serves the core to Swift and never names
//! GTK; what Swift asks of GTK arrives here.

#[cfg(all(target_os = "macos", feature = "native-mac"))]
pub(crate) mod handover;
// Their pure halves are tested everywhere; the rest needs the bridge.
#[cfg(any(test, all(target_os = "macos", feature = "native-mac")))]
pub(crate) mod leaving;
#[cfg(any(test, all(target_os = "macos", feature = "native-mac")))]
pub(crate) mod restart;
#[cfg(all(target_os = "macos", feature = "native-mac"))]
pub(crate) mod route;
pub(crate) mod spawner;

#[cfg(all(target_os = "macos", feature = "native-mac"))]
pub(crate) use bridge::start;

#[cfg(all(target_os = "macos", feature = "native-mac"))]
mod bridge {
    use std::ffi::c_void;
    use std::rc::{Rc, Weak};
    use std::sync::Arc;

    use gtk::glib::thread_guard::ThreadGuard;
    use mailrs_client::settings::Settings;
    use mailrs_domain::AccountId;
    use mailrs_ffi::{PenguinMail, Preferences};

    use super::spawner::GlibSpawner;
    use crate::app::App;

    unsafe extern "C" {
        /// Swift's start, in macos/Sources/PenguinMailGTKHost/Start.swift.
        /// It takes one strong reference to a `PenguinMail` as UniFFI's
        /// handle.
        fn penguin_mail_native_start(mail: *const c_void);
    }

    /// Serves the app's core to Swift on GTK's main thread, beside the GTK
    /// windows, and hands Swift its handle. The app keeps reading the
    /// core's events and hands each on to the bridge.
    pub(crate) fn start(app: &Rc<App>) {
        let mail = PenguinMail::hosted(
            Rc::clone(&app.core),
            Rc::new(AppPreferences(Rc::downgrade(app))),
            app.sending(),
            Arc::new(GlibSpawner),
        );
        // The callback runs on the owner, GTK's main thread, the only
        // thread the guard lets reach the app. A weak reference, since the
        // app keeps the bridge.
        let weak = ThreadGuard::new(Rc::downgrade(app));
        mail.set_handover(Box::new(move |request| {
            if let Some(app) = weak.get_ref().upgrade() {
                super::handover::handle(&app, request);
            }
        }));
        // Swift's main window counts with GTK's, so sync hears when none
        // is open. The same guard as above: the callback runs on the owner.
        let weak = ThreadGuard::new(Rc::downgrade(app));
        mail.set_main_window_shown(Box::new(move |shown| {
            if let Some(app) = weak.get_ref().upgrade() {
                app.native_main_window_shown(shown);
            }
        }));
        let wanted = app.settings_with(|settings| settings.native_mac_window);
        let handed = Arc::into_raw(Arc::clone(&mail));
        // SAFETY: UniFFI's handle for an object is `Arc::into_raw` of it,
        // and Swift takes over this one strong count.
        unsafe { penguin_mail_native_start(handed.cast()) };
        // Swift registers its windows as it starts, so none means it did
        // not, and nothing it would open can open: GTK's windows stay.
        let registered = mail.native_windows().is_some();
        match registered {
            true => tracing::info!("the native windows are ready"),
            false => tracing::warn!("the native windows did not register"),
        }
        app.keep_native(mail, wanted && registered);
    }

    /// The app's own settings, which Preferences changes in place, and
    /// the names its accounts send under.
    struct AppPreferences(Weak<App>);

    impl Preferences for AppPreferences {
        fn settings(&self) -> Settings {
            self.0
                .upgrade()
                .map(|app| app.settings())
                .unwrap_or_default()
        }

        fn sender_name(&self, account: AccountId) -> Option<String> {
            self.0.upgrade()?.sender_name(account)
        }
    }
}
