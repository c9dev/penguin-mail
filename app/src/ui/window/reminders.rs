//! Remind Me: archive now, back in the inbox later.

use std::rc::Rc;

use gtk::glib;

use super::MainWindow;
use crate::ui::conversation::ConversationView;
use mailrs_client::format::future_date;
use mailrs_client::press::Press;
use mailrs_domain::translate::gettext;

impl MainWindow {
    /// Archives what `view` reaches and brings it back to the inbox at `at`.
    pub(super) fn remind(self: &Rc<Self>, view: &Rc<ConversationView>, at: i64) {
        let when = future_date(at, chrono::Local::now());
        self.press(view, Press::Remind { at, when });
    }

    pub(super) fn remind_custom(self: &Rc<Self>) {
        let this = Rc::clone(self);
        // The question waits for the person; the mail it was asked for
        // is the one to remind, not whatever is open when they answer.
        let asked = self.conversation.read(|open| open.target());
        glib::spawn_future_local(async move {
            if let Some(at) = crate::ui::when::pick_time(
                &this.window,
                &gettext("Remind Me"),
                &gettext(
                    "The conversation leaves the inbox now and comes back at this time, \
                     marked unread.",
                ),
                &gettext("Remind Me"),
            )
            .await
                && asked
                    .as_ref()
                    .is_none_or(|target| this.conversation.is_showing(target))
            {
                let view = Rc::clone(&this.conversation);
                this.remind(&view, at);
            }
        });
    }

    /// Refreshes counts, and the list when it shows Remind Me.
    pub fn reminders_changed(self: &Rc<Self>) {
        self.scheduled_changed();
    }
}
