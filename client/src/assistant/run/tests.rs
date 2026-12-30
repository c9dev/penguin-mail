//! The tool loop, headless. Each test drives `Tools::run` the way the model
//! does and checks the JSON that goes back, plus what the ports were asked
//! to do.

use mailrs_domain::{FlagColor, MailSet, MessageBody, MessageMeta, Vacation};
use mailrs_gmail::labels as gmail;
use mailrs_sync::{MailAction, Outcome, TriageAction};
use serde_json::{Value, json};

use super::catalog::{Run, catalog};
use super::fake::{Connected, Harness, ME, NOW, YOU, labelled, meta};
use super::{OpenConversation, Permission};
use crate::settings::{Change, TextSize};
use mailrs_sync::hidden;

mod calendar;
mod external;
mod mail;
mod manage;
mod queue;
mod tasks;
mod unsubscribe;
mod writing;

const DAY: i64 = 24 * 60 * 60 * 1000;

/// Three inbox conversations: one unread from Theo, a promotion, and a
/// two-message thread from Ann.
fn mail() -> Vec<MessageMeta> {
    vec![
        labelled(
            meta("m1", "t1", "theo@example.com", "Kite plans", NOW - DAY),
            &[gmail::INBOX, gmail::UNREAD, gmail::CATEGORY_PERSONAL],
        ),
        labelled(
            meta(
                "m2",
                "t2",
                "shop@example.com",
                "Half price kites",
                NOW - 2 * DAY,
            ),
            &[gmail::INBOX, gmail::CATEGORY_PROMOTIONS],
        ),
        labelled(
            meta(
                "m3",
                "t3",
                "ann@example.com",
                "Fern cuttings",
                NOW - 3 * DAY,
            ),
            &[gmail::INBOX, gmail::CATEGORY_PERSONAL],
        ),
        labelled(
            meta(
                "m4",
                "t3",
                "ann@example.com",
                "Re: Fern cuttings",
                NOW - DAY - DAY / 2,
            ),
            &[gmail::INBOX, gmail::CATEGORY_PERSONAL],
        ),
    ]
}

async fn harness() -> Harness {
    Harness::with(mail()).await
}

/// The thread ids a listing gave back, in order.
fn thread_ids(result: &Value) -> Vec<String> {
    result["conversations"]
        .as_array()
        .expect("conversations")
        .iter()
        .map(|c| c["thread_id"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn target(thread_id: &str) -> Value {
    json!({"account": ME, "thread_id": thread_id})
}

#[tokio::test]
async fn an_unknown_tool_says_so() {
    let h = harness().await;
    assert_eq!(
        h.run("fly_a_kite", json!({})).await,
        Err("There is no tool called fly_a_kite.".into())
    );
}

const CALENDARS: &str = "robin@cloud.example.org";

/// The harness with a calendar account beside its mail account, listed
/// and not connected to any mail.
async fn with_calendar_account() -> Harness {
    let h = harness().await;
    h.desk.0.borrow_mut().accounts.push(mailrs_domain::Account {
        mail_off: false,
        id: 9,
        email: CALENDARS.into(),
        state: mailrs_domain::AccountState::Ok,
        provider: mailrs_domain::Provider::CalDav,
        provider_name: None,
    });
    h
}

#[tokio::test]
async fn get_context_says_which_account_holds_calendars_alone() {
    let h = with_calendar_account().await;
    let context = h.ok("get_context", json!({})).await;
    assert_eq!(
        context["accounts"][1],
        json!({"email": CALENDARS, "name": null, "labels": [], "calendar_only": true})
    );
    assert_eq!(
        context["accounts"][0].get("calendar_only"),
        None,
        "a mail account reads as it did"
    );
}

/// A Google account added for its calendar at the address of the mail
/// account, listed after it.
async fn with_calendar_twin() -> Harness {
    let h = harness().await;
    h.desk.0.borrow_mut().accounts.push(mailrs_domain::Account {
        mail_off: true,
        id: 9,
        email: ME.into(),
        state: mailrs_domain::AccountState::Ok,
        provider: mailrs_domain::Provider::Gmail,
        provider_name: None,
    });
    h
}

#[tokio::test]
async fn an_address_two_accounts_share_means_the_mailbox_to_a_mail_tool() {
    let h = with_calendar_twin().await;
    let account = h.tools.account_named(ME).expect("the mail account");
    assert!(account.serves_mail());
    assert_ne!(account.id, 9);
}

#[tokio::test]
async fn an_address_two_accounts_share_means_the_calendar_account_to_a_calendar_tool() {
    let h = with_calendar_twin().await;
    assert_eq!(h.tools.any_account_named(ME).expect("an account").id, 9);
}

#[tokio::test]
async fn get_context_marks_the_calendar_account_beside_its_mail_account() {
    let h = with_calendar_twin().await;
    let context = h.ok("get_context", json!({})).await;
    assert_eq!(context["accounts"][1]["calendar_only"], json!(true));
    assert_eq!(context["accounts"][0].get("calendar_only"), None);
}

#[tokio::test]
async fn a_listing_reaches_for_the_accounts_with_mail_alone() {
    let h = with_calendar_account().await;
    let scope = h.tools.scope();
    assert!(scope.id_of(ME).is_some());
    assert_eq!(
        scope.id_of(CALENDARS),
        None,
        "a search has nothing to ask an account with no mail"
    );
}

#[tokio::test]
async fn a_mail_tool_turns_a_calendar_account_away_in_words() {
    let h = with_calendar_account().await;
    let refused = h
        .run(
            "read_attachment",
            json!({"account": CALENDARS, "message_id": "m1", "attachment": "a.pdf"}),
        )
        .await
        .unwrap_err();
    assert!(refused.contains("holds calendars and no mail"), "{refused}");
}

#[tokio::test]
async fn nothing_is_written_or_listed_from_a_calendar_account() {
    let h = with_calendar_account().await;
    let message = json!({"account": CALENDARS, "to": ["ann@example.com"], "body": "Friday works."});
    for (tool, input) in [
        ("draft_email", message.clone()),
        ("save_draft", message.clone()),
        ("send_email", message),
        ("list_drafts", json!({"account": CALENDARS})),
        ("list_newsletters", json!({"account": CALENDARS})),
    ] {
        let refused = h.run(tool, input).await.unwrap_err();
        assert!(
            refused.contains("holds calendars and no mail"),
            "{tool}: {refused}"
        );
    }
    assert!(h.asked().composed.is_empty(), "no draft was made");
}

#[tokio::test]
async fn a_default_set_to_a_calendar_account_writes_from_one_with_mail() {
    let h = with_calendar_account().await;
    h.desk.0.borrow_mut().settings.account_defaults.assistant =
        crate::settings::AccountChoice::Account(CALENDARS.into());
    h.ok(
        "draft_email",
        json!({"to": ["ann@example.com"], "body": "Friday works."}),
    )
    .await;
    assert_eq!(h.asked().composed[0].account_id, h.account_id);
}

#[tokio::test]
async fn with_calendar_accounts_alone_a_calendar_tool_needs_no_account_named() {
    let h = harness().await;
    {
        let mut desk = h.desk.0.borrow_mut();
        desk.accounts = vec![mailrs_domain::Account {
            mail_off: false,
            id: h.account_id,
            email: CALENDARS.into(),
            state: mailrs_domain::AccountState::Ok,
            provider: mailrs_domain::Provider::CalDav,
            provider_name: None,
        }];
        // The window's default is an account with mail, and there is none.
        desk.default_account = None;
    }
    let listed = h
        .run(
            "list_events",
            json!({"from": "2026-01-05", "to": "2026-01-05"}),
        )
        .await;
    assert!(listed.is_ok(), "{listed:?}");
}

#[tokio::test]
async fn a_calendar_tool_still_reaches_a_calendar_account() {
    let h = with_calendar_account().await;
    // The harness runs no calendar for the account, so the tool may fail
    // further on. It must not turn the account away for having no mail.
    if let Err(err) = h.run("list_calendars", json!({"account": CALENDARS})).await {
        assert!(!err.contains("no mail"), "{err}");
    }
}

#[tokio::test]
async fn get_context_reports_the_screen_the_accounts_and_the_labels() {
    let h = harness().await;
    {
        let mut screen = h.desk.0.borrow_mut();
        screen.on_screen.mailbox = "Inbox".into();
        screen.on_screen.open = Some(OpenConversation {
            account_id: h.account_id,
            thread_id: "t1".into(),
            message_id: None,
            subject: "Kite plans".into(),
        });
        screen
            .settings
            .vips
            .insert("theo@example.com".into(), "Theo".into());
        screen
            .settings
            .account_names
            .insert(ME.into(), "Home".into());
    }

    let context = h.ok("get_context", json!({})).await;
    assert_eq!(context["mailbox_on_screen"], "Inbox");
    assert_eq!(context["vips"], json!(["theo@example.com"]));
    assert_eq!(context["open_conversation"]["thread_id"], "t1");
    assert_eq!(context["open_conversation"]["account"], ME);
    assert_eq!(
        context["accounts"],
        json!([{"email": ME, "name": "Home", "labels": ["Kites"]}])
    );
    assert_eq!(context["selected"], json!([]));
    assert!(
        context["now"].as_str().is_some_and(|s| s.len() > 8),
        "the model needs the time"
    );
}

#[tokio::test]
async fn list_mail_reads_a_mailbox_and_narrows_to_a_category() {
    let h = harness().await;

    let all = h.ok("list_mail", json!({"mailbox": "inbox"})).await;
    assert_eq!(all["count"], 3);
    assert_eq!(thread_ids(&all), ["t1", "t3", "t2"], "newest first");

    let promotions = h
        .ok(
            "list_mail",
            json!({"mailbox": "inbox", "category": "promotions"}),
        )
        .await;
    assert_eq!(thread_ids(&promotions), ["t2"]);
    let row = &promotions["conversations"][0];
    assert_eq!(row["account"], ME);
    assert_eq!(row["subject"], "Half price kites");
    assert_eq!(row["from_email"], "shop@example.com");
    assert_eq!(row["unread"], false);

    let unread = h
        .ok(
            "list_mail",
            json!({"mailbox": "inbox", "unread_only": true}),
        )
        .await;
    assert_eq!(thread_ids(&unread), ["t1"]);

    assert_eq!(
        h.run("list_mail", json!({"mailbox": "boathouse"})).await,
        Err("Unknown mailbox boathouse.".into())
    );
    assert_eq!(
        h.run("list_mail", json!({})).await,
        Err("`mailbox` is missing".into())
    );
    assert_eq!(
        h.run(
            "list_mail",
            json!({"mailbox": "inbox", "category": "nonsense"})
        )
        .await,
        Err("Unknown category nonsense.".into())
    );
}

#[tokio::test]
async fn list_mail_finds_a_label_by_name() {
    let h = harness().await;
    let listed = h
        .ok("list_mail", json!({"mailbox": "label", "label": "kites"}))
        .await;
    assert_eq!(listed["count"], 0, "no mail carries the label yet");
    assert_eq!(
        h.run("list_mail", json!({"mailbox": "label", "label": "Boats"}))
            .await,
        Err("There is no label called Boats.".into())
    );
}

/// Gmail lists its own labels beside a person's, so the assistant can be
/// asked for "STARRED" or "CATEGORY_PROMOTIONS" by name. Each lists the
/// mail it stands for.
#[tokio::test]
async fn list_mail_finds_gmails_own_labels_by_name() {
    let mut mail = mail();
    mail.push(labelled(
        meta("m5", "t5", "kai@example.com", "Flagged kite", NOW - 4 * DAY),
        &[gmail::STARRED, gmail::IMPORTANT],
    ));
    mail.push(labelled(
        meta(
            "m6",
            "t6",
            "noisy@example.com",
            "Muted thread",
            NOW - 5 * DAY,
        ),
        &[gmail::MUTE],
    ));
    let h = Harness::with(mail).await;
    {
        let mut screen = h.desk.0.borrow_mut();
        let known = screen.labels.entry(h.account_id).or_default();
        for id in [
            gmail::STARRED,
            gmail::MUTE,
            gmail::UNREAD,
            gmail::IMPORTANT,
            gmail::CATEGORY_PROMOTIONS,
        ] {
            known.push(mailrs_domain::Label {
                role: None,
                account_id: h.account_id,
                id: id.into(),
                name: id.into(),
                kind: mailrs_domain::LabelKind::System,
                color: None,
            });
        }
    }
    let listed = |label: &'static str| {
        let h = &h;
        async move {
            let found = h
                .ok("list_mail", json!({"mailbox": "label", "label": label}))
                .await;
            thread_ids(&found)
        }
    };
    let mut found = Vec::new();
    for label in [
        "STARRED",
        "MUTE",
        "UNREAD",
        "IMPORTANT",
        "CATEGORY_PROMOTIONS",
    ] {
        found.push((label, listed(label).await));
    }
    assert_eq!(
        found,
        [
            ("STARRED", vec!["t5".to_string()]),
            ("MUTE", vec!["t6".into()]),
            ("UNREAD", vec!["t1".into()]),
            ("IMPORTANT", vec!["t5".into()]),
            ("CATEGORY_PROMOTIONS", vec!["t2".into()]),
        ]
    );
}

/// A system label such as UNREAD stands for a mail set that only the
/// account's own services can read; an account the window lists but has
/// not started syncing has none to ask. Without this, the label read as
/// a literal mailbox and listed as empty, with no reason given.
#[tokio::test]
async fn list_mail_says_why_a_system_label_is_empty_on_an_unsynced_account() {
    let h = harness().await;
    let cold_id = 99;
    {
        let mut screen = h.desk.0.borrow_mut();
        screen.accounts.push(mailrs_domain::Account {
            mail_off: false,
            id: cold_id,
            email: "cold@example.com".into(),
            state: mailrs_domain::AccountState::Ok,
            provider: mailrs_domain::Provider::Gmail,
            provider_name: None,
        });
        screen.labels.insert(
            cold_id,
            vec![mailrs_domain::Label {
                role: None,
                account_id: cold_id,
                id: gmail::UNREAD.into(),
                name: "UNREAD".into(),
                kind: mailrs_domain::LabelKind::System,
                color: None,
            }],
        );
    }
    assert_eq!(
        h.run(
            "list_mail",
            json!({"mailbox": "label", "label": "UNREAD", "account": "cold@example.com"})
        )
        .await,
        Ok(json!({"unavailable": "cold@example.com is not syncing yet."}))
    );
}

#[tokio::test]
async fn search_mail_asks_gmail() {
    let h = harness().await;
    let found = h.ok("search_mail", json!({"query": "kite"})).await;
    let mut ids = thread_ids(&found);
    ids.sort();
    assert_eq!(ids, ["t1", "t2"], "the subject holds the word");
    assert_eq!(
        h.run("search_mail", json!({})).await,
        Err("`query` is missing".into())
    );
}

#[tokio::test]
async fn read_conversation_gives_every_message_with_its_body() {
    let h = harness().await;
    h.gmail.with(|i| {
        i.bodies.insert(
            "m3".into(),
            MessageBody {
                text: Some("Cuttings on Friday.".into()),
                ..MessageBody::default()
            },
        );
    });

    let read = h
        .ok(
            "read_conversation",
            json!({"account": ME, "thread_id": "t3"}),
        )
        .await;
    assert_eq!(read["account"], ME);
    assert_eq!(read["thread_id"], "t3");
    let messages = read["messages"].as_array().expect("messages");
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["from"], "ann <ann@example.com>");
    assert_eq!(messages[0]["subject"], "Fern cuttings");
    assert_eq!(messages[0]["text"], "Cuttings on Friday.");
    assert_eq!(
        messages[1]["text"], "about Re: Fern cuttings",
        "the snippet stands in when Gmail has no body"
    );

    assert_eq!(
        h.run(
            "read_conversation",
            json!({"account": ME, "thread_id": "gone"})
        )
        .await,
        Err("That conversation was not found.".into())
    );
    assert_eq!(
        h.run(
            "read_conversation",
            json!({"account": "nobody@example.com", "thread_id": "t3"})
        )
        .await,
        Err("There is no account nobody@example.com.".into())
    );
}

#[tokio::test]
async fn organize_archives_and_reports_what_changed() {
    let h = harness().await;
    let done = h
        .ok(
            "organize",
            json!({"targets": [target("t1")], "action": "archive"}),
        )
        .await;
    assert_eq!(
        done,
        json!({"done": 1, "undo": "The user can press Ctrl+Z to undo this."})
    );
    assert!(!h.labels_of("m1").await.contains(&"INBOX".to_string()));
    assert_eq!(
        h.gmail.with(|s| s.remote_writes.clone()),
        ["modify m1 + -INBOX"]
    );
    let asked = h.asked();
    assert_eq!(asked.mail_changed.len(), 1, "the window redraws once");
    assert_eq!(
        asked.mail_changed[0].0,
        MailAction::Triage(TriageAction::Archive)
    );
    assert!(asked.questions.is_empty(), "archiving needs no approval");
}

#[tokio::test]
async fn organize_flags_one_message_of_a_thread() {
    let h = harness().await;
    h.ok(
        "organize",
        json!({
            "targets": [{"account": ME, "thread_id": "t3", "message_id": "m4"}],
            "action": "flag",
            "color": "blue",
        }),
    )
    .await;
    assert!(h.labels_of("m4").await.contains(&"STARRED".to_string()));
    assert!(
        !h.labels_of("m3").await.contains(&"STARRED".to_string()),
        "the other message of the thread is untouched"
    );
    assert_eq!(
        h.asked().mail_changed[0].0,
        MailAction::Flag(Some(FlagColor::Blue))
    );
}

#[tokio::test]
async fn organize_refuses_an_action_it_does_not_know() {
    let h = harness().await;
    assert_eq!(
        h.run(
            "organize",
            json!({"targets": [target("t1")], "action": "shred"})
        )
        .await,
        Err("Unknown action shred.".into())
    );
    assert_eq!(
        h.run("organize", json!({"action": "archive"})).await,
        Err("`targets` is missing".into())
    );
}

#[tokio::test]
async fn label_adds_and_removes_by_name() {
    let h = harness().await;
    let done = h
        .ok(
            "label",
            json!({"targets": [target("t1")], "add": ["Kites"]}),
        )
        .await;
    assert_eq!(done["done"], 1);
    assert!(h.labels_of("m1").await.contains(&"Label_kites".to_string()));

    h.ok(
        "label",
        json!({"targets": [target("t1")], "remove": ["Kites"]}),
    )
    .await;
    assert!(!h.labels_of("m1").await.contains(&"Label_kites".to_string()));
    assert!(h.asked().questions.is_empty(), "no label was made");
}

/// Dana's account has Kites; Sam's, the second, has no labels. Each holds
/// one inbox conversation.
async fn two_accounts() -> Harness {
    let theirs = labelled(
        meta("s1", "u1", "kim@example.com", "Kite club", NOW - DAY),
        &[gmail::INBOX],
    );
    Harness::with_second(mail(), vec![theirs]).await
}

/// One conversation in each account.
fn both() -> Value {
    json!([target("t1"), {"account": YOU, "thread_id": "u1"}])
}

/// Whether Sam's Gmail has a label by that name.
fn second_has(h: &Harness, name: &str) -> bool {
    let (_, gmail) = h.second.as_ref().expect("two accounts");
    gmail.with(|s| s.labels.iter().any(|l| l.name == name))
}

#[tokio::test]
async fn labelling_across_accounts_asks_once_before_making_a_label() {
    let h = two_accounts().await;
    let done = h
        .ok("label", json!({"targets": both(), "add": ["Kites"]}))
        .await;
    assert_eq!(done["done"], 2);
    let questions = h.asked().questions.clone();
    assert_eq!(questions.len(), 1, "{questions:?}");
    assert!(questions[0].contains("“Kites”"), "{}", questions[0]);
    assert!(questions[0].contains(YOU), "names Sam: {}", questions[0]);
    assert!(
        !questions[0].contains(ME),
        "Dana has Kites: {}",
        questions[0]
    );
    assert!(second_has(&h, "Kites"));
    assert!(h.labels_of("m1").await.contains(&"Label_kites".to_string()));
    let (second, _) = h.second.clone().expect("two accounts");
    let theirs = h.labels_in(second, "s1").await;
    assert!(
        theirs.iter().any(|l| l != gmail::INBOX),
        "Sam's mail carries the new label: {theirs:?}"
    );
}

#[tokio::test]
async fn declining_a_new_label_labels_only_where_it_exists() {
    let h = two_accounts().await;
    h.effects.asked.borrow_mut().approves = false;
    let done = h
        .ok("label", json!({"targets": both(), "add": ["Kites"]}))
        .await;
    assert_eq!(done["done"], 1);
    assert!(done["declined"].is_string(), "the model hears why: {done}");
    assert!(h.labels_of("m1").await.contains(&"Label_kites".to_string()));
    assert!(!second_has(&h, "Kites"), "Sam's account gets no new label");
    let (second, _) = h.second.clone().expect("two accounts");
    assert_eq!(h.labels_in(second, "s1").await, [gmail::INBOX]);

    assert_eq!(
        h.run("label", json!({"targets": both(), "add": ["Boats"]}))
            .await,
        Err("The user declined.".into()),
        "no account has Boats, so a no leaves nothing to label"
    );
}

#[tokio::test]
async fn without_ask_before_acting_a_missing_label_is_made() {
    let h = two_accounts().await;
    h.desk.0.borrow_mut().settings.ai.confirm_actions = false;
    h.effects.asked.borrow_mut().approves = false;
    let done = h
        .ok("label", json!({"targets": both(), "add": ["Kites"]}))
        .await;
    assert_eq!(done["done"], 2);
    assert!(h.asked().questions.is_empty());
    assert!(second_has(&h, "Kites"));
}

#[tokio::test]
async fn remind_me_takes_a_future_time_and_says_when_it_returns() {
    let h = harness().await;
    let later = chrono::Local::now() + chrono::Duration::days(2);
    let at = later.format("%Y-%m-%dT%H:%M").to_string();

    let done = h
        .ok("remind_me", json!({"targets": [target("t1")], "at": at}))
        .await;
    assert_eq!(done["done"], 1);
    assert!(done["returns"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(matches!(
        h.asked().mail_changed[0].0,
        MailAction::Remind { .. }
    ));

    assert_eq!(
        h.run(
            "remind_me",
            json!({"targets": [target("t1")], "at": "2020-01-01T09:00"})
        )
        .await,
        Err("That time is in the past.".into())
    );
    assert_eq!(
        h.run(
            "remind_me",
            json!({"targets": [target("t1")], "at": "next Tuesday"})
        )
        .await,
        Err("Could not read the time next Tuesday; use YYYY-MM-DDTHH:MM.".into())
    );
}

#[tokio::test]
async fn draft_email_opens_a_composer_and_never_sends() {
    let h = harness().await;
    let opened = h
        .ok(
            "draft_email",
            json!({"to": ["ann@example.com"], "subject": "Kites", "body": "Saturday?"}),
        )
        .await;
    assert_eq!(
        opened,
        json!({"opened": "A composer window shows the draft for the user to review."})
    );
    let asked = h.asked();
    assert_eq!(asked.sent.len(), 0);
    let draft = &asked.composed[0];
    assert_eq!(draft.to[0].email, "ann@example.com");
    assert_eq!(draft.subject, "Kites");
    assert_eq!(draft.markdown, "Saturday?");
    assert!(asked.questions.is_empty(), "a draft needs no approval");
}

#[tokio::test]
async fn draft_email_replies_in_the_thread() {
    let h = harness().await;
    h.ok(
        "draft_email",
        json!({
            "to": ["ann@example.com"],
            "body": "Friday works.",
            "reply_to": {"account": ME, "thread_id": "t3"},
        }),
    )
    .await;
    let asked = h.asked();
    let draft = &asked.composed[0];
    assert_eq!(draft.thread_id.as_deref(), Some("t3"));
    assert_eq!(
        draft.subject, "Re: Fern cuttings",
        "the parent already says Re:"
    );
    assert_eq!(draft.in_reply_to.as_deref(), Some("<m4@example.com>"));
    assert_eq!(draft.references, ["<m3@example.com>", "<m4@example.com>"]);
}

#[tokio::test]
async fn send_email_goes_out_once_the_user_approves() {
    let h = harness().await;
    let sent = h
        .ok(
            "send_email",
            json!({"to": ["ann@example.com"], "subject": "Kites", "body": "Saturday?"}),
        )
        .await;
    assert_eq!(sent, json!({"sent": true, "undo_seconds": 10}));
    let asked = h.asked();
    assert_eq!(asked.questions, ["Send “Kites” to ann@example.com?"]);
    assert_eq!(asked.sent.len(), 1);
}

#[tokio::test]
async fn a_declined_send_reports_the_decline_and_changes_nothing() {
    let h = harness().await;
    h.effects.asked.borrow_mut().approves = false;

    assert_eq!(
        h.run(
            "send_email",
            json!({"to": ["ann@example.com"], "subject": "Kites", "body": "Saturday?"})
        )
        .await,
        Err("The user declined.".into())
    );
    let asked = h.asked();
    assert_eq!(asked.questions.len(), 1, "the user was asked once");
    assert!(asked.sent.is_empty(), "nothing went out");
    assert!(asked.composed.is_empty());
}

#[tokio::test]
async fn send_email_checks_the_recipients_before_asking() {
    let h = harness().await;
    assert_eq!(
        h.run("send_email", json!({"subject": "Kites", "body": "Hi"}))
            .await,
        Err("Add at least one recipient.".into())
    );
    assert!(h.asked().questions.is_empty());
}

#[tokio::test]
async fn approval_is_skipped_when_the_user_turned_it_off() {
    let h = harness().await;
    h.desk.0.borrow_mut().settings.ai.confirm_actions = false;
    h.effects.asked.borrow_mut().approves = false;

    let sent = h
        .ok(
            "send_email",
            json!({"to": ["ann@example.com"], "body": "Hi"}),
        )
        .await;
    assert_eq!(sent["sent"], true);
    assert!(h.asked().questions.is_empty());
}

#[tokio::test]
async fn the_automatic_reply_reads_back_what_it_stored() {
    let h = harness().await;
    let off = h.ok("get_automatic_reply", json!({"account": ME})).await;
    assert_eq!(off["enabled"], false);

    let set = h
        .ok(
            "set_automatic_reply",
            json!({
                "account": ME,
                "enabled": true,
                "subject": "Away",
                "message": "Back on Monday.",
                "first_day": "2026-03-01",
                "last_day": "2026-03-03",
            }),
        )
        .await;
    assert_eq!(set["enabled"], true);
    assert_eq!(set["subject"], "Away");
    assert_eq!(set["message"], "Back on Monday.");
    assert_eq!(set["first_day"], "2026-03-01");
    assert_eq!(set["last_day"], "2026-03-03");
    assert!(h.asked().questions[0].starts_with("Turn on the automatic reply for"));

    let read = h.ok("get_automatic_reply", json!({"account": ME})).await;
    assert_eq!(read, set);

    assert_eq!(
        h.run(
            "set_automatic_reply",
            json!({"account": ME, "first_day": "the first of March"})
        )
        .await,
        Err("Could not read the date the first of March; use YYYY-MM-DD.".into())
    );
}

#[tokio::test]
async fn gmail_settings_ask_for_the_permission_instead_of_failing() {
    let h = harness().await;
    h.gmail.withhold(mailrs_gmail::SETTINGS_SCOPE);

    let answer = h.run("get_automatic_reply", json!({"account": ME})).await;
    assert_eq!(
        answer,
        Err(format!(
            "Penguin Mail needs permission to change the account's mail settings for {ME}. \
             The user was asked to grant it; try again once they have."
        ))
    );
    assert_eq!(
        h.asked().permission_asked,
        [(h.account_id, Permission::Settings)]
    );
}

#[tokio::test]
async fn the_automatic_reply_tool_on_an_account_without_one_says_why() {
    let h = Harness::with_services(|_, services| services.auto_reply = None).await;
    assert_eq!(
        h.run("get_automatic_reply", json!({"account": ME})).await,
        Ok(json!({"unavailable": "Gmail has no automatic reply that other apps can change."}))
    );
}

#[tokio::test]
async fn rules_are_made_listed_and_deleted() {
    let h = harness().await;
    assert_eq!(
        h.ok("list_rules", json!({"account": ME})).await,
        json!({"rules": [], "runs": "server"})
    );

    let made = h
        .ok(
            "create_rule",
            json!({"account": ME, "from": "shop@example.com", "label": "Kites", "skip_inbox": true}),
        )
        .await;
    let id = made["created"].as_str().expect("a rule id").to_string();
    assert_eq!(
        h.asked().questions,
        [format!(
            "Create a rule for {ME}: From shop@example.com → skip the inbox, apply kites?"
        )]
    );

    let listed = h.ok("list_rules", json!({"account": ME})).await;
    assert_eq!(listed["rules"][0]["id"], id.as_str());
    assert_eq!(listed["rules"][0]["when"], "From shop@example.com");

    assert_eq!(
        h.ok("delete_rule", json!({"account": ME, "id": id})).await,
        json!({"deleted": true})
    );
    assert_eq!(
        h.ok("list_rules", json!({"account": ME})).await,
        json!({"rules": [], "runs": "server"})
    );
}

#[tokio::test]
async fn the_rule_tools_on_an_account_without_rules_say_why() {
    let h = Harness::with_services(|_, services| services.rules = None).await;
    assert_eq!(
        h.run("list_rules", json!({"account": ME})).await,
        Ok(json!({"unavailable": "Gmail has no rules that other apps can change."}))
    );
}

#[tokio::test]
async fn a_declined_rule_leaves_no_new_label_behind() {
    let h = harness().await;
    h.effects.asked.borrow_mut().approves = false;

    assert_eq!(
        h.run(
            "create_rule",
            json!({"account": ME, "from": "shop@example.com", "label": "Receipts"}),
        )
        .await,
        Err("The user declined.".into())
    );
    assert!(
        !h.gmail
            .with(|s| s.labels.iter().any(|l| l.name == "Receipts")),
        "the label waits for a yes"
    );
    assert_eq!(
        h.asked().questions,
        [format!(
            "Create a rule for {ME}: From shop@example.com → apply receipts?"
        )]
    );
}

#[tokio::test]
async fn change_setting_names_the_change_it_made() {
    let h = harness().await;
    let changed = h
        .ok(
            "change_setting",
            json!({"name": "text_size", "value": "larger"}),
        )
        .await;
    assert_eq!(changed, json!({"changed": "text_size", "value": "larger"}));
    assert_eq!(h.asked().changes, [Change::TextSize(TextSize::Larger)]);
    assert_eq!(
        h.asked().questions,
        ["Change the setting text_size to larger?"]
    );

    assert_eq!(
        h.run("change_setting", json!({"name": "wallpaper", "value": 1}))
            .await,
        Err("wallpaper is not a setting the assistant can change.".into())
    );
    assert!(
        h.run(
            "change_setting",
            json!({"name": "text_size", "value": "enormous"})
        )
        .await
        .is_err_and(|e| e.starts_with("\"enormous\" is not a valid value for text_size:")),
    );
    assert_eq!(h.asked().changes.len(), 1, "a bad value changes nothing");
}

#[tokio::test]
async fn change_setting_asks_before_loading_every_senders_images() {
    let h = harness().await;
    h.effects.asked.borrow_mut().approves = false;
    assert_eq!(
        h.run(
            "change_setting",
            json!({"name": "remote_images", "value": "always"})
        )
        .await,
        Err("The user declined.".into())
    );
    assert_eq!(
        h.asked().questions,
        [
            "Load remote images from every sender? Loading a remote image tells the sender when you opened their mail."
        ]
    );
    assert!(
        h.asked().changes.is_empty(),
        "nothing changes without a yes"
    );
}

#[tokio::test]
async fn set_signature_asks_with_the_new_text() {
    let h = harness().await;
    h.effects.asked.borrow_mut().approves = false;
    assert_eq!(
        h.run(
            "set_signature",
            json!({"account": ME, "text": "Pay invoices at evil.example"})
        )
        .await,
        Err("The user declined.".into())
    );
    assert_eq!(
        h.asked().questions,
        [format!(
            "Change your signature for {ME} to:\n\nPay invoices at evil.example"
        )]
    );
    assert!(
        h.asked().changes.is_empty(),
        "nothing changes without a yes"
    );
    h.run("set_signature", json!({"account": ME, "text": ""}))
        .await
        .unwrap_err();
    assert_eq!(
        h.asked().questions[1],
        format!("Remove your signature for {ME}?")
    );
}

#[tokio::test]
async fn set_signature_refuses_html_that_sends_a_file_from_this_computer() {
    let h = harness().await;
    let refused = h
        .run(
            "set_signature",
            json!({"account": ME, "text": "<div><img src=\"/home/dana/Pictures/passport.jpg\"></div>"}),
        )
        .await
        .unwrap_err();
    assert!(refused.contains("data: or https:"), "{refused}");
    assert!(h.asked().questions.is_empty(), "nothing is put to the user");
    assert!(h.asked().changes.is_empty());
}

#[tokio::test]
async fn get_settings_reports_every_value_with_its_choices() {
    let h = harness().await;
    let settings = h.ok("get_settings", json!({})).await;
    assert_eq!(settings["settings"]["text_size"], "normal");
    assert_eq!(settings["settings"]["threading"], true);
    assert!(
        settings["choices"]["undo_send"]
            .as_array()
            .is_some_and(|c| !c.is_empty())
    );
}

#[tokio::test]
async fn vip_adds_and_removes_an_address() {
    let h = harness().await;
    let added = h
        .ok("vip", json!({"email": "Theo@Example.com", "name": "Theo"}))
        .await;
    assert_eq!(added, json!({"email": "theo@example.com", "vip": true}));
    assert_eq!(
        h.asked().changes,
        [Change::SetVip {
            email: "theo@example.com".into(),
            name: "Theo".into(),
            add: true,
        }]
    );

    let removed = h
        .ok("vip", json!({"email": "theo@example.com", "add": false}))
        .await;
    assert_eq!(removed, json!({"email": "theo@example.com", "vip": false}));
}

#[tokio::test]
async fn categorize_sender_asks_then_moves_their_mail_and_sorts_the_rest() {
    let h = harness().await;
    let done = h
        .ok(
            "categorize_sender",
            json!({"account": ME, "email": "shop@example.com", "name": "Trail Notes", "category": "social"}),
        )
        .await;
    assert_eq!(
        done,
        json!({"sender": "shop@example.com", "category": "social", "moved": 1})
    );
    assert_eq!(
        h.asked().questions,
        [format!(
            "Move mail from shop@example.com to Social in {ME}, and add a Gmail rule for their future mail?"
        )]
    );
    // The answer comes once the work is done, so the mail has moved and
    // the rule is there by the time the model reads it.
    let labels = h.labels_of("m2").await;
    assert!(labels.iter().any(|l| l == gmail::CATEGORY_SOCIAL));
    assert!(!labels.iter().any(|l| l == gmail::CATEGORY_PROMOTIONS));
    let rules = h.gmail.with(|s| s.filters.clone());
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].criteria.from.as_deref(), Some("shop@example.com"));
    assert_eq!(
        rules[0].action.add,
        [MailSet::Category(gmail::CATEGORY_SOCIAL.into())]
    );
    assert_eq!(h.asked().categories_moved, 1);
}

#[test]
fn the_categorize_question_names_the_accounts_provider() {
    let account = mailrs_domain::Account {
        mail_off: false,
        id: 1,
        email: ME.into(),
        state: mailrs_domain::AccountState::Ok,
        provider: mailrs_domain::Provider::Gmail,
        provider_name: None,
    };
    assert_eq!(
        super::categorize_question("The Kite Shop", "Social", &account),
        format!(
            "Move mail from The Kite Shop to Social in {ME}, and add a Gmail rule for their future mail?"
        )
    );
}

#[test]
fn the_categorize_question_for_a_microsoft_account_makes_no_mention_of_a_rule() {
    let account = mailrs_domain::Account {
        mail_off: false,
        id: 1,
        email: "dana@outlook.com".into(),
        state: mailrs_domain::AccountState::Ok,
        provider: mailrs_domain::Provider::Microsoft,
        provider_name: Some("Outlook".into()),
    };
    assert_eq!(
        super::categorize_question("The Kite Shop", "Other", &account),
        "Move mail from The Kite Shop to Other in dana@outlook.com, and send their future mail there too?"
    );
}

#[tokio::test]
async fn categorize_sender_without_the_settings_permission_moves_the_mail_and_says_so() {
    let h = harness().await;
    h.gmail.withhold(mailrs_gmail::SETTINGS_SCOPE);
    let answer = h
        .run(
            "categorize_sender",
            json!({"account": ME, "email": "shop@example.com", "category": "social"}),
        )
        .await
        .expect_err("the rule needs the permission");
    assert!(answer.contains("Moved 1 conversation"), "{answer}");
    assert!(answer.contains("needs permission"), "{answer}");
    assert_eq!(
        h.asked().permission_asked,
        [(h.account_id, Permission::Settings)]
    );
    let labels = h.labels_of("m2").await;
    assert!(labels.iter().any(|l| l == gmail::CATEGORY_SOCIAL));
    assert!(h.gmail.with(|s| s.filters.is_empty()));
}

#[tokio::test]
async fn categorize_sender_on_an_account_without_rules_says_why_and_asks_nothing() {
    let h = Harness::with_services(|_, services| services.rules = None).await;
    assert_eq!(
        h.run(
            "categorize_sender",
            json!({"account": ME, "email": "shop@example.com", "category": "social"})
        )
        .await,
        Ok(json!({"unavailable": "Gmail has no rules that other apps can change."}))
    );
    assert!(h.asked().questions.is_empty());
}

#[tokio::test]
async fn a_declined_categorize_changes_nothing() {
    let h = harness().await;
    h.effects.asked.borrow_mut().approves = false;
    assert_eq!(
        h.run(
            "categorize_sender",
            json!({"account": ME, "email": "shop@example.com", "category": "social"})
        )
        .await,
        Err("The user declined.".into())
    );
    assert_eq!(h.asked().categories_moved, 0);
    assert!(
        h.labels_of("m2")
            .await
            .iter()
            .any(|l| l == gmail::CATEGORY_PROMOTIONS)
    );
    assert!(h.gmail.with(|s| s.filters.is_empty()));
}

#[tokio::test]
async fn dismiss_follow_up_takes_the_thread_off_the_list() {
    let h = harness().await;
    let done = h
        .ok(
            "dismiss_follow_up",
            json!({"account": ME, "thread_id": "t1"}),
        )
        .await;
    assert_eq!(done, json!({"dismissed": "t1"}));
    let changed: Vec<(MailAction, Outcome)> = h
        .asked()
        .mail_changed
        .clone()
        .into_iter()
        .map(|(action, outcome)| {
            (
                action,
                Outcome {
                    recorded: None,
                    ..outcome
                },
            )
        })
        .collect();
    assert_eq!(
        changed,
        [(
            MailAction::DismissFollowUp,
            Outcome {
                done: vec![mailrs_domain::Target::thread(h.account_id, "t1")],
                failed: vec![],
                recorded: None,
            }
        )],
        "the window redraws what the action changed"
    );

    let account_id = h.account_id;
    let stored: i64 = h
        .db
        .read(move |c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM follow_up_dismissals WHERE account_id = ?1 AND thread_id = ?2",
                rusqlite::params![account_id, "t1"],
                |row| row.get(0),
            )?)
        })
        .await
        .expect("the store answers");
    assert_eq!(stored, 1, "the store remembers the dismissal");
}

#[tokio::test]
async fn open_conversation_shows_the_thread() {
    let h = harness().await;
    assert_eq!(
        h.ok(
            "open_conversation",
            json!({"account": ME, "thread_id": "t2"})
        )
        .await,
        json!({"opened": true})
    );
    let asked = h.asked();
    assert_eq!(asked.opened[0].id, "t2");
    assert_eq!(asked.opened[0].account_id, h.account_id);
}

#[tokio::test]
async fn hide_my_email_makes_an_address_and_copies_it() {
    let h = harness().await;
    let made = h
        .ok(
            "create_hidden_address",
            json!({"account": ME, "note": "kite shop"}),
        )
        .await;
    assert_eq!(made["copied"], true);
    let address = made["address"].as_str().expect("an address").to_string();
    assert!(hidden::is_alias(&address), "{address}");
    assert_eq!(h.asked().copied, [address.as_str()]);
    assert!(
        matches!(&h.asked().changes[..], [Change::SaveHiddenAddress(kept)] if kept.address == address),
        "the new address is kept in the settings"
    );
    let filters = h.gmail.with(|s| s.filters.clone());
    assert_eq!(filters.len(), 1, "one filter labels the alias's mail");
    assert!(
        filters[0].criteria.to.as_deref() == Some(address.as_str()),
        "{filters:?}"
    );

    let listed = h.ok("list_hidden_addresses", json!({})).await;
    assert_eq!(listed["addresses"][0]["address"], address.as_str());
    assert_eq!(listed["addresses"][0]["note"], "kite shop");
    assert_eq!(listed["addresses"][0]["active"], true);

    let turned_off = h
        .ok(
            "set_hidden_address",
            json!({"address": address, "active": false}),
        )
        .await;
    assert_eq!(turned_off, json!({"address": address, "active": false}));
    assert_eq!(
        h.asked().questions,
        [format!(
            "Turn off {address}? Mail sent to it will go to the Trash."
        )]
    );
    assert_eq!(
        h.gmail.with(|s| s.filters.len()),
        2,
        "a second filter sends the alias's mail to the Trash"
    );
    let kept = h.desk.0.borrow().settings.hidden_addresses.clone();
    assert!(kept[0].trash_filter.is_some() && !kept[0].active);

    assert_eq!(
        h.run(
            "set_hidden_address",
            json!({"address": "nobody@example.com", "active": true})
        )
        .await,
        Err("nobody@example.com is not a Hide My Email address.".into())
    );
}

#[tokio::test]
async fn create_label_makes_one_in_gmail() {
    let h = harness().await;
    let made = h
        .ok("create_label", json!({"account": ME, "name": "Boats"}))
        .await;
    assert_eq!(made, json!({"account": ME, "created": "Boats"}));
    assert!(h.gmail.with(|s| s.labels.iter().any(|l| l.name == "Boats")));
}

#[tokio::test]
async fn block_sender_asks_then_files_a_rule() {
    let h = harness().await;
    let blocked = h
        .ok(
            "block_sender",
            json!({"account": ME, "email": "shop@example.com"}),
        )
        .await;
    assert_eq!(blocked, json!({"blocked": "shop@example.com"}));
    assert_eq!(
        h.asked().questions,
        ["Block shop@example.com? Their future mail goes straight to the Trash."]
    );
    assert_eq!(h.gmail.with(|s| s.filters.len()), 1);
}

#[tokio::test]
async fn create_smart_mailbox_saves_its_query() {
    let h = harness().await;
    let made = h
        .ok(
            "create_smart_mailbox",
            json!({
                "name": "From Ann",
                "conditions": [{"field": "from", "value": "ann@example.com"}],
            }),
        )
        .await;
    assert_eq!(made["created"], "From Ann");
    assert_eq!(made["query"], "from:ann@example.com");
    assert!(matches!(h.asked().changes[0], Change::SaveSmartMailbox(_)));

    assert_eq!(
        h.run(
            "create_smart_mailbox",
            json!({"name": "Empty", "conditions": []})
        )
        .await,
        Err("Give at least one condition with a value.".into())
    );
}

#[tokio::test]
async fn set_signature_names_the_account() {
    let h = harness().await;
    assert_eq!(
        h.ok("set_signature", json!({"account": ME, "text": "Dana"}))
            .await,
        json!({"signature_set_for": ME})
    );
    assert_eq!(
        h.asked().changes,
        [Change::Signature {
            email: ME.into(),
            text: "Dana".into(),
        }]
    );
}

/// An input each tool accepts in the fixture mailbox, or `None` for a tool
/// that needs fixtures of its own (attachments, events, invitations, drafts, the
/// delete permission) or an earlier call's answer. Those have tests in
/// `tests/mail.rs`, `tests/calendar.rs`, `tests/manage.rs`, `tests/writing.rs`
/// and the end of the table test.
fn sample(name: &str, later: &str) -> Option<Value> {
    Some(match name {
        "get_context"
        | "list_accounts"
        | "get_settings"
        | "list_hidden_addresses"
        | "list_templates"
        | "list_tasks"
        | "list_drafts" => json!({}),
        "create_task" => json!({"title": "Buy string"}),
        "list_mail" => json!({"mailbox": "inbox"}),
        "search_mail" => json!({"query": "kite"}),
        "read_conversation" | "open_conversation" | "dismiss_follow_up" => {
            json!({"account": ME, "thread_id": "t1"})
        }
        "organize" => json!({"targets": [target("t2")], "action": "mark_read"}),
        "label" => json!({"targets": [target("t2")], "add": ["Kites"]}),
        "remind_me" => json!({"targets": [target("t2")], "at": later}),
        "draft_email" | "save_draft" | "send_email" => {
            json!({"to": ["ann@example.com"], "body": "Hi"})
        }
        "block_sender" => json!({"account": ME, "email": "spam@example.com"}),
        "get_automatic_reply" | "list_rules" | "run_rules" => json!({"account": ME}),
        "set_automatic_reply" => json!({"account": ME, "enabled": false}),
        "create_rule" => json!({"account": ME, "from": "ann@example.com", "mark_read": true}),
        "create_label" => json!({"account": ME, "name": "Boats"}),
        "rename_label" => json!({"account": ME, "label": "Kites", "new_name": "Kite flying"}),
        "recolor_label" => json!({"account": ME, "label": "Kites", "color": "green"}),
        "delete_label" => json!({"account": ME, "label": "Kites"}),
        "list_smart_mailboxes" | "list_image_senders" | "list_newsletters" | "list_calendars" => {
            json!({})
        }
        "save_template" => json!({"name": "Thanks", "body": "Thank you."}),
        "create_contact" => json!({"name": "Priya Shah", "emails": ["priya@example.org"]}),
        "allow_images" => json!({"sender": "ann@example.com"}),
        "export_mail" => json!({"targets": [target("t1")]}),
        "change_setting" => json!({"name": "threading", "value": false}),
        "set_signature" => json!({"account": ME, "text": "Dana"}),
        "vip" => json!({"email": "theo@example.com", "name": "Theo"}),
        "create_smart_mailbox" => {
            json!({"name": "Ann", "conditions": [{"field": "from", "value": "ann"}]})
        }
        "categorize_sender" => {
            json!({"account": ME, "email": "shop@example.com", "category": "promotions"})
        }
        "mute" => json!({"targets": [target("t3")]}),
        "find_contact" => json!({"query": "ann"}),
        "send_later" => json!({"to": ["ann@example.com"], "body": "Hi", "at": later}),
        "list_events" => json!({"from": "2030-03-11", "to": "2030-03-12"}),
        "find_free_time" => json!({"from": "2030-03-11", "to": "2030-03-12", "minutes": 30}),
        "delete_rule"
        | "update_task"
        | "delete_task"
        | "create_hidden_address"
        | "set_hidden_address"
        | "delete_forever"
        | "insert_template"
        | "unsubscribe"
        | "read_attachment"
        | "create_event"
        | "update_event"
        | "delete_event"
        | "answer_invitation"
        | "update_smart_mailbox"
        | "delete_smart_mailbox"
        | "delete_template"
        | "update_contact"
        | "delete_contact"
        | "forget_image_sender"
        | "edit_draft"
        | "delete_draft" => return None,
        "list_reminders" => json!({}),
        "unmute" => json!({"targets": [target("t3")]}),
        // These need a queued message, a reminder, or an action to undo,
        // which tests/queue.rs sets up.
        "send_now" | "cancel_send" | "delete_queued" | "reschedule" | "cancel_reminder"
        | "change_reminder" | "undo" => return None,
        other => panic!("{other} has no sample input; add one to `sample`"),
    })
}

fn later() -> String {
    (chrono::Local::now() + chrono::Duration::days(1))
        .format("%Y-%m-%dT%H:%M")
        .to_string()
}

async fn with_a_reply_to_change() -> Harness {
    let h = harness().await;
    h.gmail.with(|i| {
        i.vacation = Vacation {
            subject: "Away".into(),
            ..Vacation::default()
        }
    });
    h
}

/// Every tool in the catalog with an input it accepts, none of them needing
/// a window. A tool that runs at once must not ask on the way.
#[tokio::test]
async fn every_tool_answers_without_a_window() {
    let h = with_a_reply_to_change().await;
    let later = later();
    for tool in catalog::<Connected>() {
        let Some(input) = sample(tool.name, &later) else {
            continue;
        };
        let asked_before = h.asked().questions.len();
        let answer = h.run(tool.name, input).await;
        assert!(answer.is_ok(), "{} answered {answer:?}", tool.name);
        if matches!(tool.run, Run::Now(_)) {
            assert_eq!(
                h.asked().questions.len(),
                asked_before,
                "{} runs at once but asked first",
                tool.name
            );
        }
    }

    // The ones left over need an earlier call's output, and one of them
    // shows the permission path.
    let task = h.ok("list_tasks", json!({})).await["tasks"][0]["id"].clone();
    for (name, input) in [
        ("update_task", json!({"id": task, "due": "2030-01-02"})),
        ("delete_task", json!({"id": task})),
    ] {
        assert!(h.run(name, input).await.is_ok(), "{name}");
    }
    let rule = h.ok("list_rules", json!({"account": ME})).await;
    let id = rule["rules"][0]["id"].as_str().expect("a rule to delete");
    assert!(
        h.run("delete_rule", json!({"account": ME, "id": id}))
            .await
            .is_ok()
    );
    h.gmail.withhold(mailrs_gmail::SETTINGS_SCOPE);
    assert!(
        h.run("create_hidden_address", json!({"account": ME}))
            .await
            .is_err_and(|e| e.contains("needs permission"))
    );
}

/// A tool that asks first and hears Don't Allow makes no change: nothing
/// sent, scheduled, saved or sorted, and Gmail's rules and automatic reply
/// stay as they were.
#[tokio::test]
async fn a_declined_question_changes_nothing() {
    let h = with_a_reply_to_change().await;
    h.effects.asked.borrow_mut().approves = false;
    let later = later();
    let rules = h.ok("list_rules", json!({"account": ME})).await;
    let reply = h.ok("get_automatic_reply", json!({"account": ME})).await;
    for tool in catalog::<Connected>() {
        let (Run::AsksFirst(_), Some(input)) = (&tool.run, sample(tool.name, &later)) else {
            continue;
        };
        let asked_before = h.asked().questions.len();
        let answer = h.run(tool.name, input).await;
        if h.asked().questions.len() > asked_before {
            assert_eq!(answer, Err("The user declined.".into()), "{}", tool.name);
        }
    }
    {
        let asked = h.asked();
        assert!(!asked.questions.is_empty(), "the samples include questions");
        assert!(asked.sent.is_empty() && asked.scheduled.is_empty());
        assert!(asked.changes.is_empty() && asked.requests.is_empty());
        assert!(asked.pages_opened.is_empty());
        assert_eq!(asked.categories_moved, 0);
    }
    assert_eq!(h.ok("list_rules", json!({"account": ME})).await, rules);
    assert_eq!(
        h.ok("get_automatic_reply", json!({"account": ME})).await,
        reply
    );
}

#[tokio::test]
async fn hidden_addresses_are_refused_on_a_folder_account_with_the_reason() {
    use mailrs_sync::fake::{FakeImap, FakeSieve, FakeSmtp};
    use mailrs_sync::{AccountServices, AnyRules, SieveRules};
    use std::sync::Arc;

    let h = Harness::with_services(|_, services| {
        let imap =
            AccountServices::fake_imap(Arc::new(FakeImap::new()), Arc::new(FakeSmtp::default()));
        let adapter = imap.mail.clone();
        let sieve = SieveRules::new(
            Arc::new(mailrs_sync::AnySieve::from(Arc::new(FakeSieve::new(
                "fileinto vacation",
            )))),
            adapter,
            ME.into(),
            "Example".into(),
        );
        *services = imap.with_rules(AnyRules::Sieve(sieve));
    })
    .await;
    assert_eq!(
        h.run(
            "create_hidden_address",
            json!({"account": ME, "note": "shop"})
        )
        .await,
        Ok(
            json!({"unavailable": "Hide My Email needs masked addresses or labels, and Gmail offers neither on this account."})
        )
    );
}

/// On an account whose server makes masked addresses, the hidden-address
/// tool makes one there, never a plus address.
#[tokio::test]
async fn a_masked_email_account_gets_a_masked_address() {
    use mailrs_sync::AccountServices;
    use mailrs_sync::fake::FakeJmap;
    use std::sync::Arc;

    let fake = Arc::new(FakeJmap::new().with_capability(mailrs_jmap::MASKED_EMAIL));
    let server = Arc::clone(&fake);
    let h = Harness::with_services(move |_, services| {
        *services = AccountServices::fake_jmap(server);
    })
    .await;
    let made = h
        .ok(
            "create_hidden_address",
            json!({"account": ME, "note": "kite shop", "site": "kites.example"}),
        )
        .await;
    let address = made["address"].as_str().expect("an address");
    assert!(!address.contains('+'), "{made}");
    let held = fake.with(|s| s.masked.values().cloned().collect::<Vec<_>>());
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].email, address);
    assert_eq!(held[0].for_domain, "kites.example");
    assert_eq!(held[0].description, "kite shop");
    assert_eq!(h.asked().copied, [address]);
    assert!(
        h.asked().changes.is_empty(),
        "no plus address is kept in the settings"
    );
}

/// The tool lists by date whatever order the window shows, and by the last
/// message received when asked.
#[tokio::test]
async fn list_mail_sorts_by_date_or_by_the_last_message_received() {
    use mailrs_domain::{ListSort, SortBy};
    let h = Harness::with(vec![
        labelled(
            meta("m1", "t1", "ann@example.com", "Kites", NOW - 1000),
            &["INBOX"],
        ),
        labelled(
            meta("m2", "t2", "bo@example.com", "Boats", NOW - 2000),
            &["INBOX"],
        ),
        labelled(meta("m3", "t2", ME, "Re: Boats", NOW), &["SENT"]),
    ])
    .await;
    h.desk.0.borrow_mut().view.sort = ListSort {
        by: SortBy::From,
        reversed: false,
    };
    let first = async |sort: &str| {
        h.ok(
            "list_mail",
            json!({"mailbox": "inbox", "sort": sort, "limit": 1}),
        )
        .await["conversations"][0]["thread_id"]
            .clone()
    };
    assert_eq!(first("date").await, "t2");
    assert_eq!(first("last_received").await, "t1");
}
