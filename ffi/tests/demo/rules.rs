//! Rules through `PenguinMail`, against the demo core.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::{RuleFormInput, RuleSaved, RulesHandle, RulesHold, RulesLoad};

fn gmail(running: &mut Running) -> i64 {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.accounts())
        .unwrap()
        .iter()
        .find(|a| a.email.contains("example.com"))
        .expect("the demo's Gmail account")
        .id
}

fn open(running: &mut Running, id: i64) -> Arc<RulesHandle> {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.open_rules(id))
        .unwrap()
        .expect("a mail account opens its rules")
}

fn listed(running: &mut Running, rules: &Arc<RulesHandle>) -> mailrs_ffi::RulesPageData {
    let r = Arc::clone(rules);
    match running.wait(30, async move { r.load().await }).unwrap() {
        RulesLoad::List { page } => page,
        other => panic!("{other:?}"),
    }
}

fn from_ann() -> RuleFormInput {
    RuleFormInput {
        sender_mode: 1,
        from: "ann@example.com".into(),
        include_subdomains: false,
        to: String::new(),
        subject: String::new(),
        has_words: String::new(),
        not_words: String::new(),
        has_attachment: false,
        skip_inbox: false,
        mark_read: false,
        star: true,
        label: None,
        never_spam: false,
        trash: false,
    }
}

#[test]
fn the_demo_lists_adds_and_deletes_a_rule_in_words() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = gmail(&mut running);
        let rules = open(&mut running, id);
        let before = listed(&mut running, &rules);
        assert!(before.title.starts_with("Rules for "));
        let r = Arc::clone(&rules);
        let form = running
            .wait(30, async move { r.form(None, None).await })
            .unwrap()
            .expect("a new rule's form");
        assert_eq!(form.title, "New Rule");
        assert_eq!(form.verb, "Create");
        assert!(form.sender_modes.len() >= 2);
        let r = Arc::clone(&rules);
        let added = running
            .wait(30, async move { r.save(from_ann()).await })
            .unwrap();
        assert!(
            matches!(added, RuleSaved::Added { ref line } if line == "Rule added"),
            "{added:?}"
        );
        let after = listed(&mut running, &rules);
        assert_eq!(after.rows.len(), before.rows.len() + 1);
        let row = after
            .rows
            .iter()
            .find(|r| r.criteria.contains("ann@example.com"))
            .expect("the new rule is listed in words");
        let rule = row.id.clone().expect("a rule of ours has an id");
        let (r, rid) = (Arc::clone(&rules), rule.clone());
        let edit = running
            .wait(30, async move { r.form(Some(rid), None).await })
            .unwrap()
            .expect("the rule's form");
        assert_eq!(edit.title, "Edit Rule");
        assert_eq!(edit.fields.from, "ann@example.com");
        let (r, rid) = (Arc::clone(&rules), rule);
        let gone = running
            .wait(30, async move { r.delete(rid).await })
            .unwrap();
        assert!(
            matches!(gone, RuleSaved::Saved { ref line } if line == "Rule deleted"),
            "{gone:?}"
        );
        assert_eq!(listed(&mut running, &rules).rows.len(), before.rows.len());
        running.mail.close();
    }
}

#[test]
fn a_bad_domain_and_an_empty_form_are_refused_in_rusts_words() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = gmail(&mut running);
        let rules = open(&mut running, id);
        let r = Arc::clone(&rules);
        running
            .wait(30, async move { r.form(None, None).await })
            .unwrap();
        let mut bad = from_ann();
        bad.sender_mode = 2;
        bad.from = "@example.com".into();
        let r = Arc::clone(&rules);
        assert_eq!(
            running.wait(30, async move { r.save(bad).await }).unwrap(),
            RuleSaved::Refused {
                line: "Enter a domain such as example.com, without @ or wildcards".into()
            }
        );
        let mut empty = from_ann();
        empty.sender_mode = 0;
        let r = Arc::clone(&rules);
        assert_eq!(
            running
                .wait(30, async move { r.save(empty).await })
                .unwrap(),
            RuleSaved::Refused {
                line: "Say which mail the rule is for".into()
            }
        );
        running.mail.close();
    }
}

struct Hold {
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
    /// Answers let through before the next one is held.
    skip: std::sync::atomic::AtomicUsize,
}

impl Hold {
    fn after(
        skip: usize,
        reached: async_channel::Sender<()>,
        release: async_channel::Receiver<()>,
    ) -> Hold {
        Hold {
            reached,
            release,
            skip: skip.into(),
        }
    }
}

impl RulesHold for Hold {
    fn answering(&self) -> Option<futures::future::BoxFuture<'static, ()>> {
        use std::sync::atomic::Ordering;
        if self.skip.load(Ordering::SeqCst) > 0 {
            self.skip.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        let reached = self.reached.clone();
        let release = self.release.clone();
        Some(Box::pin(async move {
            let _ = reached.send(()).await;
            let _ = release.recv().await;
        }))
    }
}

#[test]
fn closing_the_rules_drops_the_list() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = gmail(&mut running);
        let (reached, reaching) = async_channel::bounded(1);
        let (let_go, release) = async_channel::bounded(1);
        let mail = Arc::clone(&running.mail);
        let held = running
            .wait(
                30,
                mail.open_rules_holding(id, Arc::new(Hold::after(0, reached, release))),
            )
            .unwrap()
            .unwrap();
        let late = running.call({
            let held = Arc::clone(&held);
            async move { held.load().await }
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        held.close();
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        let _ = let_go.try_send(());
        let answer = running
            .wait(30, async { late.recv().await })
            .unwrap()
            .unwrap();
        assert_eq!(answer, RulesLoad::Nothing, "the answer was dropped");
        running.mail.close();
    }
}

#[test]
fn a_rule_saved_as_the_rules_close_is_kept() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = gmail(&mut running);
        let (reached, reaching) = async_channel::bounded(1);
        let (let_go, release) = async_channel::bounded(1);
        let mail = Arc::clone(&running.mail);
        let held = running
            .wait(
                30,
                mail.open_rules_holding(id, Arc::new(Hold::after(1, reached, release))),
            )
            .unwrap()
            .unwrap();
        let r = Arc::clone(&held);
        running
            .wait(30, async move { r.form(None, None).await })
            .unwrap();
        let saving = running.call({
            let held = Arc::clone(&held);
            async move { held.save(from_ann()).await }
        });
        // The save has reached the server when its answer waits.
        running.wait(30, async { reaching.recv().await }).unwrap();
        held.close();
        // The owner has heard the close once it answers something else.
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        let _ = let_go.try_send(());
        let answer = running
            .wait(30, async { saving.recv().await })
            .unwrap()
            .unwrap();
        assert_eq!(answer, RuleSaved::Nothing, "the answer was dropped");
        let again = open(&mut running, id);
        let page = listed(&mut running, &again);
        assert!(
            page.rows
                .iter()
                .any(|r| r.criteria.contains("ann@example.com")),
            "the save reached the server"
        );
        running.mail.close();
    }
}

fn sale(account: i64) -> mailrs_ffi::ThreadKey {
    mailrs_ffi::ThreadKey {
        account,
        thread_id: "t-sale".into(),
        message_id: None,
    }
}

#[test]
fn a_rule_from_a_demo_message_offers_its_sender() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = gmail(&mut running);
        let mail = Arc::clone(&running.mail);
        let key = sale(id);
        let asked = running
            .wait(30, async move { mail.rule_from(vec![key]).await })
            .unwrap();
        let mailrs_ffi::RuleFromData::Open { account, message } = asked else {
            panic!("{mode:?}: {asked:?}");
        };
        assert_eq!(account, id, "{mode:?}");
        assert!(message.message_id.is_some(), "{mode:?}");
        let rules = open(&mut running, account);
        let r = Arc::clone(&rules);
        let form = running
            .wait(30, async move { r.form(None, Some(message)).await })
            .unwrap()
            .expect("the form");
        let source = form.source.expect("a form based on the message");
        assert_eq!(source.heading, "Based on This Message", "{mode:?}");
        assert_eq!(source.sender, "offers@lindenbooks.example", "{mode:?}");
        assert_eq!(source.domain, "lindenbooks.example", "{mode:?}");
        assert!(source.subject_usable, "{mode:?}");
        assert_eq!(form.fields.sender_mode, 1, "{mode:?}");
        assert_eq!(form.fields.from, "offers@lindenbooks.example", "{mode:?}");
        // Nothing is matched on the subject until the person asks.
        assert_eq!(form.fields.subject, "", "{mode:?}");
        running.mail.close();
    }
}

#[test]
fn two_selected_rows_make_no_rule() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = gmail(&mut running);
        let mail = Arc::clone(&running.mail);
        let keys = vec![sale(id), sale(id)];
        let asked = running
            .wait(30, async move { mail.rule_from(keys).await })
            .unwrap();
        assert_eq!(
            asked,
            mailrs_ffi::RuleFromData::Refused {
                line: "Select one message to create a rule".into()
            },
            "{mode:?}"
        );
        running.mail.close();
    }
}

#[test]
fn a_stale_form_is_dropped() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = gmail(&mut running);
        let rules = open(&mut running, id);
        let (first, second) = (Arc::clone(&rules), Arc::clone(&rules));
        // The owner waits until both asks are in its queue. Left running, it
        // could answer the first before the second was asked, on a busy
        // machine, and that answer is no stale one.
        let mail = Arc::clone(&running.mail);
        let (both_asked, wait) = std::sync::mpsc::channel::<()>();
        let asked = running.call(async move {
            let held = mail.on_owner(move |_| {
                Box::pin(async move {
                    let _ = wait.recv();
                })
            });
            let release = async move { drop(both_asked) };
            let (_, early, late, ()) = futures::join!(
                held,
                first.form(None, None),
                second.form(None, None),
                release
            );
            (early, late)
        });
        let (early, late) = running.wait(30, async { asked.recv().await }).unwrap();
        let (early, late) = (early.unwrap(), late.unwrap());
        assert!(
            early.is_none(),
            "{mode:?}: the form asked for first still answered"
        );
        assert!(late.is_some(), "{mode:?}: the form asked for last did not");
        running.mail.close();
    }
}

#[test]
fn run_rule_now_checks_a_folder_runs_and_undoes() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = gmail(&mut running);
        let rules = open(&mut running, id);
        // Theo's photos are in the Inbox; the rule archives them.
        let theo = RuleFormInput {
            from: "theo@example.net".into(),
            star: false,
            skip_inbox: true,
            ..from_ann()
        };
        let r = Arc::clone(&rules);
        let added = running.wait(30, async move { r.save(theo).await }).unwrap();
        assert!(matches!(added, RuleSaved::Added { .. }), "{added:?}");
        let page = listed(&mut running, &rules);
        assert_eq!(page.run_all.as_deref(), Some("Run All Rules Now"));
        assert_eq!(page.run_one, "Run Rule Now");
        assert_eq!(page.places[0], "Inbox", "{mode:?}");
        let index = page
            .rows
            .iter()
            .position(|r| r.criteria.contains("theo@example.net"))
            .expect("the rule is listed");
        assert_eq!(page.rows[index].run_blocked, None, "{mode:?}: it can run");
        let r = Arc::clone(&rules);
        let check = running
            .wait(30, async move { r.plan_run(Some(index as u32), 0).await })
            .unwrap();
        let mailrs_ffi::RunCheck::Plan { rows, can_run, .. } = check else {
            panic!("{mode:?}: {check:?}");
        };
        assert!(can_run, "{mode:?}: Theo's mail is in the Inbox");
        assert!(rows[0].criteria.contains("theo@example.net"));
        assert!(rows[0].count.ends_with("message") || rows[0].count.ends_with("messages"));
        let r = Arc::clone(&rules);
        let ran = running.wait(60, async move { r.run_now().await }).unwrap();
        let mailrs_ffi::RunOutcome::Ran { changed, failed } = ran else {
            panic!("{mode:?}: {ran:?}");
        };
        assert!(
            changed.is_some_and(|line| line.contains("changed")),
            "{mode:?}"
        );
        assert_eq!(failed, None, "{mode:?}");
        let r = Arc::clone(&rules);
        let undone = running.wait(60, async move { r.undo_run().await }).unwrap();
        assert!(
            undone.is_some_and(|line| line.contains("restored")),
            "{mode:?}"
        );
        let r = Arc::clone(&rules);
        assert_eq!(
            running.wait(30, async move { r.undo_run().await }).unwrap(),
            None,
            "{mode:?}: nothing left to take back"
        );
        let r = Arc::clone(&rules);
        assert_eq!(
            running.wait(30, async move { r.run_now().await }).unwrap(),
            mailrs_ffi::RunOutcome::Nothing,
            "{mode:?}: a run needs a check first"
        );
        running.mail.close();
    }
}
