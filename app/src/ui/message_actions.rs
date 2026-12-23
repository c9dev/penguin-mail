//! Message actions on screen: the section of them every More menu shares,
//! and the group on the Reading page of Preferences where the person adds
//! them. Running one is the window's (`ui::window::message_actions`).

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gio, glib};

use crate::app::App;
use mailrs_client::assistant::sources::mcp::{join_command_line, split_command_line};
use mailrs_client::message_actions::{
    self as runner, Destination, Event, Facts, Leave, MessageAction, Outcome, Reply,
};
use mailrs_client::packaging::BUILT_FOR;
use mailrs_client::settings::Change;
use mailrs_domain::translate::{fill, gettext, with_reason};

thread_local! {
    /// One menu for every conversation view, so a change in Preferences
    /// reaches each More menu and each list row's menu at once.
    static SECTION: gio::Menu = gio::Menu::new();
}

/// The More menu's section of message actions.
pub fn section() -> gio::Menu {
    SECTION.with(Clone::clone)
}

/// Whether the menus list `action`, and this package can start a program
/// at all.
fn listed(action: &MessageAction) -> bool {
    action.listed() && runner::runs_in(BUILT_FOR)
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

/// What went wrong in a run of the action named `name`, for a toast, or
/// `None` when it worked.
pub fn trouble(name: &str, outcome: &Outcome) -> Option<String> {
    let action = [("action", name)];
    Some(match outcome {
        Outcome::Done(_) | Outcome::Stopped => return None,
        Outcome::Failed {
            code: Some(code),
            said,
        } => {
            let code = code.to_string();
            let values = [("action", name), ("code", code.as_str())];
            match said {
                Some(said) => with_reason(
                    &gettext("{action} failed with status {code}: {reason}"),
                    said,
                    &values,
                ),
                None => fill(&gettext("{action} failed with status {code}"), &values),
            }
        }
        Outcome::Failed { code: None, said } => match said {
            Some(said) => with_reason(&gettext("{action} failed: {reason}"), said, &action),
            None => fill(&gettext("{action} was stopped"), &action),
        },
        Outcome::TimedOut => fill(&gettext("{action} took too long and was stopped"), &action),
        Outcome::NotStarted(reason) => with_reason(
            &gettext("Could not start {action}: {reason}"),
            reason,
            &action,
        ),
    })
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
        .description(gettext(
            "Programs a message can be handed to from its menu. The program gets the \
             message as an .eml file in place of %f, a JSON payload on its input, and its \
             headers in variables that start with PENGUIN_MAIL_. An encrypted message is \
             handed over as it arrived, still encrypted.",
        ))
        .build();
    if let Some(sandbox) = BUILT_FOR.sandbox_name() {
        group.set_description(Some(&fill(
            &gettext(
                "Off in this package: {sandbox} keeps Penguin Mail from starting programs on \
                 your computer. Install Penguin Mail another way to use message actions.",
            ),
            &[("sandbox", sandbox)],
        )));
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
        let command = join_command_line(&action.env, &action.command, &action.args);
        // What runs with nobody pressing anything is said in the list.
        let said = match new_mail_in_words(action) {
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
        crate::ui::name(
            &enabled,
            &fill(
                &gettext("Turn {action} On or Off"),
                &[("action", &action.name)],
            ),
        );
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
        crate::ui::name(
            &edit,
            &fill(&gettext("Edit {action}"), &[("action", &action.name)]),
        );
        let remove = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .tooltip_text(gettext("Remove"))
            .build();
        crate::ui::name(
            &remove,
            &fill(&gettext("Remove {action}"), &[("action", &action.name)]),
        );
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

/// Which new mail runs `action`, for its row, or `None` when none does.
fn new_mail_in_words(action: &MessageAction) -> Option<String> {
    action
        .on_new_mail
        .then(|| match action.accounts.is_empty() {
            true => gettext("Runs on new mail in every account"),
            false => fill(
                &gettext("Runs on new mail in {accounts}"),
                &[("accounts", &action.accounts.join(", "))],
            ),
        })
}

/// What a test run came to, for the dialog's toast. A test changes
/// nothing, so this says what the reply would have done.
fn tested(name: &str, outcome: &Outcome) -> String {
    let Outcome::Done(reply) = outcome else {
        return trouble(name, outcome).unwrap_or_default();
    };
    let asked = asked_for(reply);
    match (&reply.toast, asked.is_empty()) {
        (None, true) => gettext("It worked and asked for nothing"),
        (Some(said), true) => fill(&gettext("It worked and said: {said}"), &[("said", said)]),
        (None, false) => fill(
            &gettext("It worked and asked for: {changes}"),
            &[("changes", &asked.join(", "))],
        ),
        (Some(said), false) => fill(
            &gettext("It worked and said: {said}. It asked for: {changes}"),
            &[("said", said), ("changes", &asked.join(", "))],
        ),
    }
}

/// The follow-ups `reply` asks for, each in a few words.
fn asked_for(reply: &Reply) -> Vec<String> {
    let mut asked = Vec::new();
    if let Some(label) = &reply.label {
        asked.push(fill(&gettext("label {label}"), &[("label", label)]));
    }
    if let Some(label) = &reply.remove_label {
        asked.push(fill(
            &gettext("take off label {label}"),
            &[("label", label)],
        ));
    }
    match reply.flag {
        Some(Some(color)) => {
            asked.push(fill(&gettext("{color} flag"), &[("color", &color.name())]));
        }
        Some(None) => asked.push(gettext("take off the flag")),
        None => {}
    }
    match reply.mark_read {
        Some(true) => asked.push(gettext("mark read")),
        Some(false) => asked.push(gettext("mark unread")),
        None => {}
    }
    if reply.draft_reply.is_some() {
        asked.push(gettext("draft a reply"));
    }
    match reply.destination() {
        Some(Destination::Junk) => asked.push(gettext("mark as junk")),
        Some(Destination::NotJunk) => asked.push(gettext("mark as not junk")),
        Some(Destination::Named(name)) => {
            asked.push(fill(&gettext("move to {folder}"), &[("folder", name)]))
        }
        Some(Destination::Later(at)) => asked.push(fill(
            &gettext("remind you {when}"),
            &[(
                "when",
                &mailrs_client::format::future_date(at, chrono::Local::now()),
            )],
        )),
        Some(Destination::Archive) => asked.push(gettext("archive")),
        None => {}
    }
    asked
}

/// Runs `action` as Send Test Message does, on the newest message of the
/// conversation open in the main window, and puts what came of it in
/// `answer`, in full: a toast would cut a long answer short. Nothing the
/// program answers is carried out.
fn test_run(app: &Rc<App>, action: MessageAction, answer: &gtk::Label) {
    answer.set_visible(true);
    let Some(target) = app.window().and_then(|window| window.viewed()) else {
        return answer.set_label(&gettext(
            "Open a conversation in the window first, to test with its newest message",
        ));
    };
    let Some(account) = app
        .mail_accounts()
        .into_iter()
        .find(|account| account.id == target.account_id)
        .map(|account| account.email)
    else {
        return;
    };
    answer.set_label(&fill(
        &gettext("Testing {action}…"),
        &[("action", &action.name)],
    ));
    let (core, db, actions) = (
        Rc::clone(&app.core),
        app.core.db.clone(),
        app.core.actions(),
    );
    let (folder, leave) = (runner::folder(), Leave::now());
    let answer = answer.downgrade();
    glib::spawn_future_local(async move {
        let name = action.name.clone();
        let ran = core
            .call(async move {
                let (account_id, thread_id) = (target.account_id, target.thread_id.clone());
                let messages = db
                    .read(move |c| {
                        mailrs_store::messages::thread_messages(c, account_id, &thread_id)
                    })
                    .await?;
                let meta = runner::pick(messages, None)
                    .ok_or_else(|| anyhow::anyhow!(gettext("the message is gone")))?;
                let raw = actions.export_message(account_id, &meta.id).await?;
                let facts = Facts::of(Event::Test, &meta, &account, "");
                Ok::<_, anyhow::Error>(
                    runner::run(&action, &raw, &facts, &folder, runner::TIMEOUT, leave).await,
                )
            })
            .await;
        let words = match ran {
            Ok(Outcome::Stopped) => return,
            Ok(outcome) => tested(&name, &outcome),
            Err(err) => with_reason(
                &gettext("Could not run {action}: {reason}"),
                &err,
                &[("action", &name)],
            ),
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
        .description(gettext(
            "The command runs on this computer with no shell, as in \
             file-message --to support %f. Put NAME=value in front for the environment. \
             Exit status 0 means it worked.",
        ))
        .build();
    let name = adw::EntryRow::builder().title(gettext("Name")).build();
    let command = adw::EntryRow::builder()
        .title(gettext("Command Line"))
        .build();
    group.add(&name);
    group.add(&command);

    // What hands the program a message, as a webhook's form lists the
    // events it is sent. New mail is off until the person turns it on.
    let events = adw::PreferencesGroup::builder()
        .title(gettext("Runs On"))
        .build();
    let in_menus = adw::SwitchRow::builder()
        .title(gettext("Message Menus"))
        .subtitle(gettext("List it in a message's menu and the More menu"))
        .active(saved.as_ref().is_none_or(|action| action.in_menus))
        .build();
    let on_new_mail = adw::SwitchRow::builder()
        .title(gettext("New Mail"))
        .subtitle(gettext(
            "Hand it each new message in the inbox while Penguin Mail runs",
        ))
        .active(saved.as_ref().is_some_and(|action| action.on_new_mail))
        .build();
    // Each choice of the Accounts row and the accounts it stands for: all
    // of them first, then each one.
    let mut choices: Vec<(String, Vec<String>)> = vec![(gettext("All Accounts"), Vec::new())];
    choices.extend(
        app.mail_accounts()
            .into_iter()
            .map(|account| (account.email.clone(), vec![account.email])),
    );
    let watched = saved
        .as_ref()
        .map(|action| action.accounts.clone())
        .unwrap_or_default();
    // Several accounts written into the settings file by hand, or one
    // removed since, stay a choice, so saving keeps them.
    let chosen = choices
        .iter()
        .position(|(_, accounts)| *accounts == watched)
        .unwrap_or_else(|| {
            choices.push((watched.join(", "), watched));
            choices.len() - 1
        });
    let labels: Vec<&str> = choices.iter().map(|(label, _)| label.as_str()).collect();
    let accounts = adw::ComboRow::builder()
        .title(gettext("Accounts"))
        .model(&gtk::StringList::new(&labels))
        .selected(chosen as u32)
        .build();
    events.add(&in_menus);
    events.add(&on_new_mail);
    events.add(&accounts);
    let caution = gettext(
        "Anyone can send mail that reaches this program. If it is an AI agent, what a \
         message says can steer it, so give it only the tools the job needs.",
    );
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
        .description(gettext(
            "Hands the newest message of the open conversation to the program with the event \
             test, and shows what it answered. Nothing it asks for is done.",
        ))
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
        command.set_text(&join_command_line(
            &action.env,
            &action.command,
            &action.args,
        ));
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

    let saved_enabled = saved.as_ref().is_none_or(|action| action.enabled);
    let was = saved.map(|action| action.name);
    let (weak, kept) = (Rc::downgrade(app), was.clone());
    // Reads the dialog into an action, or says what is missing.
    let enabled = saved_enabled;
    let read = move || -> Result<MessageAction, String> {
        let typed = name.text().trim().to_string();
        if typed.is_empty() {
            return Err(gettext("Give the action a name"));
        }
        let taken = weak.upgrade().is_some_and(|app| {
            app.settings()
                .message_actions
                .iter()
                .any(|a| a.name == typed && kept.as_deref() != Some(typed.as_str()))
        });
        if taken {
            return Err(gettext("Another action has that name"));
        }
        let line = split_command_line(&command.text()).map_err(|problem| {
            fill(
                &gettext("The command line does not read: {problem}"),
                &[("problem", &problem)],
            )
        })?;
        if !in_menus.is_active() && !on_new_mail.is_active() {
            return Err(gettext("Turn on Message Menus or New Mail"));
        }
        Ok(MessageAction {
            name: typed,
            command: line.command,
            args: line.args,
            env: line.env,
            enabled,
            in_menus: in_menus.is_active(),
            on_new_mail: on_new_mail.is_active(),
            accounts: choices
                .get(accounts.selected() as usize)
                .map(|(_, accounts)| accounts.clone())
                .unwrap_or_default(),
        })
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
