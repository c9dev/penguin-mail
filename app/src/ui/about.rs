//! The About window: which Penguin Mail this is, who made it, where to read
//! about it, and a button that checks for a newer version and installs it.
//! libadwaita's own About dialog takes no widgets of ours, so this one draws
//! its main page the same way and adds the button.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use mailrs_domain::translate::{fill, gettext};

use crate::update::State;

pub(crate) const REPOSITORY: &str = "https://github.com/c9dev/penguin-mail";
pub(crate) const DONATE_URL: &str = "https://github.com/sponsors/g0shed";

/// The icon sets the app draws with, each under its licence. Font Awesome's
/// licence asks for its credit text to appear, so every row shows its set's
/// credit line.
fn credits_dialog() -> adw::Dialog {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Icon Sets"))
        .description(gettext(
            "Penguin Mail can draw its icons in these sets, each used under its own license.",
        ))
        .build();
    // Each set is a row that opens to its full licence text.
    let row = |title: &str, subtitle: String, text: String| {
        let expander = adw::ExpanderRow::builder()
            .title(title)
            .subtitle(glib::markup_escape_text(&subtitle))
            .build();
        if !text.is_empty() {
            let label = gtk::Label::builder()
                .label(text)
                .wrap(true)
                .selectable(true)
                .xalign(0.0)
                .margin_top(8)
                .margin_bottom(8)
                .margin_start(12)
                .margin_end(12)
                .build();
            label.add_css_class("caption");
            label.add_css_class("monospace");
            expander.add_row(
                &gtk::ListBoxRow::builder()
                    .activatable(false)
                    .child(&label)
                    .build(),
            );
        }
        group.add(&expander);
    };
    row(
        "Adwaita",
        "GNOME Project, LGPL-3.0-or-later or CC BY-SA 3.0".into(),
        String::new(),
    );
    for style in crate::icon_theme::bundled() {
        row(
            style.label,
            format!("{}. {}", style.licence, style.credit),
            crate::icon_theme::licence_text(style),
        );
    }
    let page = adw::PreferencesPage::new();
    page.add(&group);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&page));
    adw::Dialog::builder()
        .title(gettext("Credits"))
        .content_width(460)
        .content_height(560)
        .child(&view)
        .build()
}

/// The OS this build runs on, named in the About window's one-line
/// description. A proper noun: translators keep it as it is.
const OS_NAME: &str = if cfg!(target_os = "windows") {
    "Windows"
} else if cfg!(target_os = "macos") {
    "macOS"
} else {
    "Linux"
};

pub struct About {
    pub dialog: adw::Dialog,
    /// Holds the update button and the line under it. Hidden when this copy
    /// never updates: the demo and a cargo build.
    updates: gtk::Box,
    button: gtk::Button,
    label: gtk::Label,
    spinner: adw::Spinner,
    status: gtk::Label,
}

impl About {
    pub fn new(
        can_update: bool,
        store: &std::path::Path,
        kept_here: &[String],
        season: Option<mailrs_client::seasonal::Holiday>,
    ) -> Rc<About> {
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_top(12)
            .margin_bottom(24)
            .margin_start(24)
            .margin_end(24)
            .build();

        // The hatted mark in season, drawn from the same art as the tray's.
        let icon = match season {
            Some(holiday) => super::seasonal::icon_image(holiday, 128),
            None => gtk::Image::builder().icon_name(crate::APP_ID).build(),
        };
        icon.set_pixel_size(128);
        icon.set_margin_bottom(12);
        icon.add_css_class("icon-dropshadow");
        icon.set_accessible_role(gtk::AccessibleRole::Presentation);
        content.append(&icon);

        let name = gtk::Label::new(Some(&gettext("Penguin Mail")));
        name.add_css_class("title-1");
        name.set_wrap(true);
        content.append(&name);

        // A link, so the name opens the studio's site as the rows below
        // open theirs.
        let developer = gtk::Label::builder()
            .label(r#"<a href="https://pivotd.com">Pivotd</a>"#)
            .use_markup(true)
            .build();
        content.append(&developer);

        let version = gtk::Label::new(Some(&fill(
            &gettext("Version {version}"),
            &[("version", env!("CARGO_PKG_VERSION"))],
        )));
        version.add_css_class("dim-label");
        version.set_margin_top(6);
        content.append(&version);
        // A copy that dnf or a store updates has no update button, so it
        // says who updates it.
        if let Some(updater) = mailrs_client::packaging::BUILT_FOR.updated_by() {
            let updates = gtk::Label::new(Some(&updater.line()));
            updates.add_css_class("dim-label");
            updates.add_css_class("caption");
            content.append(&updates);
        }

        let comments = gtk::Label::builder()
            .label(fill(
                &gettext("Mail and calendar for {os}. Your mail stays on your computer."),
                &[("os", OS_NAME)],
            ))
            .wrap(true)
            .justify(gtk::Justification::Center)
            .max_width_chars(40)
            .margin_top(12)
            .build();
        content.append(&comments);

        // A POP3 account's mail lives only in the store, so About names the
        // file to back up and says whose mail it holds. The store runs in
        // WAL mode: while the app runs, a copy of this file alone can miss
        // the newest mail, so the line says to quit first.
        if !kept_here.is_empty() {
            // A path breaks only after a "/": broken anywhere, "mailrs."
            // and "db" landed on two lines and read as two names.
            let path = gtk::Label::builder()
                .label(path_markup(&store.display().to_string()))
                .use_markup(true)
                .selectable(true)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::Word)
                .justify(gtk::Justification::Center)
                .margin_top(12)
                .build();
            path.add_css_class("caption");
            path.add_css_class("monospace");
            content.append(&path);
            for line in kept_here {
                let label = gtk::Label::builder()
                    .label(line)
                    .wrap(true)
                    .justify(gtk::Justification::Center)
                    .max_width_chars(40)
                    .build();
                label.add_css_class("caption");
                label.add_css_class("dim-label");
                content.append(&label);
            }
        }

        let label = gtk::Label::new(Some(&gettext("Check for Updates")));
        let spinner = adw::Spinner::builder().visible(false).build();
        let inside = gtk::Box::builder()
            .spacing(8)
            .halign(gtk::Align::Center)
            .build();
        inside.append(&spinner);
        inside.append(&label);
        let button = gtk::Button::builder()
            .child(&inside)
            .halign(gtk::Align::Center)
            .build();
        button.add_css_class("pill");
        let status = gtk::Label::builder()
            .wrap(true)
            .justify(gtk::Justification::Center)
            .visible(false)
            .build();
        status.add_css_class("dim-label");
        status.add_css_class("caption");
        let updates = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_top(18)
            .visible(can_update)
            .build();
        updates.append(&button);
        updates.append(&status);
        content.append(&updates);

        // The dialog does not exist yet; the Credits row opens over it.
        let dialog_slot: Rc<glib::WeakRef<adw::Dialog>> = Rc::default();
        let links = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .margin_top(24)
            .build();
        links.add_css_class("boxed-list");
        let link = |title: String, subtitle: Option<&str>, uri: String| {
            let row = adw::ActionRow::builder()
                .title(title)
                .activatable(true)
                .build();
            if let Some(subtitle) = subtitle {
                row.set_subtitle(subtitle);
            }
            row.add_suffix(&gtk::Image::from_icon_name("adw-external-link-symbolic"));
            row.connect_activated(move |row| {
                let window = row.root().and_downcast::<gtk::Window>();
                gtk::UriLauncher::new(&uri).launch(
                    window.as_ref(),
                    None::<&gtk::gio::Cancellable>,
                    |_| {},
                );
            });
            links.append(&row);
        };
        link(
            gettext("What's New"),
            None,
            format!("{REPOSITORY}/blob/main/CHANGELOG.md"),
        );
        link(gettext("Website"), None, REPOSITORY.into());
        link(gettext("Donate"), None, DONATE_URL.into());
        link(
            gettext("Report a Problem"),
            None,
            format!("{REPOSITORY}/issues/new/choose"),
        );
        let credits = adw::ActionRow::builder()
            .title(gettext("Credits"))
            .subtitle(gettext("Icon sets and their licenses"))
            .activatable(true)
            .build();
        credits.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let about = dialog_slot.clone();
        credits.connect_activated(move |_| {
            if let Some(parent) = about.upgrade() {
                credits_dialog().present(Some(&parent));
            }
        });
        links.append(&credits);
        link(
            gettext("License"),
            Some("GPL-3.0-or-later"),
            format!("{REPOSITORY}/blob/main/LICENSE"),
        );
        content.append(&links);

        let header = adw::HeaderBar::builder().show_title(false).build();
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .child(&content)
                .build(),
        ));
        let dialog = adw::Dialog::builder()
            .title(gettext("About Penguin Mail"))
            .content_width(380)
            .child(&view)
            .build();

        dialog_slot.set(Some(&dialog));
        Rc::new(About {
            dialog,
            updates,
            button,
            label,
            spinner,
            status,
        })
    }

    /// Puts the update button and the line under it in step with where an
    /// update stands. The button runs an app action, as the banner's does.
    pub fn show_update(&self, state: &State) {
        if !self.updates.is_visible() {
            return;
        }
        let version = |v: &crate::update::version::Version| v.to_string();
        let (label, action, busy, suggested, status) = match state {
            State::Idle => (
                gettext("Check for Updates"),
                Some("app.check-for-updates"),
                false,
                false,
                None,
            ),
            State::Checking => (gettext("Checking…"), None, true, false, None),
            State::Current => (
                gettext("Check for Updates"),
                Some("app.check-for-updates"),
                false,
                false,
                Some(gettext("Penguin Mail is up to date")),
            ),
            State::Unreachable => (
                gettext("Check for Updates"),
                Some("app.check-for-updates"),
                false,
                false,
                Some(gettext(
                    "Could not reach GitHub. Check your connection and try again.",
                )),
            ),
            State::Available(release) => (
                fill(
                    &gettext("Install {version}"),
                    &[("version", &version(&release.version))],
                ),
                Some("app.install-update"),
                false,
                true,
                Some(fill(
                    &gettext("Version {version} is available"),
                    &[("version", &version(&release.version))],
                )),
            ),
            State::Installing(v) => (
                gettext("Installing…"),
                None,
                true,
                false,
                Some(fill(
                    &gettext("Installing version {version}"),
                    &[("version", &version(v))],
                )),
            ),
            State::Installed(v) => (
                gettext("Restart to Update"),
                Some("app.restart-for-update"),
                false,
                true,
                Some(fill(
                    &gettext("Version {version} is installed"),
                    &[("version", &version(v))],
                )),
            ),
            State::Failed { version: v, .. } => (
                gettext("Show Log"),
                Some("app.update-log"),
                false,
                false,
                Some(fill(
                    &gettext("The update to {version} failed"),
                    &[("version", &version(v))],
                )),
            ),
        };
        self.label.set_label(&label);
        // The label sits inside a box, which a screen reader does not read
        // as the button's name.
        crate::ui::name(&self.button, &label);
        self.button.set_action_name(action);
        // A button with no action is insensitive, which is what a check or
        // an install in progress wants.
        self.button.set_sensitive(action.is_some());
        self.spinner.set_visible(busy);
        if suggested {
            self.button.add_css_class("suggested-action");
        } else {
            self.button.remove_css_class("suggested-action");
        }
        match status {
            Some(text) => {
                self.status.set_label(&text);
                self.status.set_visible(true);
            }
            None => self.status.set_visible(false),
        }
    }
}

/// `path` as Pango markup that lets a line break only after a "/". Each
/// name between separators goes in a span that forbids breaks inside
/// it, so "mailrs.db" or "penguin-mail" never splits, and the label's
/// text, the one a selection copies, stays the path itself. The
/// separators stay outside the spans: GTK merges touching spans that
/// forbid breaks into one, which forbade every break in the path.
fn path_markup(path: &str) -> String {
    path.split('/')
        .map(|name| match name {
            "" => String::new(),
            name => format!(
                "<span allow_breaks=\"false\">{}</span>",
                gtk::glib::markup_escape_text(name)
            ),
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::path_markup;

    #[test]
    fn a_path_may_break_only_after_a_separator() {
        assert_eq!(
            path_markup("/tmp/penguin-mail-demo/mailrs.db"),
            "/<span allow_breaks=\"false\">tmp</span>\
             /<span allow_breaks=\"false\">penguin-mail-demo</span>\
             /<span allow_breaks=\"false\">mailrs.db</span>"
        );
    }

    #[test]
    fn a_path_is_escaped_for_markup() {
        assert_eq!(
            path_markup("/home/r&d/<x>"),
            "/<span allow_breaks=\"false\">home</span>\
             /<span allow_breaks=\"false\">r&amp;d</span>\
             /<span allow_breaks=\"false\">&lt;x&gt;</span>"
        );
    }

    #[test]
    fn a_path_keeps_every_separator_once() {
        assert_eq!(
            path_markup("a//b/"),
            "<span allow_breaks=\"false\">a</span>//<span allow_breaks=\"false\">b</span>/"
        );
    }
}
