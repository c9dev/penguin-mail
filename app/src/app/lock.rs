//! The app lock in the running app: the one gate every way in goes through,
//! the windows it hides and shows again, and the lock window. The file, the
//! hashing and the rules are [`mailrs_client::lock`].

use std::cell::{Cell, RefCell};
use std::io;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Instant, SystemTime};

use adw::prelude::*;
use gtk::glib;
use mailrs_client::lock::{self, Lock, LockAfter, State, Tries};
use mailrs_client::settings::Settings;

use super::{App, fingerprint, screen_lock};
use crate::ui::lock_window::{self, LockWindow};

type Request = Box<dyn FnOnce(&Rc<App>)>;

thread_local! {
    /// The running app, for what has no hand on it: a window of the composer
    /// or of a conversation, and GTK's start.
    static APP: RefCell<Weak<App>> = const { RefCell::new(Weak::new()) };
}

pub(super) struct Locking {
    path: PathBuf,
    state: RefCell<State>,
    locked: Cell<bool>,
    /// The newest thing asked for while locked.
    waiting: RefCell<Option<Request>>,
    /// The windows hidden until the person unlocks.
    held: RefCell<Vec<glib::WeakRef<gtk::Window>>>,
    window: RefCell<Option<Rc<LockWindow>>>,
    watching: Cell<bool>,
    /// When a window was last touched, on both clocks.
    last_seen: Cell<(Instant, SystemTime)>,
    /// The check for being away, while the lock is on, open and timed.
    away: RefCell<Option<glib::SourceId>>,
    screen_watched: Cell<bool>,
    /// Whether the screen is locked, once the system has said.
    screen: Cell<Option<bool>>,
    /// Told when the system starts or stops reporting a screen lock.
    on_hearing: RefCell<Option<Rc<dyn Fn()>>>,
    pub(crate) tries: RefCell<Tries>,
}

impl Locking {
    /// Reads the lock. A process starts locked when the lock is on, and
    /// nothing hands it the unlocked state: no argument, variable or file.
    pub(super) fn load(demo_folder: Option<&std::path::Path>) -> Locking {
        let path = Settings::path_for(demo_folder).with_file_name(lock::FILE);
        let state = lock::load(&path);
        Locking {
            locked: Cell::new(state != State::Off),
            state: RefCell::new(state),
            path,
            waiting: RefCell::default(),
            held: RefCell::default(),
            window: RefCell::default(),
            watching: Cell::default(),
            last_seen: Cell::new((Instant::now(), SystemTime::now())),
            away: RefCell::default(),
            screen_watched: Cell::default(),
            screen: Cell::default(),
            on_hearing: RefCell::default(),
            tries: RefCell::default(),
        }
    }
}

/// GTK has started, so the windows can be watched when the lock is on.
pub(crate) fn gtk_started() {
    if let Some(app) = APP.with_borrow(Weak::upgrade)
        && app.lock_state() != State::Off
    {
        app.watch_windows();
    }
}

/// Ctrl+L in a window with no hand on the app.
pub(crate) fn lock_now() {
    if let Some(app) = APP.with_borrow(Weak::upgrade) {
        app.lock_now();
    }
}

impl App {
    pub(super) fn start_lock(self: &Rc<Self>) {
        APP.set(Rc::downgrade(self));
        if self.lock_state() != State::Off {
            self.watch_screen();
        }
    }

    /// Follows the screen lock. Called once the lock is on, or about to be.
    pub(crate) fn watch_screen(self: &Rc<Self>) {
        if self.lock.screen_watched.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        screen_lock::watch(move |locked| {
            if let Some(app) = weak.upgrade() {
                app.screen_changed(locked);
            }
        });
    }

    /// `locked` is nothing once the system stops reporting.
    fn screen_changed(self: &Rc<Self>, locked: Option<bool>) {
        let heard = self.lock.screen.replace(locked).is_some();
        if heard != locked.is_some() {
            // What "Lock after" comes to has changed with it.
            self.watch_for_away();
            let told = self.lock.on_hearing.borrow().clone();
            if let Some(told) = told {
                told();
            }
        }
        match locked {
            Some(true) => {
                fingerprint::cancel();
                self.lock_now();
            }
            Some(false) => {
                let window = self.lock.window.borrow().clone();
                if let Some(window) = window {
                    window.read_finger();
                }
            }
            None => {}
        }
    }

    pub(crate) fn screen_locked(&self) -> bool {
        self.lock.screen.get() == Some(true)
    }

    /// Whether this desktop says when the screen locks.
    pub(crate) fn hears_screen_lock(&self) -> bool {
        self.lock.screen.get().is_some()
    }

    /// Calls `then` whenever the answer to [`App::hears_screen_lock`] changes.
    pub(crate) fn when_hearing_changes(&self, then: impl Fn() + 'static) {
        self.lock.on_hearing.replace(Some(Rc::new(then)));
    }

    /// How long "Lock after" allows, when the lock is on.
    fn lock_after(&self) -> Option<LockAfter> {
        match &*self.lock.state.borrow() {
            State::On(lock) => Some(lock.after.in_force(self.hears_screen_lock())),
            _ => None,
        }
    }

    fn away_too_long(&self) -> bool {
        let (mono, wall) = self.lock.last_seen.get();
        self.lock_after().is_some_and(|after| {
            lock::away_too_long(after, mono.elapsed(), wall.elapsed().unwrap_or_default())
        })
    }

    /// A key, click, scroll or pointer movement in one of the windows. Says
    /// whether it came too late and locked the app instead.
    fn touched(self: &Rc<Self>) -> bool {
        if self.is_locked() {
            return false;
        }
        // Looked at before the touch counts: after a sleep, the first
        // movement can arrive before the timer.
        if self.away_too_long() {
            self.lock_now();
            return true;
        }
        self.lock.last_seen.set((Instant::now(), SystemTime::now()));
        false
    }

    /// Counts from now, and checks every few seconds while "Lock after" is
    /// a time away.
    fn watch_for_away(self: &Rc<Self>) {
        self.stop_away_timer();
        self.lock.last_seen.set((Instant::now(), SystemTime::now()));
        if self.is_locked() || !matches!(self.lock_after(), Some(LockAfter::Minutes(_))) {
            return;
        }
        let weak = Rc::downgrade(self);
        let mut counted = input_in_front();
        let source = glib::timeout_add_seconds_local(5, move || {
            let Some(app) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if let Some(input) = input_in_front()
                && counted.replace(input) != Some(input)
                && app.touched()
            {
                return glib::ControlFlow::Break;
            }
            if !app.away_too_long() {
                return glib::ControlFlow::Continue;
            }
            // This source ends here, so there is none left to remove.
            app.lock.away.take();
            app.lock_now();
            glib::ControlFlow::Break
        });
        self.lock.away.replace(Some(source));
    }

    fn stop_away_timer(&self) {
        let running = self.lock.away.take();
        if let Some(running) = running {
            running.remove();
        }
    }

    pub(crate) fn is_locked(&self) -> bool {
        self.lock.locked.get()
    }

    pub(crate) fn lock_state(&self) -> State {
        self.lock.state.borrow().clone()
    }

    pub(crate) fn lock_tries(&self) -> &RefCell<Tries> {
        &self.lock.tries
    }

    /// Runs `then` now, or after unlocking with the lock window up.
    pub(crate) fn when_unlocked(self: &Rc<Self>, then: impl FnOnce(&Rc<App>) + 'static) {
        if !self.is_locked() {
            return then(self);
        }
        self.lock.waiting.replace(Some(Box::new(then)));
        self.show_lock_window();
    }

    /// Locks: the windows go, and the lock window comes up where one was
    /// showing. With nothing on screen, nothing appears.
    pub(crate) fn lock_now(self: &Rc<Self>) {
        if self.lock_state() == State::Off || self.lock.locked.replace(true) {
            return;
        }
        self.stop_away_timer();
        self.tray_follows_lock();
        self.notifications.withdraw_all();
        if !gtk::is_initialized_main_thread() {
            return;
        }
        self.watch_windows();
        let mut shown: Vec<gtk::Window> = toplevels()
            .into_iter()
            .filter(|window| window.get_visible() && !is_lock_window(window))
            .collect();
        if shown.is_empty() {
            return;
        }
        // The one in front goes last, so it comes back on top.
        shown.sort_by_key(|window| window.is_active());
        for window in &shown {
            self.hold_window(window);
        }
        self.show_lock_window();
    }

    /// The person answered: the windows come back, then what they asked for
    /// meanwhile runs.
    pub(crate) fn unlocked(self: &Rc<Self>) {
        if !self.lock.locked.replace(false) {
            return;
        }
        self.lock.tries.borrow_mut().right();
        self.tray_follows_lock();
        self.notifications.withdraw(lock::MAIL_NOTICE);
        self.watch_for_away();
        // One closed meanwhile is gone from the list and stays closed.
        let live = toplevels();
        let held: Vec<gtk::Window> = self
            .lock
            .held
            .take()
            .iter()
            .filter_map(glib::WeakRef::upgrade)
            .filter(|window| live.contains(window))
            .collect();
        let waiting = self.lock.waiting.take();
        if held.is_empty() && waiting.is_none() {
            self.show_window();
        }
        for window in held {
            window.set_visible(true);
            window.present();
        }
        if let Some(then) = waiting {
            then(self);
        }
        // Last, so that the process never counts no windows on the way.
        let lock_window = self.lock.window.take();
        fingerprint::cancel();
        if let Some(lock_window) = lock_window {
            lock_window.window.destroy();
            self.window_closed();
        }
    }

    /// Turns the lock on or changes it, or with `None` turns it off.
    pub(crate) fn save_lock(self: &Rc<Self>, lock: Option<Lock>) -> io::Result<()> {
        let state = match lock {
            Some(lock) => {
                lock.save(&self.lock.path)?;
                State::On(lock)
            }
            None => match std::fs::remove_file(&self.lock.path) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
                _ => State::Off,
            },
        };
        let on = state != State::Off;
        self.lock.state.replace(state);
        if on {
            self.watch_screen();
            if gtk::is_initialized_main_thread() {
                self.watch_windows();
            }
        }
        // The screen may have locked while the password was being hashed,
        // and with no lock left there is nothing to open the app with.
        if !on {
            self.unlocked();
        }
        self.watch_for_away();
        Ok(())
    }

    /// The tray keeps its count while locked and names no account.
    fn tray_follows_lock(&self) {
        let locked = self.is_locked();
        let handle = self.tray.lock().expect("tray slot poisoned").clone();
        if let Some(handle) = handle {
            self.core.spawn(async move {
                handle
                    .update(move |tray: &mut crate::tray::MailTray| tray.locked = locked)
                    .await;
            });
        }
    }

    fn show_lock_window(self: &Rc<Self>) {
        crate::ensure_gtk();
        if self.read_broken_again() {
            return;
        }
        self.watch_windows();
        self.apply_style();
        let shown = self.lock.window.borrow().clone();
        if let Some(shown) = shown {
            shown.window.present();
            return;
        }
        let lock_window = LockWindow::new(self);
        self.lock.window.replace(Some(Rc::clone(&lock_window)));
        self.window_opened();
        // The holiday's colour, as on the window this one stands in for.
        crate::ui::seasonal::mark(&lock_window.window, &self.settings().seasonal);
        lock_window.window.present();
    }

    /// The person may have dealt with a broken lock file since it was read.
    /// Says whether that opened the app.
    fn read_broken_again(self: &Rc<Self>) -> bool {
        if !matches!(self.lock_state(), State::Broken(_)) {
            return false;
        }
        let state = lock::load(&self.lock.path);
        if matches!(state, State::Broken(_)) {
            return false;
        }
        let off = state == State::Off;
        self.lock.state.replace(state);
        if off {
            self.unlocked();
        } else {
            let window = self.lock.window.borrow().clone();
            if let Some(window) = window {
                window.mended();
            }
        }
        off
    }

    /// The lock window was closed. The app stays locked, and goes on as
    /// with any other window closed.
    pub(crate) fn lock_window_closed(self: &Rc<Self>) {
        fingerprint::cancel();
        let closed = self.lock.window.take();
        if closed.is_some() {
            self.window_closed();
        }
    }

    /// Whether the lock window is the one in front.
    pub(crate) fn lock_window_active(&self) -> bool {
        let window = self.lock.window.borrow().clone();
        window.is_some_and(|w| w.window.is_active())
    }

    pub(crate) fn close_lock_window(&self) {
        let window = self.lock.window.borrow().clone();
        if let Some(window) = window {
            window.window.close();
        }
    }

    /// Hides every window that appears while locked, from work already under
    /// way or a way in nobody listed, and keeps it for after unlocking.
    fn watch_windows(self: &Rc<Self>) {
        if self.lock.watching.replace(true) {
            return;
        }
        let list = gtk::Window::toplevels();
        let weak = Rc::downgrade(self);
        list.connect_items_changed(move |list, position, _, added| {
            let Some(app) = weak.upgrade() else { return };
            for i in position..position + added {
                if let Some(window) = list.item(i).and_downcast::<gtk::Window>() {
                    app.adopt_window(&window);
                }
            }
        });
        for window in toplevels() {
            self.adopt_window(&window);
        }
    }

    fn adopt_window(self: &Rc<Self>, window: &gtk::Window) {
        let weak = Rc::downgrade(self);
        window.connect_visible_notify(move |window| {
            if let Some(app) = weak.upgrade() {
                app.window_shown(window);
            }
        });
        let events = gtk::EventControllerLegacy::new();
        events.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        events.connect_event(move |_, event| {
            use gtk::gdk::EventType as Kind;
            let by_hand = matches!(
                event.event_type(),
                Kind::KeyPress
                    | Kind::ButtonPress
                    | Kind::Scroll
                    | Kind::MotionNotify
                    | Kind::TouchBegin
                    | Kind::TouchUpdate
                    | Kind::TouchpadSwipe
                    | Kind::TouchpadPinch
            );
            match by_hand && weak.upgrade().is_some_and(|app| app.touched()) {
                true => glib::Propagation::Stop,
                false => glib::Propagation::Proceed,
            }
        });
        window.add_controller(events);
        self.window_shown(window);
    }

    fn window_shown(&self, window: &gtk::Window) {
        if self.is_locked() && window.get_visible() && !is_lock_window(window) {
            self.hold_window(window);
        }
    }

    fn hold_window(&self, window: &gtk::Window) {
        // A menu left open would outlive its window's surface.
        close_menus(window.upcast_ref());
        window.set_visible(false);
        let mut held = self.lock.held.borrow_mut();
        if !held.iter().any(|w| w.upgrade().as_ref() == Some(window)) {
            held.push(window.downgrade());
        }
    }
}

/// When the system last saw a key or the pointer, while one of these
/// windows is in front. The WebView2 page takes its input past GTK, so
/// reading a message is heard only this way.
#[cfg(windows)]
fn input_in_front() -> Option<u32> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut owner = 0;
    // SAFETY: both only read, and a window gone meanwhile leaves zero.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut owner)) };
    if owner != std::process::id() {
        return None;
    }
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` says its own size, as the call asks.
    unsafe { GetLastInputInfo(&mut info) }
        .as_bool()
        .then_some(info.dwTime)
}

/// Elsewhere GTK hears all of it.
#[cfg(not(windows))]
fn input_in_front() -> Option<u32> {
    None
}

fn is_lock_window(window: &gtk::Window) -> bool {
    window.widget_name() == lock_window::NAME
}

fn toplevels() -> Vec<gtk::Window> {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|widget| widget.downcast().ok())
        .collect()
}

fn close_menus(widget: &gtk::Widget) {
    let mut child = widget.first_child();
    while let Some(inside) = child {
        child = inside.next_sibling();
        close_menus(&inside);
        if let Some(popover) = inside.downcast_ref::<gtk::Popover>()
            && popover.get_visible()
        {
            popover.popdown();
        }
    }
}
