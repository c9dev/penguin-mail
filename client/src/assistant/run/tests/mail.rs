//! The mail tools that came after the first set, and finding a contact.

use std::sync::Arc;

use chrono::{Duration, Local};
use mailrs_domain::{Attachment, Label, LabelKind, MessageBody};
use mailrs_gmail::labels as gmail;
use mailrs_store::{address_book, messages, templates};
use mailrs_sync::fake::{FakeImap, raw_message};
use mailrs_sync::{AccountServices, MailAction, MailCapabilities, TriageAction};
use serde_json::json;

use super::super::Permission;
use super::super::fake::{Harness, ME, NOW, YOU, labelled, meta};
use super::super::mail::{Kind, kind_of, pdf_text};
use super::{harness, mail, target};

#[tokio::test]
async fn an_assistant_reply_uses_the_recipient_suffix_and_excludes_our_addresses() {
    use crate::compose::{SendAsAddress, Suffixes};
    use mailrs_domain::Address;
    for delivered in [false, true] {
        let alias = "dana+shop@second.example";
        let mut original = meta(
            "suffix-message",
            "suffix-thread",
            "ann@example.com",
            "Order",
            NOW,
        );
        original.to = vec![Address {
            name: None,
            email: if delivered { "list@example.net" } else { alias }.into(),
        }];
        let h = Harness::with(vec![original]).await;
        if delivered {
            let account = h.account_id;
            h.db.write(move |c| {
                mailrs_store::bodies::put_body(
                    c,
                    account,
                    "suffix-message",
                    &MessageBody {
                        provenance: mailrs_domain::Provenance {
                            delivered_to: Some(vec![alias.into()]),
                            reply_to: Some(vec![]),
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    NOW,
                )
            })
            .await
            .unwrap();
        }
        h.desk.0.borrow_mut().settings.send_as.insert(
            ME.into(),
            vec![SendAsAddress {
                email: "dana@second.example".into(),
                name: Some("Dana".into()),
                suffixes: Suffixes {
                    plus: true,
                    dot: false,
                },
                ..Default::default()
            }],
        );
        h.ok(
            "draft_email",
            json!({
                "account": ME, "to": ["ann@example.com", alias], "body": "Thanks",
                "reply_to": {"account": ME, "thread_id": "suffix-thread"}
            }),
        )
        .await;
        let asked = h.asked();
        let draft = asked.composed.last().unwrap();
        assert_eq!(draft.from.email, alias);
        assert_eq!(draft.to.len(), 1);
        assert_eq!(draft.to[0].email, "ann@example.com");
    }
}

fn later() -> String {
    (Local::now() + Duration::days(1))
        .format("%Y-%m-%dT%H:%M")
        .to_string()
}

#[tokio::test]
async fn mute_takes_a_thread_out_of_the_inbox_and_back() {
    let h = harness().await;
    let done = h.ok("mute", json!({"targets": [target("t1")]})).await;
    assert_eq!(done["done"], 1);
    let labels = h.labels_of("m1").await;
    assert!(labels.contains(&gmail::MUTE.to_string()));
    assert!(!labels.contains(&gmail::INBOX.to_string()));
    assert_eq!(
        h.asked().mail_changed[0].0,
        MailAction::Mute { muted: true }
    );

    h.ok("mute", json!({"targets": [target("t1")], "mute": false}))
        .await;
    assert!(!h.labels_of("m1").await.contains(&gmail::MUTE.to_string()));
}

/// A message filed under the person's own label, unread and flagged, one
/// trashed and one sent under a category. The read tool names the label
/// and the standard places instead of the Gmail ids that hold them.
#[tokio::test]
async fn reading_mail_names_its_labels_and_marks_not_gmail_ids() {
    let mut mail = mail();
    mail.push(labelled(
        meta("m5", "t5", "kai@example.com", "Flagged kite", NOW),
        &[gmail::INBOX, gmail::UNREAD, gmail::STARRED, "Label_kites"],
    ));
    mail.push(labelled(
        meta("m6", "t6", "kai@example.com", "Old kite plans", NOW),
        &[gmail::TRASH],
    ));
    mail.push(labelled(
        meta("m7", "t7", ME, "Kite invite", NOW),
        &[gmail::SENT, gmail::CATEGORY_SOCIAL],
    ));
    let h = Harness::with(mail).await;

    let read = h
        .ok(
            "read_conversation",
            json!({"account": ME, "thread_id": "t5"}),
        )
        .await;
    assert_eq!(read["messages"][0]["labels"], json!(["Kites"]));
    assert_eq!(read["messages"][0]["unread"], json!(true));
    assert_eq!(read["messages"][0]["flagged"], json!(true));
    assert_eq!(read["messages"][0]["muted"], json!(false));
    assert_eq!(read["messages"][0]["in"], json!(["Inbox"]));
    assert_eq!(read["messages"][0]["category"], json!(null));

    let trashed = h
        .ok(
            "read_conversation",
            json!({"account": ME, "thread_id": "t6"}),
        )
        .await;
    assert_eq!(trashed["messages"][0]["in"], json!(["Trash"]));

    let sent = h
        .ok(
            "read_conversation",
            json!({"account": ME, "thread_id": "t7"}),
        )
        .await;
    assert_eq!(sent["messages"][0]["in"], json!(["Sent"]));
    assert_eq!(sent["messages"][0]["category"], json!("Social"));
}

/// A contact form asks for replies at the visitor's address. The model picks
/// who a reply goes to, so it has to see that.
#[tokio::test]
async fn reading_mail_says_where_its_sender_wants_replies() {
    let h = harness().await;
    let read = json!({"account": ME, "thread_id": "t1"});
    let plain = h.ok("read_conversation", read.clone()).await;
    assert!(plain["messages"][0].get("answer_to").is_none(), "{plain}");

    let mut body = mailrs_domain::MessageBody {
        text: Some("A question from the contact form".into()),
        ..Default::default()
    };
    body.provenance.delivered_to = Some(Vec::new());
    body.provenance.reply_to = Some(vec![mailrs_domain::Address {
        name: Some("Vera".into()),
        email: "vera@example.net".into(),
    }]);
    h.db.write(move |c| mailrs_store::bodies::put_body(c, 1, "m1", &body, NOW))
        .await
        .unwrap();
    let asked = h.ok("read_conversation", read).await;
    assert_eq!(
        asked["messages"][0]["answer_to"],
        json!(["Vera <vera@example.net>"])
    );
}

#[tokio::test]
async fn delete_forever_asks_then_erases() {
    let h = harness().await;
    let done = h
        .ok("delete_forever", json!({"targets": [target("t2")]}))
        .await;
    assert_eq!(done["deleted"], 1);
    assert_eq!(
        h.asked().questions,
        ["Delete 1 conversation forever? Gmail cannot bring it back.\n“Half price kites”"]
    );
    assert!(
        h.gmail
            .with(|s| s.remote_writes.iter().any(|w| w == "delete m2"))
    );
    assert_eq!(h.asked().relisted, 1, "the list drops the erased rows");
}

#[test]
fn the_delete_forever_question_names_the_accounts_provider() {
    assert_eq!(
        super::super::mail::erase_question(1, &["Fastmail"]),
        "Delete 1 conversation forever? Fastmail cannot bring it back."
    );
    assert_eq!(
        super::super::mail::erase_question(3, &["Fastmail"]),
        "Delete 3 conversations forever? Fastmail cannot bring them back."
    );
}

/// A call whose targets span more than one provider says so instead of
/// naming just one of them.
#[test]
fn the_delete_forever_question_covers_every_provider_it_spans() {
    assert_eq!(
        super::super::mail::erase_question(2, &["Gmail", "Fastmail"]),
        "Delete 2 conversations forever? Each account's server cannot bring them back."
    );
}

#[tokio::test]
async fn delete_forever_asks_for_the_permission_it_lacks() {
    let h = harness().await;
    h.gmail.withhold(mailrs_gmail::DELETE_SCOPE);
    let answer = h
        .run("delete_forever", json!({"targets": [target("t2")]}))
        .await;
    assert_eq!(
        answer,
        Err(format!(
            "Penguin Mail needs permission to delete mail for good for {ME}. \
             The user was asked to grant it; try again once they have."
        ))
    );
    assert_eq!(
        h.asked().permission_asked,
        [(h.account_id, Permission::Delete)]
    );

    h.effects.asked.borrow_mut().approves = false;
    h.gmail.grant(mailrs_gmail::DELETE_SCOPE);
    assert_eq!(
        h.run("delete_forever", json!({"targets": [target("t2")]}))
            .await,
        Err("The user declined.".into())
    );
    assert!(
        !h.gmail
            .with(|s| s.remote_writes.iter().any(|w| w.starts_with("delete")))
    );
}

#[tokio::test]
async fn delete_forever_on_a_server_that_cannot_says_why_and_asks_nothing() {
    let h = Harness::with_services(|gmail, services| {
        let caps = MailCapabilities {
            delete_forever: false,
            ..services.capabilities()
        };
        *services = AccountServices::fake_with_capabilities(Arc::clone(gmail), caps);
    })
    .await;
    let answer = h
        .run("delete_forever", json!({"targets": [target("t1")]}))
        .await;
    assert_eq!(
        answer,
        Ok(json!({
            "unavailable": "Gmail cannot delete mail for good. Delete moves it to the Trash."
        }))
    );
    assert!(h.asked().questions.is_empty());
}

/// A call that spans an account that erases and one that cannot erases
/// what it can and names what it left, so the model does not report the
/// rest as deleted.
#[tokio::test]
async fn delete_forever_names_the_threads_it_left_on_an_account_that_cannot_erase() {
    let theirs = labelled(
        meta("s1", "u1", "kim@example.com", "Kite club", NOW),
        &[gmail::INBOX],
    );
    let h = Harness::with_second_services(super::mail(), vec![theirs], |gmail, services| {
        let caps = MailCapabilities {
            delete_forever: false,
            ..services.capabilities()
        };
        *services = AccountServices::fake_with_capabilities(Arc::clone(gmail), caps);
    })
    .await;
    let done = h
        .ok(
            "delete_forever",
            json!({"targets": [target("t2"), {"account": YOU, "thread_id": "u1"}]}),
        )
        .await;
    assert_eq!(done["deleted"], 1);
    assert_eq!(
        done["left"],
        json!([{
            "account": YOU,
            "thread_id": "u1",
            "unavailable": "Gmail cannot delete mail for good. Delete moves it to the Trash."
        }])
    );
}

/// One account whose server files mail in folders, as IMAP does.
async fn folder_account() -> Harness {
    Harness::with_services(|gmail, services| {
        let caps = MailCapabilities {
            labels: false,
            renames: true,
            ..services.capabilities()
        };
        *services = AccountServices::fake_with_capabilities(Arc::clone(gmail), caps);
    })
    .await
}

#[tokio::test]
async fn labelling_on_a_folder_account_moves_the_mail_into_the_folder() {
    let h = folder_account().await;
    // The store holds no thread t1, so the move fails; the action it
    // tried is what counts.
    let _ = h
        .run(
            "label",
            json!({"targets": [target("t1")], "add": ["kites"]}),
        )
        .await;
    assert_eq!(
        h.asked().mail_changed[0].0,
        MailAction::Triage(TriageAction::MoveTo("Label_kites".into()))
    );
}

#[tokio::test]
async fn a_label_change_a_folder_account_cannot_make_says_why() {
    let h = folder_account().await;
    for input in [
        json!({"targets": [target("t1")], "add": ["Kites", "Boats"]}),
        json!({"targets": [target("t1")], "remove": ["Kites"]}),
        json!({"targets": [target("t1")], "add": ["Boats"]}),
    ] {
        let answer = h.run("label", input.clone()).await;
        assert!(
            answer.as_ref().is_ok_and(|a| a["unavailable"].is_string()),
            "{input}: {answer:?}"
        );
    }
    assert!(h.asked().mail_changed.is_empty());
    assert!(h.asked().questions.is_empty());
}

/// A remove-only change stays refused, since it would otherwise move the
/// whole thread rather than take mail out of one folder; the refusal
/// names organize's archive as the way to do that instead.
#[tokio::test]
async fn a_remove_only_change_on_a_folder_account_points_to_organize() {
    let h = folder_account().await;
    let answer = h
        .run(
            "label",
            json!({"targets": [target("t1")], "remove": ["Kites"]}),
        )
        .await
        .unwrap();
    assert_eq!(
        answer["unavailable"],
        "dana@example.com files mail in folders, one folder per message. To take mail out of \
         a folder, archive it with organize; to move it, name one folder in `add` and none in \
         `remove`."
    );
}

/// A folder account holding one conversation: Ann's message in Work and
/// her follow-up filed alone in Travel, with Later an empty folder. The
/// desk knows the three folders as labels. Gives the harness, the thread,
/// and the stored ids of the Work and Travel messages.
async fn work_and_travel() -> (Harness, String, String, String) {
    let day = 24 * 60 * 60 * 1000;
    let now = mailrs_sync::now_millis();
    let imap = Arc::new(FakeImap::new());
    for folder in ["Work", "Travel", "Later"] {
        imap.add_mailbox(folder, None);
    }
    imap.deliver_flagged(
        "Work",
        &raw_message("w", "Kites", now - 2 * day, None),
        &[],
        now - 2 * day,
    );
    imap.deliver_flagged(
        "Travel",
        &raw_message("t", "Re: Kites", now - day, Some("w")),
        &[],
        now - day,
    );
    let h = Harness::on_imap(imap).await;
    let sync = h.sync();
    for folder in ["Work", "Travel"] {
        sync.follow_mailbox(folder).await.expect("the folder syncs");
    }
    let folder = |name: &str| Label {
        role: None,
        account_id: h.account_id,
        id: name.into(),
        name: name.into(),
        kind: LabelKind::User,
        color: None,
    };
    h.desk.0.borrow_mut().labels.insert(
        h.account_id,
        vec![folder("Work"), folder("Travel"), folder("Later")],
    );
    let account_id = h.account_id;
    let stored =
        h.db.read(move |c| {
            let mut stmt = c.prepare("SELECT thread_id, id FROM messages WHERE account_id = ?1")?;
            let rows = stmt
                .query_map([account_id], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<Vec<(String, String)>>>()?;
            Ok(rows)
        })
        .await
        .expect("the store reads");
    let id_in = |folder: &str| {
        stored
            .iter()
            .find(|(_, id)| id.starts_with(&format!("{folder}/")))
            .cloned()
            .unwrap_or_else(|| panic!("a message in {folder}: {stored:?}"))
    };
    let ((thread, work), (other, travel)) = (id_in("Work"), id_in("Travel"));
    assert_eq!(thread, other, "the follow-up threads with Ann's message");
    (h, thread, work, travel)
}

/// The mailboxes the store holds message `id` in.
async fn places(h: &Harness, id: &str) -> Vec<String> {
    let (account_id, id) = (h.account_id, id.to_string());
    h.db.read(move |c| messages::by_ids(c, account_id, &[id]))
        .await
        .expect("the store reads")
        .pop()
        .expect("stored")
        .held
        .mailboxes
}

/// The model archives what it listed from Work, as the window does when
/// the person archives from Work: the follow-up in Travel stays there.
#[tokio::test]
async fn organizing_mail_listed_from_a_folder_moves_only_what_sits_there() {
    let (h, thread, work, travel) = work_and_travel().await;

    h.ok(
        "organize",
        json!({
            "targets": [target(&thread)],
            "action": "archive",
            "from": {"mailbox": "label", "label": "Work"}
        }),
    )
    .await;

    assert_eq!(places(&h, &work).await, ["Archive"]);
    assert_eq!(places(&h, &travel).await, ["Travel"]);
}

/// Mail found with no one folder behind it keeps the role rule, and the
/// whole conversation goes.
#[tokio::test]
async fn organizing_mail_from_nowhere_in_particular_moves_the_whole_thread() {
    let (h, thread, work, travel) = work_and_travel().await;

    h.ok(
        "organize",
        json!({"targets": [target(&thread)], "action": "archive"}),
    )
    .await;

    assert_eq!(places(&h, &work).await, ["Archive"]);
    assert_eq!(places(&h, &travel).await, ["Archive"]);
}

#[tokio::test]
async fn moving_mail_listed_from_a_folder_leaves_the_threads_other_folders_alone() {
    let (h, thread, work, travel) = work_and_travel().await;

    h.ok(
        "label",
        json!({
            "targets": [target(&thread)],
            "add": ["Later"],
            "from": {"mailbox": "label", "label": "Work"}
        }),
    )
    .await;

    assert_eq!(places(&h, &work).await, ["Later"]);
    assert_eq!(places(&h, &travel).await, ["Travel"]);
}

#[tokio::test]
async fn a_folder_the_account_lacks_is_named_back() {
    let (h, thread, _, _) = work_and_travel().await;
    let answer = h
        .run(
            "organize",
            json!({
                "targets": [target(&thread)],
                "action": "archive",
                "from": {"mailbox": "label", "label": "Boats"}
            }),
        )
        .await;
    assert_eq!(answer, Err("There is no label called Boats.".into()));
}

#[tokio::test]
async fn send_later_schedules_a_new_message_once_the_user_agrees() {
    let h = harness().await;
    let at = later();
    let done = h
        .ok(
            "send_later",
            json!({"to": ["ann@example.com"], "subject": "Kites", "body": "Saturday?", "at": at}),
        )
        .await;
    assert_eq!(done["scheduled"], at);
    {
        let asked = h.asked();
        assert!(
            asked.questions[0].starts_with("Send “Kites” to ann@example.com tomorrow at"),
            "{}",
            asked.questions[0]
        );
        let (draft, when) = &asked.scheduled[0];
        assert_eq!(draft.subject, "Kites");
        assert_eq!(draft.draft_id, None, "a new message gets signed on the way");
        assert!(*when > Local::now().timestamp_millis());
        assert!(asked.sent.is_empty(), "nothing goes out now");
    }

    assert_eq!(
        h.run(
            "send_later",
            json!({"to": ["ann@example.com"], "body": "Hi", "at": "2020-01-01T09:00"})
        )
        .await,
        Err("That time is in the past.".into())
    );
}

#[tokio::test]
async fn send_later_takes_a_saved_draft_as_it_stands() {
    let draft = labelled(meta("d1", "t7", ME, "Fern swap", NOW), &[gmail::DRAFT]);
    let h = Harness::with(vec![draft]).await;
    h.gmail.with(|i| {
        i.bodies.insert(
            "d1".into(),
            MessageBody {
                text: Some("Swap on Sunday?".into()),
                ..MessageBody::default()
            },
        );
        i.drafts.insert("r-1".into(), b"Swap on Sunday?".to_vec());
        i.draft_messages.insert("r-1".into(), "d1".into());
    });

    h.ok(
        "send_later",
        json!({"draft": {"account": ME, "thread_id": "t7"}, "at": later()}),
    )
    .await;
    let asked = h.asked();
    let (draft, _) = &asked.scheduled[0];
    assert_eq!(draft.draft_id.as_deref(), Some("r-1"));
    assert_eq!(draft.subject, "Fern swap");
    assert_eq!(draft.markdown.trim(), "Swap on Sunday?");
    assert_eq!(draft.to[0].email, ME);
}

#[tokio::test]
async fn send_later_keeps_a_saved_drafts_blind_copy_and_files() {
    let draft = labelled(meta("d1", "t7", ME, "Fern swap", NOW), &[gmail::DRAFT]);
    let h = Harness::with(vec![draft]).await;
    let mut written = crate::compose::Draft::new(
        1,
        mailrs_domain::Address {
            name: None,
            email: ME.into(),
        },
    );
    written.to = vec![mailrs_domain::Address {
        name: None,
        email: "ann@example.com".into(),
    }];
    written.bcc = vec![mailrs_domain::Address {
        name: None,
        email: "bo@example.com".into(),
    }];
    written.subject = "Fern swap".into();
    written.markdown = "Swap on Sunday?".into();
    written.in_reply_to = Some("<parent@example.com>".into());
    written.attachments = vec![crate::compose::OutgoingAttachment {
        filename: "ferns.txt".into(),
        mime_type: "text/plain".into(),
        data: b"Three ferns.".to_vec().into(),
        content_id: None,
    }];
    let raw = crate::compose::build_mime(&written, 0, "<d1@example.com>").expect("a draft");
    h.gmail.with(|i| {
        i.raws.insert("d1".into(), raw.clone());
        i.drafts.insert("r-1".into(), raw);
        i.draft_messages.insert("r-1".into(), "d1".into());
    });

    h.ok(
        "send_later",
        json!({"draft": {"account": ME, "thread_id": "t7"}, "at": later()}),
    )
    .await;
    let asked = h.asked();
    let (draft, _) = &asked.scheduled[0];
    assert_eq!(draft.bcc, written.bcc);
    assert_eq!(draft.in_reply_to, written.in_reply_to);
    assert_eq!(draft.attachments, written.attachments);
    let question = &asked.questions[0];
    assert!(
        question.contains("Blind copy to bo@example.com"),
        "{question}"
    );
    assert!(question.contains("Attached: ferns.txt"), "{question}");
}

#[tokio::test]
async fn the_question_before_send_later_names_every_recipient() {
    let h = harness().await;
    h.ok(
        "send_later",
        json!({"to": ["ann@example.com"], "cc": ["cy@example.com"], "bcc": ["di@example.com"],
               "subject": "Kites", "body": "Hi", "at": later()}),
    )
    .await;
    let question = &h.asked().questions[0];
    assert!(
        question.ends_with("Copy to cy@example.com\nBlind copy to di@example.com"),
        "{question}"
    );
}

#[tokio::test]
async fn send_later_leaves_an_encrypted_draft_to_the_composer() {
    let draft = labelled(meta("d1", "t7", ME, "Fern swap", NOW), &[gmail::DRAFT]);
    let h = Harness::with(vec![draft]).await;
    h.gmail.with(|i| {
        i.raws.insert(
            "d1".into(),
            b"Subject: Fern swap\r\nContent-Type: multipart/encrypted; \
              protocol=\"application/pgp-encrypted\"; boundary=\"b\"\r\n\r\n--b--\r\n"
                .to_vec(),
        );
        i.drafts.insert("r-1".into(), b"ciphertext".to_vec());
        i.draft_messages.insert("r-1".into(), "d1".into());
    });

    let refused = h
        .run(
            "send_later",
            json!({"draft": {"account": ME, "thread_id": "t7"}, "at": later()}),
        )
        .await
        .expect_err("the assistant cannot read it");

    assert!(refused.contains("encrypted"), "{refused}");
    assert!(h.asked().scheduled.is_empty());
}

#[tokio::test]
async fn a_template_fills_its_placeholders_in_a_composer() {
    let h = harness().await;
    h.db.write(|c| {
        templates::add(
            c,
            &templates::Template {
                id: 0,
                name: "Thanks".into(),
                subject: "Thanks, {{first_name}}".into(),
                markdown: "Hi {{first_name}},\n\nThank you for **{{subject}}**.".into(),
            },
        )
        .map(|_| ())
    })
    .await
    .expect("the template goes in");

    let listed = h.ok("list_templates", json!({})).await;
    assert_eq!(listed["templates"][0]["name"], "Thanks");

    let opened = h
        .ok(
            "insert_template",
            json!({"template": "thanks", "to": ["Ann Lee <ann@example.com>"]}),
        )
        .await;
    assert_eq!(opened["subject"], "Thanks, Ann");
    assert_eq!(opened["body"], "Hi Ann,\n\nThank you for **Thanks, Ann**.");
    assert_eq!(h.asked().composed[0].subject, "Thanks, Ann");
    assert!(
        h.asked().questions.is_empty(),
        "a composer needs no approval"
    );

    assert_eq!(
        h.run("insert_template", json!({"template": "Sorry"})).await,
        Err("There is no template called Sorry.".into())
    );
}

/// The message `m1`, carrying `files`, each with bytes in the in-memory Gmail.
async fn with_files(files: &[(&str, &str, &[u8])]) -> Harness {
    let h = Harness::with(mail()).await;
    h.gmail.with(|i| {
        let attachments = files
            .iter()
            .enumerate()
            .map(|(n, (name, mime, bytes))| {
                i.attachments
                    .insert(("m1".into(), format!("a{n}")), bytes.to_vec());
                Attachment {
                    part_id: n.to_string(),
                    filename: name.to_string(),
                    mime_type: mime.to_string(),
                    size: bytes.len() as i64,
                    attachment_id: Some(format!("a{n}")),
                    content_id: None,
                }
            })
            .collect();
        i.bodies.insert(
            "m1".into(),
            MessageBody {
                attachments,
                ..MessageBody::default()
            },
        );
    });
    h
}

#[tokio::test]
async fn an_attachment_reads_as_text_where_it_can() {
    let h = with_files(&[
        ("notes.txt", "text/plain", b"Bring the red kite."),
        (
            "invoice.html",
            "application/octet-stream",
            b"<html><body><p>Total: <b>12 EUR</b></p></body></html>",
        ),
        ("photo.jpg", "image/jpeg", &[0xff, 0xd8, 0xff]),
    ])
    .await;
    let read =
        |attachment: &str| json!({"account": ME, "message_id": "m1", "attachment": attachment});

    let notes = h.ok("read_attachment", read("NOTES.txt")).await;
    assert_eq!(notes["text"], "Bring the red kite.");
    assert_eq!(notes["type"], "text/plain");

    let invoice = h.ok("read_attachment", read("2")).await;
    let text = invoice["text"].as_str().expect("the page as text");
    assert!(text.contains("Total: 12 EUR"), "{text}");
    assert!(!text.contains('<'), "{text}");

    assert!(
        h.run("read_attachment", read("photo.jpg"))
            .await
            .unwrap_err()
            .contains("disabled")
    );
    h.desk.0.borrow_mut().settings.ai.image_attachments = true;
    assert!(matches!(
        h.tools.run("read_attachment", read("photo.jpg")).await,
        mailrs_ai::ToolOutcome::File(_)
    ));

    assert_eq!(
        h.run("read_attachment", read("map.pdf")).await,
        Err("That message has no attachment called map.pdf. It has: notes.txt, invoice.html, photo.jpg.".into())
    );
}

#[test]
fn a_file_is_known_by_its_type_or_its_name() {
    assert_eq!(kind_of("text/plain", "a"), Kind::Text);
    assert_eq!(kind_of("application/octet-stream", "data.CSV"), Kind::Text);
    assert_eq!(kind_of("text/html", "page"), Kind::Html);
    assert_eq!(kind_of("application/pdf", "scan"), Kind::Pdf);
    assert_eq!(kind_of("application/octet-stream", "Scan.PDF"), Kind::Pdf);
    assert_eq!(kind_of("image/png", "logo.png"), Kind::Other);
    assert_eq!(kind_of("application/zip", "kites"), Kind::Other);
}

/// A one-page PDF saying "Kite invoice". The cross-reference table is left
/// out, which poppler rebuilds for itself.
const PDF: &str = "%PDF-1.4
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj
2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 100]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>endobj
4 0 obj<</Length 42>>stream
BT /F1 18 Tf 20 40 Td (Kite invoice) Tj ET
endstream
endobj
5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj
trailer<</Root 1 0 R>>
%%EOF
";

#[tokio::test]
async fn a_pdf_reads_through_pdftotext_when_there_is_one() {
    match pdf_text(PDF.as_bytes().to_vec()).await {
        Ok(Some(text)) => assert!(text.contains("Kite invoice"), "{text}"),
        // A computer without poppler says so rather than failing.
        Ok(None) => {}
        Err(err) => panic!("pdftotext failed: {err}"),
    }
}

/// `yes` stands in for a `pdftotext` that never stops writing.
#[cfg(unix)]
#[tokio::test]
async fn the_text_of_a_pdf_is_cut_where_the_limit_says() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("pdftotext");
    std::fs::write(&program, "#!/bin/sh\nexec yes text\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let text = super::super::mail::run_pdftotext(&program, Vec::new(), 10_000)
        .await
        .unwrap()
        .expect("yes runs");
    assert_eq!(text.len(), 10_000);
}

#[tokio::test]
async fn find_contact_looks_in_the_address_book_then_in_mail() {
    let h = harness().await;
    let account_id = h.account_id;
    h.db.write(move |c| {
        address_book::save(
            c,
            &[address_book::Contact {
                account_id,
                resource: "people/c1".into(),
                name: Some("Theo Lang".into()),
                emails: vec!["theo@example.com".into()],
                organization: Some("Fernwood Kites".into()),
                phone: Some("+351 912 345 678".into()),
                ..address_book::Contact::default()
            }],
        )
    })
    .await
    .expect("the contact goes in");

    let found = h.ok("find_contact", json!({"query": "fernwood"})).await;
    assert_eq!(found["contacts"][0]["name"], "Theo Lang");
    assert_eq!(found["contacts"][0]["phone"], "+351 912 345 678");
    assert_eq!(found["contacts"][0]["account"], ME);

    let ann = h.ok("find_contact", json!({"query": "ann"})).await;
    assert_eq!(ann["contacts"], json!([]));
    assert_eq!(
        ann["from_mail"][0]["email"], "ann@example.com",
        "someone who only wrote in is found in mail"
    );
}

#[tokio::test]
async fn a_large_attachment_can_be_read_to_its_end() {
    let text = format!("{}THE END", "ž".repeat(9000));
    let h = with_files(&[("notes.txt", "text/plain", text.as_bytes())]).await;
    let mut input = json!({"account": ME, "message_id": "m1", "attachment": "notes.txt"});
    let first = h.ok("read_attachment", input.clone()).await;
    input["offset"] = first["next_offset"].clone();
    let rest = h.ok("read_attachment", input).await;
    assert_eq!(
        format!(
            "{}{}",
            first["text"].as_str().unwrap(),
            rest["text"].as_str().unwrap()
        ),
        text
    );
    assert!(rest["next_offset"].is_null());
}

#[tokio::test]
async fn conversation_pages_and_message_selection_stay_inside_the_thread() {
    let messages = (0..25)
        .map(|i| meta(&format!("m{i}"), "long", ME, "Pages", NOW + i))
        .collect();
    let h = Harness::with(messages).await;
    let first = h
        .ok(
            "read_conversation",
            json!({"account": ME, "thread_id": "long", "headers_only": true}),
        )
        .await;
    assert_eq!(first["messages"].as_array().unwrap().len(), 20);
    assert_eq!(first["next_message_offset"], 20);
    assert_eq!(first["messages"][0]["text"], "");
    assert!(first["messages"][0].get("body_available").is_none());
    let rest = h
        .ok(
            "read_conversation",
            json!({"account": ME, "thread_id": "long", "message_offset": 20}),
        )
        .await;
    assert_eq!(rest["messages"].as_array().unwrap().len(), 5);
    assert!(rest["next_message_offset"].is_null());
    let one = h
        .ok(
            "read_conversation",
            json!({"account": ME, "thread_id": "long", "message_id": "m24"}),
        )
        .await;
    assert_eq!(one["messages"].as_array().unwrap().len(), 1);
    assert_eq!(one["messages"][0]["message_id"], "m24");
    assert!(
        h.run(
            "read_conversation",
            json!({"account": ME, "thread_id": "long", "message_id": "other"})
        )
        .await
        .is_err()
    );
}

#[test]
fn a_pdf_tool_runs_without_a_runtime_on_the_calling_thread() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let h = runtime.block_on(with_files(&[(
        "invoice.pdf",
        "application/pdf",
        PDF.as_bytes(),
    )]));
    let result = futures::executor::block_on(h.run(
        "read_attachment",
        json!({
            "account": ME, "message_id": "m1", "attachment": "invoice.pdf"
        }),
    ));
    match result {
        Ok(result) => assert!(result["text"].as_str().unwrap().contains("Kite invoice")),
        Err(note) => assert!(note.contains("pdftotext"), "{note}"),
    }
}

#[tokio::test]
async fn oversized_attachment_metadata_is_refused_before_download() {
    let h = with_files(&[("notes.txt", "text/plain", b"small fixture")]).await;
    let body = h.gmail.with(|i| {
        let mut body = i.bodies["m1"].clone();
        body.attachments[0].size = 26 * 1024 * 1024;
        i.attachments.clear();
        body
    });
    h.db.write(move |c| mailrs_store::bodies::put_body(c, 1, "m1", &body, NOW))
        .await
        .unwrap();
    let error = h
        .run(
            "read_attachment",
            json!({
                "account": ME, "message_id": "m1", "attachment": "notes.txt"
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(error, "This attachment is larger than 25 MB.");
}

#[tokio::test]
async fn original_pdf_limits_apply_before_both_readers_download() {
    let h = with_files(&[("scan.pdf", "application/pdf", PDF.as_bytes())]).await;
    h.desk.0.borrow_mut().settings.ai.file_attachments = true;
    let body = h.gmail.with(|i| {
        let mut body = i.bodies["m1"].clone();
        body.attachments[0].size = 6 * 1024 * 1024;
        i.attachments.clear();
        body
    });
    h.db.write(move |c| mailrs_store::bodies::put_body(c, 1, "m1", &body, NOW))
        .await
        .unwrap();
    let input =
        json!({"account": ME, "message_id": "m1", "attachment": "scan.pdf", "original": true});
    let error = h.run("read_attachment", input.clone()).await.unwrap_err();
    assert_eq!(
        error,
        "Original files sent to AI must be no larger than 5 MB."
    );
    let reader =
        crate::assistant::reading::Reader::lazy(vec![meta("m1", "t1", ME, "Scan", NOW)], h.sync())
            .with_files(false, true);
    assert_eq!(
        mailrs_ai::ToolHost::call(&reader, "read_thread_attachment".into(), input).await,
        mailrs_ai::ToolOutcome::Err(error)
    );
}

/// Stop answers an open question with a no, and a no to new labels still
/// labels the mail that needs none. After Stop nothing may change.
#[tokio::test]
async fn stop_on_the_question_about_new_labels_labels_nothing() {
    let theirs = labelled(
        meta("s1", "u1", "kim@example.com", "Kite club", NOW),
        &[gmail::INBOX],
    );
    let mut h = Harness::with_second(super::mail(), vec![theirs]).await;
    let (reply, _answer) = async_channel::bounded(1);
    h.tools = h.tools.with_caller(reply);
    h.effects.asked.borrow_mut().approves = false;
    let both = json!({
        "targets": [target("t2"), {"account": YOU, "thread_id": "u1"}],
        "add": ["Kites"]
    });
    let (open, gate) = async_channel::bounded(1);
    h.effects.asked.borrow_mut().gate = Some(gate);
    let press = async {
        while h.asked().questions.is_empty() {
            tokio::task::yield_now().await;
        }
        h.effects.asked.borrow_mut().stopped = true;
        open.send(()).await.unwrap();
    };
    let (stopped, ()) = futures::join!(h.run("label", both.clone()), press);
    assert_eq!(stopped, Err("The call was given up.".into()));
    assert!(h.asked().mail_changed.is_empty());

    h.effects.asked.borrow_mut().stopped = false;
    h.effects.asked.borrow_mut().gate = None;
    h.ok("label", both).await;
    assert_eq!(h.asked().mail_changed.len(), 1, "a plain no labels the rest");
}
