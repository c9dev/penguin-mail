//! Desktop delivery. Both platforms use the same app actions and their
//! validation; only macOS uses UserNotifications instead of GIO.

use std::cell::RefCell;
use std::collections::HashSet;

use gtk::gio;
use serde::{Deserialize, Serialize};

use mailrs_client::event_reminders::notice as reminder;
use mailrs_client::tasks::reminding;
use mailrs_client::notify;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::Desktop;
#[cfg(any(windows, test))]
mod toast_text;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::Desktop;
#[cfg(windows)]
pub(crate) use windows::post_action_notice;
#[cfg(not(any(target_os = "macos", windows)))]
mod linux;
#[cfg(not(any(target_os = "macos", windows)))]
use linux::Desktop;

pub(super) struct Notifications {
    desktop: Desktop,
    /// The ids posted and not taken back, which locking takes off the
    /// screen: their words and buttons would still be there.
    posted: RefCell<HashSet<String>>,
}

impl Notifications {
    pub fn new(app: &gio::Application, demo: bool) -> Self {
        Self {
            desktop: Desktop::new(app, demo),
            posted: RefCell::default(),
        }
    }

    /// Posts `notice` as `id`. A click hands back `token`.
    pub fn mail(&self, id: &str, token: &str, notice: &notify::Notice) {
        self.posted.borrow_mut().insert(id.to_string());
        self.desktop.post(
            id,
            &notice.title,
            &notice.subtitle,
            &notice.body,
            Actions {
                open: notice.target.as_ref().map(|_| Action::OpenMail),
                shows: notice.target.as_ref().map(notify::thread_shown_for),
                target: token.to_string(),
                buttons: notify::Button::ALL
                    .into_iter()
                    .chain([notify::Button::CopyCode])
                    .filter(|button| notice.buttons.contains(button))
                    .map(Action::Mail)
                    .collect(),
            },
        );
    }

    /// Posts a reminder and says whether the desktop accepted it.
    pub async fn reminder(&self, notice: &reminder::Notice) -> bool {
        self.posted.borrow_mut().insert(notice.id.clone());
        let actions = Actions {
            open: Some(Action::OpenEvent),
            shows: None,
            target: notice.target.clone(),
            buttons: notice
                .buttons
                .iter()
                .map(|button| match button {
                    reminder::Button::Join => Action::Join,
                    reminder::Button::Snooze => Action::Snooze,
                })
                .collect(),
        };
        #[cfg(not(any(target_os = "macos", windows)))]
        return self
            .desktop
            .post_checked(&notice.id, &notice.title, "", &notice.body, actions)
            .await;
        // These two report nothing back.
        #[cfg(any(target_os = "macos", windows))]
        {
            self.desktop
                .post(&notice.id, &notice.title, "", &notice.body, actions);
            true
        }
    }

    /// Posts a task's reminder, with Mark Done and Snooze, and says whether
    /// the desktop accepted it. A click opens the task.
    pub async fn task_reminder(&self, notice: &reminding::Notice, locked: bool) -> bool {
        self.posted.borrow_mut().insert(notice.id.clone());
        let actions = Actions {
            open: Some(Action::OpenTask),
            shows: None,
            target: notice.task.to_string(),
            buttons: reminding::Button::ALL
                .into_iter()
                .filter(|_| !locked)
                .map(|button| match button {
                    reminding::Button::Done => Action::TaskDone,
                    reminding::Button::Snooze => Action::TaskSnooze,
                })
                .collect(),
        };
        let reminding::Notice {
            id, title, body, ..
        } = notice;
        #[cfg(not(any(target_os = "macos", windows)))]
        return self.desktop.post_checked(id, title, "", body, actions).await;
        #[cfg(any(target_os = "macos", windows))]
        {
            self.desktop.post(id, title, "", body, actions);
            true
        }
    }

    pub fn withdraw(&self, id: &str) {
        self.posted.borrow_mut().remove(id);
        self.desktop.withdraw(id);
    }

    pub fn withdraw_all(&self) {
        let posted = self.posted.take();
        for id in posted {
            self.desktop.withdraw(&id);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Action {
    OpenMail,
    Mail(notify::Button),
    OpenEvent,
    Join,
    Snooze,
    OpenTask,
    TaskDone,
    TaskSnooze,
}

impl Action {
    fn label(self) -> String {
        match self {
            Self::Mail(button) => button.label(),
            Self::Join => reminder::Button::Join.label(),
            Self::Snooze => reminder::Button::Snooze.label(),
            Self::TaskSnooze => reminding::Button::Snooze.label(),
            Self::TaskDone => reminding::Button::Done.label(),
            Self::OpenMail | Self::OpenEvent | Self::OpenTask => {
                unreachable!("opening is not a button")
            }
        }
    }

    fn destination(self, target: &str) -> (&'static str, String) {
        match self {
            Self::OpenMail => (notify::CHOSEN, notify::parameter(target, notify::OPEN_KEY)),
            Self::Mail(button) => (notify::CHOSEN, notify::parameter(target, button.key())),
            Self::OpenEvent => (reminder::SHOW_EVENT, target.to_string()),
            Self::Join => (reminder::Button::Join.action(), target.to_string()),
            Self::Snooze => (reminder::Button::Snooze.action(), target.to_string()),
            Self::OpenTask => ("show-task", target.to_string()),
            Self::TaskDone => ("done-task", target.to_string()),
            Self::TaskSnooze => ("snooze-task", target.to_string()),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Actions {
    open: Option<Action>,
    /// The thread the mail notice is about, as `show-thread` takes it. A
    /// Windows toast opens it straight from this, so a click after the
    /// app restarted still opens that mail.
    #[serde(default)]
    shows: Option<String>,
    target: String,
    buttons: Vec<Action>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mail_buttons_keep_the_issued_token_and_reminders_keep_their_key() {
        for button in notify::Button::ALL {
            assert_eq!(
                Action::Mail(button).destination("token"),
                (notify::CHOSEN, notify::parameter("token", button.key()))
            );
        }
        assert_eq!(
            Action::OpenMail.destination("token"),
            (notify::CHOSEN, "token/default".into())
        );
        assert_eq!(
            Action::Snooze.destination("event"),
            (reminder::SNOOZE_REMINDER, "event".into())
        );
    }
}
