//! The theme gallery and the Customize editor, in one dialog over
//! Preferences. A card is a small drawing of the window in that theme;
//! pointing at one previews it, choosing one applies it at once.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use mailrs_client::settings::Change;
use mailrs_domain::translate::{fill, gettext};

use super::color_picker::ColorPicker;
use super::themes;
use crate::app::App;
use crate::theme::color::channels;
use crate::theme::{self, Colors, Pair, Resolved, Theme};

const TAGS: [&str; 10] = [
    "All",
    "Popular",
    "Pastel",
    "Warm",
    "Cool",
    "Vivid",
    "Minimal",
    "Retro",
    "Nature",
    "HighContrast",
];

/// A tag as a person reads it. Theme files name tags in English.
fn tag_label(tag: &str) -> String {
    match tag {
        "All" => gettext("All"),
        "Popular" => gettext("Popular"),
        "Pastel" => gettext("Pastel"),
        "Warm" => gettext("Warm"),
        "Cool" => gettext("Cool"),
        "Vivid" => gettext("Vivid"),
        "Minimal" => gettext("Minimal"),
        "Retro" => gettext("Retro"),
        "Nature" => gettext("Nature"),
        "HighContrast" => gettext("High contrast"),
        other => other.to_string(),
    }
}

fn pair_label(pair: Pair) -> String {
    match pair {
        Pair::Page => gettext("Text on the page"),
        Pair::Secondary => gettext("Secondary text"),
        Pair::Links => gettext("Links and accent text"),
        Pair::Buttons => gettext("Text on buttons"),
        Pair::Window => gettext("Text on the window"),
        Pair::Sidebar => gettext("Text on the sidebar"),
        Pair::Cards => gettext("Text on cards"),
    }
}

fn paint(cr: &gtk::cairo::Context, hex: &str, alpha: f64) {
    let [r, g, b] = channels(hex);
    cr.set_source_rgba(r / 255.0, g / 255.0, b / 255.0, alpha);
}

fn rounded(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let pi = std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -pi / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, pi / 2.0);
    cr.arc(x + r, y + h - r, r, pi / 2.0, pi);
    cr.arc(x + r, y + r, r, pi, 1.5 * pi);
    cr.close_path();
}

/// The window in a theme, drawn on a 150 by 86 grid and scaled to `width`.
fn draw_mini(cr: &gtk::cairo::Context, width: f64, r: &Resolved) {
    let c = &r.colors;
    cr.scale(width / 150.0, width / 150.0);
    let bar = |x: f64, y: f64, w: f64, h: f64, hex: &str, alpha: f64| {
        paint(cr, hex, alpha);
        rounded(cr, x, y, w, h, h / 2.0);
        let _ = cr.fill();
    };
    paint(cr, &c.window_bg, 1.0);
    cr.rectangle(0.0, 0.0, 150.0, 86.0);
    let _ = cr.fill();
    paint(cr, &c.sidebar_bg, 1.0);
    cr.rectangle(0.0, 0.0, 38.0, 86.0);
    let _ = cr.fill();
    paint(cr, &c.accent_color, 0.3);
    rounded(cr, 5.0, 12.0, 28.0, 7.0, 3.0);
    let _ = cr.fill();
    for (y, w) in [(24.0, 22.0), (32.0, 25.0), (40.0, 18.0)] {
        bar(5.0, y, w, 4.0, &r.fg, 0.55);
    }
    paint(cr, &c.view_bg, 1.0);
    cr.rectangle(38.0, 0.0, 112.0, 86.0);
    let _ = cr.fill();
    for (i, y) in [10.0, 29.0, 48.0, 67.0].into_iter().enumerate() {
        if i < 2 {
            paint(cr, &c.accent_color, 1.0);
            cr.arc(44.0, y + 4.0, 2.0, 0.0, 2.0 * std::f64::consts::PI);
            let _ = cr.fill();
        }
        bar(
            49.0,
            y,
            if i % 2 == 1 { 30.0 } else { 34.0 },
            4.0,
            &r.fg,
            if i < 2 { 0.9 } else { 0.5 },
        );
        bar(49.0, y + 7.0, 26.0, 3.0, &r.dim, 0.8);
    }
    bar(95.0, 11.0, 40.0, 6.0, &r.fg, 1.0);
    bar(95.0, 24.0, 46.0, 3.0, &r.dim, 1.0);
    bar(95.0, 31.0, 40.0, 3.0, &r.dim, 1.0);
    bar(95.0, 38.0, 28.0, 3.0, &r.link, 1.0);
    paint(cr, &r.fill, 1.0);
    rounded(cr, 95.0, 66.0, 26.0, 11.0, 4.0);
    let _ = cr.fill();
    bar(100.0, 70.0, 16.0, 3.0, &r.on, 1.0);
}

fn mini(r: Resolved, width: i32) -> gtk::DrawingArea {
    let height = width * 86 / 150;
    let area = gtk::DrawingArea::builder()
        .content_width(width)
        .content_height(height)
        .build();
    area.add_css_class("theme-mini");
    area.set_overflow(gtk::Overflow::Hidden);
    area.set_draw_func(move |_, cr, w, _| draw_mini(cr, f64::from(w), &r));
    area
}

/// The editor draws a theme that changes as colours are picked.
fn live_mini(colors: &Rc<RefCell<Colors>>, width: i32) -> gtk::DrawingArea {
    let height = width * 86 / 150;
    let area = gtk::DrawingArea::builder()
        .content_width(width)
        .content_height(height)
        .halign(gtk::Align::Center)
        .build();
    area.add_css_class("theme-mini");
    area.set_overflow(gtk::Overflow::Hidden);
    let colors = Rc::clone(colors);
    area.set_draw_func(move |_, cr, w, _| {
        draw_mini(cr, f64::from(w), &theme::resolve(&colors.borrow()))
    });
    area
}

struct Gallery {
    /// Below 600 px the editor's two columns stack.
    narrow: adw::Breakpoint,
    app: Rc<App>,
    dark: bool,
    dialog: adw::Dialog,
    nav: adw::NavigationView,
    toasts: adw::ToastOverlay,
    row: adw::ActionRow,
    selected: RefCell<String>,
    themes: RefCell<Vec<Theme>>,
    cards: RefCell<Vec<gtk::Button>>,
    flow: gtk::FlowBox,
    count: gtk::Label,
    skipped: gtk::Label,
    query: RefCell<String>,
    tag: RefCell<&'static str>,
}

/// Opens the gallery for the light or dark theme. `row` shows the name of
/// whatever is chosen.
pub fn open(app: &Rc<App>, dark: bool, row: &adw::ActionRow) {
    let settings = app.settings();
    let selected = if dark {
        settings.themes.dark
    } else {
        settings.themes.light
    };
    let dialog = adw::Dialog::builder()
        .title(if dark {
            gettext("Dark Theme")
        } else {
            gettext("Light Theme")
        })
        .content_width(820)
        .content_height(680)
        .build();
    let nav = adw::NavigationView::new();
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&nav));
    dialog.set_child(Some(&toasts));
    let flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(5)
        .row_spacing(12)
        .column_spacing(12)
        .margin_start(18)
        .margin_end(18)
        .margin_bottom(18)
        .build();
    let narrow = adw::Breakpoint::new(
        adw::BreakpointCondition::parse("max-width: 600sp").expect("valid breakpoint"),
    );
    dialog.add_breakpoint(narrow.clone());
    let gallery = Rc::new(Gallery {
        narrow,
        app: Rc::clone(app),
        dark,
        dialog: dialog.clone(),
        nav: nav.clone(),
        toasts,
        row: row.clone(),
        selected: RefCell::new(selected),
        themes: RefCell::new(Vec::new()),
        cards: RefCell::new(Vec::new()),
        flow,
        count: gtk::Label::builder()
            .xalign(0.0)
            .css_classes(["dim-label", "caption"])
            .build(),
        skipped: gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .visible(false)
            .css_classes(["dim-label", "caption"])
            .build(),
        query: RefCell::new(String::new()),
        tag: RefCell::new("All"),
    });
    nav.add(&gallery.page());
    // Whatever a hover or an unsaved edit showed goes back when the dialog does.
    // Every handler holds the gallery weakly, so the dialog keeps it alive
    // until it closes.
    let keep = RefCell::new(Some(Rc::clone(&gallery)));
    dialog.connect_closed(move |_| {
        keep.borrow_mut().take();
        themes::restore();
    });
    gallery.fill();
    dialog.present(Some(row));
}

impl Gallery {
    fn page(self: &Rc<Self>) -> adw::NavigationPage {
        let header = adw::HeaderBar::new();
        let import = gtk::Button::builder()
            .label(gettext("Import"))
            .tooltip_text(gettext("Import a theme from a file"))
            .build();
        let this = Rc::downgrade(self);
        import.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.import();
            }
        });
        header.pack_start(&import);
        let customize = gtk::Button::builder()
            .label(gettext("Customize"))
            .tooltip_text(gettext("Change the colors of the chosen theme"))
            .build();
        let this = Rc::downgrade(self);
        customize.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.customize();
            }
        });
        header.pack_end(&customize);
        let search = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Search themes"))
            .hexpand(true)
            .margin_start(18)
            .margin_end(18)
            .build();
        super::name(&search, &gettext("Search themes"));
        let this = Rc::downgrade(self);
        search.connect_search_changed(move |s| {
            let Some(this) = this.upgrade() else { return };
            *this.query.borrow_mut() = s.text().to_lowercase();
            this.flow.invalidate_filter();
            this.update_count();
        });
        let chips = gtk::Box::builder().spacing(6).build();
        let mut first: Option<gtk::ToggleButton> = None;
        for tag in TAGS {
            let chip = gtk::ToggleButton::builder()
                .label(tag_label(tag))
                .active(tag == "All")
                .css_classes(["theme-chip"])
                .build();
            if let Some(first) = &first {
                chip.set_group(Some(first));
            } else {
                first = Some(chip.clone());
            }
            let this = Rc::downgrade(self);
            chip.connect_toggled(move |chip| {
                let Some(this) = this.upgrade() else { return };
                if chip.is_active() {
                    *this.tag.borrow_mut() = tag;
                    this.flow.invalidate_filter();
                    this.update_count();
                }
            });
            chips.append(&chip);
        }
        let this = Rc::downgrade(self);
        self.flow.set_filter_func(move |child| {
            this.upgrade()
                .is_some_and(|this| this.shows(child.index() as usize))
        });
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .build();
        // One row of chips that scrolls sideways, so no tag is left alone on a second line.
        let chip_row = gtk::ScrolledWindow::builder()
            .child(&chips)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .propagate_natural_height(true)
            .margin_start(18)
            .margin_end(18)
            .build();
        body.append(&search);
        body.append(&chip_row);
        for label in [&self.count, &self.skipped] {
            label.set_margin_start(18);
            label.set_margin_end(18);
            body.append(label);
        }
        body.append(&self.flow);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&body)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&scroll));
        adw::NavigationPage::builder()
            .title(self.dialog.title())
            .child(&toolbar)
            .tag("gallery")
            .build()
    }

    fn shows(&self, index: usize) -> bool {
        let themes = self.themes.borrow();
        let Some(theme) = themes.get(index) else {
            return false;
        };
        let tag = *self.tag.borrow();
        let query = self.query.borrow();
        (tag == "All" || theme.tags.iter().any(|t| t == tag))
            && (query.is_empty() || theme.name.to_lowercase().contains(query.as_str()))
    }

    fn update_count(&self) {
        let total = self.themes.borrow().len();
        let shown = (0..total).filter(|&i| self.shows(i)).count();
        self.count.set_label(&fill(
            &gettext("{shown} of {total}"),
            &[("shown", &shown.to_string()), ("total", &total.to_string())],
        ));
    }

    /// Lists the themes for this mode again, from the files on disk.
    fn fill(self: &Rc<Self>) {
        while let Some(child) = self.flow.first_child() {
            self.flow.remove(&child);
        }
        self.cards.borrow_mut().clear();
        let library = theme::library(&theme::user_dir());
        let themes: Vec<Theme> = library
            .themes
            .into_iter()
            .filter(|t| t.dark == self.dark)
            .collect();
        if library.notes.is_empty() {
            self.skipped.set_visible(false);
        } else {
            self.skipped.set_label(&fill(
                &gettext("Skipped theme files: {files}"),
                &[("files", &library.notes.join("; "))],
            ));
            self.skipped.set_visible(true);
        }
        for theme in &themes {
            let card = self.card(theme);
            self.cards.borrow_mut().push(card.clone());
            let wrapped = gtk::Overlay::new();
            wrapped.set_child(Some(&card));
            if theme.user {
                wrapped.add_overlay(&self.delete_button(theme));
            }
            let child = gtk::FlowBoxChild::builder()
                .child(&wrapped)
                .focusable(false)
                .build();
            self.flow.append(&child);
        }
        *self.themes.borrow_mut() = themes;
        self.flow.invalidate_filter();
        self.update_count();
        self.mark_selected();
        let selected = self.selected.borrow().clone();
        let at = self.themes.borrow().iter().position(|t| t.id == selected);
        if let Some(card) = at.and_then(|i| self.cards.borrow().get(i).cloned()) {
            glib::idle_add_local_once(move || {
                card.grab_focus();
            });
        }
    }

    /// The trash button on a card that is a file of the person's own.
    fn delete_button(self: &Rc<Self>, theme: &Theme) -> gtk::Button {
        let button = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text(gettext("Delete this theme"))
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .margin_top(14)
            .margin_end(14)
            .css_classes(["circular", "osd"])
            .build();
        super::name(&button, &gettext("Delete this theme"));
        let (this, theme) = (Rc::downgrade(self), theme.clone());
        button.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.delete(&theme);
            }
        });
        button
    }

    /// Removes a theme file and offers to put it back for a while.
    fn delete(self: &Rc<Self>, theme: &Theme) {
        let dir = theme::user_dir();
        let text = match theme::remove(&dir, &theme.id) {
            Ok(text) => text,
            Err(err) => {
                self.toast(&fill(
                    &gettext("Could not delete the theme: {reason}"),
                    &[("reason", &err.to_string())],
                ));
                return;
            }
        };
        let was_chosen = *self.selected.borrow() == theme.id;
        if was_chosen {
            self.choose(if self.dark {
                theme::DEFAULT_DARK
            } else {
                theme::DEFAULT_LIGHT
            });
        }
        self.fill();
        let toast = crate::ui::toast(&fill(
            &gettext("Deleted {name}"),
            &[("name", &theme.name)],
        ));
        toast.set_button_label(Some(&gettext("Undo")));
        let (this, id) = (Rc::downgrade(self), theme.id.clone());
        toast.connect_button_clicked(move |_| {
            let Some(this) = this.upgrade() else { return };
            match theme::restore(&dir, &id, &text) {
                Ok(()) => {
                    this.fill();
                    if was_chosen {
                        this.choose(&id);
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    this.toast(&gettext(
                        "A theme with that file name was saved since, so it was not brought back",
                    ))
                }
                Err(err) => this.toast(&fill(
                    &gettext("Could not bring the theme back: {reason}"),
                    &[("reason", &err.to_string())],
                )),
            }
        });
        self.toasts.add_toast(toast);
    }

    fn card(self: &Rc<Self>, theme: &Theme) -> gtk::Button {
        let resolved = theme::resolve(&theme.colors);
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .build();
        let picture = mini(resolved.clone(), 150);
        picture.set_hexpand(true);
        body.append(&picture);
        let title = gtk::Box::builder().spacing(6).build();
        let name = gtk::Label::builder()
            .label(&theme.name)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["theme-name"])
            .build();
        title.append(&name);
        for hex in [
            &theme.colors.accent_color,
            &resolved.fg,
            &theme.colors.sidebar_bg,
        ] {
            let dot = gtk::DrawingArea::builder()
                .content_width(10)
                .content_height(10)
                .valign(gtk::Align::Center)
                .build();
            let hex = hex.clone();
            dot.set_draw_func(move |_, cr, w, h| {
                paint(cr, &hex, 1.0);
                cr.arc(
                    f64::from(w) / 2.0,
                    f64::from(h) / 2.0,
                    f64::from(w) / 2.0,
                    0.0,
                    2.0 * std::f64::consts::PI,
                );
                let _ = cr.fill();
            });
            dot.add_css_class("theme-dot");
            title.append(&dot);
        }
        body.append(&title);
        let meta = gtk::Box::builder().spacing(6).build();
        let mark = if resolved.adjusted {
            let label = gtk::Label::builder()
                .label(gettext("Adjusted"))
                .css_classes(["theme-mark", "adjusted"])
                .build();
            label.set_tooltip_text(Some(&gettext(
                "Penguin Mail changed a color so the text stays easy to read",
            )));
            label
        } else {
            let label = gtk::Label::builder()
                .label("AA")
                .css_classes(["theme-mark", "aa"])
                .build();
            label.set_tooltip_text(Some(&gettext("Every text color reads clearly")));
            label
        };
        meta.append(&mark);
        let tags: Vec<String> = theme.tags.iter().map(|t| tag_label(t)).collect();
        meta.append(
            &gtk::Label::builder()
                .label(tags.join(" · "))
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes(["dim-label", "caption"])
                .build(),
        );
        body.append(&meta);
        let button = gtk::Button::builder()
            .child(&body)
            .css_classes(["theme-card"])
            .build();
        // The name alone is what a screen reader should say first; the
        // card's marks follow as its description.
        button.update_property(&[gtk::accessible::Property::Label(&theme.name)]);
        let hover = gtk::EventControllerMotion::new();
        let hovered = theme.clone();
        hover.connect_enter(move |_, _, _| themes::preview(&hovered));
        hover.connect_leave(|_| themes::restore());
        button.add_controller(hover);
        let this = Rc::downgrade(self);
        let id = theme.id.clone();
        button.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.choose(&id);
            }
        });
        button
    }

    fn choose(&self, id: &str) {
        *self.selected.borrow_mut() = id.to_string();
        self.app.change_settings(if self.dark {
            Change::DarkTheme(id.to_string())
        } else {
            Change::LightTheme(id.to_string())
        });
        if let Some(theme) = self.themes.borrow().iter().find(|t| t.id == id) {
            self.row.set_subtitle(&theme.name);
        }
        self.mark_selected();
    }

    fn mark_selected(&self) {
        let selected = self.selected.borrow();
        for (theme, card) in self.themes.borrow().iter().zip(self.cards.borrow().iter()) {
            let on = theme.id == *selected;
            if on {
                card.add_css_class("selected");
            } else {
                card.remove_css_class("selected");
            }
            card.update_state(&[gtk::accessible::State::Pressed(if on {
                gtk::AccessibleTristate::True
            } else {
                gtk::AccessibleTristate::False
            })]);
        }
    }

    fn current(&self) -> Option<Theme> {
        let selected = self.selected.borrow();
        self.themes
            .borrow()
            .iter()
            .find(|t| t.id == *selected)
            .cloned()
    }

    fn toast(&self, text: &str) {
        self.toasts.add_toast(crate::ui::toast(text));
    }

    fn window(&self) -> Option<gtk::Window> {
        self.dialog.root().and_downcast::<gtk::Window>()
    }

    fn import(self: &Rc<Self>) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let chooser = gtk::FileDialog::builder()
                .title(gettext("Import Theme"))
                .build();
            let Ok(file) = chooser.open_future(this.window().as_ref()).await else {
                return;
            };
            let name = file
                .basename()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            // The size is asked before the file is read, so a huge file is never loaded.
            let size = file
                .query_info_future(
                    "standard::size",
                    gio::FileQueryInfoFlags::NONE,
                    glib::Priority::DEFAULT,
                )
                .await
                .map(|info| info.size());
            let read = match size {
                Ok(size) if size > 1 << 20 => Err(gettext("The file is too large")),
                Ok(_) => match file.load_bytes_future().await {
                    Ok((bytes, _)) => String::from_utf8(bytes.to_vec())
                        .map_err(|_| gettext("This is not a theme file")),
                    Err(err) => Err(err.to_string()),
                },
                Err(err) => Err(err.to_string()),
            };
            let saved = read
                .and_then(|text| theme::import::any(&name, &text))
                .and_then(|theme| {
                    theme::save(&theme::user_dir(), &theme)
                        .map(|id| (id, theme))
                        .map_err(|e| e.to_string())
                });
            match saved {
                Ok((id, theme)) => {
                    let message = if theme.dark == this.dark {
                        this.fill();
                        this.choose(&id);
                        fill(&gettext("Imported {name}"), &[("name", &theme.name)])
                    } else {
                        let slot = if theme.dark {
                            gettext("Dark Theme")
                        } else {
                            gettext("Light Theme")
                        };
                        fill(
                            &gettext("Imported {name}. Find it under {slot}."),
                            &[("name", &theme.name), ("slot", &slot)],
                        )
                    };
                    this.toast(&message);
                }
                Err(reason) => this.toast(&fill(
                    &gettext("Could not import {file}: {reason}"),
                    &[("file", &name), ("reason", &reason)],
                )),
            }
        });
    }

    fn customize(self: &Rc<Self>) {
        // A theme this gallery does not hold (a deleted file, or an id from
        // the other mode) falls back to this mode's default.
        let default = if self.dark {
            theme::DEFAULT_DARK
        } else {
            theme::DEFAULT_LIGHT
        };
        let base = self.current().or_else(|| {
            self.themes
                .borrow()
                .iter()
                .find(|t| t.id == default)
                .cloned()
        });
        if let Some(base) = base {
            self.nav.push(&editor(self, base));
        }
    }
}

const ROLES: [&str; 7] = [
    "Window",
    "Sidebar",
    "Page",
    "Cards",
    "Text",
    "Secondary Text",
    "Accent",
];

fn role_label(role: &str) -> String {
    match role {
        "Window" => gettext("Window"),
        "Sidebar" => gettext("Sidebar"),
        "Page" => gettext("Page"),
        "Cards" => gettext("Cards"),
        "Text" => gettext("Text"),
        "Secondary Text" => gettext("Secondary Text"),
        _ => gettext("Accent"),
    }
}

/// A swatch for the role rows, on a checkerboard when translucent.
fn role_swatch(colors: &Rc<RefCell<Colors>>, slot: usize) -> gtk::DrawingArea {
    let swatch = gtk::DrawingArea::builder()
        .content_width(24)
        .content_height(24)
        .valign(gtk::Align::Center)
        .css_classes(["role-swatch"])
        .build();
    swatch.set_overflow(gtk::Overflow::Hidden);
    let colors = Rc::clone(colors);
    swatch.set_draw_func(move |_, cr, w, h| {
        let hex = colors.borrow_mut().slots_mut()[slot].clone();
        super::color_picker::swatch(cr, f64::from(w), f64::from(h), &hex);
    });
    swatch
}

/// One contrast check: the pair's name, a bar, the ratio, and under them
/// what the fix changed when it changed something.
struct CheckRow {
    root: gtk::Box,
    title: gtk::Label,
    bar: gtk::LevelBar,
    ratio: gtk::Label,
    note: gtk::Label,
}

fn check_row() -> CheckRow {
    let title = gtk::Label::builder().xalign(0.0).hexpand(true).build();
    let bar = gtk::LevelBar::builder()
        .min_value(0.0)
        .max_value(10.0)
        .valign(gtk::Align::Center)
        .width_request(70)
        .build();
    let ratio = gtk::Label::builder()
        .css_classes(["numeric"])
        .width_chars(7)
        .xalign(1.0)
        .build();
    let line = gtk::Box::builder().spacing(8).build();
    for part in [
        title.upcast_ref::<gtk::Widget>(),
        bar.upcast_ref(),
        ratio.upcast_ref(),
    ] {
        line.append(part);
    }
    let note = gtk::Label::builder()
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build();
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    root.append(&line);
    root.append(&note);
    CheckRow {
        root,
        title,
        bar,
        ratio,
        note,
    }
}

/// The Customize page, in two columns: the colours to choose from and the
/// buttons on the left; a preview, the picker and the contrast checks on
/// the right. Below 600 px the columns stack.
fn editor(gallery: &Rc<Gallery>, base: Theme) -> adw::NavigationPage {
    let colors = Rc::new(RefCell::new(base.colors.clone()));
    let preview = live_mini(&colors, 200);
    let picked = Rc::new(RefCell::new(base.clone()));
    let checks_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .build();
    let check_rows: Vec<CheckRow> = (0..7).map(|_| check_row()).collect();
    for row in &check_rows {
        checks_box.append(&row.root);
    }
    let update = {
        let colors = Rc::clone(&colors);
        let picked = Rc::clone(&picked);
        let preview = preview.clone();
        Rc::new(move || {
            let current = colors.borrow().clone();
            let resolved = theme::resolve(&current);
            let shown = resolved.checks.iter().chain(&resolved.extra);
            for (row, check) in check_rows
                .iter()
                .zip(shown.map(Some).chain(std::iter::repeat(None)))
            {
                row.root.set_visible(check.is_some());
                let Some(check) = check else { continue };
                row.title.set_label(&pair_label(check.pair));
                row.note.set_visible(check.fixed());
                row.note.set_label(&fill(
                    &gettext("Adjusted from {ratio}:1"),
                    &[("ratio", &format!("{:.1}", check.raw_ratio))],
                ));
                row.bar.set_value(check.ratio.min(10.0));
                // Green for a pair that passes as written, amber for one the fix changed.
                row.bar.remove_css_class("check-pass");
                row.bar.remove_css_class("check-fixed");
                row.bar.add_css_class(if check.fixed() {
                    "check-fixed"
                } else {
                    "check-pass"
                });
                row.ratio.set_label(&format!("{:.1}:1", check.ratio));
            }
            let mut theme = picked.borrow().clone();
            theme.colors = current;
            *picked.borrow_mut() = theme.clone();
            preview.queue_draw();
            themes::preview(&theme);
        })
    };
    // Seven compact rows choose which colour the picker edits.
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::Single)
        .css_classes(["boxed-list"])
        .build();
    let hexes: Rc<RefCell<Vec<(gtk::Label, gtk::DrawingArea)>>> = Rc::default();
    let hex_at = {
        let colors = Rc::clone(&colors);
        move |slot: usize| colors.borrow_mut().slots_mut()[slot].clone()
    };
    let selected = Rc::new(Cell::new(0usize));
    let picker = {
        let (colors, selected, hexes, update) = (
            Rc::clone(&colors),
            Rc::clone(&selected),
            Rc::clone(&hexes),
            Rc::clone(&update),
        );
        ColorPicker::new(&hex_at(0), move |hex| {
            let slot = selected.get();
            *colors.borrow_mut().slots_mut()[slot] = hex.to_string();
            if let Some((label, swatch)) = hexes.borrow().get(slot) {
                label.set_label(hex);
                swatch.queue_draw();
            }
            update();
        })
    };
    for (slot, role) in ROLES.iter().enumerate() {
        let swatch = role_swatch(&colors, slot);
        let hex = gtk::Label::builder()
            .label(hex_at(slot))
            .css_classes(["dim-label", "caption", "numeric"])
            .build();
        let line = gtk::Box::builder()
            .spacing(10)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(10)
            .margin_end(10)
            .build();
        line.append(&swatch);
        line.append(
            &gtk::Label::builder()
                .label(role_label(role))
                .xalign(0.0)
                .hexpand(true)
                .build(),
        );
        line.append(&hex);
        let row = gtk::ListBoxRow::builder().child(&line).build();
        super::name(&row, &role_label(role));
        list.append(&row);
        hexes.borrow_mut().push((hex, swatch));
    }
    {
        let (selected, picker, hex_at) = (Rc::clone(&selected), Rc::clone(&picker), hex_at.clone());
        list.connect_row_selected(move |_, row| {
            if let Some(row) = row {
                let slot = row.index() as usize;
                selected.set(slot);
                picker.set_color(&hex_at(slot));
            }
        });
    }
    list.select_row(list.row_at_index(0).as_ref());
    update();

    let name = adw::EntryRow::builder()
        .title(gettext("Name"))
        .text(fill(&gettext("{name} Copy"), &[("name", &base.name)]))
        .build();
    let naming = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    naming.append(&name);
    let save = gtk::Button::builder()
        .label(gettext("Save as New Theme"))
        .css_classes(["suggested-action", "pill"])
        .build();
    let export = gtk::Button::builder()
        .label(gettext("Export"))
        .css_classes(["pill"])
        .hexpand(true)
        .build();
    let reset = gtk::Button::builder()
        .label(gettext("Reset"))
        .css_classes(["pill"])
        .hexpand(true)
        .build();
    let secondary = gtk::Box::builder().spacing(8).homogeneous(true).build();
    secondary.append(&reset);
    secondary.append(&export);

    let (
        base_colors,
        colors_for_reset,
        hexes_for_reset,
        picker_for_reset,
        selected_for_reset,
        update_for_reset,
    ) = (
        base.colors.clone(),
        Rc::clone(&colors),
        Rc::clone(&hexes),
        Rc::clone(&picker),
        Rc::clone(&selected),
        Rc::clone(&update),
    );
    reset.connect_clicked(move |_| {
        *colors_for_reset.borrow_mut() = base_colors.clone();
        let mut shown = base_colors.clone();
        for (slot, (label, swatch)) in hexes_for_reset.borrow().iter().enumerate() {
            label.set_label(shown.slots_mut()[slot].as_str());
            swatch.queue_draw();
        }
        picker_for_reset.set_color(shown.slots_mut()[selected_for_reset.get()].as_str());
        update_for_reset();
    });
    let (picked_export, g) = (Rc::clone(&picked), Rc::downgrade(gallery));
    let name_export = name.clone();
    export.connect_clicked(move |_| {
        let Some(g) = g.upgrade() else { return };
        let mut theme = picked_export.borrow().clone();
        theme.name = name_export.text().to_string();
        glib::spawn_future_local(async move {
            let chooser = gtk::FileDialog::builder()
                .title(gettext("Export Theme"))
                .initial_name(format!("{}.toml", theme::slug(&theme.name)))
                .build();
            let Ok(file) = chooser.save_future(g.window().as_ref()).await else {
                return;
            };
            match file
                .replace_contents_future(
                    theme::to_toml(&theme).into_bytes(),
                    None,
                    false,
                    gio::FileCreateFlags::NONE,
                )
                .await
            {
                Ok(_) => g.toast(&gettext("Theme exported")),
                Err((_, err)) => g.toast(&fill(
                    &gettext("Could not export the theme: {reason}"),
                    &[("reason", &err.to_string())],
                )),
            }
        });
    });
    let (picked_save, g) = (Rc::clone(&picked), Rc::downgrade(gallery));
    let name_save = name.clone();
    save.connect_clicked(move |_| {
        let Some(g) = g.upgrade() else { return };
        let mut theme = picked_save.borrow().clone();
        theme.name = name_save.text().trim().to_string();
        if theme.name.is_empty() {
            name_save.add_css_class("error");
            return;
        }
        theme.tags.clear();
        match theme::save(&theme::user_dir(), &theme) {
            Ok(id) => {
                g.fill();
                g.choose(&id);
                g.nav.pop();
                g.toast(&gettext("Theme saved"));
            }
            Err(err) => g.toast(&fill(
                &gettext("Could not save the theme: {reason}"),
                &[("reason", &err.to_string())],
            )),
        }
    });

    let left = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .width_request(260)
        .build();
    for part in [
        list.upcast_ref::<gtk::Widget>(),
        naming.upcast_ref(),
        save.upcast_ref(),
        secondary.upcast_ref(),
    ] {
        left.append(part);
    }
    let right = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .hexpand(true)
        .build();
    preview.set_halign(gtk::Align::Start);
    for part in [
        preview.upcast_ref::<gtk::Widget>(),
        picker.widget.upcast_ref(),
        checks_box.upcast_ref(),
    ] {
        right.append(part);
    }
    let layout = gtk::Box::builder()
        .spacing(24)
        .margin_top(12)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .build();
    layout.append(&left);
    layout.append(&right);
    gallery.narrow.add_setter(
        &layout,
        "orientation",
        Some(&gtk::Orientation::Vertical.to_value()),
    );
    let scroll = gtk::ScrolledWindow::builder()
        .child(&layout)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .build();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&scroll));
    let editor = adw::NavigationPage::builder()
        .title(fill(&gettext("Customize {name}"), &[("name", &base.name)]))
        .child(&toolbar)
        .tag("editor")
        .build();
    editor.connect_hidden(|_| themes::restore());
    editor
}

#[cfg(test)]
pub(crate) mod checks {
    use super::*;
    use crate::ui::composer::fixes;

    pub fn run() {
        fixes::each(&[(
            "a card chosen in the gallery changes the setting",
            a_card_chosen_in_the_gallery_changes_the_setting,
        )]);
    }

    fn a_card_chosen_in_the_gallery_changes_the_setting() {
        let app = crate::app::checks::app();
        let row = adw::ActionRow::new();
        let window = adw::Window::builder().content(&row).build();
        window.present();
        let before = app.settings().themes.light;
        open(&app, false, &row);
        fixes::spin(std::time::Duration::from_millis(300));
        let dialog = window.visible_dialog().expect("the gallery is up");
        let cards: Vec<gtk::Button> = fixes::descendants(dialog.upcast_ref())
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk::Button>().ok())
            .filter(|button| button.has_css_class("theme-card"))
            .collect();
        let other = cards
            .iter()
            .find(|card| !card.has_css_class("selected"))
            .expect("a card that is not chosen");
        other.emit_clicked();
        assert_ne!(
            app.settings().themes.light,
            before,
            "the card did nothing: the gallery was gone"
        );
        dialog.force_close();
        window.destroy();
    }
}
