//! Changes to the languages whose mail the reader leaves untranslated.

use std::rc::Rc;

use gtk::glib;
use mailrs_domain::translate::gettext;

use super::MainWindow;
use mailrs_client::open_thread::translation_card;
use mailrs_client::settings::Change;

impl MainWindow {
    /// Stops offering to translate messages in `language`, and says so on
    /// a toast whose Undo starts again. Preferences lists the languages
    /// too, for a later change of mind.
    pub(super) fn never_translate(self: &Rc<Self>, language: &'static str) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let set = move |never| Change::NeverTranslate {
            language: language.to_string(),
            never,
        };
        app.change_settings(set(true));
        let said = translation_card::never_line(language);
        let toast = adw::Toast::builder()
            .title(glib::markup_escape_text(&said))
            .button_label(gettext("Undo"))
            .timeout(6)
            .build();
        let weak = Rc::downgrade(&app);
        toast.connect_button_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.change_settings(set(false));
            }
        });
        self.toasts.add_toast(toast);
    }
}
