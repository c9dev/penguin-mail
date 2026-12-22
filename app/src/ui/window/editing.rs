//! The drafts being opened or open in a composer, so a second press of
//! Edit Draft while the first one loads, or after it opened, brings the
//! composer forward instead of opening another on the same draft. Two
//! composers on one draft save over each other.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

type Held<T> = Rc<RefCell<HashMap<String, Option<Weak<T>>>>>;

/// Drafts by key, each with the composer that holds it once there is one.
pub(super) struct Editing<T>(Held<T>);

impl<T> Default for Editing<T> {
    fn default() -> Self {
        Editing(Held::default())
    }
}

/// What a press of Edit Draft comes to.
pub(super) enum Ask<T> {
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
pub(super) struct Claim<T> {
    held: Held<T>,
    key: String,
    kept: bool,
}

impl<T> Claim<T> {
    /// The draft opened in `composer`, which holds it until it closes.
    pub(super) fn keep(mut self, composer: &Rc<T>) {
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
    pub(super) fn ask(&self, key: String) -> Ask<T> {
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
}
