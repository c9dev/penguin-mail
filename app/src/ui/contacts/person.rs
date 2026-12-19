//! The person pane: a person, a correspondent, a pair to merge or link.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_domain::{Account, AccountId};
use mailrs_store::address_book::{self, Contact, Link};

use super::people::{phone_of, sub_of};
use super::{Contacts, List, Pane, RowKind, UndoRun, ops, parts};
use mailrs_client::contacts::page;
use mailrs_client::format::account_label;
use mailrs_client::settings::Change;

fn short(account: AccountId) -> String {
    account_label(account).short
}

fn date_of(ts: i64) -> String {
    let today = chrono::Local::now().date_naive();
    mailrs_client::format::local(ts)
        .map(|d| mailrs_client::format::short_date(d.date_naive(), today))
        .unwrap_or_default()
}

/// A column that scrolls under a fixed header.
fn scrolled(body: &gtk::Box) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(body)
        .build()
}

pub(super) fn body_box() -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["cts-pbody"])
        .build()
}

impl Contacts {
    /// A photo avatar for `contact`, with initials until the file reads.
    pub(super) fn photo_avatar(
        &self,
        name: &str,
        size: i32,
        contact: Option<&Contact>,
    ) -> gtk::Widget {
        let holder = gtk::Box::builder()
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .build();
        holder.append(&parts::avatar(name, size, None));
        if let (Some(app), Some(file), Some(contact)) = (
            self.app.upgrade(),
            contact.and_then(|c| c.photo_file.clone()),
            contact,
        ) {
            // A photo opens large, from a click or the keyboard.
            let button = gtk::Button::builder()
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Center)
                .css_classes(["cts-go", "cts-photo"])
                .build();
            let (shown, app_weak) = (contact.clone(), Rc::downgrade(&app));
            button.connect_clicked(move |b| {
                if let Some(app) = app_weak.upgrade() {
                    super::photo::view(b.upcast_ref(), &shown, &app);
                }
            });
            button.set_cursor_from_name(Some("pointer"));
            super::super::name(&button, &gettext("View Photo"));
            button.set_child(Some(&holder));
            let path = app.core.contacts().photo_dir().join(file);
            let (weak, name) = (holder.downgrade(), name.to_string());
            glib::spawn_future_local(async move {
                if let Some(texture) = super::photo::read(&path).await
                    && let Some(holder) = weak.upgrade()
                {
                    while let Some(child) = holder.first_child() {
                        holder.remove(&child);
                    }
                    holder.append(&parts::avatar(&name, size, Some(&texture)));
                }
            });
            return button.upcast();
        }
        holder.upcast()
    }

    /// Draws the person pane for what is selected. A redraw of the same
    /// pane, after a switch or a button in it, keeps the keyboard there.
    pub(super) fn show_pane(self: &Rc<Self>) {
        let holder = self.pane.upcast_ref::<gtk::Widget>();
        let at = parts::focus_path(holder);
        self.show_pane_now();
        parts::refocus(holder, at);
    }

    fn show_pane_now(self: &Rc<Self>) {
        while let Some(child) = self.pane.first_child() {
            self.pane.remove(&child);
        }
        *self.new_message.borrow_mut() = None;
        // A new pane fades in. The two classes name the same fade, so
        // swapping them starts it again. GTK runs no animation when the
        // user has turned animations off.
        let (on, off) = if self.pane.has_css_class("cts-fade-a") {
            ("cts-fade-b", "cts-fade-a")
        } else {
            ("cts-fade-a", "cts-fade-b")
        };
        self.pane.remove_css_class(off);
        self.pane.add_css_class(on);
        let (pane, kind, list) = {
            let state = self.state.borrow();
            let kind = state
                .selected
                .as_ref()
                .and_then(|id| state.rows.iter().find(|r| &r.id == id))
                .map(|r| (r.kind, r.id.clone()));
            (
                state.pane.clone().unwrap_or(Pane::View),
                kind,
                state.list.clone().unwrap_or(List::All),
            )
        };
        // A search that matches nobody keeps both columns, so the field
        // being typed in does not jump to the window's full width.
        let list_only = match &pane {
            Pane::View => kind.is_none() && self.state.borrow().query.is_empty(),
            _ => false,
        };
        self.nav
            .set_max_sidebar_width(if list_only { 10_000.0 } else { 320.0 });
        self.nav
            .set_sidebar_width_fraction(if list_only { 1.0 } else { 0.3 });
        self.nav.set_min_sidebar_width(320.0);
        self.pane.set_visible(!list_only);
        match pane {
            Pane::Edit(contact) => self.edit_pane(*contact),
            Pane::New => self.new_pane(),
            Pane::View => match kind {
                // A search that matches nobody leaves the pane empty but
                // keeps the window's buttons.
                None if !list_only => {
                    let head = gtk::Box::builder().css_classes(["cts-phead"]).build();
                    head.append(&gtk::Box::builder().hexpand(true).build());
                    head.append(&parts::window_controls());
                    self.pane.append(&head);
                }
                None => {}
                Some((RowKind::Person(i), id)) => self.person_pane(i, &id, &list),
                Some((RowKind::Merge(i), id)) => self.merge_pane(i, &id),
                Some((RowKind::Pair(i), id)) => self.link_pane(i, &id),
                Some((RowKind::Mail(i), _)) => self.from_pane(i),
            },
        }
    }

    /// The ident header every person view starts with: the back button,
    /// an avatar, name and address, chips, and the actions below.
    fn ident(
        self: &Rc<Self>,
        who: &gtk::Widget,
        name: &str,
        sub: &str,
        chips: Option<gtk::Box>,
        actions: &adw::WrapBox,
    ) -> gtk::Box {
        let header = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["cts-ident"])
            .build();
        // Folded, Back and the window's buttons get a row of their own, so
        // the name and address keep the pane's whole width.
        let bar = gtk::Box::builder().margin_bottom(8).build();
        let back = parts::icon_button("back", &gettext("Back"), &["back"]);
        let weak = Rc::downgrade(self);
        back.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.nav.set_show_content(false);
            }
        });
        bar.append(&back);
        bar.append(&gtk::Box::builder().hexpand(true).build());
        bar.append(&parts::window_controls());
        self.nav
            .bind_property("collapsed", &bar, "visible")
            .sync_create()
            .build();
        header.append(&bar);
        let row = gtk::Box::builder().spacing(4).build();
        let copy = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        let who_row = gtk::Box::builder()
            .spacing(16)
            .css_classes(["cts-who"])
            .build();
        who_row.append(who);
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        let h2 = parts::label(name, &["cts-who-name"]);
        h2.set_selectable(true);
        text.append(&h2);
        if !sub.is_empty() {
            text.append(&parts::label(sub, &["cts-who-sub"]));
        }
        if let Some(chips) = chips {
            chips.add_css_class("cts-who-chips");
            text.append(&chips);
        }
        who_row.append(&text);
        copy.append(&who_row);
        copy.append(actions);
        row.append(&copy);
        let controls = parts::window_controls();
        controls.set_valign(gtk::Align::Start);
        self.nav
            .bind_property("collapsed", &controls, "visible")
            .invert_boolean()
            .sync_create()
            .build();
        row.append(&controls);
        header.append(&row);
        header
    }

    /// The person's actions, wrapping onto a second line when the pane is
    /// narrow.
    fn actions_box() -> adw::WrapBox {
        adw::WrapBox::builder()
            .child_spacing(8)
            .line_spacing(8)
            .css_classes(["cts-actions"])
            .build()
    }

    fn person_pane(self: &Rc<Self>, index: usize, id: &str, list: &List) {
        let (person, data_contacts, page) = {
            let state = self.state.borrow();
            let person = state.people[index].clone();
            let vip = self.is_vip(&person);
            let page = page::person_page(
                &state.data,
                &person,
                list,
                vip,
                chrono::Local::now().date_naive(),
                state.mail.get(id),
                state.keys.get(id).copied(),
            );
            (person, state.data.contacts.clone(), page)
        };
        let emails = page.actions.all_mail.clone();
        let shown = &data_contacts[person.shown];

        let actions = Self::actions_box();
        let weak = Rc::downgrade(self);
        let vip_button = parts::button(&page.actions.vip.title, &[]);
        vip_button.set_tooltip_text(Some(&page.actions.vip.tip));
        {
            let (weak, person, contacts) = (weak.clone(), person.clone(), data_contacts.clone());
            vip_button.connect_clicked(move |_| {
                let Some(this) = weak.upgrade() else { return };
                if let Some(app) = this.app.upgrade() {
                    let settings = app.settings();
                    for (email, name) in
                        page::vip_toggles(&person, &contacts, &|e| settings.is_vip(e))
                    {
                        app.change_settings(Change::ToggleVip { email, name });
                    }
                }
                this.rebuild();
            });
        }
        actions.append(&vip_button);
        let their = parts::button(&gettext("All Their Mail"), &[]);
        their.set_tooltip_text(Some(&gettext("Every conversation with this person")));
        {
            let (weak, mails) = (weak.clone(), page.actions.all_mail.clone());
            their.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    (this.hooks.search_mail)(mails.clone());
                }
            });
        }
        actions.append(&their);
        if let Some((account, resource)) = page.actions.edit.clone()
            && let Some(first) = data_contacts
                .iter()
                .find(|c| c.account_id == account && c.resource == resource)
                .cloned()
        {
            let edit = parts::button(&gettext("Edit"), &[]);
            let weak = weak.clone();
            edit.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.state.borrow_mut().pane = Some(Pane::Edit(Box::new(first.clone())));
                    this.show_pane();
                }
            });
            actions.append(&edit);
        }
        let write = parts::button(&gettext("New Message"), &["yes"]);
        write.set_tooltip_text(Some(&gettext("New Message (C)")));
        write.set_child(Some(
            &adw::ButtonContent::builder()
                .icon_name("penguin-mail-ct-mail-symbolic")
                .label(gettext("New Message"))
                .build(),
        ));
        super::super::name(&write, &gettext("New Message"));
        {
            let (weak, (account, to)) = (weak.clone(), page.actions.new_message.clone());
            write.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade()
                    && let Some(app) = this.app.upgrade()
                {
                    app.new_message(Some(account), &to);
                }
            });
        }
        actions.append(&write);
        *self.new_message.borrow_mut() = Some(write);

        let chips = (!page.accounts.is_empty()).then(|| parts::chips(&page.accounts, 6));
        let who = self.photo_avatar(&page.name, 72, Some(shown));
        let header = self.ident(&who, &page.name, &page.email, chips, &actions);
        self.pane.append(&header);

        let body = body_box();
        if let Some(words) = &page.hint {
            body.append(&parts::hint(words));
        }
        for section in &page.sections {
            body.append(&parts::sec(&section.title));
            let lines: Vec<gtk::Widget> = section
                .lines
                .iter()
                .map(|line| self.page_line(line))
                .collect();
            body.append(&parts::group(&lines));
        }
        if page.mail_pending {
            self.load_mail(id.to_string(), emails.clone());
        }
        body.append(&parts::sec(&page.local.title));
        if page.key_pending {
            self.load_key(id.to_string(), emails.clone());
        }
        let key = parts::line(Some("key"), &page.local.key.text, &page.local.key.sub, None);
        let images = &page.local.images;
        let images_line = parts::switch_line(
            "image",
            &images.title,
            &images.sub,
            &images.spoken,
            images.on,
            {
                let (weak, emails) = (Rc::downgrade(self), emails.clone());
                move |on| {
                    if let Some(this) = weak.upgrade() {
                        this.set_images(&emails, on);
                    }
                }
            },
        );
        body.append(&parts::group(&[key.upcast(), images_line.upcast()]));
        self.pane.append(&scrolled(&body));
    }

    /// One line of a page: a link opens what it names.
    fn page_line(self: &Rc<Self>, line: &page::Line) -> gtk::Widget {
        let icon = match line.icon {
            page::Icon::Building => "building",
            page::Icon::Mail => "mail",
            page::Icon::Phone => "phone",
            page::Icon::Globe => "globe",
            page::Icon::Pin => "pin",
            page::Icon::Cake => "cake",
            page::Icon::Star => "star",
            page::Icon::Note => "note",
            page::Icon::Tag => "tag",
            page::Icon::Chat => "chat",
            page::Icon::Key => "key",
            page::Icon::Image => "image",
        };
        let weak = Rc::downgrade(self);
        match &line.link {
            Some(page::Link::Web(uri)) => {
                let plain = parts::line(Some(icon), &line.text, &line.sub, None);
                // A button, so the keyboard and screen readers reach the site too.
                let button = gtk::Button::builder()
                    .child(&plain)
                    .css_classes(["cts-go"])
                    .build();
                parts::mark_unselectable(plain.upcast_ref());
                super::super::name(&button, &format!("{}, {}", line.text, line.sub));
                let uri = uri.clone();
                button.connect_clicked(move |b| {
                    gtk::UriLauncher::new(&uri).launch(
                        b.root().and_downcast_ref::<gtk::Window>(),
                        gtk::gio::Cancellable::NONE,
                        |_| {},
                    );
                });
                button.set_cursor_from_name(Some("pointer"));
                button.upcast()
            }
            Some(page::Link::Thread { account, thread }) => {
                let (account, thread) = (*account, thread.clone());
                parts::go_line(icon, &line.text, &line.sub, move || {
                    if let Some(this) = weak.upgrade() {
                        (this.hooks.open_thread)(account, thread.clone());
                    }
                })
                .upcast()
            }
            Some(page::Link::Search(emails)) => {
                let emails = emails.clone();
                parts::go_line(icon, &line.text, &line.sub, move || {
                    if let Some(this) = weak.upgrade() {
                        (this.hooks.search_mail)(emails.clone());
                    }
                })
                .upcast()
            }
            _ => {
                let plain = parts::line(Some(icon), &line.text, &line.sub, None);
                if let Some(tip) = &line.tip {
                    plain.set_tooltip_text(Some(tip));
                }
                plain.upcast()
            }
        }
    }

    fn load_mail(self: &Rc<Self>, id: String, emails: Vec<String>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let found = app
                .core
                .read(move |c| address_book::mail_with(c, &emails))
                .await
                .unwrap_or_default();
            let Some(this) = weak.upgrade() else { return };
            let current = this.state.borrow().selected.clone();
            this.state.borrow_mut().mail.insert(id.clone(), found);
            if current.as_deref() == Some(&id)
                && matches!(this.state.borrow().pane, Some(Pane::View) | None)
            {
                this.show_pane();
            }
        });
    }

    /// The OpenPGP key line and the remote images switch.
    fn load_key(self: &Rc<Self>, id: String, emails: Vec<String>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let wanted = emails.clone();
            let held = app.core.gpg(move |pgp| pgp.keys_for(&wanted)).await;
            let has =
                held.is_ok_and(|keys| !keys.is_empty() && keys.iter().all(|k| k.key.is_some()));
            let Some(this) = weak.upgrade() else { return };
            this.state.borrow_mut().keys.insert(id.clone(), has);
            if this.state.borrow().selected.as_deref() == Some(&id)
                && matches!(this.state.borrow().pane, Some(Pane::View) | None)
            {
                this.show_pane();
            }
        });
    }

    fn set_images(self: &Rc<Self>, emails: &[String], on: bool) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let emails = emails.to_vec();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let now = chrono::Utc::now().timestamp_millis();
            let written = app
                .core
                .write(move |c| {
                    for e in &emails {
                        if on {
                            mailrs_store::image_senders::allow(c, e, false, now)?;
                        } else {
                            mailrs_store::image_senders::forget(c, e)?;
                        }
                    }
                    mailrs_store::image_senders::list(c)
                })
                .await;
            let Some(this) = weak.upgrade() else { return };
            match written {
                Ok(list) => {
                    this.state.borrow_mut().data.images = list;
                    app.tell_window(crate::ui::window::Notice::ImageSendersChanged);
                    this.show_pane();
                }
                Err(err) => this.say_error(&err),
            }
        });
    }

    // Delete

    /// Deletes `contact` from its account and offers Undo.
    pub(super) fn delete_contact(self: &Rc<Self>, contact: Contact, still: Option<String>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let weak = Rc::downgrade(self);
        let words = {
            let base = fill(
                &gettext("Deleted {name} from {account}."),
                &[
                    ("name", contact.display()),
                    ("account", &short(contact.account_id)),
                ],
            );
            match still {
                Some(other) => fill(
                    &gettext("{base} {other} still has this person."),
                    &[("base", &base), ("other", &other)],
                ),
                None => base,
            }
        };
        let shown = self.state.borrow().selected.clone();
        let links = self.state.borrow().data.links.clone();
        glib::spawn_future_local(async move {
            let gone = ops::gone(&app, contact.clone(), &links);
            let result = ops::delete(&app, contact).await;
            let Some(this) = weak.upgrade() else { return };
            match result {
                Ok(()) => {
                    app.contacts_added();
                    // The person may have opened someone else meanwhile.
                    let still_here = this.state.borrow().selected == shown;
                    if still_here {
                        let mut state = this.state.borrow_mut();
                        state.pane = Some(Pane::View);
                        state.selected = None;
                        drop(state);
                        this.nav.set_show_content(false);
                    }
                    this.reload();
                    this.tell(
                        &words,
                        Some(Box::new(move |this| this.restore_all(vec![gone]))),
                    );
                }
                Err(err) => this.say_error(&err),
            }
        });
    }

    // Merge

    fn merge_pane(self: &Rc<Self>, index: usize, id: &str) {
        let (merge, contacts) = {
            let state = self.state.borrow();
            (state.merges[index].clone(), state.data.contacts.clone())
        };
        let flipped = self.state.borrow().keep.get(id).copied();
        let (keep_i, drop_i) = match flipped {
            Some(k) if k == merge.drop => (merge.drop, merge.keep),
            _ => (merge.keep, merge.drop),
        };
        let (keep, drop) = (contacts[keep_i].clone(), contacts[drop_i].clone());
        let account = short(merge.account);
        let phead = gtk::Box::builder()
            .css_classes(["cts-phead"])
            .spacing(8)
            .build();
        phead.append(&parts::label(
            &fill(&gettext("Merge in {account}"), &[("account", &account)]),
            &["cts-h2"],
        ));
        phead.append(&gtk::Box::builder().hexpand(true).build());
        let weak = Rc::downgrade(self);
        let cancel = parts::button(&gettext("Cancel"), &[]);
        {
            let weak = weak.clone();
            cancel.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.show_list(List::All);
                }
            });
        }
        let delete = parts::button(
            &fill(
                &gettext("Delete {name} from {account}"),
                &[("name", drop.display()), ("account", &account)],
            ),
            &["dangerfill"],
        );
        {
            let (weak, keep, drop) = (weak.clone(), keep.clone(), drop.clone());
            delete.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.do_merge(keep.clone(), drop.clone());
                }
            });
        }
        phead.append(&cancel);
        phead.append(&delete);
        phead.append(&parts::window_controls());
        self.pane.append(&phead);
        let body = body_box();
        let decide = gtk::Box::builder()
            .spacing(24)
            .css_classes(["cts-decide"])
            .homogeneous(false)
            .build();
        let left = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        let shared = keep
            .emails
            .iter()
            .find(|e| drop.emails.iter().any(|d| d.eq_ignore_ascii_case(e)))
            .cloned()
            .unwrap_or_default();
        left.append(&parts::hint(&fill(
            &gettext("Both contacts use {email}. {account} keeps one contact and deletes the other. Other accounts are not changed."),
            &[("email", &shared), ("account", &account)],
        )));
        left.append(&parts::sec(&gettext("Which contact")));
        let mut head: Option<gtk::CheckButton> = None;
        let mut rows: Vec<gtk::Widget> = Vec::new();
        for (c, index) in [
            (&contacts[merge.keep], merge.keep),
            (&contacts[merge.drop], merge.drop),
        ] {
            let (row, check) =
                parts::choice(head.as_ref(), c.display(), &sub_of(c), index == keep_i);
            head.get_or_insert(check.clone());
            let (weak, id) = (weak.clone(), id.to_string());
            check.connect_toggled(move |c| {
                if c.is_active()
                    && let Some(this) = weak.upgrade()
                {
                    this.state.borrow_mut().keep.insert(id.clone(), index);
                    this.show_pane();
                }
            });
            rows.push(row.upcast());
        }
        left.append(&parts::group(&rows));
        decide.append(&left);
        let right = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        right.append(&parts::sec(&fill(
            &gettext("{account} keeps"),
            &[("account", &account)],
        )));
        let who = gtk::Box::builder()
            .spacing(16)
            .css_classes(["cts-who", "cts-keepwho"])
            .build();
        who.append(&self.photo_avatar(keep.display(), 56, Some(&keep)));
        who.append(&parts::label(keep.display(), &["cts-keep-name"]));
        let mut card: Vec<gtk::Widget> = vec![who.upcast()];
        for e in &keep.emails {
            card.push(parts::line(Some("mail"), e, &gettext("Email"), None).upcast());
        }
        if let Some(o) = keep.organization.as_deref().filter(|o| !o.is_empty()) {
            card.push(parts::line(Some("building"), o, &gettext("Organization"), None).upcast());
        }
        if let Some(p) = phone_of(&keep) {
            card.push(parts::line(Some("phone"), &p, &gettext("Phone"), None).upcast());
        }
        right.append(&parts::group(&card));
        decide.append(&right);
        body.append(&decide);
        self.pane.append(&scrolled(&body));
    }

    fn do_merge(self: &Rc<Self>, keep: Contact, drop: Contact) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let words = fill(
            &gettext("Deleted {name} from {account}. {kept} is the contact {account} keeps."),
            &[
                ("name", drop.display()),
                ("account", &short(drop.account_id)),
                ("kept", keep.display()),
            ],
        );
        let weak = Rc::downgrade(self);
        let shown = self.state.borrow().selected.clone();
        let links = self.state.borrow().data.links.clone();
        glib::spawn_future_local(async move {
            let gone = ops::gone(&app, drop.clone(), &links);
            let result = ops::delete(&app, drop.clone()).await;
            let Some(this) = weak.upgrade() else { return };
            match result {
                Ok(()) => {
                    app.contacts_added();
                    let mut state = this.state.borrow_mut();
                    // The person may have opened someone else meanwhile.
                    if state.selected == shown {
                        state.selected = None;
                        state.list = Some(List::Account(drop.account_id));
                    }
                    std::mem::drop(state);
                    this.reload();
                    this.tell(
                        &words,
                        Some(Box::new(move |this| this.restore_all(vec![gone]))),
                    );
                }
                Err(err) => this.say_error(&err),
            }
        });
    }

    // Link

    fn link_pane(self: &Rc<Self>, index: usize, id: &str) {
        let (pair, contacts) = {
            let state = self.state.borrow();
            (state.pairs[index].clone(), state.data.contacts.clone())
        };
        let (a, b) = (contacts[pair.a].clone(), contacts[pair.b].clone());
        let shown_a = self.state.borrow().shown_a.get(id).copied().unwrap_or(true);
        let shown = if shown_a { &a } else { &b };
        let weak = Rc::downgrade(self);
        let phead = gtk::Box::builder()
            .css_classes(["cts-phead"])
            .spacing(8)
            .build();
        phead.append(&parts::label(&gettext("Same person"), &["cts-h2"]));
        phead.append(&gtk::Box::builder().hexpand(true).build());
        let cancel = parts::button(&gettext("Cancel"), &[]);
        {
            let weak = weak.clone();
            cancel.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.show_list(List::All);
                }
            });
        }
        let link = parts::button(&gettext("Link"), &["yes"]);
        {
            let (weak, a, b) = (weak.clone(), a.clone(), b.clone());
            link.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.do_link(a.clone(), b.clone(), shown_a);
                }
            });
        }
        phead.append(&cancel);
        phead.append(&link);
        phead.append(&parts::window_controls());
        self.pane.append(&phead);
        let body = body_box();
        let decide = gtk::Box::builder()
            .spacing(24)
            .css_classes(["cts-decide"])
            .build();
        let left = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        left.append(&parts::hint(&fill(
            &gettext("{a} is in {account_a}. {b} is in {account_b}. The names differ, and the addresses differ. Linking keeps both contacts. All contacts shows one row."),
            &[
                ("a", a.display()),
                ("account_a", &short(a.account_id)),
                ("b", b.display()),
                ("account_b", &short(b.account_id)),
            ],
        )));
        left.append(&parts::sec(&gettext("The two contacts")));
        let two: Vec<gtk::Widget> = [&a, &b]
            .iter()
            .map(|c| {
                let row = parts::line(
                    None,
                    c.display(),
                    &format!("{}, {}", short(c.account_id), c.email().unwrap_or_default()),
                    None,
                );
                row.prepend(&parts::avatar(c.display(), 36, None));
                row.upcast()
            })
            .collect();
        left.append(&parts::group(&two));
        left.append(&parts::sec(&gettext("Name in All contacts")));
        let mut head: Option<gtk::CheckButton> = None;
        let mut rows: Vec<gtk::Widget> = Vec::new();
        for (c, is_a) in [(&a, true), (&b, false)] {
            let sub = format!("{}, {}", short(c.account_id), c.email().unwrap_or_default());
            let (row, check) = parts::choice(head.as_ref(), c.display(), &sub, is_a == shown_a);
            head.get_or_insert(check.clone());
            let (weak, id) = (weak.clone(), id.to_string());
            check.connect_toggled(move |c| {
                if c.is_active()
                    && let Some(this) = weak.upgrade()
                {
                    this.state.borrow_mut().shown_a.insert(id.clone(), is_a);
                    this.show_pane();
                }
            });
            rows.push(row.upcast());
        }
        left.append(&parts::group(&rows));
        decide.append(&left);
        let right = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        right.append(&parts::sec(&gettext("All contacts will show")));
        let who = gtk::Box::builder()
            .spacing(16)
            .css_classes(["cts-who", "cts-keepwho"])
            .build();
        who.append(&self.photo_avatar(shown.display(), 56, Some(shown)));
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .build();
        text.append(&parts::label(shown.display(), &["cts-keep-name"]));
        text.append(&parts::label(
            &gettext("One row, two accounts"),
            &["cts-who-sub"],
        ));
        let chips = parts::chips(&[a.account_id, b.account_id], 6);
        chips.add_css_class("cts-who-chips");
        text.append(&chips);
        who.append(&text);
        let mut card: Vec<gtk::Widget> = vec![who.upcast()];
        for c in [&a, &b] {
            for e in &c.emails {
                card.push(parts::line(Some("mail"), e, &short(c.account_id), None).upcast());
            }
        }
        right.append(&parts::group(&card));
        decide.append(&right);
        body.append(&decide);
        self.pane.append(&scrolled(&body));
    }

    fn do_link(self: &Rc<Self>, a: Contact, b: Contact, shown_a: bool) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let ends = (
            (a.account_id, a.resource.clone()),
            (b.account_id, b.resource.clone()),
        );
        let link = Link {
            a: ends.0.clone(),
            b: ends.1.clone(),
            shown_a,
        };
        let name = if shown_a { a.display() } else { b.display() }.to_string();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = app.core.write(move |c| address_book::link(c, &link)).await;
            let Some(this) = weak.upgrade() else { return };
            match result {
                Ok(()) => {
                    let (x, y) = ends;
                    this.state.borrow_mut().selected = None;
                    this.state.borrow_mut().list = Some(List::All);
                    this.reload();
                    let undo: UndoRun = Box::new(move |this| {
                        let Some(app) = this.app.upgrade() else {
                            return;
                        };
                        let (x, y) = (x, y);
                        let weak = Rc::downgrade(this);
                        glib::spawn_future_local(async move {
                            let _ = app
                                .core
                                .write(move |c| address_book::unlink(c, &x, &y))
                                .await;
                            if let Some(this) = weak.upgrade() {
                                this.state.borrow_mut().list = Some(List::SamePerson);
                                this.reload();
                            }
                        });
                    });
                    this.tell(
                        &fill(
                            &gettext(
                                "All contacts now shows one row for {name}. Nothing was deleted.",
                            ),
                            &[("name", &name)],
                        ),
                        Some(undo),
                    );
                }
                Err(err) => this.say_error(&err),
            }
        });
    }

    // From mail

    fn from_pane(self: &Rc<Self>, index: usize) {
        let (c, seen) = {
            let state = self.state.borrow();
            let c = state.data.correspondents[index].clone();
            let seen = state
                .data
                .seen
                .get(&c.email.to_lowercase())
                .copied()
                .unwrap_or(1);
            (c, seen)
        };
        let targets = self.accounts_with_contacts();
        let name = c
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| c.email.clone());
        let actions = Self::actions_box();
        let their = parts::button(&gettext("All Their Mail"), &[]);
        their.set_tooltip_text(Some(&gettext("Every conversation with this person")));
        let weak = Rc::downgrade(self);
        {
            let (weak, email) = (weak.clone(), c.email.clone());
            their.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    (this.hooks.search_mail)(vec![email.clone()]);
                }
            });
        }
        actions.append(&their);
        let chosen = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let save = parts::button(&gettext("Save to Contacts"), &["yes"]);
        save.set_sensitive(!targets.is_empty());
        {
            let (weak, name, email, targets, chosen) = (
                weak.clone(),
                name.clone(),
                c.email.clone(),
                targets.clone(),
                chosen.clone(),
            );
            save.connect_clicked(move |_| {
                if let (Some(this), Some(account)) = (weak.upgrade(), targets.get(chosen.get())) {
                    this.save_correspondent(account.clone(), name.clone(), email.clone());
                }
            });
        }
        actions.append(&save);
        let who = parts::avatar(&name, 72, None);
        let header = self.ident(&who, &name, &gettext("Not a contact"), None, &actions);
        self.pane.append(&header);
        let body = body_box();
        body.append(&parts::hint(&fill_plural(
            "From mail lists people the mailbox has seen who are not saved as contacts. Seen in {count} message. Saving writes a contact into the account you pick.",
            "From mail lists people the mailbox has seen who are not saved as contacts. Seen in {count} messages. Saving writes a contact into the account you pick.",
            seen as usize,
            &[("count", &seen.to_string())],
        )));
        let mail = self
            .state
            .borrow()
            .mail
            .get(&format!("c:{}", c.email.to_lowercase()))
            .cloned();
        match mail {
            None => self.load_mail(
                format!("c:{}", c.email.to_lowercase()),
                vec![c.email.clone()],
            ),
            Some(found) => {
                if let Some((account, thread, subject, date)) = found.last {
                    body.append(&parts::sec(&gettext("Latest message")));
                    let weak = Rc::downgrade(self);
                    body.append(&parts::group(&[parts::go_line(
                        "mail",
                        &subject,
                        &date_of(date),
                        move || {
                            if let Some(this) = weak.upgrade() {
                                (this.hooks.open_thread)(account, thread.clone());
                            }
                        },
                    )
                    .upcast()]));
                }
            }
        }
        body.append(&parts::sec(&gettext("Save to")));
        if targets.is_empty() {
            body.append(&parts::hint(&gettext(
                "Turn contacts on for an account first.",
            )));
        } else {
            let names: Vec<String> = targets.iter().map(|a| short(a.id)).collect();
            body.append(&parts::seg(&gettext("Save to"), &names, 0, {
                let chosen = chosen.clone();
                move |at| chosen.set(at)
            }));
        }
        body.append(&parts::sec(&gettext("Address")));
        body.append(&parts::group(&[parts::line(
            Some("mail"),
            &c.email,
            &gettext("From the messages"),
            None,
        )
        .upcast()]));
        self.pane.append(&scrolled(&body));
    }

    fn save_correspondent(self: &Rc<Self>, account: Account, name: String, email: String) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let fields = mailrs_gmail::ContactFields {
            name: Some(name.clone()),
            emails: Some(vec![email.clone()]),
            ..Default::default()
        };
        let demo = Contact {
            account_id: account.id,
            resource: format!("demo/{}", glib::uuid_string_random()),
            name: Some(name.clone()),
            emails: vec![email.clone()],
            ..Default::default()
        };
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = ops::save(&app, account.id, None, fields, demo).await;
            let Some(this) = weak.upgrade() else { return };
            match result {
                Ok(made) => {
                    app.contacts_added();
                    let words = fill(
                        &gettext("Saved {name} to {account}."),
                        &[("name", &name), ("account", &short(account.id))],
                    );
                    this.reload();
                    // Undo deletes the card the save made, and only that one.
                    let undo: UndoRun = Box::new(move |this| {
                        let Some(app) = this.app.upgrade() else {
                            return;
                        };
                        let weak = Rc::downgrade(this);
                        glib::spawn_future_local(async move {
                            let result = ops::delete(&app, made).await;
                            app.contacts_added();
                            if let Some(this) = weak.upgrade() {
                                if let Err(err) = result {
                                    this.say_error(&err);
                                }
                                this.reload();
                            }
                        });
                    });
                    this.tell(&words, Some(undo));
                }
                Err(err) => this.say_error(&err),
            }
        });
    }
}
