//! Colour themes in the window: the stylesheet that carries the chosen
//! theme, and the Colors group on Preferences' Appearance page.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::gdk;
use mailrs_client::settings::{Change, Settings, Themes};
use mailrs_domain::translate::gettext;

use crate::app::App;
use crate::theme::{self, Theme};

struct State {
    provider: Option<gtk::CssProvider>,
    themes: Themes,
    hooked: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        provider: None,
        themes: Themes::default(),
        hooked: false,
    });
}

/// Shows the theme `themes` names for the current light or dark mode, and
/// again whenever the mode changes. Needs GTK.
pub fn apply(themes: &Themes) {
    let hook = STATE.with_borrow_mut(|s| {
        s.themes = themes.clone();
        !std::mem::replace(&mut s.hooked, true)
    });
    if hook {
        adw::StyleManager::default().connect_dark_notify(|_| restore());
    }
    restore();
}

/// Puts back the theme the settings name, after a preview.
pub fn restore() {
    let (themes, dark) =
        STATE.with_borrow(|s| (s.themes.clone(), adw::StyleManager::default().is_dark()));
    let id = if dark { &themes.dark } else { &themes.light };
    show(&theme::pick(&theme::user_dir(), id, dark), themes.accent);
}

/// Shows `theme` for as long as nothing calls [`restore`]. A theme for the
/// other mode has nothing to show now, so it changes nothing.
pub fn preview(theme: &Theme) {
    if theme.dark == adw::StyleManager::default().is_dark() {
        let accent = STATE.with_borrow(|s| s.themes.accent);
        show(theme, accent);
    }
}

fn show(theme: &Theme, accent: bool) {
    let dark = adw::StyleManager::default().is_dark();
    let css = if theme::is_default(&theme.id) && !theme.user {
        String::new()
    } else {
        theme::css(&theme::resolve(&theme.colors), dark, accent)
    };
    let Some(display) = gdk::Display::default() else {
        return;
    };
    STATE.with_borrow_mut(|s| {
        // Added after style.css and above it and macos.css, so its variables win
        // over the stylesheet's, the season's and the desktop accent's.
        let provider = s.provider.get_or_insert_with(|| {
            let provider = gtk::CssProvider::new();
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
            );
            provider
        });
        provider.load_from_string(&css);
    });
}

/// The Colors group: the two themes and the accent switch.
pub fn group(app: &Rc<App>, settings: &Settings) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Colors"))
        .build();
    let dir = theme::user_dir();
    for dark in [false, true] {
        let id = if dark {
            &settings.themes.dark
        } else {
            &settings.themes.light
        };
        let row = adw::ActionRow::builder()
            .title(if dark {
                gettext("Dark Theme")
            } else {
                gettext("Light Theme")
            })
            .subtitle(theme::pick(&dir, id, dark).name)
            // A theme's name may hold an ampersand.
            .use_markup(false)
            .activatable(true)
            .build();
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let weak = Rc::downgrade(app);
        row.connect_activated(move |row| {
            if let Some(app) = weak.upgrade() {
                super::theme_gallery::open(&app, dark, row);
            }
        });
        group.add(&row);
    }
    let subtitle = gettext("Off keeps your desktop's accent color, or the season's");
    let accent = adw::SwitchRow::builder()
        .title(gettext("Use the Theme's Accent"))
        .subtitle(&subtitle)
        .active(settings.themes.accent)
        .build();
    accent.add_css_class("preference-explanation");
    accent.set_tooltip_text(Some(&subtitle));
    let weak = Rc::downgrade(app);
    accent.connect_active_notify(move |row| {
        if let Some(app) = weak.upgrade() {
            app.change_settings(Change::ThemeAccent(row.is_active()));
        }
    });
    group.add(&accent);
    group
}
