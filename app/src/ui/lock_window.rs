//! The lock window: all that shows while Penguin Mail is locked. It asks for
//! the password, takes the recovery code for a forgotten one, and says which
//! file to delete when the lock's file does not read.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Instant;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use mailrs_client::lock::{Lock, State};
use mailrs_domain::translate::{fill, gettext, with_reason};

use super::lock_prefs::{Passwords, wait_words};
use crate::app::App;
use crate::app::fingerprint::{self, Answer};

/// The widget name the app knows this window by, so it never hides it.
pub(crate) const NAME: &str = "app-lock";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Asking {
    Password,
    Code,
    NewPassword,
}

pub(crate) struct LockWindow {
    pub window: adw::Window,
    app: Weak<App>,
    title: gtk::Label,
    lede: gtk::Label,
    field: gtk::Box,
    entry: gtk::Entry,
    go: gtk::Button,
    passwords: Passwords,
    choose: gtk::Button,
    error: gtk::Label,
    link: gtk::Button,
    asking: Cell<Asking>,
    /// An answer is being hashed, so a second Enter changes nothing.
    checking: Cell<bool>,
    countdown: RefCell<Option<glib::SourceId>>,
    /// A fingerprint opens the lock here: there is a reader, the person
    /// allows it, and it has not given up.
    reader: Cell<bool>,
    /// The system's own prompt has been up once.
    prompted: Cell<bool>,
}

impl LockWindow {
    pub fn new(app: &Rc<App>) -> Rc<LockWindow> {
        let title = gtk::Label::builder()
            .wrap(true)
            .justify(gtk::Justification::Center)
            .css_classes(["lock-title"])
            .accessible_role(gtk::AccessibleRole::Heading)
            .build();
        let lede = gtk::Label::builder()
            .wrap(true)
            .justify(gtk::Justification::Center)
            .css_classes(["lock-lede", "dim-label"])
            .build();
        let entry = gtk::Entry::builder().hexpand(true).build();
        // The theme's go-next is a chevron, and the mockup draws an arrow.
        let go = gtk::Button::builder()
            .child(&gtk::Label::new(Some("→")))
            .tooltip_text(gettext("Unlock"))
            .css_classes(["lock-go"])
            .build();
        super::name(&go, &gettext("Unlock"));
        let field = gtk::Box::builder()
            .spacing(8)
            .css_classes(["lock-field"])
            .build();
        field.append(&entry);
        field.append(&go);
        let passwords = Passwords::new();
        passwords.list.set_margin_top(24);
        let choose = gtk::Button::builder()
            .label(gettext("Continue"))
            .margin_top(12)
            .css_classes(["pill", "lock-wide", "suggested-action"])
            .build();
        let error = gtk::Label::builder()
            .wrap(true)
            .justify(gtk::Justification::Center)
            .css_classes(["lock-error"])
            .accessible_role(gtk::AccessibleRole::Alert)
            .build();
        let link = gtk::Button::builder()
            .halign(gtk::Align::Center)
            .css_classes(["flat", "lock-link"])
            .build();

        let gate = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .css_classes(["lock-gate"])
            .build();
        gate.append(&mark());
        gate.append(&title);
        gate.append(&lede);
        let forms = gtk::Box::new(gtk::Orientation::Vertical, 0);
        forms.append(&field);
        forms.append(&passwords.list);
        forms.append(&choose);
        gate.append(
            &adw::Clamp::builder()
                .maximum_size(320)
                .tightening_threshold(320)
                .child(&forms)
                .build(),
        );
        gate.append(&error);
        gate.append(&link);

        let header = adw::HeaderBar::builder().show_title(false).build();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(
                &adw::Clamp::builder()
                    .maximum_size(440)
                    .tightening_threshold(440)
                    .margin_start(24)
                    .margin_end(24)
                    .child(&gate)
                    .build(),
            )
            .build();
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&scroll));
        let window = adw::Window::builder()
            .title(gettext("Penguin Mail"))
            .default_width(720)
            .default_height(560)
            .width_request(360)
            .height_request(294)
            .content(&toolbar)
            .build();
        window.set_widget_name(NAME);
        crate::ui::window::track_dark_class(&window);
        let keys = gtk::ShortcutController::new();
        keys.add_shortcut(gtk::Shortcut::new(
            super::primary_trigger("<Primary>w"),
            Some(gtk::NamedAction::new("window.close")),
        ));
        let weak = Rc::downgrade(app);
        keys.add_shortcut(gtk::Shortcut::new(
            super::primary_trigger("<Primary>q"),
            Some(gtk::CallbackAction::new(move |_, _| {
                if let Some(app) = weak.upgrade() {
                    app.quit();
                }
                glib::Propagation::Stop
            })),
        ));
        window.add_controller(keys);

        let this = Rc::new(LockWindow {
            window,
            app: Rc::downgrade(app),
            title,
            lede,
            field,
            entry,
            go,
            passwords,
            choose,
            error,
            link,
            asking: Cell::new(Asking::Password),
            checking: Cell::new(false),
            countdown: RefCell::default(),
            reader: Cell::default(),
            prompted: Cell::default(),
        });
        this.connect();
        match app.lock_state() {
            State::Broken(path) => this.show_broken(&path),
            _ => this.ask(Asking::Password),
        }
        this.find_reader();
        this
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let on = |run: fn(&Rc<LockWindow>)| {
            let weak = weak.clone();
            move || {
                if let Some(this) = weak.upgrade() {
                    run(&this);
                }
            }
        };
        let answer = on(LockWindow::answer);
        self.entry.connect_activate(move |_| answer());
        let answer = on(LockWindow::answer);
        self.go.connect_clicked(move |_| answer());
        let choose = on(LockWindow::choose_password);
        self.choose.connect_clicked(move |_| choose());
        let choose = on(LockWindow::choose_password);
        self.passwords
            .second
            .connect_entry_activated(move |_| choose());
        let second = self.passwords.second.clone();
        self.passwords.first.connect_entry_activated(move |_| {
            second.grab_focus();
        });
        let switch = on(|this| {
            this.ask(match this.asking.get() {
                Asking::Password => Asking::Code,
                _ => Asking::Password,
            })
        });
        self.link.connect_clicked(move |_| switch());
        // A reader left waiting would keep the screen lock from using it.
        let weak = Rc::downgrade(self);
        self.window.connect_is_active_notify(move |window| {
            let Some(this) = weak.upgrade() else { return };
            if window.is_active() {
                this.read_finger();
            } else if fingerprint::QUIET {
                fingerprint::cancel();
            }
        });
        // The app holds this window, so closing it has to let go.
        let app = self.app.clone();
        self.window.connect_close_request(move |_| {
            if let Some(app) = app.upgrade() {
                app.lock_window_closed();
            }
            glib::Propagation::Proceed
        });
    }

    fn lock(&self) -> Option<Lock> {
        match self.app.upgrade()?.lock_state() {
            State::On(lock) => Some(lock),
            _ => None,
        }
    }

    fn ask(self: &Rc<Self>, asking: Asking) {
        self.asking.set(asking);
        let (title, lede, hint, link) = match asking {
            Asking::Password => (
                gettext("Penguin Mail is locked"),
                gettext("Enter your password."),
                gettext("Password"),
                gettext("Forgot your password?"),
            ),
            Asking::Code => (
                gettext("Use your recovery code"),
                gettext("You got it when you turned the lock on."),
                gettext("Recovery code"),
                gettext("Use the password"),
            ),
            Asking::NewPassword => (
                gettext("Choose a password"),
                gettext("Only for Penguin Mail. It stays on this computer."),
                String::new(),
                String::new(),
            ),
        };
        self.title.set_text(&title);
        self.lede.set_text(&lede);
        if asking == Asking::Password {
            self.offer_finger();
        } else if fingerprint::QUIET {
            fingerprint::cancel();
        }
        self.entry.set_placeholder_text(Some(&hint));
        super::name(&self.entry, &hint);
        self.entry.set_visibility(asking == Asking::Code);
        self.entry.set_input_purpose(match asking {
            Asking::Code => gtk::InputPurpose::FreeForm,
            _ => gtk::InputPurpose::Password,
        });
        self.entry.set_text("");
        self.link.set_label(&link);
        let new_password = asking == Asking::NewPassword;
        self.field.set_visible(!new_password);
        self.link.set_visible(!new_password);
        self.passwords.list.set_visible(new_password);
        self.choose.set_visible(new_password);
        self.say("");
        if new_password {
            self.passwords.first.grab_focus();
        } else {
            self.entry.grab_focus();
            self.wait_if_told();
        }
    }

    fn find_reader(self: &Rc<Self>) {
        if !self.lock().is_some_and(|lock| lock.fingerprint) {
            return;
        }
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            if fingerprint::available().await {
                this.reader.set(true);
                if this.asking.get() == Asking::Password {
                    this.offer_finger();
                }
            }
        });
    }

    /// Says the reader is there, and waits on it.
    fn offer_finger(self: &Rc<Self>) {
        if self.reader.get() {
            self.lede.set_text(&gettext(
                "Enter your password, or touch the fingerprint reader.",
            ));
            self.read_finger();
        }
    }

    /// Waits for a finger while this window is in front and the screen is
    /// open, or puts the system's own prompt up the first time.
    pub(crate) fn read_finger(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else { return };
        let ready = self.reader.get()
            && self.asking.get() == Asking::Password
            && self.window.is_active()
            && !app.screen_locked()
            && app.is_locked();
        if !ready || (!fingerprint::QUIET && self.prompted.replace(true)) {
            return;
        }
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            match fingerprint::ask(&this.window).await {
                Answer::Match if this.asking.get() == Asking::Password => app.unlocked(),
                Answer::Match => {}
                // The quiet reader was let go, and waits again later.
                Answer::Gone if fingerprint::QUIET => {}
                // The password from here on. The system's prompt is not put
                // up again, so the line stops naming it.
                Answer::NoMatch | Answer::Gone => {
                    this.reader.set(false);
                    if this.asking.get() == Asking::Password {
                        this.lede.set_text(&gettext("Enter your password."));
                    }
                }
            }
        });
    }

    /// The broken file reads again, so this window asks for its password.
    pub(crate) fn mended(self: &Rc<Self>) {
        self.lede.set_selectable(false);
        self.error.set_visible(true);
        self.ask(Asking::Password);
        self.find_reader();
    }

    fn show_broken(&self, path: &std::path::Path) {
        self.title.set_text(&gettext("Penguin Mail is locked"));
        self.lede.set_text(&fill(
            &gettext(
                "The lock's file cannot be read. To turn the lock off, delete {path} and start Penguin Mail again.",
            ),
            &[("path", &path.display().to_string())],
        ));
        self.lede.set_selectable(true);
        for part in [
            self.field.upcast_ref::<gtk::Widget>(),
            self.passwords.list.upcast_ref(),
            self.choose.upcast_ref(),
            self.error.upcast_ref(),
            self.link.upcast_ref(),
        ] {
            part.set_visible(false);
        }
    }

    fn say(&self, words: &str) {
        self.error.set_text(words);
        if words.is_empty() {
            self.entry.remove_css_class("error");
        } else {
            self.entry.add_css_class("error");
            self.error
                .announce(words, gtk::AccessibleAnnouncementPriority::High);
        }
    }

    fn set_busy(&self, busy: bool) {
        self.checking.set(busy);
        self.field.set_sensitive(!busy);
        self.passwords.list.set_sensitive(!busy);
        self.choose.set_sensitive(!busy);
        self.link.set_sensitive(!busy);
    }

    /// Looks at what is in the field: the password, or the recovery code.
    fn answer(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else { return };
        let Some(lock) = self.lock() else { return };
        let text = self.entry.text().to_string();
        let waiting = app.lock_tries().borrow().wait(Instant::now()).is_some();
        if self.checking.get() || waiting || text.is_empty() {
            return;
        }
        let asking = self.asking.get();
        self.set_busy(true);
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let right = gio::spawn_blocking(move || match asking {
                Asking::Code => lock.recovers(&text),
                _ => lock.opens(&text),
            })
            .await
            .unwrap_or(false);
            this.set_busy(false);
            if !app.is_locked() {
                return;
            }
            if !right {
                app.lock_tries().borrow_mut().wrong(Instant::now());
                this.say(&match asking {
                    Asking::Code => gettext("That code is not right."),
                    _ => gettext("That password is not right."),
                });
                this.entry.grab_focus();
                this.wait_if_told();
                return;
            }
            app.lock_tries().borrow_mut().right();
            match asking {
                Asking::Code => this.ask(Asking::NewPassword),
                _ => app.unlocked(),
            }
        });
    }

    /// After the recovery code: the new password, then in.
    fn choose_password(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else { return };
        let Some(lock) = self.lock() else { return };
        if self.checking.get() || self.asking.get() != Asking::NewPassword {
            return;
        }
        let password = match self.passwords.read() {
            Ok(password) => password,
            Err(words) => return self.say(&words),
        };
        self.set_busy(true);
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let made = gio::spawn_blocking(move || lock.with_password(&password)).await;
            this.set_busy(false);
            let Ok(lock) = made else { return };
            match app.save_lock(Some(lock)) {
                Ok(()) => app.unlocked(),
                Err(err) => this.say(&with_reason(
                    &gettext("The password could not be saved: {reason}"),
                    &err,
                    &[],
                )),
            }
        });
    }

    /// Holds the field shut while wrong answers have to wait.
    fn wait_if_told(self: &Rc<Self>) {
        let waiting = self
            .app
            .upgrade()
            .is_some_and(|app| app.lock_tries().borrow().wait(Instant::now()).is_some());
        if !waiting || self.countdown.borrow().is_some() {
            return;
        }
        self.count_down();
        let weak = Rc::downgrade(self);
        let source = glib::timeout_add_seconds_local(1, move || {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if this.count_down() {
                return glib::ControlFlow::Continue;
            }
            this.countdown.take();
            glib::ControlFlow::Break
        });
        self.countdown.replace(Some(source));
    }

    /// Shows the time left, and says whether there is any.
    fn count_down(&self) -> bool {
        let Some(app) = self.app.upgrade() else {
            return false;
        };
        let left = app.lock_tries().borrow().wait(Instant::now());
        self.field.set_sensitive(left.is_none() && !self.checking.get());
        let Some(left) = left else {
            self.say("");
            self.entry.grab_focus();
            return false;
        };
        self.error.set_text(&wait_words(left));
        true
    }
}

/// The penguin of the app icon, asleep: the same body, flap and beak, with
/// the eyes closed. Drawn here rather than loaded, since GTK reads an SVG
/// picture through a sandboxed loader that can keep its caller waiting.
fn mark() -> gtk::DrawingArea {
    const BODY: &str = "M160.4 72.9H279.6V145.5a7.3 7.3 0 0 1-7.2 7.2H167.6a7.3 7.3 0 0 1-7.2-7.2Z";
    const SHELL: &str = "M165.5 62H274.5A15.5 15.5 0 0 1 290 77.5V147.5A15.5 15.5 0 0 1 274.5 163H165.5A15.5 15.5 0 0 1 150 147.5V77.5A15.5 15.5 0 0 1 165.5 62Z";
    const FLAP: &str = "M159.4 71.9L220 118.6L280.6 71.9Z";
    const EYES: &str = "M185 129q7 7 14 0M241 129q7 7 14 0";
    const BEAK: &str = "M212.5 123.7H227.5q1.6 0-.2 1.7L221.5 137q-1.5 1.5-3 0L212.7 125.4q-1.8-1.7-.2-1.7Z";
    let area = gtk::DrawingArea::builder()
        .content_width(148)
        .content_height(118)
        .halign(gtk::Align::Center)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let paths = [SHELL, BODY, FLAP, EYES, BEAK].map(|d| {
        gtk::gsk::Path::parse(d).expect("the mark's paths are written out above")
    });
    area.set_draw_func(move |_, cr, _, _| {
        let [shell, body, flap, eyes, beak] = &paths;
        // The frame is lighter on a dark window, where ink would vanish.
        let ink = match adw::StyleManager::default().is_dark() {
            true => "#6d6058",
            false => "#2f2a27",
        };
        cr.translate(-146.0, -56.0);
        let fill = |path: &gtk::gsk::Path, colour: &str| {
            let colour = gdk::RGBA::parse(colour).expect("a colour written out above");
            cr.set_source_color(&colour);
            cr.new_path();
            path.to_cairo(cr);
            // A failed fill leaves the mark unpainted, and nothing to do.
            let _ = cr.fill();
        };
        fill(shell, ink);
        fill(body, "#fdfaf4");
        fill(flap, ink);
        fill(beak, "#e06a14");
        cr.set_source_color(&gdk::RGBA::parse("#2f2a27").expect("a colour written out above"));
        cr.set_line_width(4.4);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        cr.new_path();
        eyes.to_cairo(cr);
        let _ = cr.stroke();
    });
    let weak = area.downgrade();
    let style = adw::StyleManager::default();
    let watch = style.connect_dark_notify(move |_| {
        if let Some(area) = weak.upgrade() {
            area.queue_draw();
        }
    });
    let watch = RefCell::new(Some(watch));
    area.connect_destroy(move |_| {
        if let Some(watch) = watch.take() {
            adw::StyleManager::default().disconnect(watch);
        }
    });
    area
}
