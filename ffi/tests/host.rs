//! What Swift asks of the host: a GTK window by intent through the
//! handover, and the native windows it registers for the app to open.

mod common;

use std::sync::{Arc, Mutex};

use common::{BOTH, Mode, Running, demo_lock};
use mailrs_ffi::{DraftData, HandoverRequest, NativeWindows, ThreadKey};

#[test]
fn a_handover_request_reaches_the_app_callback() {
    let _demo = demo_lock();
    let test_thread = std::thread::current().id();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, hears) = async_channel::unbounded();
        running.mail.set_handover(Box::new(move |request| {
            let thread = std::thread::current();
            let _ = heard.try_send((request, thread.id(), thread.name().map(str::to_owned)));
        }));
        let handover = running.mail.handover();
        handover.add_account();
        handover.open_preferences("assistant".into());
        handover.open_calendar();
        handover.open_contacts();
        handover.open_assistant();
        let mut requests = Vec::new();
        for _ in 0..5 {
            let (request, thread, name) = running.wait(30, hears.recv()).unwrap();
            // The callback runs on the owner: the app's main thread when
            // it hosts the core, where opening a window is allowed.
            match mode {
                Mode::Hosted => assert_eq!(thread, test_thread, "{request:?}"),
                Mode::Thread => {
                    assert_eq!(name.as_deref(), Some("penguin-mail-core"), "{request:?}")
                }
            }
            requests.push(request);
        }
        assert_eq!(
            requests,
            [
                HandoverRequest::AddAccount,
                HandoverRequest::OpenPreferences {
                    page: "assistant".into()
                },
                HandoverRequest::OpenCalendar,
                HandoverRequest::OpenContacts,
                HandoverRequest::OpenAssistant,
            ],
            "{mode:?}"
        );
    }
}

#[test]
fn a_handover_with_no_app_to_take_it_is_dropped() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        // A native host has no GTK windows: the request goes nowhere, and
        // the core keeps answering.
        running.mail.handover().open_calendar();
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).expect("the accounts");
        assert!(!accounts.is_empty(), "{mode:?}");
    }
}

#[test]
fn the_app_reaches_the_native_windows_swift_registered() {
    let _demo = demo_lock();
    let running = Running::open(Mode::Thread);
    assert!(running.mail.native_windows().is_none());
    let windows = Arc::new(Windows::default());
    running
        .mail
        .register_native_windows(Arc::clone(&windows) as Arc<dyn NativeWindows>);
    let native = running.mail.native_windows().expect("registered");
    native.open_main();
    native.open_thread(ThreadKey {
        account: 1,
        thread_id: "t1".into(),
        message_id: None,
    });
    native.open_composer(draft());
    assert!(native.bring_forward());
    assert!(futures::executor::block_on(native.save_all()));
    assert_eq!(
        *windows.0.lock().unwrap(),
        [
            "main",
            "thread: t1",
            "composer: Lunch",
            "forward",
            "save all"
        ]
    );
}

#[test]
fn closing_lets_the_app_callbacks_go_on_the_closing_thread() {
    let _demo = demo_lock();
    let running = Running::open(Mode::Hosted);
    let (dropped, drops) = async_channel::unbounded();
    let (dropped_too, drops_too) = async_channel::unbounded();
    let held = Dropped(dropped);
    running.mail.set_handover(Box::new(move |_| {
        let _ = &held;
    }));
    let held = Dropped(dropped_too);
    running.mail.set_main_window_shown(Box::new(move |_| {
        let _ = &held;
    }));
    running.mail.close();
    // Dropped by `close` itself, not by whoever lets the last handle go,
    // which may be another thread.
    assert_eq!(drops.try_recv(), Ok(std::thread::current().id()));
    assert_eq!(drops_too.try_recv(), Ok(std::thread::current().id()));
}

#[test]
fn the_main_window_opening_and_closing_reaches_the_app_or_the_core() {
    let _demo = demo_lock();
    let test_thread = std::thread::current().id();
    // Hosted, the app hears it on its main thread and decides, as it does
    // for its own windows.
    let mut hosted = Running::open(Mode::Hosted);
    let (heard, hears) = async_channel::unbounded();
    hosted.mail.set_main_window_shown(Box::new(move |shown| {
        let _ = heard.try_send((shown, std::thread::current().id()));
    }));
    hosted.mail.main_window_shown(true);
    hosted.mail.main_window_shown(false);
    assert_eq!(hosted.wait(30, hears.recv()), Ok((true, test_thread)));
    assert_eq!(hosted.wait(30, hears.recv()), Ok((false, test_thread)));
    // On its own thread no app is there, and the core hears it directly.
    let mut own = Running::open(Mode::Thread);
    for shown in [true, false] {
        own.mail.main_window_shown(shown);
        let mail = Arc::clone(&own.mail);
        let open = own.wait(
            30,
            mail.on_owner(|core| Box::pin(async move { core.window_open() })),
        );
        assert_eq!(open, Ok(shown));
    }
}

/// Says which thread dropped it.
struct Dropped(async_channel::Sender<std::thread::ThreadId>);

impl Drop for Dropped {
    fn drop(&mut self) {
        let _ = self.0.try_send(std::thread::current().id());
    }
}

/// Swift's windows, as one line for each thing the app asked of them.
#[derive(Default)]
struct Windows(Mutex<Vec<String>>);

#[async_trait::async_trait]
impl NativeWindows for Windows {
    fn open_main(&self) {
        self.0.lock().unwrap().push("main".into());
    }

    fn open_thread(&self, key: ThreadKey) {
        let line = format!("thread: {}", key.thread_id);
        self.0.lock().unwrap().push(line);
    }

    async fn save_all(&self) -> bool {
        self.0.lock().unwrap().push("save all".into());
        true
    }

    fn open_composer(&self, draft: DraftData) {
        let line = format!("composer: {}", draft.subject);
        self.0.lock().unwrap().push(line);
    }

    fn bring_forward(&self) -> bool {
        self.0.lock().unwrap().push("forward".into());
        true
    }
}

fn draft() -> DraftData {
    DraftData {
        account: 1,
        from: "dana.reyes@example.com".into(),
        to: vec!["ana@example.com".into()],
        cc: Vec::new(),
        bcc: Vec::new(),
        subject: "Lunch".into(),
        html: String::new(),
        attachments: Vec::new(),
        reply_to: None,
        draft_id: None,
        composer: 0,
    }
}
