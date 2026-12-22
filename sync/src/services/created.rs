//! The contacts a Save made, by the key the editor sent with it, so a Save
//! pressed again after a failure continues the contact it made and does not
//! make a second one.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

#[derive(Debug, Default)]
pub(crate) struct Created(Mutex<VecDeque<(String, String)>>);

impl Created {
    const KEPT: usize = 64;

    /// The id of the contact `key` made, if it made one.
    pub(crate) fn id_of(&self, key: &str) -> Option<String> {
        let held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.iter()
            .find(|(k, _)| k == key)
            .map(|(_, id)| id.clone())
    }

    pub(crate) fn note(&self, key: &str, id: &str) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if held.len() == Self::KEPT {
            held.pop_front();
        }
        held.push_back((key.to_string(), id.to_string()));
    }
}
