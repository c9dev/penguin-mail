//! Prints the week the calendar is on.

use super::*;
use crate::web::WebView;
use mailrs_client::calendar::print::week_page;
use mailrs_client::wanted::Answer as Later;

impl CalendarView {
    /// The occurrences on the shown calendars from `from` to `to`, with the
    /// birthdays and the tasks the settings let in.
    pub(super) fn occurrences(
        &self,
        accounts: Vec<AccountId>,
        from: EpochMillis,
        to: EpochMillis,
    ) -> Later<'static, Result<Vec<Occurrence>, String>> {
        // Cancelled events show beside declined ones, under the same switch.
        let cancelled = self.settings_with(|s| s.show_declined_events);
        let tasks = self.settings_with(|s| s.tasks_enabled && s.show_tasks_in_calendar);
        core_calendar::CoreCalendar(Rc::clone(&self.core)).occurrences(
            accounts,
            self.birthday_accounts(),
            cancelled,
            tasks,
            from,
            to,
        )
    }

    /// Opens the print dialog for the week that holds the day the view is
    /// on, whichever of day, week, month or agenda it shows.
    pub fn print_week(self: &Rc<Self>) {
        let day = self.day.get();
        let week = Range::around(ViewKind::Week, day);
        let (from, to) = week.span(&chrono::Local);
        let reading = self.occurrences(self.account_ids(), from, to);
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let found = match reading.await {
                Ok(found) => found,
                Err(reason) => {
                    this.say(&with_reason(
                        &gettext("Could not print the week: {reason}"),
                        &reason,
                        &[],
                    ));
                    return;
                }
            };
            let found = this.agenda_events(found, week.first, week.first + Days::new(6));
            print_page(&week_page(&found, day, &chrono::Local), &this.page);
        });
    }
}

/// Prints `html` once it has loaded. WebKitGTK draws a page nobody sees.
#[cfg(target_os = "linux")]
fn print_page(html: &str, over: &impl IsA<gtk::Widget>) {
    let page = WebView::sealed();
    let window = over.root().and_downcast::<gtk::Window>();
    // The page lives in its own handler until it has loaded, and the print
    // operation keeps it from there.
    let held = Cell::new(Some(page.clone()));
    page.on_loaded(move || {
        let (Some(page), window) = (held.take(), window.clone()) else {
            return;
        };
        // The dialog runs a loop of its own, so it waits for this signal
        // to end.
        glib::idle_add_local_once(move || page.print(window.as_ref()));
    });
    page.load_html(html);
}

/// Shows `html` in a dialog and prints it from there: these engines start
/// and print a page only while a window holds it.
#[cfg(not(target_os = "linux"))]
fn print_page(html: &str, over: &impl IsA<gtk::Widget>) {
    let page = WebView::sealed();
    let content = adw::ToolbarView::builder().content(&page.widget()).build();
    content.add_top_bar(&adw::HeaderBar::new());
    let dialog = adw::Dialog::builder()
        .title(gettext("Print"))
        .content_width(720)
        .content_height(900)
        .child(&content)
        .build();
    let window = over.root().and_downcast::<gtk::Window>();
    let weak = page.downgrade();
    page.on_loaded(move || {
        if let Some(page) = weak.upgrade() {
            page.print(window.as_ref());
        }
    });
    page.load_html(html);
    dialog.connect_closed(move |_| {
        let _ = &page;
    });
    dialog.present(Some(over));
}
