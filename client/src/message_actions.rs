//! Message actions: programs the person names in Preferences, which a
//! message can be handed to from its menu or from the More menu.
//!
//! The program gets the message as an `.eml` file, the RFC 822 bytes the
//! server holds, named by `%f` in its arguments. Its headers come as
//! environment variables too, so a short script need not read MIME. No
//! shell runs between the app and the program, and nothing from the
//! message ever becomes a word of the command line, so a subject cannot
//! smuggle in a command.
//!
//! The exit status says whether the hand-off worked. On success the
//! program may answer on its standard output: one line of text for the
//! toast, or one JSON object (the reply, see [`Reply`]) asking for a few
//! follow-ups the window carries out the way a press of its own buttons
//! would. The reply is read as untrusted: keys outside the list are left
//! out with a line in the log, and none of them can run anything.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use mailrs_domain::{Address, FlagColor, MessageMeta};
use mailrs_sync::{MailAction, TriageAction};
use serde_json::Value;

pub use crate::settings::message_actions::{Event, MessageAction};

/// How long a program may take before the app stops it and says so.
pub const TIMEOUT: Duration = Duration::from_secs(120);

/// The word, or part of a word, that stands for the message's file.
const FILE: &str = "%f";

/// The reply format this app reads. A reply naming a later one is still
/// read for the keys this one knows.
pub const REPLY_VERSION: u64 = 1;

/// The most characters of a program's words a toast carries.
const SAID_CHARS: usize = 200;

/// What a program learns about the message besides its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// What handed the message over.
    pub event: Event,
    /// The `Message-ID` header, or empty when the message has none.
    pub message_id: String,
    pub from: String,
    pub to: String,
    pub cc: String,
    pub subject: String,
    /// When the message was sent, as RFC 3339 in UTC.
    pub date: String,
    /// The address of the account the message is in.
    pub account: String,
    /// The mailbox it was picked from, as the window names it.
    pub mailbox: String,
}

impl Facts {
    pub fn of(event: Event, meta: &MessageMeta, account: &str, mailbox: &str) -> Facts {
        Facts {
            event,
            message_id: meta.rfc822_msgid.clone().unwrap_or_default(),
            from: meta.from.as_ref().map(written).unwrap_or_default(),
            to: meta.to.iter().map(written).collect::<Vec<_>>().join(", "),
            cc: meta.cc.iter().map(written).collect::<Vec<_>>().join(", "),
            subject: meta.subject.clone(),
            date: chrono::DateTime::from_timestamp_millis(meta.date)
                .map(|date| date.to_rfc3339())
                .unwrap_or_default(),
            account: account.to_string(),
            mailbox: mailbox.to_string(),
        }
    }

    /// The variables the program runs with, beside the action's own.
    fn environment(&self, file: &Path) -> Vec<(&'static str, String)> {
        [
            ("PENGUIN_MAIL_EVENT", self.event.name().to_string()),
            ("PENGUIN_MAIL_FILE", file.to_string_lossy().into_owned()),
            ("PENGUIN_MAIL_MESSAGE_ID", self.message_id.clone()),
            ("PENGUIN_MAIL_FROM", self.from.clone()),
            ("PENGUIN_MAIL_TO", self.to.clone()),
            ("PENGUIN_MAIL_CC", self.cc.clone()),
            ("PENGUIN_MAIL_SUBJECT", self.subject.clone()),
            ("PENGUIN_MAIL_DATE", self.date.clone()),
            ("PENGUIN_MAIL_ACCOUNT", self.account.clone()),
            ("PENGUIN_MAIL_MAILBOX", self.mailbox.clone()),
        ]
        .into_iter()
        // A variable cannot hold a NUL, and one in a header would stop
        // the program from starting at all.
        .map(|(name, value)| (name, value.replace('\0', "")))
        .collect()
    }
}

impl Facts {
    /// The payload on the program's standard input: one JSON object
    /// naming the event, the file and the message, so one program can take
    /// several events and read them the way a webhook reads its body.
    pub fn payload(&self, file: &Path) -> String {
        serde_json::json!({
            "version": REPLY_VERSION,
            "event": self.event.name(),
            "file": file.to_string_lossy(),
            "account": self.account,
            "mailbox": self.mailbox,
            "message": {
                "message_id": self.message_id,
                "from": self.from,
                "to": self.to,
                "cc": self.cc,
                "subject": self.subject,
                "date": self.date,
            },
        })
        .to_string()
    }
}

/// An address as a header writes it: `Ana <ana@example.com>`.
fn written(address: &Address) -> String {
    match address
        .name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
    {
        Some(name) => format!("{name} <{}>", address.email),
        None => address.email.clone(),
    }
}

/// The message a run hands over out of `messages`, a thread's stored
/// messages oldest first: the one `message_id` names, or with none, the
/// newest, which is the one a conversation's row shows.
pub fn pick(messages: Vec<MessageMeta>, message_id: Option<&str>) -> Option<MessageMeta> {
    match message_id {
        Some(id) => messages.into_iter().find(|m| m.id == id),
        None => messages.into_iter().last(),
    }
}

/// The action's arguments with `%f` put in for the file.
pub fn arguments(action: &MessageAction, file: &Path) -> Vec<String> {
    let file = file.to_string_lossy();
    action
        .args
        .iter()
        .map(|arg| arg.replace(FILE, &file))
        .collect()
}

/// How one run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The program exited with status 0, saying this.
    Done(Reply),
    /// It exited with another status, or was ended by a signal when
    /// `code` is `None`. `said` is the last line it wrote to its errors.
    Failed {
        code: Option<i32>,
        said: Option<String>,
    },
    /// It ran past [`TIMEOUT`] and was stopped.
    TimedOut,
    /// It never started: the file could not be written or the program
    /// could not be run, for this reason.
    NotStarted(String),
}

/// Hands `raw` to `action` in a file under `folder`, waits up to
/// `timeout` for it, and takes the file away again.
pub async fn run(
    action: &MessageAction,
    raw: &[u8],
    facts: &Facts,
    folder: &Path,
    timeout: Duration,
) -> Outcome {
    let file = match Handed::write(folder, raw).await {
        Ok(file) => file,
        Err(err) => return Outcome::NotStarted(err.to_string()),
    };
    let mut command = tokio::process::Command::new(&action.command);
    command
        .args(arguments(action, &file.path))
        .envs(&action.env)
        .envs(facts.environment(&file.path))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Dropping the wait, as the timeout does, stops the program.
        .kill_on_drop(true);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => return Outcome::NotStarted(err.to_string()),
    };
    // The payload is written beside the wait, so a program that never
    // reads its input cannot stall the run on a full pipe. It may also
    // close its input early, and that is no failure.
    if let Some(mut input) = child.stdin.take() {
        let payload = facts.payload(&file.path);
        tokio::spawn(async move {
            let _ = tokio::io::AsyncWriteExt::write_all(&mut input, payload.as_bytes()).await;
        });
    }
    let outcome = match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Err(_) => Outcome::TimedOut,
        Ok(Err(err)) => Outcome::Failed {
            code: None,
            said: Some(err.to_string()),
        },
        Ok(Ok(output)) if output.status.success() => {
            Outcome::Done(read_reply(&String::from_utf8_lossy(&output.stdout)))
        }
        Ok(Ok(output)) => Outcome::Failed {
            code: output.status.code(),
            said: last_line(&String::from_utf8_lossy(&output.stderr)),
        },
    };
    drop(file);
    outcome
}

/// The message's file, which goes when this is dropped.
struct Handed {
    path: PathBuf,
}

impl Handed {
    /// Writes `raw` to a new file only this user can read, under a name
    /// nobody can guess, in `folder`.
    async fn write(folder: &Path, raw: &[u8]) -> std::io::Result<Handed> {
        tokio::fs::create_dir_all(folder).await?;
        let path = folder.join(format!("message-{:016x}.eml", rand::random::<u64>()));
        let mut options = tokio::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&path).await?;
        let handed = Handed { path };
        tokio::io::AsyncWriteExt::write_all(&mut file, raw).await?;
        tokio::io::AsyncWriteExt::flush(&mut file).await?;
        Ok(handed)
    }
}

impl Drop for Handed {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// What a program answered on its standard output. Every field is
/// optional, and a program that prints nothing asks for nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reply {
    /// Words for the toast in place of the app's own.
    pub toast: Option<String>,
    /// A label to add, by the name the sidebar shows.
    pub label: Option<String>,
    /// A flag to put on, in this colour.
    pub flag: Option<FlagColor>,
    /// Mark the message read, or unread for `false`.
    pub mark_read: Option<bool>,
    /// Archive the message.
    pub archive: bool,
}

impl Reply {
    /// Whether the reply asks the window to change the message.
    pub fn changes_mail(&self) -> bool {
        self.label.is_some() || self.flag.is_some() || self.mark_read.is_some() || self.archive
    }
}

/// What `reply` asks for, as changes the engine can make with no window
/// on screen, for a run that new mail started. A label goes by name and is
/// never created: one the account lacks is skipped, as the window skips
/// it. Archiving comes last, like the window's presses.
pub fn changes(reply: &Reply) -> Vec<MailAction> {
    let mut changes = Vec::new();
    if let Some(label) = &reply.label {
        changes.push(MailAction::Label {
            add: vec![label.clone()],
            remove: Vec::new(),
            create: false,
        });
    }
    if let Some(color) = reply.flag {
        changes.push(MailAction::Flag(Some(color)));
    }
    match reply.mark_read {
        Some(true) => changes.push(MailAction::Triage(TriageAction::MarkRead)),
        Some(false) => changes.push(MailAction::Triage(TriageAction::MarkUnread)),
        None => {}
    }
    if reply.archive {
        changes.push(MailAction::Triage(TriageAction::Archive));
    }
    changes
}

/// Reads a program's standard output. One JSON object is a [`Reply`];
/// otherwise exactly one line of text is the toast, and anything else is
/// no reply at all.
pub fn read_reply(stdout: &str) -> Reply {
    let text = stdout.trim();
    if text.starts_with('{') {
        return match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(keys)) => reply_of(keys),
            _ => {
                tracing::warn!("a message action printed something that is not a JSON object");
                Reply::default()
            }
        };
    }
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    match (lines.next(), lines.next()) {
        (Some(line), None) => Reply {
            toast: Some(cleaned(line)),
            ..Reply::default()
        },
        _ => Reply::default(),
    }
}

fn reply_of(keys: serde_json::Map<String, Value>) -> Reply {
    let mut reply = Reply::default();
    for (key, value) in keys {
        let read = match (key.as_str(), &value) {
            ("version", Value::Number(version)) => {
                if version.as_u64() != Some(REPLY_VERSION) {
                    tracing::warn!(%version, "a message action replied in a later format");
                }
                true
            }
            ("toast", Value::String(words)) => {
                reply.toast = Some(cleaned(words)).filter(|words| !words.is_empty());
                true
            }
            ("label", Value::String(name)) if !name.trim().is_empty() => {
                reply.label = Some(name.trim().to_string());
                true
            }
            ("flag", Value::String(color)) => match color.parse() {
                Ok(color) => {
                    reply.flag = Some(color);
                    true
                }
                Err(_) => false,
            },
            ("mark_read", Value::Bool(read)) => {
                reply.mark_read = Some(*read);
                true
            }
            ("archive", Value::Bool(archive)) => {
                reply.archive = *archive;
                true
            }
            _ => false,
        };
        if !read {
            tracing::warn!(
                key,
                "a message action's reply has a key this app does not read"
            );
        }
    }
    reply
}

/// The last line with words in it, for a failure's toast.
pub fn last_line(text: &str) -> Option<String> {
    text.lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map(cleaned)
}

/// One line a program wrote, made fit for a toast: control characters
/// out, ends trimmed, and cut short.
fn cleaned(line: &str) -> String {
    let line: String = line
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = line.trim();
    match line.char_indices().nth(SAID_CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(id: &str) -> MessageMeta {
        MessageMeta {
            account_id: 1,
            id: id.to_string(),
            thread_id: "t1".to_string(),
            rfc822_msgid: Some("<kite@example.com>".to_string()),
            from: Some(Address {
                name: Some("Ana".to_string()),
                email: "ana@example.com".to_string(),
            }),
            to: vec![
                Address {
                    name: None,
                    email: "me@example.com".to_string(),
                },
                Address {
                    name: Some("Bo".to_string()),
                    email: "bo@example.com".to_string(),
                },
            ],
            cc: Vec::new(),
            subject: "Kite plans".to_string(),
            date: 1_700_000_000_000,
            snippet: String::new(),
            size: 0,
            has_attachments: false,
            held: Default::default(),
            roles: vec![],
            list_unsubscribe: None,
            one_click: false,
        }
    }

    fn action(command: &str, args: &[&str]) -> MessageAction {
        MessageAction {
            name: "Hand off".to_string(),
            command: command.to_string(),
            args: args.iter().map(|a| a.to_string()).collect(),
            ..Default::default()
        }
    }

    fn facts() -> Facts {
        Facts::of(Event::Menu, &meta("m1"), "me@example.com", "Inbox")
    }

    #[test]
    fn the_facts_are_written_the_way_headers_write_them() {
        let facts = facts();
        assert_eq!(facts.message_id, "<kite@example.com>");
        assert_eq!(facts.from, "Ana <ana@example.com>");
        assert_eq!(facts.to, "me@example.com, Bo <bo@example.com>");
        assert_eq!(facts.cc, "");
        assert_eq!(facts.date, "2023-11-14T22:13:20+00:00");
    }

    #[test]
    fn a_nul_in_a_header_does_not_stop_the_program_starting() {
        let mut facts = facts();
        facts.subject = "Kite\0plans".to_string();
        let env = facts.environment(Path::new("/tmp/m.eml"));
        assert!(env.contains(&("PENGUIN_MAIL_SUBJECT", "Kiteplans".to_string())));
    }

    #[test]
    fn percent_f_stands_for_the_file_wherever_it_is_in_a_word() {
        let action = action("archive", &["--file=%f", "%f", "--subject", "%s"]);
        assert_eq!(
            arguments(&action, Path::new("/cache/m.eml")),
            vec!["--file=/cache/m.eml", "/cache/m.eml", "--subject", "%s"]
        );
    }

    #[test]
    fn a_conversation_hands_over_its_newest_message_and_a_message_row_itself() {
        let thread = vec![meta("a"), meta("b"), meta("c")];
        assert_eq!(pick(thread.clone(), None).map(|m| m.id), Some("c".into()));
        assert_eq!(
            pick(thread.clone(), Some("a")).map(|m| m.id),
            Some("a".into())
        );
        assert_eq!(pick(thread, Some("z")), None);
    }

    #[test]
    fn one_line_of_text_is_the_toast_and_more_is_nothing() {
        assert_eq!(
            read_reply("Saved as case 42\n").toast.as_deref(),
            Some("Saved as case 42")
        );
        assert_eq!(read_reply("one\ntwo\n"), Reply::default());
        assert_eq!(read_reply(""), Reply::default());
    }

    #[test]
    fn a_json_reply_asks_for_follow_ups_from_the_list_only() {
        let reply = read_reply(
            r#"{"version": 1, "toast": "Filed", "label": " Filed ", "flag": "green",
                "mark_read": true, "archive": true, "run": "rm -rf ~", "open_url": "https://example.com"}"#,
        );
        assert_eq!(
            reply,
            Reply {
                toast: Some("Filed".into()),
                label: Some("Filed".into()),
                flag: Some(FlagColor::Green),
                mark_read: Some(true),
                archive: true,
            }
        );
        assert!(reply.changes_mail());
    }

    #[test]
    fn a_reply_key_of_the_wrong_kind_is_left_out() {
        let reply = read_reply(r#"{"flag": "plaid", "archive": "yes", "label": 3}"#);
        assert_eq!(reply, Reply::default());
        assert!(!reply.changes_mail());
    }

    #[test]
    fn broken_json_asks_for_nothing() {
        assert_eq!(read_reply("{\"toast\": "), Reply::default());
        assert_eq!(read_reply("{} {}"), Reply::default());
    }

    #[test]
    fn a_toast_is_one_short_line() {
        let long = "x".repeat(500);
        let toast = read_reply(&long).toast.expect("a toast");
        assert_eq!(toast.chars().count(), SAID_CHARS + 1);
        let reply = read_reply(r#"{"toast": "two\nlines\u001b[31m"}"#);
        assert_eq!(reply.toast.as_deref(), Some("two lines [31m"));
    }

    #[test]
    fn a_failure_says_the_last_line_written_to_errors() {
        assert_eq!(
            last_line("warming up\nno such case\n\n").as_deref(),
            Some("no such case")
        );
        assert_eq!(last_line("  \n"), None);
    }

    #[cfg(unix)]
    mod running {
        use super::*;

        async fn run_sh(script: &str, timeout: Duration) -> Outcome {
            let folder = tempfile::tempdir().unwrap();
            let action = action("sh", &["-c", script, "sh", "%f"]);
            let raw = b"Subject: Kite plans\r\n\r\nHi";
            let outcome = run(&action, raw, &facts(), folder.path(), timeout).await;
            let left: Vec<_> = std::fs::read_dir(folder.path()).unwrap().collect();
            assert!(left.is_empty(), "the message's file stays behind");
            outcome
        }

        #[tokio::test]
        async fn the_program_reads_the_file_and_the_headers() {
            let outcome = run_sh(
                r#"grep -q "Kite plans" "$1" && test "$1" = "$PENGUIN_MAIL_FILE" \
                   && echo "$PENGUIN_MAIL_FROM""#,
                TIMEOUT,
            )
            .await;
            assert_eq!(
                outcome,
                Outcome::Done(Reply {
                    toast: Some("Ana <ana@example.com>".into()),
                    ..Reply::default()
                })
            );
        }

        #[tokio::test]
        async fn the_program_gets_the_payload_on_its_input() {
            let outcome = run_sh(
                r#"grep -q '"event":"menu"' && test "$PENGUIN_MAIL_EVENT" = menu && echo read"#,
                TIMEOUT,
            )
            .await;
            assert_eq!(
                outcome,
                Outcome::Done(Reply {
                    toast: Some("read".into()),
                    ..Reply::default()
                })
            );
        }

        #[tokio::test]
        async fn a_failure_carries_its_status_and_last_error_line() {
            let outcome =
                run_sh("echo '{\"archive\": true}'; echo nope >&2; exit 3", TIMEOUT).await;
            assert_eq!(
                outcome,
                Outcome::Failed {
                    code: Some(3),
                    said: Some("nope".into()),
                }
            );
        }

        #[tokio::test]
        async fn a_program_that_runs_too_long_is_stopped() {
            let outcome = run_sh("sleep 30", Duration::from_millis(200)).await;
            assert_eq!(outcome, Outcome::TimedOut);
        }

        #[tokio::test]
        async fn a_program_that_is_not_there_never_starts() {
            let folder = tempfile::tempdir().unwrap();
            let action = action("/nonexistent/penguin-mail-action", &[]);
            let outcome = run(&action, b"", &facts(), folder.path(), TIMEOUT).await;
            assert!(matches!(outcome, Outcome::NotStarted(_)), "{outcome:?}");
        }
    }

    #[test]
    fn a_reply_becomes_changes_with_archiving_last() {
        let reply = read_reply(
            r#"{"version":1,"archive":true,"label":"Filed","flag":"green","mark_read":true}"#,
        );
        assert_eq!(
            changes(&reply),
            vec![
                MailAction::Label {
                    add: vec!["Filed".to_string()],
                    remove: Vec::new(),
                    create: false,
                },
                MailAction::Flag(Some(FlagColor::Green)),
                MailAction::Triage(TriageAction::MarkRead),
                MailAction::Triage(TriageAction::Archive),
            ]
        );
        assert!(changes(&read_reply("Filed")).is_empty());
    }

    #[test]
    fn new_mail_reaches_an_action_that_wants_it_for_that_account() {
        let mut action = action("file-message", &["%f"]);
        assert!(action.in_menus());
        assert!(!action.runs_on_new_mail("me@example.com"));
        action.events = vec![Event::NewMail];
        assert!(!action.in_menus());
        assert!(action.runs_on_new_mail("me@example.com"));
        action.accounts = vec!["Me@Example.com".to_string()];
        assert!(action.runs_on_new_mail("me@example.com"));
        assert!(!action.runs_on_new_mail("other@example.com"));
        action.enabled = false;
        assert!(!action.runs_on_new_mail("me@example.com"));
    }

    #[test]
    fn an_action_saved_before_events_stays_a_menu_action() {
        let saved: MessageAction =
            toml::from_str("name = \"File\"\ncommand = \"file-message\"\n").unwrap();
        assert_eq!(saved.events, vec![Event::Menu]);
        assert!(saved.enabled && saved.accounts.is_empty());
        let written = toml::to_string(&saved).unwrap();
        assert!(!written.contains("enabled"), "{written}");
        let mut automatic = saved.clone();
        automatic.events = vec![Event::Menu, Event::NewMail];
        automatic.accounts = vec!["me@example.com".to_string()];
        automatic.enabled = false;
        let read: MessageAction = toml::from_str(&toml::to_string(&automatic).unwrap()).unwrap();
        assert_eq!(read, automatic);
    }

    #[test]
    fn the_payload_names_the_event_the_file_and_the_message() {
        let mut facts = facts();
        facts.event = Event::NewMail;
        let payload: Value =
            serde_json::from_str(&facts.payload(Path::new("/cache/m.eml"))).unwrap();
        assert_eq!(payload["event"], "new_mail");
        assert_eq!(payload["file"], "/cache/m.eml");
        assert_eq!(payload["account"], "me@example.com");
        assert_eq!(payload["message"]["from"], "Ana <ana@example.com>");
        assert_eq!(payload["message"]["message_id"], "<kite@example.com>");
    }
}
