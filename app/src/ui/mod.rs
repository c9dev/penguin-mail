//! The GTK interface. Widgets are built in code; only the thread row is a
//! GObject subclass, because list rows need a widget type to recycle.

pub mod about;
pub mod add_account;
pub mod assistant;
pub mod assistant_mcp_prefs;
pub mod assistant_outside_prefs;
pub mod assistant_prefs;
pub mod assistant_skills_prefs;
pub mod assistant_web_prefs;
pub mod autocomplete;
pub mod calendar;
pub mod card_place;
pub mod certificate;
pub mod color_picker;
pub mod combo_value;
pub mod composer;
pub mod confirm;
pub mod contact_card;
mod contacts;
pub mod contacts_prefs;
pub mod conversation;
pub mod copied;
mod count_badge;
pub mod dav_edit;
pub mod disclosure;
pub mod eml_file;
pub mod file_window;
pub mod files;
pub mod find;
pub mod gmail_password_page;
pub mod goa_page;
pub mod hide_my_email;
mod icon_style_prefs;
pub mod ics_file;
pub mod import_mail;
pub mod invitation;
pub mod key_import;
pub mod link_preview;
pub(crate) mod lock_prefs;
pub(crate) mod lock_window;
#[cfg(any(target_os = "macos", test))]
mod mac_text_keys;
#[cfg(target_os = "macos")]
pub use mac_text_keys::install as mac_text_keys_install;
#[cfg(test)]
pub(crate) use mac_text_keys::{
    check_command_delete as check_mac_command_delete, press as press_mac_text_key,
};
pub mod manage_folders;
pub mod message_actions;
pub mod narrow_header;
pub mod notices;
pub mod own_project;
pub mod permission;
pub mod pgp;
pub mod post_band;
pub mod preferences;
pub mod queued;
pub mod route_page;
pub mod roving;
pub mod rules;
pub mod safe_popover;
#[cfg(feature = "packaging-appimage")]
pub mod sandbox_setup;
pub mod sealed_page;
pub mod search_suggest;
pub mod seasonal;
pub mod security_marks;
pub mod sender_prefs;
pub mod sidebar;
pub mod signature_format;
pub mod signature_paste;
pub mod signature_preview;
pub mod smart_editor;
pub mod switch_jmap;
mod tasks;
pub mod templates;
pub mod texture;
pub mod theme_gallery;
pub mod themes;
pub mod thread_list;
pub mod thread_row;
pub mod tile_grid;
pub mod toolbar;
pub mod translation;
mod undo_lane;
pub mod unsubscribe;
pub mod vacation;
pub mod welcome;
pub mod when;
pub mod window;

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::ComboRowExt;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use mailrs_domain::Folder;
pub use mailrs_sync::Mailbox;
pub use mailrs_sync::mailbox::Standard;

use mailrs_sync::mailbox::{folder_icon, folder_name};

/// The modifier the app's shortcuts use: Command on macOS and Control
/// elsewhere. GTK reads `<Primary>` as Control everywhere, so see
/// [`primary_accelerator`].
pub const PRIMARY: gtk::gdk::ModifierType = if cfg!(target_os = "macos") {
    gtk::gdk::ModifierType::META_MASK
} else {
    gtk::gdk::ModifierType::CONTROL_MASK
};

/// Control where it is not [`PRIMARY`]: on macOS, where no shortcut here
/// uses it. Empty elsewhere.
pub const SPARE_CONTROL: gtk::gdk::ModifierType = if cfg!(target_os = "macos") {
    gtk::gdk::ModifierType::CONTROL_MASK
} else {
    gtk::gdk::ModifierType::empty()
};

/// A shortcut trigger for `accelerator`, read by [`primary_accelerator`].
pub fn primary_trigger(accelerator: &str) -> Option<gtk::ShortcutTrigger> {
    gtk::ShortcutTrigger::parse_string(&primary_accelerator(accelerator))
}

/// `accelerator` with `<Primary>` as [`PRIMARY`]: `<Meta>`, GDK's name
/// for Command, on macOS.
/// The page's own view colours, which `style.css` sets on its windows
/// and `main` names for the stylesheet: light, then dark.
pub const OWN_VIEW_COLORS: [&str; 2] = ["#ffffff", "#1e1e21"];

/// The colours a GTK theme in force over libadwaita gives a page WebKit
/// draws: `view_bg_color` and `window_fg_color`, which libadwaita names
/// and such a theme, loaded through the person's own stylesheet, names
/// again. None while the app's own view colour is in force, so the page
/// keeps its own palette. The dark flag follows the background, since a
/// dark theme may sit under a light color scheme.
#[allow(deprecated)]
pub fn theme_page_colors(
    widget: &impl IsA<gtk::Widget>,
) -> Option<(mailrs_client::render::PageColors, gdk::RGBA, bool)> {
    let context = widget.style_context();
    let bg = context.lookup_color("view_bg_color")?;
    let fg = context.lookup_color("window_fg_color")?;
    // A theme from Preferences names itself, so a page that happens to be
    // as white as the app's own still takes the theme's text colour.
    let themed = context.lookup_color("penguin_theme_active").is_some();
    if !themed
        && OWN_VIEW_COLORS
            .iter()
            .filter_map(|own| gdk::RGBA::parse(*own).ok())
            .any(|own| own == bg)
    {
        return None;
    }
    let luminance = 0.2126 * bg.red() + 0.7152 * bg.green() + 0.0722 * bg.blue();
    let colors = mailrs_client::render::PageColors {
        bg: page_color(&bg),
        fg: page_color(&fg),
    };
    Some((colors, bg, luminance < 0.5))
}

/// `color`'s channels, for the page to mix its palette from. The page
/// reads a colour as CSS writes it, in whole bytes, so the channels are
/// taken from that form and what it mixes agrees with what it prints.
pub fn page_color(color: &gdk::RGBA) -> mailrs_client::render::Rgba {
    let color = gdk::RGBA::parse(color.to_str()).unwrap_or(*color);
    mailrs_client::render::Rgba {
        red: color.red(),
        green: color.green(),
        blue: color.blue(),
        alpha: color.alpha(),
    }
}

/// The family of a GTK font name such as "Ubuntu Sans 11", quoted for
/// CSS. Quotes, braces, semicolons, angle brackets and backslashes drop
/// out, so a setting cannot close the string or the rule it sits in.
pub fn css_family(gtk_font_name: &str) -> String {
    let description = gtk::pango::FontDescription::from_string(gtk_font_name);
    let family = description
        .family()
        .map(|f| f.to_string())
        .unwrap_or_default();
    let clean: String = family
        .chars()
        .filter(|c| !matches!(c, '"' | '\'' | '{' | '}' | ';' | '<' | '>' | '\\'))
        .collect();
    match clean.trim() {
        "" => String::new(),
        name => format!("\"{name}\""),
    }
}

/// Puts `calendar` on `date`. The GTK 4.20 bindings take the date
/// itself, the older ones an option.
pub fn set_calendar_date(calendar: &gtk::Calendar, date: &glib::DateTime) {
    #[cfg(feature = "gtk-4-20")]
    calendar.set_date(date);
    #[cfg(not(feature = "gtk-4-20"))]
    calendar.set_date(Some(date));
}

pub fn primary_accelerator(accelerator: &str) -> String {
    match cfg!(target_os = "macos") {
        true => accelerator.replace("<Primary>", "<Meta>"),
        false => accelerator.to_string(),
    }
}

/// The toolbar container above `header`, including its search bar and spacing.
pub(crate) fn top_bar(header: &adw::HeaderBar) -> Option<gtk::Widget> {
    let mut parent = header.parent();
    while let Some(widget) = parent {
        if widget.has_css_class("top-bar") {
            return Some(widget);
        }
        parent = widget.parent();
    }
    None
}

/// The narrowest width a header bar can take, and the part of it the
/// window's own buttons at its end take. libadwaita moves those buttons
/// to whichever header sits at the window's right edge, so a pane's need
/// without them stays the same wherever it sits.
pub fn header_least(header: &impl IsA<gtk::Widget>) -> (i32, i32) {
    fn controls(widget: &gtk::Widget) -> i32 {
        if let Some(controls) = widget.downcast_ref::<gtk::WindowControls>() {
            let shown = controls.get_visible() && controls.side() == gtk::PackType::End;
            return if shown {
                controls.measure(gtk::Orientation::Horizontal, -1).0
            } else {
                0
            };
        }
        let mut width = 0;
        let mut child = widget.first_child();
        while let Some(next) = child {
            width += controls(&next);
            child = next.next_sibling();
        }
        width
    }
    let least = header.measure(gtk::Orientation::Horizontal, -1).0;
    let buttons = controls(header.upcast_ref());
    (least - buttons, buttons)
}

/// Lays `card` above the conversation page in the page's own column: as
/// wide as the page's text at most, with the page's room at each side. The
/// clamp returned is the band to show, hide and pack; `class` styles it.
/// It grows with the card's words. Pack it in a box [`narrow_with_page`]
/// watches, which gives it the page's room on a narrow page.
pub fn page_column(card: &impl IsA<gtk::Widget>, class: &str) -> adw::Clamp {
    let width = mailrs_client::render::PAGE_MAX_WIDTH;
    adw::Clamp::builder()
        .child(card)
        .maximum_size(width)
        .tightening_threshold(width)
        .unit(adw::LengthUnit::Px)
        .css_classes(["page-column", class])
        .visible(false)
        .build()
}

/// Marks `column` with the `narrow` class while it is as narrow as the
/// width at which the page in it takes less room at its sides.
///
/// A breakpoint bin tells its parent the height of one line whatever its
/// words need, so it holds nothing here: an empty one watches the width.
pub fn narrow_with_page(column: &gtk::Box) {
    use adw::prelude::BreakpointBinExt;
    let watch = adw::BreakpointBin::builder()
        .child(&gtk::Box::default())
        .width_request(1)
        .height_request(0)
        .build();
    let condition = format!("max-width: {}px", mailrs_client::render::PAGE_NARROW);
    if let Ok(condition) = adw::BreakpointCondition::parse(&condition) {
        let narrow = adw::Breakpoint::new(condition);
        let (on, off) = (column.downgrade(), column.downgrade());
        narrow.connect_apply(move |_| {
            if let Some(column) = on.upgrade() {
                column.add_css_class("narrow");
            }
        });
        narrow.connect_unapply(move |_| {
            if let Some(column) = off.upgrade() {
                column.remove_css_class("narrow");
            }
        });
        watch.add_breakpoint(narrow);
    }
    column.prepend(&watch);
}

/// A toast that shows `text` as written. libadwaita reads a toast's title
/// as Pango markup, so a reason with "&" or "<" in it, such as an address
/// typed as "tom&jerry" or a server's error, would leave the toast blank.
pub fn toast(text: &str) -> adw::Toast {
    adw::Toast::new(&window::toast_title(text))
}

/// A toast whose words wrap instead of ending in "…".
pub fn wrapping_toast(text: &str) -> adw::Toast {
    let title = gtk::Label::builder()
        .label(text)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .max_width_chars(40)
        .xalign(0.0)
        .build();
    adw::Toast::builder().custom_title(&title).build()
}

/// Takes a closed banner out of the window, since a screen reader still
/// finds the words of one that is only folded away.
pub fn hide_when_closed(banner: &adw::Banner) {
    banner
        .bind_property("revealed", banner, "visible")
        .sync_create()
        .build();
}

/// Follows the input method's unfinished word in `entry`. While it is
/// there, a key belongs to the input method: Enter accepts a candidate,
/// Backspace corrects it and Escape cancels it. A handler in the capture
/// phase runs ahead of the text widget that asks the input method, so it
/// must let such a key through.
pub fn track_preedit(entry: &gtk::Entry) -> std::rc::Rc<std::cell::Cell<bool>> {
    use adw::prelude::*;
    let composing = std::rc::Rc::new(std::cell::Cell::new(false));
    if let Some(text) = entry.delegate().and_downcast::<gtk::Text>() {
        let flag = std::rc::Rc::clone(&composing);
        text.connect_preedit_changed(move |_, preedit| flag.set(!preedit.is_empty()));
    }
    composing
}

/// Makes `dialog` ask "Discard Changes?" before it goes while `changed`
/// says there is something to lose. A plain dialog closes on Escape, and
/// the words of a template or an automatic reply went with it. Close the
/// dialog with `force_close` once what it holds is saved.
pub fn confirm_discard(dialog: &adw::Dialog, changed: impl Fn() -> bool + 'static) {
    use adw::prelude::*;
    use mailrs_domain::translate::gettext;
    dialog.set_can_close(false);
    dialog.connect_close_attempt(move |dialog| {
        if !changed() {
            dialog.force_close();
            return;
        }
        // An alert dialog closes itself in its own handler, which runs next.
        glib::signal::signal_stop_emission_by_name(dialog, "close-attempt");
        let ask = adw::AlertDialog::new(
            Some(&gettext("Discard Changes?")),
            Some(&gettext("What you wrote has not been saved.")),
        );
        ask.add_responses(&[
            ("keep", &gettext("Keep Editing")),
            ("discard", &gettext("Discard")),
        ]);
        ask.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        ask.set_default_response(Some("keep"));
        ask.set_close_response("keep");
        let held = dialog.downgrade();
        ask.connect_response(Some("discard"), move |_, _| {
            if let Some(dialog) = held.upgrade() {
                dialog.force_close();
            }
        });
        ask.present(Some(dialog));
    });
}

/// An action row that shows its title and subtitle as written. A row
/// reads both as Pango markup by default, so a name from a server, such
/// as a guest called "R&D Team" or a file "Q&A.pdf", failed to parse and
/// left the row blank, and tags in a name styled the row. Set the title
/// with `set_title` once the row is built: given to the builder, it
/// reaches the label before markup is off, and GTK warns as it parses it.
pub fn plain_row() -> adw::builders::ActionRowBuilder {
    adw::ActionRow::builder().use_markup(false)
}

/// Gives `widget` the name a screen reader says for it.
///
/// A button carrying only an icon has no name of its own, and GTK never
/// reads a tooltip out, so every such control is named here. The name says
/// what the control does in as few words as carry it, and it is a
/// translated string like any other word a person reads.
pub fn name(widget: &impl IsA<gtk::Widget>, spoken: &str) {
    widget
        .as_ref()
        .update_property(&[gtk::accessible::Property::Label(spoken)]);
}

/// What a link button holds when it opens a page in the browser: the
/// words, then the external-link arrow `spacing` pixels after them.
pub fn external_link_content(words: &str, spacing: i32) -> gtk::Box {
    let content = gtk::Box::builder().spacing(spacing).build();
    content.append(&gtk::Label::new(Some(words)));
    content.append(&gtk::Image::from_icon_name("adw-external-link-symbolic"));
    content
}

/// Names `widget` after a tooltip whose last words are its keyboard
/// shortcut, such as "Archive (E or Ctrl+Alt+A)".
///
/// The name is what stands before the bracket and the keys go in a
/// property of their own, since a screen reader says the two at
/// different moments. A tooltip that names no shortcut is used whole.
pub fn name_with_shortcut(widget: &impl IsA<gtk::Widget>, tip: &str) {
    let (said, keys) = split_shortcut(tip);
    widget.as_ref().update_property(&[
        gtk::accessible::Property::Label(said),
        gtk::accessible::Property::KeyShortcuts(keys),
    ]);
}

/// A tooltip split into what the control does and the keys that do it.
fn split_shortcut(tip: &str) -> (&str, &str) {
    match tip.strip_suffix(')').and_then(|rest| rest.rsplit_once('(')) {
        Some((said, keys)) => (said.trim_end(), keys),
        None => (tip, ""),
    }
}

/// Names `widget` and adds the line read after the name, for a control
/// whose name alone leaves out what pressing it would do.
pub fn describe(widget: &impl IsA<gtk::Widget>, spoken: &str, detail: &str) {
    widget.as_ref().update_property(&[
        gtk::accessible::Property::Label(spoken),
        gtk::accessible::Property::Description(detail),
    ]);
}

/// Points `widget` at the label standing beside it, so a field reads out
/// under that word rather than under nothing.
pub fn labelled_by(widget: &impl IsA<gtk::Widget>, label: &impl IsA<gtk::Widget>) {
    widget
        .as_ref()
        .update_relation(&[gtk::accessible::Relation::LabelledBy(&[label
            .as_ref()
            .upcast_ref()])]);
}

/// Names every item of `menu` after the words it shows, each time the
/// menu opens and again whenever its model changes while it is open.
///
/// GTK builds the items of a menu model itself and ties each one to its
/// words through a labelled-by relation whose target never reaches the
/// accessible tree, so a screen reader hears a menu item with no name.
/// GTK builds an item again when the model changes, as when Mute turns
/// into Unmute, and the new item comes without a name.
///
/// It also keeps Up and Down in a menu with one item to stand on. GTK
/// looks for the next one, finds none, and moves the focus to the list
/// behind the open menu.
pub fn name_menu_items(menu: &gtk::PopoverMenu) {
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(|keys, key, _, _| {
        let arrow = matches!(
            key,
            gdk::Key::Up | gdk::Key::KP_Up | gdk::Key::Down | gdk::Key::KP_Down
        );
        match keys.widget() {
            Some(menu) if arrow && items_to_stand_on(&menu) < 2 => glib::Propagation::Stop,
            _ => glib::Propagation::Proceed,
        }
    });
    menu.add_controller(keys);
    let watched = Rc::new(RefCell::new(Vec::new()));
    menu.connect_map(move |menu| {
        name_model_buttons(menu.upcast_ref());
        if let Some(model) = menu.menu_model() {
            watch_menu_model(menu, &model, &watched);
        }
    });
}

/// Names the items of `menu` again after `model`, or a section or
/// submenu inside it, changes while the menu is open. Each model is
/// watched once, however often the menu opens.
fn watch_menu_model(
    menu: &gtk::PopoverMenu,
    model: &gio::MenuModel,
    watched: &Rc<RefCell<Vec<glib::WeakRef<gio::MenuModel>>>>,
) {
    let known = {
        let mut list = watched.borrow_mut();
        list.retain(|seen| seen.upgrade().is_some());
        let known = list
            .iter()
            .any(|seen| seen.upgrade().as_ref() == Some(model));
        if !known {
            list.push(model.downgrade());
        }
        known
    };
    if !known {
        let (weak, watched) = (menu.downgrade(), Rc::clone(watched));
        model.connect_items_changed(move |model, _, _, _| {
            let Some(menu) = weak.upgrade().filter(|menu| menu.is_mapped()) else {
                return;
            };
            // GTK rebuilds the changed items in a handler of its own, so
            // the naming waits until that has run.
            let (model, watched) = (model.clone(), Rc::clone(&watched));
            glib::idle_add_local_once(move || {
                name_model_buttons(menu.upcast_ref());
                watch_menu_model(&menu, &model, &watched);
            });
        });
    }
    for index in 0..model.n_items() {
        for link in [gio::MENU_LINK_SECTION, gio::MENU_LINK_SUBMENU] {
            if let Some(inner) = model.item_link(index, link) {
                watch_menu_model(menu, &inner, watched);
            }
        }
    }
}

/// Names the items of the menu a menu button or split button opens,
/// including a menu the button is given later through `set_menu_model`,
/// which builds a new popover each time.
pub fn name_menu_items_of(button: &impl IsA<gtk::Widget>) {
    fn hook(button: &gtk::Widget) {
        let popover = button.property::<Option<gtk::Popover>>("popover");
        if let Some(menu) = popover.and_downcast::<gtk::PopoverMenu>() {
            name_menu_items(&menu);
        }
    }
    let button = button.as_ref();
    hook(button);
    button.connect_notify_local(Some("popover"), |button, _| hook(button));
}

/// Names the items of a menu open under `widget` that another library
/// built, such as the one WebKitGTK shows on a right click in a page.
///
/// WebKit adds that menu's popover after its `context-menu` signal
/// returns, and a busy machine can run the first idle turn before it has.
/// The naming is tried again a little later, until a menu has been
/// named, so the items never stay without a name.
#[cfg(target_os = "linux")]
pub fn name_menu_items_under(widget: &impl IsA<gtk::Widget>) {
    const LATER_MS: [u64; 5] = [0, 40, 120, 300, 800];
    fn attempt(widget: gtk::Widget, step: usize) {
        if name_model_buttons(&widget) > 0 || step + 1 >= LATER_MS.len() {
            return;
        }
        let wait = std::time::Duration::from_millis(LATER_MS[step + 1] - LATER_MS[step]);
        glib::timeout_add_local_once(wait, move || attempt(widget, step + 1));
    }
    attempt(widget.as_ref().clone(), 0);
}

/// Names every menu item GTK built from a model under `widget`, the
/// pages of submenus included, and gives back how many it named.
/// `GtkModelButton` is private to GTK, so it is found by its type name
/// and read through its `text` property.
fn name_model_buttons(widget: &gtk::Widget) -> usize {
    let mut named = 0;
    let mut child = widget.first_child();
    while let Some(item) = child {
        if item.type_().name() == "GtkModelButton" {
            let text = item.property::<Option<String>>("text").unwrap_or_default();
            let spoken = without_mnemonic(&text);
            if !spoken.is_empty() {
                // A labelled-by relation outranks a name, so the broken
                // one GTK set has to go before the name is heard.
                item.reset_relation(gtk::AccessibleRelation::LabelledBy);
                name(&item, &spoken);
                named += 1;
            }
        }
        named += name_model_buttons(&item);
        child = item.next_sibling();
    }
    named
}

/// How many items under `widget` are in sight and can take the focus.
fn items_to_stand_on(widget: &gtk::Widget) -> usize {
    let mut count = 0;
    let mut child = widget.first_child();
    while let Some(item) = child {
        count += usize::from(
            item.type_().name() == "GtkModelButton" && item.is_mapped() && item.is_sensitive(),
        );
        count += items_to_stand_on(&item);
        child = item.next_sibling();
    }
    count
}

/// Names every row a `ComboRow` shows after the text it shows, both the
/// popup's rows and the one that stands for the current choice in the
/// closed row, each time either can have changed.
///
/// `AdwComboRow` builds its own rows from its model, each a `list item`
/// wrapping a plain `GtkLabel`: the label carries the word a person
/// reads, and the row that wraps it carries none, so a screen reader
/// says nothing for a row it has not read the name of yet. This runs
/// once the row is realized, again on every pick (the closed row is
/// rebound to a new word then), and once more, an idle turn after the
/// popup maps, for a row the popup had not yet realized while closed
/// (a long list such as a time zone's does this).
pub fn name_combo_row_items(row: &adw::ComboRow) {
    fn name_all(widget: &gtk::Widget) {
        name_listed_rows(widget);
        if let Some(popup) = listed_popup(widget) {
            popup.connect_map(|popup| {
                let popup = popup.clone();
                glib::idle_add_local_once(move || name_listed_rows(popup.upcast_ref()));
            });
        }
    }
    let widget = row.clone().upcast::<gtk::Widget>();
    if widget.is_realized() {
        name_all(&widget);
    }
    widget.connect_realize(name_all);
    row.connect_selected_notify(|row| name_listed_rows(row.upcast_ref::<gtk::Widget>()));
}

/// The `GtkPopover` a `ComboRow` shows its rows in, found by walking its
/// children rather than by a property, since it keeps none public.
fn listed_popup(widget: &gtk::Widget) -> Option<gtk::Popover> {
    if let Some(popover) = widget.downcast_ref::<gtk::Popover>() {
        return Some(popover.clone());
    }
    let mut child = widget.first_child();
    while let Some(node) = child {
        if let Some(popover) = listed_popup(&node) {
            return Some(popover);
        }
        child = node.next_sibling();
    }
    None
}

/// Names every `list item` under `widget`, after the first label found
/// inside it. Naming a row already named costs nothing, so this does
/// not first check for one.
fn name_listed_rows(widget: &gtk::Widget) {
    if widget.accessible_role() == gtk::AccessibleRole::ListItem
        && let Some(spoken) = listed_label(widget)
    {
        name(widget, &spoken);
    }
    let mut child = widget.first_child();
    while let Some(node) = child {
        name_listed_rows(&node);
        child = node.next_sibling();
    }
}

/// The text of the first `GtkLabel` under `widget`.
fn listed_label(widget: &gtk::Widget) -> Option<String> {
    if let Some(label) = widget.downcast_ref::<gtk::Label>() {
        return Some(label.text().to_string());
    }
    let mut child = widget.first_child();
    while let Some(node) = child {
        if let Some(text) = listed_label(&node) {
            return Some(text);
        }
        child = node.next_sibling();
    }
    None
}

/// A menu item's words as shown: an underscore marks the key after it
/// and a doubled one stands for itself.
fn without_mnemonic(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '_' => shown.extend(chars.next()),
            c => shown.push(c),
        }
    }
    shown
}

/// How the sidebar and window show a `Folder`.
pub trait FolderLook {
    fn name(self) -> String;
    fn icon(self) -> &'static str;
}

impl FolderLook for Folder {
    fn name(self) -> String {
        folder_name(self)
    }

    fn icon(self) -> &'static str {
        folder_icon(self)
    }
}

/// A popover over `parent` holding `child`, for a picker built afresh
/// each time it opens, such as Go to Date. It leaves `parent` once it
/// closes, or every use would leave one more popover on the widget for
/// the life of the window.
pub fn passing_popover(
    parent: &impl IsA<gtk::Widget>,
    child: &impl IsA<gtk::Widget>,
) -> gtk::Popover {
    let popover = gtk::Popover::builder().child(child).autohide(true).build();
    popover.set_parent(parent);
    // `closed` runs while GTK is still hiding the popover, so it leaves
    // its parent from an idle, once the hiding has finished.
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover
}

/// Whether a single-letter key may act on the page behind `root`: no dialog
/// is up, and the focus is neither in a text field nor in a popover. The
/// mail, calendar, contacts and tasks pages all ask this, since a dialog
/// sits inside the window and the window's keys run before it.
pub fn letters_free(root: Option<gtk::Root>) -> bool {
    use adw::prelude::AdwWindowExt;
    let Some(root) = root else {
        return true;
    };
    if root
        .downcast_ref::<adw::Window>()
        .is_some_and(|window| window.visible_dialog().is_some())
    {
        return false;
    }
    root.focus().is_none_or(|focus| {
        !(focus.is::<gtk::Text>() || focus.is::<gtk::TextView>() || focus.is::<gtk::Editable>())
            && focus.ancestor(gtk::Popover::static_type()).is_none()
    })
}

/// Widget checks, run from the one GTK test (`composer::richbuffer`).
#[cfg(test)]
pub(crate) mod checks {
    use std::time::{Duration, Instant};

    use super::*;

    pub fn run() {
        let trigger = primary_trigger("<Primary>b")
            .expect("the mailbox shortcut parses")
            .downcast::<gtk::KeyvalTrigger>()
            .expect("the mailbox shortcut is a key chord");
        assert_eq!(trigger.keyval(), gtk::gdk::Key::b);
        assert_eq!(trigger.modifiers(), PRIMARY);
        a_passing_popover_leaves_its_parent_once_closed();
    }

    fn a_passing_popover_leaves_its_parent_once_closed() {
        let window = gtk::Window::new();
        let button = gtk::Button::with_label("Today");
        window.set_child(Some(&button));
        window.present();
        let popover = passing_popover(&button, &gtk::Label::new(Some("picker")));
        popover.popup();
        spin(Duration::from_millis(200));
        popover.popdown();
        spin(Duration::from_millis(200));
        assert!(
            popover.parent().is_none(),
            "the closed popover stayed on the button"
        );
        window.destroy();
    }

    fn spin(time: Duration) {
        let context = glib::MainContext::default();
        let end = Instant::now() + time;
        while Instant::now() < end {
            while context.iteration(false) {}
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{css_family, page_color, split_shortcut, without_mnemonic};

    #[test]
    fn the_desktop_font_family_comes_from_gtk_font_name() {
        assert_eq!(css_family("Ubuntu Sans 11"), "\"Ubuntu Sans\"");
    }

    #[test]
    fn a_font_name_cannot_break_out_of_the_stylesheet() {
        let family = css_family("Evil\";}body{x:<y\\ 11");
        let inside = &family[1..family.len() - 1];
        assert!(
            !inside.contains(['"', '}', '{', ';', '<', '\\']),
            "{family}"
        );
    }

    /// `Rgba::css` stands in for `gdk::RGBA::to_str`, which wrote the
    /// page's colours before, so it has to write each one the same way.
    #[test]
    fn a_page_colour_reads_as_gdk_writes_it() {
        let same = |color: gtk::gdk::RGBA| {
            assert_eq!(
                page_color(&color).css(),
                color.to_str().to_string(),
                "{color:?}"
            );
        };
        for text in [
            "#f6f5f4",
            "#303030",
            "rgba(0,0,0,0.8)",
            "rgba(255,255,255,0.8)",
            "rgba(12,34,56,0.333333)",
            "rgba(1,2,3,0.00001)",
            "rgba(200,100,50,0.999)",
            "rgba(200,100,50,0.9995)",
        ] {
            same(gtk::gdk::RGBA::parse(text).unwrap());
        }
        // Every opacity the dim text can take, over channels that fall
        // between two bytes.
        for step in 0..=100u8 {
            let share = f32::from(step) / 100.0;
            same(gtk::gdk::RGBA::new(share, 1.0 - share, share / 3.0, share));
        }
    }

    #[test]
    fn a_menu_item_is_named_without_its_mnemonic_marks() {
        assert_eq!(without_mnemonic("_Reply"), "Reply");
        assert_eq!(without_mnemonic("Move to _Trash"), "Move to Trash");
        assert_eq!(without_mnemonic("work__notes"), "work_notes");
        assert_eq!(without_mnemonic("Export…"), "Export…");
        assert_eq!(without_mnemonic("trailing_"), "trailing");
        assert_eq!(without_mnemonic(""), "");
    }

    #[test]
    fn a_tooltip_gives_up_the_keys_at_the_end_of_it() {
        assert_eq!(
            split_shortcut("Archive (E or Ctrl+Alt+A)"),
            ("Archive", "E or Ctrl+Alt+A")
        );
        assert_eq!(split_shortcut("Search (/)"), ("Search", "/"));
        assert_eq!(split_shortcut("More Actions"), ("More Actions", ""));
        assert_eq!(split_shortcut(""), ("", ""));
    }
}
