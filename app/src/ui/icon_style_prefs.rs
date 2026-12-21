//! Preferences → Appearance → Icon Style: a row that opens a dialog of cards,
//! one per icon style, each showing twelve of its icons, its name and its
//! licence. Choosing a card applies the style at once.

use std::rc::Rc;

use adw::prelude::*;
use mailrs_client::settings::Change;
use mailrs_domain::translate::{fill, gettext};

use crate::app::App;
use crate::icon_theme::{self, DEFAULT, SYSTEM};

/// Icons every card shows, in the order they are drawn.
const SAMPLE: [&str; 12] = [
    "mail-unread",
    "penguin-mail-inbox",
    "mail-send",
    "mail-reply-sender",
    "penguin-mail-archive",
    "edit-delete",
    "starred",
    "penguin-mail-flag",
    "penguin-mail-tag",
    "penguin-mail-calendar",
    "edit-find",
    "emblem-system",
];
const ICON_SIZE: i32 = 20;

/// The group for the Appearance page: one row naming the current style.
pub fn group(app: &Rc<App>) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    let row = adw::ActionRow::builder()
        .title(gettext("Icon Style"))
        .subtitle(label_of(&app.settings().icon_style))
        .activatable(true)
        .build();
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    let weak = Rc::downgrade(app);
    row.connect_activated(move |row| {
        if let Some(app) = weak.upgrade() {
            page(&app, row).present(Some(row));
        }
    });
    group.add(&row);
    group
}

fn label_of(id: &str) -> String {
    match id {
        SYSTEM => gettext("Follow System"),
        _ => icon_theme::bundled()
            .iter()
            .find(|style| style.id == id)
            .map_or_else(|| "Adwaita".to_owned(), |style| style.label.to_owned()),
    }
}

/// The dialog of cards, opened over Preferences. `row` shows the choice and
/// follows it.
fn page(app: &Rc<App>, row: &adw::ActionRow) -> adw::Dialog {
    let cards = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(1)
        .max_children_per_line(3)
        .row_spacing(12)
        .column_spacing(12)
        .build();
    let current = app.settings().icon_style;
    let scale = row.scale_factor();
    let mut first: Option<gtk::ToggleButton> = None;
    let mut add = |id: &str, name: String, licence: Option<String>, icons: Vec<gtk::Image>| {
        let card = card(&name, licence.as_deref(), &icons);
        card.set_active(id == current);
        match &first {
            Some(first) => card.set_group(Some(first)),
            None => first = Some(card.clone()),
        }
        let (weak, row, id) = (Rc::downgrade(app), row.clone(), id.to_owned());
        card.connect_toggled(move |card| {
            if let (true, Some(app)) = (card.is_active(), weak.upgrade()) {
                app.change_settings(Change::IconStyle(id.clone()));
                row.set_subtitle(&label_of(&id));
            }
        });
        cards.append(&card);
    };
    // One Adwaita theme object serves every card whose style lacks a glyph.
    let adwaita = theme_of(Some(icon_theme::THEME));
    add(
        DEFAULT,
        "Adwaita".into(),
        Some(gettext("Default")),
        theme_icons(Some(icon_theme::THEME), scale),
    );
    add(
        SYSTEM,
        gettext("Follow System"),
        Some(gettext("Your desktop's icon theme")),
        theme_icons(icon_theme::desktop_theme(), scale),
    );
    for style in icon_theme::bundled() {
        add(
            style.id,
            style.label.to_owned(),
            Some(style.licence.to_owned()),
            bundled_icons(style.id, scale, &adwaita),
        );
    }

    let clamp = adw::Clamp::builder()
        .maximum_size(900)
        .margin_top(12)
        .margin_bottom(24)
        .margin_start(12)
        .margin_end(12)
        .child(&cards)
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&clamp)
            .build(),
    ));
    adw::Dialog::builder()
        .title(gettext("Icon Style"))
        .content_width(760)
        .content_height(640)
        .child(&view)
        .build()
}

fn card(name: &str, licence: Option<&str>, icons: &[gtk::Image]) -> gtk::ToggleButton {
    let grid = gtk::Grid::builder()
        .row_spacing(10)
        .column_spacing(10)
        .halign(gtk::Align::Center)
        .margin_bottom(4)
        .build();
    for (i, icon) in icons.iter().enumerate() {
        grid.attach(icon, (i % 6) as i32, (i / 6) as i32, 1, 1);
    }
    let title = gtk::Label::builder()
        .label(name)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    title.add_css_class("heading");
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .build();
    text.append(&title);
    if let Some(licence) = licence {
        let line = gtk::Label::builder()
            .label(licence)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        line.add_css_class("dim-label");
        line.add_css_class("caption");
        text.append(&line);
    }
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .build();
    content.append(&grid);
    content.append(&text);
    let card = gtk::ToggleButton::builder()
        .child(&content)
        .css_classes(["card", "icon-style-card"])
        .build();
    let described = match licence {
        Some(licence) => fill(
            &gettext("{style}, {license}"),
            &[("style", name), ("license", licence)],
        ),
        None => name.to_owned(),
    };
    card.update_property(&[gtk::accessible::Property::Label(&described)]);
    card
}

fn image(paintable: &impl IsA<gtk::gdk::Paintable>) -> gtk::Image {
    let image = gtk::Image::from_paintable(Some(paintable));
    image.set_pixel_size(ICON_SIZE);
    // The card's name says it; the pictures are for the eye.
    image.set_accessible_role(gtk::AccessibleRole::Presentation);
    image
}

/// The sample icons of a bundled style, from the copy in the resources. A
/// name the style has no glyph for shows Adwaita's, as the app will draw it.
fn bundled_icons(id: &str, scale: i32, adwaita: &gtk::IconTheme) -> Vec<gtk::Image> {
    SAMPLE
        .iter()
        .map(|name| {
            let path = format!("/io/github/c9dev/PenguinMail/icon-styles/{id}/{name}-symbolic.svg");
            if gtk::gio::resources_get_info(&path, gtk::gio::ResourceLookupFlags::NONE).is_err() {
                return theme_icon(adwaita, name, scale);
            }
            let file = gtk::gio::File::for_uri(&icon_theme::resource_of(id, name));
            image(&gtk::IconPaintable::for_file(&file, ICON_SIZE, scale))
        })
        .collect()
}

/// A theme object of its own, so a card shows that theme whatever style the
/// app draws in now.
fn theme_of(theme: Option<&str>) -> gtk::IconTheme {
    let icons = gtk::IconTheme::new();
    if let Some(theme) = theme {
        icons.set_theme_name(Some(theme));
    }
    icons.add_resource_path("/io/github/c9dev/PenguinMail/icons");
    icons
}

fn theme_icon(icons: &gtk::IconTheme, name: &str, scale: i32) -> gtk::Image {
    image(&icons.lookup_icon(
        &format!("{name}-symbolic"),
        &[],
        ICON_SIZE,
        scale,
        gtk::TextDirection::None,
        gtk::IconLookupFlags::FORCE_SYMBOLIC,
    ))
}

/// The sample icons of an installed theme.
fn theme_icons(theme: Option<&str>, scale: i32) -> Vec<gtk::Image> {
    let icons = theme_of(theme);
    SAMPLE
        .iter()
        .map(|name| theme_icon(&icons, name, scale))
        .collect()
}
