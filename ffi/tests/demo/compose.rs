//! Composing and sending, as Swift asks for them, under both owners.
//! The quote, the recipients and the signature come from `client`'s own
//! rules; these tests check that a draft carries them across, that a
//! saved draft comes back as it was written, and that Undo Send reaches
//! the window that sent.

use std::rc::Rc;
use std::sync::Arc;

use crate::common::{BOTH, Mode, Running, change_settings, demo_lock};
use futures::future::LocalBoxFuture;
use mailrs_client::compose::Draft;
use mailrs_client::core::Core;
use mailrs_client::richtext::RichBody;
use mailrs_client::settings::{Settings, UndoSend};
use mailrs_domain::translate::gettext;
use mailrs_domain::{AccountId, Address, MessageMeta};
use mailrs_ffi::{
    DraftData, FfiError, QuitOutcome, ReplyKindData, SendAnswer, SendListener, SendOutcome,
    SendQuestionKind, SendWhenData, ThreadKey,
};

/// One thing the send listener heard. A test that fails prints the
/// fields it does not check.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) enum Heard {
    Queued { seconds: u32, token: u64 },
    Sent(String),
    Failed(String, DraftData),
    Undone(DraftData),
    Toast(String),
    Offered(String, mailrs_ffi::SaveOfferData),
    Composed(DraftData),
}

struct Recorder(async_channel::Sender<Heard>);

impl SendListener for Recorder {
    fn queued(&self, undo_seconds: u32, token: u64) {
        let _ = self.0.try_send(Heard::Queued {
            seconds: undo_seconds,
            token,
        });
    }
    fn sent(&self, said: String) {
        let _ = self.0.try_send(Heard::Sent(said));
    }
    fn failed(&self, reason: String, draft: DraftData) {
        let _ = self.0.try_send(Heard::Failed(reason, draft));
    }
    fn undone(&self, draft: DraftData) {
        let _ = self.0.try_send(Heard::Undone(draft));
    }
    fn toast(&self, text: String) {
        let _ = self.0.try_send(Heard::Toast(text));
    }
    fn offered(&self, said: String, offer: mailrs_ffi::SaveOfferData) {
        let _ = self.0.try_send(Heard::Offered(said, offer));
    }
    fn compose(&self, draft: DraftData) {
        let _ = self.0.try_send(Heard::Composed(draft));
    }
}

pub(crate) fn listen(running: &Running) -> async_channel::Receiver<Heard> {
    let (heard, hearing) = async_channel::unbounded();
    running.mail.on_sending(Arc::new(Recorder(heard)));
    hearing
}

/// The next thing the listener hears.
pub(crate) fn next(running: &mut Running, hearing: &async_channel::Receiver<Heard>) -> Heard {
    let hearing = hearing.clone();
    running
        .wait_for(30, "the send listener", async move { hearing.recv().await })
        .expect("the listener stays open")
}

/// Runs `job` on the owner with its core.
pub(crate) fn on_owner<T: Send + 'static>(
    running: &mut Running,
    job: impl FnOnce(Rc<Core>) -> LocalBoxFuture<'static, T> + Send + 'static,
) -> T {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.on_owner(job))
        .expect("the owner answers")
}

/// A Gmail account of the demo and its address.
pub(crate) fn account(running: &mut Running) -> (AccountId, String) {
    on_owner(running, |core| {
        Box::pin(async move {
            let accounts = core
                .read(mailrs_store::accounts::list_accounts)
                .await
                .unwrap();
            accounts
                .into_iter()
                .find(|a| a.provider == mailrs_domain::Provider::Gmail)
                .map(|a| (a.id, a.email))
                .expect("the demo has a Gmail account")
        })
    })
}

/// Every address the account sends as.
pub(crate) fn mine(running: &mut Running, email: &str) -> Vec<String> {
    let email = email.to_string();
    on_owner(running, move |core| {
        Box::pin(async move {
            let settings = Settings::load(&Settings::path_for(core.demo_folder()));
            let mut mine: Vec<String> = settings
                .senders(&email)
                .into_iter()
                .map(|s| s.email.to_lowercase())
                .collect();
            mine.push(email.to_lowercase());
            mine
        })
    })
}

/// A message of the demo's that someone else wrote to the account and to
/// at least one other person, with the thread it is in.
pub(crate) fn written_to_me_and_others(
    running: &mut Running,
    account: AccountId,
    mine: Vec<String>,
) -> MessageMeta {
    on_owner(running, move |core| {
        Box::pin(async move {
            core.read(move |c| {
                let mut stmt = c.prepare(
                    "SELECT DISTINCT thread_id FROM messages WHERE account_id = ?1 ORDER BY thread_id",
                )?;
                let threads = stmt
                    .query_map([account], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                let is_mine = |a: &Address| mine.contains(&a.email.to_lowercase());
                for thread in threads {
                    for message in mailrs_store::messages::thread_messages(c, account, &thread)? {
                        let Some(from) = &message.from else { continue };
                        let others = message
                            .to
                            .iter()
                            .chain(&message.cc)
                            .filter(|a| !is_mine(a) && !a.email.eq_ignore_ascii_case(&from.email))
                            .count();
                        let to_me = message.to.iter().chain(&message.cc).any(is_mine);
                        if !is_mine(from) && to_me && others > 0 && !message.snippet.is_empty() {
                            return Ok(Some(message));
                        }
                    }
                }
                Ok(None)
            })
            .await
            .unwrap()
            .expect("the demo has a message to the account and others")
        })
    })
}

/// A message of the account that carries a file the demo can fetch.
fn message_with_a_file(running: &mut Running, account: AccountId) -> MessageMeta {
    on_owner(running, move |core| {
        Box::pin(async move {
            let found = core.demo_gmail(account).unwrap().with(|gmail| {
                gmail.attachments.keys().map(|(id, _)| id.clone()).collect::<Vec<_>>()
            });
            core.read(move |c| mailrs_store::messages::by_ids(c, account, &found))
                .await
                .unwrap()
                .into_iter()
                .next()
                .expect("the demo has a message with a file")
        })
    })
}

pub(crate) fn key(message: &MessageMeta, account: AccountId) -> ThreadKey {
    ThreadKey {
        account,
        thread_id: message.thread_id.clone(),
        message_id: None,
    }
}

fn emails(list: &[String]) -> Vec<String> {
    list.iter()
        .flat_map(|text| mailrs_client::compose::parse_recipients(text))
        .map(|a| a.email.to_lowercase())
        .collect()
}

fn plain(html: &str) -> String {
    RichBody::from_html(html).to_plain()
}

#[test]
fn reply_quotes_the_original_and_addresses_its_sender() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, email) = account(&mut running);
        let mine = mine(&mut running, &email);
        let original = written_to_me_and_others(&mut running, account, mine);
        let mail = Arc::clone(&running.mail);
        let draft = running
            .wait(
                30,
                mail.respond(
                    ReplyKindData::Reply,
                    key(&original, account),
                    Some(original.id.clone()),
                ),
            )
            .expect("the reply opens");
        let sender = original.from.clone().unwrap().email.to_lowercase();
        assert_eq!(emails(&draft.to), [sender], "{mode:?}: to its sender");
        assert!(draft.cc.is_empty(), "{mode:?}: a reply copies nobody");
        assert_eq!(
            draft.subject,
            format!("Re: {}", original.subject.trim()),
            "{mode:?}"
        );
        assert_eq!(draft.account, account, "{mode:?}");
        assert_eq!(
            draft.reply_to.as_ref().map(|k| k.thread_id.as_str()),
            Some(original.thread_id.as_str()),
            "{mode:?}: it answers the thread"
        );
        let text = plain(&draft.html);
        let opening: String = original
            .snippet
            .split_whitespace()
            .take(3)
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            text.contains(&opening),
            "{mode:?}: the original is quoted: {text:?} lacks {opening:?}"
        );
        assert!(
            text.contains(original.from.as_ref().unwrap().display()),
            "{mode:?}: the quote names who wrote it: {text:?}"
        );
    }
}

#[test]
fn reply_all_leaves_me_out() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, email) = account(&mut running);
        let mine = mine(&mut running, &email);
        let original = written_to_me_and_others(&mut running, account, mine.clone());
        let mail = Arc::clone(&running.mail);
        let draft = running
            .wait(
                30,
                mail.respond(
                    ReplyKindData::ReplyAll,
                    key(&original, account),
                    Some(original.id.clone()),
                ),
            )
            .expect("the reply opens");
        let to = emails(&draft.to);
        let cc = emails(&draft.cc);
        let everyone: Vec<&String> = to.iter().chain(&cc).collect();
        assert!(
            everyone.iter().all(|address| !mine.contains(address)),
            "{mode:?}: none of my addresses: {everyone:?}"
        );
        let others: Vec<String> = original
            .to
            .iter()
            .chain(&original.cc)
            .map(|a| a.email.to_lowercase())
            .filter(|address| !mine.contains(address))
            .collect();
        for other in &others {
            assert!(
                everyone.contains(&other),
                "{mode:?}: {other} is still on it: {everyone:?}"
            );
        }
    }
}

/// Reads the draft `draft_id` back as the demo's Gmail holds it, as the
/// GTK window opens one from Drafts.
pub(crate) fn reopen(running: &mut Running, account: AccountId, draft_id: String) -> Draft {
    on_owner(running, move |core| {
        Box::pin(async move {
            let raw = core
                .demo_gmail(account)
                .expect("a demo Gmail account")
                .with(|gmail| gmail.drafts.get(&draft_id).cloned())
                .expect("the draft is there");
            let mut draft = Draft::new(
                account,
                Address {
                    name: None,
                    email: String::new(),
                },
            );
            mailrs_client::protection::saving::reopened(&core, raw, &mut draft)
                .await
                .expect("the draft opens");
            draft
        })
    })
}

/// Whether the demo's Gmail still holds the draft `draft_id`.
fn holds(running: &mut Running, account: AccountId, draft_id: String) -> bool {
    on_owner(running, move |core| {
        Box::pin(async move {
            core.demo_gmail(account)
                .expect("a demo Gmail account")
                .with(|gmail| gmail.drafts.contains_key(&draft_id))
        })
    })
}

/// Messages the demo's Gmail has taken to send.
fn gone_out(running: &mut Running, account: AccountId) -> usize {
    on_owner(running, move |core| {
        Box::pin(async move {
            core.demo_gmail(account)
                .expect("a demo Gmail account")
                .with(|gmail| gmail.sent.len())
        })
    })
}

pub(crate) fn blank(running: &mut Running, account: AccountId) -> DraftData {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.blank(Some(account)))
        .expect("a blank message opens")
}

#[test]
fn a_saved_draft_reopens_with_its_text() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = account(&mut running);
        let mut draft = blank(&mut running, account);
        draft.to = vec!["Ann Lee <ann@example.com>".into()];
        draft.subject = "Milk".into();
        draft.html = "<p>Remember the milk.</p>".into();
        let mail = Arc::clone(&running.mail);
        let saved = running
            .wait(30, mail.save(draft.clone()))
            .expect("the draft saves")
            .draft_id;
        let back = reopen(&mut running, account, saved.clone());
        assert_eq!(back.subject, "Milk", "{mode:?}");
        assert_eq!(back.to.len(), 1, "{mode:?}");
        assert_eq!(back.to[0].email, "ann@example.com", "{mode:?}");
        assert!(
            back.markdown.contains("Remember the milk."),
            "{mode:?}: {:?}",
            back.markdown
        );

        // Saving again from the same composer writes over that draft.
        draft.html = "<p>Remember the bread.</p>".into();
        let mail = Arc::clone(&running.mail);
        let again = running
            .wait(30, mail.save(draft.clone()))
            .expect("the draft saves again")
            .draft_id;
        let back = reopen(&mut running, account, again.clone());
        assert!(
            back.markdown.contains("Remember the bread."),
            "{mode:?}: {:?}",
            back.markdown
        );
        assert_eq!(
            again, saved,
            "{mode:?}: the second save writes over the first"
        );

        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.discard(draft))
            .expect("the draft is discarded");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while holds(&mut running, account, again.clone()) {
            assert!(
                std::time::Instant::now() < deadline,
                "{mode:?}: discarding deletes the draft the composer saved"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

#[test]
fn the_html_body_survives_rich_text_and_back() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = account(&mut running);
        let mut draft = blank(&mut running, account);
        draft.to = vec!["ann@example.com".into()];
        draft.subject = "Styled".into();
        draft.html = "<p><b>Bold</b>, <i>italic</i>, <u>underlined</u> and \
                      <a href=\"https://example.com/\">a link</a>.</p>\
                      <ul><li>one</li><li>two</li></ul>"
            .into();
        let written = RichBody::from_html(&draft.html);
        let mail = Arc::clone(&running.mail);
        let saved = running
            .wait(30, mail.save(draft.clone()))
            .expect("the draft saves")
            .draft_id;
        let back = reopen(&mut running, account, saved);
        assert_eq!(
            back.rich.as_ref().map(RichBody::to_html),
            Some(written.to_html()),
            "{mode:?}: the styled body comes back as written"
        );
    }
}

#[test]
fn a_blank_message_carries_the_account_signature() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, email) = account(&mut running);
        change_settings(&mut running, |settings| {
            settings
                .signatures
                .insert(email.to_lowercase(), "Ann Lee\nPenguin Office".into());
        });
        // The own thread reads the file again when the host says so.
        running.mail.accounts_changed();
        let draft = blank(&mut running, account);
        assert!(
            plain(&draft.html).contains("Penguin Office"),
            "{mode:?}: {:?}",
            draft.html
        );
    }
}

#[test]
fn a_draft_without_recipients_is_refused_with_the_gate_reason() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let hearing = listen(&running);
        let (account, _) = account(&mut running);
        let mut draft = blank(&mut running, account);
        draft.subject = "To nobody".into();
        let reason = gettext("Add at least one recipient.");
        let mail = Arc::clone(&running.mail);
        let problems = running
            .wait(30, mail.check(draft.clone()))
            .expect("the check answers");
        assert_eq!(problems, std::slice::from_ref(&reason), "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let outcome = running
            .wait(30, mail.send(draft, SendWhenData::Now, None))
            .expect("the send answers");
        assert_eq!(
            outcome,
            SendOutcome::Refused {
                problems: vec![reason]
            },
            "{mode:?}"
        );
        assert!(hearing.is_empty(), "{mode:?}: nothing was sent");
    }
}

#[test]
fn send_with_undo_queues_and_undo_cancels() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let hearing = listen(&running);
        // Not the default, so the delay is seen to come from the settings.
        change_settings(&mut running, |settings| settings.undo_send = UndoSend::Five);
        running.mail.accounts_changed();
        let (account, _) = account(&mut running);
        let before = gone_out(&mut running, account);
        let mut draft = blank(&mut running, account);
        draft.to = vec!["ann@example.com".into()];
        draft.subject = "Second thoughts".into();
        draft.html = "<p>On reflection, no.</p>".into();
        let mail = Arc::clone(&running.mail);
        let outcome = running
            .wait(30, mail.send(draft, SendWhenData::Now, None))
            .expect("the send answers");
        assert_eq!(outcome, SendOutcome::Handed, "{mode:?}");
        let Heard::Queued { seconds, token } = next(&mut running, &hearing) else {
            panic!("{mode:?}: Undo is offered first");
        };
        assert_eq!(seconds, 5, "{mode:?}: the delay the settings give");
        let mail = Arc::clone(&running.mail);
        assert!(
            running.wait(30, mail.undo_send(token)).unwrap(),
            "{mode:?}: still inside the delay"
        );
        let Heard::Undone(back) = next(&mut running, &hearing) else {
            panic!("{mode:?}: the draft comes back");
        };
        // Past the delay, so a timer that kept the message would have sent
        // it by now.
        running.wait(
            10,
            crate::common::within(6, futures::future::pending::<()>()),
        );
        assert_eq!(
            gone_out(&mut running, account),
            before,
            "{mode:?}: Gmail sent nothing"
        );
        assert_eq!(back.subject, "Second thoughts", "{mode:?}");
        assert_eq!(emails(&back.to), ["ann@example.com"], "{mode:?}");
        assert!(plain(&back.html).contains("On reflection, no."), "{mode:?}");
        let mail = Arc::clone(&running.mail);
        assert!(
            !running.wait(30, mail.undo_send(token)).unwrap(),
            "{mode:?}: a second Undo has nothing to take"
        );
    }
}

#[test]
fn a_send_with_undo_off_goes_out_and_says_so() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let hearing = listen(&running);
        change_settings(&mut running, |settings| settings.undo_send = UndoSend::Off);
        running.mail.accounts_changed();
        let (account, _) = account(&mut running);
        let mut draft = blank(&mut running, account);
        draft.to = vec!["ann@example.com".into()];
        draft.subject = "Right away".into();
        let mail = Arc::clone(&running.mail);
        let outcome = running
            .wait(30, mail.send(draft, SendWhenData::Now, None))
            .expect("the send answers");
        assert_eq!(outcome, SendOutcome::Handed, "{mode:?}");
        let heard = next(&mut running, &hearing);
        assert!(
            matches!(&heard, Heard::Sent(said) if *said == gettext("Message sent")),
            "{mode:?}: {heard:?}"
        );
    }
}

#[test]
fn closing_inside_the_undo_delay_sends_the_message() {
    // The hosted owner's sending is the app's, whose Quit flushes it.
    let _demo = demo_lock();
    let mut running = Running::open(Mode::Thread);
    let hearing = listen(&running);
    let (account, _) = account(&mut running);
    let mut draft = blank(&mut running, account);
    draft.to = vec!["ann@example.com".into()];
    draft.subject = "Before I go".into();
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.send(draft, SendWhenData::Now, None))
        .expect("the send answers");
    let Heard::Queued { .. } = next(&mut running, &hearing) else {
        panic!("Undo is offered first");
    };
    running.mail.close();
    let heard = hearing.try_recv();
    assert!(
        matches!(&heard, Ok(Heard::Sent(_))),
        "the message went before the core closed: {heard:?}"
    );
}

/// Messages the app's outbox holds, by subject.
fn outbox_holds(running: &mut Running) -> Vec<String> {
    on_owner(running, |core| {
        Box::pin(async move {
            core.read(mailrs_store::outbox::list)
                .await
                .expect("the outbox lists")
                .into_iter()
                .map(|queued| queued.subject)
                .collect()
        })
    })
}

#[test]
fn quitting_sends_a_message_held_for_undo() {
    let _demo = demo_lock();
    let mut running = Running::open(Mode::Thread);
    let hearing = listen(&running);
    let (account, _) = account(&mut running);
    let before = gone_out(&mut running, account);
    let mut draft = blank(&mut running, account);
    draft.to = vec!["ann@example.com".into()];
    draft.subject = "Before I go".into();
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.send(draft, SendWhenData::Now, None))
        .expect("the send answers");
    let Heard::Queued { .. } = next(&mut running, &hearing) else {
        panic!("Undo is offered first");
    };
    let mail = Arc::clone(&running.mail);
    let outcome = running
        .wait(60, mail.prepare_to_quit())
        .expect("the quit answers");
    assert_eq!(outcome, QuitOutcome::Ready);
    // The core is still open, so the answer is seen without a close.
    let heard = hearing.try_recv();
    assert!(
        matches!(&heard, Ok(Heard::Sent(_))),
        "the message went before the answer: {heard:?}"
    );
    assert_eq!(gone_out(&mut running, account), before + 1);
    // The demo's outbox starts with three messages of its own.
    let waiting = outbox_holds(&mut running);
    assert!(
        !waiting.iter().any(|subject| subject == "Before I go"),
        "the message went rather than wait: {waiting:?}"
    );
}

#[test]
fn quitting_with_nothing_held_is_ready_at_once() {
    let _demo = demo_lock();
    let mut running = Running::open(Mode::Thread);
    let mail = Arc::clone(&running.mail);
    let outcome = running
        .wait(5, mail.prepare_to_quit())
        .expect("the quit answers");
    assert_eq!(outcome, QuitOutcome::Ready);
}

/// The demo's accounts that send mail and their addresses.
fn writers(running: &mut Running) -> Vec<(AccountId, String)> {
    on_owner(running, |core| {
        Box::pin(async move {
            core.read(mailrs_store::accounts::list_accounts)
                .await
                .unwrap()
                .into_iter()
                .filter(|a| a.provider.serves_mail())
                .map(|a| (a.id, a.email))
                .collect()
        })
    })
}

#[test]
fn changing_the_sender_swaps_the_signature_and_keeps_the_words() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let [(a, a_email), (b, b_email), ..] = &writers(&mut running)[..] else {
            panic!("the demo has two accounts that send mail");
        };
        let (a, b, a_email, b_email) = (*a, *b, a_email.clone(), b_email.clone());
        change_settings(&mut running, |settings| {
            settings
                .signatures
                .insert(a_email.to_lowercase(), "Ann at Alpha".into());
            settings
                .signatures
                .insert(b_email.to_lowercase(), "Ann at Beta".into());
        });
        running.mail.accounts_changed();
        let mut draft = blank(&mut running, a);
        assert_eq!(draft.account, a, "{mode:?}");
        draft.html = format!("<p>My own words.</p>{}", draft.html);
        assert!(plain(&draft.html).contains("Ann at Alpha"), "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let changed = running
            .wait(30, mail.change_from(draft, b, b_email.clone()))
            .expect("the sender changes");
        let text = plain(&changed.html);
        assert!(text.contains("Ann at Beta"), "{mode:?}: {text:?}");
        assert!(!text.contains("Ann at Alpha"), "{mode:?}: {text:?}");
        assert!(text.contains("My own words."), "{mode:?}: {text:?}");
        assert_eq!((changed.account, changed.from), (b, b_email), "{mode:?}");
    }
}

#[test]
fn a_closed_composer_is_refused() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = account(&mut running);
        let mut draft = blank(&mut running, account);
        draft.to = vec!["ann@example.com".into()];
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.close_composer(draft.clone()))
            .expect("the composer closes");
        let mail = Arc::clone(&running.mail);
        let saved = running.wait(30, mail.save(draft.clone()));
        assert!(
            matches!(saved, Err(FfiError::Failed { .. })),
            "{mode:?}: {saved:?}"
        );
        let mail = Arc::clone(&running.mail);
        let sent = running.wait(30, mail.send(draft, SendWhenData::Now, None));
        assert!(
            matches!(sent, Err(FfiError::Failed { .. })),
            "{mode:?}: {sent:?}"
        );
    }
}

#[test]
fn a_reply_that_names_no_message_answers_the_newest_of_the_thread() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, email) = account(&mut running);
        let mine = mine(&mut running, &email);
        let original = written_to_me_and_others(&mut running, account, mine);
        let thread = original.thread_id.clone();
        let newest = on_owner(&mut running, move |core| {
            Box::pin(async move {
                core.read(move |c| {
                    Ok(
                        mailrs_store::messages::thread_messages(c, account, &thread)?
                            .into_iter()
                            .rev()
                            .find(|m| !m.in_role(mailrs_domain::Role::Drafts))
                            .map(|m| m.id),
                    )
                })
                .await
                .unwrap()
                .expect("the thread has a message")
            })
        });
        let mail = Arc::clone(&running.mail);
        let draft = running
            .wait(
                30,
                mail.respond(ReplyKindData::Reply, key(&original, account), None),
            )
            .expect("the reply opens");
        assert_eq!(
            draft.reply_to.and_then(|key| key.message_id),
            Some(newest),
            "{mode:?}"
        );
    }
}

#[test]
fn a_forward_whose_message_will_not_load_is_refused() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = fernwood(&mut running);
        let original = message_with_a_file(&mut running, account);
        on_owner(&mut running, move |core| {
            Box::pin(async move {
                core.write(|c| mailrs_store::bodies::evict_bodies(c, 0))
                    .await
                    .unwrap();
                core.demo_gmail(account)
                    .unwrap()
                    .with(|gmail| gmail.offline = true);
            })
        });
        for (kind, opens) in [(ReplyKindData::Forward, false), (ReplyKindData::Reply, true)] {
            let mail = Arc::clone(&running.mail);
            let got = running.wait(
                30,
                mail.respond(kind, key(&original, account), Some(original.id.clone())),
            );
            match (&got, opens) {
                (Ok(_), true) => {}
                (Err(FfiError::Failed { reason }), false) => assert_eq!(
                    reason, "Could not load the message, so it was not forwarded.",
                    "{mode:?}"
                ),
                _ => panic!("{mode:?} {kind:?}: {got:?}"),
            }
        }
    }
}

#[test]
fn a_forward_names_the_file_it_could_not_fetch() {
    for lost in [false, true] {
        let _demo = demo_lock();
        let mut running = Running::open(BOTH[0]);
        let (account, _) = fernwood(&mut running);
        let original = message_with_a_file(&mut running, account);
        if lost {
            on_owner(&mut running, move |core| {
                Box::pin(async move {
                    core.demo_gmail(account)
                        .unwrap()
                        .with(|gmail| gmail.attachments.clear());
                })
            });
        }
        let mail = Arc::clone(&running.mail);
        let draft = running
            .wait(
                30,
                mail.respond(
                    ReplyKindData::Forward,
                    key(&original, account),
                    Some(original.id.clone()),
                ),
            )
            .expect("the forward opens");
        assert_eq!(draft.attachments.is_empty(), lost);
        assert_eq!(
            draft
                .notice
                .as_deref()
                .is_some_and(|line| line.starts_with("Could not include ")),
            lost,
            "{:?}",
            draft.notice
        );
    }
}

#[test]
fn a_reply_to_a_reply_to_address_on_another_domain_says_so() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, email) = account(&mut running);
        let mine = mine(&mut running, &email);
        let original = written_to_me_and_others(&mut running, account, mine);
        let id = original.id.clone();
        on_owner(&mut running, move |core| {
            Box::pin(async move {
                let body = mailrs_domain::MessageBody {
                    text: Some("Hello".into()),
                    provenance: mailrs_domain::Provenance {
                        reply_to: Some(vec![mailrs_domain::Address {
                            name: None,
                            email: "customer@elsewhere.example".into(),
                        }]),
                        ..Default::default()
                    },
                    ..Default::default()
                };
                core.write(move |c| mailrs_store::bodies::put_body(c, account, &id, &body, 0))
                    .await
                    .unwrap();
            })
        });
        let mail = Arc::clone(&running.mail);
        let draft = running
            .wait(
                30,
                mail.respond(
                    ReplyKindData::Reply,
                    key(&original, account),
                    Some(original.id.clone()),
                ),
            )
            .expect("the reply opens");
        let redirected = draft.redirected.expect("the reply goes elsewhere");
        let line = mailrs_ffi::redirect_line(redirected.clone(), emails(&draft.to));
        assert_eq!(
            line,
            Some(format!(
                "Replies to this message go to customer@elsewhere.example, not to {}.",
                original.from.as_ref().unwrap().display()
            )),
            "{mode:?}"
        );
        assert_eq!(
            mailrs_ffi::redirect_line(redirected, vec!["ann@example.com".into()]),
            None,
            "{mode:?}: the writer took the address out"
        );
    }
}

#[test]
fn a_mailto_link_fills_in_a_new_message() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let draft = running
            .wait(
                30,
                mail.mailto(
                    None,
                    "mailto:ann@example.org?cc=bo@example.org&subject=Hi%20there&body=Line%20one"
                        .into(),
                ),
            )
            .expect("the message opens");
        assert_eq!(emails(&draft.to), ["ann@example.org"], "{mode:?}");
        assert_eq!(emails(&draft.cc), ["bo@example.org"], "{mode:?}");
        assert_eq!(draft.subject, "Hi there", "{mode:?}");
        assert!(
            plain(&draft.html).contains("Line one"),
            "{mode:?}: {}",
            draft.html
        );
    }
}

#[test]
fn writing_to_an_address_fills_in_that_one_recipient_and_nothing_else() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let draft = running
            .wait(30, mail.write_to(None, "ann@example.org".into()))
            .expect("the message opens");
        assert_eq!(emails(&draft.to), ["ann@example.org"], "{mode:?}");
        assert!(draft.cc.is_empty() && draft.bcc.is_empty(), "{mode:?}");
        assert!(draft.subject.is_empty(), "{mode:?}");
        // An address in a contact is data from a server: a link's
        // parameters in it stay part of the address, and a list is no
        // single address.
        let mail = Arc::clone(&running.mail);
        let crafted = running
            .wait(
                30,
                mail.write_to(
                    None,
                    "ann@example.org?bcc=eve@example.net&subject=Hi".into(),
                ),
            )
            .expect("the message opens");
        assert!(crafted.bcc.is_empty(), "{mode:?}: no hidden Bcc");
        assert!(crafted.subject.is_empty(), "{mode:?}: no subject");
        assert_eq!(crafted.to.len(), 1, "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let list = running.wait(
            30,
            mail.write_to(None, "ann@example.org, eve@example.net".into()),
        );
        assert!(list.is_err(), "{mode:?}: two addresses are not one");
    }
}

#[test]
fn a_new_draft_opens_in_the_format_the_settings_name() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, email) = account(&mut running);
        change_settings(&mut running, |settings| {
            settings
                .signatures
                .insert(email.to_lowercase(), "Ann Lee\nPenguin Office".into());
        });
        running.mail.accounts_changed();
        let rich = blank(&mut running, account);
        assert_eq!(rich.format, mailrs_ffi::WritingFormat::Rich, "{mode:?}");
        assert!(rich.markdown.is_empty(), "{mode:?}: {:?}", rich.markdown);
        assert!(rich.html.contains("Penguin Office"), "{mode:?}");
        change_settings(&mut running, |settings| {
            settings.compose_format = mailrs_client::settings::ComposeFormat::Markdown;
        });
        running.mail.accounts_changed();
        let markdown = blank(&mut running, account);
        assert_eq!(
            markdown.format,
            mailrs_ffi::WritingFormat::Markdown,
            "{mode:?}"
        );
        assert!(markdown.html.is_empty(), "{mode:?}: {:?}", markdown.html);
        assert!(markdown.markdown.contains("Penguin Office"), "{mode:?}");
    }
}

#[test]
fn a_markdown_draft_keeps_its_source_through_a_save() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = account(&mut running);
        change_settings(&mut running, |settings| {
            settings.compose_format = mailrs_client::settings::ComposeFormat::Markdown;
        });
        running.mail.accounts_changed();
        let mut draft = blank(&mut running, account);
        draft.to = vec!["ann@example.com".into()];
        draft.subject = "Plan".into();
        draft.markdown = "**Hello**\n\n- one\n- two".into();
        let mail = Arc::clone(&running.mail);
        let saved = running
            .wait(30, mail.save(draft.clone()))
            .expect("the draft saves")
            .draft_id;
        let back = reopen(&mut running, account, saved);
        assert!(
            back.markdown.contains("**Hello**"),
            "{mode:?}: {:?}",
            back.markdown
        );
        assert!(
            back.markdown.contains("- two"),
            "{mode:?}: {:?}",
            back.markdown
        );
    }
}

/// The bytes of the last message the demo's Gmail took to send.
fn last_sent(running: &mut Running, account: AccountId) -> String {
    on_owner(running, move |core| {
        Box::pin(async move {
            core.demo_gmail(account)
                .expect("a demo Gmail account")
                .with(|gmail| gmail.sent.last().map(|(raw, _)| raw.clone()))
                .map(|raw| String::from_utf8_lossy(&raw).into_owned())
                .unwrap_or_default()
        })
    })
}

#[test]
fn send_as_plain_text_sends_no_html() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let hearing = listen(&running);
        change_settings(&mut running, |settings| settings.undo_send = UndoSend::Off);
        running.mail.accounts_changed();
        let (account, _) = account(&mut running);
        for plain_only in [false, true] {
            let mut draft = blank(&mut running, account);
            assert!(!draft.plain_only, "{mode:?}: off unless asked for");
            draft.to = vec!["ann@example.com".into()];
            draft.subject = format!("Plain {plain_only}");
            draft.html = "<p>Only <strong>words</strong>.</p>".into();
            draft.plain_only = plain_only;
            let mail = Arc::clone(&running.mail);
            let outcome = running
                .wait(30, mail.send(draft, SendWhenData::Now, None))
                .expect("the send answers");
            assert_eq!(outcome, SendOutcome::Handed, "{mode:?}");
            let heard = next(&mut running, &hearing);
            assert!(matches!(heard, Heard::Sent(_)), "{mode:?}: {heard:?}");
            let raw = last_sent(&mut running, account);
            assert!(
                raw.contains(&format!("Plain {plain_only}")),
                "{mode:?}: {raw}"
            );
            assert_eq!(
                raw.contains("text/html"),
                !plain_only,
                "{mode:?} plain_only={plain_only}: {raw}"
            );
        }
    }
}

#[test]
fn a_draft_file_previews_from_its_own_bytes_and_the_copy_goes_after() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = account(&mut running);
        let draft = blank(&mut running, account);
        let file = mailrs_ffi::AttachmentFile {
            filename: "plan.txt".into(),
            mime_type: "text/plain".into(),
            data: b"the plan as attached".to_vec(),
            content_id: None,
        };
        let preview = |running: &mut Running, composer: u64| {
            let (mail, file) = (Arc::clone(&running.mail), file.clone());
            match running.wait(30, mail.preview_draft_file(composer, file)) {
                Ok(mailrs_ffi::PreviewData::File { path }) => Ok(std::path::PathBuf::from(path)),
                other => Err(other),
            }
        };
        let path = preview(&mut running, draft.composer).expect("a copy is written");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"the plan as attached",
            "{mode:?}"
        );
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("plan"),
            "{mode:?}"
        );
        let mail = Arc::clone(&running.mail);
        let forgotten = path.to_string_lossy().into_owned();
        running
            .wait(30, mail.forget_draft_preview(draft.composer, forgotten))
            .unwrap();
        assert!(!path.exists(), "{mode:?}: Quick Look closed, the copy goes");

        let kept = preview(&mut running, draft.composer).expect("a second copy");
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.close_composer(draft.clone()))
            .unwrap();
        assert!(
            !kept.exists(),
            "{mode:?}: the composer closed, its copies go"
        );
        assert!(
            matches!(
                preview(&mut running, draft.composer),
                Err(Err(FfiError::Closed))
            ),
            "{mode:?}: a closed composer previews nothing"
        );
    }
}

#[test]
fn a_read_receipt_reaches_the_saved_draft() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = account(&mut running);
        let mut draft = blank(&mut running, account);
        draft.to = vec!["ann@example.com".into()];
        draft.html = "<p>Please confirm.</p>".into();
        assert!(!draft.receipt, "{mode:?}: off unless asked for");
        draft.receipt = true;
        let mail = Arc::clone(&running.mail);
        let saved = running
            .wait(30, mail.save(draft))
            .expect("the draft saves")
            .draft_id;
        let back = reopen(&mut running, account, saved);
        assert!(back.receipt, "{mode:?}");
    }
}

#[test]
fn writing_the_other_way_keeps_the_words() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = account(&mut running);
        let mut draft = blank(&mut running, account);
        draft.html = "<p>Hello <strong>Ann</strong></p>".into();
        let mail = Arc::clone(&running.mail);
        let as_markdown = running
            .wait(
                30,
                mail.switch_format(draft, mailrs_ffi::WritingFormat::Markdown),
            )
            .expect("the format switches");
        assert_eq!(
            as_markdown.format,
            mailrs_ffi::WritingFormat::Markdown,
            "{mode:?}"
        );
        assert!(
            as_markdown.markdown.contains("Hello **Ann**"),
            "{mode:?}: {:?}",
            as_markdown.markdown
        );
        assert!(as_markdown.html.is_empty(), "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let back = running
            .wait(
                30,
                mail.switch_format(as_markdown, mailrs_ffi::WritingFormat::Rich),
            )
            .expect("and back");
        assert!(
            back.html.contains("<strong>Ann</strong>"),
            "{mode:?}: {:?}",
            back.html
        );
        assert!(back.markdown.is_empty(), "{mode:?}");
    }
}

/// A message to Ann that promises a file in its words.
fn promising(running: &mut Running, account: AccountId) -> DraftData {
    let mut draft = blank(running, account);
    draft.to = vec!["ann@example.com".into()];
    draft.subject = "Contract".into();
    draft.html = "<p>Please see attached.</p>".into();
    draft
}

pub(crate) fn send_with(
    running: &mut Running,
    draft: DraftData,
    when: SendWhenData,
    answer: Option<SendAnswer>,
) -> SendOutcome {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.send(draft, when, answer))
        .expect("the send answers")
}

#[test]
fn a_message_that_promises_a_file_asks_and_send_anyway_hands_it_over() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = account(&mut running);
        let draft = promising(&mut running, account);
        let SendOutcome::Ask { question } =
            send_with(&mut running, draft.clone(), SendWhenData::Now, None)
        else {
            panic!("{mode:?}: the promise is asked about");
        };
        assert_eq!(question.kind, SendQuestionKind::MissingFile, "{mode:?}");
        assert!(
            question.detail.contains("see attached"),
            "{mode:?}: {question:?}"
        );
        assert_eq!(question.safe, gettext("Add Attachment"), "{mode:?}");
        assert_eq!(question.go, gettext("Send Anyway"), "{mode:?}");
        // The composer is still open: Add Attachment is a click, not a call.
        let mail = Arc::clone(&running.mail);
        assert!(
            running.wait(30, mail.check(draft.clone())).is_ok(),
            "{mode:?}"
        );
        assert_eq!(
            send_with(
                &mut running,
                draft,
                SendWhenData::Now,
                Some(SendAnswer::SendAnyway)
            ),
            SendOutcome::Handed,
            "{mode:?}"
        );
    }
}

#[test]
fn send_anyway_is_remembered_by_the_composer_that_heard_it() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = account(&mut running);
        let mut draft = promising(&mut running, account);
        let to = std::mem::take(&mut draft.to);
        // Answered, but nothing to send to: the answer is kept anyway.
        let SendOutcome::Refused { .. } = send_with(
            &mut running,
            draft.clone(),
            SendWhenData::Now,
            Some(SendAnswer::SendAnyway),
        ) else {
            panic!("{mode:?}: no recipient");
        };
        draft.to = to;
        assert_eq!(
            send_with(&mut running, draft, SendWhenData::Now, None),
            SendOutcome::Handed,
            "{mode:?}: not asked twice"
        );
    }
}

#[test]
fn a_file_that_travels_with_the_message_keeps_the_promise() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = account(&mut running);
        let mut draft = promising(&mut running, account);
        draft.attachments.push(mailrs_ffi::AttachmentFile {
            filename: "contract.pdf".into(),
            mime_type: "application/pdf".into(),
            data: b"%PDF-1.4".to_vec(),
            content_id: None,
        });
        assert_eq!(
            send_with(&mut running, draft, SendWhenData::Now, None),
            SendOutcome::Handed,
            "{mode:?}"
        );
    }
}

#[test]
fn the_check_can_be_turned_off() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        change_settings(&mut running, |settings| settings.check_attachments = false);
        running.mail.accounts_changed();
        let (account, _) = account(&mut running);
        let draft = promising(&mut running, account);
        assert_eq!(
            send_with(&mut running, draft, SendWhenData::Now, None),
            SendOutcome::Handed,
            "{mode:?}"
        );
    }
}

#[test]
fn send_later_goes_at_the_time_and_not_before_now() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let hearing = listen(&running);
        let (account, _) = account(&mut running);
        let mut draft = blank(&mut running, account);
        draft.to = vec!["ann@example.com".into()];
        draft.subject = "Later".into();
        draft.html = "<p>Tomorrow.</p>".into();
        let past = mailrs_sync::now_millis() - 60_000;
        let SendOutcome::Refused { problems } = send_with(
            &mut running,
            draft.clone(),
            SendWhenData::At { millis: past },
            None,
        ) else {
            panic!("{mode:?}: a time that has passed is refused");
        };
        assert_eq!(
            problems,
            [gettext("Choose a time in the future")],
            "{mode:?}"
        );
        let later = mailrs_sync::now_millis() + 3_600_000;
        assert_eq!(
            send_with(
                &mut running,
                draft,
                SendWhenData::At { millis: later },
                None
            ),
            SendOutcome::Handed,
            "{mode:?}"
        );
        let Heard::Toast(said) = next(&mut running, &hearing) else {
            panic!("{mode:?}: it says when the message will go");
        };
        assert!(said.starts_with("Will send"), "{mode:?}: {said}");
        assert!(
            outbox_holds(&mut running).contains(&"Later".to_string()),
            "{mode:?}: the message waits for its time"
        );
    }
}

#[test]
fn the_send_later_choices_are_the_presets_in_words() {
    for mode in BOTH {
        let _demo = demo_lock();
        let running = Running::open(mode);
        let now = mailrs_sync::now_millis();
        let choices = running.mail.send_later_choices();
        // Tomorrow morning always; "Tonight" before 20:00 and Monday on any
        // day but Sunday come on top.
        assert!(!choices.is_empty(), "{mode:?}: {choices:?}");
        assert!(choices.iter().all(|c| c.at > now), "{mode:?}: {choices:?}");
        assert!(
            choices.iter().all(|c| !c.label.is_empty()),
            "{mode:?}: {choices:?}"
        );
    }
}

#[test]
fn a_sent_message_makes_the_suggestions_read_again() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let hearing = listen(&running);
        change_settings(&mut running, |settings| settings.undo_send = UndoSend::Off);
        running.mail.accounts_changed();
        let (account, _) = account(&mut running);
        let ask = |running: &mut Running| {
            let mail = Arc::clone(&running.mail);
            running
                .wait(30, mail.suggest_recipients("zed".into(), Vec::new(), None))
                .expect("the suggestions answer")
        };
        assert!(
            ask(&mut running).is_empty(),
            "{mode:?}: nobody of that name yet"
        );
        // A contact that arrives after the list was read is not offered
        // until something says the list is old.
        on_owner(&mut running, move |core| {
            Box::pin(async move {
                core.write(move |conn| {
                    mailrs_store::address_book::save(
                        conn,
                        &[mailrs_store::address_book::Contact {
                            account_id: account,
                            resource: "people/zed".into(),
                            details: Default::default(),
                            name: Some("Zed Zebra".into()),
                            emails: vec!["zed@example.net".into()],
                            organization: None,
                            phone: None,
                            photo_url: None,
                            photo_file: None,
                        }],
                    )
                })
                .await
                .expect("the contact is saved");
            })
        });
        assert!(
            ask(&mut running).is_empty(),
            "{mode:?}: the list is read once"
        );
        let mut draft = blank(&mut running, account);
        draft.to = vec!["ann@example.net".into()];
        draft.subject = "Hello".into();
        draft.html = "<p>Nice to meet you.</p>".into();
        assert_eq!(
            send_with(&mut running, draft, SendWhenData::Now, None),
            SendOutcome::Handed,
            "{mode:?}"
        );
        let Heard::Sent(_) = next(&mut running, &hearing) else {
            panic!("{mode:?}: the message goes out at once");
        };
        let found = ask(&mut running);
        assert_eq!(found.len(), 1, "{mode:?}: {found:?}");
        assert_eq!(found[0].email, "zed@example.net", "{mode:?}");
    }
}

/// The demo account whose Gmail knows two send-as addresses.
pub(crate) fn fernwood(running: &mut Running) -> (AccountId, String) {
    writers(running)
        .into_iter()
        .find(|(_, email)| email == "dana@fernwood.example")
        .expect("the demo has the Fernwood account")
}

fn identities_of(running: &mut Running) -> Vec<mailrs_ffi::Identity> {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.identities())
        .expect("the identities answer")
}

#[test]
fn send_as_addresses_are_refreshed_without_making_anyone_wait() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (_, email) = fernwood(&mut running);
        // Asking for the identities starts the check, which Gmail answers
        // a moment later.
        let first = identities_of(&mut running);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let now = identities_of(&mut running);
            let have = |list: &[mailrs_ffi::Identity]| {
                list.iter().filter(|i| i.account_email == email).count()
            };
            if have(&now) > have(&first) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{mode:?}: the demo's aliases arrive"
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

#[test]
fn a_new_message_opens_from_the_address_the_account_last_sent_from() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let hearing = listen(&running);
        change_settings(&mut running, |settings| settings.undo_send = UndoSend::Off);
        running.mail.accounts_changed();
        let (account, email) = fernwood(&mut running);
        // The aliases come from Gmail once the first composer asks.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let alias = loop {
            let found = identities_of(&mut running)
                .into_iter()
                .find(|i| i.account == account && !i.email.eq_ignore_ascii_case(&email));
            if let Some(found) = found {
                break found;
            }
            assert!(std::time::Instant::now() < deadline, "{mode:?}: an alias");
            std::thread::sleep(std::time::Duration::from_millis(100));
        };
        running.mail.accounts_changed();
        let mut draft = blank(&mut running, account);
        assert!(
            !draft.from.eq_ignore_ascii_case(&alias.email),
            "{mode:?}: starts from the default"
        );
        let mail = Arc::clone(&running.mail);
        draft = running
            .wait(30, mail.change_from(draft, account, alias.email.clone()))
            .expect("the sender changes");
        draft.to = vec!["ann@example.com".into()];
        draft.subject = "From my alias".into();
        draft.html = "<p>Hello.</p>".into();
        assert_eq!(
            send_with(&mut running, draft, SendWhenData::Now, None),
            SendOutcome::Handed,
            "{mode:?}"
        );
        let Heard::Sent(_) = next(&mut running, &hearing) else {
            panic!("{mode:?}: it goes at once");
        };
        // The setting is saved on the writer's thread; the next message
        // reads it once it lands.
        running.mail.accounts_changed();
        let again = blank(&mut running, account);
        assert!(
            again.from.eq_ignore_ascii_case(&alias.email),
            "{mode:?}: {} is not {}",
            again.from,
            alias.email
        );
    }
}

#[test]
fn a_suffix_makes_the_address_and_a_wrong_one_is_refused() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, email) = account(&mut running);
        change_settings(&mut running, |settings| {
            settings.send_as.insert(
                email.to_lowercase(),
                vec![mailrs_client::compose::SendAsAddress {
                    email: email.clone(),
                    default: true,
                    suffixes: mailrs_client::compose::Suffixes {
                        plus: true,
                        dot: false,
                    },
                    ..Default::default()
                }],
            );
            settings
                .send_as_checked
                .insert(email.to_lowercase(), mailrs_sync::now_millis());
        });
        running.mail.accounts_changed();
        let draft = blank(&mut running, account);
        let mail = Arc::clone(&running.mail);
        let sender = running.wait(30, mail.sender(draft.clone())).unwrap();
        assert!(sender.suffixes && !sender.masked, "{mode:?}: {sender:?}");
        assert_eq!(sender.suffix, "", "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let with = running
            .wait(30, mail.use_suffix(draft.clone(), "+news".into()))
            .expect("a permitted suffix");
        let (local, domain) = email.split_once('@').unwrap();
        assert_eq!(with.from, format!("{local}+news@{domain}"), "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let sender = running.wait(30, mail.sender(with.clone())).unwrap();
        assert_eq!(sender.suffix, "+news", "{mode:?}");
        assert_eq!(sender.base.to_lowercase(), email.to_lowercase(), "{mode:?}");
        // Back to the base, and a suffix the address does not allow.
        let mail = Arc::clone(&running.mail);
        let base = running
            .wait(30, mail.use_suffix(with.clone(), String::new()))
            .unwrap();
        assert_eq!(base.from.to_lowercase(), email.to_lowercase(), "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let refused = running.wait(30, mail.use_suffix(with, "-news".into()));
        assert!(
            matches!(refused, Err(FfiError::Failed { .. })),
            "{mode:?}: {refused:?}"
        );
    }
}

#[test]
fn an_account_that_makes_no_masked_addresses_says_so() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = account(&mut running);
        let draft = blank(&mut running, account);
        let mail = Arc::clone(&running.mail);
        let Err(FfiError::Failed { reason }) = running.wait(30, mail.make_masked_address(draft))
        else {
            panic!("{mode:?}: the demo's Gmail makes none");
        };
        assert!(
            reason.starts_with("Could not make a masked address: "),
            "{mode:?}: {reason}"
        );
    }
}

#[test]
fn an_assistant_draft_with_no_saved_id_gets_the_signature() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let hearing = listen(&running);
        let (account, email) = account(&mut running);
        change_settings(&mut running, |settings| {
            settings
                .signatures
                .insert(email.to_lowercase(), "Ann Lee\nPenguin Office".into());
        });
        running.mail.accounts_changed();
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.assistant_composes(account, "Lunch".into(), false))
            .expect("the assistant's draft opens");
        let Heard::Composed(draft) = next(&mut running, &hearing) else {
            panic!("{mode:?}: a composer was asked for");
        };
        assert_eq!(draft.subject, "Lunch", "{mode:?}");
        assert!(
            draft.html.contains("Penguin Office"),
            "{mode:?}: signed: {}",
            draft.html
        );
    }
}

#[test]
fn an_assistant_draft_that_was_saved_is_left_as_written() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let hearing = listen(&running);
        let (account, email) = account(&mut running);
        change_settings(&mut running, |settings| {
            settings
                .signatures
                .insert(email.to_lowercase(), "Ann Lee\nPenguin Office".into());
        });
        running.mail.accounts_changed();
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.assistant_composes(account, "Lunch".into(), true))
            .expect("the assistant's draft opens");
        let Heard::Composed(draft) = next(&mut running, &hearing) else {
            panic!("{mode:?}: a composer was asked for");
        };
        assert!(
            !draft.html.contains("Penguin Office"),
            "{mode:?}: {}",
            draft.html
        );
        assert_eq!(
            draft.draft_id.as_deref(),
            Some("assistant-draft"),
            "{mode:?}"
        );
    }
}

#[test]
fn a_listener_that_went_away_drops_the_draft_with_a_log() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        // Nobody listens: there is no window to open the draft in.
        let (account, _) = account(&mut running);
        let mail = Arc::clone(&running.mail);
        let refused = running.wait(30, mail.assistant_composes(account, "Lunch".into(), false));
        assert!(
            matches!(&refused, Err(FfiError::Failed { reason }) if reason == "The app is closing."),
            "{mode:?}: {refused:?}"
        );
        // And no composer was left open for it.
        let mail = Arc::clone(&running.mail);
        let draft = running.wait(30, mail.blank(Some(account))).unwrap();
        assert_eq!(
            draft.composer, 0,
            "{mode:?}: the dropped draft took no composer"
        );
    }
}

#[test]
fn the_close_question_names_where_the_draft_would_go() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = account(&mut running);
        let draft = blank(&mut running, account);
        let mail = Arc::clone(&running.mail);
        let asked = running
            .wait(30, mail.close_question(draft.clone()))
            .expect("the question answers");
        assert_eq!(asked.title, "Save as Draft?", "{mode:?}");
        assert!(
            asked.detail.starts_with("The draft is kept in "),
            "{mode:?}: {}",
            asked.detail
        );
        assert!(
            asked.detail.contains("any device"),
            "{mode:?}: {}",
            asked.detail
        );
        assert_eq!(
            (
                asked.save.as_str(),
                asked.discard.as_str(),
                asked.cancel.as_str()
            ),
            ("Save Draft", "Discard", "Cancel"),
            "{mode:?}"
        );
        // An account that is not there keeps nothing.
        let mut gone = draft;
        gone.account = 9999;
        let mail = Arc::clone(&running.mail);
        let line = running.wait(30, mail.draft_kept_line(gone)).unwrap();
        assert_eq!(line, "That account is not connected.", "{mode:?}");
    }
}

#[test]
fn the_autosave_timing_and_state_are_rusts() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (id, _) = account(&mut running);
        let draft = blank(&mut running, id);
        let mail = Arc::clone(&running.mail);
        assert_eq!(mail.autosave_wait(0, true), 0.0, "{mode:?}");
        assert_eq!(mail.autosave_wait(0, false), 5.0, "{mode:?}");
        assert_eq!(mail.autosave_wait(1, false), 60.0, "{mode:?}");
        assert_eq!(mail.autosave_wait(9, true), 300.0, "{mode:?}");
        let ready = mailrs_ffi::AutosaveState {
            enabled: true,
            dirty: true,
            ..Default::default()
        };
        assert!(
            running
                .wait(30, mail.autosave_allowed(draft.clone(), ready))
                .unwrap(),
            "{mode:?}"
        );
        let encrypted = mailrs_ffi::AutosaveState {
            secret: true,
            ..ready
        };
        assert!(
            !running
                .wait(30, mail.autosave_allowed(draft.clone(), encrypted))
                .unwrap(),
            "{mode:?}"
        );
    }
}

#[test]
fn a_reply_with_no_message_named_answers_the_same_one_the_window_does() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = fernwood(&mut running);
        // A conversation that holds only a draft has no message to answer.
        let mail = Arc::clone(&running.mail);
        let refused = running.wait(
            30,
            mail.respond(
                ReplyKindData::Reply,
                ThreadKey {
                    account,
                    thread_id: "t-draft".into(),
                    message_id: None,
                },
                None,
            ),
        );
        assert!(
            matches!(&refused, Err(FfiError::Failed { reason }) if reason.contains("not in the conversation")),
            "{mode:?}: {refused:?}"
        );
    }
}

#[test]
fn do_not_forward_the_original_sends_the_forward_without_it_until_undo() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let hearing = listen(&running);
        change_settings(&mut running, |settings| settings.undo_send = UndoSend::Off);
        running.mail.accounts_changed();
        let (account, email) = account(&mut running);
        let mine = mine(&mut running, &email);
        let original = written_to_me_and_others(&mut running, account, mine);
        for kept in [false, true] {
            let mail = Arc::clone(&running.mail);
            let mut draft = running
                .wait(
                    30,
                    mail.respond(
                        ReplyKindData::Forward,
                        key(&original, account),
                        Some(original.id.clone()),
                    ),
                )
                .expect("the forward opens");
            assert!(draft.forwards, "{mode:?}: it carries the original");
            let mail = Arc::clone(&running.mail);
            let page = running
                .wait(30, mail.forwarded_page(draft.clone(), false))
                .unwrap()
                .expect("the original shows");
            assert!(page.contains("Forwarded Message"), "{mode:?}: its title");
            assert!(page.contains(original.subject.trim()), "{mode:?}: {page}");
            let mail = Arc::clone(&running.mail);
            let line = running.wait(30, mail.drop_forwarded(draft.composer)).unwrap();
            assert_eq!(line.as_deref(), Some("Forwarded message removed"));
            let mail = Arc::clone(&running.mail);
            assert_eq!(
                running.wait(30, mail.forwarded_page(draft.clone(), false)).unwrap(),
                None,
                "{mode:?}: nothing to show once taken out"
            );
            if kept {
                let mail = Arc::clone(&running.mail);
                assert!(running.wait(30, mail.restore_forwarded(draft.composer)).unwrap());
            }
            draft.to = vec!["ann@example.com".into()];
            draft.subject = format!("Forward kept {kept}");
            let mail = Arc::clone(&running.mail);
            let outcome = running
                .wait(30, mail.send(draft, SendWhenData::Now, None))
                .expect("the send answers");
            assert_eq!(outcome, SendOutcome::Handed, "{mode:?}");
            let heard = next(&mut running, &hearing);
            assert!(matches!(heard, Heard::Sent(_)), "{mode:?}: {heard:?}");
            let raw = last_sent(&mut running, account);
            assert!(raw.contains(&format!("Forward kept {kept}")), "{mode:?}");
            assert_eq!(
                raw.contains("Forwarded message"),
                kept,
                "{mode:?} kept={kept}: {raw}"
            );
        }
    }
}

#[test]
fn remove_quoted_text_finds_a_replys_quote_and_its_heading() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, email) = account(&mut running);
        let mine = mine(&mut running, &email);
        let original = written_to_me_and_others(&mut running, account, mine);
        let mail = Arc::clone(&running.mail);
        let draft = running
            .wait(
                30,
                mail.respond(
                    ReplyKindData::Reply,
                    key(&original, account),
                    Some(original.id.clone()),
                ),
            )
            .expect("the reply opens");
        let lines = mailrs_ffi::body_lines(draft.html.clone());
        let part = running
            .mail
            .quoted_part(lines.clone())
            .expect("the reply holds a quote");
        assert_eq!(part.said, "Quoted text removed");
        let (first, count) = (part.first as usize, part.count as usize);
        let heading: String = lines[first].spans.iter().map(|s| s.text.as_str()).collect();
        assert!(heading.trim_end().ends_with(':'), "{mode:?}: {heading:?}");
        let kept: Vec<_> = lines[..first].iter().chain(&lines[first + count..]).collect();
        assert!(
            kept.iter().all(|line| line.quote == 0),
            "{mode:?}: no quoted line stays"
        );
        let markdown = RichBody::from_html(&draft.html).to_markdown();
        assert!(
            running.mail.quoted_markdown_part(markdown).is_some(),
            "{mode:?}: the same reply written as Markdown"
        );
    }
}

#[test]
fn the_default_text_style_goes_into_the_writers_own_words() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = account(&mut running);
        let mail = Arc::clone(&running.mail);
        let settings = running
            .wait(30, async move { mail.open_settings().await })
            .expect("settings open");
        // Default, Arial, Georgia: the third choice is Georgia.
        assert!(
            running
                .wait(30, async move { settings.set_choice("default-font".into(), 2).await })
                .expect("the font changes")
        );
        let mut draft = blank(&mut running, account);
        draft.to = vec!["ann@example.com".into()];
        draft.subject = "Styled by default".into();
        draft.html = mailrs_ffi::body_html(vec![
            mailrs_ffi::BodyLine {
                kind: mailrs_ffi::BodyKind::Paragraph,
                quote: 0,
                spans: vec![span("Mine")],
                align: None,
                table: None,
            },
            mailrs_ffi::BodyLine {
                kind: mailrs_ffi::BodyKind::Paragraph,
                quote: 1,
                spans: vec![span("Quoted")],
                align: None,
                table: None,
            },
        ]);
        let mail = Arc::clone(&running.mail);
        let saved = running
            .wait(30, mail.save(draft))
            .expect("the draft saves")
            .draft_id;
        let back = reopen(&mut running, account, saved);
        let rich = back.rich.expect("a rich body");
        let mine = &rich.blocks[0].spans[0];
        assert_eq!(
            mine.style.font,
            Some(mailrs_client::richtext::Font::Georgia),
            "{mode:?}"
        );
        let quoted = rich
            .blocks
            .iter()
            .find(|block| block.quote > 0)
            .expect("the quote");
        assert_eq!(quoted.spans[0].style.font, None, "{mode:?}: the quote keeps its look");
    }
}

fn span(text: &str) -> mailrs_ffi::BodySpan {
    mailrs_ffi::BodySpan {
        text: text.into(),
        bold: false,
        italic: false,
        strike: false,
        code: false,
        link: None,
        image: None,
        underline: false,
        color: None,
        highlight: None,
        font: None,
        size: None,
    }
}
