//! Import Mail: where the mail is, which folders, the copying and what came
//! of it. It is built from Add Account's parts. What is ticked, the counts,
//! the words for a failure and the copying itself live in
//! `mailrs_client::import`; this draws them.
//!
//! The job belongs to [`Core`], so closing the dialog leaves it running and
//! opening it again shows it.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};

use mailrs_client::core::Core;
use mailrs_client::import::choice::{self, Choice, Found, Origin, Tick, grouped};
use mailrs_client::import::job::{End, Job};
use mailrs_client::import::{Source, Why, thunderbird};
use mailrs_domain::translate::{fill, gettext};

use super::add_account::{self, Banded, banded, boxed_list, heading, label, pill};
use super::post_band::PostBand;
use mailrs_client::add_account::post::Band;

/// How often the pages of a running import are read again.
const TICK: Duration = Duration::from_millis(150);
/// How far each level of folders is set in.
const INDENT: i32 = 22;

/// What the dialog asks of the window.
pub struct Hooks {
    /// Runs the job; the window keeps at it after the dialog closes.
    pub start: Box<dyn Fn(Arc<Job>)>,
    /// Opens Add Account over the dialog with the address filled in.
    pub add_account: Box<dyn Fn(String)>,
    /// Shows the imported mail.
    pub show_mail: Box<dyn Fn()>,
}

/// A centred or left-set page over the band, whose words and buttons are
/// filled in each time it is shown.
struct Note {
    banded: Banded,
    title: gtk::Label,
    lede: gtk::Label,
    middle: gtk::Box,
    foot: gtk::Box,
}

/// What a button of a page does.
type Press = Box<dyn Fn(&Rc<Dialog>)>;

fn note(tag: &str, title: &str, centered: bool) -> Note {
    let banded = banded(tag, title);
    let heading = heading("");
    let lede = label(
        "",
        &[if centered {
            "post-lede"
        } else {
            "post-lede-small"
        }],
    );
    if centered {
        banded.body.add_css_class("centered");
        for line in [&heading, &lede] {
            line.set_xalign(0.5);
            line.set_justify(gtk::Justification::Center);
        }
    }
    let middle = column();
    banded.body.append(&heading);
    banded.body.append(&lede);
    banded.body.append(&middle);
    let foot = column();
    banded.bottom_bar(&foot).add_css_class("import-foot");
    Note {
        banded,
        title: heading,
        lede,
        middle,
        foot,
    }
}

/// A page with its own header and no band: the folders and the lists.
struct Flat {
    page: adw::NavigationPage,
    body: gtk::Box,
    foot: gtk::Box,
}

fn flat(tag: &str, title: &str) -> Flat {
    let body = column();
    body.add_css_class("post-body");
    body.add_css_class("import-flat");
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&body)
        .vexpand(true)
        .build();
    let foot = column();
    foot.add_css_class("import-foot");
    foot.add_css_class("post-bottom");
    let toolbar = adw::ToolbarView::builder()
        .content(&scroller)
        .css_classes(["post-opaque"])
        .build();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.add_bottom_bar(&foot);
    let page = adw::NavigationPage::builder()
        .title(title)
        .tag(tag)
        .child(&toolbar)
        .build();
    Flat { page, body, foot }
}

fn column() -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, 0)
}

fn clear(widget: &gtk::Box) {
    while let Some(child) = widget.first_child() {
        widget.remove(&child);
    }
}

fn section(text: &str) -> gtk::Label {
    let section = label(text, &["import-section"]);
    section.set_accessible_role(gtk::AccessibleRole::Heading);
    section
}

struct Progress {
    note: Note,
    bar: gtk::ProgressBar,
    folder: gtk::Label,
    count: gtk::Label,
    stop: gtk::Button,
}

struct Dialog {
    core: Rc<Core>,
    window: adw::Dialog,
    nav: adw::NavigationView,
    band: PostBand,
    hooks: Hooks,
    /// Counts what the dialog set out to look at, so a scan that answers
    /// after the person went elsewhere is dropped.
    asked: Cell<u64>,
    source_page: Banded,
    wait: Note,
    note: Note,
    profiles: Flat,
    folders: Flat,
    progress: Progress,
    result: Note,
    unread: Flat,
    /// The source on the folder page, and where it was read from.
    scanned: RefCell<Option<(Arc<Source>, PathBuf)>>,
    choice: RefCell<Choice>,
    /// The folder page's ticks, row for row, and its Import button.
    checks: RefCell<Vec<gtk::CheckButton>>,
    import: RefCell<Option<gtk::Button>>,
    /// Set while the ticks are being redrawn, so that redrawing one is not
    /// taken for a press.
    drawing: Cell<bool>,
    /// The job whose pages are up, and the timer that reads it.
    watched: RefCell<Option<Arc<Job>>>,
    timer: RefCell<Option<glib::SourceId>>,
}

/// Opens Import Mail over `parent`, on the import under way or just ended if
/// there is one.
pub fn present(core: &Rc<Core>, parent: &impl IsA<gtk::Widget>, hooks: Hooks) -> adw::Dialog {
    let this = Dialog::new(core, hooks);
    // The dialog owns the state behind its buttons until it closes.
    let keep = RefCell::new(Some(Rc::clone(&this)));
    this.window.connect_closed(move |_| {
        let this = keep.borrow_mut().take();
        if let Some(this) = this {
            this.stop_watching();
            this.asked.set(this.asked.get() + 1);
            // A result that has been seen is not shown again.
            let seen = this
                .core
                .importing
                .borrow()
                .as_ref()
                .is_some_and(|job| job.is_over());
            if seen {
                this.core.importing.replace(None);
            }
        }
    });
    this.window.present(Some(parent));
    let job = this.core.importing.borrow().clone();
    match job {
        Some(job) => this.watch(job),
        None => this.show_band(),
    }
    this.window.clone()
}

impl Dialog {
    fn new(core: &Rc<Core>, hooks: Hooks) -> Rc<Dialog> {
        let nav = adw::NavigationView::new();
        let (band, stack) = add_account::band_under(&nav);
        let window = adw::Dialog::builder()
            .title(gettext("Import Mail"))
            .content_width(add_account::WIDTH)
            .content_height(add_account::HEIGHT)
            .child(&stack)
            .css_classes(["post-dialog", "import-dialog"])
            .build();
        let wait = note("wait", &gettext("Import Mail"), true);
        let spinner = adw::Spinner::builder()
            .width_request(32)
            .height_request(32)
            .halign(gtk::Align::Center)
            .css_classes(["import-spinner"])
            .build();
        wait.title.set_text(&gettext("Looking for your mail"));
        wait.lede.set_text(&gettext(
            "Counting the messages. A large mailbox takes a minute.",
        ));
        wait.middle.append(&spinner);

        let progress_note = note("progress", &gettext("Import Mail"), true);
        let bar = gtk::ProgressBar::builder()
            .css_classes(["import-progress"])
            .build();
        crate::ui::name(&bar, &gettext("Import"));
        let folder = label("", &["import-count"]);
        folder.set_wrap(false);
        folder.set_ellipsize(gtk::pango::EllipsizeMode::End);
        folder.set_hexpand(true);
        let count = gtk::Label::builder()
            .css_classes(["import-count", "numeric"])
            .build();
        let line = gtk::Box::builder().spacing(12).margin_top(10).build();
        line.append(&folder);
        line.append(&count);
        progress_note.middle.append(&bar);
        progress_note.middle.append(&line);
        let stop = pill(&gettext("Stop Import"), false);
        progress_note.foot.append(&stop);

        let result = note("result", &gettext("Import Mail"), true);

        let this = Rc::new(Dialog {
            core: Rc::clone(core),
            window,
            nav,
            band,
            hooks,
            asked: Cell::new(0),
            source_page: banded("source", &gettext("Import Mail")),
            wait,
            note: note("note", &gettext("Import Mail"), false),
            profiles: flat("profiles", &gettext("Import from Thunderbird")),
            folders: flat("folders", &gettext("Import Mail")),
            progress: Progress {
                note: progress_note,
                bar,
                folder,
                count,
                stop,
            },
            result,
            unread: flat("unread", &gettext("Could not be read")),
            scanned: RefCell::new(None),
            choice: RefCell::default(),
            checks: RefCell::default(),
            import: RefCell::default(),
            drawing: Cell::new(false),
            watched: RefCell::new(None),
            timer: RefCell::new(None),
        });
        this.fill_source();
        // Every page is added once, the root first, so a page popped off
        // the stack stays in the dialog: a page left without a parent while
        // a screen reader still holds its rows makes GTK abort.
        for page in [
            &this.source_page.page,
            &this.wait.banded.page,
            &this.note.banded.page,
            &this.profiles.page,
            &this.folders.page,
            &this.progress.note.banded.page,
            &this.result.banded.page,
            &this.unread.page,
        ] {
            this.nav.add(page);
        }
        let weak = Rc::downgrade(&this);
        this.nav.connect_visible_page_notify(move |_| {
            if let Some(this) = weak.upgrade() {
                // Leaving the waiting page drops the answer it waits for.
                if this.showing() != "wait" && this.showing() != "note" {
                    this.asked.set(this.asked.get() + 1);
                }
                this.show_band();
            }
        });
        let weak = Rc::downgrade(&this);
        this.progress.stop.connect_clicked(move |button| {
            let Some(this) = weak.upgrade() else { return };
            let job = this.watched.borrow().clone();
            if let Some(job) = job {
                job.stop();
                button.set_sensitive(false);
                button.set_label(&gettext("Stopping…"));
            }
        });
        this
    }

    fn showing(&self) -> glib::GString {
        self.nav
            .visible_page()
            .and_then(|page| page.tag())
            .unwrap_or_default()
    }

    fn show_band(&self) {
        let ended = self
            .watched
            .borrow()
            .as_ref()
            .and_then(|job| job.progress().end);
        let band = match (self.showing().as_str(), ended) {
            ("source", _) => Band::Idle,
            ("result", Some(End::Done)) => Band::Success,
            ("result", Some(End::Full | End::Gone | End::Failed(_))) => Band::Error,
            _ => Band::Stamped,
        };
        self.band.show(band, None, None);
        // The heading under it says where the import stands.
        self.band.describe("Penguin Mail");
    }

    fn press(self: &Rc<Self>, button: &gtk::Button, run: impl Fn(&Rc<Dialog>) + 'static) {
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                run(&this);
            }
        });
    }

    // ---- Where the mail is ------------------------------------------------

    fn fill_source(self: &Rc<Self>) {
        let body = &self.source_page.body;
        body.add_css_class("centered");
        let title = heading(&gettext("Import mail"));
        title.set_xalign(0.5);
        let lede = label(
            &gettext(
                "Bring your old mail to Penguin Mail. We only copy it, so nothing \
                 changes in the other app.",
            ),
            &["post-lede"],
        );
        lede.set_xalign(0.5);
        lede.set_justify(gtk::Justification::Center);
        body.append(&title);
        body.append(&lede);
        let list = boxed_list();
        list.add_css_class("import-sources");
        let found = !choice::profiles(&glib::home_dir()).is_empty();
        let letter = |letter: &str, tint: &str| -> gtk::Widget {
            gtk::Label::builder()
                .label(letter)
                .valign(gtk::Align::Center)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .css_classes(["post-mark", "mark-38", tint])
                .build()
                .upcast()
        };
        let files = gtk::Image::builder()
            .icon_name("text-x-generic-symbolic")
            .valign(gtk::Align::Center)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .css_classes(["post-mark", "mark-38", "tint-5e544c"])
            .build();
        let rows: [(gtk::Widget, String, String, Press); 3] = [
            (
                letter("T", "tint-1c62a8"),
                "Thunderbird".to_string(),
                match found {
                    true => gettext("Found on this computer"),
                    false => gettext("Choose its folder"),
                },
                Box::new(Dialog::thunderbird),
            ),
            (
                letter("A", "tint-8d3f71"),
                "Apple Mail".to_string(),
                gettext("From a mailbox you exported on your Mac"),
                Box::new(|this| this.choose(Origin::AppleMail, true)),
            ),
            (
                files.upcast(),
                gettext("Mail files"),
                gettext("A file or a folder of saved messages"),
                Box::new(Dialog::ask_files),
            ),
        ];
        for (mark, title, subtitle, run) in rows {
            let row = adw::ActionRow::builder()
                .title(title)
                .subtitle(subtitle)
                .activatable(true)
                .build();
            row.add_prefix(&mark);
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let weak = Rc::downgrade(self);
            row.connect_activated(move |_| {
                if let Some(this) = weak.upgrade() {
                    run(&this);
                }
            });
            list.append(&row);
        }
        body.append(&list);
    }

    /// Fills the note page and shows it. The first button is the suggested
    /// one and takes the focus.
    fn say(
        self: &Rc<Self>,
        title: &str,
        lede: &str,
        steps: &[String],
        buttons: Vec<(String, Press)>,
    ) {
        self.note.title.set_text(title);
        self.note.lede.set_text(lede);
        clear(&self.note.middle);
        clear(&self.note.foot);
        for (at, step) in steps.iter().enumerate() {
            let line = gtk::Box::builder()
                .spacing(6)
                .css_classes(["import-step"])
                .build();
            let number = gtk::Label::builder()
                .label(format!("{}.", grouped(at as u64 + 1)))
                .valign(gtk::Align::Start)
                .css_classes(["import-step-number"])
                .build();
            let text = label("", &[]);
            text.set_markup(step);
            text.set_hexpand(true);
            line.append(&number);
            line.append(&text);
            self.note.middle.append(&line);
        }
        let mut first = None;
        for (at, (words, run)) in buttons.into_iter().enumerate() {
            let button = pill(&words, at == 0);
            self.press(&button, move |this| run(this));
            self.note.foot.append(&button);
            first.get_or_insert(button);
        }
        if self.showing() == "wait" {
            // The waiting page is not somewhere to go back to.
            self.nav.pop_to_tag("source");
        }
        if self.showing() != "note" {
            self.nav.push_by_tag("note");
        }
        if let Some(first) = first {
            first.grab_focus();
        }
    }

    // ---- Finding the mail -------------------------------------------------

    fn thunderbird(self: &Rc<Self>) {
        let mut profiles = choice::profiles(&glib::home_dir());
        match profiles.len() {
            0 => self.ask_folder(),
            1 => self.look(Origin::Thunderbird, profiles.remove(0).dir),
            _ => self.choose_profile(profiles),
        }
    }

    /// Where Penguin Mail may not look for itself: the steps to the folder.
    fn ask_folder(self: &Rc<Self>) {
        self.say(
            &gettext("Show us the Thunderbird folder"),
            &gettext("Penguin Mail needs your permission to read it."),
            &choice::folder_steps(),
            vec![(
                gettext("Open Folder…"),
                Box::new(|this: &Rc<Dialog>| this.choose(Origin::Thunderbird, true)),
            )],
        );
    }

    fn ask_files(self: &Rc<Self>) {
        self.say(
            &gettext("Choose your mail files"),
            &gettext("A saved message, a mailbox file, or a folder of them."),
            &[],
            vec![
                (
                    gettext("Open Folder…"),
                    Box::new(|this: &Rc<Dialog>| this.choose(Origin::Files, true)),
                ),
                (
                    gettext("Open File…"),
                    Box::new(|this: &Rc<Dialog>| this.choose(Origin::Files, false)),
                ),
            ],
        );
    }

    fn choose_profile(self: &Rc<Self>, profiles: Vec<thunderbird::Profile>) {
        let body = &self.profiles.body;
        clear(body);
        body.append(&heading(&gettext("Choose which mail")));
        body.append(&label(
            &gettext(
                "Thunderbird keeps more than one set of mail here. You can import \
                 the others afterwards.",
            ),
            &["post-lede-small"],
        ));
        let list = boxed_list();
        list.add_css_class("import-list");
        for profile in profiles {
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(&profile.name)
                .subtitle(profile.dir.display().to_string())
                .activatable(true)
                .build();
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let weak = Rc::downgrade(self);
            row.connect_activated(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.look(Origin::Thunderbird, profile.dir.clone());
                }
            });
            list.append(&row);
        }
        body.append(&list);
        if self.showing() == "wait" {
            self.nav.pop_to_tag("source");
        }
        self.nav.push_by_tag("profiles");
    }

    /// The system's chooser, for a folder or one file.
    fn choose(self: &Rc<Self>, origin: Origin, folder: bool) {
        let chooser = gtk::FileDialog::builder().modal(true).build();
        let parent = self.window.root().and_downcast::<gtk::Window>();
        let weak = Rc::downgrade(self);
        let answered = move |picked: Result<gio::File, glib::Error>| {
            let Some(this) = weak.upgrade() else { return };
            // An error here is the person closing the chooser.
            if let Some(path) = picked.ok().and_then(|file| file.path()) {
                this.look(origin, path);
            }
        };
        match folder {
            true => chooser.select_folder(parent.as_ref(), gio::Cancellable::NONE, answered),
            false => chooser.open(parent.as_ref(), gio::Cancellable::NONE, answered),
        }
    }

    /// Reads `path` off the interface thread and shows what it holds.
    fn look(self: &Rc<Self>, origin: Origin, path: PathBuf) {
        if self.showing() == "note" {
            self.nav.pop_to_tag("source");
        }
        self.nav.push_by_tag("wait");
        self.asked.set(self.asked.get() + 1);
        let ticket = self.asked.get();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let at = path.clone();
            // shortcut: a scan the person left runs to its end unheard;
            // give it a stop flag if a huge mailbox makes that felt.
            let found = gio::spawn_blocking(move || choice::look(&at)).await;
            let Some(this) = weak.upgrade() else { return };
            if this.asked.get() != ticket {
                return;
            }
            let again = move |path: PathBuf| -> Press {
                Box::new(move |this| this.look(origin, path.clone()))
            };
            let other: (String, Press) = (
                gettext("Choose Another App"),
                Box::new(|this: &Rc<Dialog>| {
                    this.nav.pop_to_tag("source");
                }),
            );
            match found {
                Ok(Ok(Found::Mail(source, from))) => this.show_folders(origin, *source, from),
                Ok(Ok(Found::Several(profiles))) => this.choose_profile(profiles),
                Ok(Ok(Found::Open)) => {
                    this.ask_to_close(vec![(gettext("Try Again"), again(path)), other])
                }
                Ok(Ok(Found::Nothing { deleted })) => {
                    let mut body = gettext("We found no mail in what you chose.");
                    if deleted > 0 {
                        body = format!("{body} {}", choice::left_out(deleted));
                    }
                    this.say(&gettext("No mail there"), &body, &[], vec![other]);
                }
                Ok(Err(err)) => this.say(
                    &gettext("That could not be read"),
                    &choice::why(Why::Read(err.kind())),
                    &[],
                    vec![(gettext("Try Again"), again(path)), other],
                ),
                // The scan panicked, which the log records.
                Err(_) => this.say(
                    &gettext("That could not be read"),
                    &choice::why(Why::NotMail),
                    &[],
                    vec![other],
                ),
            }
        });
    }

    fn ask_to_close(self: &Rc<Self>, buttons: Vec<(String, Press)>) {
        self.say(
            &gettext("Close Thunderbird first"),
            &gettext(
                "Thunderbird is open and may still be changing its files. Close it, \
                 then try again.",
            ),
            &[],
            buttons,
        );
    }

    // ---- The folders ------------------------------------------------------

    fn show_folders(self: &Rc<Self>, origin: Origin, source: Source, from: PathBuf) {
        let source = Arc::new(source);
        let choice = Choice::new(&source);
        let title = match origin {
            Origin::Thunderbird => gettext("Import from Thunderbird"),
            Origin::AppleMail => gettext("Import from Apple Mail"),
            Origin::Files => gettext("Import Mail"),
        };
        self.folders.page.set_title(&title);
        let body = &self.folders.body;
        clear(body);
        clear(&self.folders.foot);
        body.append(&heading(&gettext("Choose what to import")));
        body.append(&label(
            &gettext("Folders, dates, and read, replied and starred marks come along."),
            &["post-lede-small"],
        ));
        let import = pill("", true);
        let checks: Vec<gtk::CheckButton> = (0..choice.rows().len())
            .map(|at| {
                let row = &choice.rows()[at];
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                let icon = match origin == Origin::Thunderbird && row.depth == 0 {
                    true => "computer-symbolic",
                    false => "folder-symbolic",
                };
                line.append(
                    &gtk::Image::builder()
                        .icon_name(icon)
                        .css_classes(["dim-label"])
                        .build(),
                );
                let name = gtk::Label::builder()
                    .label(&row.name)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::Middle)
                    .build();
                line.append(&name);
                let count = gtk::Label::builder()
                    .label(grouped(row.count))
                    .css_classes(["import-number", "numeric"])
                    .build();
                line.append(&count);
                let check = gtk::CheckButton::builder()
                    .child(&line)
                    // Deep trees stop moving in before they run out of room.
                    .margin_start(INDENT * row.depth.min(6) as i32)
                    .hexpand(true)
                    .build();
                crate::ui::name(&check, &format!("{}, {}", row.name, grouped(row.count)));
                check
            })
            .collect();
        let mine = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list", "post-list", "import-list", "import-folders"])
            .build();
        for check in checks.iter() {
            mine.append(
                &gtk::ListBoxRow::builder()
                    .child(check)
                    .activatable(false)
                    .focusable(false)
                    .build(),
            );
        }
        self.choice.replace(choice);
        self.scanned.replace(Some((Arc::clone(&source), from)));
        for (at, check) in checks.iter().enumerate() {
            let weak = Rc::downgrade(self);
            check.connect_toggled(move |check| {
                let Some(this) = weak.upgrade() else { return };
                if !this.drawing.get() {
                    this.choice.borrow_mut().set(at, check.is_active());
                    this.draw_ticks();
                }
            });
        }
        let any = !checks.is_empty();
        self.checks.replace(checks);
        self.import.replace(Some(import.clone()));
        self.draw_ticks();
        if any {
            body.append(&section(&match origin {
                Origin::Thunderbird => gettext("Kept only in Thunderbird"),
                _ => gettext("Mail to import"),
            }));
            body.append(&mine);
        }
        if !source.servers.is_empty() {
            body.append(&section(&gettext("Still on a mail server")));
            let servers = boxed_list();
            servers.add_css_class("import-list");
            for server in &source.servers {
                let row = adw::ActionRow::builder()
                    .use_markup(false)
                    .title(&server.address)
                    .subtitle(gettext("Add the account to get all of its mail"))
                    .css_classes(["import-server"])
                    .build();
                let add = gtk::Button::builder()
                    .label(gettext("Add Account"))
                    .valign(gtk::Align::Center)
                    .css_classes(["post-small-pill"])
                    .build();
                let address = server.address.clone();
                self.press(&add, move |this| {
                    (this.hooks.add_account)(address.clone());
                });
                row.add_suffix(&add);
                servers.append(&row);
            }
            body.append(&servers);
        }
        if !source.skipped.is_empty() {
            body.append(&label(
                &gettext("Some folders could not be read. The result lists them."),
                &["post-note"],
            ));
        }
        self.press(&import, move |this| this.start(origin));
        self.folders.foot.append(&import);
        if self.showing() == "wait" {
            self.nav.pop_to_tag("source");
        }
        self.nav.push_by_tag("folders");
        if import.is_sensitive() {
            import.grab_focus();
        }
    }

    fn draw_ticks(&self) {
        let checks = self.checks.borrow().clone();
        let Some(import) = self.import.borrow().clone() else {
            return;
        };
        self.drawing.set(true);
        let (ticks, total, any) = {
            let choice = self.choice.borrow();
            let ticks: Vec<Tick> = (0..checks.len()).map(|at| choice.tick(at)).collect();
            (ticks, choice.total(), !choice.chosen().is_empty())
        };
        for (check, tick) in checks.iter().zip(ticks) {
            check.set_inconsistent(tick == Tick::Mixed);
            check.set_active(tick == Tick::On);
        }
        import.set_label(&choice::import_button(total));
        // Folders that could not be read are still worth a result.
        import.set_sensitive(any);
        self.drawing.set(false);
    }

    /// The Import button. Thunderbird may have been opened since the look.
    fn start(self: &Rc<Self>, origin: Origin) {
        let Some((source, from)) = self.scanned.borrow().clone() else {
            return;
        };
        if origin == Origin::Thunderbird && thunderbird::is_open(&from) {
            return self.ask_to_close(vec![(
                gettext("Try Again"),
                Box::new(move |this: &Rc<Dialog>| this.start(origin)),
            )]);
        }
        let chosen = self.choice.borrow().chosen();
        self.run(Job::new(source, chosen, from));
    }

    fn run(self: &Rc<Self>, job: Arc<Job>) {
        (self.hooks.start)(Arc::clone(&job));
        self.watch(job);
    }

    // ---- The copying and what came of it ----------------------------------

    fn stop_watching(&self) {
        let timer = self.timer.borrow_mut().take();
        if let Some(timer) = timer {
            timer.remove();
        }
    }

    fn watch(self: &Rc<Self>, job: Arc<Job>) {
        self.stop_watching();
        self.watched.replace(Some(Arc::clone(&job)));
        if job.is_over() {
            return self.show_result(&job);
        }
        self.progress.stop.set_sensitive(!job.is_stopping());
        self.progress.stop.set_label(&match job.is_stopping() {
            true => gettext("Stopping…"),
            false => gettext("Stop Import"),
        });
        self.progress
            .note
            .title
            .set_text(&gettext("Importing your mail"));
        self.progress.note.lede.set_text(&gettext(
            "You can close this and keep working. The import goes on.",
        ));
        self.draw_progress(&job);
        self.nav.replace_with_tags(&["progress"]);
        self.show_band();
        self.progress.stop.grab_focus();
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_local(TICK, move || {
            let Some(this) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if !job.is_over() {
                this.draw_progress(&job);
                return glib::ControlFlow::Continue;
            }
            // Returning Break removes the source, so only forget it here.
            this.timer.replace(None);
            this.show_result(&job);
            glib::ControlFlow::Break
        });
        self.timer.replace(Some(timer));
    }

    fn draw_progress(&self, job: &Job) {
        let at = job.progress();
        self.progress.bar.set_fraction(at.fraction());
        self.progress.folder.set_text(&at.folder);
        self.progress.count.set_text(&at.of_total());
    }

    fn show_result(self: &Rc<Self>, job: &Arc<Job>) {
        let at = job.progress();
        let Some(end) = at.end.clone() else { return };
        let (title, lede) = match &end {
            End::Done => (
                gettext("Your mail is here"),
                gettext("You'll find it in the sidebar, under On This Computer."),
            ),
            End::Stopped => (
                gettext("Import stopped"),
                gettext(
                    "What was copied is under On This Computer. Import the rest whenever you like.",
                ),
            ),
            End::Full => (
                gettext("Your disk is full"),
                gettext("Free some space, then try again. What was copied is kept."),
            ),
            End::Gone => (
                gettext("Can't find the mail"),
                gettext("Its folder can no longer be reached. Connect it again, then try again."),
            ),
            End::Failed(reason) => (
                gettext("The import did not finish"),
                fill(
                    &gettext("What was copied is kept. {reason}"),
                    &[("reason", reason)],
                ),
            ),
        };
        self.result.title.set_text(&title);
        self.result.lede.set_text(&lede);
        let middle = &self.result.middle;
        clear(middle);
        clear(&self.result.foot);

        let list = boxed_list();
        list.add_css_class("import-result");
        let line = |icon: &str, words: &str, count: u64| {
            let row = adw::ActionRow::builder().title(words).build();
            row.add_prefix(&gtk::Image::from_icon_name(icon));
            row.add_suffix(
                &gtk::Label::builder()
                    .label(grouped(count))
                    .css_classes(["import-number", "numeric"])
                    .build(),
            );
            list.append(&row);
            row
        };
        line("object-select-symbolic", &gettext("Imported"), at.new);
        if at.already > 0 {
            line(
                "folder-symbolic",
                &gettext("Already here, skipped"),
                at.already,
            );
        }
        if at.unreadable > 0 {
            let row = line(
                "dialog-warning-symbolic",
                &gettext("Could not be read"),
                at.unreadable,
            );
            row.set_activatable(true);
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let weak = Rc::downgrade(self);
            let job = Arc::clone(job);
            row.connect_activated(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.show_unread(&job);
                }
            });
        }
        middle.append(&list);
        if at.deleted > 0 {
            middle.append(&card(
                "user-trash-symbolic",
                &gettext("Deleted messages left out"),
                &choice::left_out(at.deleted),
            ));
        }
        // A source that went away says so already.
        if at.changed && end != End::Gone {
            middle.append(&card(
                "dialog-warning-symbolic",
                &gettext("Some folders changed"),
                &gettext("Mail may be missing. Import again to pick up the rest."),
            ));
        }
        if at.new + at.already > 0 {
            middle.append(&card(
                "computer-symbolic",
                &gettext("Keep a backup"),
                &gettext("This mail is on this computer only, not on a mail server."),
            ));
        }

        let again = match end {
            End::Done if at.changed => Some(gettext("Import Again")),
            End::Done => None,
            End::Stopped => Some(gettext("Import the Rest")),
            _ => Some(gettext("Try Again")),
        };
        let mut first = None;
        if let Some(words) = again {
            let button = pill(&words, true);
            let job = Arc::clone(job);
            self.press(&button, move |this| this.run(job.again()));
            self.result.foot.append(&button);
            first = Some(button);
        }
        if end == End::Gone {
            let button = pill(&gettext("Choose Another App"), false);
            self.press(&button, |this| {
                this.core.importing.replace(None);
                this.watched.replace(None);
                this.nav.replace_with_tags(&["source"]);
            });
            self.result.foot.append(&button);
        }
        if at.new + at.already > 0 {
            let button = pill(&gettext("Show Mail"), first.is_none());
            self.press(&button, |this| {
                this.window.close();
                (this.hooks.show_mail)();
            });
            self.result.foot.append(&button);
            first.get_or_insert(button);
        }
        self.nav.replace_with_tags(&["result"]);
        self.show_band();
        if let Some(first) = first {
            first.grab_focus();
        }
    }

    fn show_unread(self: &Rc<Self>, job: &Job) {
        let body = &self.unread.body;
        clear(body);
        let list = boxed_list();
        list.add_css_class("import-list");
        for line in job.progress().lines {
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(&line.path)
                .subtitle(choice::why(line.why))
                .build();
            row.add_suffix(
                &gtk::Label::builder()
                    .label(grouped(line.count))
                    .css_classes(["import-number", "numeric"])
                    .build(),
            );
            list.append(&row);
        }
        body.append(&list);
        self.nav.push_by_tag("unread");
    }
}

/// A tinted card: an icon, a bold line and a sentence.
fn card(icon: &str, title: &str, body: &str) -> gtk::Box {
    let card = gtk::Box::builder()
        .spacing(10)
        .css_classes(["post-card", "advice", "import-card"])
        .build();
    card.append(
        &gtk::Image::builder()
            .icon_name(icon)
            .valign(gtk::Align::Start)
            .css_classes(["post-card-icon"])
            .build(),
    );
    let words = column();
    words.set_hexpand(true);
    words.append(&label(title, &["post-card-title"]));
    words.append(&label(body, &["import-card-body"]));
    card.append(&words);
    card
}
