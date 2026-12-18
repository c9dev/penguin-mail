//! Saving the selected conversations as an mbox file: the name, and the
//! words for how it went. `client::export_words` holds both; this reads
//! the subjects the name needs from the store.

use std::path::PathBuf;
use std::rc::Rc;

use mailrs_client::export_words as words;
use mailrs_domain::Target;

use crate::ThreadKey;
use crate::owner::Owned;

/// The file name for `keys`: the one conversation's own, or their count.
/// Empty when none of them is stored.
pub(crate) async fn name_of(owned: &Rc<Owned>, keys: &[ThreadKey]) -> String {
    let wanted: Vec<(i64, String)> = keys
        .iter()
        .map(|k| (k.account, k.thread_id.clone()))
        .collect();
    let rows = owned
        .core
        .read(move |c| {
            let mut rows = Vec::new();
            for (account, id) in &wanted {
                if let Some(thread) = mailrs_store::threads::get_thread(c, *account, id)? {
                    rows.push((thread.subject, thread.last_message_at));
                }
            }
            Ok(rows)
        })
        .await
        .unwrap_or_default();
    if rows.is_empty() {
        String::new()
    } else {
        words::selection_file(&rows)
    }
}

/// Writes `wanted` to the mbox file `to`, named `name` in the words that
/// follow. A conversation from an account that is not connected stops the
/// export before anything is written.
pub(crate) async fn write_mbox(
    owned: &Rc<Owned>,
    wanted: Vec<Target>,
    name: &str,
    to: String,
) -> String {
    if wanted
        .iter()
        .any(|target| owned.core.account(target.account_id).is_none())
    {
        return words::not_connected_line();
    }
    let actions = owned.core.actions();
    let path = PathBuf::from(to);
    let written = owned
        .core
        .call(async move {
            actions.export_mbox_file(&wanted, &path).await?;
            Ok::<(), anyhow::Error>(())
        })
        .await;
    said(written, name)
}

/// "Saved {file}", or why not.
pub(crate) fn said(written: anyhow::Result<()>, name: &str) -> String {
    match written {
        Ok(()) => words::saved_line(name),
        Err(err) => words::failed_line(&err.to_string()),
    }
}
