//! Imported mail: kept once, never announced, gone with the place, written
//! out whole, and moved to an account and back.

use std::sync::Arc;

use mailrs_domain::{AccountId, ChangeEvent, MailSet, Target};
use mailrs_store::{Db, accounts, mailboxes, messages};

use super::carry::{Other, actions, held};
use super::{Connected, Harness, harness};
use crate::mailbox::{Loaded, Mailbox, Mailboxes, Scope, View};
use crate::{
    AccountServices, AccountSync, History, Imported, KeptImport, MailAction, MovedFrom,
    TriageAction, make_place,
};

struct Place {
    id: AccountId,
    sync: Arc<AccountSync>,
    events: async_channel::Receiver<ChangeEvent>,
}

async fn place(db: &Db) -> Place {
    let id = make_place(db).await.unwrap();
    assert_eq!(make_place(db).await.unwrap(), id, "one place at most");
    let (sender, events) = async_channel::unbounded();
    let sync = Arc::new(AccountSync::new(
        id,
        AccountServices::place(db.clone(), id),
        db.clone(),
        sender,
    ));
    Place { id, sync, events }
}

fn mail(folder: &[&str], message_id: &str, body: &str) -> Imported {
    Imported {
        folder: folder.iter().map(|f| f.to_string()).collect(),
        raw: format!(
            "From: Ann <ann@example.com>\r\nSubject: Old letter\r\n\
             Message-ID: <{message_id}>\r\n\r\n{body}\r\n"
        )
        .into_bytes(),
        ..Default::default()
    }
}

/// Each message's id, thread and mailbox name.
async fn filed(db: &Db, id: AccountId) -> Vec<(String, String, String)> {
    db.read(move |c| {
        let names = mailboxes::listed(c, id)?;
        Ok(mailrs_store::local_messages::filed(c, id)?
            .into_iter()
            .map(|(message, thread, mailbox)| {
                let name = names
                    .iter()
                    .find(|m| Some(&m.id) == mailbox.as_ref())
                    .map_or_else(String::new, |m| m.name.clone());
                (message, thread, name)
            })
            .collect())
    })
    .await
    .unwrap()
}

async fn rows(db: &Db, table: &'static str, id: AccountId) -> i64 {
    db.read(move |c| {
        Ok(c.query_row(
            &format!("SELECT count(*) FROM {table} WHERE account_id = ?1"),
            [id],
            |r| r.get(0),
        )?)
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn a_second_run_writes_nothing_twice_and_announces_no_new_mail() {
    let h = harness().await;
    let p = place(&h.db).await;
    let batch = vec![
        mail(&["Family"], "1@x", "one"),
        // The same Message-ID with other bytes is another message.
        mail(&["Family"], "1@x", "two"),
        // And the same bytes in another folder were two there too.
        mail(&["Work", "2019"], "1@x", "one"),
        mail(&["trash"], "2@x", "binned"),
    ];
    let first = p.sync.keep_imported(batch.clone()).await.unwrap();
    assert_eq!(first, [KeptImport::New; 4]);
    let kept = filed(&h.db, p.id).await;
    let again = p.sync.keep_imported(batch).await.unwrap();
    assert_eq!(again, [KeptImport::Already; 4]);
    assert_eq!(filed(&h.db, p.id).await, kept);
    let mut names: Vec<_> = kept.iter().map(|k| k.2.as_str()).collect();
    names.sort();
    assert_eq!(names, ["Family", "Family", "Trash", "Work/2019"]);
    while let Ok(event) = p.events.try_recv() {
        assert!(!matches!(event, ChangeEvent::NewMail { .. }), "{event:?}");
    }
}

#[tokio::test]
async fn removing_the_place_deletes_its_messages_and_their_bytes() {
    let h = harness().await;
    let p = place(&h.db).await;
    p.sync
        .keep_imported(vec![mail(&["Family"], "1@x", "one")])
        .await
        .unwrap();
    assert_eq!(rows(&h.db, "local_messages", p.id).await, 1);
    let id = p.id;
    h.db.write(move |c| accounts::delete_account(c, id))
        .await
        .unwrap();
    for table in ["messages", "local_messages", "mailboxes", "threads"] {
        assert_eq!(rows(&h.db, table, id).await, 0, "{table}");
    }
}

#[tokio::test]
async fn an_export_holds_every_message_and_writes_over_no_file() {
    let h = harness().await;
    let p = place(&h.db).await;
    p.sync
        .keep_imported(vec![
            mail(&["Family"], "1@x", "one"),
            mail(&["Family"], "2@x", "two"),
            mail(&["..", ".ssh"], "3@x", "three"),
        ])
        .await
        .unwrap();
    let out = tempfile::tempdir().unwrap();
    let folder = out.path().join("export");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("Family.mbox"), "mine").unwrap();
    p.sync.export_folders(&folder).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(folder.join("Family.mbox")).unwrap(),
        "mine"
    );
    let family = std::fs::read_to_string(folder.join("Family 2.mbox")).unwrap();
    assert!(family.contains("one") && family.contains("two"), "{family}");
    // A folder named `..` in the source stays inside the export.
    assert!(folder.join("_/ssh.mbox").is_file());
    assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 1);
}

fn gmail_side(h: &Harness, p: &Place) -> Other {
    Other::new(Arc::clone(&h.fake), Arc::clone(&p.sync))
}

#[tokio::test]
async fn a_message_moves_to_an_account_and_undo_brings_it_back() {
    let h = harness().await;
    h.bootstrap_all().await;
    let p = place(&h.db).await;
    p.sync
        .keep_imported(vec![mail(&["Family"], "1@x", "one")])
        .await
        .unwrap();
    let before = filed(&h.db, p.id).await;
    let (message, thread, _) = before[0].clone();
    let actions = actions(&h, &gmail_side(&h, &p));
    let family = {
        let id = p.id;
        h.db.read(move |c| mailboxes::listed(c, id))
            .await
            .unwrap()
            .into_iter()
            .find(|m| m.name == "Family")
            .unwrap()
            .id
    };
    let outcome = actions
        .run_from(
            &[Target::thread(p.id, thread.clone())],
            MailAction::MoveTo {
                at: Box::new(Mailbox::Label {
                    account_id: 1,
                    label_id: "Travel".into(),
                    name: "Travel".into(),
                }),
            },
            History::Record,
            &MovedFrom::one(p.id, MailSet::Mailbox(family)),
        )
        .await;
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert_eq!(held(&h.fake).len(), 1);
    assert_eq!(rows(&h.db, "messages", p.id).await, 0);
    let undone = actions.undo().await.expect("the carry was recorded");
    assert!(undone.outcome.failed.is_empty(), "{:?}", undone.outcome);
    assert!(held(&h.fake).is_empty());
    let after = filed(&h.db, p.id).await;
    assert_eq!(after, before, "{message}");
}

#[tokio::test]
async fn mail_out_of_the_trash_lands_in_the_archive() {
    let h = harness().await;
    let p = place(&h.db).await;
    p.sync
        .keep_imported(vec![mail(&["Trash"], "1@x", "one")])
        .await
        .unwrap();
    let (_, thread, _) = filed(&h.db, p.id).await[0].clone();
    let actions = actions(&h, &gmail_side(&h, &p));
    let outcome = actions
        .run(
            &[Target::thread(p.id, thread)],
            MailAction::Triage(TriageAction::Untrash),
            History::Record,
        )
        .await;
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert_eq!(filed(&h.db, p.id).await[0].2, "Archive");
}

#[tokio::test]
async fn imported_mail_cannot_be_dropped_into_from_an_account() {
    let h = harness().await;
    h.fake.seed(crate::fake::meta(
        "a",
        "t1",
        crate::now_millis(),
        &["INBOX"],
    ));
    h.bootstrap_all().await;
    let p = place(&h.db).await;
    let actions = actions(&h, &gmail_side(&h, &p));
    let outcome = actions
        .run_from(
            &[Target::thread(1, "t1")],
            MailAction::MoveTo {
                at: Box::new(Mailbox::Folder {
                    account_id: Some(p.id),
                    folder: mailrs_domain::Folder::Archive,
                }),
            },
            History::Record,
            &MovedFrom::one(1, MailSet::Role(mailrs_domain::Role::Inbox)),
        )
        .await;
    assert_eq!(outcome.failed.len(), 1);
    assert_eq!(held(&h.fake).len(), 1, "the original stays");
    assert!(
        h.db.read(move |c| messages::thread_id_of(c, 1, "a"))
            .await
            .unwrap()
            .is_some()
    );
}

impl Place {
    /// The id of the mailbox called `name`.
    async fn mailbox(&self, db: &Db, name: &'static str) -> String {
        let id = self.id;
        let held = db.read(move |c| mailboxes::listed(c, id)).await.unwrap();
        held.into_iter().find(|m| m.name == name).unwrap().id
    }

    /// The mailbox each message sits in, by name.
    async fn names(&self, db: &Db) -> Vec<String> {
        filed(db, self.id).await.into_iter().map(|m| m.2).collect()
    }
}

#[tokio::test]
async fn mail_moves_between_its_folders_and_is_erased_from_its_trash() {
    let h = harness().await;
    let p = place(&h.db).await;
    p.sync
        .keep_imported(vec![
            mail(&["Family"], "1@x", "one"),
            mail(&["Work"], "2@x", "two"),
        ])
        .await
        .unwrap();
    let kept = filed(&h.db, p.id).await;
    let target = |name: &str| {
        let thread = kept.iter().find(|m| m.2 == name).unwrap().1.clone();
        [Target::thread(p.id, thread)]
    };
    let (family, work) = (target("Family"), target("Work"));
    let actions = actions(&h, &gmail_side(&h, &p));
    let folder = p.mailbox(&h.db, "Work").await;
    let moved = MailAction::Triage(TriageAction::MoveTo(folder));
    let outcome = actions.run(&family, moved, History::Record).await;
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert_eq!(p.names(&h.db).await, ["Work", "Work"]);

    let trash = MailAction::Triage(TriageAction::Trash);
    actions.run(&family, trash.clone(), History::Record).await;
    let erased = actions.erase(&family).await.unwrap();
    assert!(matches!(erased, crate::Permitted::Done(o) if o.failed.is_empty()));
    assert_eq!(rows(&h.db, "local_messages", p.id).await, 1);

    actions.run(&work, trash, History::Record).await;
    actions.empty_trash(p.id).await.unwrap();
    assert_eq!(rows(&h.db, "local_messages", p.id).await, 0);
}

#[tokio::test]
async fn remind_me_and_mute_leave_imported_mail_in_its_folder() {
    let h = harness().await;
    let p = place(&h.db).await;
    p.sync
        .keep_imported(vec![mail(&["Family"], "1@x", "one")])
        .await
        .unwrap();
    let thread = filed(&h.db, p.id).await[0].1.clone();
    let target = [Target::thread(p.id, thread)];
    let actions = actions(&h, &gmail_side(&h, &p));
    let remind = MailAction::Remind { at: 1 };
    let outcome = actions.run(&target, remind.clone(), History::Record).await;
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    let outcome = actions
        .run(&target, MailAction::CancelReminder, History::Skip)
        .await;
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert_eq!(p.names(&h.db).await, ["Family"]);

    actions.run(&target, remind, History::Record).await;
    assert_eq!(p.names(&h.db).await, ["Family"]);
    assert_eq!(actions.return_due(2).await.unwrap().len(), 1);
    assert_eq!(p.names(&h.db).await, ["Family"]);
    assert!(actions.return_due(2).await.unwrap().is_empty());

    for muted in [true, false] {
        let mute = MailAction::Mute { muted };
        let outcome = actions.run(&target, mute, History::Record).await;
        assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
        assert_eq!(p.names(&h.db).await, ["Family"]);
    }
}

#[tokio::test]
async fn archive_from_a_search_leaves_trashed_imported_mail_in_the_trash() {
    let h = harness().await;
    let p = place(&h.db).await;
    // A reply in the Trash joins the conversation of the letter it answers.
    let mut reply = mail(&["Trash"], "2@x", "two");
    reply.raw = [
        &b"In-Reply-To: <1@x>\r\nReferences: <1@x>\r\n"[..],
        &reply.raw,
    ]
    .concat();
    p.sync
        .keep_imported(vec![mail(&["Family"], "1@x", "one"), reply])
        .await
        .unwrap();
    let kept = filed(&h.db, p.id).await;
    assert_eq!(kept[0].1, kept[1].1, "one conversation");
    let actions = actions(&h, &gmail_side(&h, &p));
    let target = [Target::thread(p.id, kept[0].1.clone())];
    let archive = MailAction::Triage(TriageAction::Archive);
    let outcome = actions.run(&target, archive, History::Record).await;
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    let mut names = p.names(&h.db).await;
    names.sort();
    assert_eq!(names, ["Archive", "Trash"]);
    let untrash = MailAction::Triage(TriageAction::Untrash);
    actions.run(&target, untrash, History::Record).await;
    assert_eq!(p.names(&h.db).await, ["Archive", "Archive"]);
}

#[tokio::test]
async fn old_imported_mail_is_not_pruned_and_a_search_finds_it() {
    let h = harness().await;
    let p = place(&h.db).await;
    let mut letter = mail(&["Family"], "1@x", "one");
    letter.date = Some(1_000_000_000_000);
    p.sync.keep_imported(vec![letter]).await.unwrap();
    let (mut next_poll, mut next_prune, mut stagger) = (
        tokio::time::Instant::now(),
        tokio::time::Instant::now(),
        std::time::Duration::ZERO,
    );
    crate::engine::tick(
        &p.sync,
        &mut next_poll,
        &mut next_prune,
        &mut stagger,
        &crate::EngineConfig::default(),
    )
    .await
    .unwrap();
    assert_eq!(p.names(&h.db).await, ["Family"]);

    let connected = std::collections::HashMap::from([(p.id, Arc::clone(&p.sync))]);
    let lists = Mailboxes::new(Arc::new(Connected(connected)), h.db.clone());
    let id = p.id;
    let accounts = h.db.read(accounts::list_accounts).await.unwrap();
    let search = Mailbox::Search {
        query: "Old letter".into(),
        account_id: Some(id),
    };
    let view = View {
        now: crate::now_millis(),
        ..View::default()
    };
    let listing = lists
        .list(
            &search,
            &Scope::of_mail_accounts(&accounts),
            &view,
            Loaded::default(),
        )
        .await
        .unwrap();
    assert_eq!(listing.rows.len(), 1, "{:?}", listing.notices);
}

#[tokio::test]
async fn a_batch_after_the_place_is_removed_writes_nothing() {
    let h = harness().await;
    let p = place(&h.db).await;
    let id = p.id;
    h.db.write(move |c| accounts::delete_account(c, id))
        .await
        .unwrap();
    let kept = p
        .sync
        .keep_imported(vec![mail(&["Family"], "1@x", "one")])
        .await;
    assert!(kept.is_err(), "{kept:?}");
    for table in ["messages", "local_messages", "mailboxes"] {
        assert_eq!(rows(&h.db, table, id).await, 0, "{table}");
    }
}

#[tokio::test]
async fn a_batch_that_holds_a_message_twice_keeps_it_once() {
    let h = harness().await;
    let p = place(&h.db).await;
    let one = mail(&["Family"], "1@x", "one");
    let kept = p.sync.keep_imported(vec![one.clone(), one]).await.unwrap();
    assert_eq!(kept, [KeptImport::New, KeptImport::Already]);
}

/// Moves the one message of `Family` to the account's `Travel`.
async fn carry_away(h: &Harness, p: &Place) -> crate::MailActions<Connected> {
    let (_, thread, _) = filed(&h.db, p.id).await[0].clone();
    let family = p.mailbox(&h.db, "Family").await;
    let actions = actions(h, &gmail_side(h, p));
    let outcome = actions
        .run_from(
            &[Target::thread(p.id, thread)],
            MailAction::MoveTo {
                at: Box::new(Mailbox::Label {
                    account_id: 1,
                    label_id: "Travel".into(),
                    name: "Travel".into(),
                }),
            },
            History::Record,
            &MovedFrom::one(p.id, MailSet::Mailbox(family)),
        )
        .await;
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    actions
}

#[tokio::test]
async fn undo_brings_mail_to_the_archive_when_its_folder_is_gone() {
    let h = harness().await;
    h.bootstrap_all().await;
    let p = place(&h.db).await;
    p.sync
        .keep_imported(vec![mail(&["Family"], "1@x", "one")])
        .await
        .unwrap();
    let actions = carry_away(&h, &p).await;
    let family = p.mailbox(&h.db, "Family").await;
    p.sync.delete_label(&family).await.unwrap();
    let undone = actions.undo().await.expect("the carry was recorded");
    assert!(undone.outcome.failed.is_empty(), "{:?}", undone.outcome);
    assert_eq!(p.names(&h.db).await, ["Archive"]);
}

#[tokio::test]
async fn undo_of_a_move_between_folders_keeps_the_mail_in_a_listed_one() {
    let h = harness().await;
    let p = place(&h.db).await;
    p.sync
        .keep_imported(vec![
            mail(&["Family"], "1@x", "one"),
            mail(&["Work"], "2@x", "two"),
        ])
        .await
        .unwrap();
    let kept = filed(&h.db, p.id).await;
    let thread = kept.iter().find(|m| m.2 == "Family").unwrap().1.clone();
    let actions = actions(&h, &gmail_side(&h, &p));
    let work = p.mailbox(&h.db, "Work").await;
    let family = p.mailbox(&h.db, "Family").await;
    let outcome = actions
        .run_from(
            &[Target::thread(p.id, thread)],
            MailAction::Triage(TriageAction::MoveTo(work)),
            History::Record,
            &MovedFrom::one(p.id, MailSet::Mailbox(family.clone())),
        )
        .await;
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    p.sync.delete_label(&family).await.unwrap();
    actions.undo().await;
    let names = p.names(&h.db).await;
    assert!(names.iter().all(|name| !name.is_empty()), "{names:?}");
}

/// Undo takes the copy off the server only once the mail that came home is
/// on disk. A reader on an older snapshot keeps it in the log past the
/// checkpoint's busy timeout of five seconds.
#[tokio::test]
async fn undo_leaves_the_server_copy_until_the_mail_is_on_disk() {
    let h = harness().await;
    h.bootstrap_all().await;
    let p = place(&h.db).await;
    p.sync
        .keep_imported(vec![mail(&["Family"], "1@x", "one")])
        .await
        .unwrap();
    let actions = carry_away(&h, &p).await;
    let reader = rusqlite::Connection::open(h._dir.path().join("mail.db")).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let _: i64 = reader
        .query_row("SELECT COUNT(*) FROM accounts", [], |row| row.get(0))
        .unwrap();
    let undone = actions.undo().await.expect("the carry was recorded");
    assert_eq!(held(&h.fake).len(), 1, "the server copy stays");
    assert_eq!(undone.outcome.failed.len(), 1);
    assert_eq!(p.names(&h.db).await, ["Family"]);
}

#[tokio::test]
async fn an_export_writes_names_any_system_takes() {
    let h = harness().await;
    for folders in [
        vec![vec!["X".to_string()], vec!["X.mbox".into(), "kid".into()]],
        vec![vec!["\u{1f600}".repeat(70)]],
        vec![vec!["\u{65e5}".repeat(200), "a".into()]],
        vec![
            vec!["CON".to_string()],
            vec!["com1.txt".into()],
            vec!["dot . ".into()],
        ],
    ] {
        let p = place(&h.db).await;
        let batch = folders
            .iter()
            .enumerate()
            .map(|(n, folder)| {
                let folder: Vec<&str> = folder.iter().map(String::as_str).collect();
                mail(&folder, &format!("{}{n}@x", folder[0].len()), "b")
            })
            .collect();
        p.sync.keep_imported(batch).await.unwrap();
        let out = tempfile::tempdir().unwrap();
        p.sync.export_folders(out.path()).await.unwrap();
        let mut left = vec![out.path().to_path_buf()];
        while let Some(dir) = left.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let name = entry.file_name().into_string().unwrap();
                assert!(name.len() <= 255, "{name}");
                let stem = name.split('.').next().unwrap().trim_end();
                for reserved in ["CON", "NUL", "COM1"] {
                    assert!(!stem.eq_ignore_ascii_case(reserved), "{name}");
                }
                assert!(!name.ends_with(['.', ' ']), "{name}");
                if entry.file_type().unwrap().is_dir() {
                    left.push(entry.path());
                }
            }
        }
        let id = p.id;
        h.db.write(move |c| accounts::delete_account(c, id))
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_reply_without_links_joins_the_nearest_mail_of_its_subject() {
    const DAY: i64 = 86_400_000;
    let h = harness().await;
    let p = place(&h.db).await;
    let sent = |subject: &str, id: &str, day: i64| Imported {
        folder: vec!["Old".into()],
        raw: format!("Subject: {subject}\r\nMessage-ID: <{id}@x>\r\n\r\n{id}\r\n").into_bytes(),
        date: Some(1_500_000_000_000 + day * DAY),
        ..Default::default()
    };
    let batch = vec![
        sent("Lunch", "early", 0),
        sent("Lunch", "late", 10),
        sent("Re: Lunch", "after-early", 2),
        sent("Re: Lunch", "before-late", 8),
        sent("Re: Lunch", "too-far", 90),
    ];
    p.sync.keep_imported(batch).await.unwrap();
    let mut threads: Vec<Vec<String>> =
        h.db.read(move |c| {
            let mut found = std::collections::BTreeMap::<String, Vec<String>>::new();
            let mut rows =
                c.prepare("SELECT thread_id, rfc822_msgid FROM messages ORDER BY date")?;
            for row in rows.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))? {
                let (thread, id) = row?;
                let id = id.trim_matches(['<', '>']).trim_end_matches("@x");
                found.entry(thread).or_default().push(id.to_string());
            }
            Ok(found.into_values().collect())
        })
        .await
        .unwrap();
    threads.sort();
    assert_eq!(
        threads,
        [
            vec!["before-late", "late"],
            vec!["early", "after-early"],
            vec!["too-far"]
        ]
    );
}
