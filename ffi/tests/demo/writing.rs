//! Write with AI in the Mac composer, against the demo core and a model on
//! a loopback port: the menu, the words a suggestion replaces, the answer,
//! and Stop.

use std::sync::Arc;

use mailrs_client::richtext::RichBody;
use mailrs_ffi::{ReplyKindData, WritingStop};

use crate::assistant::{Model, Reply};
use crate::common::{BOTH, Running, change_settings, demo_lock};
use crate::compose::{account, blank, key, mine, written_to_me_and_others};

/// Points the assistant at `model`.
fn use_model(running: &mut Running, model: &Model) {
    let base = model.base.clone();
    change_settings(running, move |settings| {
        settings.ai.provider = mailrs_client::settings::AiProvider::Local;
        settings.ai.base_url = base;
        settings.ai.local_model = "a-model".into();
    });
    running.mail.accounts_changed();
}

#[test]
fn the_menu_offers_suggest_a_reply_only_on_a_reply() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let model = Model::serving(Vec::new());
        use_model(&mut running, &model);
        let (account, email) = account(&mut running);
        let draft = blank(&mut running, account);
        let mail = Arc::clone(&running.mail);
        let menu = running.wait(30, mail.writing_menu(draft)).unwrap();
        assert!(menu.offered, "{mode:?}: a model is set up");
        let keys: Vec<&str> = menu.items.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(
            keys,
            ["write", "improve", "correct", "translate"],
            "{mode:?}"
        );
        assert!(
            menu.items[0].request.ends_with('\n'),
            "{mode:?}: room for notes"
        );

        let mine = mine(&mut running, &email);
        let original = written_to_me_and_others(&mut running, account, mine);
        let mail = Arc::clone(&running.mail);
        let reply = running
            .wait(
                30,
                mail.respond(
                    ReplyKindData::Reply,
                    key(&original, account),
                    Some(original.id.clone()),
                ),
            )
            .unwrap();
        let mail = Arc::clone(&running.mail);
        let menu = running.wait(30, mail.writing_menu(reply)).unwrap();
        assert_eq!(
            menu.items.last().map(|i| i.key.as_str()),
            Some("reply"),
            "{mode:?}: a reply can suggest an answer"
        );
    }
}

#[test]
fn a_suggestion_replaces_the_words_above_the_signature() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let model = Model::serving(vec![Reply::Text("Better words.")]);
    use_model(&mut running, &model);
    let (account, _) = account(&mut running);
    let draft = blank(&mut running, account);
    let blocks = RichBody::from_html(&draft.html).blocks.len();

    let mail = Arc::clone(&running.mail);
    let held = running.wait(30, mail.writing_lines(draft.clone())).unwrap() as usize;
    assert!(held <= blocks, "{held} of {blocks} lines");

    let mail = Arc::clone(&running.mail);
    let review = running
        .wait(30, mail.writing_review("improve".into()))
        .unwrap();
    assert!(!review.disclosure.is_empty() && !review.ready.is_empty());

    let mail = Arc::clone(&running.mail);
    let answer = running
        .wait(
            30,
            mail.suggest_writing(
                draft,
                "improve".into(),
                "Improve clarity and tone while keeping the meaning.".into(),
                "Hi Ann, see you thursday".into(),
                WritingStop::new(),
            ),
        )
        .unwrap();
    assert_eq!(answer, "Better words.");
    let asked = model.requests().join("\n");
    assert!(
        asked.contains("Hi Ann, see you thursday"),
        "the held words went to the model"
    );
}

#[test]
fn stop_ends_a_suggestion_with_nothing() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let model = Model::serving(vec![Reply::Hang]);
    use_model(&mut running, &model);
    let (account, _) = account(&mut running);
    let draft = blank(&mut running, account);
    let stop = WritingStop::new();
    let mail = Arc::clone(&running.mail);
    let asking = Arc::clone(&stop);
    let suggestion = async move {
        mail.suggest_writing(
            draft,
            "correct".into(),
            "Fix it.".into(),
            "teh words".into(),
            asking,
        )
        .await
    };
    let stopping = async move {
        // Long enough for the request to be on its way.
        let _ = async_io_sleep().await;
        stop.stop();
    };
    let (answer, ()) = running.wait(30, futures::future::join(suggestion, stopping));
    assert_eq!(answer.unwrap(), "", "a stopped suggestion applies nothing");
}

async fn async_io_sleep() {
    let (tx, rx) = async_channel::bounded::<()>(1);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let _ = tx.send_blocking(());
    });
    let _ = rx.recv().await;
}

#[test]
fn applying_says_why_it_cannot() {
    assert!(mailrs_ffi::writing_apply_problem(" ".into(), true).is_some());
    assert!(mailrs_ffi::writing_apply_problem("Text".into(), false).is_some());
    assert!(mailrs_ffi::writing_apply_problem("Text".into(), true).is_none());
    assert!(mailrs_ffi::writing_held_problem("a \u{fffc} picture".into()).is_some());
}
