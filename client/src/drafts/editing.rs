//! The drafts being opened or open in a composer, so a second press of
//! Edit Draft while the first one loads, or after it opened, brings the
//! composer forward instead of opening another on the same draft. Two
//! composers on one draft save over each other.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use mailrs_domain::AccountId;

type Held<T> = Rc<RefCell<HashMap<String, Option<Weak<T>>>>>;

/// Drafts by key, each with the composer that holds it once there is one.
/// The key is [`key`]'s: an account and a message of it.
pub struct Editing<T>(Held<T>);

/// The key of the draft whose message in `account` is `message`.
pub fn key(account: AccountId, message: &str) -> String {
    format!("{account}/{message}")
}

impl<T> Default for Editing<T> {
    fn default() -> Self {
        Editing(Held::default())
    }
}

/// What a press of Edit Draft comes to.
pub enum Ask<T> {
    /// Nothing holds the draft: the caller opens it, then calls
    /// [`Claim::keep`] with the composer.
    Free(Claim<T>),
    /// A composer has it: bring that one forward.
    Open(Rc<T>),
    /// An earlier press is still loading it.
    Loading,
}

/// A draft being opened. Dropped without [`Claim::keep`], as when the
/// open fails, it frees the draft for the next press.
pub struct Claim<T> {
    held: Held<T>,
    key: String,
    kept: bool,
}

impl<T> Claim<T> {
    /// The draft opened in `composer`, which holds it until it closes.
    pub fn keep(mut self, composer: &Rc<T>) {
        self.held
            .borrow_mut()
            .insert(self.key.clone(), Some(Rc::downgrade(composer)));
        self.kept = true;
    }
}

impl<T> Drop for Claim<T> {
    fn drop(&mut self) {
        if !self.kept {
            self.held.borrow_mut().remove(&self.key);
        }
    }
}

impl<T> Editing<T> {
    /// Asks to open the draft named `key`.
    pub fn ask(&self, key: String) -> Ask<T> {
        let mut held = self.0.borrow_mut();
        match held.get(&key) {
            Some(None) => return Ask::Loading,
            Some(Some(composer)) => {
                if let Some(composer) = composer.upgrade() {
                    return Ask::Open(composer);
                }
            }
            None => {}
        }
        held.insert(key.clone(), None);
        Ask::Free(Claim {
            held: Rc::clone(&self.0),
            key,
            kept: false,
        })
    }

    /// `composer` saved its message as the draft named `key`. A save gives
    /// the draft a new message, and a new message its first draft, so
    /// Edit Draft on the row the save made still finds the window.
    pub fn follow(&self, composer: &Rc<T>, key: String) {
        let mut held = self.0.borrow_mut();
        held.retain(|_, by| by.as_ref().is_none_or(|by| by.strong_count() > 0));
        held.insert(key, Some(Rc::downgrade(composer)));
    }

    /// `composer` closed. Every draft it held is free, even while a save
    /// still running keeps it alive.
    pub fn let_go(&self, composer: &Rc<T>) {
        let closed = Rc::downgrade(composer);
        self.0
            .borrow_mut()
            .retain(|_, by| by.as_ref().is_none_or(|by| !by.ptr_eq(&closed)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_press_while_the_draft_loads_opens_nothing() {
        let editing = Editing::<String>::default();
        let first = editing.ask("1/m1".into());
        assert!(matches!(first, Ask::Free(_)));
        assert!(matches!(editing.ask("1/m1".into()), Ask::Loading));
        assert!(matches!(editing.ask("1/m2".into()), Ask::Free(_)));
    }

    #[test]
    fn a_press_after_it_opened_finds_the_composer() {
        let editing = Editing::<String>::default();
        let composer = Rc::new("composer".to_string());
        let Ask::Free(claim) = editing.ask("1/m1".into()) else {
            panic!("the draft was free");
        };
        claim.keep(&composer);
        assert!(
            matches!(editing.ask("1/m1".into()), Ask::Open(open) if Rc::ptr_eq(&open, &composer))
        );
        drop(composer);
        assert!(
            matches!(editing.ask("1/m1".into()), Ask::Free(_)),
            "a closed composer frees its draft"
        );
    }

    #[test]
    fn a_failed_open_frees_the_draft() {
        let editing = Editing::<String>::default();
        drop(editing.ask("1/m1".into()));
        assert!(matches!(editing.ask("1/m1".into()), Ask::Free(_)));
    }

    #[test]
    fn a_save_that_gave_the_draft_a_new_message_keeps_the_composer() {
        let editing = Editing::<String>::default();
        let composer = Rc::new("composer".to_string());
        let Ask::Free(claim) = editing.ask(key(1, "m1")) else {
            panic!("the draft was free");
        };
        claim.keep(&composer);
        editing.follow(&composer, key(1, "m2"));
        for message in ["m1", "m2"] {
            assert!(
                matches!(editing.ask(key(1, message)), Ask::Open(open) if Rc::ptr_eq(&open, &composer)),
                "{message}: the row may name either message"
            );
        }
        assert!(matches!(editing.ask(key(2, "m2")), Ask::Free(_)));
    }

    #[test]
    fn a_closed_composer_frees_its_drafts_while_a_save_still_holds_it() {
        let editing = Editing::<String>::default();
        let composer = Rc::new("composer".to_string());
        editing.follow(&composer, key(1, "m1"));
        editing.let_go(&composer);
        assert!(matches!(editing.ask(key(1, "m1")), Ask::Free(_)));
    }
}
