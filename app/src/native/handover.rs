//! The one place a GTK window opens on Swift's behalf.
//!
//! A SwiftUI view asks for a window still drawn by GTK by intent, through
//! `ffi`'s `Handover`, which hands the request to the app on its main
//! thread. Each request opens what the GTK window's own menu item or
//! shortcut opens, so nothing here is new behaviour. The list of requests
//! shrinks as windows move to SwiftUI, until it is empty.

use std::rc::Rc;

use gtk::prelude::*;
use mailrs_ffi::HandoverRequest;

use crate::app::App;

/// Opens the GTK window `request` asks for, in front of the main window.
// The native host calls this once it starts; until then nothing does.
#[expect(dead_code, reason = "the native host's start wires it in")]
pub(crate) fn handle(app: &Rc<App>, request: HandoverRequest) {
    let window = app.show_window();
    let action = match request {
        HandoverRequest::AddAccount => "win.add-account",
        HandoverRequest::OpenCalendar => "win.show-calendar",
        HandoverRequest::OpenContacts => "win.show-contacts",
        HandoverRequest::OpenAssistant => {
            window.show_assistant();
            return;
        }
        HandoverRequest::OpenPreferences { page } => {
            if !window.show_preferences_page(&page) {
                tracing::warn!(page, "Preferences has no page of this name; showing its first");
            }
            return;
        }
    };
    let _ = WidgetExt::activate_action(&window.window, action, None);
}
