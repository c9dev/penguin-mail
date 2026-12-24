//! Move to Trash and Flag on the row under the pointer. Which buttons a
//! row offers is `mailrs_client::press::row_buttons`; this hands a click
//! to the window's presses.

use std::rc::Rc;

use mailrs_client::press::reach::Reach;
use mailrs_client::press::row_buttons::{RowButton, RowButtons, offered};
use mailrs_client::press::{Press, Scope};
use mailrs_domain::ThreadSummary;

use super::MainWindow;

impl MainWindow {
    pub(super) fn row_buttons(&self, row: &ThreadSummary) -> RowButtons {
        offered(&self.shown(), row)
    }

    pub(super) fn press_row(self: &Rc<Self>, row: &ThreadSummary, button: RowButton) {
        let Some(button) = self.row_buttons(row).press(button) else {
            return;
        };
        let view = Rc::clone(&self.conversation);
        let reach = Reach::row(row, self.shown());
        // Several selected rows reach more than this one, so losing one
        // of them moves nothing on.
        let open = self.reach(&view).targets == reach.targets;
        self.press_on(&view, reach, Scope::Carried { open }, Press::Button(button));
    }
}
