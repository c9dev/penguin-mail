//! Hand a contact's number to the desktop. The chosen app owns the call
//! or message, so Penguin Mail never needs access to a paired device.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use mailrs_client::contacts::page;
use mailrs_client::packaging::{BUILT_FOR, Packaging};
use mailrs_domain::translate::{fill, gettext};

use super::{Contacts, parts};

#[derive(Default)]
pub(super) struct Buttons {
    sms: Vec<glib::WeakRef<gtk::Button>>,
    tel: Vec<glib::WeakRef<gtk::Button>>,
}

impl Buttons {
    pub fn row(&mut self, contacts: &Rc<Contacts>, line: &page::Line, number: &str) -> gtk::Box {
        let row = parts::line(Some("phone"), &line.text, &line.sub, None);
        let (sms, tel) = contacts.phone_apps.get();
        for (scheme, shown, buttons, icon, label) in [
            (
                "sms",
                sms,
                &mut self.sms,
                "chat",
                gettext("Write an SMS to {number}"),
            ),
            ("tel", tel, &mut self.tel, "phone", gettext("Call {number}")),
        ] {
            let spoken = fill(&label, &[("number", &line.text)]);
            let button = parts::icon_button(icon, &spoken, &[]);
            button.set_visible(shown);
            let uri = format!("{scheme}:{number}");
            let weak = Rc::downgrade(contacts);
            button.connect_clicked(move |button| {
                let window = button.root().and_downcast::<gtk::Window>();
                let weak = weak.clone();
                gtk::UriLauncher::new(&uri).launch(
                    window.as_ref(),
                    gio::Cancellable::NONE,
                    move |result| {
                        if let Err(error) = result
                            && !error.matches(gtk::DialogError::Dismissed)
                            && !error.matches(gtk::DialogError::Cancelled)
                            && let Some(view) = weak.upgrade()
                            && view.page.is_mapped()
                        {
                            let message = match scheme {
                                "sms" => gettext("Could not open the messaging app."),
                                _ => gettext("Could not open the calling app."),
                            };
                            view.tell(&message, None);
                        }
                    },
                );
            });
            buttons.push(button.downgrade());
            row.append(&button);
        }
        row
    }

    /// Check once per scheme, even if the person has several numbers. The
    /// pane is drawn again often, so `contacts` keeps the last answer and
    /// the buttons, and the focus on one, stay in place meanwhile.
    pub fn show_available(self, contacts: &Rc<Contacts>) {
        if self.sms.is_empty() && self.tel.is_empty() {
            return;
        }
        let contacts = Rc::downgrade(contacts);
        glib::spawn_future_local(async move {
            let (sms, tel) = handlers().await;
            if let Some(contacts) = contacts.upgrade() {
                contacts.phone_apps.set((sms, tel));
            }
            for (show, buttons) in [(sms, self.sms), (tel, self.tel)] {
                for button in buttons.iter().filter_map(glib::WeakRef::upgrade) {
                    button.set_visible(show);
                }
            }
        });
    }
}

async fn handlers() -> (bool, bool) {
    // A sandbox hides the apps installed outside it, so there the portal
    // is asked instead.
    if !matches!(BUILT_FOR, Packaging::Flatpak | Packaging::Snap) {
        let (sms, tel) = futures::join!(
            gio::AppInfo::default_for_uri_scheme_future("sms"),
            gio::AppInfo::default_for_uri_scheme_future("tel"),
        );
        return (sms.is_ok(), tel.is_ok());
    }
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
        return (false, false);
    };
    match portal
        .cached_property("version")
        .and_then(|v| v.get::<u32>())
    {
        // Older portals can open links but cannot report handlers. Let
        // the person try either action and report a failure on launch.
        Some(1..=4) => (true, true),
        Some(5..) => futures::join!(supported(&portal, "sms"), supported(&portal, "tel")),
        _ => (false, false),
    }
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
