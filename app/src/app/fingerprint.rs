//! The fingerprint reader, or the system's own prompt: [`available`],
//! [`ask`] and [`cancel`]. It only ever opens the lock: an error, a cancel
//! or a missing service leaves the app locked with the password field ready.

#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) use linux::{ask, available, cancel};
#[cfg(target_os = "macos")]
pub(crate) use macos::{ask, available, cancel};
#[cfg(windows)]
pub(crate) use self::windows::{ask, available, cancel};

/// What asking came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Match,
    /// Tried and not recognized. The Mac does not tell it from a cancel.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    NoMatch,
    /// No reader, a cancel or an error.
    Gone,
}

/// Whether the prompt reads quietly beside the password field, so it may
/// wait while the lock window is in front and let go when it is not. The
/// system's own dialogs take the focus themselves, and asking again each
/// time it comes back would never end.
pub(crate) const QUIET: bool = cfg!(not(any(target_os = "macos", windows)));

/// fprintd on the system bus. A Flatpak or a snap cannot reach it.
#[cfg(not(any(target_os = "macos", windows)))]
mod linux {
    use std::cell::{Cell, RefCell};

    use gtk::prelude::*;
    use gtk::{gio, glib};
    use mailrs_client::packaging::{BUILT_FOR, Packaging};

    use super::Answer;

    const NAME: &str = "net.reactivated.Fprint";
    const MANAGER: &str = "/net/reactivated/Fprint/Manager";
    const DEVICE: &str = "net.reactivated.Fprint.Device";
    /// The fingers looked at before giving up, as fprintd's login module has.
    const TRIES: u32 = 3;

    struct Claimed {
        bus: gio::DBusConnection,
        device: String,
        /// Ends the wait for the reader.
        stop: async_channel::Sender<String>,
    }

    thread_local! {
        static CLAIMED: RefCell<Option<Claimed>> = const { RefCell::new(None) };
        /// Counts cancels, so an ask still looking for the reader gives up.
        static CANCELED: Cell<u64> = const { Cell::new(0) };
    }

    async fn call(
        bus: &gio::DBusConnection,
        path: &str,
        interface: &str,
        method: &str,
        arguments: Option<glib::Variant>,
    ) -> Result<glib::Variant, glib::Error> {
        bus.call_future(
            Some(NAME),
            path,
            interface,
            method,
            arguments.as_ref(),
            None,
            gio::DBusCallFlags::NONE,
            -1,
        )
        .await
    }

    /// Sends a call and lets it go, in the order of the calls before it.
    fn send(bus: &gio::DBusConnection, path: &str, method: &str) {
        bus.call(
            Some(NAME),
            path,
            DEVICE,
            method,
            None,
            None,
            gio::DBusCallFlags::NONE,
            -1,
            gio::Cancellable::NONE,
            |_| {},
        );
    }

    /// The reader, when it has an enrolled finger of this person's.
    async fn device() -> Option<(gio::DBusConnection, String)> {
        if matches!(BUILT_FOR, Packaging::Flatpak | Packaging::Snap) {
            return None;
        }
        let bus = gio::bus_get_future(gio::BusType::System).await.ok()?;
        let found = call(
            &bus,
            MANAGER,
            "net.reactivated.Fprint.Manager",
            "GetDefaultDevice",
            None,
        )
        .await
        .ok()?;
        let device = found.try_child_value(0)?.str()?.to_string();
        let enrolled = call(
            &bus,
            &device,
            DEVICE,
            "ListEnrolledFingers",
            Some(("",).to_variant()),
        )
        .await
        .ok()?;
        (enrolled.try_child_value(0)?.n_children() > 0).then_some((bus, device))
    }

    pub(crate) async fn available() -> bool {
        device().await.is_some()
    }

    /// Lets go of the reader, so that unlocking the screen can use it.
    pub(crate) fn cancel() {
        CANCELED.set(CANCELED.get() + 1);
        let claimed = CLAIMED.take();
        if let Some(claimed) = claimed {
            send(&claimed.bus, &claimed.device, "VerifyStop");
            send(&claimed.bus, &claimed.device, "Release");
            let _ = claimed.stop.try_send("cancel".into());
        }
    }

    pub(crate) async fn ask(_over: &adw::Window) -> Answer {
        cancel();
        let mine = CANCELED.get();
        let Some((bus, device)) = device().await else {
            return Answer::Gone;
        };
        if CANCELED.get() != mine {
            return Answer::Gone;
        }
        let (status, statuses) = async_channel::unbounded::<String>();
        CLAIMED.replace(Some(Claimed {
            bus: bus.clone(),
            device: device.clone(),
            stop: status.clone(),
        }));
        #[allow(deprecated)]
        let heard = bus.signal_subscribe(
            Some(NAME),
            Some(DEVICE),
            Some("VerifyStatus"),
            Some(&device),
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, _, told| {
                if let Some((result, _done)) = told.get::<(String, bool)>() {
                    let _ = status.try_send(result);
                }
            },
        );
        let answer = verify(&bus, &device, &statuses, mine).await;
        #[allow(deprecated)]
        bus.signal_unsubscribe(heard);
        // A cancel has let go already, and the reader may be claimed again.
        if CANCELED.get() == mine {
            CLAIMED.take();
            send(&bus, &device, "VerifyStop");
            send(&bus, &device, "Release");
        }
        answer
    }

    async fn verify(
        bus: &gio::DBusConnection,
        device: &str,
        statuses: &async_channel::Receiver<String>,
        mine: u64,
    ) -> Answer {
        let claim = Some(("",).to_variant());
        if call(bus, device, DEVICE, "Claim", claim).await.is_err() {
            return Answer::Gone;
        }
        // A cancel that came meanwhile sent its Release too early to count.
        if CANCELED.get() != mine {
            send(bus, device, "Release");
            return Answer::Gone;
        }
        for _ in 0..TRIES {
            let finger = Some(("any",).to_variant());
            if CANCELED.get() != mine
                || call(bus, device, DEVICE, "VerifyStart", finger)
                    .await
                    .is_err()
            {
                return Answer::Gone;
            }
            loop {
                let Ok(status) = statuses.recv().await else {
                    return Answer::Gone;
                };
                match status.as_str() {
                    "verify-match" => return Answer::Match,
                    "verify-no-match" => break,
                    // A finger to place again; the reader is still reading.
                    "verify-retry-scan"
                    | "verify-swipe-too-short"
                    | "verify-finger-not-centered"
                    | "verify-remove-and-retry" => {}
                    _ => return Answer::Gone,
                }
            }
            send(bus, device, "VerifyStop");
        }
        Answer::NoMatch
    }
}

/// Windows Hello.
#[cfg(windows)]
mod windows {
    use std::cell::RefCell;

    use gtk::prelude::*;
    use mailrs_domain::translate::gettext;
    use windows::Security::Credentials::UI::{
        UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
    };
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
    use windows::core::HSTRING;
    use windows_future::IAsyncOperation;

    use super::Answer;

    thread_local! {
        static ASKING: RefCell<Option<IAsyncOperation<UserConsentVerificationResult>>> =
            const { RefCell::new(None) };
    }

    pub(crate) async fn available() -> bool {
        let Ok(check) = UserConsentVerifier::CheckAvailabilityAsync() else {
            return false;
        };
        matches!(check.await, Ok(UserConsentVerifierAvailability::Available))
    }

    fn start(over: &adw::Window) -> Option<IAsyncOperation<UserConsentVerificationResult>> {
        let surface = over.surface()?.downcast::<gdk4_win32::Win32Surface>().ok()?;
        let window = HWND(surface.handle().0);
        let interop =
            windows::core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>().ok()?;
        let why = HSTRING::from(gettext("Unlock Penguin Mail"));
        // SAFETY: the handle is the lock window's own, which is on screen.
        unsafe { interop.RequestVerificationForWindowAsync(window, &why) }.ok()
    }

    pub(crate) async fn ask(over: &adw::Window) -> Answer {
        let Some(asking) = start(over) else {
            return Answer::Gone;
        };
        ASKING.replace(Some(asking.clone()));
        let said = asking.await;
        ASKING.take();
        match said {
            Ok(UserConsentVerificationResult::Verified) => Answer::Match,
            Ok(UserConsentVerificationResult::RetriesExhausted) => Answer::NoMatch,
            _ => Answer::Gone,
        }
    }

    pub(crate) fn cancel() {
        let asking = ASKING.take();
        if let Some(asking) = asking {
            let _ = asking.Cancel();
        }
    }
}

/// Touch ID.
#[cfg(target_os = "macos")]
mod macos {
    use std::cell::RefCell;

    use block2::RcBlock;
    use mailrs_domain::translate::gettext;
    use objc2::rc::Retained;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSError, NSString};
    use objc2_local_authentication::{LAContext, LAPolicy};

    use super::Answer;

    const POLICY: LAPolicy = LAPolicy::DeviceOwnerAuthenticationWithBiometrics;

    thread_local! {
        static ASKING: RefCell<Option<Retained<LAContext>>> = const { RefCell::new(None) };
    }

    pub(crate) async fn available() -> bool {
        // SAFETY: a new context, asked on the thread that made it.
        unsafe { LAContext::new().canEvaluatePolicy_error(POLICY).is_ok() }
    }

    pub(crate) async fn ask(_over: &adw::Window) -> Answer {
        cancel();
        // SAFETY: a new context has no requirements.
        let context = unsafe { LAContext::new() };
        let (told, answer) = async_channel::bounded(1);
        let reply = RcBlock::new(move |ok: Bool, _: *mut NSError| {
            let _ = told.try_send(ok.as_bool());
        });
        // The system words the rest: "Penguin Mail is trying to ...".
        let why = NSString::from_str(&gettext("Unlock Penguin Mail"));
        // SAFETY: the reply block only sends over a channel, from any thread.
        unsafe { context.evaluatePolicy_localizedReason_reply(POLICY, &why, &reply) };
        ASKING.replace(Some(context));
        let ok = answer.recv().await;
        ASKING.take();
        match ok {
            Ok(true) => Answer::Match,
            _ => Answer::Gone,
        }
    }

    pub(crate) fn cancel() {
        let asking = ASKING.take();
        if let Some(asking) = asking {
            // SAFETY: invalidating a context is allowed at any time.
            unsafe { asking.invalidate() };
        }
    }
}
