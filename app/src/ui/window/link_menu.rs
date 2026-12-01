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
    let href = href.trim();
    let url = Url::parse(href).ok()?;
    let entry = |label: String, action, text: &str| Entry {
        label,
        action,
        text: text.to_string(),
    };
    if url.scheme() == "mailto" {
        let address = mailto_address(&url)?;
        return Some((
            address.clone(),
            vec![entry(
                gettext("Copy Address"),
                "win.link-copy-address",
                &address,
            )],
        ));
    }
    let (site, clean) = trackers::web_link(&url)?;
    let mut items = vec![entry(gettext("Copy Link"), "win.link-copy", href)];
    if let Some(clean) = clean {
        items.push(entry(
            gettext("Copy Link Without Trackers"),
            "win.link-copy-clean",
            &clean,
        ));
    }
    Some((site.to_string(), items))
}

fn mailto_address(url: &Url) -> Option<String> {
    let decode = |raw: &str| {
        let bytes = gtk::glib::Uri::unescape_bytes(raw, None).ok()?;
        let text = std::str::from_utf8(&bytes).ok()?.trim();
        (!text.is_empty() && !link_safety::has_hidden(text)).then(|| text.to_owned())
    };
    decode(url.path()).or_else(|| {
        url.query()?.split('&').find_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            k.eq_ignore_ascii_case("to").then(|| decode(v)).flatten()
        })
    })
}

impl MainWindow {
    /// Opens the menu for `href` at the point the reader asked from, falling
    /// back to the message menu when `href` is not a usable web or mail link.
    pub(super) fn open_link_menu(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        message_id: &str,
        href: &str,
        x: f64,
        y: f64,
    ) {
        let Some((heading, items)) = entries(href) else {
            self.open_message_menu(view, message_id, x, y);
            return;
        };
        let section = gio::Menu::new();
        for item in items {
            let entry = gio::MenuItem::new(Some(&item.label), None);
            entry.set_action_and_target_value(Some(item.action), Some(&item.text.to_variant()));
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
            .settings_with(|s| s.remove_trackers)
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
        let (_, items) = entries("https://example.com/read?id=1&utm_source=news").unwrap();
        assert_eq!(
            items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(),
            ["Copy Link", "Copy Link Without Trackers"]
        );
        assert_eq!(
            items[0].text,
            "https://example.com/read?id=1&utm_source=news"
        );
        assert_eq!(items[1].text, "https://example.com/read?id=1");
    }

    #[test]
    fn a_mail_link_copies_its_decoded_address_and_rejects_empty_or_control_chars() {
        let (heading, items) = entries("mailto:ann%40example.com?subject=Hi").unwrap();
        assert_eq!(heading, "ann@example.com");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "Copy Address");
        assert_eq!(items[0].text, "ann@example.com");

        let (heading, items) = entries("mailto:?to=bob+news%40example.com&subject=Hi").unwrap();
        assert_eq!(heading, "bob+news@example.com");
        assert_eq!(items[0].text, "bob+news@example.com");

        let (heading, items) = entries("mailto:%20?to=bob%40example.com").unwrap();
        assert_eq!(heading, "bob@example.com");
        assert_eq!(items[0].text, "bob@example.com");

        let (heading, items) = entries("mailto:%FF?to=bob%40example.com").unwrap();
        assert_eq!(heading, "bob@example.com");
        assert_eq!(items[0].text, "bob@example.com");

        let (heading, items) = entries("mailto:?to=%FF&to=bob%40example.com").unwrap();
        assert_eq!(heading, "bob@example.com");
        assert_eq!(items[0].text, "bob@example.com");

        let (heading, items) = entries("mailto:%C3%28@example.com?to=bob%40example.com").unwrap();
        assert_eq!(heading, "bob@example.com");
        assert_eq!(items[0].text, "bob@example.com");

        assert!(entries("mailto:?subject=Hi").is_none());
        assert!(entries("mailto:%20").is_none());
        assert!(entries("mailto:%FF").is_none());
        assert!(entries("mailto:").is_none());
        assert!(entries("mailto:ann%0a@example.com").is_none());
    }

    #[test]
    fn ip_address_link_uses_full_host_as_heading() {
        let (heading, _) = entries("http://192.168.0.1/status").unwrap();
        assert_eq!(heading, "192.168.0.1");
    }

    #[test]
    fn other_links_get_no_menu() {
        assert!(entries("javascript:alert(1)").is_none());
        assert!(entries("ftp://example.com/").is_none());
    }
}
