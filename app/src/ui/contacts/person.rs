//! The person pane: a person, a correspondent, a pair to merge or link.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use mailrs_domain::Account;
use mailrs_domain::translate::gettext;
use mailrs_store::address_book::{self, Contact};

use super::{Contacts, List, Pane, RowKind, UndoRun, ops, parts};
use mailrs_client::contacts::{page, pairs};
use mailrs_client::settings::Change;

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
                    self.pane.append(&parts::draggable(&head));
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
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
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
            .css_classes(["cts-ident-copy"])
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
        self.pane.append(&parts::draggable(&header));

        let body = body_box();
        if let Some(words) = &page.hint {
            body.append(&parts::hint(words));
        }
        #[cfg(any(target_os = "linux", test))]
        let mut phones = super::phone::Buttons::default();
        for section in &page.sections {
            body.append(&parts::sec(&section.title));
            let lines: Vec<gtk::Widget> = section
                .lines
                .iter()
                .map(|line| {
                    #[cfg(any(target_os = "linux", test))]
                    if line.icon == page::Icon::Phone
                        && self.app.upgrade().is_some_and(|app| !app.core.demo)
                        && let Some(number) = mailrs_client::contacts::phone::destination(&line.text)
                    {
                        return phones.row(self, line, &number).upcast();
                    }
                    self.page_line(line)
                })
                .collect();
            body.append(&parts::group(&lines));
        }
        #[cfg(any(target_os = "linux", test))]
        phones.watch(&body);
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
            let written = ops::set_images(&app, emails, on).await;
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
        let words = pairs::deleted_one_words(&contact, still.as_deref());
        {
            let mut state = self.state.borrow_mut();
            state.pane = Some(Pane::View);
            state.selected = None;
        }
        self.nav.set_show_content(false);
        self.hold_delete(vec![contact], &words);
    }

    // Merge

    /// The choice beside its outcome, or above it in a narrow window.
    fn two_columns(&self) -> gtk::Box {
        let columns = gtk::Box::builder()
            .spacing(24)
            .css_classes(["cts-decide"])
            .build();
        self.nav
            .bind_property("collapsed", &columns, "orientation")
            .transform_to(|_, narrow: bool| {
                Some(match narrow {
                    true => gtk::Orientation::Vertical,
                    false => gtk::Orientation::Horizontal,
                })
            })
            .sync_create()
            .build();
        columns
    }

    fn merge_pane(self: &Rc<Self>, index: usize, id: &str) {
        let (merge, data) = {
            let state = self.state.borrow();
            (state.merges[index].clone(), state.data.contacts.clone())
        };
        let flipped = self.state.borrow().keep.get(id).copied();
        let page = {
            let state = self.state.borrow();
            pairs::merge_page(&state.data, &merge, flipped)
        };
        let (keep, drop) = (data[page.keep].clone(), data[page.drop].clone());
        let phead = gtk::Box::builder()
            .css_classes(["cts-phead"])
            .spacing(8)
            .build();
        let title = parts::label(&page.heading, &["cts-h2"]);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        phead.append(&title);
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
        let delete = parts::button(&page.delete, &["dangerfill"]);
        {
            let (weak, keep, drop) = (weak.clone(), keep.clone(), drop.clone());
            delete.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.do_merge(keep.clone(), drop.clone());
                }
            });
        }
        // A narrow window has no room for the whole sentence on the button;
        // the page under it says who goes.
        let whole = page.delete.clone();
        crate::ui::name(&delete, &whole);
        self.nav
            .bind_property("collapsed", &delete, "label")
            .transform_to(move |_, narrow: bool| {
                Some(match narrow {
                    true => gettext("Delete"),
                    false => whole.clone(),
                })
            })
            .sync_create()
            .build();
        phead.append(&cancel);
        phead.append(&delete);
        phead.append(&parts::window_controls());
        self.pane.append(&parts::draggable(&phead));
        let body = body_box();
        let decide = self.two_columns();
        let left = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        left.append(&parts::hint(&page.intro));
        left.append(&parts::sec(&page.which_title));
        let mut head: Option<gtk::CheckButton> = None;
        let mut rows: Vec<gtk::Widget> = Vec::new();
        for choice in &page.which {
            let (row, check) = parts::choice(head.as_ref(), &choice.name, &choice.sub, choice.on);
            head.get_or_insert(check.clone());
            let (weak, id, index) = (weak.clone(), id.to_string(), choice.index);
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
        let right = self.keep_card(&page.keeps, Some(&keep));
        // What the delete would otherwise take along is said before the
        // button: what moves to the kept contact, and what stays behind.
        for moved in [&page.added, &page.left_out].into_iter().flatten() {
            right.append(&parts::sec(&moved.title));
            let lines: Vec<gtk::Widget> = moved
                .lines
                .iter()
                .map(|(value, label)| parts::line(None, value, label, None).upcast())
                .collect();
            right.append(&parts::group(&lines));
        }
        decide.append(&right);
        body.append(&decide);
        self.pane.append(&scrolled(&body));
    }

    /// The right-hand card of the merge and link pages: who the row will
    /// show, and what it holds.
    fn keep_card(self: &Rc<Self>, card: &pairs::Card, contact: Option<&Contact>) -> gtk::Box {
        let right = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        right.append(&parts::sec(&card.title));
        let who = gtk::Box::builder()
            .spacing(16)
            .css_classes(["cts-who", "cts-keepwho"])
            .build();
        who.append(&self.photo_avatar(&card.name, 56, contact));
        match &card.sub {
            None => who.append(&parts::label(&card.name, &["cts-keep-name"])),
            Some(sub) => {
                let text = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .valign(gtk::Align::Center)
                    .build();
                text.append(&parts::label(&card.name, &["cts-keep-name"]));
                text.append(&parts::label(sub, &["cts-who-sub"]));
                let chips = parts::chips(&card.accounts, 6);
                chips.add_css_class("cts-who-chips");
                text.append(&chips);
                who.append(&text);
            }
        }
        let mut lines: Vec<gtk::Widget> = vec![who.upcast()];
        lines.extend(card.lines.iter().map(|l| self.page_line(l)));
        right.append(&parts::group(&lines));
        right
    }

    fn do_merge(self: &Rc<Self>, keep: Contact, drop: Contact) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let merged = ops::merge_into(&keep, &drop);
        let words = pairs::merged_words(&keep, &drop);
        let weak = Rc::downgrade(self);
        let shown = self.state.borrow().selected.clone();
        glib::spawn_future_local(async move {
            // The kept contact takes what it lacks first. When that write
            // fails nothing is deleted.
            if merged.changes_anything() {
                let account = keep.account_id;
                let saved =
                    ops::save(&app, account, Some(keep), merged.fields, merged.contact).await;
                if let Err(err) = saved {
                    if let Some(this) = weak.upgrade() {
                        this.say_error(&err);
                    }
                    return;
                }
            }
            let Some(this) = weak.upgrade() else { return };
            {
                let mut state = this.state.borrow_mut();
                // The person may have opened someone else meanwhile.
                if state.selected == shown {
                    state.selected = None;
                    state.list = Some(List::Account(drop.account_id));
                }
            }
            this.hold_delete(vec![drop], &words);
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
        let page = {
            let state = self.state.borrow();
            pairs::link_page(&state.data, &pair, shown_a)
        };
        let shown = if shown_a { &a } else { &b };
        let weak = Rc::downgrade(self);
        let phead = gtk::Box::builder()
            .css_classes(["cts-phead"])
            .spacing(8)
            .build();
        let title = parts::label(&page.heading, &["cts-h2"]);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        phead.append(&title);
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
        let link = parts::button(&page.link, &["yes"]);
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
        self.pane.append(&parts::draggable(&phead));
        let body = body_box();
        let decide = self.two_columns();
        let left = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        left.append(&parts::hint(&page.intro));
        left.append(&parts::sec(&page.two_title));
        let two: Vec<gtk::Widget> = page
            .two
            .iter()
            .map(|c| {
                let row = parts::line(None, &c.name, &c.sub, None);
                row.prepend(&parts::avatar(&c.name, 36, None));
                row.upcast()
            })
            .collect();
        left.append(&parts::group(&two));
        left.append(&parts::sec(&page.name_title));
        let mut head: Option<gtk::CheckButton> = None;
        let mut rows: Vec<gtk::Widget> = Vec::new();
        for choice in &page.names {
            let (row, check) = parts::choice(head.as_ref(), &choice.name, &choice.sub, choice.on);
            head.get_or_insert(check.clone());
            let (weak, id, is_a) = (weak.clone(), id.to_string(), choice.index == 0);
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
        decide.append(&self.keep_card(&page.shows, Some(shown)));
        body.append(&decide);
        self.pane.append(&scrolled(&body));
    }

    fn do_link(self: &Rc<Self>, a: Contact, b: Contact, shown_a: bool) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let link = pairs::link_for(&a, &b, shown_a);
        let undo_link = link.clone();
        let words = pairs::linked_words(&a, &b, shown_a);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = ops::link_pair(&app, link).await;
            let Some(this) = weak.upgrade() else { return };
            match result {
                Ok(()) => {
                    this.state.borrow_mut().selected = None;
                    this.state.borrow_mut().list = Some(List::All);
                    this.reload();
                    let undo: UndoRun = Box::new(move |this| {
                        let Some(app) = this.app.upgrade() else {
                            return;
                        };
                        let weak = Rc::downgrade(this);
                        glib::spawn_future_local(async move {
                            let _ = ops::unlink(&app, undo_link).await;
                            if let Some(this) = weak.upgrade() {
                                this.state.borrow_mut().list = Some(List::SamePerson);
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

    // From mail

    fn from_pane(self: &Rc<Self>, index: usize) {
        let (c, seen, found) = {
            let state = self.state.borrow();
            let c = state.data.correspondents[index].clone();
            let seen = state
                .data
                .seen
                .get(&c.email.to_lowercase())
                .copied()
                .unwrap_or(1);
            let found = state
                .mail
                .get(&format!("c:{}", c.email.to_lowercase()))
                .cloned();
            (c, seen, found)
        };
        let targets = self.accounts_with_contacts();
        let ids: Vec<mailrs_domain::AccountId> = targets.iter().map(|a| a.id).collect();
        let page = pairs::from_page(
            &c,
            seen,
            &ids,
            found.as_ref(),
            chrono::Local::now().date_naive(),
        );
        let actions = Self::actions_box();
        let their = parts::button(&gettext("All Their Mail"), &[]);
        their.set_tooltip_text(Some(&gettext("Every conversation with this person")));
        let weak = Rc::downgrade(self);
        {
            let (weak, emails) = (weak.clone(), page.all_mail.clone());
            their.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    (this.hooks.search_mail)(emails.clone());
                }
            });
        }
        actions.append(&their);
        // The choice lives in the state, since the pane is drawn again when
        // the person's latest message arrives or the contacts load.
        let chosen = std::rc::Rc::new(std::cell::Cell::new(
            self.state
                .borrow()
                .save_to
                .and_then(|id| targets.iter().position(|a| a.id == id))
                .unwrap_or(0),
        ));
        let save = parts::button(&page.save, &["yes"]);
        save.set_sensitive(!targets.is_empty());
        {
            let (weak, name, email, targets, chosen) = (
                weak.clone(),
                page.name.clone(),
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
        let who = parts::avatar(&page.name, 72, None);
        let header = self.ident(&who, &page.name, &page.sub, None, &actions);
        self.pane.append(&parts::draggable(&header));
        let body = body_box();
        body.append(&parts::hint(&page.hint));
        if page.mail_pending {
            self.load_mail(page.mail_id.clone(), vec![c.email.clone()]);
        }
        if let Some((title, line)) = &page.latest {
            body.append(&parts::sec(title));
            body.append(&parts::group(&[self.page_line(line)]));
        }
        body.append(&parts::sec(&page.save_to));
        match &page.no_targets {
            Some(words) => body.append(&parts::hint(words)),
            None => {
                let names: Vec<String> = page.targets.iter().map(|(_, n)| n.clone()).collect();
                body.append(&parts::seg(&page.save_to, &names, chosen.get(), {
                    let (chosen, weak) = (chosen.clone(), Rc::downgrade(self));
                    move |at| {
                        chosen.set(at);
                        if let Some(this) = weak.upgrade() {
                            this.state.borrow_mut().save_to = ids.get(at).copied();
                        }
                    }
                }));
            }
        }
        body.append(&parts::sec(&page.address_title));
        body.append(&parts::group(&[self.page_line(&page.address)]));
        self.pane.append(&scrolled(&body));
    }

    fn save_correspondent(self: &Rc<Self>, account: Account, name: String, email: String) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = ops::save_correspondent(&app, account.id, &name, &email).await;
            let Some(this) = weak.upgrade() else { return };
            match result {
                Ok(made) => {
                    app.contacts_added();
                    let words = pairs::saved_words(&name, account.id);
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
