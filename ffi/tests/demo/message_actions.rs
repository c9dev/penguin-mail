//! Message actions through `PenguinMail` against the demo core: the list in
//! Settings, a test, a run whose program answers with a reply, and the runs
//! new mail starts.
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::Arc;

use mailrs_ffi::{
    ActionAnswer, ActionTest, EngineEvent, FfiError, MailboxKey, MessageActionInput,
    SettingsHandle, StandardBox, ThreadKey,
};

use crate::common::list::{Shown, key};
use crate::common::{BOTH, Running, demo_lock};

const INBOX: MailboxKey = MailboxKey::Unified {
    standard: StandardBox::Inbox,
};

/// A script that keeps what it was given in the folder and prints `reply`.
struct Script {
    folder: tempfile::TempDir,
}

impl Script {
    fn printing(reply: &str) -> Script {
        let folder = tempfile::tempdir().unwrap();
        let text = format!(
            "cat \"$1\" >> '{0}/mail'\ncat >> '{0}/payload'\necho >> '{0}/payload'\ncat <<'END'\n{1}\nEND\n",
            folder.path().display(),
            reply
        );
        std::fs::write(folder.path().join("run.sh"), text).unwrap();
        Script { folder }
    }

    fn command(&self) -> String {
        format!("sh '{}' %f", self.path("run.sh").display())
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    fn kept(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }
}

fn input(was: Option<&str>, name: &str, command: &str) -> MessageActionInput {
    MessageActionInput {
        was: was.map(str::to_string),
        name: name.into(),
        command: command.into(),
        in_menus: true,
        on_new_mail: false,
        accounts: Vec::new(),
    }
}

fn settings(running: &mut Running) -> Arc<SettingsHandle> {
    let mail = Arc::clone(&running.mail);
    running.wait(30, mail.open_settings()).unwrap()
}

fn save(running: &mut Running, command: &str) {
    let settings = settings(running);
    let saved = settings.save_message_action(input(None, "File", command));
    assert_eq!(running.wait(30, saved).unwrap(), None);
}

fn listed(running: &mut Running) -> Vec<String> {
    let mail = Arc::clone(&running.mail);
    running.wait(30, mail.listed_message_actions()).unwrap()
}

/// Every answer of a run of the action named File on `keys`.
fn run(running: &mut Running, keys: Vec<ThreadKey>) -> Vec<ActionAnswer> {
    let mail = Arc::clone(&running.mail);
    let run = running
        .wait(30, mail.run_message_action("File".into(), keys, INBOX))
        .unwrap()
        .expect("the action is listed");
    let mut answers = Vec::new();
    while let Some(answer) = running.wait(60, Arc::clone(&run).next()).unwrap() {
        answers.push(answer);
    }
    answers
}

fn rows(running: &mut Running) -> (Shown, Vec<ThreadKey>) {
    let mut shown = Shown::open(running);
    shown.list.show(INBOX);
    shown.until(running, "the inbox", |shown| shown.rows.len() > 3);
    let keys = shown.rows.iter().map(key).collect();
    (shown, keys)
}

#[test]
fn settings_keeps_the_list_and_the_menus_leave_out_what_is_off() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let settings = settings(&mut running);
        let mut save = |input| running.wait(30, settings.save_message_action(input)).unwrap();
        assert_eq!(
            save(input(None, " ", "true")).as_deref(),
            Some("Give the action a name")
        );
        assert_eq!(save(input(None, "File", "file-it --to 'a b' %f")), None);
        assert!(save(input(None, "File", "true")).is_some(), "the name is taken");
        assert_eq!(save(input(Some("File"), "File It", "file-it --to 'a b' %f")), None);
        let data = running.wait(30, settings.message_actions()).unwrap();
        assert_eq!(data.rows.len(), 1);
        assert_eq!(data.rows[0].name, "File It");
        assert_eq!(data.rows[0].switch_name, "Turn File It On or Off");
        assert_eq!(listed(&mut running), ["File It"]);
        let off = settings.set_message_action("File It".into(), false);
        running.wait(30, off).unwrap();
        assert!(listed(&mut running).is_empty());
        let mail = Arc::clone(&running.mail);
        let gone = mail.run_message_action("File It".into(), Vec::new(), INBOX);
        assert!(running.wait(30, gone).unwrap().is_none());
        let remove = settings.remove_message_action("File It".into());
        running.wait(30, remove).unwrap();
        let data = running.wait(30, settings.message_actions()).unwrap();
        assert!(data.rows.is_empty());
    }
}

#[test]
fn a_test_hands_over_the_message_and_changes_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let script = Script::printing(r#"{"toast": "Case 12", "archive": true}"#);
        let (mut shown, keys) = rows(&mut running);
        let settings = settings(&mut running);
        let typed = input(None, "File", &script.command());
        let nowhere = settings.test_message_action(typed.clone(), None);
        let ActionTest::Said { line } = running.wait(30, nowhere).unwrap() else {
            panic!("a test without a conversation says so");
        };
        assert!(line.starts_with("Open a conversation"), "{line}");
        assert_eq!(script.kept("payload"), "");
        let test = settings.test_message_action(typed, Some(keys[0].clone()));
        assert_eq!(
            running.wait(60, test).unwrap(),
            ActionTest::Said {
                line: "It worked and said: Case 12. It asked for: archive".into()
            }
        );
        assert!(script.kept("mail").contains("Subject:"));
        assert!(script.kept("payload").contains(r#""event":"test""#));
        shown.list.reload();
        shown.until(&mut running, "the inbox again", |shown| shown.set_rows() > 1);
        assert_eq!(key(&shown.rows[0]), keys[0], "nothing was archived");
        let problem = settings.test_message_action(input(None, "", "true"), None);
        assert!(matches!(
            running.wait(30, problem).unwrap(),
            ActionTest::Problem { .. }
        ));
    }
}

#[test]
fn a_reply_changes_the_mail_with_one_undo_and_opens_a_draft() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let script = Script::printing(
            r#"{"toast": "Case 12", "flag": "red", "label": "Nowhere", "archive": true, "draft_reply": "On it."}"#,
        );
        save(&mut running, &script.command());
        let (mut shown, keys) = rows(&mut running);
        let answers = run(&mut running, vec![keys[0].clone()]);
        assert_eq!(answers.len(), 1);
        let answer = &answers[0];
        assert_eq!(answer.key, keys[0]);
        let toast = answer.outcome.toast.clone().unwrap();
        assert!(toast.starts_with("Case 12\n"), "{toast}");
        assert!(toast.contains("“Nowhere”"), "{toast}");
        assert!(answer.outcome.move_on, "the archive left the inbox");
        let draft = answer.draft.clone().expect("a reply to read and send");
        assert!(draft.html.contains("On it.") || draft.markdown.contains("On it."));
        assert!(!draft.to.is_empty());
        shown.until(&mut running, "the archived row to go", |shown| {
            shown.rows.iter().all(|row| key(row) != keys[0])
        });
        let mail = Arc::clone(&running.mail);
        let undo = answer.outcome.undo.expect("one Undo");
        running.wait(30, mail.undo(undo)).unwrap();
        shown.until(&mut running, "the row back, without its flag", |shown| {
            shown
                .rows
                .iter()
                .any(|row| key(row) == keys[0] && !row.flagged)
        });
        let again = running.wait(30, mail.undo(undo));
        assert!(matches!(again, Err(FfiError::Failed { .. })));
    }
}

#[test]
fn a_selection_goes_one_after_another_and_drafts_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let script = Script::printing(r#"{"mark_read": false, "draft_reply": "On it."}"#);
        save(&mut running, &script.command());
        let (_shown, keys) = rows(&mut running);
        let answers = run(&mut running, keys[..3].to_vec());
        assert_eq!(answers.len(), 3);
        assert!(answers.iter().all(|answer| answer.draft.is_none()));
        assert_eq!(script.kept("payload").lines().count(), 3);
        // The same change three times shares one Undo. Marking mail says
        // nothing of its own, so the run says it is done.
        assert!(answers[0].outcome.undo.is_some());
        assert_eq!(answers[2].outcome.undo, answers[0].outcome.undo);
        assert_eq!(answers[2].outcome.toast.as_deref(), Some("File is done"));
    }
}

#[test]
fn a_program_that_fails_says_why_and_stopping_ends_the_run() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        save(&mut running, "sh -c 'echo no server >&2; exit 3'");
        let (_shown, keys) = rows(&mut running);
        let answers = run(&mut running, vec![keys[0].clone()]);
        assert_eq!(
            answers[0].outcome.toast.as_deref(),
            Some("File failed with status 3: no server")
        );
        assert_eq!(answers[0].outcome.undo, None);
        let mail = Arc::clone(&running.mail);
        let run = running
            .wait(30, Arc::clone(&mail).run_message_action("File".into(), keys[..2].to_vec(), INBOX))
            .unwrap()
            .unwrap();
        mail.stop_message_actions();
        assert_eq!(running.wait(30, Arc::clone(&run).next()).unwrap(), None);
        assert_eq!(running.wait(30, run.next()).unwrap(), None);
    }
}

/// An action new mail runs, out of the menus, for the account at `account`
/// or every account.
fn on_new_mail(name: &str, command: &str, account: Option<&str>) -> MessageActionInput {
    MessageActionInput {
        in_menus: false,
        on_new_mail: true,
        accounts: account.map(str::to_string).into_iter().collect(),
        ..input(None, name, command)
    }
}

/// The next toast line nobody pressed for, within `secs`.
fn notice(running: &mut Running, secs: u64) -> Option<String> {
    let events = running.events.clone();
    let heard = crate::common::within(secs, async move {
        while let Ok(event) = events.recv().await {
            if let EngineEvent::Notice { line } = event {
                return line;
            }
        }
        String::new()
    });
    running.wait(secs + 5, heard)
}

#[test]
fn the_editor_keeps_what_runs_an_action_and_the_menus_leave_out_one_for_new_mail() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let settings = settings(&mut running);
    let data = running.wait(30, settings.message_actions()).unwrap();
    assert_eq!(data.runs_on.new_mail, "New Mail");
    assert!(data.runs_on.caution.starts_with("Anyone can send mail"));
    assert_eq!(data.new_choices[0].label, "All Accounts");
    assert!(data.new_choices.len() > 1, "one choice for each mail account");
    let address = data.new_choices[1].accounts[0].clone();
    let mut nothing = input(None, "Quiet", "true");
    nothing.in_menus = false;
    let refused = running.wait(30, settings.save_message_action(nothing)).unwrap();
    assert_eq!(refused.as_deref(), Some("Turn on Message Menus or New Mail"));
    let saved = settings.save_message_action(on_new_mail("Sort", "true", Some(&address)));
    assert_eq!(running.wait(30, saved).unwrap(), None);
    let row = running.wait(30, settings.message_actions()).unwrap().rows[0].clone();
    assert_eq!(
        row.new_mail_line.as_deref(),
        Some(format!("Runs on new mail in {address}").as_str())
    );
    assert!(!row.in_menus && row.on_new_mail);
    assert_eq!(row.choices[row.chosen as usize].accounts, [address]);
    assert!(listed(&mut running).is_empty(), "out of the menus");
}

#[test]
fn new_mail_runs_the_action_with_nobody_pressing_and_says_only_its_words() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let script = Script::printing(r#"{"toast": "Filed as case 7", "flag": "red"}"#);
    let settings = settings(&mut running);
    let saved = settings.save_message_action(on_new_mail("Sort", &script.command(), None));
    assert_eq!(running.wait(30, saved).unwrap(), None);
    let (mut shown, keys) = rows(&mut running);
    let fresh = shown
        .rows
        .iter()
        .find(|row| !row.flagged)
        .map(key)
        .expect("a row without a flag");
    while running.events.try_recv().is_ok() {}
    let mail = Arc::clone(&running.mail);
    running.wait(30, mail.pretend_new_mail(vec![fresh.clone()])).unwrap();
    assert_eq!(notice(&mut running, 60).as_deref(), Some("Sort: Filed as case 7"));
    assert!(script.kept("payload").contains(r#""event":"new_mail""#));
    shown.until(&mut running, "the new mail to take its flag", |shown| {
        shown.rows.iter().any(|row| key(row) == fresh && row.flagged)
    });
    // Turned off, it takes no more mail, and no menu lists it either.
    let off = settings.set_message_action("Sort".into(), false);
    running.wait(30, off).unwrap();
    let other = keys.iter().find(|k| **k != fresh).unwrap().clone();
    running.wait(30, mail.pretend_new_mail(vec![other])).unwrap();
    assert_eq!(notice(&mut running, 3), None);
    assert_eq!(script.kept("payload").lines().count(), 1);
}

#[test]
fn a_program_that_fails_on_new_mail_says_so_once_for_all_that_waits() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let settings = settings(&mut running);
    let failing = on_new_mail("Sort", "sh -c 'echo no server >&2; exit 3'", None);
    assert_eq!(running.wait(30, settings.save_message_action(failing)).unwrap(), None);
    let (_shown, keys) = rows(&mut running);
    while running.events.try_recv().is_ok() {}
    let mail = Arc::clone(&running.mail);
    running.wait(30, mail.pretend_new_mail(keys[..3].to_vec())).unwrap();
    assert_eq!(
        notice(&mut running, 60).as_deref(),
        Some("Sort failed with status 3: no server")
    );
    assert_eq!(notice(&mut running, 3), None, "said once for the three");
}
