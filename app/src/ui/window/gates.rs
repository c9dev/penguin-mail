//! The `win.*` gates of the main window and a separate window. The table
//! itself, with what it reads, is `mailrs_client::press::gates`; this only
//! applies it to `gio` actions.

use adw::prelude::*;
use gtk::gio;

pub(super) use mailrs_client::press::gates::{Gate, OUTBOX, Scene, allows, outbox, table};

/// Sets each action of `map` the table names, and only the ones that
/// change. An action the map does not hold is left out.
pub(super) fn apply(map: &impl IsA<gio::ActionMap>, gates: &[Gate]) {
    for (name, on) in gates {
        if let Some(action) = map.lookup_action(name).and_downcast::<gio::SimpleAction>()
            && action.is_enabled() != *on
        {
            action.set_enabled(*on);
        }
    }
}
