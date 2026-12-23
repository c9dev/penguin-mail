//! Run Rule Now and Run All Rules Now: each kind of rule through the one
//! matcher, stop-processing, the preview's counts, apply and undo, the
//! rules that cannot run, and POP3 mail that never leaves the store.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use mailrs_domain::{
    Address, Filter, FilterAction, FilterCriteria, MailSet, MessageMeta, Role, Target,
};
use mailrs_graph::{EmailAddress, MessageRule, Recipient, RuleActions, RulePredicates};
use mailrs_sieve::script::{self, Extensions, Script};

use crate::fake::{FakePop3, meta, pop3_mail};
use crate::rules::RulesEngine;
use crate::rules::run_now::{Progress, Unavailable, route, unavailable};
use crate::services::local::LocalRules;
use crate::tests::microsoft::outlook;
use crate::tests::pop3::pop3_harness;
use crate::tests::{Connected, harness, imap_harness, meta_for_rules};
use crate::{MailActions, OneClick, RulesService};

fn ann() -> MessageMeta {
    MessageMeta {
        from: Some(Address {
            name: Some("Ann".into()),
            email: "ann@example.com".into(),
        }),
        subject: "Invoice".into(),
        roles: vec![Role::Inbox],
        ..meta_for_rules()
    }
}

fn from(address: &str) -> FilterCriteria {
    FilterCriteria {
        from: Some(address.into()),
        ..FilterCriteria::default()
    }
}

fn archive(criteria: FilterCriteria) -> Filter {
    Filter {
        criteria,
        action: FilterAction {
            remove: vec![MailSet::Role(Role::Inbox)],
            ..FilterAction::default()
        },
        ..Filter::default()
    }
}

fn hits(rules: &[Filter], meta: &MessageMeta) -> Vec<usize> {
    let pairs: Vec<(&Filter, bool)> = rules
        .iter()
        .map(|r| (r, r.action.remove.contains(&MailSet::Role(Role::Inbox))))
        .collect();
    route(false, &pairs, meta, None).0
}

fn recipient(address: &str) -> Recipient {
    Recipient {
        email_address: EmailAddress {
            name: None,
            address: Some(address.into()),
        },
    }
}

fn graph_rule(id: &str, sequence: u32, from: &str, stop: bool, tag: &str) -> MessageRule {
    MessageRule {
        id: id.into(),
        sequence,
        is_enabled: true,
        conditions: Some(RulePredicates {
            from_addresses: vec![recipient(from)],
            ..RulePredicates::default()
        }),
        actions: Some(RuleActions {
            assign_categories: vec![tag.into()],
            stop_processing_rules: Some(stop),
            ..RuleActions::default()
        }),
        ..MessageRule::default()
    }
}

#[tokio::test]
async fn every_kind_of_rule_matches_through_the_same_matcher() {
    // Outlook: read through the adapter from Graph's own shape.
    let h = outlook().await;
    h.fake.with(|s| {
        s.rules
            .push(graph_rule("r1", 1, "ann@example.com", false, "Blue"))
    });
    let graph = h
        .sync
        .services()
        .rules
        .clone()
        .unwrap()
        .filters()
        .await
        .unwrap();
    // Gmail: a filter as the API sends it.
    let gmail: mailrs_gmail::model::GmailFilter = serde_json::from_str(
        r#"{"id":"f1","criteria":{"from":"ann@example.com"},"action":{"removeLabelIds":["INBOX"]}}"#,
    )
    .unwrap();
    // Sieve: the script the app writes, read back.
    let script_text = script::write(
        &Script {
            rules: vec![archive(from("ann@example.com"))],
            ..Script::default()
        },
        "me@example.com",
        &|set| match set {
            MailSet::Role(Role::Archive) => Some("Archive".into()),
            _ => None,
        },
        &Extensions::parse("fileinto vacation"),
    )
    .unwrap();
    let sieve = script::read(&script_text).rules;
    let local = vec![archive(from("ann@example.com"))];
    for (kind, rules) in [
        ("graph", graph),
        ("gmail", vec![gmail.into_filter()]),
        ("sieve", sieve),
        ("local", local),
    ] {
        assert_eq!(rules.len(), 1, "{kind}");
        assert_eq!(hits(&rules, &ann()), [0], "{kind} matches Ann");
        let bob = MessageMeta {
            from: Some(Address {
                name: None,
                email: "bob@example.com".into(),
            }),
            ..ann()
        };
        assert!(hits(&rules, &bob).is_empty(), "{kind} leaves Bob");
    }
}

#[tokio::test]
async fn outlook_s_stop_processing_ends_the_pass_in_sequence_order() {
    let h = outlook().await;
    // Listed out of order: the sequence number decides.
    h.fake.with(|s| {
        s.rules
            .push(graph_rule("later", 2, "ann@example.com", false, "Red"));
        s.rules
            .push(graph_rule("first", 1, "ann@example.com", true, "Blue"));
    });
    let mut rules = h
        .sync
        .services()
        .rules
        .clone()
        .unwrap()
        .filters()
        .await
        .unwrap();
    assert_eq!(rules[0].id.as_deref(), Some("first"));
    assert!(rules[0].stop_processing && !rules[1].stop_processing);
    assert_eq!(hits(&rules, &ann()), [0], "the second rule never sees it");
    rules[0].stop_processing = false;
    assert_eq!(hits(&rules, &ann()), [0, 1]);
}

#[test]
fn a_stop_after_a_match_that_changes_nothing_still_stops() {
    let read_ann = MessageMeta {
        held: mailrs_domain::Memberships {
            keywords: vec![mailrs_domain::mailbox::keyword::SEEN.into()],
            ..Default::default()
        },
        ..ann()
    };
    let mark_read = |stop| Filter {
        criteria: from("ann@example.com"),
        action: FilterAction {
            remove: vec![MailSet::Unseen],
            ..FilterAction::default()
        },
        stop_processing: stop,
        ..Filter::default()
    };
    let star = Filter {
        criteria: from("ann@example.com"),
        action: FilterAction {
            add: vec![MailSet::flagged()],
            ..FilterAction::default()
        },
        ..Filter::default()
    };
    assert!(
        hits(&[mark_read(true), star.clone()], &read_ann).is_empty(),
        "the stopping rule matched, so the star rule is never reached"
    );
    assert_eq!(hits(&[mark_read(false), star], &read_ann), [1]);
}

#[test]
fn a_rule_that_takes_mail_out_of_the_folder_ends_its_pass() {
    let rules = [
        archive(from("ann@example.com")),
        Filter {
            criteria: from("ann@example.com"),
            action: FilterAction {
                add: vec![MailSet::flagged()],
                ..FilterAction::default()
            },
            ..Filter::default()
        },
    ];
    assert_eq!(hits(&rules, &ann()), [0]);
}

#[test]
fn a_second_rule_asking_for_what_the_first_did_changes_nothing() {
    let star = |who: &str| Filter {
        criteria: from(who),
        action: FilterAction {
            add: vec![MailSet::flagged()],
            ..FilterAction::default()
        },
        ..Filter::default()
    };
    let rules = [star("ann@"), star("example.com")];
    assert_eq!(hits(&rules, &ann()), [0]);
}

#[test]
fn word_rules_skip_mail_whose_text_is_not_stored_and_count_it() {
    let words = archive(FilterCriteria {
        query: Some("receipt".into()),
        ..FilterCriteria::default()
    });
    let pair = [(&words, true)];
    assert_eq!(route(false, &pair, &ann(), None), (vec![], true));
    assert_eq!(
        route(false, &pair, &ann(), Some("Your receipt")),
        (vec![0], false)
    );
}

#[test]
fn a_rule_the_matcher_cannot_check_exactly_is_unavailable() {
    let words = |q: &str| {
        archive(FilterCriteria {
            query: Some(q.into()),
            ..FilterCriteria::default()
        })
    };
    assert_eq!(unavailable(&words("receipt"), true), None);
    assert_eq!(unavailable(&words("\"has:drive\" receipt"), true), None);
    for operator in [
        "has:drive",
        "a OR b",
        "-spam",
        "{a b}",
        "label:work",
        "a AND b",
    ] {
        assert_eq!(
            unavailable(&words(operator), true),
            Some(Unavailable::Operators),
            "{operator}"
        );
    }
    let mut negated = archive(from("ann@"));
    negated.criteria.negated_query = Some("from:bob".into());
    assert_eq!(unavailable(&negated, true), Some(Unavailable::Operators));
    // Mail with one of the words alone is mail Gmail leaves out.
    for (words, runs) in [
        ("invoice receipt", false),
        ("\"due today\" receipt", false),
        ("receipt", true),
        ("\"due today\"", true),
    ] {
        negated.criteria.negated_query = Some(words.into());
        assert_eq!(unavailable(&negated, true).is_none(), runs, "{words}");
        // Elsewhere the words are one phrase when mail arrives, and here too.
        assert_eq!(unavailable(&negated, false), None, "{words}");
    }
    let mut forwards = archive(from("ann@"));
    forwards.action.forward = Some("you@example.com".into());
    assert_eq!(unavailable(&forwards, true), Some(Unavailable::Forwards));
    let mut read_only = archive(from("ann@"));
    read_only.read_only = true;
    assert_eq!(unavailable(&read_only, true), Some(Unavailable::Unreadable));
    let mut off = archive(from("ann@"));
    off.off = true;
    assert_eq!(unavailable(&off, true), Some(Unavailable::Off));
}

/// Gmail leaves "Wholesale" alone when a filter asks for "sale".
#[tokio::test]
async fn a_gmail_account_s_rules_compare_whole_words() {
    let h = harness().await;
    for (id, subject) in [("a", "Wholesale list"), ("b", "Sale today")] {
        h.fake.seed(MessageMeta {
            subject: subject.into(),
            ..meta(id, id, crate::now_millis(), &["INBOX"])
        });
    }
    h.bootstrap_all().await;
    let accounts = Arc::new(Connected([(h.account_id, Arc::clone(&h.sync))].into()));
    let actions = Arc::new(MailActions::new(
        Arc::clone(&accounts),
        h.db.clone(),
        OneClick::Fake(Arc::default()),
    ));
    let engine = RulesEngine::new(accounts, h.db.clone(), actions);
    let rule = archive(FilterCriteria {
        subject: Some("sale".into()),
        ..FilterCriteria::default()
    });
    let inbox = MailSet::Role(Role::Inbox);
    let plan = engine
        .plan(h.account_id, &[rule], &inbox, &Progress::default())
        .await
        .unwrap();
    let found: Vec<&str> = plan.rules[0]
        .targets
        .iter()
        .filter_map(|t| t.message_id.as_deref())
        .collect();
    assert_eq!(found, ["b"]);
}

fn letter(n: u32, from: &str) -> Vec<u8> {
    format!("From: {from}\r\nTo: me@example.com\r\nSubject: Note {n}\r\nMessage-ID: <n{n}@example.com>\r\n\r\nHi.\r\n")
        .into_bytes()
}

#[tokio::test]
async fn the_preview_writes_nothing_and_apply_then_undo_puts_it_back() {
    let h = imap_harness().await;
    let at = crate::now_millis() - 7_200_000;
    for n in 0..3 {
        h.imap
            .deliver("INBOX", letter(n, "news@example.com"), at + i64::from(n));
    }
    h.imap
        .deliver("INBOX", letter(9, "ann@example.com"), at + 9);
    h.bootstrap().await;
    let accounts = Arc::new(Connected([(h.account_id, Arc::clone(&h.sync))].into()));
    let actions = Arc::new(MailActions::new(
        Arc::clone(&accounts),
        h.db.clone(),
        OneClick::Fake(Arc::default()),
    ));
    let engine = RulesEngine::new(accounts, h.db.clone(), actions);
    let local = LocalRules::new(h.db.clone(), h.account_id);
    let mut unavailable = archive(FilterCriteria {
        query: Some("a OR b".into()),
        ..FilterCriteria::default()
    });
    unavailable.id = Some("x".into());
    let rule = local
        .create_filter(&archive(from("news@example.com")))
        .await
        .unwrap();
    let inbox = MailSet::Role(Role::Inbox);
    let progress = Progress::default();
    let rules = [rule.clone(), unavailable];
    let plan = engine
        .plan(h.account_id, &rules, &inbox, &progress)
        .await
        .unwrap();
    assert_eq!(plan.rules.len(), 1);
    assert_eq!(plan.rules[0].targets.len(), 3);
    assert_eq!((plan.changes(), plan.left_out), (3, 1));
    assert_eq!(progress.total.load(Ordering::Relaxed), 4);
    assert_eq!(
        h.imap.messages_in("INBOX").len(),
        4,
        "a preview moves nothing"
    );

    let done = engine.apply(&plan, &progress).await;
    assert_eq!((done.changed, done.failed), (3, 0), "{done:?}");
    assert_eq!(h.imap.messages_in("INBOX").len(), 1);
    let again = engine
        .plan(h.account_id, &rules, &inbox, &Progress::default())
        .await
        .unwrap();
    assert_eq!(again.changes(), 0, "a second run has nothing left to do");

    let undone = engine.undo(&done.recorded).await;
    assert_eq!(
        (undone.restored, undone.left_alone, undone.missing),
        (3, 0, 0)
    );
    assert_eq!(h.imap.messages_in("INBOX").len(), 4);
}

#[tokio::test]
async fn a_cancel_stops_the_preview_and_the_run_between_batches() {
    let h = imap_harness().await;
    h.imap.deliver(
        "INBOX",
        letter(1, "news@example.com"),
        crate::now_millis() - 7_200_000,
    );
    h.bootstrap().await;
    let accounts = Arc::new(Connected([(h.account_id, Arc::clone(&h.sync))].into()));
    let actions = Arc::new(MailActions::new(
        Arc::clone(&accounts),
        h.db.clone(),
        OneClick::Fake(Arc::default()),
    ));
    let engine = RulesEngine::new(accounts, h.db.clone(), actions);
    let rules = [archive(from("news@example.com"))];
    let inbox = MailSet::Role(Role::Inbox);
    let stopped = Progress::default();
    stopped.cancel.store(true, Ordering::Relaxed);
    let plan = engine
        .plan(h.account_id, &rules, &inbox, &stopped)
        .await
        .unwrap();
    assert!(plan.cancelled);
    let live = engine
        .plan(h.account_id, &rules, &inbox, &Progress::default())
        .await
        .unwrap();
    let done = engine.apply(&live, &stopped).await;
    assert!(done.cancelled);
    assert_eq!(done.changed, 0);
    assert_eq!(h.imap.messages_in("INBOX").len(), 1, "nothing ran");
}

#[tokio::test]
async fn a_delete_rule_on_pop3_moves_mail_to_trash_and_keeps_the_only_copy() {
    let h = pop3_harness(FakePop3::default(), mailrs_domain::RemoveSetting::Never).await;
    let id = h
        .keep("u1", &pop3_mail(1), "inbox", crate::now_millis())
        .await;
    let accounts = Arc::new(Connected([(h.account_id, Arc::clone(&h.sync))].into()));
    let actions = Arc::new(MailActions::new(
        Arc::clone(&accounts),
        h.db.clone(),
        OneClick::Fake(Arc::default()),
    ));
    let engine = RulesEngine::new(accounts, h.db.clone(), actions);
    let rules = [Filter::block("ana@example.org")];
    let progress = Progress::default();
    let inbox = MailSet::Role(Role::Inbox);
    let plan = engine
        .plan(h.account_id, &rules, &inbox, &progress)
        .await
        .unwrap();
    assert_eq!(
        plan.rules[0].targets,
        [Target {
            account_id: h.account_id,
            thread_id: h.thread_of(&id).await,
            message_id: Some(id.clone()),
        }]
    );
    let done = engine.apply(&plan, &progress).await;
    assert_eq!(done.changed, 1, "{done:?}");
    assert_eq!(
        h.ids_in(MailSet::Role(Role::Trash)).await,
        std::slice::from_ref(&id),
        "the message sits in the Trash, still stored"
    );
    assert!(h.ids_in(inbox).await.is_empty());
    assert_eq!(h.fake.connects(), 0, "no server was asked to delete it");
    assert!(h.fake.deleted().is_empty());
    let undone = engine.undo(&done.recorded).await;
    assert_eq!(undone.restored, 1);
    assert_eq!(h.ids_in(MailSet::Role(Role::Inbox)).await, [id]);
}
