//! The Storage page: what takes up space, Clear for what can be
//! downloaded again, and how much mail this computer keeps.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use mailrs_client::format::human_size;
use mailrs_client::preferences::pane::{self, Row};
use mailrs_client::preferences::storage::{self, Report};
use mailrs_domain::translate::gettext;
use mailrs_domain::{Account, Provider};
use mailrs_sync::config::SyncConfig;

use crate::app::App;

/// The bar's and the dots' colours: the accounts in turn, then the
/// downloaded files and everything else.
const ACCOUNTS: [&str; 6] = [
    "#e8660c", "#3584e4", "#2ec27e", "#e5a50a", "#e01b24", "#865e3c",
];
const DOWNLOADS: &str = "#9141ac";
const OTHER: &str = "#8a8a94";

/// A row's size: a spinner until it is read, in the same room.
#[derive(Clone)]
struct Size {
    stack: gtk::Stack,
    label: gtk::Label,
}

impl Size {
    fn new() -> Self {
        let label = gtk::Label::builder()
            .xalign(1.0)
            .css_classes(["numeric", "dim-label"])
            .build();
        let spinner = gtk::Spinner::builder()
            .spinning(true)
            .halign(gtk::Align::End)
            .valign(gtk::Align::Center)
            .build();
        let stack = gtk::Stack::builder().valign(gtk::Align::Center).build();
        stack.add_named(&spinner, Some("wait"));
        stack.add_named(&label, Some("size"));
        Self { stack, label }
    }

    fn set(&self, bytes: u64) {
        self.label
            .set_label(&human_size(i64::try_from(bytes).unwrap_or(i64::MAX)));
        self.stack.set_visible_child_name("size");
    }

    /// A size nobody could read.
    fn unknown(&self) {
        self.label.set_label("\u{2013}");
        self.stack.set_visible_child_name("size");
    }

    fn wait(&self) {
        self.stack.set_visible_child_name("wait");
    }
}

#[derive(Clone)]
struct Usage {
    top: adw::PreferencesRow,
    total: gtk::Label,
    bar: gtk::DrawingArea,
    parts: Rc<RefCell<Vec<(u64, &'static str)>>>,
    accounts: Vec<(String, Size)>,
    downloads: Size,
    downloads_row: adw::ActionRow,
    clear: gtk::Button,
    other: Size,
}

impl Usage {
    fn show(&self, report: &Report, cleared: bool) {
        let total = human_size(i64::try_from(report.total).unwrap_or(i64::MAX));
        self.total.set_label(&total);
        crate::ui::name(&self.top, &format!("{}, {total}", gettext("Space used")));
        let mut parts = Vec::new();
        for (index, (email, size)) in self.accounts.iter().enumerate() {
            let held = report.accounts.iter().find(|held| &held.email == email);
            let bytes = held.map_or(0, |held| held.bytes);
            size.set(bytes);
            parts.push((bytes, ACCOUNTS[index % ACCOUNTS.len()]));
        }
        parts.push((report.downloads, DOWNLOADS));
        parts.push((report.other, OTHER));
        *self.parts.borrow_mut() = parts;
        self.bar.queue_draw();
        self.downloads.set(report.downloads);
        self.other.set(report.other);
        self.clear.set_sensitive(report.downloads > 0);
        if cleared {
            self.downloads_row
                .set_subtitle(&gettext("Cleared. They download again when needed."));
        }
    }

    /// Nothing could be measured. Clear stays usable.
    fn unknown(&self) {
        self.total.set_label("\u{2013}");
        for (_, size) in &self.accounts {
            size.unknown();
        }
        self.downloads.unknown();
        self.other.unknown();
        self.clear.set_sensitive(true);
    }
}

pub(super) fn page(
    app: &Rc<App>,
    pending: &Rc<RefCell<SyncConfig>>,
    narrow: &adw::Breakpoint,
) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .title(gettext("Storage"))
        .name("storage")
        .icon_name("drive-harddisk-symbolic")
        .build();
    let usage = usage_group(&page, &app.mail_accounts());
    keep_group(app, &page, pending, narrow);

    // Measured when the page first comes on screen, not with the dialog.
    let (app_, shown, measured) = (Rc::clone(app), usage.clone(), Cell::new(false));
    page.connect_map(move |_| {
        if !measured.replace(true) {
            let (app, shown) = (Rc::clone(&app_), shown.clone());
            glib::spawn_future_local(async move { measure(&app, &shown, false).await });
        }
    });
    let app = Rc::clone(app);
    let shown = usage.clone();
    usage.clear.connect_clicked(move |button| {
        // A button that greys itself drops the focus, so its row takes it.
        shown.downloads_row.grab_focus();
        button.set_sensitive(false);
        shown.downloads.wait();
        let (app, shown) = (Rc::clone(&app), shown.clone());
        glib::spawn_future_local(async move {
            let cleared = storage::clear(&app.core, previews(&app)).await;
            if let Err(err) = &cleared {
                tracing::warn!(error = %err, "could not clear the downloaded files");
            }
            measure(&app, &shown, cleared.is_ok()).await;
        });
    });
    page
}

async fn measure(app: &Rc<App>, shown: &Usage, cleared: bool) {
    match storage::report(&app.core, previews(app)).await {
        Ok(report) => shown.show(&report, cleared),
        Err(err) => {
            tracing::warn!(error = %err, "could not measure the space used");
            shown.unknown();
        }
    }
}

/// Where the preview's scratch copies go.
fn previews(app: &Rc<App>) -> std::path::PathBuf {
    match app.core.demo_folder() {
        Some(folder) => folder.join("previews"),
        None => crate::ui::window::previews_folder(),
    }
}

fn usage_group(page: &adw::PreferencesPage, accounts: &[Account]) -> Usage {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Space used"))
        .build();

    let total = gtk::Label::builder()
        .xalign(0.0)
        .hexpand(true)
        .label(" ")
        .css_classes(["storage-total", "numeric"])
        .build();
    let here = gtk::Label::builder()
        .label(gettext("on this computer"))
        .css_classes(["dim-label"])
        .valign(gtk::Align::Baseline)
        .build();
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    total.set_valign(gtk::Align::Baseline);
    line.append(&total);
    line.append(&here);
    let parts: Rc<RefCell<Vec<(u64, &'static str)>>> = Rc::default();
    let bar = gtk::DrawingArea::builder()
        .content_height(10)
        .hexpand(true)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let drawn = Rc::clone(&parts);
    bar.set_draw_func(move |_, cairo, width, height| {
        draw_bar(cairo, &drawn.borrow(), f64::from(width), f64::from(height));
    });
    let head = gtk::Box::new(gtk::Orientation::Vertical, 10);
    head.add_css_class("storage-head");
    head.append(&line);
    head.append(&bar);
    let top = adw::PreferencesRow::builder()
        .activatable(false)
        .focusable(false)
        .child(&head)
        .build();
    // A row with no title reaches a screen reader with no name.
    crate::ui::name(&top, &gettext("Space used"));
    group.add(&top);

    let mut rows = Vec::new();
    for (index, account) in accounts.iter().enumerate() {
        let row = adw::ActionRow::builder()
            .use_markup(false)
            .title(&account.email)
            .build();
        match account.provider {
            Provider::Pop3 => {
                row.set_subtitle(&gettext("POP3. This computer has the only copy."));
            }
            Provider::Local => row.set_subtitle(&gettext("This computer has the only copy.")),
            _ => {}
        }
        row.add_prefix(&dot(ACCOUNTS[index % ACCOUNTS.len()]));
        let size = Size::new();
        row.add_suffix(&size.stack);
        group.add(&row);
        rows.push((account.email.clone(), size));
    }

    let downloads_row = adw::ActionRow::builder()
        .title(gettext("Downloaded files"))
        .subtitle(gettext("Sender logos, contact photos and previews"))
        .build();
    downloads_row.add_prefix(&dot(DOWNLOADS));
    let downloads = Size::new();
    let clear = gtk::Button::builder()
        // A child label, so the name below is the one a screen reader gets.
        .child(&gtk::Label::new(Some(&gettext("Clear"))))
        .valign(gtk::Align::Center)
        .sensitive(false)
        .build();
    clear.add_css_class("text-button");
    crate::ui::name(&clear, &gettext("Clear downloaded files"));
    downloads_row.add_suffix(&downloads.stack);
    downloads_row.add_suffix(&clear);
    group.add(&downloads_row);

    let other_row = adw::ActionRow::builder()
        .title(gettext("Everything else"))
        .subtitle(gettext(
            "Message lists, contacts, calendars and safety copies",
        ))
        .build();
    other_row.add_prefix(&dot(OTHER));
    let other = Size::new();
    other_row.add_suffix(&other.stack);
    group.add(&other_row);
    page.add(&group);

    Usage {
        top,
        total,
        bar,
        parts,
        accounts: rows,
        downloads,
        downloads_row,
        clear,
        other,
    }
}

fn keep_group(
    app: &Rc<App>,
    page: &adw::PreferencesPage,
    pending: &Rc<RefCell<SyncConfig>>,
    narrow: &adw::Breakpoint,
) {
    let groups = pane::storage(&pending.borrow());
    let saved = app.core.sync_config();
    // The lines under the rows go on a phone, where the values need the room.
    let narrowed = Rc::new(Cell::new(false));
    for shown in groups {
        let group = adw::PreferencesGroup::new();
        if let Some(title) = &shown.title {
            group.set_title(title);
        }
        for row in &shown.rows {
            let Row::Choice {
                key,
                title,
                line,
                labels,
                selected,
                ..
            } = row
            else {
                continue;
            };
            let combo = choice(
                key,
                title,
                line.as_deref(),
                labels,
                *selected,
                pending,
                &saved,
            );
            group.add(&combo.row);
            let (row, note) = (combo.row.clone(), Rc::clone(&combo.note));
            let is_narrow = Rc::clone(&narrowed);
            narrow.connect_apply(move |_| {
                is_narrow.set(true);
                row.set_subtitle("");
            });
            let (row, is_narrow) = (combo.row.clone(), Rc::clone(&narrowed));
            narrow.connect_unapply(move |_| {
                is_narrow.set(false);
                row.set_subtitle(&note.borrow());
            });
            let narrowed = Rc::clone(&narrowed);
            // The window's line follows the choice, at a width that shows it.
            if key == "window" {
                let note = Rc::clone(&combo.note);
                let days: Vec<i64> = mailrs_client::settings::window_choices()
                    .iter()
                    .map(|(days, _)| *days)
                    .collect();
                combo.row.connect_selected_notify(move |row| {
                    if let Some(days) = days.get(row.selected() as usize) {
                        let line = mailrs_client::settings::window_note(*days);
                        if !narrowed.get() {
                            row.set_subtitle(&line);
                        }
                        note.replace(line);
                    }
                });
            }
        }
        if let Some(hint) = &shown.description {
            group.add(
                &gtk::Label::builder()
                    .label(hint)
                    .wrap(true)
                    .xalign(0.0)
                    .margin_top(12)
                    .css_classes(["dim-label", "caption"])
                    .build(),
            );
        }
        page.add(&group);
    }
}

struct Combo {
    row: adw::ComboRow,
    /// The line under the row, kept while a narrow window hides it.
    note: Rc<RefCell<String>>,
}

fn choice(
    key: &str,
    title: &str,
    line: Option<&str>,
    labels: &[String],
    selected: usize,
    pending: &Rc<RefCell<SyncConfig>>,
    saved: &SyncConfig,
) -> Combo {
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(&labels))
        .selected(u32::try_from(selected).unwrap_or(0))
        .build();
    if let Some(line) = line {
        row.set_subtitle(line);
        row.add_css_class("preference-explanation");
        row.set_tooltip_text(Some(line));
    }
    let key = key.to_string();
    let pending = Rc::clone(pending);
    let kept = saved
        .window_days
        .unwrap_or(mailrs_sync::DEFAULT_WINDOW_DAYS);
    // The choice in force in this dialog, and whether the row is being put
    // back to it.
    let chosen = Rc::new(Cell::new(row.selected()));
    let putting_back = Rc::new(Cell::new(false));
    row.connect_selected_notify(move |row| {
        if putting_back.get() {
            return;
        }
        let index = row.selected();
        let Some(next) = pane::set_sync(&pending.borrow(), &key, index as usize) else {
            return;
        };
        let question = (key == "window")
            .then(|| {
                let now = pending
                    .borrow()
                    .window_days
                    .unwrap_or(mailrs_sync::DEFAULT_WINDOW_DAYS);
                let days = next.window_days?;
                // Ask only for less than both what is saved and what was
                // agreed to in this dialog.
                storage::shorter(now, days).and(storage::shorter(kept, days))
            })
            .flatten();
        let Some(question) = question else {
            pending.replace(next);
            chosen.set(index);
            return;
        };
        let ask = adw::AlertDialog::builder()
            .heading(&question.title)
            .body(&question.body)
            .default_response("cancel")
            .close_response("cancel")
            .build();
        ask.add_response("cancel", &gettext("Cancel"));
        ask.add_response("keep", &question.confirm);
        ask.set_response_appearance("keep", adw::ResponseAppearance::Suggested);
        let (pending, chosen, putting_back, key, row_) = (
            Rc::clone(&pending),
            Rc::clone(&chosen),
            Rc::clone(&putting_back),
            key.clone(),
            row.clone(),
        );
        ask.connect_response(None, move |_, response| {
            // Only the answer takes mail away: a dialog that closes any
            // other way leaves the row where it was.
            if response == "keep" {
                let next = pane::set_sync(&pending.borrow(), &key, index as usize);
                if let Some(next) = next {
                    pending.replace(next);
                    chosen.set(index);
                }
            } else {
                putting_back.set(true);
                row_.set_selected(chosen.get());
                putting_back.set(false);
            }
        });
        // The dialog hands the focus back to whatever had it last, which
        // is not the row once its list has closed. The row takes it after.
        let row_ = row.clone();
        ask.connect_closed(move |_| {
            let row = row_.clone();
            glib::idle_add_local_once(move || {
                row.grab_focus();
            });
        });
        ask.present(Some(row));
    });
    let note = Rc::new(RefCell::new(line.unwrap_or_default().to_string()));
    Combo { row, note }
}

fn dot(colour: &'static str) -> gtk::DrawingArea {
    let dot = gtk::DrawingArea::builder()
        .content_width(10)
        .content_height(10)
        .valign(gtk::Align::Center)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    dot.set_draw_func(move |_, cairo, width, height| {
        let (width, height) = (f64::from(width), f64::from(height));
        set_colour(cairo, colour);
        cairo.arc(
            width / 2.0,
            height / 2.0,
            width.min(height) / 2.0,
            0.0,
            std::f64::consts::TAU,
        );
        let _ = cairo.fill();
    });
    dot
}

fn set_colour(cairo: &gtk::cairo::Context, hex: &str) {
    let colour = gtk::gdk::RGBA::parse(hex).unwrap_or(gtk::gdk::RGBA::BLACK);
    cairo.set_source_rgb(
        f64::from(colour.red()),
        f64::from(colour.green()),
        f64::from(colour.blue()),
    );
}

/// A pill cut into parts in proportion, two pixels apart.
fn draw_bar(cairo: &gtk::cairo::Context, parts: &[(u64, &str)], width: f64, height: f64) {
    let radius = height / 2.0;
    cairo.new_sub_path();
    let quarter = std::f64::consts::FRAC_PI_2;
    cairo.arc(width - radius, radius, radius, -quarter, quarter);
    cairo.arc(radius, radius, radius, quarter, 3.0 * quarter);
    cairo.close_path();
    cairo.clip();
    let shown: Vec<&(u64, &str)> = parts.iter().filter(|(bytes, _)| *bytes > 0).collect();
    let total: u64 = shown.iter().map(|(bytes, _)| bytes).sum();
    if total == 0 {
        set_colour(cairo, OTHER);
        cairo.set_source_rgba(0.5, 0.5, 0.5, 0.25);
        let _ = cairo.paint();
        return;
    }
    let room = width - 2.0 * (shown.len() - 1) as f64;
    // A small share keeps a width a person can see, taken from the widest.
    let mut widths: Vec<f64> = shown
        .iter()
        .map(|(bytes, _)| (room * (*bytes as f64 / total as f64)).max(6.0))
        .collect();
    let over = widths.iter().sum::<f64>() - room;
    if let Some(widest) = widths.iter_mut().max_by(|a, b| a.total_cmp(b)) {
        *widest -= over;
    }
    let mut x = 0.0;
    for ((_, colour), part) in shown.into_iter().zip(widths) {
        set_colour(cairo, colour);
        cairo.rectangle(x, 0.0, part, height);
        let _ = cairo.fill();
        x += part + 2.0;
    }
}

/// Cancel on the question leaves the row and the settings as they were.
/// Run from the one thread the GTK checks share.
#[cfg(test)]
pub(crate) fn check_cancel_puts_the_row_back() {
    let pending = Rc::new(RefCell::new(SyncConfig::default()));
    let keep = pane::storage(&pending.borrow());
    let Some(Row::Choice {
        key,
        title,
        labels,
        selected,
        ..
    }) = keep[0].rows.first()
    else {
        panic!("the keep time comes first");
    };
    let combo = choice(
        key,
        title,
        None,
        labels,
        *selected,
        &pending,
        &SyncConfig::default(),
    );
    let list = gtk::ListBox::new();
    list.append(&combo.row);
    let window = adw::Window::builder().content(&list).build();
    window.present();

    combo.row.set_selected(0);
    let asked = window
        .visible_dialog()
        .and_downcast::<adw::AlertDialog>()
        .expect("a shorter time asks");
    asked.emit_by_name::<()>("response", &[&"cancel"]);

    assert_eq!(combo.row.selected(), u32::try_from(*selected).unwrap());
    assert_eq!(*pending.borrow(), SyncConfig::default());
    window.destroy();
}
