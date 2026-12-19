//! Showing a loose message in a conversation of its own, and asking its
//! title. The messages are read and held by `crate::loose`.

use mailrs_client::open_thread::Loose;
use mailrs_client::open_thread::loose::window_title;

use super::{OpenConversation, ThreadHandle};
use crate::FfiError;
use crate::loose::TitleData;

#[uniffi::export]
impl ThreadHandle {
    /// Shows the loose message `id` names, in place of whatever was
    /// there. An id shows once: a second call, or one for an id that was
    /// forgotten, fails. Answers when the message is on its way, not
    /// when it is drawn.
    pub async fn show_loose(&self, id: u64) -> Result<(), FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move {
                let Some(open) = open else {
                    return Err(FfiError::Closed);
                };
                let Some(loose) = owned.loose.take(id) else {
                    return Err(FfiError::failed("this message is no longer waiting"));
                };
                open.show_loose(loose);
                Ok(())
            })
        })
        .await?
    }

    /// Lets go of a loose message this conversation's preview held for a
    /// window that will not open, as when the person left the
    /// conversation while it came.
    pub fn forget_loose(&self, id: u64) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        mail.post(move |owned| {
            owned.loose.take(id);
        });
    }

    /// The title and subtitle of the loose message on screen, or None
    /// before it is there or when the conversation shows a stored thread.
    pub async fn title(&self) -> Result<Option<TitleData>, FfiError> {
        Ok(self
            .read_open(|open| {
                open.is_loose().then(|| {
                    let (title, subtitle) = window_title(open);
                    let target = open.target();
                    TitleData {
                        title,
                        subtitle,
                        key: crate::ThreadKey {
                            account: target.account_id,
                            thread_id: target.thread_id,
                            message_id: target.message_id,
                        },
                    }
                })
            })
            .await?
            .flatten())
    }
}

impl OpenConversation {
    pub(super) fn show_loose(&self, loose: Loose) {
        self.leave_previews();
        let run = self.run();
        self.ports
            .spawn(Box::pin(async move { run.open_loose(loose).await }));
    }
}
