//! Checks for the composer audit fixes. Each check runs on its own, and one
//! that fails does not hide the next, so a run lists everything still wrong.

use super::*;
use mailrs_client::compose::Draft;
use mailrs_domain::Address;

thread_local! {
    static FAILED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Runs each check and notes the ones that fail, so one failure does not
/// hide the next. [`finish`] fails the run at the end.
pub(crate) fn each(checks: &[(&str, fn())]) {
    for (name, check) in checks {
        if std::panic::catch_unwind(*check).is_err() {
            FAILED.with(|failed| failed.borrow_mut().push((*name).to_string()));
        }
    }
}

/// Fails, naming every check [`each`] saw fail.
pub(crate) fn finish() {
    let failed = FAILED.with(|failed| failed.take());
    assert!(failed.is_empty(), "these checks failed: {failed:#?}");
}

/// Runs the main loop for `time`.
pub(crate) fn spin(time: std::time::Duration) {
    let context = glib::MainContext::default();
    let end = std::time::Instant::now() + time;
    while std::time::Instant::now() < end {
        while context.iteration(false) {}
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Spins until `done` says so, and fails after five seconds.
pub(crate) fn spin_until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        spin(std::time::Duration::from_millis(10));
    }
    panic!("never happened: {what}");
}

pub(crate) fn writer() -> Address {
    Address {
        name: Some("Writer".into()),
        email: "writer@example.com".into(),
    }
}

/// A composer on `draft` over the throwaway demo core, with everything it
/// sends collected in `sent`.
pub(crate) fn composer(draft: Draft, sent: Rc<RefCell<Vec<Draft>>>) -> Rc<Composer> {
    let core = Core::open(true).expect("isolated demo core");
    let address = writer();
    let c = Composer::open(
        core,
        Writing {
            ai: Rc::new(Default::default),
            identities: vec![Identity {
                suffixes: Default::default(),
                account_id: 1,
                account_email: address.email.clone(),
                address,
                signature: String::new(),
                default: true,
                masks: false,
            }],
            signature: String::new(),
            last_used: Vec::new(),
            dictionaries: Box::pin(async { Rc::new(spell::Dictionaries::load(&[], &[])) }),
            remember: Rc::new(|_| {}),
            check_attachments: false,
            autosave_drafts: Rc::new(|| false),
            compose_defaults: Rc::new(Default::default),
            sign_by_default: false,
            encrypt_when_possible: false,
        },
        Default::default(),
        draft,
        ComposeFormat::Rich,
        move |draft, _, _| sent.borrow_mut().push(draft),
    );
    c.window().present();
    spin(std::time::Duration::from_millis(100));
    c
}

pub(crate) fn a_draft_to_someone() -> Draft {
    let mut draft = Draft::new(1, writer());
    draft.to = vec![Address {
        name: None,
        email: "ana@example.com".into(),
    }];
    draft.subject = "Hello".into();
    draft
}

pub(crate) fn run() {
    each(&[
        (
            "a save keeps the text typeable and the focus in it",
            a_save_keeps_the_text_typeable_and_the_focus_in_it,
        ),
        // The file is held back with a named pipe, which Windows lacks.
        #[cfg(unix)]
        (
            "a send waits for a file still being read",
            a_send_waits_for_a_file_still_being_read,
        ),
        (
            "an undo does not bring back a quote the writer deleted",
            an_undo_does_not_bring_back_a_quote_the_writer_deleted,
        ),
        (
            "hiding Cc and Bcc keeps a row that holds someone",
            hiding_cc_and_bcc_keeps_a_row_that_holds_someone,
        ),
        (
            "a send waits for the masked address it asked for",
            a_send_waits_for_the_masked_address_it_asked_for,
        ),
        (
            "a dropped web address becomes a link and not an attachment",
            a_dropped_web_address_becomes_a_link_and_not_an_attachment,
        ),
        (
            "escape reaches the widget that uses it before the window",
            escape_reaches_the_widget_that_uses_it_before_the_window,
        ),
        (
            "a dialog with unsaved words asks before it goes",
            a_dialog_with_unsaved_words_asks_before_it_goes,
        ),
        (
            "keys wait while an input method composes a word",
            keys_wait_while_an_input_method_composes_a_word,
        ),
        (
            "a template keeps the words and leaves the signature out",
            a_template_keeps_the_words_and_leaves_the_signature_out,
        ),
    ]);
}

fn a_dropped_web_address_becomes_a_link_and_not_an_attachment() {
    let c = composer(a_draft_to_someone(), Rc::default());
    let adding = Rc::clone(&c);
    glib::MainContext::default().block_on(async move {
        adding
            .add_dropped(&[gio::File::for_uri("https://example.com/")])
            .await
    });
    assert!(c.attachments.borrow().is_empty(), "the page was attached");
    assert!(c.editor.markdown().contains("https://example.com/"));
    c.window().destroy();
}

fn escape_reaches_the_widget_that_uses_it_before_the_window() {
    let c = composer(a_draft_to_someone(), Rc::default());
    let controllers = c.window().observe_controllers();
    let mut found = false;
    for at in 0..controllers.n_items() {
        let Some(shortcuts) = controllers
            .item(at)
            .and_downcast::<gtk::ShortcutController>()
        else {
            continue;
        };
        for one in 0..shortcuts.n_items() {
            let Some(shortcut) = shortcuts.item(one).and_downcast::<gtk::Shortcut>() else {
                continue;
            };
            if shortcut
                .trigger()
                .is_some_and(|trigger| trigger.to_str().contains("Escape"))
            {
                found = true;
                assert_eq!(
                    shortcuts.propagation_phase(),
                    gtk::PropagationPhase::Bubble,
                    "the window takes Escape before the entry's list of suggestions"
                );
            }
        }
    }
    assert!(found, "no shortcut for Escape");
    c.window().destroy();
}

fn a_dialog_with_unsaved_words_asks_before_it_goes() {
    let window = adw::Window::new();
    window.present();
    let dialog = adw::Dialog::new();
    dialog.present(Some(&window));
    let changed = Rc::new(Cell::new(true));
    let held = Rc::clone(&changed);
    crate::ui::confirm_discard(&dialog, move || held.get());
    spin(std::time::Duration::from_millis(100));
    dialog.close();
    spin(std::time::Duration::from_millis(200));
    let question = window.visible_dialog().expect("a question is up");
    assert!(
        question.is::<adw::AlertDialog>(),
        "the dialog went without asking"
    );
    question.close();
    spin(std::time::Duration::from_millis(200));
    changed.set(false);
    dialog.close();
    spin(std::time::Duration::from_millis(200));
    assert!(
        window.visible_dialog().is_none(),
        "nothing to lose, so it closes"
    );
    // An alert dialog answers Escape with its own close response, which took
    // the words along behind the question.
    let alert = adw::AlertDialog::new(Some("Signature"), None);
    alert.add_responses(&[("cancel", "Cancel"), ("save", "Save")]);
    alert.set_close_response("cancel");
    let answered = Rc::new(Cell::new(false));
    let heard = Rc::clone(&answered);
    alert.connect_response(None, move |_, _| heard.set(true));
    alert.present(Some(&window));
    crate::ui::confirm_discard(alert.upcast_ref(), || true);
    spin(std::time::Duration::from_millis(200));
    alert.close();
    spin(std::time::Duration::from_millis(300));
    assert!(
        !answered.get(),
        "the signature dialog closed behind the question"
    );
    assert!(alert.is_mapped(), "the signature dialog went");
    window.destroy();
}

fn a_template_keeps_the_words_and_leaves_the_signature_out() {
    let c = composer(a_draft_to_someone(), Rc::default());
    let signature = "Ana";
    c.editor.fill(
        &mailrs_client::compose::with_signature("Hello", signature, true),
        None,
        &[],
    );
    let (text, _) = c.editor.template_text(signature, true);
    assert_eq!(text, "Hello");
    c.window().destroy();
}

fn hiding_cc_and_bcc_keeps_a_row_that_holds_someone() {
    let mut draft = a_draft_to_someone();
    draft.cc = vec![Address {
        name: None,
        email: "cc@example.com".into(),
    }];
    let c = composer(draft, Rc::default());
    c.more_button.set_active(true);
    c.more_button.set_active(false);
    assert!(c.more[0].is_visible(), "the Cc row went with its recipient");
    assert!(!c.more[2].is_visible(), "an empty Bcc row stays hidden");
    c.window().destroy();
}

fn a_send_waits_for_the_masked_address_it_asked_for() {
    let sent = Rc::new(RefCell::new(Vec::new()));
    let c = composer(a_draft_to_someone(), Rc::clone(&sent));
    c.mask_for_this_message();
    c.send();
    spin(std::time::Duration::from_millis(300));
    assert!(
        sent.borrow().is_empty(),
        "the message went from the address the writer was hiding"
    );
    c.window().destroy();
}

fn a_save_keeps_the_text_typeable_and_the_focus_in_it() {
    let c = composer(a_draft_to_someone(), Rc::default());
    c.body.buffer().set_text("hello");
    c.mark_unsaved();
    c.body.grab_focus();
    assert!(c.body.has_focus(), "the body starts with the focus");
    c.save_draft(false);
    assert!(
        c.body.is_sensitive(),
        "the text stopped taking letters while the save ran"
    );
    spin_until("the save ends", || !c.work.is_busy());
    assert!(c.body.has_focus(), "the body lost the focus after the save");
    c.window().destroy();
}

#[cfg(unix)]
fn a_send_waits_for_a_file_still_being_read() {
    let fifo = std::env::temp_dir().join(format!("penguin-read-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&fifo);
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo")
            .success()
    );
    let sent = Rc::new(RefCell::new(Vec::new()));
    let c = composer(a_draft_to_someone(), Rc::clone(&sent));
    c.body.buffer().set_text("here it is");
    let file = gio::File::for_path(&fifo);
    let adding = Rc::clone(&c);
    let quick = std::env::temp_dir().join(format!("penguin-quick-{}.txt", std::process::id()));
    std::fs::write(&quick, b"a quick file").expect("a file to attach");
    let files = [gio::File::for_path(&quick), file];
    glib::spawn_future_local(async move { adding.add_files(&files, false).await });
    while c.reading.borrow().is_empty() {
        glib::MainContext::default().iteration(true);
    }
    assert_eq!(
        c.reading.borrow().len(),
        2,
        "both files count from the start"
    );
    c.send();
    spin(std::time::Duration::from_millis(300));
    assert!(
        sent.borrow().is_empty(),
        "the message went before the file was read"
    );
    // A writer on the other end lets the read finish.
    let path = fifo.clone();
    std::thread::spawn(move || {
        let _ = std::fs::write(path, b"the file");
    });
    spin_until("the message goes", || !sent.borrow().is_empty());
    let draft = sent.borrow()[0].clone();
    let _ = std::fs::remove_file(&fifo);
    let _ = std::fs::remove_file(&quick);
    assert_eq!(draft.attachments.len(), 2, "both files are on the message");
}

fn an_undo_does_not_bring_back_a_quote_the_writer_deleted() {
    let mut draft = a_draft_to_someone();
    draft.quoted = Some("On Monday, Ann wrote:\n> one\n> two".into());
    draft.markdown = "hello".into();
    let c = composer(draft, Rc::default());
    c.unfold_history();
    let buffer = c.body.buffer();
    let text = c.editor.source();
    let mut from = buffer.iter_at_offset(text.find("On Monday").unwrap() as i32);
    buffer.delete(&mut from, &mut buffer.end_iter());
    buffer.place_cursor(&buffer.start_iter());
    buffer.insert_at_cursor("ok");
    buffer.undo();
    assert!(
        c.base.borrow().quoted.is_none(),
        "the quote the writer deleted came back"
    );
    c.window().destroy();
}

/// Presses the button labelled `label` somewhere under `root`.
pub(crate) fn press(root: &gtk::Widget, label: &str) {
    let mut found = None;
    let mut stack = vec![root.clone()];
    while let Some(widget) = stack.pop() {
        if let Some(button) = widget.downcast_ref::<gtk::Button>()
            && button.label().as_deref() == Some(label)
        {
            found = Some(button.clone());
            break;
        }
        let mut child = widget.first_child();
        while let Some(one) = child {
            child = one.next_sibling();
            stack.push(one);
        }
    }
    found
        .unwrap_or_else(|| panic!("no button {label}"))
        .emit_clicked();
}

/// Types `text` into the body and counts it as unsaved.
pub(crate) fn write(c: &Composer, text: &str) {
    c.body.buffer().set_text(text);
    c.mark_unsaved();
}

/// Every widget under `root`, `root` first.
pub(crate) fn descendants(root: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut found = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(widget) = stack.pop() {
        let mut child = widget.first_child();
        while let Some(one) = child {
            child = one.next_sibling();
            stack.push(one);
        }
        found.push(widget);
    }
    found
}

fn keys_wait_while_an_input_method_composes_a_word() {
    let c = composer(a_draft_to_someone(), Rc::default());
    let text =
        c.to.entry
            .delegate()
            .and_downcast::<gtk::Text>()
            .expect("the entry's text");
    text.emit_by_name::<()>("preedit-changed", &[&"\u{3042}"]);
    assert!(
        c.to.composing.get(),
        "the To field does not know a word is being composed"
    );
    text.emit_by_name::<()>("preedit-changed", &[&""]);
    assert!(!c.to.composing.get());
    c.body.emit_by_name::<()>("preedit-changed", &[&"\u{3042}"]);
    assert!(
        c.composing.get(),
        "the body does not know a word is being composed"
    );
    c.window().destroy();
}
