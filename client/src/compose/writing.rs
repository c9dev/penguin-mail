//! Writing with AI from a composer: the menu, what each item asks, which
//! part of the draft a suggestion replaces, and what the review says. Both
//! front ends draw the menu and the review from here; the model call is
//! [`crate::assistant::writing::question`].

use std::sync::Arc;

use anyhow::Result;
use mailrs_domain::AccountId;
use mailrs_domain::translate::{gettext, with_reason};

use crate::assistant::reading::Reader;
use crate::core::Core;
use crate::settings::{AiSettings, Feature};

/// One item of the Write with AI menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Write,
    Improve,
    Correct,
    Translate,
    /// Only for a reply: it reads the conversation.
    Reply,
}

impl Action {
    /// The items, in menu order. Suggest a Reply only shows on a reply.
    pub fn menu(replying: bool) -> Vec<Action> {
        let mut items = vec![
            Action::Write,
            Action::Improve,
            Action::Correct,
            Action::Translate,
        ];
        if replying {
            items.push(Action::Reply);
        }
        items
    }

    /// The name a front end keys its item by.
    pub fn key(self) -> &'static str {
        match self {
            Action::Write => "write",
            Action::Improve => "improve",
            Action::Correct => "correct",
            Action::Translate => "translate",
            Action::Reply => "reply",
        }
    }

    pub fn label(self) -> String {
        match self {
            Action::Write => gettext("Write a Message…"),
            Action::Improve => gettext("Improve Writing…"),
            Action::Correct => gettext("Correct Spelling and Grammar…"),
            Action::Translate => gettext("Translate…"),
            Action::Reply => gettext("Suggest a Reply…"),
        }
    }

    /// The instruction the review starts with, which the person may
    /// change. Write a Message leaves a new line for the notes.
    pub fn request(self) -> String {
        match self {
            Action::Write => format!("{}\n", gettext("Write a message based on these notes:")),
            Action::Improve => gettext("Improve clarity and tone while keeping the meaning."),
            Action::Correct => {
                gettext("Correct spelling and grammar without changing the meaning.")
            }
            Action::Translate => gettext("Translate into the language chosen in AI preferences."),
            Action::Reply => gettext(
                "Suggest a reply to the correspondence. Do not invent facts or commitments.",
            ),
        }
    }

    /// The model setting the item asks: translating has a model of its own.
    pub fn feature(self) -> Feature {
        match self {
            Action::Translate => Feature::Translation,
            _ => Feature::Assistant,
        }
    }

    /// Whether the item reads the conversation and its attachments.
    pub fn reads_conversation(self) -> bool {
        self == Action::Reply
    }
}

/// The menu button's name and tooltip.
pub fn title() -> String {
    gettext("Write with AI")
}

/// What the review says before anything is asked: where the words go and
/// what applying does.
pub fn disclosure(ai: &AiSettings, action: Action) -> Result<String, String> {
    let config = crate::assistant::model_for(ai, action.feature())?;
    Ok(format!(
        "{}\n{}",
        crate::translation::goes_to(&config),
        gettext(
            "Review the suggestion before applying it. It replaces the selected text, or the body above the signature. Formatting in that part is replaced. Only Suggest a Reply can read the conversation and its attachments."
        )
    ))
}

/// What the review says while the model works.
pub fn generating() -> String {
    gettext("Generating suggestion…")
}

/// What the review says once a suggestion came.
pub fn ready() -> String {
    gettext("Review and edit the suggestion, then apply it to the draft.")
}

/// What the review says when the model answered nothing, or was stopped.
pub fn nothing() -> String {
    gettext("No suggestion was applied.")
}

/// What the review says when the model could not answer.
pub fn failed(reason: &impl std::fmt::Display) -> String {
    with_reason(
        &gettext("Could not generate a suggestion: {reason}"),
        reason,
        &[],
    )
}

/// Why `text` cannot replace the held words: it is empty, or the draft
/// changed under the review (`unchanged` is false). `None` lets it apply.
pub fn apply_problem(text: &str, unchanged: bool) -> Option<String> {
    if text.trim().is_empty() {
        Some(nothing())
    } else if !unchanged {
        Some(gettext(
            "The draft changed. Close this dialog and try again.",
        ))
    } else {
        None
    }
}

/// The conversation a reply answers, for Suggest a Reply to read: its
/// messages, and their attachments as far as the settings allow. `None`
/// when the draft answers nothing.
pub async fn reply_reader(
    core: &Core,
    account: AccountId,
    thread: Option<String>,
    ai: &AiSettings,
) -> Result<Option<Reader>> {
    let Some(thread) = thread else {
        return Ok(None);
    };
    let sync = core
        .account(account)
        .ok_or_else(|| anyhow::anyhow!(gettext("That account is not connected.")))?;
    let (s, id) = (Arc::clone(&sync), thread.clone());
    core.call(async move { s.ensure_thread(&id).await }).await?;
    let messages = core
        .read(move |db| mailrs_store::messages::thread_messages(db, account, &thread))
        .await?;
    if messages.is_empty() {
        anyhow::bail!(gettext(
            "The original conversation is no longer available."
        ));
    }
    Ok(Some(
        Reader::lazy(messages, sync).with_files(ai.image_attachments, ai.file_attachments),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_reply_reads_the_conversation_and_translating_has_its_model() {
        for action in [Action::Write, Action::Improve, Action::Correct, Action::Translate] {
            assert!(!action.reads_conversation());
        }
        assert!(Action::Reply.reads_conversation());
        assert_eq!(Action::Translate.feature(), Feature::Translation);
        for action in [Action::Write, Action::Improve, Action::Correct, Action::Reply] {
            assert_eq!(action.feature(), Feature::Assistant);
        }
        assert!(Action::Write.request().ends_with('\n'));
    }

    #[test]
    fn applying_empty_or_stale_text_explains_why() {
        assert!(apply_problem(" \n", true).is_some());
        assert!(apply_problem("Suggested text", false).is_some());
        assert!(apply_problem("Suggested text", true).is_none());
    }
}
