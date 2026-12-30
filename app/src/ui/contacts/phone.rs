//! Hand a contact's number to the desktop. The chosen app owns the call
//! or message, so Penguin Mail never needs access to a paired device.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use mailrs_client::contacts::{page, phone::Action};
use mailrs_client::packaging::{BUILT_FOR, Packaging};
use mailrs_domain::translate::{fill, gettext};

use super::{Contacts, parts};

#[derive(Default)]
pub(super) struct Buttons {
    rows: Vec<Row>,
}

struct Row {
    buttons: glib::WeakRef<gtk::Box>,
    actions: Vec<Action>,
    label: String,
}

impl Buttons {
    pub fn row(
        &mut self,
        contacts: &Rc<Contacts>,
        line: &page::Line,
        actions: Vec<Action>,
    ) -> gtk::Box {
        let buttons = gtk::Box::builder().spacing(12).build();
        let row = Row {
            buttons: buttons.downgrade(),
            actions,
            label: fill(&gettext("Message {number}"), &[("number", &line.text)]),
        };
        row.draw(contacts, &contacts.phone_apps.borrow());
        self.rows.push(row);
        parts::line(
            Some("phone"),
            &line.text,
            &line.sub,
            Some(buttons.upcast_ref()),
        )
    }

    /// Check once per scheme, without passing a number. Keep the buttons
    /// and keyboard focus in place when the answer has not changed.
    pub fn show_available(self, contacts: &Rc<Contacts>) {
        if self.rows.is_empty() {
            return;
        }
        // Compare with what these rows drew. Another page's lookup can
        // finish first and change the cache while we wait.
        let drawn = contacts.phone_apps.borrow().clone();
        let contacts = Rc::downgrade(contacts);
        glib::spawn_future_local(async move {
            let apps = handlers().await;
            let Some(contacts) = contacts.upgrade() else {
                return;
            };
            if apps != drawn && self.rows.iter().any(|row| row.buttons.upgrade().is_some()) {
                for row in self.rows {
                    row.draw(&contacts, &apps);
                }
                contacts.phone_apps.replace(apps);
            }
        });
    }
}

impl Row {
    fn draw(&self, contacts: &Rc<Contacts>, apps: &[&str]) {
        let Some(buttons) = self.buttons.upgrade() else {
            return;
        };
        while let Some(child) = buttons.first_child() {
            buttons.remove(&child);
        }
        let (messages, call) = available(&self.actions, apps);
        match messages.as_slice() {
            [] => (),
            [one] => buttons.append(&direct(contacts, "chat", one)),
            many => buttons.append(&menu(contacts, &self.label, many)),
        }
        if let Some(call) = call {
            buttons.append(&direct(contacts, "phone", call));
        }
    }
}

fn available<'a>(actions: &'a [Action], apps: &[&str]) -> (Vec<&'a Action>, Option<&'a Action>) {
    let mut messages = Vec::new();
    let mut call = None;
    for action in actions {
        if let Some((scheme, _)) = action.uri.split_once(':')
            && apps.contains(&scheme)
        {
            if action.menu_item.is_some() {
                messages.push(action);
            } else {
                call = Some(action);
            }
        }
    }
    (messages, call)
}

fn direct(contacts: &Rc<Contacts>, icon: &str, action: &Action) -> gtk::Button {
    let button = parts::icon_button(icon, &action.label, &[]);
    let weak = Rc::downgrade(contacts);
    let action = action.clone();
    button.connect_clicked(move |button| launch(&weak, button, &action));
    button
}

fn menu(contacts: &Rc<Contacts>, label: &str, messages: &[&Action]) -> gtk::MenuButton {
    let menu = gio::Menu::new();
    let group = gio::SimpleActionGroup::new();
    let button = gtk::MenuButton::builder()
        .child(&parts::icon("chat"))
        .tooltip_text(label)
        .valign(gtk::Align::Center)
        .css_classes(["cts-iconbtn"])
        .build();
    for (index, &message) in messages.iter().enumerate() {
        let name = format!("app{index}");
        menu.append(
            message.menu_item.as_deref(),
            Some(&format!("message.{name}")),
        );
        let item = gio::SimpleAction::new(&name, None);
        let weak = Rc::downgrade(contacts);
        let anchor = button.downgrade();
        let message = message.clone();
        item.connect_activate(move |_, _| {
            if let Some(button) = anchor.upgrade() {
                launch(&weak, &button, &message);
            }
        });
        group.add_action(&item);
    }
    button.insert_action_group("message", Some(&group));
    button.set_menu_model(Some(&menu));
    crate::ui::name(&button, label);
    crate::ui::name_menu_items_of(&button);
    button
}

fn launch(contacts: &std::rc::Weak<Contacts>, button: &impl IsA<gtk::Widget>, action: &Action) {
    let window = button.root().and_downcast::<gtk::Window>();
    let weak = contacts.clone();
    let failure = action.failure.clone();
    gtk::UriLauncher::new(&action.uri).launch(
        window.as_ref(),
        gio::Cancellable::NONE,
        move |result| {
            if let Err(error) = result
                && !error.matches(gtk::DialogError::Dismissed)
                && !error.matches(gtk::DialogError::Cancelled)
                && let Some(view) = weak.upgrade()
                && view.page.is_mapped()
            {
                view.tell(&failure, None);
            }
        },
    );
}

async fn handlers() -> Vec<&'static str> {
    const SCHEMES: [&str; 4] = ["sms", "tg", "whatsapp", "tel"];
    let sandboxed = matches!(BUILT_FOR, Packaging::Flatpak | Packaging::Snap);
    let portal = if sandboxed {
        let Ok(portal) = gio::DBusProxy::for_bus_future(
            gio::BusType::Session,
            gio::DBusProxyFlags::DO_NOT_CONNECT_SIGNALS,
            None,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.OpenURI",
        )
        .await
        else {
            return Vec::new();
        };
        match portal
            .cached_property("version")
            .and_then(|v| v.get::<u32>())
        {
            // Older portals can launch links but cannot report handlers.
            // Keep the original SMS and call buttons without guessing apps.
            Some(1..=4) => return vec!["sms", "tel"],
            Some(5..) => Some(portal),
            _ => return Vec::new(),
        }
    } else {
        None
    };
    futures::future::join_all(SCHEMES.map(|scheme| {
        let portal = &portal;
        async move {
            let found = match portal {
                Some(portal) => supported(portal, scheme).await,
                None => gio::AppInfo::default_for_uri_scheme_future(scheme)
                    .await
                    .is_ok(),
            };
            found.then_some(scheme)
        }
    }))
    .await
    .into_iter()
    .flatten()
    .collect()
}

async fn supported(portal: &gio::DBusProxy, scheme: &str) -> bool {
    let options = glib::VariantDict::new(None);
    portal
        .call_future(
            "SchemeSupported",
            Some(&(scheme, options).to_variant()),
            gio::DBusCallFlags::NONE,
            3000,
        )
        .await
        .is_ok_and(|reply| reply.get::<(bool,)>() == Some((true,)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_available_messengers_share_the_button() {
        let line = page::Line {
            icon: page::Icon::Phone,
            text: "+1 202 555 0142".into(),
            sub: String::new(),
            tip: None,
            link: None,
        };
        let actions = line.phone_actions().unwrap();
        for (apps, expected, call) in [
            (vec![], vec![], false),
            (vec!["tel"], vec![], true),
            (vec!["sms", "tel"], vec!["sms"], true),
            (vec!["tg"], vec!["tg"], false),
            (vec!["whatsapp", "tel"], vec!["whatsapp"], true),
            (vec!["whatsapp", "tg"], vec!["tg", "whatsapp"], false),
            (
                vec!["sms", "tg", "whatsapp", "tel"],
                vec!["sms", "tg", "whatsapp"],
                true,
            ),
        ] {
            let (messages, phone) = available(&actions, &apps);
            let schemes: Vec<_> = messages
                .iter()
                .map(|a| a.uri.split_once(':').unwrap().0)
                .collect();
            assert_eq!(schemes, expected);
            assert_eq!(phone.is_some(), call);
        }
    }
}
