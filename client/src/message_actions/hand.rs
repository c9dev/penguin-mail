//! Handing one stored message to a program: finding it, fetching its
//! bytes and running the action on it, on the engine's runtime, so a slow
//! program never holds up a window.

use mailrs_domain::translate::gettext;
use mailrs_domain::{MessageMeta, Target};

use super::{Event, Facts, Leave, MessageAction, Outcome, TIMEOUT, folder, pick, run};
use crate::core::Core;

/// One message on its way to a program.
#[derive(Debug, Clone)]
pub struct Handing {
    pub event: Event,
    /// The conversation, whose newest message goes, or one message of it.
    pub target: Target,
    /// The address of its account.
    pub account: String,
    /// The mailbox it was picked from, as the window names it.
    pub mailbox: String,
    pub leave: Leave,
}

/// Runs `action` on the message `handing` names, and answers the message
/// as it was then, with how the run ended.
pub async fn hand_over(
    core: &Core,
    action: MessageAction,
    handing: Handing,
) -> anyhow::Result<(MessageMeta, Outcome)> {
    let (actions, db) = (core.actions(), core.db.clone());
    core.call(async move {
        let Handing {
            event,
            target,
            account,
            mailbox,
            leave,
        } = handing;
        let (account_id, thread_id) = (target.account_id, target.thread_id);
        let messages = db
            .read(move |c| mailrs_store::messages::thread_messages(c, account_id, &thread_id))
            .await?;
        let meta = pick(messages, target.message_id.as_deref())
            .ok_or_else(|| anyhow::anyhow!(gettext("the message is gone")))?;
        let raw = actions.export_message(account_id, &meta.id).await?;
        let facts = Facts::of(event, &meta, &account, &mailbox);
        let outcome = run(&action, &raw, &facts, &folder(), TIMEOUT, leave).await;
        Ok::<_, anyhow::Error>((meta, outcome))
    })
    .await
}
