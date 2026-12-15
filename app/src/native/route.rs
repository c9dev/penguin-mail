//! Where the app opens its main window and composers while the native
//! windows stand in for GTK's: at start, from the Dock, from a
//! notification and from a `mailto:` link. Each call says whether the
//! native windows took it; when they did not, the GTK window opens as
//! before. The drafts come from `ffi`, as the native window's own buttons
//! make them.

use std::rc::Rc;
use std::sync::Arc;

use gtk::glib;
use mailrs_client::compose::{Mailto, ReplyKind, mailto_link};
use mailrs_client::listing::on_screen::Reveal;
use mailrs_domain::AccountId;
use mailrs_ffi::{DraftData, FfiError, NativeWindows, ReplyKindData, ThreadKey};

use crate::app::App;

/// Shows the native main window. Swift says when it opened and closed,
/// through `main_window_shown`, so it counts with the app's windows.
pub(crate) fn open_main(app: &Rc<App>) -> bool {
    let Some((_, windows)) = app.native_windows() else {
        return false;
    };
    windows.open_main();
    true
}

/// Opens a native composer on a new message from `account`, filled in
/// from `mailto` when it names anything.
pub(crate) fn new_message(app: &Rc<App>, account: AccountId, mailto: &Mailto) -> bool {
    let Some((mail, windows)) = app.native_windows() else {
        return false;
    };
    let link = (*mailto != Mailto::default()).then(|| mailto_link(mailto));
    glib::spawn_future_local(async move {
        let draft = match link {
            Some(link) => mail.mailto(Some(account), link).await,
            None => mail.blank(Some(account)).await,
        };
        compose(&windows, draft);
    });
    true
}

/// Shows the conversation in the native main window, and for
/// [`Reveal::Reply`] opens a reply to its newest message, as the GTK
/// window does for a notification's Reply.
pub(crate) fn reveal(app: &Rc<App>, account: AccountId, thread_id: String, then: Reveal) -> bool {
    let Some((mail, windows)) = app.native_windows() else {
        return false;
    };
    let key = ThreadKey {
        account,
        thread_id,
        message_id: None,
    };
    windows.open_thread(key.clone());
    if then == Reveal::Reply {
        glib::spawn_future_local(async move {
            let draft = mail.respond(ReplyKindData::Reply, key, None).await;
            compose(&windows, draft);
        });
    }
    true
}

/// Opens a native composer answering or forwarding `message_id` of the
/// stored conversation `thread_id`, for the GTK window's Reply while it is
/// on screen for a handover.
pub(crate) fn respond(
    app: &Rc<App>,
    kind: ReplyKind,
    account: AccountId,
    thread_id: String,
    message_id: String,
) -> bool {
    let Some((mail, windows)) = app.native_windows() else {
        return false;
    };
    let kind = match kind {
        ReplyKind::Reply => ReplyKindData::Reply,
        ReplyKind::ReplyAll => ReplyKindData::ReplyAll,
        ReplyKind::Forward => ReplyKindData::Forward,
    };
    let key = ThreadKey {
        account,
        thread_id,
        message_id: None,
    };
    glib::spawn_future_local(async move {
        let draft = mail.respond(kind, key, Some(message_id)).await;
        compose(&windows, draft);
    });
    true
}

fn compose(windows: &Arc<dyn NativeWindows>, draft: Result<DraftData, FfiError>) {
    match draft {
        Ok(draft) => windows.open_composer(draft),
        Err(err) => tracing::warn!(error = ?err, "could not make the draft for a native composer"),
    }
}
