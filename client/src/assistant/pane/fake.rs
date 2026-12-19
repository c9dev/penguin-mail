//! A screen that writes down what it was told.

use std::cell::RefCell;

use super::{Change, Screen};

#[derive(Default)]
pub struct FakeScreen {
    pub changes: RefCell<Vec<Change>>,
    pub allowed: RefCell<Vec<String>>,
}

impl Screen for FakeScreen {
    fn changed(&self, change: Change) {
        self.changes.borrow_mut().push(change);
    }

    fn allow(&self, key: String) {
        self.allowed.borrow_mut().push(key);
    }
}
