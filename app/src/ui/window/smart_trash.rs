//! Consent to trash matching Sent messages belongs to one smart mailbox.
use adw::prelude::*;
use mailrs_domain::Target;
use mailrs_client::press::smart_trash::{self, Sent};
use mailrs_client::wanted::{Screen, Wanted};
use mailrs_domain::translate::gettext;
use mailrs_sync::MovedFrom;

use super::Pressing;

impl Screen<Vec<Target>> for Pressing {
    fn is_showing(&self, targets: &Vec<Target>) -> bool {
        let parent = self
            .view
            .window()
            .unwrap_or_else(|| self.window.window.clone().upcast());
        parent.is_visible()
            && self.window.mailbox_of(&self.view) == self.mailbox
            && self.window.reach(&self.view).targets == *targets
    }
}

impl Pressing {
    pub(super) async fn prepare_smart_trash(
        &self,
        targets: Vec<Target>,
        from: MovedFrom,
    ) -> Option<MovedFrom> {
        if smart_trash::smart_of(&self.mailbox, &targets).is_none() {
            return Some(from);
        }
        let wanted = Wanted::new(self, self, self.window.reach(&self.view).targets);
        if !wanted.is_wanted() {
            return None;
        }
        let mailbox = self.mailbox.clone();
        let settings = self.window.settings_with(Clone::clone);
        let checked = wanted
            .wait(|this| {
                Box::pin(async move {
                    smart_trash::check(&this.window.core, &mailbox, &targets, &settings).await
                })
            })
            .await?;
        let (sent, question, smart) = match checked {
            Sent::Plain => return Some(from),
            Sent::Include(sent) => return Some(from.including_sent(sent)),
            Sent::Failed(line) => {
                wanted.on_screen(|this| this.window.toast(&line));
                return None;
            }
            Sent::Ask {
                sent,
                question,
                smart,
            } => (sent, question, smart),
        };
        let remember = gtk::CheckButton::with_label(&question.remember);
        let dialog = adw::AlertDialog::new(Some(&question.heading), Some(&question.body));
        dialog.set_extra_child(Some(&remember));
        dialog.add_responses(&[("cancel", &gettext("Cancel")), ("trash", &question.verb)]);
        dialog.set_response_appearance("trash", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let answer = wanted
            .wait(|this| {
                Box::pin(async move {
                    let parent = this
                        .view
                        .window()
                        .unwrap_or_else(|| this.window.window.clone().upcast());
                    dialog.choose_future(Some(&parent)).await
                })
            })
            .await?;
        if answer != "trash" {
            return None;
        }
        if remember.is_active() {
            wanted.on_screen(|this| {
                if let Some(app) = this.window.app.upgrade()
                    && let Some(change) =
                        app.settings_with(|s| smart_trash::remembered(s, &smart))
                {
                    app.change_settings(change);
                }
            });
        }
        Some(from.including_sent(sent))
    }
}
