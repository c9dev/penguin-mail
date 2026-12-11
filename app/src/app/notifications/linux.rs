use gtk::gio;
use gtk::prelude::*;

use super::{Action, Actions};

mod direct;

pub(super) struct Desktop {
    app: gio::Application,
    /// Set in the Snap, where GIO's portal route cannot name the app.
    direct: Option<direct::Direct>,
}

impl Desktop {
    pub fn new(app: &gio::Application, _demo: bool) -> Self {
        Self {
            app: app.clone(),
            direct: cfg!(feature = "packaging-snap").then(|| direct::Direct::new(app)),
        }
    }

    pub fn post(&self, id: &str, title: &str, subtitle: &str, body: &str, actions: Actions) {
        match &self.direct {
            Some(direct) => {
                let request = direct::Request::new(id, title, subtitle, body, &actions);
                let direct = direct.clone();
                gtk::glib::spawn_future_local(async move {
                    if let Err(err) = direct.send(request).await {
                        tracing::warn!(error = %err, "the desktop refused a notification");
                    }
                });
            }
            None => self.through_gio(id, title, subtitle, body, actions),
        }
    }

    /// Posts and says whether the desktop accepted it. GIO's own route
    /// reports nothing back, so there it counts as accepted.
    pub async fn post_checked(
        &self,
        id: &str,
        title: &str,
        subtitle: &str,
        body: &str,
        actions: Actions,
    ) -> bool {
        let Some(direct) = &self.direct else {
            self.through_gio(id, title, subtitle, body, actions);
            return true;
        };
        match direct
            .send(direct::Request::new(id, title, subtitle, body, &actions))
            .await
        {
            Ok(()) => true,
            Err(err) => {
                tracing::warn!(error = %err, "the desktop refused a notification");
                false
            }
        }
    }

    fn through_gio(&self, id: &str, title: &str, subtitle: &str, body: &str, actions: Actions) {
        let notification = gio::Notification::new(title);
        // GIO has no subtitle field; keep the subject as plain text.
        let text = [subtitle, body]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if !text.is_empty() {
            notification.set_body(Some(&text));
        }
        notification.set_icon(&gio::ThemedIcon::new(crate::APP_ID));
        if actions.open == Some(Action::OpenEvent) {
            notification.set_priority(gio::NotificationPriority::High);
        } else {
            notification.set_category(Some("email.arrived"));
        }
        if let Some(open) = actions.open {
            let (action, target) = open.destination(&actions.target);
            notification.set_default_action_and_target_value(
                &format!("app.{action}"),
                Some(&target.to_variant()),
            );
        }
        for button in actions.buttons {
            let (action, target) = button.destination(&actions.target);
            notification.add_button_with_target_value(
                &button.label(),
                &format!("app.{action}"),
                Some(&target.to_variant()),
            );
        }
        self.app.send_notification(Some(id), &notification);
    }

    pub fn withdraw(&self, id: &str) {
        match &self.direct {
            Some(direct) => direct.withdraw(id),
            None => self.app.withdraw_notification(id),
        }
    }
}
