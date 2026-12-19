//! Signing and encrypting a message: what the composer offers, and when it
//! asks the engines. The demo core answers for gpg and gpgsm from a list of
//! addresses, so nobody's own keyring is read.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::{BOTH, Running, change_settings, demo_lock};
use crate::compose::{account, blank};
use futures::future::BoxFuture;
use mailrs_domain::AccountId;
use mailrs_ffi::{DraftData, KeysHold, ProtectionData};

/// Counts each question to the engines, and holds the answers it is told
/// to.
struct Asked {
    questions: AtomicUsize,
    /// How many of the next questions wait until `release` is sent to.
    holds: AtomicUsize,
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl KeysHold for Asked {
    fn asking(&self, _addresses: Vec<String>) -> Option<BoxFuture<'static, ()>> {
        self.questions.fetch_add(1, Ordering::SeqCst);
        if self.holds.load(Ordering::SeqCst) == 0 {
            return None;
        }
        self.holds.fetch_sub(1, Ordering::SeqCst);
        let reached = self.reached.clone();
        let release = self.release.clone();
        Some(Box::pin(async move {
            let _ = reached.send(()).await;
            let _ = release.recv().await;
        }))
    }
}

fn watching(
    running: &mut Running,
) -> (
    Arc<Asked>,
    async_channel::Receiver<()>,
    async_channel::Sender<()>,
) {
    let (reached, reaching) = async_channel::bounded(4);
    let (let_go, release) = async_channel::bounded(4);
    let asked = Arc::new(Asked {
        questions: AtomicUsize::new(0),
        holds: AtomicUsize::new(0),
        reached,
        release,
    });
    let mail = Arc::clone(&running.mail);
    let hold: Arc<dyn KeysHold> = asked.clone();
    running.wait(30, mail.hold_keys(hold)).unwrap();
    (asked, reaching, let_go)
}

fn engines(running: &mut Running, pgp: Option<&[&str]>, smime: Option<&[&str]>) {
    let own = |list: Option<&[&str]>| list.map(|l| l.iter().map(|a| a.to_string()).collect());
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.fake_engines(own(pgp), own(smime)))
        .unwrap();
}

fn options(running: &mut Running, draft: &DraftData) -> ProtectionData {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.protection_options(draft.clone()))
        .expect("the options answer")
}

fn choose(running: &mut Running, draft: &DraftData, on: bool) -> ProtectionData {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.choose_encrypt(draft.clone(), on))
        .expect("the choice answers")
}

fn to(running: &mut Running, who: &[&str]) -> (AccountId, DraftData) {
    let (id, _) = account(running);
    let mut draft = blank(running, id);
    draft.to = who.iter().map(|w| w.to_string()).collect();
    (id, draft)
}

#[test]
fn no_engine_offers_neither() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        engines(&mut running, None, None);
        let (_, draft) = to(&mut running, &["ann@example.com"]);
        let got = options(&mut running, &draft);
        assert!(!got.offered, "{mode:?}");
        assert!(
            !got.sign && !got.can_encrypt && !got.encrypt && got.shield.is_none(),
            "{mode:?}: {got:?}"
        );
    }
}

#[test]
fn a_recipient_with_a_key_lets_encrypt_be_chosen() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        engines(&mut running, Some(&["ann@example.com"]), None);
        let (_, draft) = to(&mut running, &["Ann <ann@example.com>"]);
        let got = options(&mut running, &draft);
        assert!(got.offered && got.can_encrypt, "{mode:?}: {got:?}");
        assert!(!got.encrypt, "{mode:?}: it stays off until chosen");
        assert!(got.note.contains("keys"), "{mode:?}: {}", got.note);
        let chosen = choose(&mut running, &draft, true);
        assert!(chosen.encrypt, "{mode:?}");
        assert_eq!(
            chosen.shield.map(|s| s.said),
            Some("Encrypted".to_string()),
            "{mode:?}"
        );
        let off = choose(&mut running, &draft, false);
        assert!(!off.encrypt && off.shield.is_none(), "{mode:?}");
    }
}

#[test]
fn a_recipient_without_one_says_why() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        engines(&mut running, Some(&["ann@example.com"]), None);
        let (_, draft) = to(&mut running, &["ann@example.com", "bob@example.com"]);
        let got = options(&mut running, &draft);
        assert!(got.offered && !got.can_encrypt && !got.encrypt, "{mode:?}");
        assert!(
            got.note.contains("bob@example.com"),
            "{mode:?}: {}",
            got.note
        );
        // Choosing Encrypt anyway turns nothing on.
        assert!(!choose(&mut running, &draft, true).encrypt, "{mode:?}");
    }
}

#[test]
fn the_same_addresses_in_another_order_ask_once() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        engines(
            &mut running,
            Some(&["a@example.com", "b@example.com"]),
            None,
        );
        let (asked, _, _) = watching(&mut running);
        let (_, one) = to(&mut running, &["a@example.com", "b@example.com"]);
        options(&mut running, &one);
        assert_eq!(asked.questions.load(Ordering::SeqCst), 1, "{mode:?}");
        let mut other = one.clone();
        other.to = vec!["B <b@example.com>".into(), "A <A@Example.com>".into()];
        other.cc = vec!["a@example.com".into()];
        options(&mut running, &other);
        assert_eq!(
            asked.questions.load(Ordering::SeqCst),
            1,
            "{mode:?}: the same set, asked once"
        );
        // A half-typed address is no address yet.
        other.to.push("c@".into());
        options(&mut running, &other);
        assert_eq!(asked.questions.load(Ordering::SeqCst), 1, "{mode:?}");
        other.to.push("c@example.com".into());
        options(&mut running, &other);
        assert_eq!(asked.questions.load(Ordering::SeqCst), 2, "{mode:?}");
    }
}

#[test]
fn moving_an_address_into_bcc_asks_again() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        engines(&mut running, Some(&["a@example.com"]), None);
        let (asked, _, _) = watching(&mut running);
        let (_, mut draft) = to(&mut running, &["a@example.com"]);
        options(&mut running, &draft);
        draft.to = vec![];
        draft.bcc = vec!["a@example.com".into()];
        options(&mut running, &draft);
        assert_eq!(asked.questions.load(Ordering::SeqCst), 2, "{mode:?}");
    }
}

#[test]
fn encrypt_when_possible_turns_it_on_until_the_writer_chooses() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        change_settings(&mut running, |s| s.encrypt_when_possible = true);
        running.mail.accounts_changed();
        engines(&mut running, Some(&["ann@example.com"]), None);
        let (_, mut draft) = to(&mut running, &["ann@example.com"]);
        assert!(
            options(&mut running, &draft).encrypt,
            "{mode:?}: a chance taken"
        );
        // The writer turns it off, and it stays off as the recipients change.
        assert!(!choose(&mut running, &draft, false).encrypt, "{mode:?}");
        draft.cc = vec!["ann@example.com".into(), "ann2@example.com".into()];
        draft.to = vec!["ann@example.com".into()];
        draft.encrypt = false;
        engines(
            &mut running,
            Some(&["ann@example.com", "ann2@example.com"]),
            None,
        );
        assert!(
            !options(&mut running, &draft).encrypt,
            "{mode:?}: their wish stands"
        );
    }
}

#[test]
fn sign_by_default_starts_on() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        change_settings(&mut running, |s| s.sign_by_default = true);
        running.mail.accounts_changed();
        engines(&mut running, Some(&[]), None);
        let (id, _) = account(&mut running);
        let draft = blank(&mut running, id);
        assert!(draft.sign, "{mode:?}");
        let got = options(&mut running, &draft);
        assert!(got.sign, "{mode:?}");
        assert_eq!(
            got.shield.map(|s| s.said),
            Some("Signed".to_string()),
            "{mode:?}"
        );
        // With no engine, nothing starts signed.
        engines(&mut running, None, None);
        let again = blank(&mut running, id);
        assert!(!again.sign, "{mode:?}");
    }
}

#[test]
fn a_key_answer_for_recipients_that_moved_on_is_dropped() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        engines(&mut running, Some(&["a@example.com"]), None);
        let (asked, reached, let_go) = watching(&mut running);
        let (_, first) = to(&mut running, &["a@example.com"]);
        // The first question's answer waits in the engine.
        asked.holds.store(1, Ordering::SeqCst);
        let mail = Arc::clone(&running.mail);
        let waiting = first.clone();
        let late = running.call(async move { mail.protection_options(waiting).await });
        running.wait(30, reached.recv()).unwrap();
        // The recipients change and the new question is answered.
        let mut moved = first.clone();
        moved.to = vec!["a@example.com".into(), "b@example.com".into()];
        let now = options(&mut running, &moved);
        assert!(
            !now.can_encrypt && now.note.contains("b@example.com"),
            "{mode:?}: {now:?}"
        );
        let_go.send_blocking(()).unwrap();
        let late = running
            .wait(30, late.recv())
            .unwrap()
            .expect("the late call answers");
        // The late answer does not write over the newer one: it says what
        // is true of the recipients now.
        assert_eq!(late, now, "{mode:?}");
        // And the newer question is still the one remembered.
        let before = asked.questions.load(Ordering::SeqCst);
        assert_eq!(options(&mut running, &moved), now, "{mode:?}");
        assert_eq!(asked.questions.load(Ordering::SeqCst), before, "{mode:?}");
    }
}

#[test]
fn a_message_the_writer_chose_to_encrypt_is_never_saved_readable() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        engines(&mut running, Some(&["ann@example.com"]), None);
        let (_, mut draft) = to(&mut running, &["Ann <ann@example.com>"]);
        draft.subject = "Secret".into();
        draft.html = "the plan".into();
        assert!(choose(&mut running, &draft, true).encrypt, "{mode:?}");
        // Bob has no key, so Encrypt turns itself off, yet the writer still
        // means the message to be secret.
        draft.to.push("Bob <bob@example.com>".into());
        let got = options(&mut running, &draft);
        assert!(!got.encrypt, "{mode:?}");
        draft.encrypt = false;
        let mail = Arc::clone(&running.mail);
        let state = mailrs_ffi::AutosaveState {
            enabled: true,
            dirty: true,
            ..Default::default()
        };
        assert!(
            !running
                .wait(30, mail.autosave_allowed(draft.clone(), state))
                .unwrap(),
            "{mode:?}: a secret message is never autosaved"
        );
        // Saved by hand it goes in sealed, which this computer cannot do
        // for want of the writer's own key, rather than readable.
        let saved = running.wait(30, mail.save(draft.clone()));
        assert!(saved.is_err(), "{mode:?}: saved readable: {saved:?}");
    }
}

#[test]
fn a_second_question_for_the_same_recipients_waits_for_the_first_answer() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        engines(&mut running, Some(&["a@example.com"]), None);
        let (asked, reached, let_go) = watching(&mut running);
        let (_, draft) = to(&mut running, &["a@example.com"]);
        asked.holds.store(1, Ordering::SeqCst);
        let mail = Arc::clone(&running.mail);
        let waiting = draft.clone();
        let first = running.call(async move { mail.protection_options(waiting).await });
        running.wait(30, reached.recv()).unwrap();
        // Sign was toggled while the engines were still answering: the same
        // recipients, asked again, must not read an answer not yet given.
        let second = options(&mut running, &draft);
        assert!(second.can_encrypt, "{mode:?}: {second:?}");
        let_go.send_blocking(()).unwrap();
        let first = running.wait(30, first.recv()).unwrap().expect("answers");
        assert!(first.can_encrypt, "{mode:?}: {first:?}");
    }
}

/// The addresses the demo's accounts send from.
fn emails(running: &mut Running) -> Vec<String> {
    let mail = Arc::clone(&running.mail);
    let data = running
        .wait(30, mail.spelling())
        .expect("the accounts read");
    data.accounts.into_iter().map(|a| a.email).collect()
}

fn group(running: &mut Running) -> Option<mailrs_ffi::ProtectionSettingsData> {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.protection_settings())
        .expect("the group answers")
}

#[test]
fn no_engine_offers_no_group() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        engines(&mut running, None, None);
        assert_eq!(group(&mut running), None, "{mode:?}");
    }
}

#[test]
fn an_engine_with_a_key_names_the_address_it_holds() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let mine = emails(&mut running);
        engines(&mut running, Some(&[mine[0].as_str()]), None);
        let shown = group(&mut running).expect("a group");
        let keys = shown.keys.expect("a keys line");
        assert!(
            keys.starts_with(&format!("gpg holds a key for {}", mine[0])),
            "{mode:?}: {keys}"
        );
        assert_eq!(shown.certificates, None, "{mode:?}");
        assert_eq!(
            shown.description,
            "Penguin Mail signs and encrypts through gpg, which holds your keys and asks for \
             your passphrase itself.",
            "{mode:?}"
        );
        assert_eq!(shown.groups[0].rows.len(), 2, "{mode:?}");
    }
}

#[test]
fn a_second_call_after_a_change_to_the_keys_says_so() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let mine = emails(&mut running);
        engines(&mut running, Some(&[]), Some(&[]));
        let before = group(&mut running).expect("a group");
        assert!(
            before
                .keys
                .as_deref()
                .unwrap()
                .starts_with("gpg holds no key for any"),
            "{mode:?}"
        );
        assert!(before.description.contains("gpg and gpgsm"), "{mode:?}");
        engines(
            &mut running,
            Some(&[mine[0].as_str()]),
            Some(&[mine[0].as_str()]),
        );
        let after = group(&mut running).expect("a group");
        assert!(
            after.keys.unwrap().starts_with("gpg holds a key for"),
            "{mode:?}"
        );
        assert!(
            after
                .certificates
                .unwrap()
                .starts_with("gpgsm holds a certificate for"),
            "{mode:?}"
        );
    }
}

#[test]
fn the_two_switches_save_through_set() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        engines(&mut running, Some(&[]), None);
        let mail = Arc::clone(&running.mail);
        let settings = running.wait(30, mail.open_settings()).unwrap();
        let kept = Arc::clone(&settings);
        assert!(
            running
                .wait(30, async move {
                    kept.set_switch("sign-by-default".into(), true).await
                })
                .unwrap(),
            "{mode:?}"
        );
        settings.close();
        let shown = group(&mut running).expect("a group");
        let on = |key: &str| {
            shown.groups[0].rows.iter().find_map(|row| match row {
                mailrs_ffi::PaneRow::Switch { key: k, on, .. } if k == key => Some(*on),
                _ => None,
            })
        };
        assert_eq!(on("sign-by-default"), Some(true), "{mode:?}");
        assert_eq!(on("encrypt-when-possible"), Some(false), "{mode:?}");
    }
}

#[test]
fn the_switches_answer_without_asking_the_engines() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        engines(&mut running, None, None);
        let mail = Arc::clone(&running.mail);
        let settings = running.wait(30, mail.open_settings()).unwrap();
        let kept = Arc::clone(&settings);
        running
            .wait(30, async move {
                kept.set_switch("encrypt-when-possible".into(), true).await
            })
            .unwrap();
        settings.close();
        let mail = Arc::clone(&running.mail);
        let groups = running
            .wait(30, mail.protection_switches())
            .expect("the switches answer");
        let on = |key: &str| {
            groups[0].rows.iter().find_map(|row| match row {
                mailrs_ffi::PaneRow::Switch { key: k, on, .. } if k == key => Some(*on),
                _ => None,
            })
        };
        assert_eq!(on("encrypt-when-possible"), Some(true), "{mode:?}");
        assert_eq!(on("sign-by-default"), Some(false), "{mode:?}");
    }
}
