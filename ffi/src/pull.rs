//! Pull to check for mail: the list hands over its touchpad scrolling, and
//! `mailrs_client::pull` says how far the pull has come.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use mailrs_client::pull::Pull;

/// What a pull shows.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PullData {
    /// How much of the way it has come, none to 1.
    pub fraction: f64,
    /// What the indicator says.
    pub words: String,
    /// Check for mail now. Once for each pull.
    pub check: bool,
}

/// The touchpad over the message list, one gesture at a time.
#[derive(Default, uniffi::Object)]
pub struct PullGesture(Mutex<Pull>);

#[uniffi::export]
impl PullGesture {
    #[uniffi::constructor]
    pub fn new() -> Arc<PullGesture> {
        Arc::default()
    }

    /// The fingers went down.
    pub fn begin(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).begin();
    }

    /// The fingers moved by `dx` and `dy` points, up being negative. None
    /// while there is no pull to show.
    pub fn scroll(&self, at_top: bool, dx: f64, dy: f64) -> Option<PullData> {
        let mut pull = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let check = pull.scroll(at_top, dx, dy, Instant::now());
        (pull.fraction() > 0.0).then(|| PullData {
            fraction: pull.fraction(),
            words: pull.words(),
            check,
        })
    }

    /// The fingers lifted, or the list went away.
    pub fn end(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).end();
    }
}
