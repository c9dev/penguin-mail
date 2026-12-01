//! The menu a link inside a message body opens.
//!
//! A web link names its destination site, as the link preview does, and
//! offers to copy the address, plus a copy without tracking parameters when
//! it has any. A mail link offers to copy its address. [`entries`] decides
//! what the menu holds with no widget in sight; the actions are in
//! [`MESSAGE_ACTIONS`](super::shortcuts::MESSAGE_ACTIONS).

use std::rc::Rc;

use gtk::gio;
use gtk::prelude::*;
use mailrs_client::{link_safety, trackers};
use mailrs_domain::translate::gettext;
use url::Url;

use super::MainWindow;
use crate::ui::conversation::ConversationView;

/// One item: its words, the action it runs and the text that action gets.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Entry {
    pub label: String,
    pub action: &'static str,
    pub text: String,
}

/// The heading and items for `href`, or nothing when it is no web or mail link.
pub(super) fn entries(href: &str) -> Option<(String, Vec<Entry>)> {
    let site = link_safety::inspect(href, "")?.site;
    let url = Url::parse(href).ok()?;
    let entry = |label: String, action, text: &str| Entry {
        label,
        action,
        text: text.to_string(),
    };
    let items = if url.scheme() == "mailto" {
        let address = gtk::glib::Uri::unescape_string(url.path(), None)?;
        vec![entry(
            gettext("Copy Address"),
            "link-copy-address",
            &address,
        )]
    } else {
        let mut items = vec![entry(gettext("Copy Link"), "link-copy", href)];
        if trackers::strip(href).is_some() {
            items.push(entry(
                gettext("Copy Link Without Trackers"),
                "link-copy-clean",
                href,
            ));
        }
        items
    };
    Some((site, items))
}

impl MainWindow {
    /// Opens the menu for `href` at the point the reader asked from.
    pub(super) fn open_link_menu(&self, view: &Rc<ConversationView>, href: &str, x: f64, y: f64) {
        let Some((heading, items)) = entries(href) else {
            return;
        };
        let section = gio::Menu::new();
        for item in items {
            let entry = gio::MenuItem::new(Some(&item.label), None);
            entry.set_action_and_target_value(
                Some(&format!("win.{}", item.action)),
                Some(&item.text.to_variant()),
            );
            section.append_item(&entry);
        }
        let menu = gio::Menu::new();
        menu.append_section(Some(&heading), &section);
        view.popup_message_menu(&menu, x, y);
    }

    /// Copies `text` and says so.
    pub(super) fn copy_link_text(&self, view: &ConversationView, text: &str, said: &str) {
        view.page.clipboard().set_text(text);
        self.toast(said);
    }

    /// Opens a web link the reader clicked, without its tracking
    /// parameters when the preference asks for that.
    pub(super) fn open_link(&self, view: &ConversationView, href: &str) {
        let stripped = self
            .settings()
            .remove_trackers
            .then(|| trackers::strip(href))
            .flatten();
        let window = view.page.root().and_downcast::<gtk::Window>();
        gtk::UriLauncher::new(stripped.as_deref().unwrap_or(href)).launch(
            window.as_ref(),
            gio::Cancellable::NONE,
            |_| {},
        );
    }
}

#[cfg(test)]
mod tests {
    use super::entries;

    fn labels(href: &str) -> Vec<String> {
        entries(href)
            .map(|(_, items)| items.into_iter().map(|item| item.label).collect())
            .unwrap_or_default()
    }

    #[test]
    fn a_web_link_names_its_site_and_offers_a_copy() {
        let (heading, _) = entries("https://www.example.com/read?id=1").unwrap();
        assert_eq!(heading, "example.com");
        assert_eq!(labels("https://www.example.com/read?id=1"), ["Copy Link"]);
    }

    #[test]
    fn a_tracked_link_also_offers_a_clean_copy() {
        assert_eq!(
            labels("https://example.com/read?utm_source=news"),
            ["Copy Link", "Copy Link Without Trackers"]
        );
    }

    #[test]
    fn a_mail_link_copies_its_address() {
        let (_, items) = entries("mailto:ann%40example.com?subject=Hi").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "Copy Address");
        assert_eq!(items[0].text, "ann@example.com");
    }

    #[test]
    fn other_links_get_no_menu() {
        assert!(entries("javascript:alert(1)").is_none());
        assert!(entries("ftp://example.com/").is_none());
    }
}
