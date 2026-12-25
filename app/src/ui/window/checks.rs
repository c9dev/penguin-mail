//! Checks on a real main window over a throwaway demo store, run from the
//! one GTK test (`composer::richbuffer`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::gdk;
use mailrs_client::open_thread::OpenThread;
use mailrs_client::settings::Space;
use mailrs_domain::{Target, ThreadSummary};

use super::{MainWindow, Reveal};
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
