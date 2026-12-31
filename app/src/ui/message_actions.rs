//! Message actions on screen: the section of them every More menu shares,
//! and the group on the Reading page of Preferences where the person adds
//! them. Running one is the window's (`ui::window::message_actions`).

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gio, glib};

use crate::app::App;
use mailrs_client::message_actions::form::{self, listed};
use mailrs_client::message_actions::hand::{Handing, hand_over};
use mailrs_client::message_actions::{self as runner, Event, Leave, MessageAction, Outcome, words};
use mailrs_client::packaging::BUILT_FOR;
use mailrs_client::settings::Change;
use mailrs_domain::translate::gettext;

thread_local! {
    /// One menu for every conversation view, so a change in Preferences
    /// reaches each More menu and each list row's menu at once.
    static SECTION: gio::Menu = gio::Menu::new();
}

/// The More menu's section of message actions.
pub fn section() -> gio::Menu {
    SECTION.with(Clone::clone)
}

/// Lists `actions` in the shared section. An item runs on what the view
/// reaches, and a window that cannot run one, such as a loose message's,
/// leaves it out.
pub fn list(actions: &[MessageAction]) {
    SECTION.with(|section| {
        section.remove_all();
        for action in actions.iter().filter(|a| listed(a)) {
            let item = gio::MenuItem::new(Some(&menu_label(&action.name)), None);
            item.set_action_and_target_value(
                Some("win.run-action"),
                Some(&action.name.to_variant()),
            );
            item.set_attribute_value("hidden-when", Some(&"action-missing".to_variant()));
            section.append_item(&item);
        }
    });
}

/// `name` as a menu shows it: GTK reads `_` in a menu label as the mark of
/// a shortcut key, so each one is doubled to show as itself.
fn menu_label(name: &str) -> String {
    name.replace('_', "__")
}

/// The items for one message's menu: each action, carrying its name and
/// the message id.
pub fn for_message(actions: &[MessageAction], message_id: &str) -> gio::Menu {
    let section = gio::Menu::new();
    for action in actions.iter().filter(|a| listed(a)) {
        let item = gio::MenuItem::new(Some(&menu_label(&action.name)), None);
        item.set_action_and_target_value(
            Some("win.message-run-action"),
            Some(&(action.name.as_str(), message_id).to_variant()),
        );
        section.append_item(&item);
    }
    section
}

/// The Message Actions group: a row per action and an Add button.
pub fn group(app: &Rc<App>) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Message Actions"))
        .description(words::about(BUILT_FOR))
        .build();
    if !runner::runs_in(BUILT_FOR) {
        return group;
    }
    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .tooltip_text(gettext("Add Action"))
        .build();
    crate::ui::name(&add, &gettext("Add Action"));
    group.set_header_suffix(Some(&add));
    let list = Rc::new(List {
        app: Rc::downgrade(app),
        group: group.downgrade(),
        rows: RefCell::new(Vec::new()),
    });
    list.fill();
    // The button keeps the list alive for as long as the page shows it.
    add.connect_clicked(move |_| list.edit(None));
    group
}

struct List {
    app: Weak<App>,
    group: glib::WeakRef<adw::PreferencesGroup>,
    rows: RefCell<Vec<adw::ActionRow>>,
}

impl List {
    /// Builds a row per saved action, replacing any rows there were.
    fn fill(self: &Rc<Self>) {
        let (Some(app), Some(group)) = (self.app.upgrade(), self.group.upgrade()) else {
            return;
        };
        for row in self.rows.take() {
            group.remove(&row);
        }
        let rows = app
            .settings()
            .message_actions
            .iter()
            .map(|action| {
                let row = self.row(action);
                group.add(&row);
                row
            })
            .collect();
        *self.rows.borrow_mut() = rows;
    }

    fn row(self: &Rc<Self>, action: &MessageAction) -> adw::ActionRow {
        let command = form::command_line(action);
        // What runs with nobody pressing anything is said in the list.
        let said = match words::new_mail_in_words(action) {
            Some(words) => format!("{command}\n{words}"),
            None => command,
        };
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&action.name))
            .subtitle(glib::markup_escape_text(&said))
            .subtitle_lines(3)
            .build();
        // On and off in the list, as a webhook's Active box is, so pausing
        // an action keeps it whole for later.
        let enabled = gtk::Switch::builder()
            .active(action.enabled)
            .valign(gtk::Align::Center)
            .build();
        crate::ui::name(&enabled, &words::switch_name(&action.name));
        row.add_suffix(&enabled);
        let (weak, saved) = (Rc::downgrade(self), action.clone());
        enabled.connect_active_notify(move |switch| {
            let Some(list) = weak.upgrade() else {
                return;
            };
            if let Some(app) = list.app.upgrade() {
                let mut action = saved.clone();
                action.enabled = switch.is_active();
                app.change_settings(Change::SaveMessageAction {
                    was: Some(saved.name.clone()),
                    action,
                });
            }
            // The rows carry the action as saved, so they are built again,
            // once this switch's own signal is over.
            glib::idle_add_local_once(move || list.fill());
        });
        let edit = gtk::Button::builder()
            .icon_name("document-edit-symbolic")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .tooltip_text(gettext("Edit"))
            .build();
        crate::ui::name(&edit, &words::edit_name(&action.name));
        let remove = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .tooltip_text(gettext("Remove"))
            .build();
        crate::ui::name(&remove, &words::remove_name(&action.name));
        row.add_suffix(&edit);
        row.add_suffix(&remove);
        let (weak, saved) = (Rc::downgrade(self), action.clone());
        edit.connect_clicked(move |_| {
            if let Some(list) = weak.upgrade() {
                list.edit(Some(saved.clone()));
            }
        });
        let (weak, name) = (Rc::downgrade(self), action.name.clone());
        remove.connect_clicked(move |_| {
            if let Some(list) = weak.upgrade() {
                list.change(Change::RemoveMessageAction(name.clone()));
            }
        });
        row
    }

    fn change(self: &Rc<Self>, change: Change) {
        if let Some(app) = self.app.upgrade() {
            app.change_settings(change);
        }
        self.fill();
    }

    /// Opens the Add Action dialog, or the Edit one for `saved`.
    fn edit(self: &Rc<Self>, saved: Option<MessageAction>) {
        let (Some(app), Some(group)) = (self.app.upgrade(), self.group.upgrade()) else {
            return;
        };
        let weak = Rc::downgrade(self);
        editor(&app, &group, saved, move |was, action| {
            if let Some(list) = weak.upgrade() {
                list.change(Change::SaveMessageAction { was, action });
            }
        });
    }
}

/// Runs `action` as Send Test Message does, on the newest message of the
/// conversation open in the main window, and puts what came of it in
/// `answer`, in full: a toast would cut a long answer short. Nothing the
/// program answers is carried out.
fn test_run(app: &Rc<App>, action: MessageAction, answer: &gtk::Label) {
    answer.set_visible(true);
    let Some(target) = app.window().and_then(|window| window.viewed()) else {
        return answer.set_label(&words::nothing_to_test());
    };
    let Some(account) = mailrs_domain::without_place(&app.mail_accounts())
        .into_iter()
        .find(|account| account.id == target.account_id)
        .map(|account| account.email)
    else {
        return;
    };
    answer.set_label(&words::testing(&action.name));
    let core = Rc::clone(&app.core);
    let handing = Handing {
        event: Event::Test,
        target: mailrs_domain::Target {
            message_id: None,
            ..target
        },
        account,
        mailbox: String::new(),
        leave: Leave::now(),
    };
    let answer = answer.downgrade();
    glib::spawn_future_local(async move {
        let name = action.name.clone();
        let words = match hand_over(&core, action, handing).await {
            Ok((_, Outcome::Stopped)) => return,
            Ok((_, outcome)) => words::tested(&name, &outcome),
            Err(err) => words::could_not_run(&name, &err),
        };
        if let Some(answer) = answer.upgrade() {
            answer.set_label(&words);
            // A screen reader hears nothing of a label that changes on
            // its own. The window says it: GTK sends nothing for an
            // announcement made on the label itself.
            if let Some(root) = answer.root() {
                root.announce(&words, gtk::AccessibleAnnouncementPriority::Medium);
            }
        }
    });
}

/// The Add Action and Edit dialog. `on_save` gets the name the action had
/// and the action as saved.
fn editor(
    app: &Rc<App>,
    parent: &impl IsA<gtk::Widget>,
    saved: Option<MessageAction>,
    on_save: impl Fn(Option<String>, MessageAction) + 'static,
) {
    let editing = saved.is_some();
    let group = adw::PreferencesGroup::builder()
        .description(words::about_command())
        .build();
    let name = adw::EntryRow::builder().title(gettext("Name")).build();
    let command = adw::EntryRow::builder()
        .title(gettext("Command Line"))
        .build();
    group.add(&name);
    group.add(&command);

    // What hands the program a message. New mail is off until the person
    // turns it on.
    let typed = form::Typed::of(saved.as_ref());
    let runs_on = words::runs_on();
    let events = adw::PreferencesGroup::builder()
        .title(&runs_on.title)
        .build();
    let in_menus = adw::SwitchRow::builder()
        .title(&runs_on.menus)
        .subtitle(&runs_on.menus_detail)
        .active(typed.in_menus)
        .build();
    let on_new_mail = adw::SwitchRow::builder()
        .title(&runs_on.new_mail)
        .subtitle(&runs_on.new_mail_detail)
        .active(typed.on_new_mail)
        .build();
    let addresses: Vec<String> = mailrs_domain::without_place(&app.mail_accounts())
        .into_iter()
        .map(|account| account.email)
        .collect();
    let (choices, chosen) = form::account_choices(&addresses, &typed.accounts);
    let labels: Vec<&str> = choices.iter().map(|choice| choice.label.as_str()).collect();
    let accounts = adw::ComboRow::builder()
        .title(&runs_on.accounts)
        .model(&gtk::StringList::new(&labels))
        .selected(chosen as u32)
        .build();
    events.add(&in_menus);
    events.add(&on_new_mail);
    events.add(&accounts);
    let caution = runs_on.caution;
    let (shown, said) = (accounts.downgrade(), events.downgrade());
    let explain = move |row: &adw::SwitchRow| {
        if let (Some(accounts), Some(group)) = (shown.upgrade(), said.upgrade()) {
            accounts.set_visible(row.is_active());
            group.set_description(row.is_active().then_some(caution.as_str()));
        }
    };
    explain(&on_new_mail);
    on_new_mail.connect_active_notify(explain);

    // A test delivery, as webhooks offer: it runs the command as typed,
    // saved or not, and changes nothing.
    let trial = adw::PreferencesGroup::builder()
        .description(words::about_test())
        .build();
    let test = adw::ButtonRow::builder()
        .title(gettext("Send Test Message"))
        .build();
    trial.add(&test);
    // What the last test came to, below the button, wrapped in full.
    let answer = gtk::Label::builder()
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .selectable(true)
        .margin_top(12)
        .visible(false)
        .build();
    answer.update_property(&[gtk::accessible::Property::Label(&gettext("Test Result"))]);
    trial.add(&answer);
    if let Some(action) = &saved {
        name.set_text(&action.name);
        command.set_text(&form::command_line(action));
    }

    let page = adw::PreferencesPage::new();
    page.add(&group);
    page.add(&events);
    page.add(&trial);
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&page));
    let save = gtk::Button::builder()
        .label(if editing {
            gettext("Save")
        } else {
            gettext("Add")
        })
        .css_classes(["suggested-action"])
        .build();
    let cancel = gtk::Button::with_label(&gettext("Cancel"));
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    header.pack_start(&cancel);
    header.pack_end(&save);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&toasts));
    let dialog = adw::Dialog::builder()
        .title(if editing {
            gettext("Edit Action")
        } else {
            gettext("Add Action")
        })
        .content_width(560)
        .content_height(640)
        .child(&toolbar)
        .build();

    let was = saved.map(|action| action.name);
    let (weak, kept) = (Rc::downgrade(app), was.clone());
    // Reads the dialog into an action, or says what is missing.
    let read = move || -> Result<MessageAction, String> {
        let typed = form::Typed {
            was: kept.clone(),
            name: name.text().to_string(),
            command: command.text().to_string(),
            in_menus: in_menus.is_active(),
            on_new_mail: on_new_mail.is_active(),
            accounts: choices
                .get(accounts.selected() as usize)
                .map(|choice| choice.accounts.clone())
                .unwrap_or_default(),
        };
        let app = weak.upgrade();
        let saved = app.as_ref().map(|app| app.settings());
        form::read(&typed, saved.as_ref().map_or(&[], |s| &s.message_actions))
    };
    let read = Rc::new(read);

    let (tester, weak, overlay) = (Rc::clone(&read), Rc::downgrade(app), toasts.downgrade());
    test.connect_activated(move |_| {
        let (Some(app), Some(toasts)) = (weak.upgrade(), overlay.upgrade()) else {
            return;
        };
        match tester() {
            Ok(action) => test_run(&app, action, &answer),
            Err(problem) => toasts.add_toast(crate::ui::toast(&problem)),
        }
    });

    let closer = dialog.clone();
    cancel.connect_clicked(move |_| {
        closer.close();
    });
    let closer = dialog.clone();
    save.connect_clicked(move |_| match read() {
        Ok(action) => {
            closer.close();
            on_save(was.clone(), action);
        }
        Err(problem) => toasts.add_toast(crate::ui::toast(&problem)),
    });
    dialog.present(Some(parent));
}
