//! Write with AI for the Mac composer: the menu, which part of the body a
//! suggestion replaces, and the suggestion itself, as the GTK composer's
//! dialog asks them of `mailrs_client::compose::writing`.

use std::sync::Arc;

use futures::future::{Either, select};
use mailrs_client::assistant;
use mailrs_client::compose::writing::{self, Action};
use mailrs_client::richtext::RichBody;

use super::{Answer, DraftData, WritingFormat, accounts, collect, with_outgoing};
use crate::{FfiError, PenguinMail};

/// One item of the Write with AI menu.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WritingItem {
    /// What [`PenguinMail::suggest_writing`] takes.
    pub key: String,
    pub label: String,
    /// The instruction the review starts with.
    pub request: String,
}

/// The Write with AI menu of one composer. `offered` is false while no
/// model is set up for the assistant, and the button hides.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WritingMenu {
    pub title: String,
    pub offered: bool,
    pub items: Vec<WritingItem>,
}

/// What the review shows before anything is asked.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WritingReview {
    /// Where the words go and what applying does.
    pub disclosure: String,
    /// The words for the review's states.
    pub generating: String,
    pub ready: String,
    pub nothing: String,
}

/// Lets the Mac stop a suggestion still being written.
#[derive(uniffi::Object)]
pub struct WritingStop {
    asked: async_channel::Sender<()>,
    heard: async_channel::Receiver<()>,
}

#[uniffi::export]
impl WritingStop {
    #[uniffi::constructor]
    pub fn new() -> Arc<WritingStop> {
        let (asked, heard) = async_channel::bounded(1);
        Arc::new(WritingStop { asked, heard })
    }

    pub fn stop(&self) {
        let _ = self.asked.try_send(());
    }
}

/// Why `text` cannot replace the held words, or `None` when it may: the
/// suggestion is empty, or the draft changed under the review.
#[uniffi::export]
pub fn writing_apply_problem(text: String, unchanged: bool) -> Option<String> {
    writing::apply_problem(&text, unchanged)
}

/// Why the held words cannot go to the model: an inline picture in them.
#[uniffi::export]
pub fn writing_held_problem(text: String) -> Option<String> {
    writing::held_problem(&text)
}

#[uniffi::export]
impl PenguinMail {
    /// The menu for the composer `draft` belongs to: Suggest a Reply only
    /// on a reply.
    pub async fn writing_menu(&self, draft: DraftData) -> Result<WritingMenu, FfiError> {
        self.run(move |owned| -> Answer<WritingMenu> {
            Box::pin(async move {
                let composer = owned.composing.composer(&draft)?;
                let replying = composer.base.in_reply_to.is_some();
                let ai = owned.settings.settings().ai;
                Ok(WritingMenu {
                    title: writing::title(),
                    offered: assistant::offers_summary(&ai),
                    items: Action::menu(replying)
                        .into_iter()
                        .map(|action| WritingItem {
                            key: action.key().into(),
                            label: action.label(),
                            request: action.request(),
                        })
                        .collect(),
                })
            })
        })
        .await?
    }

    /// What the review for `key` says first. Fails with the sentence to
    /// show when no model is set up for it.
    pub async fn writing_review(&self, key: String) -> Result<WritingReview, FfiError> {
        self.run(move |owned| -> Answer<WritingReview> {
            Box::pin(async move {
                let action =
                    Action::from_key(&key).ok_or_else(|| FfiError::failed("no such item"))?;
                let ai = owned.settings.settings().ai;
                let disclosure = writing::disclosure(&ai, action)
                    .map_err(|reason| FfiError::Failed { reason })?;
                Ok(WritingReview {
                    disclosure,
                    generating: writing::generating(),
                    ready: writing::ready(),
                    nothing: writing::nothing(),
                })
            })
        })
        .await?
    }

    /// How many leading lines of the body a suggestion replaces when
    /// nothing is selected: the writer's words above the signature and the
    /// quote. Lines are the body's paragraphs, as the composer loads them.
    /// Fails with the sentence to show when the signature moved.
    pub async fn writing_lines(&self, draft: DraftData) -> Result<u32, FfiError> {
        self.run(move |owned| -> Answer<u32> {
            Box::pin(async move {
                owned.composing.composer(&draft)?;
                let settings = owned.settings.settings();
                let known = accounts(&owned, &settings).await?;
                let signature =
                    with_outgoing(&owned.core, &*owned.settings, &settings, &known, |o| {
                        o.signature(draft.account, &draft.from)
                    });
                let separator = settings.signature_separator;
                let held = match draft.format {
                    WritingFormat::Rich => writing::rich_writing_lines(
                        &RichBody::from_html(&draft.html),
                        &signature,
                        separator,
                    ),
                    WritingFormat::Markdown => {
                        let lines: Vec<String> =
                            draft.markdown.split('\n').map(str::to_owned).collect();
                        writing::writing_lines(&lines, &signature, separator)
                    }
                };
                held.map(|lines| lines as u32)
                    .map_err(|reason| FfiError::Failed { reason })
            })
        })
        .await?
    }

    /// A suggestion for `text`, the held words of `draft`, written as the
    /// item `key` asks in `request`. Suggest a Reply reads the conversation
    /// the draft answers. An empty answer when `stop` stopped it; an error
    /// carries the sentence to show.
    pub async fn suggest_writing(
        &self,
        draft: DraftData,
        key: String,
        request: String,
        text: String,
        stop: Arc<WritingStop>,
    ) -> Result<String, FfiError> {
        self.run(move |owned| -> Answer<String> {
            Box::pin(async move {
                let action =
                    Action::from_key(&key).ok_or_else(|| FfiError::failed("no such item"))?;
                let composer = owned.composing.composer(&draft)?;
                let settings = owned.settings.settings();
                let known = accounts(&owned, &settings).await?;
                let draft = with_outgoing(&owned.core, &*owned.settings, &settings, &known, |o| {
                    collect(&composer, draft, o, &settings.compose_defaults)
                });
                let ai = settings.ai.clone();
                let words = |error: anyhow::Error| FfiError::Failed {
                    reason: writing::failed(&format!("{error:#}")),
                };
                let reader = if action.reads_conversation() {
                    let thread = draft
                        .thread_id
                        .clone()
                        .filter(|_| draft.in_reply_to.is_some());
                    let loading = writing::reply_reader(&owned.core, draft.account_id, thread, &ai);
                    match select(Box::pin(loading), Box::pin(stop.heard.recv())).await {
                        Either::Left((reader, _)) => reader.map_err(words)?,
                        Either::Right(_) => return Ok(String::new()),
                    }
                } else {
                    None
                };
                let question = assistant::writing::question(
                    &ai,
                    action.feature(),
                    &request,
                    &text,
                    &draft.subject,
                    action
                        .reads_conversation()
                        .then_some(draft.quoted.as_deref())
                        .flatten(),
                    reader,
                )
                .map_err(|reason| FfiError::Failed {
                    reason: writing::failed(&reason),
                })?;
                let model_stop = question.stop.clone();
                let answer = owned.core.call(question.answer);
                match select(Box::pin(answer), Box::pin(stop.heard.recv())).await {
                    Either::Left((answer, _)) => answer.map_err(words),
                    Either::Right((_, answer)) => {
                        // The model is told to stop and its partial answer
                        // is let go, as the GTK review does.
                        let _ = model_stop.try_send(());
                        let _ = answer.await;
                        Ok(String::new())
                    }
                }
            })
        })
        .await?
    }
}
