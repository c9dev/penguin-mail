//! Writing with AI from a composer: the menu, what each item asks, which
//! part of the draft a suggestion replaces, and what the review says. Both
//! front ends draw the menu and the review from here; the model call is
//! [`crate::assistant::writing::question`].

use std::sync::Arc;

use anyhow::Result;
use mailrs_domain::AccountId;
use mailrs_domain::translate::{gettext, with_reason};

use crate::assistant::reading::Reader;
use crate::compose::{RichBody, rich_signature_span, signature_change};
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

    pub fn from_key(key: &str) -> Option<Action> {
        [
            Action::Write,
            Action::Improve,
            Action::Correct,
            Action::Translate,
            Action::Reply,
        ]
        .into_iter()
        .find(|action| action.key() == key)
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

/// Why the held words cannot go to the model: they hold an inline picture.
pub fn held_problem(text: &str) -> Option<String> {
    text.contains('\u{fffc}')
        .then(|| gettext("Select text without inline images to edit with AI."))
}

/// How many leading lines of a body a suggestion replaces when nothing is
/// selected: the writer's words, above the signature and above a quoted
/// original. `lines` are the body's lines in a Markdown or plain text
/// draft; a rich draft passes its blocks through [`rich_writing_lines`].
/// An error when the signature can no longer be found, so the person
/// selects what to edit instead.
pub fn writing_lines(lines: &[String], signature: &str, separator: bool) -> Result<usize, String> {
    if !signature.trim().is_empty() {
        return signature_change(lines, signature, "", separator)
            .map(|change| change.first)
            .ok_or_else(signature_moved);
    }
    let text = lines.join("\n");
    Ok(match crate::compose::quote_starts_at(&text) {
        Some(at) => text[..at].matches('\n').count(),
        None => lines.len(),
    })
}

/// [`writing_lines`] for a rich body, counted in its blocks.
pub fn rich_writing_lines(body: &RichBody, signature: &str, separator: bool) -> Result<usize, String> {
    rich_signature_span(body.blocks.iter().cloned(), signature, separator)
        .map(|span| span.first)
        .ok_or_else(signature_moved)
}

fn signature_moved() -> String {
    gettext("The signature has changed. Select the text you want AI to edit.")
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

    fn lines(text: &str) -> Vec<String> {
        text.split('\n').map(str::to_owned).collect()
    }

    #[test]
    fn suggest_a_reply_shows_only_on_a_reply() {
        assert!(!Action::menu(false).contains(&Action::Reply));
        assert_eq!(Action::menu(true).last(), Some(&Action::Reply));
        for action in Action::menu(true) {
            assert_eq!(Action::from_key(action.key()), Some(action));
        }
    }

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
        assert!(held_problem("a \u{fffc} picture").is_some());
        assert!(held_problem("words").is_none());
    }

    #[test]
    fn the_words_above_the_signature_are_held() {
        let body = lines("Hi Ann,\n\nSee you there.\n\n-- \nDana\nhttps://dana.example");
        assert_eq!(writing_lines(&body, "Dana\nhttps://dana.example", true), Ok(3));
    }

    #[test]
    fn with_no_signature_the_words_above_the_quote_are_held() {
        let body = lines("Thanks!\n\nOn Monday, Ann wrote:\n> Lunch?");
        assert_eq!(writing_lines(&body, "", true), Ok(2));
        assert_eq!(writing_lines(&lines("Just words"), "", true), Ok(1));
    }

    #[test]
    fn a_signature_that_moved_asks_for_a_selection() {
        let body = lines("Hi\n\n-- \nSomeone else");
        assert!(writing_lines(&body, "Dana", true).is_err());
    }

    #[test]
    fn a_rich_body_holds_its_blocks_above_the_signature() {
        let body = RichBody::from_markdown("Hi Ann,\n\nSee you.\n\n-- \nDana");
        let held = rich_writing_lines(&body, "Dana", true).unwrap();
        assert!(held > 0 && held < body.blocks.len(), "{held} of {}", body.blocks.len());
        let all = rich_writing_lines(&RichBody::from_markdown("Hi Ann,\n\nSee you."), "", true);
        assert_eq!(all, Ok(RichBody::from_markdown("Hi Ann,\n\nSee you.").blocks.len()));
    }
}
