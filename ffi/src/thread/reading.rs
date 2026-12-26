//! What reading a message offers beyond its page: remembering a sender's
//! pictures, the message's source, and saving it as a file.
//!
//! `client` decides the words, the choices and the names
//! (`images::remember`, `open_thread::source`, `export_words`); this reads
//! the thread on screen, writes where Swift chose, and says how it went.
//! An answer for a conversation that left is dropped, as the thread run's
//! are. A file written for one that left stays written, as GTK keeps an
//! action whose dialog closed.

use std::path::PathBuf;

use mailrs_client::export_words as words;
use mailrs_client::images::{self, Remember};
use mailrs_client::open_thread::run::Desk;
use mailrs_client::open_thread::source;
use mailrs_domain::Target;
use mailrs_store::image_senders;

use super::{OpenConversation, ThreadHandle};
use crate::{FfiError, PenguinMail};

/// What is offered after a thread's pictures loaded, and by Always Load
/// Images: remember this sender, or everyone at their domain.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RememberData {
    /// The toast's question.
    pub line: String,
    pub sender: String,
    pub domain: Option<String>,
    /// The dialog's heading and what it says.
    pub heading: String,
    pub body: String,
    /// The two answers' titles.
    pub from_sender: String,
    pub from_domain: Option<String>,
}

impl From<Remember> for RememberData {
    fn from(offer: Remember) -> RememberData {
        RememberData {
            line: offer.line,
            sender: offer.sender,
            domain: offer.domain,
            heading: offer.heading,
            body: offer.body,
            from_sender: offer.from_sender,
            from_domain: offer.from_domain,
        }
    }
}

/// A message as it arrived.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SourceData {
    /// The window's title.
    pub title: String,
    /// The subject, for the line under the title.
    pub subject: String,
    pub text: String,
    /// The name Save As offers.
    pub file_name: String,
    /// The bytes, for Save As to write as they came.
    pub raw: Vec<u8>,
}

#[uniffi::export]
impl ThreadHandle {
    /// The choices Always Load Images puts to the person for the newest
    /// message on screen, or None when it names no sender.
    pub async fn remember_choices(&self) -> Result<Option<RememberData>, FfiError> {
        Ok(self
            .read_open(|open| {
                open.newest_sender()
                    .map(|from| images::remember(&from).into())
            })
            .await?
            .flatten())
    }

    /// Remembers `sender`, the address the offer named, or their whole
    /// domain, so their pictures load from now on, and shows them when the
    /// thread asked about is still on screen. It is the address the person
    /// saw that is kept, whoever has written since. Says what happened in
    /// words for a toast.
    pub async fn always_load_images(
        &self,
        sender: String,
        domain: bool,
    ) -> Result<String, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move {
                match open {
                    Some(open) => Ok(open.always_load(sender, domain).await),
                    None => Err(FfiError::Closed),
                }
            })
        })
        .await?
    }

    /// The message `message_id` names as it arrived, or the one the
    /// conversation is about when none is named.
    pub async fn source(&self, message_id: Option<String>) -> Result<SourceData, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move {
                match open {
                    Some(open) => open.source(message_id.as_deref()).await,
                    None => Err(FfiError::Closed),
                }
            })
        })
        .await?
    }

    /// The name the conversation on screen is saved under, or None with
    /// nothing on screen.
    pub async fn export_name(&self) -> Result<Option<String>, FfiError> {
        self.read_open(|open| {
            let date = open.messages.last().map(|m| m.date).unwrap_or_default();
            words::conversation_file(&open.subject, date)
        })
        .await
    }

    /// The name one message is saved under, or the newest when none is
    /// named.
    pub async fn export_message_name(
        &self,
        message_id: Option<String>,
    ) -> Result<Option<String>, FfiError> {
        Ok(self
            .read_open(move |open| words::message_file(open, message_id.as_deref()))
            .await?
            .flatten()
            .map(|(_, _, name)| name))
    }

    /// Writes the conversation on screen to the mbox file `to`, which the
    /// person chose, and says how it went.
    pub async fn export_conversation(&self, to: String) -> Result<String, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move {
                let wanted = open.and_then(|open| {
                    open.view.read(|o| {
                        (
                            Target {
                                account_id: o.account_id,
                                thread_id: o.thread_id.clone(),
                                message_id: o.only_message.clone(),
                            },
                            words::conversation_file(
                                &o.subject,
                                o.messages.last().map(|m| m.date).unwrap_or_default(),
                            ),
                        )
                    })
                });
                match wanted {
                    Some((target, name)) => {
                        Ok(crate::export::write_mbox(&owned, vec![target], &name, to).await)
                    }
                    None => Ok(words::open_first_line()),
                }
            })
        })
        .await?
    }

    /// Writes one message to the `.eml` file `to`: the bytes the server
    /// holds, or a loose message's own.
    pub async fn export_message(
        &self,
        message_id: Option<String>,
        to: String,
    ) -> Result<String, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move {
                let Some(open) = open else {
                    return Err(FfiError::Closed);
                };
                Ok(open.export_message(&owned, message_id.as_deref(), to).await)
            })
        })
        .await?
    }
}

impl OpenConversation {
    /// Loads the thread's pictures for this once, if `asked` still
    /// describes it, and offers to remember the newest sender.
    pub(super) fn load_images(&self, asked: &mailrs_client::open_thread::ImagesAsked) {
        if self.view.read(|open| open.answers(asked)) != Some(true) {
            return;
        }
        self.view.allow_images(asked);
        let newest = self.view.read(|open| open.newest_sender()).flatten();
        let offer = images::offer_after_load(newest.as_deref(), &self.ports.image_senders());
        self.view.sink.offer_remember(offer.map(Into::into));
    }

    async fn always_load(&self, from: String, whole_domain: bool) -> String {
        let Some(asked_on) = self.view.read(|o| o.target()) else {
            return images::no_sender_line();
        };
        if from.trim().is_empty() {
            return images::no_sender_line();
        }
        let name = match (whole_domain, images::domain_of(&from)) {
            (true, Some(domain)) => domain.to_string(),
            (true, None) => return images::no_sender_line(),
            (false, _) => from,
        };
        let now = chrono::Utc::now().timestamp_millis();
        let saved = name.clone();
        let written = self
            .ports
            .core
            .write(move |c| {
                image_senders::allow(c, &saved, whole_domain, now)?;
                image_senders::list(c)
            })
            .await;
        self.ports.acted("always_load_images").await;
        match written {
            Ok(list) => {
                self.ports.set_image_senders(list);
                // Only on the thread the person agreed for: another one
                // opened since then may be from someone else entirely.
                if self.view.is_showing(&asked_on)
                    && self
                        .view
                        .read(|open| {
                            open.trust_loads_images()
                                && Desk::images_allowed(&*self.ports, &open.senders())
                        })
                        == Some(true)
                {
                    let asked = self.view.read(|open| open.images_asked());
                    if let Some(asked) = asked {
                        self.view.allow_images(&asked);
                    }
                }
                images::remembered_line(&name, whole_domain)
            }
            Err(err) => images::failed_line(&err.to_string()),
        }
    }

    async fn source(&self, message_id: Option<&str>) -> Result<SourceData, FfiError> {
        let found = self.view.find(|open| {
            let chosen = source::chosen(open, message_id)?;
            let held = open.raw_of(&chosen.message_id);
            Some((open.target(), chosen, held))
        });
        let Some((target, chosen, held)) = found else {
            return Err(FfiError::failed("the message is not on screen"));
        };
        let raw = match held {
            Some(raw) => raw,
            None => {
                let Some(sync) = self.ports.core.account(chosen.account_id) else {
                    return Err(FfiError::failed(words::not_connected_line()));
                };
                let id = chosen.message_id.clone();
                let fetched = self
                    .ports
                    .core
                    .call_for(
                        chosen.account_id,
                        async move { sync.raw_message(&id).await },
                    )
                    .await;
                match fetched {
                    Ok(raw) => raw,
                    Err(err) => {
                        return Err(FfiError::Failed {
                            reason: source::failed_line(&err.to_string()),
                        });
                    }
                }
            }
        };
        self.ports.acted("source").await;
        // The person moved on while the bytes came.
        if self.closed.get() || !self.view.is_showing(&target) {
            return Err(FfiError::Closed);
        }
        Ok(SourceData {
            title: source::title(),
            file_name: source::eml_name(&chosen.subject),
            text: source::text_of(&raw),
            subject: chosen.subject,
            raw: raw.to_vec(),
        })
    }

    async fn export_message(
        &self,
        owned: &std::rc::Rc<crate::owner::Owned>,
        message_id: Option<&str>,
        to: String,
    ) -> String {
        let found = self.view.find(|open| {
            let (account_id, id, name) = words::message_file(open, message_id)?;
            Some((account_id, open.raw_of(&id), id, name))
        });
        let Some((account_id, held, id, name)) = found else {
            return words::open_first_line();
        };
        let path = PathBuf::from(to);
        if let Some(raw) = held {
            let written = owned
                .core
                .call(async move {
                    tokio::task::spawn_blocking(move || std::fs::write(&path, raw.as_slice()))
                        .await??;
                    Ok::<(), anyhow::Error>(())
                })
                .await;
            return crate::export::said(written, &name);
        }
        if owned.core.account(account_id).is_none() {
            return words::not_connected_line();
        }
        let actions = owned.core.actions();
        let written = owned
            .core
            .call(async move {
                let raw = actions.export_message(account_id, &id).await?;
                tokio::task::spawn_blocking(move || std::fs::write(&path, raw.as_slice()))
                    .await??;
                Ok::<(), anyhow::Error>(())
            })
            .await;
        crate::export::said(written, &name)
    }
}

#[uniffi::export]
impl PenguinMail {
    /// The name the selected conversations are saved under, as one mbox
    /// file. Empty when nothing is named.
    pub async fn export_name(&self, keys: Vec<crate::ThreadKey>) -> Result<String, FfiError> {
        self.run(move |owned| Box::pin(async move { crate::export::name_of(&owned, &keys).await }))
            .await
    }

    /// Writes the selected conversations, oldest message first, to the mbox
    /// file `to`, and says how it went.
    pub async fn export(
        &self,
        keys: Vec<crate::ThreadKey>,
        to: String,
    ) -> Result<String, FfiError> {
        self.run(move |owned| {
            Box::pin(async move {
                let name = crate::export::name_of(&owned, &keys).await;
                let wanted = keys
                    .into_iter()
                    .map(|key| Target {
                        account_id: key.account,
                        thread_id: key.thread_id,
                        message_id: key.message_id,
                    })
                    .collect();
                crate::export::write_mbox(&owned, wanted, &name, to).await
            })
        })
        .await
    }
}

#[uniffi::export]
impl PenguinMail {
    /// How much larger or smaller the reading pane draws its text than at
    /// the normal size, as the settings say (1.0 is normal).
    pub async fn text_zoom(&self) -> Result<f64, FfiError> {
        self.run(|owned| Box::pin(async move { owned.settings.settings().text_size.zoom() }))
            .await
    }

    /// Makes the text one step bigger (`step` 1) or smaller (-1), or normal
    /// again (0), keeps it in the settings, and says the zoom now.
    pub async fn step_text_size(&self, step: i32) -> Result<f64, FfiError> {
        self.run(move |owned| {
            Box::pin(async move {
                owned.change_settings(mailrs_client::settings::Change::StepTextSize(step));
                owned.settings.settings().text_size.zoom()
            })
        })
        .await
    }
}
