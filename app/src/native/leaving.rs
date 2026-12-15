//! Quit's step for the native windows, between the held sends and the
//! end: every open native composer keeps what it holds, then the bridge
//! closes. A composer that could not save keeps the app open, where it
//! says why; windows that never answer hold the quit only as long as the
//! held sends may.

use std::future::Future;

use futures::future::{Either, select};

/// What the native composers said when asked to keep their messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Saved {
    /// Every one saved or threw away an empty message.
    Kept,
    /// One could not save, and stays open saying why.
    NotKept,
    /// No answer within the patience.
    NoAnswer,
}

impl Saved {
    /// Whether the app goes on and ends.
    pub(crate) fn leaves(self) -> bool {
        self != Saved::NotKept
    }
}

/// Waits for `saves`, the native windows' answer, or for `patience` to
/// run out, whichever comes first.
pub(crate) async fn wait_for_saves(
    saves: impl Future<Output = bool>,
    patience: impl Future<Output = ()>,
) -> Saved {
    match select(std::pin::pin!(saves), std::pin::pin!(patience)).await {
        Either::Left((true, _)) => Saved::Kept,
        Either::Left((false, _)) => Saved::NotKept,
        Either::Right(_) => Saved::NoAnswer,
    }
}

#[cfg(all(target_os = "macos", feature = "native-mac"))]
pub(crate) use glue::then_leave;

#[cfg(all(target_os = "macos", feature = "native-mac"))]
mod glue {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Arc;

    use gtk::glib;
    use mailrs_client::sending::QUIT_PATIENCE;
    use mailrs_ffi::PenguinMail;

    use super::{Saved, wait_for_saves};

    /// Asks the native windows to keep every composer's message, then
    /// runs `leave` and, when it left, closes the bridge. `leaving` is
    /// the app's, set while this waits so a second Quit does nothing.
    /// Runs on GTK's main thread, so the bridge closes there, and the
    /// handover callback it lets go may only be dropped there.
    pub(crate) fn then_leave(
        mail: Arc<PenguinMail>,
        leaving: Rc<Cell<bool>>,
        leave: impl FnOnce() -> bool + 'static,
    ) {
        let Some(windows) = mail.native_windows() else {
            if leave() {
                mail.close();
            }
            return;
        };
        leaving.set(true);
        glib::spawn_future_local(async move {
            let saved =
                wait_for_saves(windows.save_all(), glib::timeout_future(QUIT_PATIENCE)).await;
            leaving.set(false);
            if !saved.leaves() {
                tracing::warn!("a native composer could not save; staying open");
                return;
            }
            if saved == Saved::NoAnswer {
                tracing::warn!("the native windows did not answer; quitting without them");
            }
            if leave() {
                mail.close();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::future::{pending, ready};

    use futures::executor::block_on;

    use super::{Saved, wait_for_saves};

    #[test]
    fn every_composer_kept_lets_the_app_go() {
        let saved = block_on(wait_for_saves(ready(true), pending()));
        assert_eq!(saved, Saved::Kept);
        assert!(saved.leaves());
    }

    #[test]
    fn a_composer_that_could_not_save_keeps_the_app_open() {
        let saved = block_on(wait_for_saves(ready(false), pending()));
        assert_eq!(saved, Saved::NotKept);
        assert!(!saved.leaves());
    }

    #[test]
    fn windows_that_never_answer_hold_the_quit_only_as_long_as_the_patience() {
        let saved = block_on(wait_for_saves(pending(), ready(())));
        assert_eq!(saved, Saved::NoAnswer);
        assert!(saved.leaves());
    }
}
