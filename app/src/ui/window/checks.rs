//! Checks on a real main window over a throwaway demo store, run from the
//! one GTK test (`composer::richbuffer`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::gdk;
use mailrs_client::open_thread::OpenThread;
use mailrs_client::settings::{Change, LIST_HEIGHT_LEAST, ListLayout, Space};
use mailrs_domain::{Target, ThreadSummary};

use super::{MainWindow, Notice, Reveal};
use crate::ui::conversation::ConversationView;

async fn wait_for(mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if done() {
            return true;
        }
        gtk::glib::timeout_future(Duration::from_millis(50)).await;
    }
    done()
}

fn opened(thread: &str) -> OpenThread {
    OpenThread::new(
        &Target::thread(1, thread),
        "Subject".to_string(),
        Vec::new(),
        HashMap::new(),
        Vec::new(),
    )
}

pub(crate) async fn run() {
    super::organize::checks::run();
    let app = crate::app::checks::app();
    app.reload_accounts().await.expect("the demo accounts load");
    let win = MainWindow::new(&app);
    win.window.present();
    gtk::glib::timeout_future(Duration::from_millis(300)).await;

    letters_leave_a_dialog_alone(&win).await;
    a_click_on_mail_brings_the_mail_space_up(&win).await;
    a_thread_no_row_holds_still_opens(&win).await;
    leaving_the_queue_keeps_what_was_opened_since(&win);
    going_back_drops_the_conversation_on_its_way(&win);
    the_first_screen_copies_the_keyring_command(&win).await;
    a_question_comes_up_over_the_window_of_its_view(&win);
    the_three_layouts_keep_the_open_message(&win).await;
    the_list_height_is_saved_once_a_drag_ends(&win).await;
    win.window.destroy();
}

/// A letter key pressed over a dialog does nothing to the mail behind it,
/// and the update waits for the dialog.
async fn letters_leave_a_dialog_alone(win: &std::rc::Rc<MainWindow>) {
    let none = gdk::ModifierType::empty();
    assert!(!win.unfinished(), "nothing is open yet");
    assert_eq!(
        win.letter_pressed(gdk::Key::BackSpace, none),
        gtk::glib::Propagation::Stop,
        "the key acts on the mail with no dialog up"
    );
    let dialog = adw::AlertDialog::new(Some("A question"), None);
    dialog.add_response("ok", "OK");
    dialog.present(Some(&win.window));
    assert!(wait_for(|| win.window.visible_dialog().is_some()).await);
    assert_eq!(
        win.letter_pressed(gdk::Key::BackSpace, none),
        gtk::glib::Propagation::Proceed,
        "Backspace reached the mail behind a dialog"
    );
    assert!(win.unfinished(), "an update must wait for the dialog");
    dialog.force_close();
    assert!(wait_for(|| win.window.visible_dialog().is_none()).await);
    assert!(!win.unfinished());
}

/// A notification's click shows the mail, wherever the window was.
async fn a_click_on_mail_brings_the_mail_space_up(win: &std::rc::Rc<MainWindow>) {
    win.show_space(Space::Calendar);
    assert_eq!(win.space(), Space::Calendar, "the calendar is on screen");
    win.reveal(1, "missing".to_string(), Reveal::Read);
    assert_eq!(win.space(), Space::Mail);
}

/// A thread the list holds no row for, as when the chosen category hides
/// it, opens all the same.
async fn a_thread_no_row_holds_still_opens(win: &std::rc::Rc<MainWindow>) {
    let target = Target::thread(1, "no-such-row");
    // Through `reveal`, as a click goes: it takes the place of the check
    // before's thread, which may still wait for the list and would open last.
    win.reveal(1, "no-such-row".to_string(), Reveal::Read);
    let on_its_way = wait_for(|| {
        win.conversation.loading_target().as_ref() == Some(&target)
            || win.conversation.is_showing(&target)
    })
    .await;
    assert!(
        on_its_way,
        "the click did not open its thread; loading {:?}, showing {:?}",
        win.conversation.loading_target(),
        win.conversation.read(|open| open.target())
    );
    // Let it land here: a read still out would open it over a later check.
    assert!(wait_for(|| win.conversation.is_showing(&target)).await);
}

/// The queue ending for a message the reader left does not close the one
/// they moved to.
fn leaving_the_queue_keeps_what_was_opened_since(win: &std::rc::Rc<MainWindow>) {
    win.conversation.show(opened("b"), false);
    let asked = Some(Target::thread(1, "a"));
    win.left_queue(&win.conversation, &asked);
    assert!(
        win.conversation.is_showing(&Target::thread(1, "b")),
        "the message being read closed"
    );
    win.left_queue(&win.conversation, &Some(Target::thread(1, "b")));
    assert!(
        win.conversation.read(|_| ()).is_none(),
        "its own message stays"
    );
}

/// The keyring notice of the first screen has a button that works.
async fn the_first_screen_copies_the_keyring_command(win: &std::rc::Rc<MainWindow>) {
    win.keyring_banner.emit_by_name::<()>("button-clicked", &[]);
    let copied = win.window.clipboard().read_text_future().await;
    assert_eq!(
        copied.ok().flatten().as_deref(),
        Some(mailrs_client::keyring_plug::COMMAND)
    );
}

/// Down and Up again before the next conversation loaded: Archive must reach
/// the one on screen.
fn going_back_drops_the_conversation_on_its_way(win: &std::rc::Rc<MainWindow>) {
    win.conversation.show(opened("a"), false);
    let ticket = win.conversation.start_loading();
    win.conversation.loading_thread(Target::thread(1, "b"));
    win.open_thread(ThreadSummary {
        account_id: 1,
        id: "a".into(),
        ..ThreadSummary::default()
    });
    assert_eq!(win.conversation.loading_target(), None);
    assert!(!win.conversation.still_loading(ticket), "b still comes up");
    win.conversation.leave();
}

/// A question about a conversation in a window of its own comes up over
/// that window.
fn a_question_comes_up_over_the_window_of_its_view(win: &std::rc::Rc<MainWindow>) {
    let view = ConversationView::new(|_| {});
    let apart = gtk::Window::builder().child(&view.page).build();
    apart.present();
    assert_eq!(win.parent_of(&view), apart);
    assert_eq!(
        win.parent_of(&win.conversation),
        win.window.clone().upcast::<gtk::Window>()
    );
    apart.destroy();
}

/// Chooses a layout and tells the window, which the app does only for the
/// window it opened itself.
fn choose_layout(win: &std::rc::Rc<MainWindow>, layout: ListLayout) {
    let app = win.app.upgrade().expect("the app is up");
    let effects = app.change_settings(Change::ListLayout(layout));
    win.notice(Notice::SettingsChanged(&effects));
}

/// Choosing another layout while a message is open moves the two panes and
/// keeps the message.
async fn the_three_layouts_keep_the_open_message(win: &std::rc::Rc<MainWindow>) {
    win.show_space(Space::Mail);
    win.window.set_default_size(1440, 900);
    win.conversation.show(opened("kept"), false);
    let target = Target::thread(1, "kept");
    for layout in [ListLayout::Above, ListLayout::FullWidth, ListLayout::Above] {
        choose_layout(win, layout);
        let stacked = layout == ListLayout::Above;
        assert!(
            wait_for(|| win.above.stacked() == stacked).await,
            "{layout:?} did not settle"
        );
        assert!(win.conversation.is_showing(&target), "{layout:?} closed it");
    }
    assert!(!win.nav.is_collapsed());
    assert!(win.conversation.page.is_mapped() && win.list.header().is_mapped());
    // With the find bar up, Escape is the bar's.
    let none = gdk::ModifierType::empty();
    win.conversation.open_find();
    assert!(wait_for(|| win.conversation.finding()).await);
    assert_eq!(
        win.letter_pressed(gdk::Key::Escape, none),
        gtk::glib::Propagation::Proceed
    );
    // Showing a conversation closes the bar.
    win.conversation.show(opened("kept"), false);
    // Escape from the message under the list goes back up to the list,
    // whether or not a row there holds the message.
    // The bar still takes the focus while it slides away.
    let in_message = || {
        let page = &win.conversation.page;
        page.grab_focus();
        page.child_focus(gtk::DirectionType::TabForward);
        win.reading_below() && !win.typing()
    };
    assert!(
        wait_for(in_message).await,
        "the focus is in {:?}",
        gtk::prelude::GtkWindowExt::focus(&win.window)
    );
    assert_eq!(
        win.letter_pressed(gdk::Key::Escape, none),
        gtk::glib::Propagation::Stop
    );
    let in_list = || {
        gtk::prelude::GtkWindowExt::focus(&win.window)
            .is_some_and(|focus| focus.is_ancestor(&win.list.page))
    };
    assert!(
        wait_for(in_list).await,
        "Escape left the focus where it was"
    );
    choose_layout(win, ListLayout::Columns);
    assert!(wait_for(|| !win.above.stacked()).await);
    assert!(!win.reading_below());
    assert!(win.conversation.is_showing(&target));
    win.conversation.leave();
}

/// Dragging the line saves the height when the drag ends, and a click that
/// moves nothing saves none.
async fn the_list_height_is_saved_once_a_drag_ends(win: &std::rc::Rc<MainWindow>) {
    let app = win.app.upgrade().expect("the app is up");
    choose_layout(win, ListLayout::Above);
    let paned = win.above.divider.ancestor(gtk::Paned::static_type());
    let paned = paned
        .and_downcast::<gtk::Paned>()
        .expect("the line is in the paned");
    assert!(wait_for(|| paned.height() > 0 && win.above.divider.height() > 0).await);
    // The line is placed on an idle, which a busy frame clock can hold back.
    assert!(wait_for(|| paned.position() > LIST_HEIGHT_LEAST).await);
    let drag = paned
        .observe_controllers()
        .into_iter()
        .find_map(|c| c.ok().and_downcast::<gtk::GestureDrag>())
        .expect("the drag is on the paned");
    let at = win
        .above
        .divider
        .compute_point(
            &paned,
            // The test loads no stylesheet, so the line is as thin as GTK's.
            &gtk::graphene::Point::new(40.0, win.above.divider.height() as f32 / 2.0),
        )
        .expect("the line has a place");
    let (x, y) = (f64::from(at.x()), f64::from(at.y()));
    let saved = || app.settings().message_list_height;
    let before = saved();
    drag.emit_by_name::<()>("drag-begin", &[&x, &y]);
    drag.emit_by_name::<()>("drag-end", &[&0.0f64, &0.0f64]);
    assert_eq!(saved(), before, "a click saved a height");
    let start = paned.position();
    drag.emit_by_name::<()>("drag-begin", &[&x, &y]);
    drag.emit_by_name::<()>("drag-update", &[&0.0f64, &20.0f64]);
    drag.emit_by_name::<()>("drag-update", &[&0.0f64, &40.0f64]);
    assert_eq!(paned.position(), start + 40);
    assert_eq!(saved(), before, "saved while still dragging");
    drag.emit_by_name::<()>("drag-end", &[&0.0f64, &40.0f64]);
    assert_eq!(saved(), Some(start + 40));
    choose_layout(win, ListLayout::Columns);
    assert!(wait_for(|| !win.above.stacked()).await);
}
