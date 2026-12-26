//! Templates in the composer, against the demo core.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};
use crate::compose::{account, blank, on_owner};
use futures::future::BoxFuture;
use mailrs_domain::AccountId;
use mailrs_ffi::{DraftData, TemplatesHold};

/// Saves a template straight into the demo's store.
fn keep(running: &mut Running, name: &str, subject: &str, markdown: &str) -> i64 {
    let mail = Arc::clone(&running.mail);
    let template = mailrs_store::templates::Template {
        id: 0,
        name: name.into(),
        subject: subject.into(),
        markdown: markdown.into(),
    };
    running
        .wait(
            30,
            mail.on_owner(
                move |core| -> futures::future::LocalBoxFuture<'static, i64> {
                    Box::pin(async move {
                        core.write(move |c| mailrs_store::templates::add(c, &template))
                            .await
                            .unwrap()
                    })
                },
            ),
        )
        .unwrap()
}

fn writing(running: &mut Running) -> (AccountId, DraftData) {
    let (id, _) = account(running);
    (id, blank(running, id))
}

#[test]
fn the_demo_templates_are_listed() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let before = running.wait(30, mail.composer_templates()).unwrap();
        keep(&mut running, "Thanks", "", "Thanks!");
        keep(&mut running, "apology", "", "Sorry!");
        let mail = Arc::clone(&running.mail);
        let after = running.wait(30, mail.composer_templates()).unwrap();
        assert_eq!(after.len(), before.len() + 2, "{mode:?}");
        let names: Vec<&str> = after.iter().map(|t| t.name.as_str()).collect();
        let at = |name| names.iter().position(|n| *n == name).unwrap();
        assert!(
            at("apology") < at("Thanks"),
            "{mode:?}: by name, whatever the case"
        );
    }
}

#[test]
fn inserting_a_template_fills_it_for_this_message() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let id = keep(
            &mut running,
            "Greeting",
            "Lunch with {{first_name}}",
            "Hi **{{first_name}}**, about {{subject}}.",
        );
        let (_, mut draft) = writing(&mut running);
        draft.to = vec!["Ann Silva <ann@example.com>".into()];
        draft.html = "<p>Before</p>".into();
        let mail = Arc::clone(&running.mail);
        let got = running
            .wait(30, mail.insert_template(draft.clone(), id))
            .unwrap();
        assert_eq!(got.subject, "Lunch with Ann", "{mode:?}");
        assert!(got.html.contains("Before"), "{mode:?}");
        assert!(
            got.html.contains("about Lunch with Ann"),
            "{mode:?}: {}",
            got.html
        );
        assert!(
            got.html.contains("<strong") || got.html.contains("<b"),
            "{mode:?}: styles stay"
        );
        assert!(
            got.html.find("Before").unwrap() < got.html.find("Hi ").unwrap(),
            "{mode:?}: under what was written"
        );
        // A message with a subject keeps it.
        draft.subject = "Kept".into();
        let mail = Arc::clone(&running.mail);
        let got = running
            .wait(30, mail.insert_template(draft.clone(), id))
            .unwrap();
        assert_eq!(got.subject, "Kept", "{mode:?}");
        assert!(got.html.contains("about Kept"), "{mode:?}");
        // Markdown writes it as source.
        draft.format = mailrs_ffi::WritingFormat::Markdown;
        draft.html = String::new();
        draft.markdown = "Before".into();
        let mail = Arc::clone(&running.mail);
        let got = running.wait(30, mail.insert_template(draft, id)).unwrap();
        assert!(
            got.markdown.starts_with("Before\n\n"),
            "{mode:?}: {:?}",
            got.markdown
        );
        assert!(
            got.markdown.contains("**Ann**"),
            "{mode:?}: {:?}",
            got.markdown
        );
    }
}

#[test]
fn a_template_that_is_gone_says_so() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (_, draft) = writing(&mut running);
        let mail = Arc::clone(&running.mail);
        let err = running
            .wait(30, mail.insert_template(draft, 9999))
            .unwrap_err();
        assert!(
            err.to_string().contains("That template is gone."),
            "{mode:?}: {err}"
        );
    }
}

#[test]
fn saving_a_body_as_a_template_keeps_its_placeholders() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (_, mut draft) = writing(&mut running);
        draft.subject = "Re: {{subject}}".into();
        draft.html = "<p>Hi {{first_name}}, <strong>thanks</strong>.</p>".into();
        let mail = Arc::clone(&running.mail);
        let saved = running
            .wait(
                30,
                mail.save_as_template(draft.clone(), "  Thanks  ".into()),
            )
            .unwrap();
        assert_eq!(saved.said, "Template saved", "{mode:?}");
        let saved = saved.template;
        assert_eq!(saved.name, "Thanks", "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let listed = running.wait(30, mail.composer_templates()).unwrap();
        assert!(listed.iter().any(|t| t.id == saved.id), "{mode:?}");
        // Going in again fills it for whoever the next message goes to.
        let (_, mut next) = writing(&mut running);
        next.to = vec!["Bob Jones <bob@example.com>".into()];
        let mail = Arc::clone(&running.mail);
        let got = running
            .wait(30, mail.insert_template(next, saved.id))
            .unwrap();
        assert!(got.html.contains("Hi Bob"), "{mode:?}: {}", got.html);
        assert!(!got.html.contains("{{"), "{mode:?}");
    }
}

#[test]
fn a_template_leaves_the_signature_and_the_pictures_in_the_message() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (_, mut draft) = writing(&mut running);
        let signature = draft.html.clone();
        assert!(!signature.trim().is_empty(), "{mode:?}: a signed message");
        draft.html = format!(
            "<p>See you there.</p><p><img src=\"cid:a@mailrs\" alt=\"a map\"></p>{signature}"
        );
        let mail = Arc::clone(&running.mail);
        let saved = running
            .wait(30, mail.save_as_template(draft, "Meet".into()))
            .unwrap();
        assert_eq!(saved.said, "Template saved without its pictures", "{mode:?}");
        let kept = on_owner(&mut running, move |core| {
            Box::pin(async move { core.read(mailrs_store::templates::list).await.unwrap() })
        });
        let kept = kept.iter().find(|t| t.id == saved.template.id).unwrap();
        assert_eq!(kept.markdown, "See you there.", "{mode:?}");
    }
}

#[test]
fn a_template_with_no_name_is_refused_in_rusts_words() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        assert_eq!(
            mail.template_name_problem("   ".into()).as_deref(),
            Some("Give the template a name"),
            "{mode:?}"
        );
        assert_eq!(
            mail.template_name_problem("Thanks".into()),
            None,
            "{mode:?}"
        );
        let (_, draft) = writing(&mut running);
        let before = running.wait(30, mail.composer_templates()).unwrap().len();
        let err = running
            .wait(30, mail.save_as_template(draft, " ".into()))
            .unwrap_err();
        assert!(
            err.to_string().contains("Give the template a name"),
            "{mode:?}: {err}"
        );
        let after = running.wait(30, mail.composer_templates()).unwrap().len();
        assert_eq!(before, after, "{mode:?}: nothing was kept");
    }
}

struct Hold {
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl TemplatesHold for Hold {
    fn answering(&self) -> Option<BoxFuture<'static, ()>> {
        let reached = self.reached.clone();
        let release = self.release.clone();
        Some(Box::pin(async move {
            let _ = reached.send(()).await;
            let _ = release.recv().await;
        }))
    }
}

#[test]
fn a_template_inserted_after_the_composer_closed_changes_nothing() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let id = keep(&mut running, "Thanks", "", "Thanks!");
        let (_, draft) = writing(&mut running);
        let (reached, reaching) = async_channel::bounded(1);
        let (let_go, release) = async_channel::bounded(1);
        let mail = Arc::clone(&running.mail);
        let held: Arc<dyn TemplatesHold> = Arc::new(Hold { reached, release });
        let asked = draft.clone();
        let late = running.call(async move { mail.insert_template_holding(asked, id, held).await });
        running.wait(30, reaching.recv()).unwrap();
        let mail = Arc::clone(&running.mail);
        running.wait(30, mail.discard(draft)).unwrap();
        let_go.send_blocking(()).unwrap();
        let answer = running.wait(30, late.recv()).unwrap();
        assert!(
            answer.is_err(),
            "{mode:?}: a closed composer takes no template: {answer:?}"
        );
    }
}
