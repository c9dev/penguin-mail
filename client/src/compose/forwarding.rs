//! The files a forward carries. A window that shows the message may hold
//! some of them already, such as a loose message's or the ones an engine
//! cut out of an encrypted message; the account is asked for the rest.

use std::sync::Arc;

use mailrs_domain::translate::{fill, gettext, with_reason};

use super::{OutgoingAttachment, forwarded_file};
use crate::core::Core;
use crate::open_thread::Answering;

/// What came of the files a forward carries.
#[derive(Debug, Default)]
pub struct Files {
    pub attachments: Vec<OutgoingAttachment>,
    /// A line for each file that could not be fetched, naming it, so the
    /// writer hears of it before the message goes without it.
    pub missing: Vec<String>,
}

/// The files `answering` sends on. `held` has the bytes the window holds,
/// by a file's place in the message's list. Each file is taken out of it
/// rather than copied: a loose message can hold tens of megabytes of them.
pub async fn files(core: &Core, answering: &Answering, held: Vec<Vec<u8>>) -> Files {
    let mut held: Vec<Option<Vec<u8>>> = held.into_iter().map(Some).collect();
    let sync = core.account(answering.account_id);
    let mut found = Files::default();
    for (index, attachment) in &answering.attachments {
        let name = attachment.filename.clone();
        let mut take = |data| {
            found.attachments.push(forwarded_file(
                attachment.clone(),
                data,
                answering.html.as_deref(),
            ));
        };
        if let Some(bytes) = held.get_mut(*index).and_then(Option::take) {
            take(bytes);
            continue;
        }
        // A part with no id of its own has no bytes to ask for.
        let Some(id) = attachment.attachment_id.clone() else {
            continue;
        };
        let Some(sync) = &sync else {
            found.missing.push(fill(
                &gettext("Could not include {file}: {reason}"),
                &[
                    ("file", &name),
                    ("reason", &gettext("That account is not connected.")),
                ],
            ));
            continue;
        };
        let (s, message) = (Arc::clone(sync), answering.target.id.clone());
        match core
            .call(async move { s.attachment(&message, &id).await })
            .await
        {
            Ok(data) => take(data),
            Err(err) => found.missing.push(with_reason(
                &gettext("Could not include {file}: {reason}"),
                &err,
                &[("file", &name)],
            )),
        }
    }
    found
}

/// What a forward says while the message it forwards is still loading.
pub fn loading() -> String {
    gettext("Loading the message to forward…")
}

/// Why a message whose body would not load was not forwarded: what would
/// go out is the list's one line of preview and none of the files.
pub fn not_loaded() -> String {
    gettext("Could not load the message, so it was not forwarded.")
}
