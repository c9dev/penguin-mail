//! An Exchange account's mail service over EWS, against the fake server in
//! `mailrs-ews`: its folders and roles, the change feed, metadata, writes,
//! sending and drafts. The answers are written here, in the shape the
//! operation pages on Microsoft Learn show.

use std::sync::Arc;
use std::time::Duration;

use mailrs_domain::mailbox::keyword::{FLAGGED, SEEN};
use mailrs_domain::query::{Query, Term};
use mailrs_domain::{MailSet, Membership, Role};
use mailrs_ews::fake::{FakeServer, Options};
use mailrs_ews::{Credentials, Endpoint, EwsClient};

use crate::services::{Ews, EwsSettings, MailBackend, RemoteChange, SearchQuery, SyncState, Want};
use crate::{BackendError, MailOp};

const SYNC_ITEMS: &str = include_str!("../../../ews/tests/fixtures/SyncFolderItemsMail.xml");
const SERVER_BUSY: &str = include_str!("../../../ews/tests/fixtures/ServerBusy.xml");
const INVALID_STATE: &str = include_str!("../../../ews/tests/fixtures/InvalidSyncState.xml");
const MIME: &str = include_str!("../../../ews/tests/fixtures/GetItemMime.xml");
const MOVED: &str = include_str!("../../../ews/tests/fixtures/MoveItemMail.xml");
const FOUND: &str = include_str!("../../../ews/tests/fixtures/FindItemMail.xml");
const DELETED: &str = include_str!("../../../ews/tests/fixtures/DeleteItem.xml");
const UPDATED: &str = include_str!("../../../ews/tests/fixtures/UpdateItem.xml");
const CREATED: &str = include_str!("../../../ews/tests/fixtures/CreateItem.xml");

const HEADER: &str = r#"<soap:Header><t:ServerVersionInfo MajorVersion="15" MinorVersion="0" MajorBuildNumber="1497" MinorBuildNumber="2" xmlns:t="http://schemas.microsoft.com/exchange/services/2006/types"/></soap:Header>"#;

/// A response with one message of `operation`, or the given `messages`.
fn answer(operation: &str, messages: &str) -> String {
    format!(
        r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">{HEADER}<soap:Body><{operation}Response xmlns:m="http://schemas.microsoft.com/exchange/services/2006/messages" xmlns:t="http://schemas.microsoft.com/exchange/services/2006/types" xmlns="http://schemas.microsoft.com/exchange/services/2006/messages"><m:ResponseMessages>{messages}</m:ResponseMessages></{operation}Response></soap:Body></soap:Envelope>"#
    )
}

fn ok(operation: &str, body: &str) -> String {
    format!(
        r#"<m:{operation}ResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode>{body}</m:{operation}ResponseMessage>"#
    )
}

/// The inbox, Sent Items, Drafts, Deleted Items and Archive exist; Junk
/// Email does not.
fn well_known() -> String {
    let folder = |id: &str| {
        ok(
            "GetFolder",
            &format!(r#"<m:Folders><t:Folder><t:FolderId Id="{id}"/></t:Folder></m:Folders>"#),
        )
    };
    let missing = r#"<m:GetFolderResponseMessage ResponseClass="Error"><m:MessageText>The specified folder could not be found in the store.</m:MessageText><m:ResponseCode>ErrorFolderNotFound</m:ResponseCode><m:DescriptiveLinkKey>0</m:DescriptiveLinkKey><m:Folders/></m:GetFolderResponseMessage>"#;
    answer(
        "GetFolder",
        &[
            folder("F-INBOX"),
            folder("F-SENT"),
            folder("F-DRAFTS"),
            folder("F-TRASH"),
            missing.to_string(),
            folder("F-ARCHIVE"),
        ]
        .concat(),
    )
}

fn hierarchy() -> String {
    let folder = |id: &str, parent: &str, name: &str, total: u32, unread: u32| {
        format!(
            r#"<t:Create><t:Folder><t:FolderId Id="{id}"/><t:ParentFolderId Id="{parent}"/><t:FolderClass>IPF.Note</t:FolderClass><t:DisplayName>{name}</t:DisplayName><t:TotalCount>{total}</t:TotalCount><t:ChildFolderCount>0</t:ChildFolderCount><t:UnreadCount>{unread}</t:UnreadCount></t:Folder></t:Create>"#
        )
    };
    let changes = [
        folder("F-INBOX", "ROOT", "Inbox", 3, 2),
        folder("F-SENT", "ROOT", "Sent Items", 1, 0),
        folder("F-DRAFTS", "ROOT", "Drafts", 0, 0),
        folder("F-TRASH", "ROOT", "Deleted Items", 0, 0),
        folder("F-ARCHIVE", "ROOT", "Archive", 5, 0),
        folder("F-WORK", "F-INBOX", "Work", 2, 1),
        // A calendar is not mail.
        r#"<t:Create><t:CalendarFolder><t:FolderId Id="F-CAL"/><t:ParentFolderId Id="ROOT"/><t:FolderClass>IPF.Appointment</t:FolderClass><t:DisplayName>Calendar</t:DisplayName></t:CalendarFolder></t:Create>"#.to_string(),
    ]
    .concat();
    answer(
        "SyncFolderHierarchy",
        &ok(
            "SyncFolderHierarchy",
            &format!(
                "<m:SyncState>H1</m:SyncState><m:IncludesLastFolderInRange>true</m:IncludesLastFolderInRange><m:Changes>{changes}</m:Changes>"
            ),
        ),
    )
}

fn quiet(state: &str) -> String {
    answer(
        "SyncFolderItems",
        &ok(
            "SyncFolderItems",
            &format!(
                "<m:SyncState>{state}</m:SyncState><m:IncludesLastItemInRange>true</m:IncludesLastItemInRange><m:Changes/>"
            ),
        ),
    )
}

/// One message as a `GetItem` answer holds it, the one `SYNC_ITEMS` creates.
fn meta_answer() -> String {
    let message = r#"<t:Message><t:ItemId Id="ID-A" ChangeKey="CK1"/><t:ParentFolderId Id="F-INBOX" ChangeKey="FK"/><t:Subject>Lunch on Friday</t:Subject><t:DateTimeReceived>2026-12-01T09:30:00Z</t:DateTimeReceived><t:Size>2048</t:Size><t:HasAttachments>true</t:HasAttachments><t:ToRecipients><t:Mailbox><t:Name>Test User</t:Name><t:EmailAddress>test@example.com</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType></t:Mailbox></t:ToRecipients><t:From><t:Mailbox><t:Name>Ann Park</t:Name><t:EmailAddress>ann@example.com</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType></t:Mailbox></t:From><t:InternetMessageId>&lt;a1@example.com&gt;</t:InternetMessageId><t:IsRead>false</t:IsRead><t:Preview>Shall we meet
at noon?</t:Preview><t:InReplyTo>&lt;root@example.com&gt;</t:InReplyTo><t:References>&lt;root@example.com&gt; &lt;mid@example.com&gt;</t:References><t:Flag><t:FlagStatus>Flagged</t:FlagStatus></t:Flag><t:InternetMessageHeaders><t:InternetMessageHeader HeaderName="List-Unsubscribe">&lt;mailto:stop@example.com&gt;</t:InternetMessageHeader><t:InternetMessageHeader HeaderName="List-Unsubscribe-Post">List-Unsubscribe=One-Click</t:InternetMessageHeader></t:InternetMessageHeaders></t:Message>"#;
    answer(
        "GetItem",
        &ok("GetItem", &format!("<m:Items>{message}</m:Items>")),
    )
}

async fn adapter() -> (FakeServer, Ews) {
    let opts = Options::default();
    let creds = Credentials {
        user_name: opts.login.into(),
        password: opts.password.into(),
    };
    let fake = FakeServer::start(opts).await;
    fake.trust();
    fake.respond("GetFolder", well_known());
    fake.respond("SyncFolderHierarchy", hierarchy());
    fake.respond("SyncFolderItems", quiet("S0"));
    let client = EwsClient::new(Endpoint::from_input(&fake.url()).unwrap(), creds);
    let ews = Ews::new(
        Arc::new(client),
        EwsSettings {
            address: "test@example.com".into(),
            window_days: crate::DEFAULT_WINDOW_DAYS,
        },
    );
    (fake, ews)
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[tokio::test]
async fn mailboxes_lists_the_mail_folders_with_their_roles() {
    let (_, ews) = adapter().await;
    let listed = ews.mailboxes().await.unwrap();
    let find = |id: &str| listed.iter().find(|m| m.id == id).unwrap();
    assert_eq!(find("F-INBOX").role, Some(Role::Inbox));
    assert_eq!(find("F-SENT").role, Some(Role::Sent));
    assert_eq!(find("F-ARCHIVE").role, Some(Role::Archive));
    // A child shows under its parent's name.
    assert_eq!(find("F-WORK").name, "Inbox/Work");
    assert_eq!(find("F-WORK").role, None);
    // The calendar is not mail, and the server has no Junk Email.
    assert!(listed.iter().all(|m| m.id != "F-CAL"));
    assert_eq!(ews.mailbox_for(Role::Junk), None);
    assert_eq!(ews.mailbox_for(Role::Trash), Some("F-TRASH".into()));
    assert_eq!(ews.set_of("F-TRASH"), MailSet::Role(Role::Trash));
    assert_eq!(ews.set_of("F-WORK"), MailSet::Mailbox("F-WORK".into()));
}

#[tokio::test]
async fn the_first_look_keeps_each_folders_state_and_reports_no_changes() {
    let (fake, ews) = adapter().await;
    let first = ews.changes(None).await.unwrap();
    assert!(first.changes.is_empty());
    let kept: serde_json::Value = serde_json::from_str(first.state.as_str()).unwrap();
    assert_eq!(kept["folders"]["F-INBOX"], "S0");
    // The first read wants places, not metadata.
    for body in fake.requests_for("SyncFolderItems") {
        assert!(!body.contains("item:Subject"));
    }
}

#[tokio::test]
async fn a_later_look_reports_each_change_in_the_inbox() {
    let (fake, ews) = adapter().await;
    let first = ews.changes(None).await.unwrap();
    fake.respond_for("SyncFolderItems", "F-INBOX", SYNC_ITEMS);
    let next = ews.changes(Some(&first.state)).await.unwrap();
    let inbox = Membership::Mailbox("F-INBOX".into());
    assert!(next.changes.contains(&RemoteChange::Gained {
        id: "ID-A".into(),
        thread_id: "ID-A".into(),
        memberships: vec![inbox.clone(), Membership::Keyword(FLAGGED.into())],
    }));
    assert!(next.changes.contains(&RemoteChange::Lost {
        id: "ID-A".into(),
        memberships: vec![Membership::Keyword(SEEN.into())],
    }));
    // ID-B is read and not flagged.
    assert!(next.changes.contains(&RemoteChange::Gained {
        id: "ID-B".into(),
        thread_id: "ID-B".into(),
        memberships: vec![inbox, Membership::Keyword(SEEN.into())],
    }));
    assert!(next.changes.contains(&RemoteChange::Refresh {
        id: "ID-C".into(),
        memberships: vec![Membership::Keyword(SEEN.into())],
    }));
    assert!(next.changes.contains(&RemoteChange::Lost {
        id: "ID-E".into(),
        memberships: vec![Membership::Keyword(SEEN.into())],
    }));
    assert!(
        next.changes
            .contains(&RemoteChange::Deleted { id: "ID-D".into() })
    );
    let kept: serde_json::Value = serde_json::from_str(next.state.as_str()).unwrap();
    assert_eq!(kept["folders"]["F-INBOX"], "S2");
}

/// A FindItem answer holding these ids.
fn found(ids: &[&str]) -> String {
    let items: String = ids
        .iter()
        .map(|id| format!(r#"<t:Message><t:ItemId Id="{id}"/></t:Message>"#))
        .collect();
    answer(
        "FindItem",
        &ok(
            "FindItem",
            &format!(
                r#"<m:RootFolder IndexedPagingOffset="{n}" TotalItemsInView="{n}" IncludesLastItemInRange="true"><t:Items>{items}</t:Items></m:RootFolder>"#,
                n = ids.len()
            ),
        ),
    )
}

/// The ids a look gained, in `folder`.
fn gained_in(changes: &[RemoteChange], folder: &str) -> Vec<String> {
    changes
        .iter()
        .filter_map(|c| match c {
            RemoteChange::Gained {
                id, memberships, ..
            } if memberships.contains(&Membership::Mailbox(folder.into())) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_folder_new_to_the_feed_files_only_the_windows_mail() {
    let (fake, ews) = adapter().await;
    // The archive has no saved state; its history holds ID-A to ID-E, of
    // which only ID-W is inside the window.
    let state = SyncState::new(
        r#"{"folders":{"F-INBOX":"S0","F-SENT":"S0","F-DRAFTS":"S0","F-TRASH":"S0"},"counts":{}}"#,
    );
    fake.respond_for("SyncFolderItems", "F-ARCHIVE", SYNC_ITEMS);
    fake.respond_for("FindItem", "F-ARCHIVE", found(&["ID-W"]));
    let next = ews.changes(Some(&state)).await.unwrap();
    assert_eq!(gained_in(&next.changes, "F-ARCHIVE"), ids(&["ID-W"]));
    assert_eq!(next.changes.len(), 1);
    let kept: serde_json::Value = serde_json::from_str(next.state.as_str()).unwrap();
    assert_eq!(kept["folders"]["F-ARCHIVE"], "S2");
    // The history was read for its state only: the bare shape.
    let read = fake
        .requests_for("SyncFolderItems")
        .into_iter()
        .find(|b| b.contains("F-ARCHIVE"))
        .unwrap();
    assert!(!read.contains("item:Subject"));
    assert!(fake.requests_for("FindItem")[0].contains("item:DateTimeReceived"));
}

#[tokio::test]
async fn an_invalid_sync_state_resyncs_from_the_window_without_doubles() {
    let (fake, ews) = adapter().await;
    let state = SyncState::new(
        r#"{"folders":{"F-INBOX":"old","F-SENT":"S0","F-DRAFTS":"S0","F-TRASH":"S0","F-ARCHIVE":"S0"},"counts":{}}"#,
    );
    // The server refuses the old state. The Inbox history holds old unread
    // mail, ID-A and ID-B, that the window does not reach.
    fake.respond_for("SyncFolderItems", "F-INBOX", INVALID_STATE);
    fake.respond_for("SyncFolderItems", "F-INBOX", SYNC_ITEMS);
    fake.respond_for("FindItem", "F-INBOX", found(&["ID-W", "ID-X"]));
    let next = ews.changes(Some(&state)).await.unwrap();
    assert_eq!(gained_in(&next.changes, "F-INBOX"), ids(&["ID-W", "ID-X"]));
    assert_eq!(next.changes.len(), 2);
    let asked: Vec<String> = fake
        .requests_for("SyncFolderItems")
        .into_iter()
        .filter(|b| b.contains("F-INBOX"))
        .collect();
    assert_eq!(asked.len(), 2);
    assert!(asked[0].contains("<SyncState>old</SyncState>"));
    assert!(!asked[1].contains("<SyncState>"));
    let kept: serde_json::Value = serde_json::from_str(next.state.as_str()).unwrap();
    assert_eq!(kept["folders"]["F-INBOX"], "S2");
}

#[tokio::test]
async fn a_busy_server_makes_the_adapter_wait_as_long_as_it_asks() {
    let (fake, ews) = adapter().await;
    let first = ews.changes(None).await.unwrap();
    fake.clear("SyncFolderItems");
    fake.respond("SyncFolderItems", SERVER_BUSY);
    match ews.changes(Some(&first.state)).await {
        Err(BackendError::RateLimited(Some(wait))) => {
            assert_eq!(wait, Duration::from_millis(1800));
        }
        other => panic!("expected a back-off, got {other:?}"),
    }
}

#[tokio::test]
async fn metadata_carries_the_marks_the_headers_and_the_threading_links() {
    let (fake, ews) = adapter().await;
    fake.respond("GetItem", meta_answer());
    let found = ews
        .fetch(vec![Want::message("ID-A"), Want::message("ID-GONE")])
        .await
        .unwrap();
    let meta = &found.metas[0];
    assert_eq!(meta.id, "ID-A");
    assert_eq!(meta.thread_id, "ID-A");
    assert_eq!(meta.subject, "Lunch on Friday");
    assert_eq!(meta.rfc822_msgid.as_deref(), Some("a1@example.com"));
    assert_eq!(meta.from.as_ref().unwrap().email, "ann@example.com");
    assert_eq!(meta.to[0].email, "test@example.com");
    assert_eq!(meta.snippet, "Shall we meet at noon?");
    assert_eq!(meta.size, 2048);
    assert!(meta.has_attachments);
    assert!(meta.is_unread());
    assert!(meta.is_flagged());
    assert_eq!(meta.held.mailboxes, vec!["F-INBOX".to_string()]);
    assert_eq!(meta.roles, vec![Role::Inbox]);
    assert_eq!(
        meta.list_unsubscribe.as_deref(),
        Some("<mailto:stop@example.com>")
    );
    assert!(meta.one_click);
    assert_eq!(found.gone, vec!["ID-GONE".to_string()]);
    let links = &found.links["ID-A"];
    assert_eq!(links.in_reply_to.as_deref(), Some("<root@example.com>"));
    assert_eq!(links.references.len(), 2);
}

#[tokio::test]
async fn a_message_read_by_its_structure_keeps_its_reply_to() {
    let (fake, ews) = adapter().await;
    let with_reply_to = MIME.replace(
        "RnJvbTogYW5uQGV4YW1wbGUuY29tDQpTdWJqZWN0OiBIaQ0KDQpIZWxsbw0K",
        "RnJvbTogYW5uQGV4YW1wbGUuY29tDQpSZXBseS1UbzogZGVza0BleGFtcGxlLm9yZw0KU3ViamVjdDogSGkNCg0KSGVsbG8NCg==",
    );
    fake.respond("GetItem", &with_reply_to);
    let parts = ews.fetch_structure("ID-A").await.unwrap();
    let reply_to = mailrs_mime::body(&parts).provenance.reply_to.unwrap();
    assert_eq!(reply_to[0].email, "desk@example.org");
}

#[tokio::test]
async fn raw_messages_and_their_structure_come_from_the_mime() {
    let (fake, ews) = adapter().await;
    fake.respond("GetItem", MIME);
    let raws = ews.fetch_raw(&ids(&["ID-A"])).await.unwrap();
    assert_eq!(
        raws[0].bytes,
        b"From: ann@example.com\r\nSubject: Hi\r\n\r\nHello\r\n"
    );
    let parts = ews.fetch_structure("ID-A").await.unwrap();
    assert_eq!(parts.root.mime_type, "text/plain");
    // The structure and a part cost one fetch beside the one above.
    assert_eq!(ews.fetch_part("ID-A", "1").await.unwrap(), b"Hello\r\n");
    assert_eq!(fake.requests_for("GetItem").len(), 2);
    // A message the server no longer has is not found.
    assert!(matches!(
        ews.fetch_raw(&ids(&["ID-A", "ID-X"])).await,
        Err(BackendError::NotFound)
    ));
}

#[tokio::test]
async fn marks_go_before_a_move_and_a_move_goes_to_the_roles_folder() {
    let (fake, ews) = adapter().await;
    ews.mailboxes().await.unwrap();
    fake.respond("UpdateItem", UPDATED);
    fake.respond("MoveItem", MOVED);
    ews.apply(
        &ids(&["ID-A"]),
        &[
            MailOp::SetKeyword {
                keyword: SEEN.into(),
                on: true,
            },
            MailOp::SetKeyword {
                keyword: FLAGGED.into(),
                on: true,
            },
            MailOp::MoveToRole(Role::Archive),
        ],
    )
    .await
    .unwrap();
    let order: Vec<String> = fake.requests().into_iter().map(|(op, _)| op).collect();
    let writes: Vec<&str> = order
        .iter()
        .map(String::as_str)
        .filter(|op| matches!(*op, "UpdateItem" | "MoveItem"))
        .collect();
    assert_eq!(writes, ["UpdateItem", "UpdateItem", "MoveItem"]);
    let moved = fake.requests_for("MoveItem").remove(0);
    assert!(moved.contains(r#"<t:FolderId Id="F-ARCHIVE""#));
    let flagged = fake.requests_for("UpdateItem").remove(1);
    assert!(flagged.contains("<t:FlagStatus>Flagged</t:FlagStatus>"));
}

#[tokio::test]
async fn delete_goes_to_the_trash_and_delete_forever_is_hard() {
    let (fake, ews) = adapter().await;
    ews.mailboxes().await.unwrap();
    fake.respond("MoveItem", MOVED);
    fake.respond("DeleteItem", DELETED);
    ews.apply(&ids(&["ID-A"]), &[MailOp::MoveToRole(Role::Trash)])
        .await
        .unwrap();
    assert!(fake.requests_for("MoveItem")[0].contains(r#"<t:FolderId Id="F-TRASH""#));
    ews.apply(&ids(&["ID-B"]), &[MailOp::Destroy])
        .await
        .unwrap();
    assert!(fake.requests_for("DeleteItem")[0].contains(r#"DeleteType="HardDelete""#));
}

#[tokio::test]
async fn a_message_goes_out_as_its_mime_with_a_copy_kept() {
    let (fake, ews) = adapter().await;
    fake.respond("CreateItem", CREATED);
    let raw =
        b"Message-ID: <out1@example.com>\r\nTo: ann@example.com\r\nSubject: Hi\r\n\r\nHello\r\n";
    assert_eq!(ews.send(raw, None).await.unwrap(), "out1@example.com");
    let sent = fake.requests_for("CreateItem").remove(0);
    assert!(sent.contains(r#"MessageDisposition="SendAndSaveCopy""#));
    assert!(sent.contains(r#"<t:DistinguishedFolderId Id="sentitems""#));
    // A message with no Message-ID is refused before the server hears of it.
    assert!(matches!(
        ews.send(b"Subject: x\r\n\r\ny", None).await,
        Err(BackendError::Refused(_))
    ));
    assert_eq!(fake.requests_for("CreateItem").len(), 1);
}

#[tokio::test]
async fn a_saved_draft_is_sent_by_the_server_with_its_bcc() {
    let (fake, ews) = adapter().await;
    fake.respond("GetItem", meta_answer());
    fake.respond("SendItem", answer("SendItem", &ok("SendItem", "")));
    assert_eq!(ews.send_draft("ID-A").await.unwrap(), "a1@example.com");
    let sent = fake.requests_for("SendItem").remove(0);
    assert!(sent.contains(r#"<t:ItemId Id="ID-A""#));
    assert!(sent.contains(r#"SaveItemToFolder="true""#));
    // The draft's MIME is not fetched, and nothing is created or deleted.
    assert!(fake.requests_for("CreateItem").is_empty());
    assert!(fake.requests_for("DeleteItem").is_empty());
}

#[tokio::test]
async fn a_saved_draft_the_server_lost_is_not_found() {
    let (fake, ews) = adapter().await;
    fake.respond("GetItem", meta_answer());
    fake.respond(
        "SendItem",
        r#"<m:SendItemResponseMessage ResponseClass="Error"><m:MessageText>gone</m:MessageText><m:ResponseCode>ErrorItemNotFound</m:ResponseCode></m:SendItemResponseMessage>"#,
    );
    assert!(matches!(
        ews.send_draft("ID-A").await,
        Err(BackendError::NotFound)
    ));
}

#[tokio::test]
async fn a_draft_is_saved_before_the_old_one_goes_and_listed_from_drafts() {
    let (fake, ews) = adapter().await;
    ews.mailboxes().await.unwrap();
    fake.respond(
        "CreateItem",
        answer(
            "CreateItem",
            &ok(
                "CreateItem",
                r#"<m:Items><t:Message><t:ItemId Id="ID-D2"/></t:Message></m:Items>"#,
            ),
        ),
    );
    fake.respond("DeleteItem", DELETED);
    fake.respond("FindItem", FOUND);
    let saved = ews
        .save_draft(Some("ID-D1"), b"Subject: draft\r\n\r\n", None)
        .await
        .unwrap();
    assert_eq!(saved.draft_id, "ID-D2");
    let order: Vec<String> = fake.requests().into_iter().map(|(op, _)| op).collect();
    let created = order.iter().position(|o| o == "CreateItem").unwrap();
    let deleted = order.iter().position(|o| o == "DeleteItem").unwrap();
    assert!(created < deleted);
    assert!(fake.requests_for("DeleteItem")[0].contains(r#"Id="ID-D1""#));
    let listed = ews.list_drafts().await.unwrap();
    assert_eq!(listed.len(), 2);
    assert!(fake.requests_for("FindItem")[0].contains(r#"<t:FolderId Id="F-DRAFTS"/>"#));
}

#[tokio::test]
async fn the_window_is_listed_folder_by_folder_in_pages() {
    let (fake, ews) = adapter().await;
    fake.respond("FindItem", FOUND);
    let first = ews.backfill(30, None).await.unwrap();
    assert_eq!(first.refs.len(), 2);
    assert_eq!(first.refs[0].id, "ID-A");
    let mut seen = first.refs.len();
    let mut cursor = first.next;
    while let Some(next) = cursor {
        let page = ews.backfill(30, Some(&next)).await.unwrap();
        seen += page.refs.len();
        cursor = page.next;
    }
    // Every synced folder was asked, and only for the window.
    let asked = fake.requests_for("FindItem");
    assert_eq!(asked.len(), 5);
    assert!(asked.iter().all(|b| b.contains("item:DateTimeReceived")));
    assert_eq!(seen, 10);
}

/// Exchange's feed reads the role folders and the ones a person opened, so
/// the engine must tell the adapter which folder was opened, though the
/// account has no remote refs.
#[tokio::test]
async fn an_exchange_account_follows_the_folder_a_person_opens() {
    let (_fake, ews) = adapter().await;
    assert!(ews.follows_mailboxes());
    assert!(ews.follow("F-WORK"));
    assert!(!ews.follow("F-WORK"), "asked once");
    ews.reset_follow("F-WORK");
    assert!(ews.follow("F-WORK"), "a load that failed may start again");
}

/// Empty Trash and Mark All as Read page a folder outside the window.
#[tokio::test]
async fn a_folder_pages_outside_the_window_and_its_unread_mail_alone() {
    let (fake, ews) = adapter().await;
    fake.respond("FindItem", FOUND);

    let all = ews.mailbox_page("F-TRASH", None, 100).await.unwrap();
    let unread = ews.unread_page("F-INBOX", None, 100).await.unwrap();

    assert_eq!(all.refs.len(), 2);
    assert_eq!(all.next, None);
    assert_eq!(unread.refs.len(), 2);
    let asked = fake.requests_for("FindItem");
    assert!(!asked[0].contains("message:IsRead"), "{}", asked[0]);
    assert!(asked[1].contains("message:IsRead"), "{}", asked[1]);
}

#[tokio::test]
async fn a_search_asks_the_inbox_in_the_servers_query_syntax() {
    let (fake, ews) = adapter().await;
    fake.respond("FindItem", FOUND);
    let hits = ews
        .search(
            &SearchQuery::Tree(Query::term(Term::From("ann".into()))),
            10,
        )
        .await
        .unwrap();
    assert_eq!(hits.len(), 2);
    let sent = fake.requests_for("FindItem").remove(0);
    assert!(sent.contains(r#"<t:FolderId Id="F-INBOX"/>"#));
    assert!(sent.contains("<m:QueryString>from:&quot;ann&quot;</m:QueryString>"));
}

#[tokio::test]
async fn a_wrong_password_needs_a_new_sign_in() {
    let (fake, _) = adapter().await;
    let client = EwsClient::new(
        Endpoint::from_input(&fake.url()).unwrap(),
        Credentials {
            user_name: "MY\\test".into(),
            password: "wrong".into(),
        },
    );
    let ews = Ews::new(
        Arc::new(client),
        EwsSettings {
            address: "test@example.com".into(),
            window_days: crate::DEFAULT_WINDOW_DAYS,
        },
    );
    assert!(matches!(ews.probe().await, Err(BackendError::NeedsReauth)));
}

/// An engine over the fake server with one stored message, `ID-A`, in the
/// inbox. `MoveItem` answers `ID-NEW`, as Exchange gives a moved item a new id.
async fn engine_with_a_stored_message() -> (FakeServer, Arc<crate::AccountSync>, mailrs_store::Db) {
    use mailrs_domain::{MailboxKind, Memberships, MessageMeta, RemoteMailbox};
    use mailrs_store::messages::{self, Change};
    use mailrs_store::{Db, accounts, mailboxes};

    let (fake, _) = adapter().await;
    fake.respond("MoveItem", MOVED);
    let opts = Options::default();
    let client = EwsClient::new(
        Endpoint::from_input(&fake.url()).unwrap(),
        Credentials {
            user_name: opts.login.into(),
            password: opts.password.into(),
        },
    );
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("mail.db")).unwrap();
    // The folder lives as long as the test process: the store is small.
    std::mem::forget(dir);
    let account_id = db
        .write(|c| accounts::insert_account(c, "test@example.com", 0))
        .await
        .unwrap();
    let services = crate::AccountServices::ews(
        db.clone(),
        account_id,
        Arc::new(client),
        EwsSettings {
            address: "test@example.com".into(),
            window_days: crate::DEFAULT_WINDOW_DAYS,
        },
    );
    let (sender, events) = async_channel::unbounded();
    std::mem::forget(events);
    let sync = Arc::new(crate::AccountSync::new(
        account_id,
        services,
        db.clone(),
        sender,
    ));
    let listed = sync.services().mail.mailboxes().await.unwrap();
    db.write(move |c| {
        for m in listed {
            mailboxes::upsert(
                c,
                account_id,
                &RemoteMailbox {
                    kind: MailboxKind::System,
                    ..m
                },
            )?;
        }
        let meta = MessageMeta {
            account_id,
            id: "ID-A".into(),
            thread_id: "ID-A".into(),
            rfc822_msgid: None,
            from: None,
            to: vec![],
            cc: vec![],
            subject: "Lunch".into(),
            date: 0,
            snippet: String::new(),
            size: 0,
            has_attachments: false,
            held: Memberships {
                mailboxes: vec!["F-INBOX".into()],
                ..Memberships::default()
            },
            roles: vec![],
            list_unsubscribe: None,
            one_click: false,
        };
        messages::apply(
            c,
            account_id,
            &[Change::Upsert {
                meta: Box::new(meta),
                generation: 1,
            }],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    (fake, sync, db)
}

#[tokio::test]
async fn an_archived_message_keeps_its_id_and_undo_names_the_new_item() {
    use mailrs_domain::Target;
    use mailrs_store::{messages, remote_refs};

    let (fake, sync, db) = engine_with_a_stored_message().await;
    let account_id = sync.account_id();
    let target = [Target::thread(account_id, "ID-A")];
    sync.change_all(
        &target,
        &[MailOp::MoveToRole(Role::Archive)],
        "Archive",
        None,
    )
    .await
    .unwrap();
    let remote = db
        .read(move |c| remote_refs::remotes_of(c, account_id, &["ID-A".to_string()]))
        .await
        .unwrap();
    assert_eq!(remote["ID-A"], "ID-NEW", "the ref follows the item");
    // Undo: back to the inbox, away from the archive.
    sync.change_all(
        &target,
        &[
            MailOp::AddToMailbox("F-INBOX".into()),
            MailOp::RemoveFromMailbox("F-ARCHIVE".into()),
        ],
        "Undo",
        None,
    )
    .await
    .unwrap();
    let undo = fake.requests_for("MoveItem").remove(1);
    assert!(undo.contains(r#"Id="ID-NEW""#), "{undo}");
    // The next look: the old id goes, the new one arrives in its folder.
    let moves = sync.mail().hold_moves().await;
    let looked = moves
        .translate_changes(crate::Changes {
            changes: vec![
                RemoteChange::Deleted { id: "ID-A".into() },
                RemoteChange::Gained {
                    id: "ID-NEW".into(),
                    thread_id: "ID-NEW".into(),
                    memberships: vec![Membership::Mailbox("F-ARCHIVE".into())],
                },
            ],
            state: SyncState::new("{}"),
        })
        .await
        .unwrap();
    assert!(
        looked
            .changes
            .iter()
            .all(|c| !matches!(c, RemoteChange::Deleted { .. }))
    );
    let ids = db
        .read(move |c| {
            messages::existing_ids(c, account_id, &["ID-A".to_string(), "ID-NEW".to_string()])
        })
        .await
        .unwrap();
    assert!(ids.contains("ID-A") && !ids.contains("ID-NEW"));
}

#[tokio::test]
async fn a_move_answer_with_the_wrong_number_of_ids_records_nothing() {
    let (fake, ews) = adapter().await;
    ews.mailboxes().await.unwrap();
    // Two items answered for the one message sent.
    let two = MOVED.replace(
        r#"<t:ItemId Id="ID-NEW" ChangeKey="FwAAABY" />
            </t:Message>"#,
        r#"<t:ItemId Id="ID-NEW" ChangeKey="FwAAABY" />
            </t:Message>
            <t:Message><t:ItemId Id="ID-EXTRA" ChangeKey="FwAAABY" /></t:Message>"#,
    );
    assert_ne!(two, MOVED, "the fixture changed");
    fake.respond("MoveItem", two);
    let moved = ews
        .apply(&ids(&["ID-A"]), &[MailOp::MoveToRole(Role::Archive)])
        .await
        .unwrap();
    assert!(moved.is_empty(), "{moved:?}");
}
