//! The banner over All Inboxes while sent mail waits on a reply, with
//! Review and Hide Until Next Launch. `client::listing::header` decides
//! where it shows and words it; this counts Follow Up and remembers that
//! the person hid it.

use futures::future::LocalBoxFuture;
use mailrs_client::listing::header::follow_up_banner;
use mailrs_sync::Mailbox;
use mailrs_sync::mailbox::Standard;

use crate::accounts::MailboxKey;
use crate::{FfiError, PenguinMail};

#[uniffi::export]
impl PenguinMail {
    /// The banner's line over `shown`, or None where it does not show: only
    /// over All Inboxes, while some sent conversation waits on a reply,
    /// Follow Up is on and the person has not hidden it. Ask again on
    /// `CountsStale` and when the mailbox changes. Review shows
    /// `MailboxKey::FollowUp`.
    pub async fn follow_up_banner(&self, shown: MailboxKey) -> Result<Option<String>, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<Option<String>, FfiError>> {
                Box::pin(async move {
                    let settings = owned.settings.settings();
                    let mailbox = shown.mailbox(&[], &settings);
                    let hidden = owned.follow_up_hidden.get();
                    // Nothing to count where it cannot show.
                    if follow_up_banner(&mailbox, 1, hidden, &settings).is_none() {
                        return Ok(None);
                    }
                    let lists = owned.core.lists();
                    let view = crate::accounts::view(&settings, None);
                    let counts = owned
                        .core
                        .call(async move {
                            lists
                                .cached_counts(
                                    &[Mailbox::FollowUp],
                                    &Mailbox::Unified(Standard::Inbox),
                                    &view,
                                )
                                .await
                        })
                        .await
                        .map_err(FfiError::failed)?;
                    let waiting = counts
                        .mailboxes
                        .get(&Mailbox::FollowUp)
                        .map_or(0, |n| usize::try_from(*n).unwrap_or(0));
                    Ok(follow_up_banner(&mailbox, waiting, hidden, &settings))
                })
            },
        )
        .await?
    }

    /// Hide Until Next Launch on the banner.
    pub fn hide_follow_up_banner(&self) {
        self.post(|owned| owned.follow_up_hidden.set(true));
    }
}
