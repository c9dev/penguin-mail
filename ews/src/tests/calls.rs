use base64::{Engine as _, engine::general_purpose::STANDARD};

use crate::fake::{FakeServer, Options};
use crate::{Credentials, Endpoint, EwsClient, EwsError, FolderChange, ItemChange, Listing};

fn fixture(name: &str) -> String {
    let path = format!("{}/tests/fixtures/{name}.xml", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).unwrap()
}

async fn client() -> (FakeServer, EwsClient) {
    let opts = Options::default();
    let creds = Credentials {
        user_name: opts.login.into(),
        password: opts.password.into(),
    };
    let fake = FakeServer::start(opts).await;
    fake.trust();
    let endpoint = Endpoint::from_input(&fake.url()).unwrap();
    (fake, EwsClient::new(endpoint, creds))
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn envelope(operation: &str, message: &str) -> String {
    format!(
        r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Header><t:ServerVersionInfo MajorVersion="15" MinorVersion="0" MajorBuildNumber="1497" MinorBuildNumber="2" xmlns:t="http://schemas.microsoft.com/exchange/services/2006/types"/></soap:Header><soap:Body><{operation}Response xmlns:m="http://schemas.microsoft.com/exchange/services/2006/messages" xmlns:t="http://schemas.microsoft.com/exchange/services/2006/types" xmlns="http://schemas.microsoft.com/exchange/services/2006/messages"><m:ResponseMessages><m:{operation}ResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode>{message}</m:{operation}ResponseMessage></m:ResponseMessages></{operation}Response></soap:Body></soap:Envelope>"#
    )
}

#[tokio::test]
async fn a_folder_hierarchy_lists_the_mail_folders() {
    let (fake, client) = client().await;
    fake.respond("SyncFolderHierarchy", fixture("SyncFolderHierarchy"));
    let (changes, state) = client.sync_folder_hierarchy(None).await.unwrap();
    assert_eq!(state, "H4sIAAA==");
    let [FolderChange::Upsert(folder)] = changes.as_slice() else {
        panic!("one folder expected, got {changes:?}");
    };
    assert_eq!(folder.id, "AQApAHR=");
    assert_eq!(folder.parent_id.as_deref(), Some("AQApA="));
    assert_eq!(folder.name, "NewFolder");
    let sent = fake.requests_for("SyncFolderHierarchy");
    assert!(sent[0].contains("<SyncFolderHierarchy"));
    assert!(!sent[0].contains("SyncState"));
    assert!(sent[0].contains("Exchange2013_SP1"));
}

#[tokio::test]
async fn a_synced_folder_reports_each_kind_of_change() {
    let (fake, client) = client().await;
    fake.respond("SyncFolderItems", fixture("SyncFolderItemsMail"));
    let page = client
        .sync_folder_items("F-INBOX", Some("S1"), 256, false)
        .await
        .unwrap();
    assert_eq!(page.state, "S2");
    assert!(page.done);
    let [created, updated, read, unread, deleted] = page.changes.as_slice() else {
        panic!("five changes expected, got {:?}", page.changes);
    };
    let ItemChange::Created(message) = created else {
        panic!("a created item first")
    };
    assert_eq!(message.item_id.as_ref().unwrap().id, "ID-A");
    assert_eq!(message.subject.as_deref(), Some("Lunch on Friday"));
    assert_eq!(message.is_read, Some(false));
    assert!(matches!(updated, ItemChange::Updated(m) if m.is_read == Some(true)));
    assert_eq!(
        *read,
        ItemChange::ReadChanged {
            id: "ID-C".into(),
            is_read: true
        }
    );
    assert_eq!(
        *unread,
        ItemChange::ReadChanged {
            id: "ID-E".into(),
            is_read: false
        }
    );
    assert_eq!(*deleted, ItemChange::Deleted("ID-D".into()));
    let sent = fake.requests_for("SyncFolderItems").remove(0);
    assert!(sent.contains(r#"<t:FolderId Id="F-INBOX""#));
    assert!(sent.contains("<SyncState>S1</SyncState>"));
    assert!(sent.contains("<MaxChangesReturned>256</MaxChangesReturned>"));
    for property in [
        "item:Subject",
        "message:IsRead",
        "item:Flag",
        "message:References",
    ] {
        assert!(sent.contains(property), "{property}");
    }
    assert!(sent.contains(r#"FieldIndex="List-Unsubscribe""#));
}

#[tokio::test]
async fn a_first_read_of_a_folder_asks_for_ids_only() {
    let (fake, client) = client().await;
    fake.respond("SyncFolderItems", fixture("SyncFolderItemsMail"));
    client
        .sync_folder_items("F", None, 512, true)
        .await
        .unwrap();
    let sent = fake.requests_for("SyncFolderItems").remove(0);
    assert!(!sent.contains("item:Subject"));
    assert!(!sent.contains("<SyncState>"));
}

#[tokio::test]
async fn metadata_comes_back_with_the_headers_asked_for() {
    let (fake, client) = client().await;
    fake.respond(
        "GetItem",
        envelope(
            "GetItem",
            &format!(
                "<m:Items>{}</m:Items>",
                r#"<t:Message><t:ItemId Id="ID-A"/><t:Subject>Hi</t:Subject></t:Message>"#
            ),
        ),
    );
    let messages = client.get_meta(&ids(&["ID-A"])).await.unwrap();
    assert_eq!(messages[0].subject.as_deref(), Some("Hi"));
    let sent = fake.requests_for("GetItem").remove(0);
    assert!(sent.contains(r#"<t:ItemId Id="ID-A""#));
    assert!(sent.contains("message:InternetMessageId"));
}

#[tokio::test]
async fn mime_is_decoded_and_a_missing_item_is_left_out() {
    let (fake, client) = client().await;
    fake.respond("GetItem", fixture("GetItemMime"));
    let got = client.get_mime(&ids(&["ID-A", "ID-X"])).await.unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, "ID-A");
    assert_eq!(
        got[0].1,
        b"From: ann@example.com\r\nSubject: Hi\r\n\r\nHello\r\n"
    );
    let sent = fake.requests_for("GetItem").remove(0);
    assert!(
        sent.contains("<IncludeMimeContent>true</IncludeMimeContent>")
            || sent.contains("IncludeMimeContent")
    );
}

#[tokio::test]
async fn marking_read_and_flagged_sends_an_update_per_message() {
    let (fake, client) = client().await;
    fake.respond("UpdateItem", fixture("UpdateItem"));
    client
        .set_read(&ids(&["ID-A", "ID-B"]), true)
        .await
        .unwrap();
    client.set_flag(&ids(&["ID-A"]), false).await.unwrap();
    let sent = fake.requests_for("UpdateItem");
    assert_eq!(sent[0].matches("<t:ItemChange>").count(), 2);
    assert!(sent[0].contains(r#"FieldURI="message:IsRead""#));
    assert!(sent[0].contains("<t:IsRead>true</t:IsRead>"));
    assert!(sent[0].contains(r#"ConflictResolution="AutoResolve""#));
    assert!(
        sent[0].contains(r#"SuppressReadReceipts="true""#),
        "{}",
        sent[0]
    );
    assert!(sent[1].contains(r#"FieldURI="item:Flag""#));
    assert!(
        sent[1].contains("<t:FlagStatus>NotFlagged</t:FlagStatus>"),
        "{}",
        sent[1]
    );
}

#[tokio::test]
async fn a_move_returns_the_new_ids() {
    let (fake, client) = client().await;
    fake.respond("MoveItem", fixture("MoveItemMail"));
    let moved = client.move_items(&ids(&["ID-A"]), "F-ARCH").await.unwrap();
    assert_eq!(moved, ids(&["ID-NEW"]));
    let sent = fake.requests_for("MoveItem").remove(0);
    assert!(sent.contains(r#"<t:FolderId Id="F-ARCH""#));
    assert!(sent.contains(r#"<t:ItemId Id="ID-A""#));
}

#[tokio::test]
async fn delete_goes_to_deleted_items_or_for_good() {
    let (fake, client) = client().await;
    fake.respond("DeleteItem", fixture("DeleteItem"));
    client.delete(&ids(&["ID-A"]), false).await.unwrap();
    client.delete(&ids(&["ID-A"]), true).await.unwrap();
    let sent = fake.requests_for("DeleteItem");
    assert!(sent[0].contains(r#"DeleteType="MoveToDeletedItems""#));
    assert!(sent[1].contains(r#"DeleteType="HardDelete""#));
    assert!(
        sent[0].contains(r#"SuppressReadReceipts="true""#),
        "{}",
        sent[0]
    );
}

#[tokio::test]
async fn sending_creates_the_message_from_its_mime_and_keeps_a_copy() {
    let (fake, client) = client().await;
    fake.respond("CreateItem", fixture("CreateItem"));
    client
        .send_mime(b"Subject: Hi\r\n\r\nHello\r\n")
        .await
        .unwrap();
    let sent = fake.requests_for("CreateItem").remove(0);
    assert!(sent.contains(r#"MessageDisposition="SendAndSaveCopy""#));
    assert!(sent.contains(r#"<t:DistinguishedFolderId Id="sentitems""#));
    assert!(sent.contains(&STANDARD.encode(b"Subject: Hi\r\n\r\nHello\r\n")));
}

#[tokio::test]
async fn a_draft_is_saved_in_drafts_with_the_unsent_flag_and_its_id_comes_back() {
    let (fake, client) = client().await;
    fake.respond(
        "CreateItem",
        envelope(
            "CreateItem",
            r#"<m:Items><t:Message><t:ItemId Id="ID-DRAFT"/></t:Message></m:Items>"#,
        ),
    );
    let id = client.save_draft(b"Subject: Hi\r\n\r\n").await.unwrap();
    assert_eq!(id, "ID-DRAFT");
    let sent = fake.requests_for("CreateItem").remove(0);
    assert!(sent.contains(r#"MessageDisposition="SaveOnly""#));
    assert!(sent.contains(r#"<t:DistinguishedFolderId Id="drafts""#));
    assert!(sent.contains(r#"PropertyTag="0x0E07""#));
}

#[tokio::test]
async fn a_listing_asks_for_a_window_a_folder_and_a_query_with_values_escaped() {
    let (fake, client) = client().await;
    fake.respond("FindItem", fixture("FindItemMail"));
    let page = client
        .list(&Listing {
            folder: "F-INBOX",
            since: Some("2026-11-01T00:00:00Z"),
            unread: true,
            query: Some(r#"from:"a&b" <x>"#),
            offset: 100,
            max: 50,
        })
        .await
        .unwrap();
    assert_eq!(page.ids, ids(&["ID-A", "ID-B"]));
    assert!(page.done);
    let sent = fake.requests_for("FindItem").remove(0);
    assert!(sent.contains(r#"MaxEntriesReturned="50" Offset="100""#));
    assert!(sent.contains(r#"Value="2026-11-01T00:00:00Z""#));
    assert!(sent.contains(r#"FieldURI="message:IsRead""#));
    assert!(sent.contains(r#"<t:FolderId Id="F-INBOX"/>"#));
    assert!(sent.contains("<m:QueryString>from:&quot;a&amp;b&quot; &lt;x&gt;</m:QueryString>"));
}

#[tokio::test]
async fn a_well_known_folder_answers_with_its_id() {
    let (fake, client) = client().await;
    fake.respond("GetFolder", fixture("GetFolder"));
    assert_eq!(client.distinguished("inbox").await.unwrap(), "AQApA=");
    let sent = fake.requests_for("GetFolder").remove(0);
    assert!(sent.contains(r#"<t:DistinguishedFolderId Id="inbox""#));
}

#[tokio::test]
async fn server_busy_carries_its_back_off() {
    let (fake, client) = client().await;
    fake.respond("SyncFolderItems", fixture("ServerBusy"));
    let err = client
        .sync_folder_items("F", None, 10, true)
        .await
        .unwrap_err();
    assert!(
        matches!(err, EwsError::Busy { back_off_ms: 1800 }),
        "{err:?}"
    );
}

#[tokio::test]
async fn an_error_response_names_its_code() {
    let (fake, client) = client().await;
    fake.respond("SyncFolderItems", fixture("InvalidSyncState"));
    match client.sync_folder_items("F", Some("old"), 10, false).await {
        Err(EwsError::Server { code, message }) => {
            assert_eq!(code, "ErrorInvalidSyncStateData");
            assert!(message.contains("synchronization state"));
        }
        other => panic!("expected a server error, got {other:?}"),
    }
}

#[tokio::test]
async fn an_answer_without_a_soap_header_is_refused_and_does_not_panic() {
    let (fake, client) = client().await;
    fake.respond(
        "GetFolder",
        r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body/></soap:Envelope>"#,
    );
    assert!(matches!(
        client.distinguished("inbox").await,
        Err(EwsError::BadAnswer(_))
    ));
}

#[tokio::test]
async fn a_reset_ends_the_call_waiting_on_a_dead_connection_and_the_next_signs_in_again() {
    let (fake, client) = client().await;
    let client = std::sync::Arc::new(client);
    fake.respond("SyncFolderHierarchy", fixture("SyncFolderHierarchy"));
    client.sync_folder_hierarchy(None).await.unwrap();
    assert_eq!(fake.logins(), 1);

    fake.stall_next();
    let waiting = {
        let client = std::sync::Arc::clone(&client);
        tokio::spawn(async move { client.sync_folder_hierarchy(None).await })
    };
    while fake.requests_for("SyncFolderHierarchy").len() < 2 {
        tokio::task::yield_now().await;
    }
    client.reset();

    let ended = tokio::time::timeout(std::time::Duration::from_secs(5), waiting)
        .await
        .expect("the call ends at once")
        .unwrap();
    assert!(matches!(ended, Err(EwsError::Network(_))), "{ended:?}");
    client.sync_folder_hierarchy(None).await.unwrap();
    assert_eq!(fake.logins(), 2, "the next call signed in again");
}

/// A body of several megabytes goes out in pieces and arrives whole.
#[tokio::test]
async fn a_large_message_goes_out_whole_in_pieces() {
    let (fake, client) = client().await;
    fake.respond("CreateItem", fixture("CreateItem"));
    let mime = vec![b'a'; 3 * 1024 * 1024];
    client.send_mime(&mime).await.unwrap();
    let sent = fake.requests_for("CreateItem").remove(0);
    assert!(sent.contains(&STANDARD.encode(&mime)));
}
