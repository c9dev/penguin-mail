//! Hearing the screen lock. `heard` is told whether the screen is locked,
//! once as soon as the answer is known and again at each change, and
//! nothing once the system stops reporting. A desktop that reports nothing
//! never calls it.

#[cfg(not(any(target_os = "macos", windows)))]
pub(super) use linux::watch;
#[cfg(target_os = "macos")]
pub(super) use macos::watch;
#[cfg(windows)]
pub(super) use self::windows::watch;

/// The portal's session monitor, which needs no permission in a Flatpak or
/// a snap. Its first signal carries the state as it is now.
#[cfg(not(any(target_os = "macos", windows)))]
mod linux {
    use std::collections::HashMap;
    use std::rc::Rc;

    use gtk::prelude::*;
    use gtk::{gio, glib};

    const PORTAL: &str = "org.freedesktop.portal.Desktop";
    const PATH: &str = "/org/freedesktop/portal/desktop";
    const INHIBIT: &str = "org.freedesktop.portal.Inhibit";
    /// The session state the portal wants an answer to, or a logout waits.
    const QUERY_END: u32 = 2;

    pub(crate) fn watch(heard: impl Fn(Option<bool>) + 'static) {
        glib::spawn_future_local(async move {
            if let Err(err) = listen(Rc::new(heard)).await {
                tracing::info!(error = %err, "no screen lock to follow");
            }
        });
    }

    async fn listen(heard: Rc<dyn Fn(Option<bool>)>) -> Result<(), glib::Error> {
        let bus = gio::bus_get_future(gio::BusType::Session).await?;
        let told_state = Rc::clone(&heard);
        // Subscribed before the call, so the first signal is not missed.
        // It lasts as long as the process.
        #[allow(deprecated)]
        bus.signal_subscribe(
            Some(PORTAL),
            Some(INHIBIT),
            Some("StateChanged"),
            Some(PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |bus, _, _, _, _, told| {
                if told.n_children() != 2 {
                    return;
                }
                let state = glib::VariantDict::new(Some(&told.child_value(1)));
                if let Ok(Some(active)) = state.lookup::<bool>("screensaver-active") {
                    told_state(Some(active));
                }
                if state.lookup::<u32>("session-state") == Ok(Some(QUERY_END)) {
                    bus.call(
                        Some(PORTAL),
                        PATH,
                        INHIBIT,
                        "QueryEndResponse",
                        Some(&glib::Variant::tuple_from_iter([told.child_value(0)])),
                        None,
                        gio::DBusCallFlags::NONE,
                        -1,
                        gio::Cancellable::NONE,
                        |_| {},
                    );
                }
            },
        );
        // A portal that restarts forgets its monitors, so one is asked for
        // each time the name appears. The first watch also starts a portal
        // that is not running yet.
        let (here, portals) = async_channel::unbounded();
        let gone = here.clone();
        gio::bus_watch_name_on_connection(
            &bus,
            PORTAL,
            gio::BusNameWatcherFlags::AUTO_START,
            move |_, _, _| {
                let _ = here.try_send(true);
            },
            move |_, _| {
                let _ = gone.try_send(false);
            },
        );
        while let Ok(up) = portals.recv().await {
            if !up {
                heard(None);
            } else if let Err(err) = monitor(&bus).await {
                tracing::info!(error = %err, "no screen lock to follow");
            }
        }
        Ok(())
    }

    async fn monitor(bus: &gio::DBusConnection) -> Result<(), glib::Error> {
        let token = "penguin_mail".to_variant();
        let options = HashMap::from([
            ("handle_token", token.clone()),
            ("session_handle_token", token),
        ]);
        bus.call_future(
            Some(PORTAL),
            PATH,
            INHIBIT,
            "CreateMonitor",
            Some(&("", options).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            -1,
        )
        .await
        .map(drop)
    }
}

/// Windows tells a window registered for it; this one is never shown and
/// has a thread and a message loop of its own, so a copy with no window
/// hears too.
#[cfg(windows)]
mod windows {
    use std::sync::OnceLock;

    use gtk::glib;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::RemoteDesktop::{
        NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG,
        RegisterClassW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_WTSSESSION_CHANGE, WNDCLASSW,
        WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
    };
    use windows::core::w;

    static TOLD: OnceLock<async_channel::Sender<bool>> = OnceLock::new();

    unsafe extern "system" fn heard_message(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_WTSSESSION_CHANGE
            && let Some(told) = TOLD.get()
        {
            match wparam.0 as u32 {
                WTS_SESSION_LOCK => {
                    let _ = told.try_send(true);
                }
                WTS_SESSION_UNLOCK => {
                    let _ = told.try_send(false);
                }
                _ => {}
            }
        }
        // SAFETY: the arguments are the ones Windows handed in.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    fn listen() -> windows::core::Result<()> {
        // SAFETY: the class and the window belong to this thread, which
        // pumps their messages until the process ends.
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(heard_message),
                lpszClassName: w!("PenguinMailScreenLock"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let window = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class.lpszClassName,
                w!(""),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )?;
            WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION)?;
            // Only now is the lock heard, so only now is it said.
            if let Some(told) = TOLD.get() {
                let _ = told.try_send(false);
            }
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                DispatchMessageW(&message);
            }
        }
        Ok(())
    }

    pub(crate) fn watch(heard: impl Fn(Option<bool>) + 'static) {
        let (told, changes) = async_channel::unbounded();
        if TOLD.set(told).is_err() {
            return;
        }
        std::thread::spawn(|| {
            if let Err(err) = listen() {
                tracing::warn!(error = %err, "could not follow the screen lock");
            }
        });
        glib::spawn_future_local(async move {
            while let Ok(locked) = changes.recv().await {
                heard(Some(locked));
            }
        });
    }
}

/// The notifications macOS sends every app as the screen locks and unlocks.
#[cfg(target_os = "macos")]
mod macos {
    use std::ptr::NonNull;

    use block2::RcBlock;
    use gtk::glib;
    use objc2_foundation::{NSDistributedNotificationCenter, NSNotification, NSString};

    pub(crate) fn watch(heard: impl Fn(Option<bool>) + 'static) {
        let (told, changes) = async_channel::unbounded();
        let center = NSDistributedNotificationCenter::defaultCenter();
        for (name, locked) in [
            ("com.apple.screenIsLocked", true),
            ("com.apple.screenIsUnlocked", false),
        ] {
            let told = told.clone();
            let block = RcBlock::new(move |_: NonNull<NSNotification>| {
                let _ = told.try_send(locked);
            });
            // SAFETY: the block only sends over a channel, from any thread,
            // and the observer lives as long as the process.
            let observer = unsafe {
                center.addObserverForName_object_queue_usingBlock(
                    Some(&NSString::from_str(name)),
                    None,
                    None,
                    &block,
                )
            };
            std::mem::forget(observer);
        }
        glib::spawn_future_local(async move {
            heard(Some(false));
            while let Ok(locked) = changes.recv().await {
                heard(Some(locked));
            }
        });
    }
}
