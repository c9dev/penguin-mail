use mailrs_domain::mailbox::keyword::{DRAFT, FLAGGED, SEEN};
use mailrs_domain::{ChangeEvent, MailboxKind, Role, category};

use mailrs_store::messages;

use super::{Outlook, outlook};
use crate::fake::FakeMail;
use crate::{MailBackend, now_millis};

fn fresh() -> FakeMail {
    FakeMail {
        at: now_millis(),
        ..FakeMail::default()
    }
}

#[tokio::test]
async fn folders_come_with_their_roles_and_tags_come_as_tags() {
    let h = outlook().await;
    h.fake.add_category("Red", "preset0");
    let trips = h.fake.add_folder("Trips", None);
    let listed = h.sync.services().mail.mailboxes().await.unwrap();
    let inbox = listed.iter().find(|m| m.role == Some(Role::Inbox)).unwrap();
    assert_eq!(inbox.kind, MailboxKind::System);
    let trips = listed.iter().find(|m| m.id == trips).unwrap();
    assert_eq!(
        (trips.kind, trips.name.as_str()),
        (MailboxKind::Folder, "Trips")
    );
    let red = listed.iter().find(|m| m.id == "category:Red").unwrap();
    assert_eq!(red.kind, MailboxKind::Tag);
    assert!(red.color.is_some());
}

#[tokio::test]
async fn new_mail_arrives_with_its_marks_and_is_announced() {
    let h = outlook().await;
    h.fake.add_category("Red", "preset0");
    h.bootstrap_all().await;
    let inbox = h.fake.folder_id("inbox");
    let id = h.fake.deliver(&inbox, fresh());
    h.fake.mark(&id, None, Some(true));
    h.fake.tag(&id, &["Red"]);
    h.fake.classify(&id, true);
    h.look().await;
    let held = h.held(&id).await;
    assert!(
        held.mailboxes.contains(&inbox) && held.mailboxes.contains(&"category:Red".to_string())
    );
    assert_eq!(held.keywords, [FLAGGED]);
    assert_eq!(held.categories, [category::OTHER]);
    assert!(h.drain().iter().any(|e| matches!(e, ChangeEvent::NewMail { message_ids, .. } if message_ids == std::slice::from_ref(&id))));
}

#[tokio::test]
async fn a_move_between_synced_folders_keeps_the_stored_message() {
    let h = outlook().await;
    let (inbox, archive) = (h.fake.folder_id("inbox"), h.fake.folder_id("archive"));
    let id = h.fake.deliver(&inbox, fresh());
    h.fake.tag(&id, &["Red"]);
    h.bootstrap_all().await;
    assert!(h.stored(&id).await);
    h.fake.move_message(&id, &archive);
    h.look().await;
    assert!(h.stored(&id).await, "the same id, never deleted");
    let held = h.held(&id).await;
    assert!(
        held.mailboxes.contains(&archive) && !held.mailboxes.contains(&inbox),
        "{held:?}"
    );
    assert!(
        held.mailboxes.contains(&"category:Red".to_string()),
        "the tag stays"
    );
    assert!(
        !h.drain()
            .iter()
            .any(|e| matches!(e, ChangeEvent::NewMail { .. })),
        "a move is not new mail"
    );
}

#[tokio::test]
async fn a_move_to_an_unsynced_folder_keeps_the_message() {
    let h = outlook().await;
    let inbox = h.fake.folder_id("inbox");
    let trips = h.fake.add_folder("Trips", None);
    let id = h.fake.deliver(&inbox, fresh());
    h.bootstrap_all().await;
    h.fake.move_message(&id, &trips);
    h.look().await;
    assert!(h.stored(&id).await);
    assert_eq!(h.held(&id).await.mailboxes, [trips]);
}

#[tokio::test]
async fn mail_erased_elsewhere_leaves_the_store() {
    let h = outlook().await;
    let id = h.fake.deliver(&h.fake.folder_id("inbox"), fresh());
    h.bootstrap_all().await;
    h.fake.delete(&id);
    h.look().await;
    assert!(!h.stored(&id).await);
}

/// While the window is open, a look between slow polls reads the Inbox
/// alone; Check for Mail reads every synced folder at once, so mail
/// erased elsewhere from the Archive leaves the list then, not five
/// minutes later.
#[tokio::test]
async fn check_for_mail_reads_every_folder_before_the_slow_poll_is_due() {
    let h = outlook().await;
    h.sync.services().mail.set_window_open(true);
    let id = h.fake.deliver(&h.fake.folder_id("archive"), fresh());
    h.bootstrap_all().await;
    h.look().await;
    h.fake.delete(&id);
    h.look().await;
    assert!(h.stored(&id).await, "the Archive waits for the slow poll");

    h.sync.services().mail.check_now();
    h.look().await;

    assert!(!h.stored(&id).await);
}

#[tokio::test]
async fn marks_changed_elsewhere_come_back_whole() {
    let h = outlook().await;
    h.fake.add_category("Red", "preset0");
    let id = h.fake.deliver(&h.fake.folder_id("inbox"), fresh());
    h.fake.tag(&id, &["Red"]);
    h.fake.mark(&id, None, Some(true));
    h.bootstrap_all().await;
    h.fake.tag(&id, &[]);
    h.fake.mark(&id, Some(true), Some(false));
    h.look().await;
    let held = h.held(&id).await;
    assert_eq!(held.keywords, [SEEN]);
    assert!(!held.mailboxes.contains(&"category:Red".to_string()));
}

#[tokio::test]
async fn a_refused_delta_link_lists_the_mail_again_under_the_same_ids() {
    let h = outlook().await;
    h.fake.add_category("Red", "preset0");
    let id = h.fake.deliver(&h.fake.folder_id("inbox"), fresh());
    h.fake.tag(&id, &["Red"]);
    h.bootstrap_all().await;
    h.fake.expire_links();
    h.look().await;
    assert!(h.stored(&id).await, "listed again under the id it had");
    assert!(
        h.held(&id)
            .await
            .mailboxes
            .contains(&"category:Red".to_string()),
        "the tag stays"
    );
    // The feed has its place back: the next look answers from new links.
    h.fake.mark(&id, Some(true), None);
    h.look().await;
    assert_eq!(
        h.held(&id).await.keywords,
        [mailrs_domain::mailbox::keyword::SEEN]
    );
}

/// An Inbox past the most ids a listing returns leaves the hourly check
/// nothing to compare, rather than fetching every message past the cut
/// again each hour.
#[tokio::test]
async fn an_inbox_too_large_to_list_is_not_compared() {
    let h = outlook().await;
    let inbox = h.fake.folder_id("inbox");
    let old = h.fake.deliver(
        &inbox,
        FakeMail {
            at: now_millis() - 86_400_000,
            ..FakeMail::default()
        },
    );
    h.bootstrap_all().await;
    assert!(h.stored(&old).await);
    for i in 0..20_000 {
        h.fake.deliver(
            &inbox,
            FakeMail {
                at: now_millis() - i,
                ..FakeMail::default()
            },
        );
    }
    let before = h.fake.with(|s| s.meta_fetches.len());
    h.sync.reconcile_inbox().await.unwrap();
    assert_eq!(
        h.fake.with(|s| s.meta_fetches.len()),
        before,
        "nothing fetched again"
    );
}

/// A cut window listing would read as mail gone to a relist that sweeps
/// what it lacks.
#[tokio::test]
async fn a_window_too_large_to_list_is_refused_rather_than_cut() {
    use crate::MailBackend;
    let h = outlook().await;
    let inbox = h.fake.folder_id("inbox");
    for i in 0..20_001 {
        h.fake.deliver(
            &inbox,
            FakeMail {
                at: now_millis() - i,
                ..FakeMail::default()
            },
        );
    }
    h.sync.services().mail.mailboxes().await.unwrap();
    let listed = h.sync.services().mail.window_ids(30, None).await;
    assert!(
        matches!(listed, Err(crate::BackendError::Unsupported)),
        "{:?}",
        listed.map(|l| l.len())
    );
    let mut cursor = None;
    let mut ids = std::collections::BTreeSet::new();
    loop {
        let page = h
            .sync
            .services()
            .mail
            .mailbox_page(&inbox, cursor.as_deref(), 1000)
            .await
            .unwrap();
        for hit in page.refs {
            assert!(ids.insert(hit.id), "a page repeated a message");
        }
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(
        ids.len(),
        20_001,
        "explicit mailbox pages have no window cap"
    );
}

#[tokio::test]
async fn mailbox_pages_keep_old_trash_and_refuse_expired_cursors() {
    let h = outlook().await;
    let trash = h.fake.folder_id("deleteditems");
    let inbox = h.fake.folder_id("inbox");
    for _ in 0..3 {
        h.fake.deliver(
            &trash,
            FakeMail {
                at: 1,
                ..FakeMail::default()
            },
        );
    }
    h.fake.deliver(&inbox, fresh());
    let mail = &h.sync.services().mail;
    let first = mail.mailbox_page(&trash, None, 2).await.unwrap();
    assert_eq!(first.refs.len(), 2);
    let second = mail
        .mailbox_page(&trash, first.next.as_deref(), 2)
        .await
        .unwrap();
    assert_eq!(second.refs.len(), 1);
    assert!(second.next.is_none());
    for (folder, cursor) in [(&inbox, first.next.as_deref()), (&trash, Some("expired"))] {
        assert!(matches!(
            mail.mailbox_page(folder, cursor, 2).await,
            Err(crate::BackendError::StateLost)
        ));
    }
    h.fake.refuse(
        crate::fake::Area::Mail,
        mailrs_graph::GraphError::SyncStateLost,
    );
    assert!(matches!(
        mail.mailbox_page(&trash, first.next.as_deref(), 2).await,
        Err(crate::BackendError::StateLost)
    ));
}

#[tokio::test]
async fn a_long_backlog_carries_on_at_the_next_look() {
    let h = outlook().await;
    h.bootstrap_all().await;
    let inbox = h.fake.folder_id("inbox");
    let ids: Vec<String> = (0..1100)
        .map(|i| {
            h.fake.deliver(
                &inbox,
                FakeMail {
                    at: now_millis() - i,
                    ..FakeMail::default()
                },
            )
        })
        .collect();
    h.look().await;
    let first = futures::future::join_all(ids.iter().map(|id| h.stored(id)))
        .await
        .iter()
        .filter(|s| **s)
        .count();
    assert_eq!(first, 1000, "one look reads twenty pages of fifty");
    h.look().await;
    let all = futures::future::join_all(ids.iter().map(|id| h.stored(id)))
        .await
        .iter()
        .all(|s| *s);
    assert!(all);
}

#[tokio::test]
async fn metadata_reads_graphs_fields_into_the_store_shape() {
    let h = outlook().await;
    let inbox = h.fake.folder_id("inbox");
    let id = h.fake.deliver(
        &inbox,
        FakeMail {
            subject: "Lunch",
            conversation: Some("conv-7"),
            ..fresh()
        },
    );
    h.fake.with(|s| {
        s.messages
            .get_mut(&id)
            .unwrap()
            .message
            .internet_message_headers = Some(vec![mailrs_graph::Header {
            name: "List-Unsubscribe".into(),
            value: "<https://news.example/u>".into(),
        }]);
    });
    let found = h
        .sync
        .services()
        .mail
        .fetch(vec![crate::Want::message(&id)])
        .await
        .unwrap();
    let meta = &found.metas[0];
    assert_eq!(meta.thread_id, "conv-7");
    assert_eq!(meta.subject, "Lunch");
    assert!(
        meta.rfc822_msgid
            .as_deref()
            .is_some_and(|m| !m.starts_with('<'))
    );
    assert!(meta.size > 0);
    assert_eq!(meta.roles, [Role::Inbox]);
    assert_eq!(
        meta.list_unsubscribe.as_deref(),
        Some("<https://news.example/u>")
    );
}

#[tokio::test]
async fn a_preview_with_line_breaks_is_stored_as_one_line() {
    // Graph's bodyPreview keeps the body's line breaks and blank lines;
    // the list row clamps a preview to two lines only within one
    // paragraph, so a preview with breaks filled the row.
    let h = outlook().await;
    let id = h.fake.deliver(
        &h.fake.folder_id("inbox"),
        FakeMail {
            subject: "Apps",
            ..fresh()
        },
    );
    h.fake.with(|s| {
        s.messages.get_mut(&id).unwrap().message.body_preview =
            Some("Microsoft account\r\nNew app(s) have access\r\n\r\n  Manage your apps".into());
    });
    let found = h
        .sync
        .services()
        .mail
        .fetch(vec![crate::Want::message(&id)])
        .await
        .unwrap();
    assert_eq!(
        found.metas[0].snippet,
        "Microsoft account New app(s) have access Manage your apps"
    );
}

#[tokio::test]
async fn a_large_message_reads_by_its_structure_with_part_paths() {
    let h = outlook().await;
    let id = h.fake.deliver(
        &h.fake.folder_id("inbox"),
        FakeMail {
            files: vec![("plan.pdf", "application/pdf", b"%PDF-1.7".to_vec())],
            ..fresh()
        },
    );
    let mail = &h.sync.services().mail;
    let parts = mail.fetch_structure(&id).await.unwrap();
    assert_eq!(parts.root.children[0].path, "1");
    assert!(
        parts.root.children[0].data.is_some(),
        "the text comes along"
    );
    let file = &parts.root.children[1];
    assert_eq!(
        (file.path.as_str(), file.filename.as_deref()),
        ("2", Some("plan.pdf"))
    );
    assert!(file.data.is_none(), "a file waits until it is opened");
    assert_eq!(mail.fetch_part(&id, "2").await.unwrap(), b"%PDF-1.7");
}

#[tokio::test]
async fn a_large_message_keeps_the_address_its_sender_asked_replies_to_go_to() {
    let h = outlook().await;
    let id = h.fake.deliver(
        &h.fake.folder_id("inbox"),
        FakeMail {
            reply_to: Some("customer@example.org"),
            ..fresh()
        },
    );
    let parts = h.sync.services().mail.fetch_structure(&id).await.unwrap();
    let reply_to = mailrs_mime::body(&parts).provenance.reply_to.unwrap();
    assert_eq!(reply_to.len(), 1);
    assert_eq!(reply_to[0].email, "customer@example.org");
}

/// A body read by its structure, as the prefetch and the code reader ask
/// for it, still says which checks the message passed and how to leave
/// its list.
#[tokio::test]
async fn a_message_read_by_its_structure_keeps_what_its_headers_say() {
    let h = outlook().await;
    let id = h.fake.deliver(
        &h.fake.folder_id("inbox"),
        FakeMail {
            reply_to: Some("customer@example.org"),
            ..fresh()
        },
    );
    let header = |name: &str, value: &str| mailrs_graph::Header {
        name: name.into(),
        value: value.into(),
    };
    h.fake.with(|s| {
        s.messages
            .get_mut(&id)
            .unwrap()
            .message
            .internet_message_headers = Some(vec![
            header(
                "Authentication-Results",
                "spf=pass (sender IP is 192.0.2.1)\r\n smtp.mailfrom=example.com; dkim=pass\r\n (signature was verified) header.d=example.com;dmarc=pass",
            ),
            header("List-Unsubscribe", "<https://news.example/u>"),
            header("List-Unsubscribe-Post", "List-Unsubscribe=One-Click"),
            header("Reply-To", "=?utf-8?q?Someone?= <written@example.org>"),
        ]);
    });
    let parts = h.sync.services().mail.fetch_structure(&id).await.unwrap();
    let body = mailrs_mime::body(&parts);
    let checks = body.provenance.authentication.unwrap();
    assert_eq!(checks.dkim, ["example.com"]);
    assert_eq!(
        body.list_unsubscribe.as_deref(),
        Some("<https://news.example/u>")
    );
    assert!(body.one_click_unsubscribe);
    let reply_to = body.provenance.reply_to.unwrap();
    assert_eq!(reply_to.len(), 1);
    assert_eq!(reply_to[0].email, "customer@example.org");
}

#[tokio::test]
async fn the_grant_decides_what_is_withheld() {
    let h = outlook().await;
    assert!(h.sync.services().withheld().is_empty());
    h.fake.withhold("Calendars.ReadWrite");
    assert!(h.sync.services().withheld().calendar);
}

#[tokio::test]
async fn a_microsoft_account_offers_folders_tags_and_focus() {
    let h = outlook().await;
    let offers = h.sync.services().offers();
    assert!(!offers.labels && offers.tags && offers.focused && !offers.categories);
    assert!(offers.calendar && offers.contacts && offers.rules && offers.auto_reply);
    assert!(!offers.event_files && !offers.moves_events && offers.calendar_list);
}

/// Microsoft answers 403 for one quarantined message. The sync keeps the
/// others instead of asking the person for more access.
#[tokio::test]
async fn one_refused_message_does_not_stop_the_sync() {
    let h = outlook().await;
    let inbox = h.fake.folder_id("inbox");
    let first = h.fake.deliver(&inbox, fresh());
    h.bootstrap_all().await;
    let (bad, good) = (
        h.fake.deliver(&inbox, fresh()),
        h.fake.deliver(&inbox, fresh()),
    );
    h.fake.forbid(&bad);
    h.look().await;
    assert!(h.stored(&first).await && h.stored(&good).await);
    assert!(!h.stored(&bad).await);
    // A message quarantined after it was stored leaves the folder and
    // answers 403 when the feed asks where it went: the store drops it.
    let held_back = h.fake.add_folder("Held back", None);
    h.fake.move_message(&first, &held_back);
    h.fake.forbid(&first);
    h.look().await;
    assert!(!h.stored(&first).await);
    assert!(h.stored(&good).await);
}

#[tokio::test]
async fn a_refused_body_is_that_messages_error_not_a_permission_request() {
    use crate::BackendError;
    let h = outlook().await;
    let id = h.fake.deliver(&h.fake.folder_id("inbox"), fresh());
    h.fake.forbid(&id);
    let err = h.sync.services().mail.fetch_raw(&[id]).await.unwrap_err();
    assert!(
        matches!(&err, BackendError::Refused(t) if t.starts_with("Microsoft is holding")),
        "{err:?}"
    );
}

/// A server rule fills a folder the person never opened; the folder's
/// counts say so at the next listing.
#[tokio::test]
async fn mail_a_rule_files_into_an_unopened_folder_arrives() {
    let h = outlook().await;
    h.sync.services().mail.set_window_open(true);
    let trips = h.fake.add_folder("Trips", None);
    h.bootstrap_all().await;
    h.look().await;
    let id = h.fake.deliver(&trips, fresh());
    h.look().await;
    assert!(!h.stored(&id).await, "the first look only sees the count");
    h.sync.services().mail.check_now();
    h.look().await;
    assert!(h.stored(&id).await);
}

/// The counts survive a restart: a folder filled while the app was closed
/// shows in the first listing of the next run.
#[tokio::test]
async fn mail_filed_while_the_app_was_closed_arrives_after_a_restart() {
    use crate::{AccountServices, AccountSync};
    let h = outlook().await;
    let trips = h.fake.add_folder("Trips", None);
    h.bootstrap_all().await;
    h.look().await;
    let id = h.fake.deliver(&trips, fresh());
    // A new service over the same store and server, as after a restart.
    let (sender, _events) = async_channel::unbounded();
    let again = AccountSync::new(
        h.account_id,
        AccountServices::fake_microsoft(std::sync::Arc::clone(&h.fake)),
        h.db.clone(),
        sender,
    );
    again.incremental().await.unwrap();
    assert!(h.stored(&id).await);
}

/// A folder is read once after its counts change; reading it ends the mark.
#[tokio::test]
async fn a_folder_marked_by_its_counts_is_read_once() {
    let h = outlook().await;
    h.sync.services().mail.set_window_open(true);
    let trips = h.fake.add_folder("Trips", None);
    h.bootstrap_all().await;
    h.look().await;
    h.fake.deliver(&trips, fresh());
    h.sync.services().mail.check_now();
    h.look().await;
    let first = h.fake.delta_reads(&trips);
    assert!(first > 0);
    h.sync.services().mail.check_now();
    h.look().await; // counts unchanged since: not read again
    assert_eq!(h.fake.delta_reads(&trips), first);
    h.fake.deliver(&trips, fresh());
    h.sync.services().mail.check_now();
    h.look().await; // a new count marks it again
    assert!(h.fake.delta_reads(&trips) > first);
}

/// A folder made and filled since the last listing is read.
#[tokio::test]
async fn a_new_folder_that_holds_mail_is_read() {
    let h = outlook().await;
    h.sync.services().mail.set_window_open(true);
    h.bootstrap_all().await;
    h.look().await;
    let rules = h.fake.add_folder("Rules", None);
    let id = h.fake.deliver(&rules, fresh());
    h.sync.services().mail.check_now();
    h.look().await;
    assert!(h.stored(&id).await);
}

/// A throttled folder listing still lets the Inbox be read.
#[tokio::test]
async fn a_failed_folder_listing_does_not_stop_the_inbox() {
    let h = outlook().await;
    h.sync.services().mail.set_window_open(true);
    h.bootstrap_all().await;
    h.look().await;
    let id = h.fake.deliver(&h.fake.folder_id("inbox"), fresh());
    h.fake
        .fail_folder_listing(Some(mailrs_graph::GraphError::Throttled {
            retry_after: None,
        }));
    h.sync.services().mail.check_now();
    h.look().await;
    assert!(h.stored(&id).await);
}

/// A flag set elsewhere on a message in a folder of your own arrives once
/// the folder is open, though no message came or went and no count moved.
#[tokio::test]
async fn a_flag_set_elsewhere_in_an_opened_own_folder_arrives() {
    let h = outlook().await;
    h.sync.services().mail.set_window_open(true);
    let projects = h.fake.add_folder("Projects", None);
    let id = h.fake.deliver(&projects, fresh());
    h.bootstrap_all().await;
    h.look().await;
    h.sync.follow_mailbox(&projects).await.unwrap();
    assert!(h.stored(&id).await);
    assert!(!h.held(&id).await.keywords.contains(&FLAGGED.to_string()));
    h.fake.mark(&id, None, Some(true));
    h.sync.services().mail.check_now();
    h.look().await;
    assert!(h.held(&id).await.keywords.contains(&FLAGGED.to_string()));
}

/// A stored and opened draft that Outlook then finished with a picture and
/// sent, under the same id.
async fn sent_elsewhere(h: &Outlook) -> String {
    let (drafts, sent) = (h.fake.folder_id("drafts"), h.fake.folder_id("sentitems"));
    let id = h.fake.deliver(&drafts, fresh());
    let last = h.fake.deliver(
        &sent,
        FakeMail {
            text: "Here is the photo.",
            files: vec![("photo.jpg", "image/jpeg", vec![7; 64])],
            ..fresh()
        },
    );
    let last = h.fake.with(|s| {
        s.messages.get_mut(&id).unwrap().message.is_draft = Some(true);
        s.messages.remove(&last).unwrap()
    });
    h.bootstrap_all().await;
    let early = h.sync.body_with_delivery(&id).await.unwrap();
    assert!(early.attachments.is_empty());
    assert_eq!(h.held(&id).await.keywords, [DRAFT]);
    h.fake.with(|s| {
        let held = s.messages.get_mut(&id).unwrap();
        (held.raw, held.files) = (last.raw, last.files);
        held.message.has_attachments = Some(true);
        held.message.is_draft = Some(false);
    });
    h.fake.move_message(&id, &sent);
    id
}

async fn assert_final(h: &Outlook, id: &str) {
    let held = h.held(id).await;
    assert_eq!(held.mailboxes, [h.fake.folder_id("sentitems")]);
    assert!(!held.keywords.contains(&DRAFT.to_string()), "{held:?}");
    let body = h.sync.body_with_delivery(id).await.unwrap();
    assert!(body.text.unwrap_or_default().contains("Here is the photo."));
    assert_eq!(body.attachments.len(), 1);
    assert_eq!(body.attachments[0].filename, "photo.jpg");
    let (account, thread) = (h.account_id, format!("conv-{id}"));
    let stored =
        h.db.read(move |c| messages::thread_messages(c, account, &thread))
            .await
            .unwrap();
    assert!(stored[0].has_attachments);
}

/// Exchange may file the sent message under another conversation, and a
/// draft moved to the Inbox is no new mail.
#[tokio::test]
async fn a_draft_that_leaves_drafts_leaves_no_empty_row_and_no_notice() {
    let h = outlook().await;
    let (inbox, drafts) = (h.fake.folder_id("inbox"), h.fake.folder_id("drafts"));
    let id = h.fake.deliver(&drafts, fresh());
    h.fake
        .with(|s| s.messages.get_mut(&id).unwrap().message.is_draft = Some(true));
    h.bootstrap_all().await;
    h.fake.with(|s| {
        s.messages.get_mut(&id).unwrap().message.conversation_id = Some("conv-other".into())
    });
    h.fake.move_message(&id, &inbox);
    h.look().await;
    assert!(
        !h.drain()
            .iter()
            .any(|e| matches!(e, ChangeEvent::NewMail { .. }))
    );
    let rows: Vec<String> =
        h.db.read(|c| {
            let mut found = c.prepare("SELECT id FROM threads")?;
            Ok(found
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?)
        })
        .await
        .unwrap();
    assert_eq!(rows, ["conv-other"]);
}

/// Issue 553: Sent kept the draft it had stored, without its attachment.
#[tokio::test]
async fn a_draft_sent_elsewhere_shows_what_went_out() {
    let h = outlook().await;
    let id = sent_elsewhere(&h).await;
    h.look().await;
    assert_final(&h, &id).await;
}

#[tokio::test]
async fn opening_the_conversation_first_shows_what_went_out_too() {
    let h = outlook().await;
    let id = sent_elsewhere(&h).await;
    h.sync.ensure_thread(&format!("conv-{id}")).await.unwrap();
    assert_final(&h, &id).await;
}
