//! Phone actions on a contact. Only a visible card watches KDE Connect.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::glib;
use mailrs_client::contacts::page;
use mailrs_domain::translate::{fill, gettext};

use super::{Contacts, parts};

mod kde;
use kde::{Action, Phone};

#[derive(Default)]
pub(super) struct Buttons {
    phones: Rc<RefCell<Vec<Phone>>>,
    buttons: Vec<(gtk::Button, Action)>,
}

impl Buttons {
    pub fn row(&mut self, contacts: &Rc<Contacts>, line: &page::Line, number: &str) -> gtk::Box {
        let row = parts::line(Some("phone"), &line.text, &line.sub, None);
        for (action, icon, label) in [
            (Action::Sms, "chat", gettext("Write an SMS to {number}")),
            (
                Action::Dial,
                "phone",
                gettext("Open {number} in the phone dialer"),
            ),
        ] {
            let spoken = fill(&label, &[("number", &line.text)]);
            let button = parts::icon_button(icon, &spoken, &[]);
            button.set_visible(false);
            let phones = self.phones.clone();
            let weak = Rc::downgrade(contacts);
            let number = number.to_owned();
            button.connect_clicked(move |_| {
                let available: Vec<_> = phones
                    .borrow()
                    .iter()
                    .filter(|phone| phone.supports(action))
                    .cloned()
                    .collect();
                if !available.is_empty() {
                    glib::spawn_future_local(perform(
                        weak.clone(),
                        available,
                        number.clone(),
                        action,
                    ));
                }
            });
            row.append(&button);
            self.buttons.push((button, action));
        }
        row
    }

    pub fn watch(self, body: &gtk::Box) {
        if self.buttons.is_empty() {
            return;
        }
        let task = Rc::new(RefCell::new(None::<glib::JoinHandle<()>>));
        let running = task.clone();
        body.connect_map(move |_| {
            let buttons = self.buttons.clone();
            let phones = self.phones.clone();
            let handle = glib::spawn_future_local(kde::watch(move |found| {
                for (button, action) in &buttons {
                    button.set_visible(found.iter().any(|phone| phone.supports(*action)));
                }
                phones.replace(found);
            }));
            running.replace(Some(handle));
        });
        body.connect_unmap(move |_| {
            if let Some(handle) = task.take() {
                handle.abort();
            }
        });
    }
}

async fn perform(contacts: Weak<Contacts>, phones: Vec<Phone>, number: String, action: Action) {
    let Some(parent) = contacts.upgrade().map(|view| view.page.clone()) else {
        return;
    };
    let mut selected = 0;
    let mut draft = String::new();
    let mut failed = false;
    loop {
        if !parent.is_mapped() {
            return;
        }
        if action == Action::Sms || phones.len() > 1 {
            let Some((index, text)) =
                compose(&parent, &phones, selected, &number, action, &draft, failed).await
            else {
                return;
            };
            selected = index;
            draft = text;
        }
        let phone = &phones[selected];
        let message = (action == Action::Sms).then_some(draft.as_str());
        let accepted = kde::request(phone, &number, message).await;
        if !accepted && action == Action::Sms {
            failed = true;
            continue;
        }
        let words = match (accepted, action) {
            (true, Action::Sms) => gettext("Passed the SMS to KDE Connect for {phone}"),
            (true, Action::Dial) => gettext("Sent the number to {phone}"),
            (false, _) => gettext("Could not open the dialer on {phone}"),
        };
        if let Some(view) = contacts.upgrade()
            && view.page.is_mapped()
        {
            view.tell(&fill(&words, &[("phone", &phone.name)]), None);
        }
        return;
    }
}

async fn compose(
    parent: &gtk::Widget,
    phones: &[Phone],
    selected: usize,
    number: &str,
    action: Action,
    draft: &str,
    failed: bool,
) -> Option<(usize, String)> {
    let (heading, go) = match action {
        Action::Sms => (gettext("SMS to {number}"), gettext("Send SMS")),
        Action::Dial => (
            gettext("Open {number} on which phone?"),
            gettext("Open Dialer"),
        ),
    };
    let dialog = adw::AlertDialog::builder()
        .heading(fill(&heading, &[("number", number)]))
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &gettext("Cancel"));
    dialog.add_response("go", &go);
    dialog.set_response_appearance("go", adw::ResponseAppearance::Suggested);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let names: Vec<_> = phones.iter().map(|phone| phone.name.as_str()).collect();
    let picker = gtk::DropDown::from_strings(&names);
    if phones.len() > 1 {
        super::super::name(&picker, &gettext("Phone"));
        picker.set_selected(selected as u32);
        content.append(&picker);
    } else {
        dialog.set_body(&fill(&gettext("Via {phone}"), &[("phone", names[0])]));
    }
    dialog.set_extra_child(Some(&content));
    let buffer = gtk::TextBuffer::default();
    if action == Action::Sms {
        let editor = gtk::TextView::builder()
            .buffer(&buffer)
            .wrap_mode(gtk::WrapMode::WordChar)
            .accepts_tab(false)
            .css_classes(["cts-notes"])
            .build();
        super::super::name(&editor, &gettext("SMS message"));
        let scroll = gtk::ScrolledWindow::builder()
            .min_content_height(110)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&editor)
            .build();
        content.append(&scroll);
        if failed {
            content.append(&parts::label(
                &gettext("KDE Connect did not confirm the request. Check your phone before sending again."),
                &["error"],
            ));
        }
        dialog.set_response_enabled("go", false);
        let weak = dialog.downgrade();
        buffer.connect_changed(move |buffer| {
            if let Some(dialog) = weak.upgrade() {
                dialog.set_response_enabled(
                    "go",
                    !buffer
                        .text(&buffer.start_iter(), &buffer.end_iter(), false)
                        .trim()
                        .is_empty(),
                );
            }
        });
        buffer.set_text(draft);
        dialog.set_focus(Some(&editor));
    }
    if dialog.choose_future(Some(parent)).await != "go" {
        return None;
    }
    let index = picker.selected() as usize;
    phones.get(index)?;
    Some((
        index,
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .to_string(),
    ))
}
