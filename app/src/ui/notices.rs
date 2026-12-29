//! The notices the window has for the person: an update, a sign-in to
//! renew, a certificate to review, and so on. `Items` holds them, once,
//! and the bell in the list's header, its popover and the urgent cards
//! over the list all read from it. A notice's button, when it appears and
//! when it goes away are the same as when each was a banner of its own.

use std::rc::Rc;

use adw::prelude::*;
use mailrs_client::goa_notice::{Action as GoaAction, NoticeContent};
use mailrs_domain::AccountId;
use mailrs_domain::translate::{fill, fill_plural, gettext};

/// What a notice is about. One notice for each value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Update,
    Keyring,
    Goa,
    SignIn(AccountId),
    Certificate(AccountId),
    Grant(AccountId),
    Storage(AccountId),
}

impl Kind {
    fn icon(self) -> &'static str {
        match self {
            Kind::Update => "view-refresh-symbolic",
            Kind::Keyring | Kind::Grant(_) => "dialog-password-symbolic",
            Kind::Goa | Kind::SignIn(_) => "avatar-default-symbolic",
            Kind::Certificate(_) => "channel-insecure-symbolic",
            Kind::Storage(_) => "drive-harddisk-symbolic",
        }
    }
}

/// What a notice's button does. The window runs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// An app action, such as `app.install-update`.
    Action(&'static str),
    CopyCommand,
    SignIn(AccountId),
    Certificate(AccountId),
    Grant(AccountId),
    /// Opens Preferences on the account's space, and keeps the warning
    /// down until the account's level changes.
    ReviewStorage {
        email: String,
        full: bool,
    },
    Goa(GoaAction),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub title: String,
    /// Pango markup; the constructors escape what the person or a server
    /// chose.
    pub detail: String,
    pub buttons: Vec<(String, Act)>,
    /// A change in this value is news, so a notice the person hid comes
    /// back: storage going from nearly full to full, an update moving on
    /// to its next stage.
    epoch: u8,
    /// The account stops syncing until this is fixed, so it stays in the
    /// list as a card.
    urgent: bool,
    /// Hidden by the person until the next launch, or until `epoch`
    /// changes or the notice goes away and comes back.
    hidden: bool,
    /// Only the urgent card is closed; the bell still lists the notice.
    card_closed: bool,
}

fn escaped(text: &str) -> String {
    gtk::glib::markup_escape_text(text).into()
}

impl Item {
    fn new(kind: Kind, title: String, detail: String, buttons: Vec<(String, Act)>) -> Item {
        Item {
            kind,
            title,
            detail,
            buttons,
            epoch: 0,
            urgent: matches!(kind, Kind::SignIn(_) | Kind::Certificate(_)),
            hidden: false,
            card_closed: false,
        }
    }

    /// Whether the list shows it as a card.
    fn is_card(&self) -> bool {
        self.urgent && !self.card_closed
    }

    pub fn update(news: &crate::update::Banner, stage: u8) -> Item {
        let buttons = news
            .button
            .iter()
            .map(|(label, action)| (label.clone(), Act::Action(action)))
            .collect();
        let mut item = Item::new(Kind::Update, news.title.clone(), String::new(), buttons);
        item.epoch = stage;
        item
    }

    pub fn keyring() -> Item {
        Item::new(
            Kind::Keyring,
            gettext("Keyring Not Connected"),
            crate::keyring_plug::notice_markup(),
            vec![(gettext("Copy Command"), Act::CopyCommand)],
        )
    }

    pub fn goa(content: &NoticeContent) -> Item {
        let mut item = Item::new(
            Kind::Goa,
            // Translators: "Online Accounts" is the name GNOME and Linux Mint show for this window; use the name your desktop shows in your language.
            gettext("Online Accounts"),
            escaped(&content.title),
            content
                .buttons
                .iter()
                .map(|(action, label)| (label.clone(), Act::Goa(*action)))
                .collect(),
        );
        item.urgent = content.urgent;
        item
    }

    pub fn sign_in(id: AccountId, email: &str, through_browser: bool) -> Item {
        Item::new(
            Kind::SignIn(id),
            gettext("Sign In Again"),
            escaped(&mailrs_client::add_account::sign_in_again_banner(
                email,
                through_browser,
            )),
            vec![(gettext("Sign In"), Act::SignIn(id))],
        )
    }

    pub fn certificate(id: AccountId, email: &str) -> Item {
        Item::new(
            Kind::Certificate(id),
            gettext("Certificate Needs Review"),
            escaped(&mailrs_client::certificate::banner_title(email)),
            vec![(gettext("Review Certificate"), Act::Certificate(id))],
        )
    }

    /// `detail` is what the account is missing, as
    /// `permission::grant_bar_title` words it.
    pub fn grant(id: AccountId, detail: &str) -> Item {
        Item::new(
            Kind::Grant(id),
            gettext("Permission Needed"),
            escaped(detail),
            vec![(gettext("Grant Access"), Act::Grant(id))],
        )
    }

    pub fn storage(id: AccountId, email: &str, line: &str, full: bool) -> Item {
        let title = match full {
            true => gettext("Mailbox Full"),
            false => gettext("Mailbox Almost Full"),
        };
        let mut item = Item::new(
            Kind::Storage(id),
            title,
            escaped(line),
            vec![(
                gettext("Review Storage"),
                Act::ReviewStorage {
                    email: email.to_string(),
                    full,
                },
            )],
        );
        item.epoch = u8::from(full);
        item
    }
}

/// Every notice that is up, in the order they came.
#[derive(Default)]
pub struct Items {
    items: Vec<Item>,
    /// What the widgets last showed, so a call that changes nothing
    /// redraws nothing and leaves a focused button its focus.
    drawn: Option<Vec<Item>>,
}

impl Items {
    /// Adds `new`, or updates the notice of its kind in place. The
    /// person's Hide carries over while the notice stays at the same
    /// `epoch`.
    pub fn put(&mut self, new: Item) {
        match self.items.iter_mut().find(|i| i.kind == new.kind) {
            Some(old) => {
                // One Online Accounts notice stands for them all, so another
                // text there is another notice.
                let stays =
                    old.epoch == new.epoch && (new.kind != Kind::Goa || old.detail == new.detail);
                let (hidden, card_closed) = (old.hidden && stays, old.card_closed && stays);
                *old = new;
                old.hidden = hidden;
                old.card_closed = card_closed;
            }
            None => self.items.push(new),
        }
    }

    pub fn remove(&mut self, kind: Kind) {
        self.items.retain(|i| i.kind != kind);
    }

    /// Makes `new` the notices of the kinds `of` picks: the others of
    /// those kinds go.
    pub fn replace_group(&mut self, of: impl Fn(Kind) -> bool, new: Vec<Item>) {
        self.items
            .retain(|i| !of(i.kind) || new.iter().any(|n| n.kind == i.kind));
        for item in new {
            self.put(item);
        }
    }

    pub fn hide(&mut self, kind: Kind) {
        if let Some(item) = self.items.iter_mut().find(|i| i.kind == kind) {
            item.hidden = true;
        }
    }

    pub fn close_card(&mut self, kind: Kind) {
        if let Some(item) = self.items.iter_mut().find(|i| i.kind == kind) {
            item.card_closed = true;
        }
    }

    /// Whether the bell lists a notice of this kind.
    pub fn holds(&self, kind: Kind) -> bool {
        self.items.iter().any(|i| i.kind == kind && !i.hidden)
    }

    /// The notices the bell lists, the urgent ones first.
    pub fn shown(&self) -> Vec<&Item> {
        let mut shown: Vec<&Item> = self.items.iter().filter(|i| !i.hidden).collect();
        shown.sort_by_key(|i| !i.urgent);
        shown
    }

    #[cfg(test)]
    fn count(&self) -> usize {
        self.shown().len()
    }

    #[cfg(test)]
    fn cards(&self) -> Vec<&Item> {
        self.shown().into_iter().filter(|i| i.is_card()).collect()
    }

    /// What to draw, or `None` when it is what was drawn last.
    pub fn changed(&mut self) -> Option<Vec<Item>> {
        let now: Vec<Item> = self.shown().into_iter().cloned().collect();
        if self.drawn.as_ref() == Some(&now) {
            return None;
        }
        self.drawn = Some(now.clone());
        Some(now)
    }
}

/// What a press on the bell's popover or a card asks for.
pub enum Event {
    Press(Act),
    Hide(Kind),
    CloseCard(Kind),
}

/// The bell in the list's header with its count and popover, and the box
/// of urgent cards that sits over the list.
pub struct Bell {
    pub button: gtk::MenuButton,
    pub cards: gtk::Box,
    count: gtk::Label,
    list: gtk::Box,
}

/// "2 notices", for the bell's spoken name.
fn counted(count: usize) -> String {
    fill_plural(
        "{count} notice",
        "{count} notices",
        count,
        &[("count", &count.to_string())],
    )
}

impl Bell {
    pub fn new() -> Bell {
        let count = gtk::Label::builder()
            .css_classes(["notice-count"])
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .can_target(false)
            .build();
        let icon = gtk::Image::from_icon_name("preferences-system-notifications-symbolic");
        let face = gtk::Overlay::builder().child(&icon).build();
        face.add_overlay(&count);
        let list = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .width_request(320)
            .build();
        // A scroller keeps the popover's least height small, or a tall
        // list would close the popover under Mutter (gtk4-popover-wayland).
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .propagate_natural_width(true)
            .max_content_height(440)
            .child(&list)
            .css_classes(["undershoot-top", "undershoot-bottom"])
            .build();
        let popover = gtk::Popover::builder()
            .child(&scroller)
            .css_classes(["notice-popover"])
            .build();
        let button = gtk::MenuButton::builder()
            .child(&face)
            .popover(&popover)
            .has_frame(false)
            .tooltip_text(gettext("Notices"))
            .visible(false)
            .build();
        let cards = gtk::Box::new(gtk::Orientation::Vertical, 0);
        Bell {
            button,
            cards,
            count,
            list,
        }
    }

    pub fn popdown(&self) {
        self.button.popdown();
    }

    /// Draws `items`: the bell with its count when there are any, a row
    /// in the popover for each, and a card for each urgent one still open.
    /// `on` hears what the person presses.
    pub fn show(&self, items: &[Item], on: &Rc<dyn Fn(Event)>) {
        for filled in [&self.list, &self.cards] {
            while let Some(child) = filled.first_child() {
                filled.remove(&child);
            }
        }
        self.button.set_visible(!items.is_empty());
        if items.is_empty() {
            // The last notice went while the popover was open.
            self.popdown();
            return;
        }
        self.count.set_label(&items.len().to_string());
        let spoken = counted(items.len());
        self.button.set_tooltip_text(Some(&spoken));
        crate::ui::name(&self.button, &spoken);
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                self.list
                    .append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            }
            self.list.append(&entry(item, on));
            if item.is_card() {
                self.cards.append(&card(item, on));
            }
        }
    }
}

fn badge(item: &Item) -> gtk::Box {
    let badge = gtk::Box::builder()
        .valign(gtk::Align::Start)
        .css_classes(["notice-badge"])
        .build();
    if item.urgent {
        badge.add_css_class("urgent");
    }
    let icon = gtk::Image::from_icon_name(item.kind.icon());
    icon.set_accessible_role(gtk::AccessibleRole::Presentation);
    badge.append(&icon);
    badge
}

fn words(item: &Item, chars: i32) -> gtk::Box {
    let words = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    words.append(
        &gtk::Label::builder()
            .label(&item.title)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["notice-title"])
            .build(),
    );
    if !item.detail.is_empty() {
        words.append(
            &gtk::Label::builder()
                .use_markup(true)
                .label(&item.detail)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .max_width_chars(chars)
                .css_classes(["notice-detail"])
                .build(),
        );
    }
    words
}

fn press_button(label: &str, act: &Act, first: bool, on: &Rc<dyn Fn(Event)>) -> gtk::Button {
    // A long label takes a second line rather than widen the message list.
    let words = gtk::Label::builder()
        .label(label)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    let button = gtk::Button::builder()
        .child(&words)
        .css_classes(["notice-button"])
        .build();
    if first {
        button.add_css_class("suggested-action");
    }
    let (act, on) = (act.clone(), Rc::clone(on));
    button.connect_clicked(move |_| on(Event::Press(act.clone())));
    button
}

/// A close button that says which notice it hides.
fn hide_button(item: &Item, css: &[&str]) -> gtk::Button {
    let button = gtk::Button::builder().css_classes(css.to_vec()).build();
    let spoken = fill(&gettext("Hide {notice}"), &[("notice", &item.title)]);
    crate::ui::name(&button, &spoken);
    button.set_tooltip_text(Some(&spoken));
    button
}

/// One notice in the popover: its icon, words, buttons and Hide.
fn entry(item: &Item, on: &Rc<dyn Fn(Event)>) -> gtk::Box {
    let acts = gtk::Box::builder()
        .spacing(6)
        .margin_top(2)
        .css_classes(["notice-acts"])
        .build();
    for (i, (label, act)) in item.buttons.iter().enumerate() {
        acts.append(&press_button(label, act, i == 0, on));
    }
    let hide = hide_button(item, &["notice-button"]);
    hide.set_label(&gettext("Hide"));
    let (kind, handler) = (item.kind, Rc::clone(on));
    hide.connect_clicked(move |_| handler(Event::Hide(kind)));
    acts.append(&hide);
    let words = words(item, 36);
    words.append(&acts);
    let row = gtk::Box::builder()
        .spacing(10)
        .css_classes(["notice-entry"])
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    crate::ui::name(&row, &item.title);
    row.append(&badge(item));
    row.append(&words);
    row
}

/// An urgent notice's card over the list: a badge, two lines, a small
/// button and a close. The button goes under the words when the list is
/// too narrow for both.
fn card(item: &Item, on: &Rc<dyn Fn(Event)>) -> gtk::Box {
    let card = gtk::Box::builder()
        .spacing(10)
        .css_classes(["notice-card"])
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    crate::ui::name(&card, &item.title);
    card.append(&badge(item));
    let body = adw::WrapBox::builder()
        .child_spacing(10)
        .line_spacing(6)
        .hexpand(true)
        .build();
    body.append(&words(item, 28));
    for (i, (label, act)) in item.buttons.iter().enumerate() {
        let button = press_button(label, act, i == 0, on);
        button.set_valign(gtk::Align::Center);
        body.append(&button);
    }
    card.append(&body);
    let close = hide_button(item, &["flat", "circular"]);
    close.set_icon_name("window-close-symbolic");
    close.set_valign(gtk::Align::Start);
    let (kind, handler) = (item.kind, Rc::clone(on));
    close.connect_clicked(move |_| handler(Event::CloseCard(kind)));
    card.append(&close);
    card
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(id: AccountId) -> Item {
        Item::grant(
            id,
            "dana@example.com has not allowed Penguin Mail to read mail",
        )
    }

    #[test]
    fn a_notice_is_added_once_and_counted() {
        let mut items = Items::default();
        assert_eq!(items.count(), 0);
        items.put(grant(1));
        items.put(grant(1));
        items.put(Item::keyring());
        assert_eq!(items.count(), 2);
    }

    #[test]
    fn hide_takes_a_notice_out_of_the_count_until_it_goes_and_returns() {
        let mut items = Items::default();
        items.put(grant(1));
        items.hide(Kind::Grant(1));
        items.put(grant(1));
        assert_eq!(items.count(), 0, "an update of the words keeps it hidden");
        items.remove(Kind::Grant(1));
        items.put(grant(1));
        assert_eq!(items.count(), 1, "it came back after it went away");
    }

    #[test]
    fn a_hidden_storage_warning_returns_when_the_level_changes() {
        let mut items = Items::default();
        items.put(Item::storage(1, "a@b.c", "a@b.c is 95% full", false));
        items.hide(Kind::Storage(1));
        items.put(Item::storage(1, "a@b.c", "a@b.c is 96% full", false));
        assert_eq!(items.count(), 0);
        items.put(Item::storage(1, "a@b.c", "a@b.c is full", true));
        assert_eq!(items.count(), 1);
    }

    #[test]
    fn only_sign_in_and_certificate_notices_are_cards() {
        let mut items = Items::default();
        items.put(grant(1));
        items.put(Item::keyring());
        items.put(Item::storage(1, "a@b.c", "full", true));
        assert!(items.cards().is_empty());
        items.put(Item::sign_in(2, "a@b.c", false));
        items.put(Item::certificate(3, "c@d.e"));
        assert_eq!(items.cards().len(), 2);
        assert_eq!(items.count(), 5);
        assert!(items.shown()[0].urgent, "urgent ones list first");
    }

    #[test]
    fn an_online_accounts_notice_is_a_card_only_when_mail_stopped() {
        use mailrs_client::goa_notice::{Notice, shown};
        let address = "a@b.c".to_string();
        for (notice, card) in [
            (
                Notice::SignInAgain {
                    address: address.clone(),
                },
                true,
            ),
            (Notice::MailOff { address }, false),
            (Notice::Unreachable, false),
        ] {
            let mut items = Items::default();
            items.put(Item::goa(&shown(&notice)));
            assert_eq!(items.cards().len(), usize::from(card), "{notice:?}");
        }
    }

    #[test]
    fn a_new_online_accounts_notice_shows_after_an_older_one_was_hidden() {
        use mailrs_client::goa_notice::{Notice, shown};
        let address = "a@b.c".to_string();
        let mut items = Items::default();
        let off = Notice::MailOff {
            address: address.clone(),
        };
        items.put(Item::goa(&shown(&off)));
        items.hide(Kind::Goa);
        items.put(Item::goa(&shown(&off)));
        assert_eq!(items.count(), 0, "the same notice stays hidden");
        items.put(Item::goa(&shown(&Notice::SignInAgain { address })));
        assert_eq!(items.cards().len(), 1);
    }

    #[test]
    fn closing_a_card_leaves_the_notice_in_the_bell() {
        let mut items = Items::default();
        items.put(Item::sign_in(2, "a@b.c", false));
        items.close_card(Kind::SignIn(2));
        assert!(items.cards().is_empty());
        assert_eq!(items.count(), 1);
    }

    #[test]
    fn replacing_a_group_drops_the_ones_left_out() {
        let mut items = Items::default();
        items.put(grant(1));
        items.put(grant(2));
        items.put(Item::keyring());
        items.replace_group(|k| matches!(k, Kind::Grant(_)), vec![grant(2)]);
        assert_eq!(items.count(), 2);
        assert!(items.shown().iter().all(|i| i.kind != Kind::Grant(1)));
    }

    #[test]
    fn a_draw_with_nothing_new_is_skipped() {
        let mut items = Items::default();
        items.put(grant(1));
        assert!(items.changed().is_some());
        assert!(items.changed().is_none());
        items.hide(Kind::Grant(1));
        assert!(items.changed().is_some());
    }

    #[test]
    fn each_kind_maps_to_its_action() {
        let first = |item: Item| item.buttons[0].1.clone();
        assert_eq!(first(Item::sign_in(4, "a@b.c", true)), Act::SignIn(4));
        assert_eq!(first(Item::certificate(4, "a@b.c")), Act::Certificate(4));
        assert_eq!(first(grant(4)), Act::Grant(4));
        assert_eq!(first(Item::keyring()), Act::CopyCommand);
        assert_eq!(
            first(Item::storage(4, "a@b.c", "full", true)),
            Act::ReviewStorage {
                email: "a@b.c".into(),
                full: true
            }
        );
        let news = crate::update::Banner {
            title: "Penguin Mail 2 is available".into(),
            button: Some(("Install".into(), "app.install-update")),
        };
        assert_eq!(
            first(Item::update(&news, 0)),
            Act::Action("app.install-update")
        );
        let content = NoticeContent {
            urgent: false,
            title: "x".into(),
            buttons: vec![(GoaAction::OpenOnlineAccounts, "Open".into())],
        };
        assert_eq!(
            first(Item::goa(&content)),
            Act::Goa(GoaAction::OpenOnlineAccounts)
        );
    }

    #[test]
    fn an_update_without_a_button_has_none() {
        let news = crate::update::Banner {
            title: "Installing".into(),
            button: None,
        };
        assert!(Item::update(&news, 1).buttons.is_empty());
    }
}
