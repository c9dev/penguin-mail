use mailrs_domain::Membership;
use mailrs_domain::{ChangeEvent, MailSet, Role, Target};
use mailrs_imap::{ImapError, UidSet};
use mailrs_store::messages::{self, Change};
use mailrs_store::{bodies, mailboxes};

use super::{days_ago, message, offering};
use crate::fake::{FakeImap, raw_message};
use crate::services::ImapApi;
use crate::tests::{ImapHarness, fake_settings, imap_harness, imap_harness_on};
use crate::{BackendError, MailBackend, TriageAction};

/// An account on `imap` holding one unread message from Ann in the Inbox,
/// loaded, with the thread it sits in.
async fn one_message_on(imap: FakeImap) -> (ImapHarness, String) {
    imap.deliver_flagged("INBOX", &message("a", "Kites", ""), &[], days_ago(1));
    let h = imap_harness_on(imap, fake_settings()).await;
    h.bootstrap().await;
    let thread = h.thread_of("INBOX/1001/1").await.expect("threaded");
    (h, thread)
}

/// The UIDs in `mailbox` on the server that are not marked deleted.
async fn undeleted(h: &ImapHarness, mailbox: &str) -> Vec<u32> {
    let mut uids = h.imap.search(mailbox, "UNDELETED").await.unwrap();
    uids.sort_unstable();
    uids
}

async fn archive(h: &ImapHarness, thread: &str) {
    h.sync
        .triage_thread(thread, &TriageAction::Archive)
        .await
        .unwrap();
}

#[tokio::test]
async fn archiving_moves_the_message_and_its_remote_ref_follows() {
    let (h, thread) = one_message_on(FakeImap::new()).await;

    archive(&h, &thread).await;

    assert!(undeleted(&h, "INBOX").await.is_empty());
    assert_eq!(undeleted(&h, "Archive").await, [1]);
    assert_eq!(h.ids().await, ["INBOX/1001/1"], "the store id stays");
    assert_eq!(
        h.location("INBOX/1001/1").await.as_deref(),
        Some("Archive/1006/1")
    );
    assert_eq!(
        h.stored("INBOX/1001/1").await.unwrap().held.mailboxes,
        ["Archive"]
    );
    assert!(
        !h.drain()
            .iter()
            .any(|e| matches!(e, ChangeEvent::ArchiveMade { .. })),
        "an Archive the server had is nothing new"
    );
}

/// A thread with a received message in a folder and the person's own
/// reply in Sent: dragging it onto Archive moves the received message
/// and leaves the Sent copy where it sat.
#[tokio::test]
async fn a_thread_wide_archive_leaves_a_sent_copy_in_sent() {
    let imap = FakeImap::new();
    imap.add_mailbox("Work", None);
    imap.deliver_flagged(
        "Work",
        &raw_message("w", "Kites", days_ago(2), None),
        &[],
        days_ago(2),
    );
    let h = imap_harness_on(imap, fake_settings()).await;
    h.bootstrap().await;
    h.sync.follow_mailbox("Work").await.unwrap();
    h.imap.deliver_flagged(
        "Sent",
        &raw_message("s", "Re: Kites", days_ago(1), Some("w")),
        &["\\Seen"],
        days_ago(1),
    );
    h.sync.incremental().await.unwrap();
    h.drain();
    let thread = h.thread_of("Work/1007/1").await.expect("threaded");
    assert_eq!(
        h.thread_of("Sent/1002/1").await.as_deref(),
        Some(thread.as_str()),
        "the reply threads with the message it answers"
    );

    archive(&h, &thread).await;

    assert_eq!(
        h.stored("Work/1007/1").await.unwrap().held.mailboxes,
        ["Archive"]
    );
    assert_eq!(
        h.stored("Sent/1002/1").await.unwrap().held.mailboxes,
        ["Sent"],
        "the reply stays in Sent"
    );
}

#[tokio::test]
async fn a_look_at_the_server_during_a_move_keeps_the_moved_message() {
    let (h, thread) = one_message_on(FakeImap::new()).await;
    let hold = h.imap.hold_next_move();
    let sync = std::sync::Arc::clone(&h.sync);
    let archiving =
        tokio::spawn(async move { sync.triage_thread(&thread, &TriageAction::Archive).await });
    hold.reached().await;

    // IDLE wakes on the move's own expunge, so a look can start while the
    // write has not yet recorded where the message went.
    let sync = std::sync::Arc::clone(&h.sync);
    let looking = tokio::spawn(async move { sync.incremental().await });
    // Give the look time to finish while the move is held, which it does
    // when nothing makes it wait for the write.
    for _ in 0..40 {
        if looking.is_finished() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    hold.release();
    archiving.await.unwrap().unwrap();
    looking.await.unwrap().unwrap();
    h.sync.incremental().await.unwrap();

    assert_eq!(h.ids().await, ["INBOX/1001/1"]);
    assert_eq!(
        h.location("INBOX/1001/1").await.as_deref(),
        Some("Archive/1006/1")
    );
}

#[tokio::test]
async fn a_refused_write_rolls_back_even_when_its_moves_cannot_be_recorded() {
    let h = imap_harness().await;
    h.imap
        .deliver_flagged("INBOX", &message("a", "Kites", ""), &[], days_ago(2));
    h.imap
        .deliver_flagged("Archive", &message("b", "Moss", ""), &[], days_ago(1));
    h.bootstrap().await;
    // Made elsewhere since the mailboxes were last listed.
    h.imap.add_mailbox("Projects", None);
    let ids = ["INBOX/1001/1", "Archive/1006/1"];
    let mut targets = Vec::new();
    for id in ids {
        let thread = h.thread_of(id).await.unwrap();
        targets.push(Target::thread(h.account_id, thread));
    }
    // The first run moves; the second is refused, and the listing that
    // would record the new mailbox fails too.
    let hold = h.imap.hold_next_move();
    let sync = std::sync::Arc::clone(&h.sync);
    let moving = tokio::spawn(async move {
        let to = TriageAction::MoveTo("Projects".into());
        sync.triage_all(&targets, &to, None).await
    });
    hold.reached().await;
    h.imap
        .fail_on("move", ImapError::Refused("NO no room".into()));
    h.imap.fail_on("list", ImapError::Network("reset".into()));
    hold.release();
    assert!(moving.await.unwrap().is_err());

    for id in ids {
        let at = h.location(id).await.unwrap();
        let (mailbox, _) = at.split_once('/').unwrap();
        assert_eq!(
            h.stored(id).await.unwrap().held.mailboxes,
            [mailbox],
            "{id} sits in the store where it sits on the server"
        );
    }
}

#[tokio::test]
async fn with_move_but_no_uidplus_the_new_place_is_found_by_message_id() {
    let (h, thread) = one_message_on(offering(|c| c.uidplus = false)).await;

    archive(&h, &thread).await;

    assert_eq!(
        h.location("INBOX/1001/1").await.as_deref(),
        Some("Archive/1006/1")
    );
}

#[tokio::test]
async fn a_move_whose_search_failed_searches_again_without_moving_again() {
    let (h, thread) = one_message_on(offering(|c| c.uidplus = false)).await;
    h.imap
        .fail_on("search Archive", ImapError::Network("reset".into()));

    archive(&h, &thread).await;

    assert_eq!(h.imap.calls_to("move"), 1);
    assert_eq!(
        h.location("INBOX/1001/1").await.as_deref(),
        Some("Archive/1006/1")
    );
}

/// A server without MOVE, such as hMailServer or Courier: the copy is
/// answered, then the connection drops before the mark.
#[tokio::test]
async fn a_move_cut_off_after_its_copy_does_not_copy_the_message_again() {
    let (h, thread) = one_message_on(offering(|c| c.moves = false)).await;
    h.imap
        .fail_on("store INBOX", ImapError::Network("reset".into()));

    archive(&h, &thread).await;

    assert_eq!(undeleted(&h, "Archive").await, [1], "one copy in Archive");
    assert!(undeleted(&h, "INBOX").await.is_empty());
    assert_eq!(
        h.location("INBOX/1001/1").await.as_deref(),
        Some("Archive/1006/1")
    );
}

/// The connection drops before the copy, and Archive already holds another
/// message with the same Message-ID. It is no copy of this one, so the
/// retry must copy before it takes the message out of the Inbox.
#[tokio::test]
async fn a_message_already_in_archive_does_not_pass_for_the_copy_of_a_cut_off_move() {
    let imap = offering(|c| c.moves = false);
    imap.deliver_flagged("Archive", &message("a", "Older", ""), &[], days_ago(3));
    let (h, thread) = one_message_on(imap).await;
    h.imap.fail_on("copy", ImapError::Network("reset".into()));

    archive(&h, &thread).await;

    assert_eq!(
        undeleted(&h, "Archive").await,
        [1, 2],
        "the message arrived"
    );
    assert!(undeleted(&h, "INBOX").await.is_empty());
}

/// The server moved the message and the answer was lost, so the retry
/// finds nothing in the source. The stored message must still follow.
#[tokio::test]
async fn a_move_whose_answer_was_lost_keeps_the_stored_message_with_it() {
    let (h, thread) = one_message_on(FakeImap::new()).await;
    h.imap
        .lose_answer_of("move", ImapError::Network("reset".into()));

    archive(&h, &thread).await;

    assert_eq!(
        h.location("INBOX/1001/1").await.as_deref(),
        Some("Archive/1006/1")
    );
}

/// The connection drops before the MOVE, and Archive already holds another
/// message with the same Message-ID. The message is still in the Inbox, so
/// the retry moves it rather than take the older one for it.
#[tokio::test]
async fn a_message_already_in_archive_does_not_pass_for_a_move_that_never_ran() {
    let imap = FakeImap::new();
    imap.deliver_flagged("Archive", &message("a", "Older", ""), &[], days_ago(3));
    let (h, thread) = one_message_on(imap).await;
    h.imap.fail_on("move", ImapError::Network("reset".into()));

    archive(&h, &thread).await;

    assert_eq!(undeleted(&h, "Archive").await, [1, 2]);
    assert!(undeleted(&h, "INBOX").await.is_empty());
    assert_eq!(
        h.location("INBOX/1001/1").await.as_deref(),
        Some("Archive/1006/2")
    );
}

/// A message that reached the person twice carries one Message-ID in two
/// UIDs. Each copy must find its own new place.
#[tokio::test]
async fn two_copies_of_one_message_moved_without_uidplus_each_find_their_place() {
    let imap = offering(|c| c.uidplus = false);
    imap.deliver_flagged("INBOX", &message("a", "Kites", ""), &[], days_ago(2));
    imap.deliver_flagged("INBOX", &message("a", "Kites", ""), &[], days_ago(1));
    let h = imap_harness_on(imap, fake_settings()).await;
    h.bootstrap().await;
    let thread = h.thread_of("INBOX/1001/1").await.expect("threaded");

    archive(&h, &thread).await;

    let mut places = vec![
        h.location("INBOX/1001/1").await,
        h.location("INBOX/1001/2").await,
    ];
    places.sort();
    assert_eq!(
        places,
        [
            Some("Archive/1006/1".to_string()),
            Some("Archive/1006/2".to_string())
        ]
    );
}

/// `<1@host>` must not find `<11@host>` moved beside it.
#[tokio::test]
async fn a_message_id_that_is_the_start_of_another_does_not_take_its_place() {
    let imap = offering(|c| c.uidplus = false);
    imap.deliver_flagged("INBOX", &message("1", "One", ""), &[], days_ago(2));
    imap.deliver_flagged("Archive", &message("11", "Eleven", ""), &[], days_ago(1));
    let h = imap_harness_on(imap, fake_settings()).await;
    h.bootstrap().await;
    let thread = h.thread_of("INBOX/1001/1").await.expect("threaded");

    archive(&h, &thread).await;

    // The new copy of "1" is UID 2 in Archive, after "11" at UID 1.
    assert_eq!(
        h.location("INBOX/1001/1").await.as_deref(),
        Some("Archive/1006/2")
    );
}

/// Courier, and Dovecot set up like it, keep every folder under INBOX and
/// refuse a CREATE of any other top-level name.
#[tokio::test]
async fn archiving_on_a_server_that_keeps_every_folder_under_inbox_makes_inbox_dot_archive() {
    let imap = FakeImap::new();
    imap.deliver_flagged("INBOX", &message("a", "Kites", ""), &[], days_ago(1));
    imap.with(|s| {
        s.delimiter = '.';
        s.folders_under_inbox = true;
        s.mailboxes.remove("Archive");
        let others: Vec<String> = s
            .mailboxes
            .keys()
            .filter(|name| name.as_str() != "INBOX")
            .cloned()
            .collect();
        for name in others {
            if let Some(folder) = s.mailboxes.remove(&name) {
                s.mailboxes.insert(format!("INBOX.{name}"), folder);
            }
        }
    });
    let h = imap_harness_on(imap, fake_settings()).await;
    h.bootstrap().await;
    let thread = h.thread_of("INBOX/1001/1").await.expect("threaded");

    archive(&h, &thread).await;

    assert_eq!(h.imap.messages_in("INBOX.Archive").len(), 1);
}

#[tokio::test]
async fn with_uidplus_but_no_move_only_the_copied_message_is_expunged() {
    let imap = offering(|c| c.moves = false);
    let (h, thread) = one_message_on(imap).await;
    // Another client marked this one deleted and left it for later.
    h.imap.deliver_flagged(
        "INBOX",
        &message("b", "Moss", ""),
        &["\\Deleted"],
        days_ago(1),
    );

    archive(&h, &thread).await;

    assert_eq!(h.imap.search("INBOX", "ALL").await.unwrap(), [2]);
    assert_eq!(
        h.location("INBOX/1001/1").await.as_deref(),
        Some("Archive/1006/1")
    );
}

#[tokio::test]
async fn with_neither_the_old_copy_stays_marked_and_the_message_shows_once() {
    let imap = offering(|c| {
        c.moves = false;
        c.uidplus = false;
    });
    let (h, thread) = one_message_on(imap).await;

    archive(&h, &thread).await;

    assert_eq!(h.imap.search("INBOX", "ALL").await.unwrap(), [1]);
    assert!(undeleted(&h, "INBOX").await.is_empty());
    assert_eq!(
        h.location("INBOX/1001/1").await.as_deref(),
        Some("Archive/1006/1")
    );
    h.sync.incremental().await.unwrap();
    assert_eq!(h.ids().await, ["INBOX/1001/1"]);
}

#[tokio::test]
async fn a_moved_message_keeps_its_id_body_and_news_after_the_feed_runs() {
    let (h, thread) = one_message_on(FakeImap::new()).await;
    h.sync.body("INBOX/1001/1").await.unwrap();

    archive(&h, &thread).await;
    h.sync.incremental().await.unwrap();

    assert_eq!(
        h.ids().await,
        ["INBOX/1001/1"],
        "the old copy's expunge deletes nothing"
    );
    let account_id = h.account_id;
    let cached =
        h.db.read(move |c| bodies::peek_body(c, account_id, "INBOX/1001/1"))
            .await
            .unwrap();
    assert!(cached.is_some());
    h.imap.set_flags("Archive", 1, &["\\Flagged"]);
    h.sync.incremental().await.unwrap();
    assert!(h.stored("INBOX/1001/1").await.unwrap().is_flagged());
}

#[tokio::test]
async fn undo_brings_the_message_back_to_the_inbox_under_the_same_id() {
    let (h, thread) = one_message_on(FakeImap::new()).await;
    let target = Target::thread(h.account_id, &thread);
    let applied = h
        .sync
        .triage_all(std::slice::from_ref(&target), &TriageAction::Archive, None)
        .await
        .unwrap();

    h.sync
        .change_all(&[target], &crate::ops::undo_ops(&applied[0]), "Undo", None)
        .await
        .unwrap();

    assert_eq!(undeleted(&h, "INBOX").await, [2]);
    assert_eq!(
        h.location("INBOX/1001/1").await.as_deref(),
        Some("INBOX/1001/2")
    );
    assert_eq!(
        h.stored("INBOX/1001/1").await.unwrap().held.mailboxes,
        ["INBOX"]
    );
}

#[tokio::test]
async fn keywords_the_server_refuses_stay_on_this_computer() {
    let imap = FakeImap::new();
    imap.with(|s| {
        if let Some(inbox) = s.mailboxes.get_mut("INBOX") {
            inbox.permanent_flags = ["\\Seen", "\\Flagged", "\\Answered", "\\Draft", "\\Deleted"]
                .map(String::from)
                .to_vec();
        }
    });
    let (h, thread) = one_message_on(imap).await;
    assert!(
        !h.sync
            .services()
            .capabilities()
            .keywords
            .contains(&"$muted")
    );

    h.sync
        .triage_thread(&thread, &TriageAction::Mute)
        .await
        .unwrap();

    assert!(h.stored("INBOX/1001/1").await.unwrap().is_muted());
    let account_id = h.account_id;
    let local: bool =
        h.db.read(move |c| {
            Ok(c.query_row(
                "SELECT local FROM message_keywords \
                 WHERE account_id = ?1 AND message_id = 'INBOX/1001/1' AND keyword = '$muted'",
                [account_id],
                |row| row.get(0),
            )?)
        })
        .await
        .unwrap();
    assert!(local);
    let on_server = h
        .imap
        .flags("Archive", &UidSet::from_uids([1]), None)
        .await
        .unwrap();
    assert!(
        on_server[0]
            .flags
            .iter()
            .all(|f| !f.eq_ignore_ascii_case("$muted")),
        "the server never heard of it"
    );
    h.imap.set_flags("Archive", 1, &["\\Seen"]);
    h.sync.incremental().await.unwrap();
    assert!(
        h.stored("INBOX/1001/1").await.unwrap().is_muted(),
        "a sync leaves it alone"
    );
}

#[tokio::test]
async fn a_mute_right_after_a_restart_reaches_a_server_that_stores_it() {
    let (h, thread) = one_message_on(FakeImap::new()).await;
    let sync = h.restarted();

    sync.triage_thread(&thread, &TriageAction::Mute)
        .await
        .unwrap();
    h.imap.remote_flag("Archive", 1, "\\Seen", true);
    sync.incremental().await.unwrap();

    let flags = h.imap.message("Archive", 1).unwrap().flags;
    assert!(
        flags.iter().any(|f| f.eq_ignore_ascii_case("$muted")),
        "{flags:?}"
    );
    assert!(h.stored("INBOX/1001/1").await.unwrap().is_muted());
}

#[tokio::test]
async fn a_flag_report_leaves_a_keyword_kept_on_this_computer() {
    let (h, _) = one_message_on(FakeImap::new()).await;
    let account_id = h.account_id;
    h.db.write(move |c| {
        let id = "INBOX/1001/1".to_string();
        messages::apply(
            c,
            account_id,
            &[Change::of(&id, Membership::Keyword("$muted".into()), true)],
        )?;
        messages::mark_local(c, account_id, &[id], "$muted")
    })
    .await
    .unwrap();

    h.imap.remote_flag("INBOX", 1, "\\Seen", true);
    h.sync.incremental().await.unwrap();

    assert!(h.stored("INBOX/1001/1").await.unwrap().is_muted());
}

#[tokio::test]
async fn delete_forever_expunges_the_message() {
    let (h, thread) = one_message_on(FakeImap::new()).await;

    let erased = h
        .sync
        .erase_all(&[Target::thread(h.account_id, &thread)])
        .await
        .unwrap();

    assert!(erased[0].is_ok());
    assert!(h.imap.search("INBOX", "ALL").await.unwrap().is_empty());
    assert!(h.ids().await.is_empty());
}

/// Delete Forever reaches a message where it sits now, not where the app
/// first met it, as after a move to the Archive or the Trash.
#[tokio::test]
async fn delete_forever_expunges_a_message_the_app_moved() {
    let (h, thread) = one_message_on(FakeImap::new()).await;
    archive(&h, &thread).await;

    let erased = h
        .sync
        .erase_all(&[Target::thread(h.account_id, &thread)])
        .await
        .unwrap();

    assert!(erased[0].is_ok());
    assert!(
        undeleted(&h, "Archive").await.is_empty(),
        "the message left the server"
    );
    assert!(h.ids().await.is_empty());
}

/// The server took the move; a failure afterwards to list the Archive it
/// made is no failure of the archive, which happened.
#[tokio::test]
async fn an_archive_the_server_took_succeeds_when_listing_the_new_archive_fails() {
    let h = imap_harness().await;
    h.imap.delete("Archive").await.unwrap();
    h.imap
        .deliver_flagged("INBOX", &message("a", "Kites", ""), &[], days_ago(2));
    h.bootstrap().await;
    let thread = h.thread_of("INBOX/1001/1").await.unwrap();
    let before = h.imap.calls_to("list");
    // The move lists the mailboxes once after it makes the Archive; the
    // second listing is the one that records the new Archive.
    h.imap
        .fail_on_later("list", 1, ImapError::Network("dropped".into()));

    let archived = h.sync.triage_thread(&thread, &TriageAction::Archive).await;

    assert!(
        h.imap.calls_to("list") > before,
        "the new Archive was listed"
    );
    assert!(archived.is_ok(), "{archived:?}");
    assert!(
        h.imap.search("INBOX", "ALL").await.unwrap().is_empty(),
        "the server moved it"
    );
}

#[tokio::test]
async fn archiving_on_a_server_without_an_archive_makes_one_once() {
    let h = imap_harness().await;
    h.imap.delete("Archive").await.unwrap();
    h.imap
        .deliver_flagged("INBOX", &message("a", "Kites", ""), &[], days_ago(2));
    h.imap
        .deliver_flagged("INBOX", &message("b", "Moss", ""), &[], days_ago(1));
    h.bootstrap().await;

    for id in ["INBOX/1001/1", "INBOX/1001/2"] {
        let thread = h.thread_of(id).await.unwrap();
        archive(&h, &thread).await;
    }

    let listed = h.imap.list().await.unwrap();
    assert_eq!(listed.iter().filter(|l| l.name == "Archive").count(), 1);
    assert_eq!(undeleted(&h, "Archive").await, [1, 2]);
    let account_id = h.account_id;
    let stored =
        h.db.read(move |c| mailboxes::listed(c, account_id))
            .await
            .unwrap();
    assert!(
        stored
            .iter()
            .any(|m| m.id == "Archive" && m.role == Some(Role::Archive))
    );
    assert_eq!(
        h.sync.services().mail.set_of("Archive"),
        MailSet::Role(Role::Archive)
    );
    let made: Vec<String> = h
        .drain()
        .into_iter()
        .filter_map(|event| match event {
            ChangeEvent::ArchiveMade { name, .. } => Some(name),
            _ => None,
        })
        .collect();
    assert_eq!(made, ["Archive"], "said once, for the first archive only");
}

/// A failure toast names a folder as the person reads it, not by the
/// server's raw wire name, which is modified UTF-7.
#[tokio::test]
async fn a_failed_move_names_the_folder_its_person_reads() {
    let imap = FakeImap::new();
    // Modified UTF-7 for "Entwürfe".
    imap.add_mailbox("Entw&APw-rfe", None);
    imap.deliver_flagged("INBOX", &message("a", "Kites", ""), &[], days_ago(1));
    let h = imap_harness_on(imap, fake_settings()).await;
    h.bootstrap().await;
    h.sync.refresh_labels().await.unwrap();
    let thread = h.thread_of("INBOX/1001/1").await.expect("threaded");

    h.imap
        .fail_on("move", ImapError::Refused("NO no room".into()));
    let err = h
        .sync
        .triage_thread(&thread, &TriageAction::MoveTo("Entw&APw-rfe".into()))
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        crate::SyncError::Backend(BackendError::Refused(_))
    ));

    let told: Vec<String> = h
        .drain()
        .into_iter()
        .filter_map(|e| match e {
            ChangeEvent::WriteFailed { message, .. } => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(told.len(), 1);
    assert!(told[0].contains("Entwürfe"), "{}", told[0]);
    assert!(!told[0].contains("&APw-"), "{}", told[0]);
}

#[tokio::test]
async fn empty_trash_lists_old_unsynced_mail_and_keeps_the_sent_reply() {
    let imap = FakeImap::new();
    imap.deliver_flagged(
        "Trash",
        &raw_message("old", "Kites", days_ago(400), None),
        &[],
        days_ago(400),
    );
    imap.deliver_flagged(
        "Sent",
        &raw_message("reply", "Re: Kites", days_ago(1), Some("old")),
        &[],
        days_ago(1),
    );
    let h = imap_harness_on(imap, fake_settings()).await;
    h.bootstrap().await;
    let result = h
        .sync
        .empty_role(mailrs_domain::Role::Trash, |_| {})
        .await
        .unwrap();
    assert!(
        matches!(result, crate::Permitted::Done(outcome) if outcome.deleted == 1 && outcome.failed == 0)
    );
    assert!(undeleted(&h, "Trash").await.is_empty());
    assert_eq!(undeleted(&h, "Sent").await.len(), 1);
}

#[tokio::test]
async fn empty_trash_resolves_a_message_moved_there_from_the_inbox() {
    let (h, thread) = one_message_on(FakeImap::new()).await;
    h.sync
        .triage_thread(&thread, &TriageAction::Trash)
        .await
        .unwrap();
    let result = h
        .sync
        .empty_role(mailrs_domain::Role::Trash, |_| {})
        .await
        .unwrap();
    assert!(
        matches!(result, crate::Permitted::Done(outcome) if outcome.deleted == 1 && outcome.failed == 0)
    );
    assert!(undeleted(&h, "Trash").await.is_empty());
    assert!(h.ids().await.is_empty());
}
