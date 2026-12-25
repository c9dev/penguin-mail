//! The Mac text-editing keys GTK does not bind: Ctrl+A/E/F/B/N/P/D/H/K/T/O/Y,
//! Cmd+Delete, Option+Delete and Option+Up/Down. One key controller on every
//! window, so each text field and the message body get them alike.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use gtk::gdk::{Key, ModifierType as M};
use gtk::prelude::*;
use gtk::{DeleteType, MovementStep, glib};

#[derive(Debug, PartialEq)]
pub enum Act {
    Move(MovementStep, i32),
    Delete(DeleteType, i32),
    /// Delete to the start of the line as it is shown, or what Backspace
    /// deletes when the cursor is there already.
    ToLineStart,
    Backspace,
    /// Delete to the end of the line and keep the text for [`Act::Yank`].
    Kill,
    Yank,
    Transpose,
    /// A newline after the cursor, which stays where it is.
    OpenLine,
}

/// What `key` with `mods` does in a field. `multiline` is true in a text view.
pub fn action(key: Key, mods: M, multiline: bool) -> Option<Act> {
    use Act::*;
    let mods = mods & (M::CONTROL_MASK | M::SHIFT_MASK | M::ALT_MASK | M::META_MASK);
    let line = |n| Move(MovementStep::DisplayLines, n);
    let act = if mods == M::CONTROL_MASK {
        match key.to_lower() {
            Key::a => Move(MovementStep::DisplayLineEnds, -1),
            Key::e => Move(MovementStep::DisplayLineEnds, 1),
            Key::f => Move(MovementStep::VisualPositions, 1),
            Key::b => Move(MovementStep::VisualPositions, -1),
            Key::n if multiline => line(1),
            Key::p if multiline => line(-1),
            Key::d => Delete(DeleteType::Chars, 1),
            Key::h => Backspace,
            Key::k => Kill,
            Key::y => Yank,
            Key::t => Transpose,
            Key::o if multiline => OpenLine,
            _ => return None,
        }
    } else if mods == M::META_MASK && key == Key::BackSpace {
        ToLineStart
    } else if mods == M::ALT_MASK {
        match key {
            Key::Delete => Delete(DeleteType::WordEnds, 1),
            Key::Up if multiline => Move(MovementStep::ParagraphEnds, -1),
            Key::Down if multiline => Move(MovementStep::ParagraphEnds, 1),
            _ => return None,
        }
    } else {
        return None;
    };
    Some(act)
}

/// The character range Ctrl+K deletes: to the end of the line, or the line
/// break when the cursor already sits there. None at the end of the text.
pub fn kill_range(text: &str, cursor: usize) -> Option<(usize, usize)> {
    let rest = text.chars().skip(cursor);
    let line = rest.clone().take_while(|c| *c != '\n').count();
    let end = if line == 0 { cursor + 1 } else { cursor + line };
    (end <= text.chars().count()).then_some((cursor, end))
}

/// Ctrl+T: the two characters around the cursor swapped, or the two before
/// it at the end of a line. Returns the range, its new text and the cursor.
pub fn transpose(text: &str, cursor: usize) -> Option<(usize, usize, String, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let at = if cursor >= chars.len() || chars[cursor] == '\n' {
        cursor.checked_sub(1)?
    } else {
        cursor
    };
    let (a, b) = (*chars.get(at.checked_sub(1)?)?, *chars.get(at)?);
    (a != '\n' && b != '\n').then(|| (at - 1, at + 1, [b, a].iter().collect(), at + 1))
}

thread_local! {
    /// What Ctrl+K last deleted, for Ctrl+Y.
    // shortcut: one entry, and a second Ctrl+K replaces it; upgrade to a ring if asked.
    static KILLED: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// A text view or an entry's text, edited through the same few calls.
enum Field {
    View(gtk::TextView),
    Entry(gtk::Text),
}

impl Field {
    fn of(widget: &gtk::Widget) -> Option<Self> {
        if let Some(view) = widget.downcast_ref::<gtk::TextView>() {
            Some(Self::View(view.clone()))
        } else {
            widget
                .downcast_ref::<gtk::Text>()
                .map(|t| Self::Entry(t.clone()))
        }
    }

    fn editable(&self) -> bool {
        match self {
            Self::View(v) => v.is_editable(),
            Self::Entry(t) => t.is_editable(),
        }
    }

    /// The text, and the cursor as a character offset.
    fn text(&self) -> (String, usize) {
        match self {
            Self::View(v) => {
                let b = v.buffer();
                // `slice` keeps a character for each picture, as the cursor's
                // position counts one; `text` leaves them out and every index
                // after a picture came out one letter too far.
                let text = b.slice(&b.start_iter(), &b.end_iter(), true).to_string();
                (text, b.cursor_position() as usize)
            }
            Self::Entry(t) => (t.text().to_string(), t.position() as usize),
        }
    }

    /// Swap `start..end` for `with`, then put the cursor at `cursor`.
    fn replace(&self, start: usize, end: usize, with: &str, cursor: usize) {
        match self {
            Self::View(v) => {
                let b = v.buffer();
                b.begin_user_action();
                let mut at = b.iter_at_offset(start as i32);
                b.delete(&mut at, &mut b.iter_at_offset(end as i32));
                b.insert(&mut at, with);
                b.end_user_action();
                b.place_cursor(&b.iter_at_offset(cursor as i32));
            }
            Self::Entry(t) => {
                t.delete_text(start as i32, end as i32);
                t.insert_text(with, &mut (start as i32));
                t.set_position(cursor as i32);
            }
        }
    }

    fn secret(&self) -> bool {
        matches!(self, Self::Entry(t) if !t.property::<bool>("visibility"))
    }

    fn emit(&self, signal: &str, args: &[&dyn glib::value::ToValue]) {
        match self {
            Self::View(v) => v.emit_by_name::<()>(signal, args),
            Self::Entry(t) => t.emit_by_name::<()>(signal, args),
        }
    }

    fn run(&self, act: Act) -> bool {
        let editing = !matches!(act, Act::Move(..));
        if editing && !self.editable() {
            return false;
        }
        let (text, cursor) = self.text();
        match act {
            Act::Move(step, n) => self.emit("move-cursor", &[&step, &n, &false]),
            Act::Delete(kind, n) => self.emit("delete-from-cursor", &[&kind, &n]),
            Act::ToLineStart => match self {
                // GTK's text view does nothing when asked for this by its
                // own signal, `delete-from-cursor` with `DisplayLineEnds`.
                Self::View(v) => {
                    let b = v.buffer();
                    let mut end = b.iter_at_offset(cursor as i32);
                    let mut start = end;
                    v.backward_display_line_start(&mut start);
                    // Backspace has the rest: a selection, the start of a
                    // line, and a list's marker, which is no text to delete.
                    if b.has_selection()
                        || start == end
                        || !b.delete_interactive(&mut start, &mut end, true)
                    {
                        self.emit("backspace", &[]);
                    }
                    v.reset_im_context();
                    v.scroll_mark_onscreen(&b.get_insert());
                }
                Self::Entry(_) => {
                    self.emit("delete-from-cursor", &[&DeleteType::DisplayLineEnds, &-1])
                }
            },
            Act::Backspace => self.emit("backspace", &[]),
            Act::Kill => {
                let Some((a, b)) = kill_range(&text, cursor) else {
                    return true;
                };
                if !self.secret() {
                    let cut = text.chars().skip(a).take(b - a).collect();
                    KILLED.with(|k| *k.borrow_mut() = cut);
                }
                self.replace(a, b, "", a);
            }
            Act::Yank => {
                let yanked = KILLED.with(|k| k.borrow().clone());
                self.replace(cursor, cursor, &yanked, cursor + yanked.chars().count());
            }
            Act::Transpose => {
                if let Some((a, b, swapped, after)) = transpose(&text, cursor) {
                    self.replace(a, b, &swapped, after);
                }
            }
            Act::OpenLine => self.replace(cursor, cursor, "\n", cursor),
        }
        true
    }
}

/// Give `window` the keys. The capture phase runs before the field's own
/// bindings, which would otherwise take Ctrl+A and Ctrl+F.
pub fn install(window: &gtk::Window) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = window.downgrade();
    keys.connect_key_pressed(move |_, key, _, mods| {
        let Some(field) = weak
            .upgrade()
            .and_then(|w| gtk::prelude::GtkWindowExt::focus(&w))
            .and_then(|w| Field::of(&w))
        else {
            return glib::Propagation::Proceed;
        };
        let multiline = matches!(field, Field::View(_));
        match action(key, mods, multiline).is_some_and(|a| field.run(a)) {
            true => glib::Propagation::Stop,
            false => glib::Propagation::Proceed,
        }
    });
    window.add_controller(keys);
}

#[cfg(test)]
pub(crate) fn press(view: &gtk::TextView, key: Key, mods: M) {
    let act = action(key, mods, true).expect("the key is bound");
    assert!(Field::View(view.clone()).run(act));
}

/// Presses Cmd+Delete in a real field of each kind, on the one GTK test
/// thread: what the key asks GTK for says nothing of what GTK does.
#[cfg(test)]
pub(crate) fn check_command_delete() {
    let press = |field: &Field| {
        let act = action(
            Key::BackSpace,
            M::META_MASK,
            matches!(field, Field::View(_)),
        );
        assert!(field.run(act.expect("Cmd+Delete is bound")));
        field.text().0
    };
    let view = gtk::TextView::new();
    let buffer = view.buffer();
    buffer.set_text("first line\nsecond line");
    buffer.place_cursor(&buffer.iter_at_offset(17));
    let body = Field::View(view.clone());
    assert_eq!(press(&body), "first line\n line");
    assert_eq!(press(&body), "first line line", "at the start of a line");
    buffer.select_range(&buffer.iter_at_offset(0), &buffer.iter_at_offset(6));
    assert_eq!(press(&body), "line line", "a selection goes instead");
    buffer.place_cursor(&buffer.start_iter());
    assert_eq!(press(&body), "line line", "nothing before the cursor");
    view.set_editable(false);
    buffer.place_cursor(&buffer.end_iter());
    assert!(!body.run(Act::ToLineStart));
    let entry = gtk::Text::new();
    entry.set_text("subject words");
    entry.set_position(8);
    assert_eq!(press(&Field::Entry(entry)), "words");
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: M = M::CONTROL_MASK;

    #[test]
    fn control_keys_move_and_delete() {
        assert_eq!(
            action(Key::a, CTRL, false),
            Some(Act::Move(MovementStep::DisplayLineEnds, -1))
        );
        assert_eq!(
            action(Key::E, CTRL | M::LOCK_MASK, false),
            Some(Act::Move(MovementStep::DisplayLineEnds, 1))
        );
        assert_eq!(action(Key::h, CTRL, false), Some(Act::Backspace));
        assert_eq!(action(Key::k, CTRL, false), Some(Act::Kill));
    }

    #[test]
    fn line_keys_need_a_text_view() {
        assert_eq!(action(Key::n, CTRL, false), None);
        assert_eq!(action(Key::o, CTRL, false), None);
        assert_eq!(
            action(Key::n, CTRL, true),
            Some(Act::Move(MovementStep::DisplayLines, 1))
        );
        assert_eq!(action(Key::o, CTRL, true), Some(Act::OpenLine));
        assert_eq!(action(Key::Up, M::ALT_MASK, false), None);
        assert_eq!(
            action(Key::Up, M::ALT_MASK, true),
            Some(Act::Move(MovementStep::ParagraphEnds, -1))
        );
    }

    #[test]
    fn command_and_option_delete() {
        assert_eq!(
            action(Key::BackSpace, M::META_MASK, false),
            Some(Act::ToLineStart)
        );
        assert_eq!(
            action(Key::Delete, M::ALT_MASK, false),
            Some(Act::Delete(DeleteType::WordEnds, 1))
        );
    }

    #[test]
    fn other_chords_pass_through() {
        assert_eq!(action(Key::a, M::META_MASK, true), None);
        assert_eq!(action(Key::a, CTRL | M::SHIFT_MASK, true), None);
        assert_eq!(action(Key::BackSpace, CTRL, true), None);
        assert_eq!(action(Key::a, M::empty(), true), None);
    }

    #[test]
    fn kill_stops_at_the_line_end() {
        assert_eq!(kill_range("ab\ncd", 1), Some((1, 2)));
        assert_eq!(kill_range("ab\ncd", 2), Some((2, 3)));
        assert_eq!(kill_range("ab\ncd", 3), Some((3, 5)));
        assert_eq!(kill_range("ab", 2), None);
    }

    #[test]
    fn transpose_swaps_around_the_cursor() {
        assert_eq!(transpose("abc", 1), Some((0, 2, "ba".into(), 2)));
        assert_eq!(transpose("abc", 3), Some((1, 3, "cb".into(), 3)));
        assert_eq!(transpose("ab\ncd", 2), Some((0, 2, "ba".into(), 2)));
        assert_eq!(transpose("abc", 0), None);
        assert_eq!(transpose("a\nb", 2), None);
    }
}
