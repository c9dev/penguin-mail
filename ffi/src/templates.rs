//! Templates in the composer: the list the Templates menu shows, putting
//! one into a message with its placeholders filled, and keeping what is
//! written as a new one.

use mailrs_client::compose::parse_recipients;
use mailrs_client::richtext::RichBody;
use mailrs_client::templates::{self, Filling};
use mailrs_domain::translate::gettext;

use crate::compose::{Answer, DraftData, WritingFormat, accounts, with_outgoing};
use crate::{FfiError, PenguinMail};

/// A saved template as the composer's menu lists it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ComposerTemplate {
    pub id: i64,
    pub name: String,
}

/// A template Save as Template kept, and what to say about it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SavedTemplate {
    pub template: ComposerTemplate,
    pub said: String,
}

/// Lets this crate's tests hold an answer back until the composer closed.
#[cfg(feature = "fake")]
pub trait TemplatesHold: Send + Sync {
    /// Awaited once the template is read and before the draft is changed.
    fn answering(&self) -> Option<futures::future::BoxFuture<'static, ()>>;
}

#[uniffi::export]
impl PenguinMail {
    /// The saved templates, by name.
    pub async fn composer_templates(&self) -> Result<Vec<ComposerTemplate>, FfiError> {
        self.run(|owned| -> Answer<Vec<ComposerTemplate>> {
            Box::pin(async move {
                let saved = owned
                    .core
                    .read(mailrs_store::templates::list)
                    .await
                    .map_err(|err| FfiError::failed(err.to_string()))?;
                Ok(saved
                    .into_iter()
                    .map(|t| ComposerTemplate {
                        id: t.id,
                        name: t.name,
                    })
                    .collect())
            })
        })
        .await?
    }

    /// `draft` with template `id` put in under what is written, its
    /// placeholders filled for this message. A template with a subject
    /// gives it to a message that has none.
    pub async fn insert_template(&self, draft: DraftData, id: i64) -> Result<DraftData, FfiError> {
        self.inserting(draft, id, None).await
    }

    /// Keeps the writer's words in `draft` as a template called `name`,
    /// placeholders and all, so they fill in again the next time it goes
    /// in. The signature, the quote and the pictures stay out of it.
    pub async fn save_as_template(
        &self,
        draft: DraftData,
        name: String,
    ) -> Result<SavedTemplate, FfiError> {
        self.run(move |owned| -> Answer<SavedTemplate> {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let known = accounts(&owned, &settings).await?;
                let signature =
                    with_outgoing(&owned.core, &*owned.settings, &settings, &known, |o| {
                        o.signature(draft.account, &draft.from)
                    });
                let separator = settings.signature_separator;
                let (markdown, left_pictures) = match draft.format {
                    WritingFormat::Markdown => {
                        templates::words_of_markdown(&draft.markdown, &signature, separator)
                    }
                    WritingFormat::Rich => templates::words_of(
                        &RichBody::from_html(&draft.html),
                        &signature,
                        separator,
                    ),
                };
                let template = templates::checked(None, &name, &draft.subject, &markdown)
                    .map_err(|reason| FfiError::Failed { reason })?;
                let name = template.name.clone();
                let id = owned
                    .core
                    .write(move |c| mailrs_store::templates::add(c, &template))
                    .await
                    .map_err(|err| FfiError::Failed {
                        reason: err.to_string(),
                    })?;
                Ok(SavedTemplate {
                    template: ComposerTemplate { id, name },
                    said: templates::saved_line(left_pictures),
                })
            })
        })
        .await?
    }

    /// What is wrong with `name` as a template's name, in words, or nothing
    /// when it will do.
    pub fn template_name_problem(&self, name: String) -> Option<String> {
        templates::checked(None, &name, "", "").err()
    }
}

#[cfg(feature = "fake")]
type Holding = std::sync::Arc<dyn TemplatesHold>;
#[cfg(not(feature = "fake"))]
type Holding = std::convert::Infallible;

impl PenguinMail {
    /// [`PenguinMail::insert_template`], with `hold` deciding when the
    /// answer leaves, for this crate's tests.
    #[cfg(feature = "fake")]
    pub async fn insert_template_holding(
        &self,
        draft: DraftData,
        id: i64,
        hold: std::sync::Arc<dyn TemplatesHold>,
    ) -> Result<DraftData, FfiError> {
        self.inserting(draft, id, Some(hold)).await
    }

    async fn inserting(
        &self,
        draft: DraftData,
        id: i64,
        hold: Option<Holding>,
    ) -> Result<DraftData, FfiError> {
        self.run(move |owned| -> Answer<DraftData> {
            Box::pin(async move {
                owned.composing.composer(&draft)?;
                let found = owned
                    .core
                    .read(mailrs_store::templates::list)
                    .await
                    .map_err(|err| FfiError::failed(err.to_string()))?
                    .into_iter()
                    .find(|template| template.id == id)
                    .ok_or_else(|| FfiError::Failed {
                        reason: gettext("That template is gone."),
                    })?;
                #[cfg(feature = "fake")]
                if let Some(hold) = &hold
                    && let Some(wait) = hold.answering()
                {
                    wait.await;
                }
                #[cfg(not(feature = "fake"))]
                let _ = hold;
                // The writer may have closed the window while the template
                // was read: there is nothing left to put it in.
                owned.composing.composer(&draft)?;
                Ok(put_in(draft, &found))
            })
        })
        .await?
    }
}

/// The body of `draft` as Markdown, whichever way it is written.
fn put_in(mut draft: DraftData, template: &mailrs_store::templates::Template) -> DraftData {
    let mut filling = Filling {
        recipient: draft.to.iter().flat_map(|one| parse_recipients(one)).next(),
        subject: draft.subject.trim().to_string(),
        date: templates::today(chrono::Local::now()),
    };
    let given = match draft.format {
        WritingFormat::Rich => {
            let mut body = RichBody::from_html(&draft.html);
            let given = templates::insert(&mut body, template, &mut filling);
            draft.html = body.to_html();
            given
        }
        WritingFormat::Markdown => {
            let mut body = RichBody::default();
            let given = templates::insert(&mut body, template, &mut filling);
            let filled = body.to_markdown();
            draft.markdown = match draft.markdown.trim_end() {
                "" => filled,
                written => format!("{written}\n\n{filled}"),
            };
            given
        }
    };
    if let Some(subject) = given {
        draft.subject = subject;
    }
    draft
}
