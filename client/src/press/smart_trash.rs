//! Trashing from a smart mailbox. A conversation stays in a smart mailbox
//! while a Sent message of it still matches, so trashing it there also
//! offers to trash those Sent messages. The person says yes once, or once
//! for good for that smart mailbox. Both windows ask through here.

use mailrs_domain::Target;
use mailrs_domain::smart::SmartMailbox;
use mailrs_domain::translate::{fill, gettext, with_reason};
use mailrs_sync::Mailbox;

use crate::core::Core;
use crate::settings::{Change, Settings};

/// The question before the Sent messages go too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub heading: String,
    pub body: String,
    /// The yes.
    pub verb: String,
    /// The check box that keeps the yes for this smart mailbox.
    pub remember: String,
}

/// What trashing from a mailbox needs before the mail moves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// Trash as planned: not a smart mailbox, single messages, or no Sent
    /// message matches.
    Plain,
    /// The matching Sent messages go too, as the person allowed for this
    /// smart mailbox.
    Include(Vec<Target>),
    /// Ask first. A yes trashes `sent` too; with the box ticked,
    /// [`remembered`] keeps the yes for the smart mailbox `smart`.
    Ask {
        sent: Vec<Target>,
        question: Question,
        smart: String,
    },
    /// The check failed, so nothing is trashed; the line says why.
    Failed(String),
}

/// The smart mailbox trashing from `mailbox` asks about, when the press
/// reaches whole conversations there.
pub fn smart_of<'a>(mailbox: &'a Mailbox, targets: &[Target]) -> Option<&'a SmartMailbox> {
    match mailbox {
        Mailbox::Smart(smart) if targets.iter().any(|t| t.message_id.is_none()) => Some(smart),
        _ => None,
    }
}

/// The question for the smart mailbox called `name`.
pub fn question(name: &str) -> Question {
    Question {
        heading: gettext("Also Move Sent Messages to Trash?"),
        body: fill(
            &gettext(
                "Sent messages keep these conversations in “{mailbox}”. Move the matching sent messages to Trash too? You can undo this action.",
            ),
            &[("mailbox", name)],
        ),
        verb: gettext("Move to Trash"),
        remember: gettext("Don't Ask Again for This Smart Mailbox"),
    }
}

/// Whether the person allowed the smart mailbox `id` to trash its Sent
/// messages without asking, as the saved settings say now.
fn allowed(settings: &Settings, id: &str) -> bool {
    settings
        .smart_mailboxes
        .iter()
        .find(|m| m.id == id)
        .is_some_and(|m| m.trash_sent_without_asking)
}

/// What trashing `targets` from `mailbox` needs first.
pub async fn check(
    core: &Core,
    mailbox: &Mailbox,
    targets: &[Target],
    settings: &Settings,
) -> Sent {
    let Some(smart) = smart_of(mailbox, targets) else {
        return Sent::Plain;
    };
    let actions = core.actions();
    let (looking, query) = (targets.to_vec(), smart.clone());
    let found = core
        .call(async move { actions.sent_in_smart(&looking, &query).await })
        .await;
    decide(found, smart, settings)
}

/// [`check`]'s answer from what the search found.
fn decide(found: anyhow::Result<Vec<Target>>, smart: &SmartMailbox, settings: &Settings) -> Sent {
    match found {
        Err(err) => Sent::Failed(with_reason(
            &gettext("Could not check sent messages: {reason}"),
            &err,
            &[],
        )),
        Ok(sent) if sent.is_empty() => Sent::Plain,
        Ok(sent) if allowed(settings, &smart.id) => Sent::Include(sent),
        Ok(sent) => Sent::Ask {
            sent,
            question: question(&smart.name),
            smart: smart.id.clone(),
        },
    }
}

/// The change that keeps a yes for the smart mailbox `id`, after the
/// person ticked the box; None for one that is gone.
pub fn remembered(settings: &Settings, id: &str) -> Option<Change> {
    let mut mailbox = settings
        .smart_mailboxes
        .iter()
        .find(|m| m.id == id)
        .cloned()?;
    mailbox.trash_sent_without_asking = true;
    Some(Change::SaveSmartMailbox(Box::new(mailbox)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn smart(id: &str, allowed: bool) -> SmartMailbox {
        SmartMailbox {
            trash_sent_without_asking: allowed,
            unread_count: Default::default(),
            id: id.into(),
            name: "Big mail".into(),
            account: None,
            match_all: true,
            conditions: Vec::new(),
        }
    }

    fn settings(allowed: bool) -> Settings {
        Settings {
            smart_mailboxes: vec![smart("s1", allowed)],
            ..Settings::default()
        }
    }

    fn message(thread: &str, id: &str) -> Target {
        Target {
            message_id: Some(id.into()),
            ..Target::thread(1, thread)
        }
    }

    fn sent() -> Vec<Target> {
        vec![message("t1", "m9")]
    }

    #[test]
    fn only_whole_conversations_in_a_smart_mailbox_ask() {
        let box_ = Mailbox::Smart(smart("s1", false));
        assert!(smart_of(&box_, &[Target::thread(1, "t1")]).is_some());
        assert!(
            smart_of(&box_, &[message("t1", "m1")]).is_none(),
            "a single message keeps no conversation in the mailbox"
        );
        let inbox = Mailbox::Unified(mailrs_sync::mailbox::Standard::Inbox);
        assert!(smart_of(&inbox, &[Target::thread(1, "t1")]).is_none());
    }

    #[test]
    fn matching_sent_mail_is_asked_about_unless_allowed() {
        let mailbox = smart("s1", false);
        assert_eq!(decide(Ok(Vec::new()), &mailbox, &settings(false)), Sent::Plain);
        let Sent::Ask {
            sent: asked,
            question,
            smart,
        } = decide(Ok(sent()), &mailbox, &settings(false))
        else {
            panic!("a match asks");
        };
        assert_eq!((asked, smart.as_str()), (sent(), "s1"));
        assert_eq!(question.heading, "Also Move Sent Messages to Trash?");
        assert!(question.body.contains("“Big mail”"), "{}", question.body);
        assert_eq!(question.remember, "Don't Ask Again for This Smart Mailbox");
        assert_eq!(
            decide(Ok(sent()), &mailbox, &settings(true)),
            Sent::Include(sent()),
            "the saved yes is read from the settings, not the mailbox's copy"
        );
    }

    #[test]
    fn a_failed_search_says_why_and_trashes_nothing() {
        let said = decide(Err(anyhow::anyhow!("offline")), &smart("s1", false), &settings(false));
        assert_eq!(
            said,
            Sent::Failed("Could not check sent messages: offline".into())
        );
    }

    #[test]
    fn a_remembered_yes_saves_the_smart_mailbox() {
        let Some(Change::SaveSmartMailbox(saved)) = remembered(&settings(false), "s1") else {
            panic!("the mailbox is saved");
        };
        assert!(saved.trash_sent_without_asking);
        assert!(remembered(&settings(false), "gone").is_none());
    }
}
