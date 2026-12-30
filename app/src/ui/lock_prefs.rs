//! Preferences → Privacy: the app lock's group, and the dialog that turns it
//! on, changes it or turns it off. The lock window shares the two password
//! fields and the words for too many tries.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gio, glib};
use mailrs_client::lock::{self, Lock, LockAfter, MINUTES, SHORTEST, State};
use mailrs_domain::translate::{fill, fill_plural, gettext, with_reason};

use crate::app::App;
use crate::app::fingerprint;

/// "Password" and "Password again", in one boxed list.
pub(crate) struct Passwords {
    pub list: gtk::ListBox,
    pub first: adw::PasswordEntryRow,
    pub second: adw::PasswordEntryRow,
}

impl Passwords {
    pub fn new() -> Passwords {
        let list = boxed_list();
        let row = |title: String| {
            let row = adw::PasswordEntryRow::builder().title(title).build();
            list.append(&row);
            row
        };
        let first = row(gettext("Password"));
        let second = row(gettext("Password again"));
        Passwords {
            list,
            first,
            second,
        }
    }

    /// The password, or what is wrong with it.
    pub fn read(&self) -> Result<String, String> {
        let (first, second) = (self.first.text(), self.second.text());
        if first.chars().count() < SHORTEST {
            return Err(fill(
                &gettext("Use at least {count} characters."),
                &[("count", &SHORTEST.to_string())],
            ));
        }
        if first != second {
            return Err(gettext("The passwords do not match."));
        }
        Ok(first.to_string())
    }
}

fn boxed_list() -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("boxed-list");
    list
}

pub(crate) fn wait_words(left: Duration) -> String {
    let seconds = left.as_secs_f64().ceil() as usize;
    fill_plural(
        "Too many tries. Try again in {count} second.",
        "Too many tries. Try again in {count} seconds.",
        seconds,
        &[("count", &seconds.to_string())],
    )
}

pub(crate) fn page(app: &Rc<App>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .title(gettext("Privacy"))
        .icon_name("penguin-mail-lock-symbolic")
        .build();
    page.add(&Group::build(app));
    page
}

struct Group {
    app: Weak<App>,
    lock: adw::SwitchRow,
    after: adw::ComboRow,
    /// What each line of `after` stands for.
    choices: RefCell<Vec<LockAfter>>,
    fingerprint: adw::SwitchRow,
    password: adw::ActionRow,
    code: adw::ActionRow,
    /// The rows are being set from the lock, so their changes are not the
    /// person's.
    filling: Cell<bool>,
}

impl Group {
    fn build(app: &Rc<App>) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder()
            .title(gettext("App lock"))
            .build();
        let lock = adw::SwitchRow::builder()
            .title(gettext("Lock Penguin Mail"))
            .subtitle(gettext("Ask for a password before showing your mail"))
            .build();
        let after = adw::ComboRow::builder().title(gettext("Lock after")).build();
        let fingerprint_row = adw::SwitchRow::builder()
            .title(gettext("Unlock with your fingerprint"))
            .visible(false)
            .build();
        let action = |title: String| {
            let row = adw::ActionRow::builder()
                .title(title)
                .activatable(true)
                .build();
            row.add_suffix(&gtk::Image::from_icon_name(
                "penguin-mail-chevron-right-symbolic",
            ));
            row
        };
        let password = action(gettext("Change password"));
        let code = action(gettext("New recovery code"));
        code.set_subtitle(&gettext("The old one stops working"));
        group.add(&lock);
        group.add(&after);
        group.add(&fingerprint_row);
        group.add(&password);
        group.add(&code);
        let hint = gtk::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .css_classes(["lock-hint", "dim-label"])
            .build();
        hint.set_markup(&hint_markup());
        group.add(&hint);

        let this = Rc::new(Group {
            app: Rc::downgrade(app),
            lock,
            after,
            choices: RefCell::default(),
            fingerprint: fingerprint_row,
            password,
            code,
            filling: Cell::default(),
        });
        this.connect();
        this.fill();
        app.watch_screen();
        let weak = Rc::downgrade(&this);
        app.when_hearing_changes(move || {
            if let Some(this) = weak.upgrade() {
                this.fill();
            }
        });
        let weak = Rc::downgrade(&this);
        glib::spawn_future_local(async move {
            if fingerprint::available().await
                && let Some(this) = weak.upgrade()
            {
                this.fingerprint.set_visible(true);
            }
        });
        // The handlers hold the group weakly, and the widget keeps it alive.
        let keep = RefCell::new(Some(this));
        group.connect_destroy(move |_| {
            keep.take();
        });
        group
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.lock.connect_active_notify(move |row| {
            let Some(this) = weak.upgrade() else { return };
            if this.filling.get() {
                return;
            }
            let Some(app) = this.app.upgrade() else { return };
            let wanted = row.is_active();
            if wanted == (app.lock_state() != State::Off) {
                return;
            }
            // The switch moves when the dialog has done the work. It goes
            // back after this signal: set from inside it, the row and the
            // switch it draws come apart.
            glib::idle_add_local_once(move || {
                this.fill();
                this.open(match wanted {
                    true => Flow::TurnOn,
                    false => Flow::TurnOff,
                });
            });
        });
        let weak = Rc::downgrade(self);
        self.after.connect_selected_notify(move |row| {
            let Some(this) = weak.upgrade() else { return };
            let chosen = this.choices.borrow().get(row.selected() as usize).copied();
            if let Some(chosen) = chosen {
                this.change(|lock| lock.after = chosen);
            }
        });
        let weak = Rc::downgrade(self);
        self.fingerprint.connect_active_notify(move |row| {
            if let Some(this) = weak.upgrade() {
                let on = row.is_active();
                this.change(|lock| lock.fingerprint = on);
            }
        });
        for (row, flow) in [
            (&self.password, Flow::ChangePassword),
            (&self.code, Flow::NewCode),
        ] {
            let weak = Rc::downgrade(self);
            row.connect_activated(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.open(flow);
                }
            });
        }
    }

    /// Saves one change to a lock that is on, unless the rows are being set.
    fn change(self: &Rc<Self>, change: impl FnOnce(&mut Lock)) {
        let Some(app) = self.app.upgrade() else { return };
        let State::On(mut lock) = app.lock_state() else {
            return;
        };
        if self.filling.get() {
            return;
        }
        change(&mut lock);
        if let Err(err) = app.save_lock(Some(lock)) {
            tracing::warn!(error = %err, "could not save the lock");
            self.fill();
        }
    }

    fn fill(&self) {
        let Some(app) = self.app.upgrade() else { return };
        let lock = match app.lock_state() {
            State::On(lock) => Some(lock),
            _ => None,
        };
        let after = match &lock {
            Some(lock) => lock.after,
            None => default_after(&app),
        };
        let mut choices = Vec::new();
        if app.hears_screen_lock() || after == LockAfter::ScreenLocks {
            choices.push(LockAfter::ScreenLocks);
        }
        choices.extend(MINUTES.map(LockAfter::Minutes));
        let words: Vec<String> = choices.iter().map(|after| after_words(*after)).collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let selected = choices.iter().position(|c| *c == after).unwrap_or(0);
        self.filling.set(true);
        self.choices.replace(choices);
        self.after.set_model(Some(&gtk::StringList::new(&words)));
        self.after.set_selected(selected as u32);
        self.lock.set_active(lock.is_some());
        self.fingerprint
            .set_active(lock.as_ref().is_none_or(|lock| lock.fingerprint));
        for row in [
            self.after.upcast_ref::<gtk::Widget>(),
            self.fingerprint.upcast_ref(),
            self.password.upcast_ref(),
            self.code.upcast_ref(),
        ] {
            row.set_sensitive(lock.is_some());
        }
        self.filling.set(false);
    }

    fn open(self: &Rc<Self>, flow: Flow) {
        let Some(app) = self.app.upgrade() else { return };
        let weak = Rc::downgrade(self);
        Steps::present(&app, flow, &self.lock, move || {
            if let Some(this) = weak.upgrade() {
                this.fill();
            }
        });
    }
}

fn default_after(app: &App) -> LockAfter {
    LockAfter::ScreenLocks.in_force(app.hears_screen_lock())
}

fn after_words(after: LockAfter) -> String {
    match after {
        LockAfter::ScreenLocks => gettext("The screen locks"),
        LockAfter::Minutes(60) => gettext("1 hour away"),
        LockAfter::Minutes(minutes) => fill_plural(
            "{count} minute away",
            "{count} minutes away",
            minutes as usize,
            &[("count", &minutes.to_string())],
        ),
    }
}

/// The line under the group, with the shortcut drawn as keys.
fn hint_markup() -> String {
    let keys = gtk::accelerator_parse(super::primary_accelerator("<Primary>l"))
        .map(|(key, mods)| gtk::accelerator_get_label(key, mods).to_string())
        .unwrap_or_default();
    let caps: Vec<String> = keys
        .split('+')
        .map(|key| {
            format!(
                "<span background=\"#808080\" background_alpha=\"22%\" weight=\"bold\">\u{2009}{}\u{2009}</span>",
                glib::markup_escape_text(key)
            )
        })
        .collect();
    let words = gettext(
        "The lock keeps people at your computer out of the app. It does not encrypt the mail files on the disk. Lock now with {keys}.",
    );
    fill(
        &glib::markup_escape_text(&words),
        &[("keys", &caps.join(" "))],
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Flow {
    TurnOn,
    TurnOff,
    ChangePassword,
    NewCode,
}

/// The dialog: the current password where one is asked for, then a new
/// password, then the recovery code.
struct Steps {
    app: Weak<App>,
    flow: Flow,
    dialog: adw::Dialog,
    pages: gtk::Stack,
    current: adw::PasswordEntryRow,
    passwords: Passwords,
    error: gtk::Label,
    /// The lock the password was checked against, or none when turning it
    /// on. What is saved was made from it.
    from: RefCell<Option<Lock>>,
    /// What the dialog is about to save.
    made: RefCell<Option<Lock>>,
    /// The code on the last page.
    code: RefCell<String>,
    cards: [gtk::Label; 4],
    checking: Cell<bool>,
    done: Box<dyn Fn()>,
}

const CURRENT: &str = "current";
const NEW: &str = "new";
const CODE: &str = "code";

impl Steps {
    fn present(
        app: &Rc<App>,
        flow: Flow,
        over: &impl IsA<gtk::Widget>,
        done: impl Fn() + 'static,
    ) {
        let title = match flow {
            Flow::TurnOn => gettext("Lock Penguin Mail"),
            Flow::TurnOff => gettext("Turn Off the Lock"),
            Flow::ChangePassword => gettext("Change password"),
            Flow::NewCode => gettext("New recovery code"),
        };
        let error = gtk::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .css_classes(["lock-error"])
            .accessible_role(gtk::AccessibleRole::Alert)
            .build();
        let current = adw::PasswordEntryRow::builder()
            .title(gettext("Password"))
            .build();
        let this = Rc::new(Steps {
            app: Rc::downgrade(app),
            flow,
            dialog: adw::Dialog::builder()
                .title(title)
                .follows_content_size(true)
                .build(),
            pages: gtk::Stack::builder()
                .vhomogeneous(false)
                .build(),
            current,
            passwords: Passwords::new(),
            error,
            from: RefCell::default(),
            made: RefCell::default(),
            code: RefCell::default(),
            cards: std::array::from_fn(|_| {
                gtk::Label::builder().css_classes(["lock-code"]).build()
            }),
            checking: Cell::default(),
            done: Box::new(done),
        });
        this.build();
        this.show(match flow {
            Flow::TurnOn => NEW,
            _ => CURRENT,
        });
        this.dialog.present(Some(over));
        this.focus();
    }

    fn build(self: &Rc<Self>) {
        let list = boxed_list();
        list.append(&self.current);
        let next = self.wide(&gettext("Continue"), Steps::check_current);
        let run = self.run(Steps::check_current);
        self.current.connect_entry_activated(move |_| run());
        self.add_page(
            CURRENT,
            &gettext("Enter your current password"),
            None,
            list.upcast_ref(),
            &[next.upcast_ref()],
        );

        let label = match self.flow {
            Flow::ChangePassword => gettext("Change password"),
            _ => gettext("Continue"),
        };
        let next = self.wide(&label, Steps::choose);
        let run = self.run(Steps::choose);
        self.passwords
            .second
            .connect_entry_activated(move |_| run());
        let second = self.passwords.second.clone();
        self.passwords.first.connect_entry_activated(move |_| {
            second.grab_focus();
        });
        self.add_page(
            NEW,
            &gettext("Choose a password"),
            Some(&gettext("Only for Penguin Mail. It stays on this computer.")),
            self.passwords.list.upcast_ref(),
            &[next.upcast_ref()],
        );

        let cards = gtk::Grid::builder()
            .column_spacing(10)
            .row_spacing(10)
            .column_homogeneous(true)
            .build();
        for (at, card) in self.cards.iter().enumerate() {
            card.set_selectable(true);
            cards.attach(card, at as i32 % 2, at as i32 / 2, 1, 1);
        }
        let two = gtk::Box::builder().spacing(10).homogeneous(true).build();
        let small = |icon: &str, words: String, run: Box<dyn Fn()>| {
            let content = adw::ButtonContent::builder()
                .icon_name(icon)
                .label(&words)
                .can_shrink(true)
                .build();
            let button = gtk::Button::builder()
                .child(&content)
                .css_classes(["lock-pill"])
                .build();
            super::name(&button, &words);
            button.connect_clicked(move |_| run());
            two.append(&button);
        };
        small("edit-copy-symbolic", gettext("Copy"), Box::new(self.run(Steps::copy)));
        small(
            "text-x-generic-symbolic",
            gettext("Save to a file"),
            Box::new(self.run(Steps::save_to_file)),
        );
        let shown = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .build();
        shown.append(&cards);
        shown.append(&two);
        let kept = gtk::CheckButton::with_label(&gettext("I have kept the code"));
        let label = match self.flow {
            Flow::NewCode => gettext("Use the New Code"),
            _ => gettext("Turn On the Lock"),
        };
        let finish = self.wide(&label, Steps::finish);
        finish.set_sensitive(false);
        let finishing = finish.clone();
        kept.connect_toggled(move |kept| finishing.set_sensitive(kept.is_active()));
        self.add_page(
            CODE,
            &gettext("Keep this code somewhere safe"),
            Some(&gettext(
                "It opens Penguin Mail if you forget the password. Nobody can send it to you again.",
            )),
            shown.upcast_ref(),
            &[kept.upcast_ref(), finish.upcast_ref()],
        );

        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.set_width_request(372);
        body.append(&self.pages);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .child(&body)
                .build(),
        ));
        self.dialog.set_child(Some(&toolbar));
        // The buttons hold the dialog weakly, and it keeps this alive
        // until it closes.
        let keep = RefCell::new(Some(Rc::clone(self)));
        self.dialog.connect_closed(move |_| {
            keep.take();
        });
    }

    fn add_page(
        &self,
        name: &str,
        heading: &str,
        lede: Option<&str>,
        middle: &gtk::Widget,
        foot: &[&gtk::Widget],
    ) {
        let page = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["lock-step"])
            .build();
        page.append(
            &gtk::Label::builder()
                .label(heading)
                .wrap(true)
                .xalign(0.0)
                .css_classes(["lock-heading"])
                .accessible_role(gtk::AccessibleRole::Heading)
                .build(),
        );
        if let Some(lede) = lede {
            page.append(
                &gtk::Label::builder()
                    .label(lede)
                    .wrap(true)
                    .xalign(0.0)
                    .css_classes(["lock-lede", "dim-label"])
                    .build(),
            );
        }
        middle.set_margin_top(20);
        page.append(middle);
        let below = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_top(24)
            .build();
        for widget in foot {
            below.append(*widget);
        }
        page.append(&below);
        self.pages.add_named(&page, Some(name));
    }

    fn run(self: &Rc<Self>, step: fn(&Rc<Steps>)) -> impl Fn() + 'static {
        let weak = Rc::downgrade(self);
        move || {
            if let Some(this) = weak.upgrade() {
                step(&this);
            }
        }
    }

    fn wide(self: &Rc<Self>, label: &str, step: fn(&Rc<Steps>)) -> gtk::Button {
        let button = gtk::Button::builder()
            .label(label)
            .css_classes(["pill", "lock-wide", "suggested-action"])
            .build();
        let run = self.run(step);
        button.connect_clicked(move |_| run());
        button
    }

    fn show(&self, name: &str) {
        self.say("");
        self.pages.set_visible_child_name(name);
        // The error sits under the page in front.
        if let Some(page) = self.pages.visible_child().and_downcast::<gtk::Box>() {
            if let Some(old) = self.error.parent().and_downcast::<gtk::Box>() {
                old.remove(&self.error);
            }
            page.append(&self.error);
        }
    }

    fn focus(&self) {
        let first: &adw::PasswordEntryRow = match self.pages.visible_child_name().as_deref() {
            Some(CURRENT) => &self.current,
            Some(NEW) => &self.passwords.first,
            _ => return,
        };
        // The dialog picks its own focus as it opens, so it is told.
        self.dialog.set_focus(Some(first));
        first.grab_focus();
    }

    fn say(&self, words: &str) {
        self.error.set_text(words);
        self.error.set_visible(!words.is_empty());
        if !words.is_empty() {
            self.error
                .announce(words, gtk::AccessibleAnnouncementPriority::High);
        }
    }

    fn set_busy(&self, busy: bool) {
        self.checking.set(busy);
        self.pages.set_sensitive(!busy);
    }

    fn lock(&self) -> Option<Lock> {
        match self.app.upgrade()?.lock_state() {
            State::On(lock) => Some(lock),
            _ => None,
        }
    }

    fn check_current(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else { return };
        let Some(lock) = self.lock() else { return };
        let text = self.current.text().to_string();
        if self.checking.get() || text.is_empty() {
            return;
        }
        let waiting = app.lock_tries().borrow().wait(Instant::now());
        if let Some(left) = waiting {
            return self.say(&wait_words(left));
        }
        self.set_busy(true);
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let checked = lock.clone();
            let right = gio::spawn_blocking(move || checked.opens(&text))
                .await
                .unwrap_or(false);
            this.set_busy(false);
            if !right {
                app.lock_tries().borrow_mut().wrong(Instant::now());
                this.say(&gettext("That password is not right."));
                this.current.grab_focus();
                return;
            }
            app.lock_tries().borrow_mut().right();
            this.from.replace(Some(lock.clone()));
            match this.flow {
                Flow::TurnOff => this.save(None),
                Flow::NewCode => {
                    this.set_busy(true);
                    let made = gio::spawn_blocking(move || lock.with_new_code()).await;
                    this.set_busy(false);
                    if let Ok((lock, code)) = made {
                        this.show_code(lock, code);
                    }
                }
                _ => {
                    this.show(NEW);
                    this.focus();
                }
            }
        });
    }

    fn choose(self: &Rc<Self>) {
        if self.checking.get() {
            return;
        }
        let password = match self.passwords.read() {
            Ok(password) => password,
            Err(words) => return self.say(&words),
        };
        let held = self.from.borrow().clone();
        let after = self.app.upgrade().map(|app| default_after(&app));
        let flow = self.flow;
        self.set_busy(true);
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let made = gio::spawn_blocking(move || match (flow, held) {
                (Flow::ChangePassword, Some(lock)) => (lock.with_password(&password), None),
                _ => {
                    let (mut lock, code) = Lock::new(&password);
                    if let Some(after) = after {
                        lock.after = after;
                    }
                    (lock, Some(code))
                }
            })
            .await;
            this.set_busy(false);
            match made {
                Ok((lock, Some(code))) => this.show_code(lock, code),
                Ok((lock, None)) => this.save(Some(lock)),
                Err(_) => {}
            }
        });
    }

    fn show_code(&self, lock: Lock, code: String) {
        for (card, part) in self.cards.iter().zip(code.split_whitespace()) {
            card.set_text(part);
        }
        self.made.replace(Some(lock));
        self.code.replace(code);
        self.show(CODE);
    }

    fn finish(self: &Rc<Self>) {
        let made = self.made.borrow().clone();
        if let Some(lock) = made {
            self.save(Some(lock));
        }
    }

    fn save(&self, lock: Option<Lock>) {
        let Some(app) = self.app.upgrade() else { return };
        // The lock window can change the password while a page here waits.
        if self.lock() != *self.from.borrow() {
            return self.say(&gettext(
                "The lock changed while this was open. Close it and try again.",
            ));
        }
        match app.save_lock(lock) {
            Ok(()) => {
                (self.done)();
                self.dialog.close();
            }
            Err(err) => self.say(&with_reason(
                &gettext("The lock could not be saved: {reason}"),
                &err,
                &[],
            )),
        }
    }

    fn copy(self: &Rc<Self>) {
        self.dialog.clipboard().set_text(&self.code.borrow());
    }

    fn save_to_file(self: &Rc<Self>) {
        let chooser = gtk::FileDialog::builder()
            .initial_name("penguin-mail-recovery-code.txt")
            .build();
        let over = self.dialog.root().and_downcast::<gtk::Window>();
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let file = match chooser.save_future(over.as_ref()).await {
                Ok(file) => file,
                // A dismissed chooser saves nothing and says nothing.
                Err(err) if err.matches(gtk::DialogError::Dismissed) => return,
                Err(err) => return this.not_saved(&err),
            };
            let Some(path) = file.path() else {
                return this.not_saved(&gettext("the folder is not on this computer"));
            };
            let code = this.code.borrow().clone();
            match gio::spawn_blocking(move || lock::save_code(&path, &code)).await {
                Ok(Ok(())) => {}
                Ok(Err(err)) => this.not_saved(&err),
                Err(_) => this.not_saved(&gettext("the write was interrupted")),
            }
        });
    }

    fn not_saved(&self, why: &impl std::fmt::Display) {
        self.say(&with_reason(
            &gettext("The code could not be saved: {reason}"),
            why,
            &[],
        ));
    }
}
