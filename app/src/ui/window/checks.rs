//! Checks on a real main window over a throwaway demo store, run from the
//! one GTK test (`composer::richbuffer`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::gdk;
use mailrs_client::open_thread::OpenThread;
use mailrs_client::settings::{Change, LIST_HEIGHT_LEAST, ListLayout, Space};
use mailrs_domain::{Target, ThreadSummary};

use super::{MainWindow, Notice, Reload, Reveal};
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
    nothing_acts_on_mail_over_the_attachments_page(&win).await;
    the_attachments_line_and_page_keep_their_places(&win).await;
    a_preview_keeps_the_pages_picture(&win).await;
    a_refresh_keeps_the_focus_and_the_pages_after_it(&win).await;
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

/// The All Attachments page hides the conversation, so Delete, Archive and
/// Reply leave it and its mail alone, and act again once the page is left.
async fn nothing_acts_on_mail_over_the_attachments_page(win: &std::rc::Rc<MainWindow>) {
    let filter = mailrs_store::files::Filter::default();
    let file = win
        .core
        .read(move |c| mailrs_store::files::list(c, &filter, None, 1))
        .await
        .expect("the store reads")
        .pop()
        .expect("the demo holds a file");
    let (account, thread) = (file.account_id, file.thread_id.clone());
    win.reveal(account, thread.clone(), Reveal::Read);
    assert!(wait_for(|| win.conversation.is_showing(&Target::thread(account, &thread))).await);
    // Opening it marks it read; let that land first.
    gtk::glib::timeout_future(Duration::from_millis(500)).await;
    let stored = || {
        let id = file.message_id.clone();
        let core = std::rc::Rc::clone(&win.core);
        async move {
            let held = core
                .read(move |c| mailrs_store::messages::memberships_of(c, account, &[id]))
                .await
                .expect("the store reads");
            format!("{held:?}")
        }
    };
    let before = stored().await;
    // Counted by the app, since a new window can be something else.
    let app = win.app.upgrade().expect("the app is up");
    let composers = app.composers_open();
    let enabled = |name: &str| {
        adw::gio::prelude::ActionGroupExt::is_action_enabled(&win.actions, name)
    };
    assert!(enabled("trash") && enabled("archive") && enabled("reply"));

    win.show_files();
    assert!(win.files_up());
    for action in ["win.trash", "win.archive", "win.reply"] {
        let _ = WidgetExt::activate_action(&win.window, action, None);
    }
    gtk::glib::timeout_future(Duration::from_millis(500)).await;
    assert_eq!(stored().await, before, "an action reached the hidden mail");
    assert_eq!(app.composers_open(), composers, "Reply opened a composer");
    assert!(!enabled("trash"), "the gate is off with the page up");

    // The same action does act once the page is left.
    win.leave_files();
    assert!(enabled("trash"));
    let _ = WidgetExt::activate_action(&win.window, "win.archive", None);
    gtk::glib::timeout_future(Duration::from_millis(500)).await;
    assert_ne!(stored().await, before, "Archive did nothing with the page gone");
}

/// The first picture in the demo's store.
async fn first_picture(win: &std::rc::Rc<MainWindow>) -> mailrs_store::files::File {
    let filter = mailrs_store::files::Filter {
        kind: Some(mailrs_domain::files::Kind::Pictures),
        ..Default::default()
    };
    win.core
        .read(move |c| mailrs_store::files::list(c, &filter, None, 1))
        .await
        .expect("the store reads")
        .pop()
        .expect("the demo holds a picture")
}

async fn thumb_of(win: &std::rc::Rc<MainWindow>, file: &mailrs_store::files::File) -> bool {
    let (account, message, part) = (
        file.account_id,
        file.message_id.clone(),
        file.part_id.clone(),
    );
    win.core
        .read(move |c| mailrs_store::files::thumb(c, account, &message, &part))
        .await
        .expect("the store reads")
        .is_some()
}

/// Runs one statement on the demo store.
async fn run_sql(win: &std::rc::Rc<MainWindow>, sql: String) {
    let db = win.core.db.clone();
    win.core
        .call(async move {
            db.write(move |c| Ok(c.execute_batch(&sql)?)).await?;
            Ok::<_, anyhow::Error>(())
        })
        .await
        .expect("the store writes");
}

async fn the_attachments_line_and_page_keep_their_places(win: &std::rc::Rc<MainWindow>) {
    let none = gdk::ModifierType::empty();
    let stop = gtk::glib::Propagation::Stop;
    let proceed = gtk::glib::Propagation::Proceed;

    // Calendar and back: the line lets go of the selection.
    win.show_files();
    assert!(win.sidebar.files_line_selected());
    win.show_space(Space::Calendar);
    win.show_space(Space::Mail);
    assert!(!win.files_up());
    assert!(!win.sidebar.files_line_selected(), "the mail list is up");
    assert_eq!(win.files.counts(), (0, 0), "left pages are let go");

    // The keys that search, and no others.
    win.show_files();
    let searching = || {
        gtk::prelude::GtkWindowExt::focus(&win.window)
            .is_some_and(|at| at.ancestor(gtk::SearchEntry::static_type()).is_some())
    };
    assert!(wait_for(|| win.files.tile_shown(0)).await, "no tiles");
    win.files.focus_tile(0, false);
    assert!(wait_for(|| !searching()).await);
    for key in [gdk::Key::BackSpace, gdk::Key::Return, gdk::Key::Down] {
        assert_eq!(win.letter_pressed(key, none), proceed, "{key:?}");
    }
    assert_eq!(win.letter_pressed(gdk::Key::slash, none), stop);
    assert!(wait_for(searching).await, "/ did not reach the search");
    win.files.focus_tile(0, false);
    assert!(wait_for(|| !searching()).await);
    let _ = WidgetExt::activate_action(&win.window, "win.find", None);
    assert!(wait_for(searching).await, "Ctrl+F did not reach the search");
    assert!(win.letter_runs("win.go-to") && win.letter_runs("win.compose"));
    assert!(!win.letter_runs("win.trash"));

    // A name is shown as it is.
    let mut file = first_picture(win).await;
    file.filename = "R&D.png".into();
    let tile = win.files.tile(file.clone(), 0);
    assert_eq!(tile.tooltip_text().as_deref(), Some("R&D.png"));

    // A picture for a tile that is gone is dropped.
    let gone = gtk::Picture::new();
    let sheet: gtk::Widget = gtk::Box::builder().build().upcast();
    win.files.load(gone.clone(), sheet, first_picture(win).await);
    gtk::glib::timeout_future(Duration::from_millis(500)).await;
    assert!(gone.paintable().is_none(), "kept off screen");
    win.leave_files();

    // Hiding the Mailboxes section leaves the line.
    let app = win.app.upgrade().expect("the app");
    let before = app.settings_with(|s| s.sidebar.clone());
    let mut hidden = before.clone();
    hidden.hidden.push("section:mailboxes".into());
    app.change_settings(mailrs_client::settings::Change::Sidebar(hidden));
    win.refresh_accounts(Reload::No);
    let drafts = crate::ui::Mailbox::Unified(crate::ui::Standard::Drafts);
    assert!(wait_for(|| !win.sidebar.mailboxes().contains(&drafts)).await);
    assert!(win.sidebar.files_line_listed());
    app.change_settings(mailrs_client::settings::Change::Sidebar(before));
    win.refresh_accounts(Reload::No);
    assert!(wait_for(|| win.sidebar.mailboxes().contains(&drafts)).await);

    // A message waited for goes when another thread opens.
    win.conversation.show(opened("a"), false);
    win.conversation.reveal(1, "wanted".into(), "m".into());
    win.conversation.show(opened("a"), false);
    assert!(win.conversation.awaits_a_message(), "the same one again");
    win.conversation.show(opened("b"), false);
    assert!(!win.conversation.awaits_a_message());
}

async fn a_preview_keeps_the_pages_picture(win: &std::rc::Rc<MainWindow>) {
    let file = first_picture(win).await;
    let (account, thread) = (file.account_id, file.thread_id.clone());
    run_sql(win, "UPDATE attachments SET thumb = NULL".into()).await;
    let message = file.message_id.clone();
    let body = win
        .core
        .read(move |c| mailrs_store::bodies::peek_body(c, account, &message))
        .await
        .expect("the store reads")
        .expect("the demo holds its text");
    let index = body
        .attachments
        .iter()
        .position(|a| a.part_id == file.part_id)
        .expect("the file is in its message");
    win.reveal(account, thread.clone(), Reveal::Read);
    assert!(wait_for(|| win.conversation.is_showing(&Target::thread(account, &thread))).await);
    let windows = gtk::Window::list_toplevels().len();
    win.preview_attachment_from(&win.conversation, file.message_id.clone(), index);
    let mut kept = false;
    for _ in 0..100 {
        gtk::glib::timeout_future(Duration::from_millis(50)).await;
        kept = thumb_of(win, &file).await;
        if kept && gtk::Window::list_toplevels().len() > windows {
            break;
        }
    }
    assert!(kept, "the preview kept no picture");
    for window in gtk::Window::list_toplevels().into_iter().skip(windows) {
        if let Ok(window) = window.downcast::<gtk::Window>() {
            window.close();
        }
    }
}

async fn a_refresh_keeps_the_focus_and_the_pages_after_it(win: &std::rc::Rc<MainWindow>) {
    win.show_files();
    assert!(wait_for(|| win.files.tile_shown(3)).await, "no tiles");
    win.files.focus_tile(3, false);
    let focused = || {
        gtk::prelude::GtkWindowExt::focus(&win.window)
            .and_then(|at| at.tooltip_text())
    };
    assert!(wait_for(|| focused().is_some()).await);
    let name = focused();
    // A newer file arrives at the top, moving every other one along.
    let filter = mailrs_store::files::Filter::default();
    let last = win
        .core
        .read(move |c| mailrs_store::files::list(c, &filter, None, 200))
        .await
        .expect("the store reads")
        .pop()
        .expect("files");
    run_sql(
        win,
        format!(
            "UPDATE messages SET date = date + 100000000000 WHERE id = '{}'",
            last.message_id
        ),
    )
    .await;
    win.files.refresh();
    assert!(wait_for(|| win.files.first_is(&last.message_id)).await);
    gtk::glib::timeout_future(Duration::from_millis(300)).await;
    assert_eq!(focused(), name, "the focus moved to another file");

    // A read that lands while the next page loads drops that page, which is
    // then asked for again.
    run_sql(
        win,
        format!(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 450) \
             INSERT INTO attachments (account_id, message_id, part_id, filename, mime_type, \
             size, attachment_id, drawn) SELECT {}, '{}', 'more' || i, 'more ' || i || '.txt', \
             'text/plain', 1, 'more' || i, 0 FROM n",
            last.account_id, last.message_id
        ),
    )
    .await;
    win.files.show(Vec::new());
    assert!(wait_for(|| win.files.counts().1 > 450).await);
    assert_eq!(win.files.counts().0, 200);
    // Nothing may run between the scroll and the read: the scroll asks for
    // the next page, and the read lands before that page does.
    assert!(wait_for(|| win.files.scroll_to_end()).await);
    win.files.show(Vec::new());
    assert!(
        wait_for(|| win.files.counts().0 > 200).await,
        "the list stopped at {:?}",
        win.files.counts()
    );
    run_sql(win, "DELETE FROM attachments WHERE part_id LIKE 'more%'".into()).await;
    win.leave_files();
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
