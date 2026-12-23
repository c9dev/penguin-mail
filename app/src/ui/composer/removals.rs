//! The styles of text the composer's buffer let go of, kept for Undo and
//! Redo to put back.
//!
//! GTK's undo history records the characters a change inserted or deleted
//! and none of their tags, so an Undo that brings deleted words back brings
//! them back plain. The editor keeps each stretch of deleted text here with
//! the tags it carried, and when Undo or Redo inserts the same characters
//! at the same place, it applies those tags again. GTK joins a run of
//! Backspace or Delete presses into one step, so a deletion next to the one
//! before it is also kept joined to it.
//!
//! A picture inside a deleted stretch comes back from GTK's history as a
//! bare object replacement character, so the stretch keeps the picture as
//! well, for the editor to show again in that character's place.
//!
//! A picture beside a deleted stretch stays in the buffer, since its anchor
//! is not text. Format changes its line kind all the same, so the stretch
//! also keeps the tags of a picture at either end, for Undo and Redo to
//! give back to it.

use std::collections::VecDeque;

/// How many stretches to keep. Older ones fall away, and an Undo that
/// reaches that far back styles the text as typing would.
const KEPT: usize = 128;

/// One stretch of deleted text: the offset it started at, its characters,
/// and the tags over each run of them, as a length in characters and the
/// tags that run carried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal<T, P = ()> {
    pub at: i32,
    pub text: String,
    pub runs: Vec<(i32, Vec<T>)>,
    /// The tags of a picture just before the stretch, and of one just
    /// after it.
    pub picture_before: Option<Vec<T>>,
    pub picture_after: Option<Vec<T>>,
    /// The pictures the stretch held, each with its place in `text` in
    /// characters.
    pub pictures: Vec<(i32, P)>,
}

impl<T: Clone, P: Clone> Removal<T, P> {
    fn length(&self) -> i32 {
        self.text.chars().count() as i32
    }

    /// `self` followed by `after`, starting where `self` starts.
    fn then(&self, after: &Removal<T, P>) -> Removal<T, P> {
        Removal {
            at: self.at,
            text: format!("{}{}", self.text, after.text),
            runs: self.runs.iter().chain(&after.runs).cloned().collect(),
            picture_before: self.picture_before.clone(),
            picture_after: after.picture_after.clone(),
            pictures: self
                .pictures
                .iter()
                .cloned()
                .chain(
                    after
                        .pictures
                        .iter()
                        .map(|(at, picture)| (at + self.length(), picture.clone())),
                )
                .collect(),
        }
    }
}

/// Which way a step of the history is playing back: an Undo walks the
/// steps back, a Redo walks them forward again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Playback {
    Undo,
    Redo,
}

#[derive(Debug)]
pub struct Removals<T, P = ()> {
    kept: VecDeque<Removal<T, P>>,
    /// Where playback stands in the kept stretches. Stretches before it
    /// are what Undo still has to give back, newest first; stretches
    /// from it on are what Redo does, oldest first. Two objects deleted
    /// in the same place read as the same characters at the same offset,
    /// so a plain lookup cannot tell them apart. The cursor can, since
    /// the steps replay in order. A fresh edit cuts the redo side away,
    /// the way GTK drops the steps it belonged to.
    playback: usize,
}

impl<T, P> Default for Removals<T, P> {
    fn default() -> Self {
        Removals {
            kept: VecDeque::new(),
            playback: 0,
        }
    }
}

impl<T: Clone, P: Clone> Removals<T, P> {
    /// Keeps `removal`, and the newest stretch joined to it when the two
    /// touch: a Backspace ends where the stretch before it starts, and a
    /// Delete starts where it starts. A deletion the writer makes is a
    /// fresh edit and cuts the redo side away first. One inside a replay
    /// waits at the cursor instead, where the steps ahead replay in
    /// order, and joins nothing: GTK replays a run of presses as one
    /// deletion already. A deletion an Undo replays is the inserted text
    /// going away again, kept for the Redo ahead; one a Redo replays
    /// becomes the newest step an Undo gives back.
    pub fn removed(&mut self, removal: Removal<T, P>, playback: Option<Playback>) {
        if let Some(direction) = playback {
            self.room();
            let at = self.playback.min(self.kept.len());
            self.kept.insert(at, removal);
            if direction == Playback::Redo {
                self.playback += 1;
            }
            return;
        }
        self.fresh_edit();
        let joined = self.kept.back().and_then(|newest| {
            if removal.at + removal.length() == newest.at {
                Some(removal.then(newest))
            } else if removal.at == newest.at {
                Some(newest.then(&removal))
            } else {
                None
            }
        });
        self.keep(removal);
        if let Some(joined) = joined {
            self.keep(joined);
        }
    }

    fn room(&mut self) {
        if self.kept.len() == KEPT {
            self.kept.pop_front();
            self.playback = self.playback.saturating_sub(1);
        }
    }

    fn keep(&mut self, removal: Removal<T, P>) {
        self.room();
        self.kept.push_back(removal);
        self.playback = self.kept.len();
    }

    /// The newest stretch that held `text` at `at`.
    #[cfg(test)]
    pub fn find(&self, at: i32, text: &str) -> Option<&Removal<T, P>> {
        self.kept
            .iter()
            .rev()
            .find(|removal| removal.at == at && removal.text == text)
    }

    /// The stretch playback asks for: the newest one before the cursor
    /// for an Undo, the oldest one at or after it for a Redo. The match
    /// leaves the kept stretches: its step has played back, and when the
    /// text is deleted again the deletion keeps a stretch of its own, so
    /// a spent match left in place would only shadow the stretches the
    /// steps ahead ask for.
    pub fn find_playback(
        &mut self,
        at: i32,
        text: &str,
        direction: Playback,
    ) -> Option<Removal<T, P>> {
        let matches = |removal: &&Removal<T, P>| removal.at == at && removal.text == text;
        let index = match direction {
            Playback::Undo => self
                .kept
                .iter()
                .enumerate()
                .take(self.playback)
                .rev()
                .find(|(_, removal)| matches(removal))
                .map(|(index, _)| index),
            Playback::Redo => self
                .kept
                .iter()
                .enumerate()
                .skip(self.playback)
                .find(|(_, removal)| matches(removal))
                .map(|(index, _)| index),
        }?;
        let removal = self.kept.remove(index);
        if direction == Playback::Undo {
            self.playback = index;
        }
        removal
    }

    /// A change of the writer's own, not a replay: GTK drops the steps
    /// still waiting to redo, so the stretches kept for them go too, and
    /// the next Undo starts its walk back from the newest.
    pub fn fresh_edit(&mut self) {
        self.kept.truncate(self.playback);
        self.playback = self.kept.len();
    }

    /// Forgets everything, for a body replaced in a way Undo cannot reach.
    pub fn clear(&mut self) {
        self.kept.clear();
        self.playback = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn removal(
        at: i32,
        text: &str,
        runs: &[(i32, &'static str)],
    ) -> Removal<&'static str, &'static str> {
        Removal {
            at,
            text: text.to_string(),
            runs: runs.iter().map(|(n, tag)| (*n, vec![*tag])).collect(),
            picture_before: None,
            picture_after: None,
            pictures: Vec::new(),
        }
    }

    #[test]
    fn playback_tells_identical_stretches_apart_in_order() {
        // Delete table A, then table B in the same place: two stretches
        // the same in place and characters, A the older.
        let mut kept = Removals::default();
        kept.removed(removal(4, "\u{fffc}", &[(1, "table-a")]), None);
        kept.removed(removal(4, "\u{fffc}", &[(1, "table-b")]), None);
        // Undo walks back newest first, so it gives B back, then A; each
        // match leaves, since its step has played back.
        let found = kept
            .find_playback(4, "\u{fffc}", Playback::Undo)
            .expect("the second deleted");
        assert_eq!(found.runs[0].1, vec!["table-b"]);
        let found = kept
            .find_playback(4, "\u{fffc}", Playback::Undo)
            .expect("the first deleted");
        assert_eq!(found.runs[0].1, vec!["table-a"]);
        assert!(
            kept.find_playback(4, "\u{fffc}", Playback::Undo).is_none(),
            "nothing is left further back"
        );
    }

    #[test]
    fn stretches_kept_during_replay_wait_for_the_steps_that_need_them() {
        // Two tables written in the same place, both insertions undone:
        // Undo walks back, so B's text goes first and its stretch is
        // kept, then A's.
        let mut kept = Removals::default();
        kept.removed(
            removal(4, "\u{fffc}", &[(1, "table-b")]),
            Some(Playback::Undo),
        );
        kept.removed(
            removal(4, "\u{fffc}", &[(1, "table-a")]),
            Some(Playback::Undo),
        );
        // Redo replays the insertions forward: A first, then B.
        let found = kept
            .find_playback(4, "\u{fffc}", Playback::Redo)
            .expect("the first insertion back");
        assert_eq!(found.runs[0].1, vec!["table-a"]);
        let found = kept
            .find_playback(4, "\u{fffc}", Playback::Redo)
            .expect("the second insertion back");
        assert_eq!(found.runs[0].1, vec!["table-b"]);
    }

    #[test]
    fn a_deletion_redo_replays_is_the_newest_step_undo_gives_back() {
        let mut kept = Removals::default();
        kept.removed(removal(4, "\u{fffc}", &[(1, "table-a")]), None);
        kept.removed(removal(4, "\u{fffc}", &[(1, "table-b")]), None);
        // Undo gives B back, then Redo deletes it again: the deletion
        // keeps a fresh stretch, and the next Undo finds that one.
        kept.find_playback(4, "\u{fffc}", Playback::Undo);
        kept.removed(
            removal(4, "\u{fffc}", &[(1, "table-b-again")]),
            Some(Playback::Redo),
        );
        let found = kept
            .find_playback(4, "\u{fffc}", Playback::Undo)
            .expect("the replayed deletion");
        assert_eq!(found.runs[0].1, vec!["table-b-again"]);
        let found = kept
            .find_playback(4, "\u{fffc}", Playback::Undo)
            .expect("then the older one");
        assert_eq!(found.runs[0].1, vec!["table-a"]);
    }

    #[test]
    fn a_fresh_edit_drops_the_stretches_still_waiting_to_redo() {
        let mut kept = Removals::default();
        kept.removed(removal(4, "\u{fffc}", &[(1, "table-a")]), None);
        // The insertion of table B undone keeps a stretch for the Redo
        // ahead; a change of the writer's own drops that step from the
        // history GTK keeps, so the stretch goes too.
        kept.removed(
            removal(4, "\u{fffc}", &[(1, "table-b")]),
            Some(Playback::Undo),
        );
        kept.fresh_edit();
        assert!(
            kept.find_playback(4, "\u{fffc}", Playback::Redo).is_none(),
            "the waiting stretch is gone"
        );
        let found = kept
            .find_playback(4, "\u{fffc}", Playback::Undo)
            .expect("the deleted table is still there");
        assert_eq!(found.runs[0].1, vec!["table-a"]);
    }

    #[test]
    fn a_deleted_picture_is_kept_where_it_sat_in_the_stretch() {
        let mut kept = Removals::default();
        kept.removed(
            Removal {
                pictures: vec![(1, "map")],
                ..removal(4, "a\u{fffc}b", &[(3, "plain")])
            },
            None,
        );
        let found = kept.find(4, "a\u{fffc}b").expect("kept");
        assert_eq!(found.pictures, vec![(1, "map")]);
    }

    #[test]
    fn a_picture_deleted_press_by_press_is_kept_in_the_joined_stretch() {
        let mut kept = Removals::default();
        // Backspace takes "x", then the picture before it, then "a".
        kept.removed(removal(6, "x", &[(1, "plain")]), None);
        kept.removed(
            Removal {
                pictures: vec![(0, "map")],
                ..removal(5, "\u{fffc}", &[(1, "plain")])
            },
            None,
        );
        kept.removed(removal(4, "a", &[(1, "plain")]), None);
        let found = kept.find(4, "a\u{fffc}x").expect("joined");
        assert_eq!(found.pictures, vec![(1, "map")]);
        // Delete presses at one place join the other way round.
        let mut kept = Removals::default();
        kept.removed(removal(4, "a", &[(1, "plain")]), None);
        kept.removed(
            Removal {
                pictures: vec![(0, "map")],
                ..removal(4, "\u{fffc}", &[(1, "plain")])
            },
            None,
        );
        let found = kept.find(4, "a\u{fffc}").expect("joined");
        assert_eq!(found.pictures, vec![(1, "map")]);
    }

    #[test]
    fn a_joined_stretch_keeps_the_pictures_at_both_ends() {
        let mut kept = Removals::default();
        kept.removed(
            Removal {
                picture_after: Some(vec!["code-block"]),
                ..removal(7, "b", &[(1, "plain")])
            },
            None,
        );
        kept.removed(
            Removal {
                picture_before: Some(vec!["heading1"]),
                ..removal(6, "a", &[(1, "plain")])
            },
            None,
        );
        let found = kept.find(6, "ab").expect("joined");
        assert_eq!(found.picture_before, Some(vec!["heading1"]));
        assert_eq!(found.picture_after, Some(vec!["code-block"]));
    }

    #[test]
    fn deleted_words_are_found_where_they_were() {
        let mut kept = Removals::default();
        kept.removed(removal(6, "words", &[(5, "bold")]), None);
        assert_eq!(
            kept.find(6, "words"),
            Some(&removal(6, "words", &[(5, "bold")]))
        );
    }

    #[test]
    fn the_same_words_elsewhere_are_not_found() {
        let mut kept = Removals::default();
        kept.removed(removal(6, "words", &[(5, "bold")]), None);
        assert_eq!(kept.find(7, "words"), None);
        assert_eq!(kept.find(6, "word"), None);
    }

    #[test]
    fn the_newest_deletion_of_the_same_words_wins() {
        let mut kept = Removals::default();
        kept.removed(removal(0, "hi", &[(2, "italic")]), None);
        kept.removed(removal(9, "x", &[(1, "plain")]), None);
        kept.removed(removal(0, "hi", &[(2, "bold")]), None);
        assert_eq!(
            kept.find(0, "hi").map(|r| r.runs.clone()),
            Some(vec![(2, vec!["bold"])])
        );
    }

    #[test]
    fn backspaces_in_a_row_are_found_as_one_stretch() {
        let mut kept = Removals::default();
        kept.removed(removal(8, "c", &[(1, "bold")]), None);
        kept.removed(removal(7, "b", &[(1, "plain")]), None);
        kept.removed(removal(6, "a", &[(1, "italic")]), None);
        let found = kept.find(6, "abc").expect("joined");
        assert_eq!(
            found.runs,
            vec![(1, vec!["italic"]), (1, vec!["plain"]), (1, vec!["bold"])]
        );
        // Each press on its own is still there, for a GTK that kept them
        // as separate steps.
        assert!(kept.find(7, "b").is_some());
    }

    #[test]
    fn deletes_in_a_row_are_found_as_one_stretch() {
        let mut kept = Removals::default();
        kept.removed(removal(3, "a", &[(1, "bold")]), None);
        kept.removed(removal(3, "b", &[(1, "plain")]), None);
        let found = kept.find(3, "ab").expect("joined");
        assert_eq!(found.runs, vec![(1, vec!["bold"]), (1, vec!["plain"])]);
    }

    #[test]
    fn deletions_apart_are_not_joined() {
        let mut kept = Removals::default();
        kept.removed(removal(0, "a", &[]), None);
        kept.removed(removal(5, "b", &[]), None);
        assert_eq!(kept.find(0, "ab"), None);
        assert_eq!(kept.find(5, "ab"), None);
    }

    #[test]
    fn old_stretches_fall_away() {
        let mut kept = Removals::default();
        kept.removed(removal(0, "first", &[]), None);
        for at in 0..KEPT as i32 {
            kept.removed(removal(100 + at * 10, "x", &[]), None);
        }
        assert_eq!(kept.find(0, "first"), None);
        assert!(kept.find(100 + (KEPT as i32 - 1) * 10, "x").is_some());
    }

    #[test]
    fn clearing_forgets_everything() {
        let mut kept = Removals::default();
        kept.removed(removal(0, "a", &[]), None);
        kept.clear();
        assert_eq!(kept.find(0, "a"), None);
    }
}
