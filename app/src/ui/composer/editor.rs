//! The composer's body: one text buffer, and every edit the formatting
//! bar, the keys, the templates and the From row make to it.
//!
//! The buffer holds rich text, where tags carry the styles and the line
//! kinds, or Markdown source. [`Editor`] owns the buffer along with what
//! editing it has to remember: the pictures anchored in it, the style the
//! next typed character takes, and whether an edit in progress is its own.
//! The composer gives it commands and reads the body back out; it never
//! touches a tag.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::ui::safe_popover::{PopoverResult, safe_popup_at};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use mailrs_domain::translate::gettext;

use mailrs_client::compose::pictures;
use super::removals::{Removal, Removals};
use super::richbuffer::{self, Anchors};
use mailrs_client::compose::{
    LineChange, LinePrefix, OutgoingAttachment, Unfolding, signature_change, toggle_prefix,
};
use mailrs_client::richtext::{Align, Block, BlockKind, Font, RichBody, Style, TypeDefaults};
use mailrs_client::settings::ComposeFormat;
use mailrs_client::stray_markdown;
use mailrs_client::templates;

/// The id in a picture's `cid:` source.
fn cid_of(src: &str) -> Option<&str> {
    src.strip_prefix("cid:")
}

/// The composer whose selection `drop` holds.
fn dragged_from(drop: &gdk::Drop) -> Option<Rc<Editor>> {
    let content = drop.drag()?.content();
    let value = content.value(gtk::TextBuffer::static_type()).ok()?;
    let buffer = value.get::<gtk::TextBuffer>().ok()?;
    OPEN.with_borrow(|open| {
        open.iter()
            .filter_map(Weak::upgrade)
            .find(|editor| editor.buffer == buffer)
    })
}

/// The place in the text nearest to a point, in buffer coordinates. GTK
/// names one only for a point on the text itself.
fn place_at(view: &gtk::TextView, x: i32, y: i32) -> gtk::TextIter {
    if let Some(at) = view.iter_at_location(x, y) {
        return at;
    }
    let (mut at, _) = view.line_at_y(y);
    let above = |at: &gtk::TextIter| {
        let shown = view.iter_location(at);
        shown.y() + shown.height() <= y
    };
    let mut next = at;
    while above(&at) && view.forward_display_line(&mut next) && next.line() == at.line() {
        at = next;
    }
    let mut end = at;
    if !end.ends_line() {
        view.forward_display_line_end(&mut end);
    }
    // The start is on the right of a line in a right-to-left script.
    let away = |at: &gtk::TextIter| (view.cursor_locations(Some(at)).0.x() - x).abs();
    if away(&end) < away(&at) { end } else { at }
}

/// The body read out once, in the two forms a draft keeps.
pub struct Written {
    pub markdown: String,
    /// The styled body, while the writer is in rich text.
    pub rich: Option<RichBody>,
}

/// Markdown pasted as styled text, held by marks while the toast that
/// offers the literal text instead is up.
pub struct Pasted {
    start: gtk::TextMark,
    end: gtk::TextMark,
    /// The text the clipboard held.
    markdown: String,
    /// The pasted lines as they first stood in the buffer, to tell them
    /// from lines the writer has edited since.
    shown: String,
}

/// The words a link will go on, held by marks while the dialog that asks
/// for the address is open, so an edit under them cannot lose them.
pub struct Held {
    start: gtk::TextMark,
    end: gtk::TextMark,
    /// The words as they were when the dialog opened.
    pub text: String,
}

/// A picture deleted from the body, kept for an Undo or a Redo that puts
/// back the character that stood for it: the widget that showed it, where
/// the picture comes from, and the words that describe it.
#[derive(Debug, Clone)]
struct KeptPicture {
    widget: gtk::Widget,
    src: String,
    alt: String,
}

/// Rich text as copied or dragged, for what GTK's own copy leaves out:
/// pictures, and in another window every style, since each composer has
/// tags of its own.
#[derive(Clone)]
struct Copied {
    /// The tags `runs` are from, which tell one composer from another.
    tags: gtk::TextTagTable,
    /// The text, with an object replacement character for each picture.
    text: String,
    runs: Vec<(i32, Vec<gtk::TextTag>)>,
    /// The pictures, each with its place in `text` in characters.
    pictures: Vec<(i32, KeptPicture)>,
    /// The files behind those pictures that came with the message.
    files: Vec<OutgoingAttachment>,
    /// What the clipboard held once GTK had filled it.
    content: Option<gdk::ContentProvider>,
}

thread_local! {
    /// The last rich text copied in any composer.
    static COPIED: RefCell<Option<Copied>> = const { RefCell::new(None) };
    /// The open composers, to find the one a drag comes from.
    static OPEN: RefCell<Vec<Weak<Editor>>> = const { RefCell::new(Vec::new()) };
    static WATCHED: Cell<bool> = const { Cell::new(false) };
}

/// Lets go of the last copy once the clipboard holds something else, as it
/// would only take memory. The watch outlives every composer: a copy can
/// be pasted after the window it came from has closed.
fn watch(clipboard: &gdk::Clipboard) {
    if WATCHED.replace(true) {
        return;
    }
    clipboard.connect_changed(|clipboard| {
        // The content is unset while GTK fills the clipboard.
        let stale = COPIED.with_borrow(|copied| {
            copied.as_ref().is_some_and(|copied| {
                copied.content.is_some() && clipboard.content() != copied.content
            })
        });
        if stale {
            COPIED.take();
        }
    });
}

pub struct Editor {
    view: gtk::TextView,
    buffer: gtk::TextBuffer,
    anchors: RefCell<Anchors>,
    format: Cell<ComposeFormat>,
    /// The style the next typed character takes, and where it applies.
    typing: RefCell<Option<(i32, Style, Option<String>)>>,
    /// The writer's default font, size and color, asked as text is typed so
    /// the editor shows what the recipient will get.
    defaults: RefCell<Option<Rc<dyn Fn() -> TypeDefaults>>>,
    /// Text just inserted, waiting for its style: offset and length.
    inserted: RefCell<Vec<(i32, i32)>>,
    /// True while the editor changes the buffer itself, so its own edits
    /// are not styled as typing.
    busy: Cell<bool>,
    /// The tags and pictures of text deleted from a rich body, which Undo
    /// and Redo put back with the text, since GTK's undo history keeps
    /// neither.
    removals: RefCell<Removals<gtk::TextTag, KeptPicture>>,
    /// Pictures going into the body while [`Editor::place`] makes its step
    /// of Undo, each with the offset of the character that stands for it.
    placing: RefCell<Vec<(i32, KeptPicture)>>,
    /// The message's files, which the composer keeps: a picture pasted from
    /// another window brings its own.
    pub files: Rc<RefCell<Vec<OutgoingAttachment>>>,
    /// Told when a picture from another window has brought a file.
    on_files: RefCell<Option<Box<dyn Fn()>>>,
    /// Pictures to show again once the insertion under way is over, each
    /// with the offset of the bare character standing in for it.
    swaps: RefCell<Vec<(i32, KeptPicture)>>,
    /// The picture whose menu is open.
    describing: RefCell<Option<gtk::TextChildAnchor>>,
    /// Told when the writer changes the words that describe a picture.
    on_described: RefCell<Option<Box<dyn Fn()>>>,
    /// True while an Undo or Redo changes the buffer.
    replaying: Cell<bool>,
    /// Where the history the writer unfolded starts in the buffer, and
    /// its blocks, to style them again after a Redo.
    history_start: RefCell<Option<(gtk::TextMark, RichBody)>>,
    /// Lines from the mark to the history's first line: two after
    /// [`Editor::append_history`], which leaves a blank one between, and
    /// fewer once a switch of format has rewritten the body.
    history_gap: Cell<i32>,
    /// What [`Editor::history_present`] said just before the Undo or Redo
    /// that is running. Only a step that changes the answer moves the
    /// history; one that edits the writer's words must leave it alone.
    history_was: Cell<Option<bool>>,
    /// The first and last line an edit touched since the buffer last
    /// settled, so the upkeep after it looks at those and no others.
    touched: Cell<Option<(i32, i32)>>,
    /// The lines whose list numbers wait for the edit's signal to end.
    /// Renumbering changes the text, and a change made while `changed`
    /// is still going leaves GTK's own handlers after it holding stale
    /// iterators.
    renumber: Cell<Option<(i32, i32)>>,
    /// From where to where the edit under way put text in, as offsets, for
    /// [`richbuffer::join_line`] once a paste has brought its tags.
    arrived: Cell<Option<(i32, i32)>>,
    /// True inside a user action. GTK may delete a selection there piece
    /// by piece, around text it may not touch, and a change of ours between
    /// two pieces moves the end it works towards: it never got there.
    acting: Cell<bool>,
    /// True while that action may delete the markers inside the selection.
    loosened: Cell<bool>,
    /// Lines the per-keystroke upkeep looked at, for the checks.
    #[cfg(test)]
    looked_at: Cell<usize>,
    /// Times the styled body was read out of the buffer.
    #[cfg(test)]
    reads: Cell<usize>,
}

impl Editor {
    /// Takes over `view`'s buffer, written as `format`.
    pub fn new(view: &gtk::TextView, format: ComposeFormat) -> Rc<Editor> {
        let buffer = view.buffer();
        richbuffer::install(&buffer);
        let editor = Rc::new(Editor {
            view: view.clone(),
            buffer,
            anchors: RefCell::new(Anchors::new()),
            format: Cell::new(format),
            typing: RefCell::new(None),
            defaults: RefCell::new(None),
            inserted: RefCell::new(Vec::new()),
            busy: Cell::new(false),
            removals: RefCell::new(Removals::default()),
            placing: RefCell::default(),
            files: Rc::default(),
            on_files: RefCell::new(None),
            swaps: RefCell::new(Vec::new()),
            describing: RefCell::new(None),
            on_described: RefCell::new(None),
            replaying: Cell::new(false),
            history_start: RefCell::new(None),
            history_gap: Cell::new(2),
            history_was: Cell::new(None),
            touched: Cell::new(None),
            arrived: Cell::default(),
            renumber: Cell::new(None),
            acting: Cell::new(false),
            loosened: Cell::new(false),
            #[cfg(test)]
            looked_at: Cell::new(0),
            #[cfg(test)]
            reads: Cell::new(0),
        });
        editor.wire();
        OPEN.with_borrow_mut(|open| {
            open.retain(|editor| editor.strong_count() > 0);
            open.push(Rc::downgrade(&editor));
        });
        editor
    }

    /// Typed text takes the style it follows and the kind of its line, and
    /// a cursor that moves away drops a style chosen for the old place.
    fn wire(self: &Rc<Self>) {
        // Read the selection before a cut takes it, and the clipboard once
        // GTK has filled it.
        for signal in ["copy-clipboard", "cut-clipboard"] {
            let weak = Rc::downgrade(self);
            self.view.connect_local(signal, false, move |_| {
                if let Some(editor) = weak.upgrade() {
                    editor.copy();
                }
                None
            });
            let weak = Rc::downgrade(self);
            self.view.connect_local(signal, true, move |_| {
                if let Some(editor) = weak.upgrade() {
                    let content = editor.view.clipboard().content();
                    COPIED.with_borrow_mut(|copied| {
                        if let Some(copied) = copied {
                            copied.content = content;
                        }
                    });
                }
                None
            });
        }
        watch(&self.view.clipboard());
        self.accept_drags();
        // Connected before the composer's own, which leaves a paste that
        // stopped here alone.
        let weak = Rc::downgrade(self);
        self.view.connect_paste_clipboard(move |view| {
            if weak.upgrade().is_some_and(|editor| editor.paste()) {
                view.stop_signal_emission_by_name("paste-clipboard");
            }
        });
        let weak = Rc::downgrade(self);
        self.buffer.connect_insert_text(move |_, at, text| {
            if let Some(editor) = weak.upgrade() {
                let length = text.chars().count() as i32;
                editor.inserted.borrow_mut().push((at.offset(), length));
                let breaks = text.matches('\n').count() as i32;
                editor.touch(at.line(), at.line() + breaks);
            }
        });
        // Connected last of the buffer's handlers that run after GTK's own,
        // so nothing after it reads the iterator a swap makes stale. GTK's
        // replay of a step is still under way, and it records none of it.
        let weak = Rc::downgrade(self);
        self.buffer.connect_local("insert-text", true, move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.swap_pictures();
                editor.renumber_lists();
            }
            None
        });
        let weak = Rc::downgrade(self);
        self.buffer.connect_local("delete-range", true, move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.renumber_lists();
            }
            None
        });
        let weak = Rc::downgrade(self);
        self.buffer.connect_begin_user_action(move |buffer| {
            if let Some(editor) = weak.upgrade() {
                editor.acting.set(true);
                editor.loosened.set(richbuffer::loosen_markers(buffer));
            }
        });
        // Still inside GTK's step of Undo, so one Undo takes it all back.
        let weak = Rc::downgrade(self);
        self.buffer.connect_end_user_action(move |buffer| {
            if let Some(editor) = weak.upgrade() {
                editor.acting.set(false);
                if editor.loosened.take() {
                    richbuffer::fasten_markers(buffer);
                }
                editor.renumber_lists();
            }
        });
        // The line a deletion joins up is the one left to look at.
        let weak = Rc::downgrade(self);
        self.buffer.connect_delete_range(move |_, start, end| {
            if let Some(editor) = weak.upgrade() {
                editor.touch(start.line(), start.line());
                editor.keep_removal(start, end);
            }
        });
        for signal in ["undo", "redo"] {
            for (after, replaying) in [(false, true), (true, false)] {
                let weak = Rc::downgrade(self);
                self.buffer.connect_local(signal, after, move |_| {
                    if let Some(editor) = weak.upgrade() {
                        editor.replaying.set(replaying);
                        if replaying {
                            editor.history_was.set(editor.history_present());
                        } else {
                            editor.drop_orphan_list_kinds();
                        }
                    }
                    None
                });
            }
        }
        let weak = Rc::downgrade(self);
        self.buffer.connect_changed(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.after_edit();
            }
        });
        // After GTK's own handler, once the text is back.
        let weak = Rc::downgrade(self);
        self.buffer.connect_local("redo", true, move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.restyle_history();
            }
            None
        });
        let weak = Rc::downgrade(self);
        self.buffer.connect_mark_set(move |buffer, at, mark| {
            let Some(editor) = weak.upgrade() else { return };
            let cursor = *mark == buffer.get_insert() || *mark == buffer.selection_bound();
            if cursor && !editor.busy.get() && !editor.replaying.get() {
                editor.keep_out_of_marker(at, mark);
            }
        });
        // An arrow key goes past a marker in one press.
        let weak = Rc::downgrade(self);
        self.view
            .connect_move_cursor(move |view, step, count, extend| {
                let Some(editor) = weak.upgrade() else { return };
                if step == gtk::MovementStep::VisualPositions && editor.pass_marker(count, extend) {
                    view.stop_signal_emission_by_name("move-cursor");
                }
            });
        let weak = Rc::downgrade(self);
        self.buffer.connect_cursor_position_notify(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.cursor_moved();
            }
        });
        self.wire_picture_menu();
    }

    /// A right-click on a picture opens a menu of its own, which offers to
    /// change the words that describe it.
    fn wire_picture_menu(self: &Rc<Self>) {
        let actions = gio::SimpleActionGroup::new();
        let describe = gio::SimpleAction::new("describe", None);
        let weak = Rc::downgrade(self);
        describe.connect_activate(move |_, _| {
            if let Some(editor) = weak.upgrade() {
                editor.ask_description();
            }
        });
        actions.add_action(&describe);
        self.view.insert_action_group("picture", Some(&actions));
        // Capture phase, so the press reaches here before the text view
        // opens its own menu, which has nothing for a picture.
        let gesture = gtk::GestureClick::new();
        gesture.set_button(gdk::BUTTON_SECONDARY);
        gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        gesture.connect_pressed(move |gesture, _, x, y| {
            if let Some(editor) = weak.upgrade()
                && editor.offer_picture_menu(x, y)
            {
                gesture.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        self.view.add_controller(gesture);
        // The Menu key and Shift+F10, as the text view's own menu takes
        // them, open the picture's menu when the cursor is beside one, so
        // Describe Picture is in reach of the keyboard. Elsewhere they
        // fall through to the text view's menu.
        let keys = gtk::ShortcutController::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("Menu|<Shift>F10"),
            Some(gtk::CallbackAction::new(move |_, _| {
                let open = weak
                    .upgrade()
                    .is_some_and(|editor| editor.offer_picture_menu_here());
                match open {
                    true => glib::Propagation::Stop,
                    false => glib::Propagation::Proceed,
                }
            })),
        ));
        self.view.add_controller(keys);
    }

    /// Opens the picture menu at `x`, `y` in the view, when a picture is
    /// there. False when there is none.
    fn offer_picture_menu(&self, x: f64, y: f64) -> bool {
        let (bx, by) =
            self.view
                .window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let Some(anchor) = self
            .view
            .iter_at_location(bx, by)
            .and_then(|iter| iter.child_anchor())
        else {
            return false;
        };
        self.open_picture_menu(anchor, gdk::Rectangle::new(x as i32, y as i32, 1, 1))
    }

    /// Opens the picture menu over the picture beside the cursor, for the
    /// keyboard. False when no picture is there.
    fn offer_picture_menu_here(&self) -> bool {
        let cursor = self.buffer.iter_at_mark(&self.buffer.get_insert());
        let mut before = cursor;
        let behind = match before.backward_char() {
            true => before.child_anchor().map(|anchor| (anchor, before)),
            false => None,
        };
        let ahead = cursor.child_anchor().map(|anchor| (anchor, cursor));
        let Some((anchor, at)) = picture_beside(ahead, behind) else {
            return false;
        };
        let place = self.view.iter_location(&at);
        let (x, y) =
            self.view
                .buffer_to_window_coords(gtk::TextWindowType::Widget, place.x(), place.y());
        self.open_picture_menu(
            anchor,
            gdk::Rectangle::new(x, y, place.width().max(1), place.height().max(1)),
        )
    }

    /// Opens the picture menu for `anchor`, pointing at `rect` in the
    /// view. False when the anchor holds no picture of the editor's.
    fn open_picture_menu(&self, anchor: gtk::TextChildAnchor, rect: gdk::Rectangle) -> bool {
        if !self.anchors.borrow().iter().any(|p| p.anchor == anchor) {
            return false;
        }
        self.describing.replace(Some(anchor));
        let menu = gio::Menu::new();
        menu.append(
            Some(&gettext("Describe Picture\u{2026}")),
            Some("picture.describe"),
        );
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        // GTK's model items reach the accessibility bus unnamed.
        crate::ui::name_menu_items(&popover);
        popover.set_parent(&self.view);
        popover.set_has_arrow(false);
        // A closed menu lets go of the view on the next turn of the main
        // loop, once the item that closed it has done its work.
        popover.connect_closed(|popover| {
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        safe_popup_at(&popover, &rect) != PopoverResult::NoMonitors
    }

    /// Asks for the words that describe the picture the menu was opened
    /// on, in a dialog that starts with the words it has.
    fn ask_description(self: &Rc<Self>) {
        let Some(anchor) = self.describing.take() else {
            return;
        };
        let alt = self
            .anchors
            .borrow()
            .iter()
            .find(|p| p.anchor == anchor)
            .map(|p| p.alt.clone())
            .unwrap_or_default();
        let dialog = adw::AlertDialog::new(
            Some(&gettext("Describe Picture")),
            Some(&gettext(
                "Screen readers read these words in place of the picture, and they show where the picture does not load.",
            )),
        );
        let entry = gtk::Entry::builder()
            .placeholder_text(gettext("Description"))
            .text(&alt)
            .activates_default(true)
            .build();
        entry.update_property(&[gtk::accessible::Property::Label(&gettext("Description"))]);
        dialog.set_extra_child(Some(&entry));
        dialog.add_responses(&[("cancel", &gettext("Cancel")), ("save", &gettext("Save"))]);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        let (sender, answer) = async_channel::bounded(1);
        dialog.connect_response(None, move |_, response| {
            let _ = sender.try_send(response.to_string());
        });
        dialog.present(Some(&self.view));
        // An alert dialog puts the focus on its first button once it
        // shows, and the writer came here to type.
        dialog.set_focus(Some(&entry));
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let chosen = answer.recv().await.unwrap_or_default();
            if chosen == "save" && !anchor.is_deleted() {
                this.describe_picture(&anchor, &entry.text());
                if let Some(described) = this.on_described.borrow().as_ref() {
                    described();
                }
            }
            this.view.grab_focus();
        });
    }

    /// Calls `described` each time the writer changes the words that
    /// describe a picture, which changes the message without changing its
    /// text.
    pub fn connect_described(&self, described: impl Fn() + 'static) {
        self.on_described.replace(Some(Box::new(described)));
    }

    /// Keeps the tags of rich text about to be deleted, for an Undo or a
    /// Redo that brings the text back.
    fn keep_removal(&self, start: &gtk::TextIter, end: &gtk::TextIter) {
        // While a step replays, the editor's own deletions only swap a
        // bare character for the picture it stands for.
        if self.format.get() != ComposeFormat::Rich || (self.replaying.get() && self.busy.get()) {
            return;
        }
        let mut before = *start;
        // A picture beside the text keeps the tags it has now, since Undo
        // and Redo leave it in place and change only the text.
        let picture_before = match before.backward_char() {
            true => richbuffer::picture_tags(&before),
            false => None,
        };
        let text = self.buffer.slice(start, end, true).to_string();
        let pictures = self.pictures_in(start.offset(), &text);
        self.removals.borrow_mut().removed(Removal {
            at: start.offset(),
            text,
            runs: richbuffer::tag_runs(start, end),
            picture_before,
            picture_after: richbuffer::picture_tags(end),
            pictures,
        });
    }

    /// The pictures in `text`, which starts at offset `at`, each with its
    /// place in `text`: those the buffer shows, and those going in.
    fn pictures_in(&self, at: i32, text: &str) -> Vec<(i32, KeptPicture)> {
        // The list is out on loan while a whole body is written in, which
        // empties GTK's history, so no Undo will ask for these pictures.
        let Ok(anchors) = self.anchors.try_borrow() else {
            return Vec::new();
        };
        let placing = self.placing.borrow();
        let mut found = Vec::new();
        for (index, character) in text.chars().enumerate() {
            if character != pictures::HELD {
                continue;
            }
            let offset = at + index as i32;
            let shown = self
                .buffer
                .iter_at_offset(offset)
                .child_anchor()
                .and_then(|anchor| {
                    let placed = anchors.iter().find(|p| p.anchor == anchor)?;
                    Some(KeptPicture {
                        widget: anchor.widgets().into_iter().next()?,
                        src: placed.src.clone(),
                        alt: placed.alt.clone(),
                    })
                });
            let going_in = || {
                let (_, picture) = placing.iter().find(|(place, _)| *place == offset)?;
                Some(picture.clone())
            };
            if let Some(picture) = shown.or_else(going_in) {
                found.push((index as i32, picture));
            }
        }
        found
    }

    /// Gives text an Undo or a Redo just put back the tags it had when it
    /// left. False when the text is not one the editor saw deleted.
    fn put_back(&self, offset: i32, length: i32) -> bool {
        let buffer = &self.buffer;
        let text = buffer.slice(
            &buffer.iter_at_offset(offset),
            &buffer.iter_at_offset(offset + length),
            true,
        );
        let Some(removal) = self.removals.borrow().find(offset, &text).cloned() else {
            return false;
        };
        self.swaps.borrow_mut().extend(
            removal
                .pictures
                .iter()
                .map(|(index, picture)| (offset + index, picture.clone())),
        );
        richbuffer::apply_runs(buffer, offset, &removal.runs);
        if let Some(tags) = &removal.picture_before {
            richbuffer::retag_picture(buffer, offset - 1, tags);
        }
        if let Some(tags) = &removal.picture_after {
            richbuffer::retag_picture(buffer, offset + length, tags);
        }
        true
    }

    /// Shows the pictures [`Editor::put_back`] found again, each in place
    /// of the bare character an Undo or a Redo put back for it. It runs
    /// once the insertion that brought the characters is over: a change
    /// made while the `insert-text` signal is still going leaves the
    /// handlers after it holding a stale iterator.
    fn swap_pictures(&self) {
        let swaps: Vec<(i32, KeptPicture)> = self.swaps.borrow_mut().drain(..).collect();
        if swaps.is_empty() {
            return;
        }
        self.busy.set(true);
        for (offset, picture) in swaps {
            if let Some(anchor) = richbuffer::put_picture_back(&self.view, offset, &picture.widget)
            {
                richbuffer::keep_placed(
                    &mut self.anchors.borrow_mut(),
                    richbuffer::Placed {
                        anchor,
                        src: picture.src,
                        alt: picture.alt,
                    },
                );
            }
        }
        self.busy.set(false);
    }

    /// The selected rich text, or `None` with nothing selected or in
    /// Markdown.
    fn selected(&self) -> Option<Copied> {
        let (start, end) = self.buffer.selection_bounds()?;
        if self.format.get() != ComposeFormat::Rich {
            return None;
        }
        let text = self.buffer.slice(&start, &end, true).to_string();
        let pictures = self.pictures_in(start.offset(), &text);
        let shown = |file: &&OutgoingAttachment| {
            let cid = file.content_id.as_deref();
            cid.is_some_and(|cid| pictures.iter().any(|(_, p)| cid_of(&p.src) == Some(cid)))
        };
        Some(Copied {
            tags: self.buffer.tag_table(),
            files: self.files.borrow().iter().filter(shown).cloned().collect(),
            runs: richbuffer::tag_runs(&start, &end),
            text,
            pictures,
            content: None,
        })
    }

    fn copy(&self) {
        if self.buffer.has_selection() {
            COPIED.set(self.selected());
        }
    }

    /// Pastes the last copy with its pictures and styles, while the
    /// clipboard still holds it. False when the view's own paste should run.
    fn paste(&self) -> bool {
        let Some(copied) = COPIED.with_borrow(Option::clone) else {
            return false;
        };
        // GTK's own paste keeps styles between buffers that share their
        // tags, but no pictures.
        let whole = copied.pictures.is_empty() && copied.tags == self.buffer.tag_table();
        if whole
            || !self.takes_rich()
            || copied.content.is_none()
            || self.view.clipboard().content() != copied.content
        {
            return false;
        }
        self.bring_in(copied, true, None);
        true
    }

    fn takes_rich(&self) -> bool {
        self.format.get() == ComposeFormat::Rich && self.view.is_editable()
    }

    /// Puts `copied` in as [`Editor::place`] does, with this composer's own
    /// tags, and the files of its pictures when it is from another one.
    fn bring_in(&self, copied: Copied, replaces_selection: bool, to: Option<&gtk::TextMark>) {
        let Copied {
            tags,
            text,
            mut runs,
            mut pictures,
            files,
            ..
        } = copied;
        let from_elsewhere = tags != self.buffer.tag_table();
        if from_elsewhere {
            for tag in runs.iter_mut().flat_map(|(_, tags)| tags) {
                *tag = richbuffer::same_tag(&self.buffer, tag);
            }
            self.take_files(files, &mut pictures);
        }
        self.place(&text, &runs, pictures, replaces_selection, to);
        self.view.scroll_mark_onscreen(&self.buffer.get_insert());
        if from_elsewhere && let Some(told) = &*self.on_files.borrow() {
            told();
        }
    }

    /// Adds `files` to the message, but for the pictures it has already.
    /// One whose id names another file here, as "image001.png" can in two
    /// replies, gets an id of its own.
    fn take_files(&self, files: Vec<OutgoingAttachment>, pictures: &mut [(i32, KeptPicture)]) {
        let mut own = self.files.borrow_mut();
        let mut ids = Vec::new();
        for mut file in files {
            let Some(old) = file.content_id.take() else {
                continue;
            };
            let same = own.iter().filter(|f| f.data == file.data);
            let new = match same.filter_map(|f| f.content_id.clone()).next() {
                Some(here) => here,
                None => {
                    let taken = own.iter().any(|f| f.content_id.as_ref() == Some(&old));
                    let new = match taken {
                        true => pictures::new_cid(),
                        false => old.clone(),
                    };
                    file.content_id = Some(new.clone());
                    own.push(file);
                    new
                }
            };
            ids.push((old, new));
        }
        for (_, picture) in pictures {
            let cid = cid_of(&picture.src);
            let new = ids.iter().find(|(old, _)| cid == Some(old));
            if let Some((_, new)) = new {
                picture.src = format!("cid:{new}");
            }
        }
    }

    /// Runs `told` when a picture from another window has brought a file.
    pub fn connect_files(&self, told: impl Fn() + 'static) {
        self.on_files.replace(Some(Box::new(told)));
    }

    /// Takes a drag of rich text from a composer, which GTK would drop as
    /// plain text, and leaves every other one to the view.
    fn accept_drags(self: &Rc<Self>) {
        let target = gtk::DropTarget::new(
            gtk::TextBuffer::static_type(),
            gdk::DragAction::COPY | gdk::DragAction::MOVE,
        );
        target.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        target.connect_accept(move |_, drop| {
            let Some(editor) = weak.upgrade() else {
                return false;
            };
            let rich = |from: Rc<Editor>| from.format.get() == ComposeFormat::Rich;
            editor.takes_rich() && dragged_from(drop).is_some_and(rich)
        });
        let weak = Rc::downgrade(self);
        target.connect_motion(move |target, _, _| {
            let moves = target
                .current_drop()
                .zip(weak.upgrade())
                .is_some_and(|(drop, editor)| {
                    editor.moves(&drop) || !drop.actions().contains(gdk::DragAction::COPY)
                });
            match moves {
                true => gdk::DragAction::MOVE,
                false => gdk::DragAction::COPY,
            }
        });
        let weak = Rc::downgrade(self);
        target.connect_drop(move |target, _, x, y| {
            let (Some(editor), Some(drop)) = (weak.upgrade(), target.current_drop()) else {
                return false;
            };
            let Some(from) = dragged_from(&drop) else {
                return false;
            };
            let (x, y) = editor.view.window_to_buffer_coords(
                gtk::TextWindowType::Widget,
                x as i32,
                y as i32,
            );
            let at = place_at(&editor.view, x, y);
            // The view shows where the drop would go by this mark, and hides
            // it only after a drop of its own.
            if let Some(mark) = editor.buffer.mark("gtk_drag_target") {
                mark.set_visible(false);
            }
            editor.drop_in(&from, &at, editor.moves(&drop))
        });
        self.view.add_controller(target);
    }

    /// Text dragged inside one composer moves, unless Ctrl is held. From
    /// one message to another it is copied, and with Shift held GTK then
    /// takes it out of the first.
    fn moves(&self, drop: &gdk::Drop) -> bool {
        drop.actions().contains(gdk::DragAction::MOVE)
            && dragged_from(drop).is_some_and(|from| from.buffer == self.buffer)
    }

    /// Puts what is selected in `from` at `at`, and takes it away from
    /// where it was when it `moves`. GTK deletes the selection after a
    /// move, and finds none left.
    fn drop_in(&self, from: &Editor, at: &gtk::TextIter, moves: bool) -> bool {
        let Some(dragged) = from.selected() else {
            return false;
        };
        let onto_itself = from.buffer == self.buffer
            && self
                .buffer
                .selection_bounds()
                .is_some_and(|(start, end)| start <= *at && *at <= end);
        if onto_itself {
            return false;
        }
        let at = (*at).max(richbuffer::text_start(&self.buffer, at.line()));
        let mark = self.buffer.create_mark(None, &at, true);
        self.bring_in(dragged, moves, Some(&mark));
        self.buffer.delete_mark(&mark);
        self.view.grab_focus();
        true
    }

    fn touch(&self, first: i32, last: i32) {
        let touched = match self.touched.get() {
            Some((from, to)) => (from.min(first), to.max(last)),
            None => (first, last),
        };
        self.touched.set(Some(touched));
    }

    pub fn format(&self) -> ComposeFormat {
        self.format.get()
    }

    /// Puts a draft's body in the buffer: `rich` when it brings its
    /// styling, else `markdown`, styled or as source depending on the
    /// format. The cursor goes to the start.
    pub fn fill(
        &self,
        markdown: &str,
        rich: Option<&RichBody>,
        attachments: &[OutgoingAttachment],
    ) {
        self.busy.set(true);
        match self.format.get() {
            ComposeFormat::Rich => {
                let parsed;
                let body = match rich {
                    Some(rich) => rich,
                    None => {
                        let mut body = RichBody::from_markdown(markdown);
                        // A reply and a forward start with blank lines to
                        // write on, which Markdown drops and the writer
                        // wants back.
                        let room = markdown.chars().take_while(|c| *c == '\n').count().min(2);
                        for _ in 0..room {
                            body.blocks.insert(0, Block::default());
                        }
                        // The signature comes in with the rest, so it takes
                        // the writer's defaults like typed text does.
                        parsed = self.with_defaults(body);
                        &parsed
                    }
                };
                richbuffer::write(
                    &self.view,
                    body,
                    attachments,
                    &mut self.anchors.borrow_mut(),
                );
            }
            ComposeFormat::Markdown => {
                self.anchors.borrow_mut().clear();
                self.buffer.set_text(markdown);
                style_quotes(&self.buffer, 0, self.buffer.line_count());
            }
        }
        self.buffer.place_cursor(&self.buffer.start_iter());
        // The text the draft replaced is beyond the reach of Undo.
        self.removals.borrow_mut().clear();
        self.busy.set(false);
    }

    /// Turns a style on or off: over the selection, or for what comes next.
    /// In Markdown it puts the marks around the selection instead.
    pub fn toggle(&self, tag: &'static str) {
        let buffer = &self.buffer;
        if self.format.get() == ComposeFormat::Markdown {
            let (before, after) = match tag {
                "bold" => ("**", "**"),
                "italic" => ("*", "*"),
                "strike" => ("~~", "~~"),
                "underline" => ("<u>", "</u>"),
                _ => ("`", "`"),
            };
            wrap_selection(buffer, before, after);
            return;
        }
        self.busy.set(true);
        if let Some((start, end)) = buffer.selection_bounds() {
            let on = !whole_selection_has(buffer, tag);
            if on {
                buffer.apply_tag_by_name(tag, &start, &end);
            } else {
                buffer.remove_tag_by_name(tag, &start, &end);
            }
        } else {
            let cursor = buffer.iter_at_mark(&buffer.get_insert());
            let (mut style, link) = self.next_style(&cursor);
            let on = !richbuffer::has(style, tag);
            match tag {
                "bold" => style.bold = on,
                "italic" => style.italic = on,
                "strike" => style.strike = on,
                "underline" => style.underline = on,
                _ => style.code = on,
            }
            *self.typing.borrow_mut() = Some((cursor.offset(), style, link));
        }
        self.busy.set(false);
    }

    /// Paints the selection `color`, or takes the color off when `None`;
    /// with no selection it is what typing takes next. `background` picks
    /// the highlight rather than the text's own color. Markdown has no
    /// color mark, and inline HTML would go out in the plain-text part, so
    /// there the bar hides the pickers and this says nothing.
    pub fn paint(&self, color: Option<[u8; 3]>, background: bool) {
        let buffer = &self.buffer;
        if self.format.get() == ComposeFormat::Markdown {
            return;
        }
        self.busy.set(true);
        if let Some((start, end)) = buffer.selection_bounds() {
            match background {
                true => richbuffer::paint_highlight(buffer, &start, &end, color),
                false => richbuffer::paint_color(buffer, &start, &end, color),
            }
        } else {
            let cursor = buffer.iter_at_mark(&buffer.get_insert());
            let (mut style, link) = self.next_style(&cursor);
            match background {
                true => style.highlight = color,
                false => style.color = color,
            }
            *self.typing.borrow_mut() = Some((cursor.offset(), style, link));
        }
        self.busy.set(false);
    }

    /// Sets the font of the selection, or of what typing takes next, to
    /// `font`; `None` is the mail's own font. Markdown has no font mark, so
    /// there the bar hides the picker and this says nothing.
    pub fn set_font(&self, font: Option<Font>) {
        self.restyle(
            |style| style.font = font,
            |buffer, from, to| richbuffer::set_font(buffer, from, to, font),
        );
    }

    /// Sets the size, in points, of the selection or of what typing takes
    /// next; `None` is the mail's own size.
    pub fn set_size(&self, points: Option<u8>) {
        self.restyle(
            |style| style.size = points,
            |buffer, from, to| richbuffer::set_size(buffer, from, to, points),
        );
    }

    /// Applies one character style to the selection, or to what typing
    /// takes next when nothing is selected.
    fn restyle(
        &self,
        pending: impl FnOnce(&mut Style),
        selected: impl FnOnce(&gtk::TextBuffer, &gtk::TextIter, &gtk::TextIter),
    ) {
        let buffer = &self.buffer;
        if self.format.get() == ComposeFormat::Markdown {
            return;
        }
        self.busy.set(true);
        if let Some((start, end)) = buffer.selection_bounds() {
            selected(buffer, &start, &end);
        } else {
            let cursor = buffer.iter_at_mark(&buffer.get_insert());
            let (mut style, link) = self.next_style(&cursor);
            pending(&mut style);
            *self.typing.borrow_mut() = Some((cursor.offset(), style, link));
        }
        self.busy.set(false);
    }

    /// The kind of the line the cursor is on, for the paragraph styles the
    /// formatting menu marks.
    pub fn block_here(&self) -> BlockKind {
        let cursor = self.buffer.iter_at_mark(&self.buffer.get_insert());
        richbuffer::kind_at(&self.buffer, cursor.line())
    }

    /// The styles the formatting bar should show as on: those of the
    /// selection's first character, or what typing at the cursor would
    /// take. Markdown has none.
    pub fn style_here(&self) -> Style {
        if self.format.get() == ComposeFormat::Markdown {
            return Style::default();
        }
        match self.buffer.selection_bounds() {
            Some((start, _)) => richbuffer::style_at(&start).0,
            None => {
                let cursor = self.buffer.iter_at_mark(&self.buffer.get_insert());
                self.next_style(&cursor).0
            }
        }
    }

    /// The style typing at `at` would take, pending toggles included.
    fn next_style(&self, at: &gtk::TextIter) -> (Style, Option<String>) {
        if let Some((offset, style, link)) = self.typing.borrow().as_ref()
            && *offset == at.offset()
        {
            return (*style, link.clone());
        }
        richbuffer::style_before(at)
    }

    /// Makes the lines the cursor touches a list, a quote, or plain again
    /// when they already were one.
    pub fn list(&self, kind: BlockKind) {
        if self.format.get() == ComposeFormat::Markdown {
            let prefix = match kind {
                BlockKind::Numbered => LinePrefix::Numbered,
                _ => LinePrefix::Bullet,
            };
            prefix_lines(&self.buffer, prefix);
            return;
        }
        self.set_block_lines(kind, true);
    }

    /// Quotes the lines the cursor touches. When every line with words is
    /// quoted already, each loses one level of quote; otherwise the
    /// unquoted ones are quoted one deep and the deeper ones stay as they
    /// are. The lines keep their kind: a quoted bullet is still a bullet.
    /// Markdown does the same with `> `.
    pub fn quote(&self) {
        if self.format.get() == ComposeFormat::Markdown {
            prefix_lines(&self.buffer, LinePrefix::Quote);
            return;
        }
        let buffer = &self.buffer;
        let (first, last) = self.lines_touched();
        let written: Vec<i32> = (first..=last)
            .filter(|line| !richbuffer::is_empty_line(buffer, *line))
            .collect();
        let all = written
            .iter()
            .all(|line| richbuffer::quote_at(buffer, *line) > 0);
        self.in_one_step(|| {
            for line in written {
                let depth = richbuffer::quote_at(buffer, line);
                let wanted = match (all, depth) {
                    (true, depth) => depth - 1,
                    (false, 0) => 1,
                    (false, depth) => depth,
                };
                richbuffer::set_quote(buffer, line, wanted);
            }
        });
    }

    /// Runs `change` as one user action that does not feed back into the
    /// editor's own handlers.
    fn in_one_step(&self, change: impl FnOnce()) {
        self.busy.set(true);
        self.buffer.begin_user_action();
        change();
        self.buffer.end_user_action();
        self.busy.set(false);
    }

    /// The alignment of the line the cursor is on, for the alignment menu.
    pub fn align_here(&self) -> Align {
        let cursor = self.buffer.iter_at_mark(&self.buffer.get_insert());
        richbuffer::align_at(&self.buffer, cursor.line())
    }

    /// Makes the lines the cursor touches sit across the width as `align`
    /// says. Markdown has no alignment mark of its own, so there the
    /// command says nothing, the way the format bar's styles write their
    /// own marks but alignment cannot.
    pub fn align(&self, align: Align) {
        if self.format.get() == ComposeFormat::Markdown {
            return;
        }
        let buffer = &self.buffer;
        let (first, last) = self.lines_touched();
        self.in_one_step(|| {
            for line in first..=last {
                richbuffer::set_align(buffer, line, align);
            }
        });
    }

    /// Makes the lines the cursor touches a paragraph, a heading or a code
    /// block. Unlike a list, these do not toggle back off.
    pub fn set_block(&self, kind: BlockKind) {
        if self.format.get() == ComposeFormat::Markdown {
            let marks = match kind {
                BlockKind::Heading(level) => "#".repeat(level as usize) + " ",
                BlockKind::Code => "    ".to_string(),
                _ => String::new(),
            };
            let buffer = &self.buffer;
            let line = buffer.iter_at_mark(&buffer.get_insert()).line();
            let mut at = buffer
                .iter_at_line(line)
                .unwrap_or_else(|| buffer.end_iter());
            buffer.insert(&mut at, &marks);
            return;
        }
        self.set_block_lines(kind, false);
    }

    fn set_block_lines(&self, kind: BlockKind, toggles: bool) {
        let buffer = &self.buffer;
        let (first, last) = self.lines_touched();
        let same = (first..=last).all(|line| richbuffer::kind_at(buffer, line) == kind);
        let wanted = if toggles && same {
            BlockKind::Paragraph
        } else {
            kind
        };
        self.in_one_step(|| {
            for line in first..=last {
                richbuffer::set_kind(buffer, line, wanted);
            }
            richbuffer::renumber(buffer, first, last);
        });
    }

    /// The first and last line the selection, or the cursor, is on.
    fn lines_touched(&self) -> (i32, i32) {
        match self.buffer.selection_bounds() {
            Some((start, end)) => (start.line(), end.line()),
            None => {
                let cursor = self.buffer.iter_at_mark(&self.buffer.get_insert()).line();
                (cursor, cursor)
            }
        }
    }

    /// Where the writer's own words end: above the signature and the history
    /// they unfolded.
    fn writing_end(&self, signature: &str, separator: bool) -> Result<gtk::TextIter, String> {
        let buffer = &self.buffer;
        let mut end = self
            .history_start
            .borrow()
            .as_ref()
            .map(|(mark, _)| buffer.iter_at_mark(mark))
            .unwrap_or_else(|| buffer.end_iter());
        if !signature.is_empty() {
            let line = if self.format.get() == ComposeFormat::Rich {
                let anchors = self.anchors.borrow();
                let blocks = (0..buffer.line_count())
                    .filter_map(|line| richbuffer::read_line(buffer, &anchors, line))
                    .map(|block| self.without_defaults(block));
                mailrs_client::compose::rich_signature_change(blocks, signature, "", separator)
                    .map(|(first, _, _)| first)
            } else {
                signature_change(
                    &self.lines_to_quote(signature, separator),
                    signature,
                    "",
                    separator,
                )
                .map(|change| change.first)
            };
            let at = line
                .and_then(|line| buffer.iter_at_line(line as i32))
                .ok_or_else(|| {
                    gettext("The signature has changed. Select the text you want AI to edit.")
                })?;
            if at.offset() < end.offset() {
                end = at;
            }
        }
        Ok(end)
    }

    /// The writer's words as Markdown, for a template: nothing from the
    /// signature or the unfolded quote, and no pictures, whose bytes a
    /// template does not keep. The flag says a picture was left out.
    pub fn template_text(&self, signature: &str, separator: bool) -> (String, bool) {
        let buffer = &self.buffer;
        let end = self
            .writing_end(signature, separator)
            .unwrap_or_else(|_| buffer.end_iter());
        match self.format.get() {
            ComposeFormat::Rich => {
                let upto = end.line() + i32::from(!end.starts_line());
                templates::without_pictures(richbuffer::read_until(
                    buffer,
                    &self.anchors.borrow(),
                    upto,
                ))
            }
            ComposeFormat::Markdown => {
                let text = buffer.text(&buffer.start_iter(), &end, false).to_string();
                templates::without_markdown_pictures(&text)
            }
        }
    }

    /// Holds the selection, or the writer's words above the signature and history.
    pub fn hold_writing(&self, signature: &str, separator: bool) -> Result<Held, String> {
        let buffer = &self.buffer;
        let (start, end) = if let Some(bounds) = buffer.selection_bounds() {
            bounds
        } else {
            (buffer.start_iter(), self.writing_end(signature, separator)?)
        };
        let text = buffer.slice(&start, &end, true).to_string();
        if text.contains('\u{fffc}') {
            return Err(gettext(
                "Select text without inline images to edit with AI.",
            ));
        }
        Ok(Held {
            text,
            start: buffer.create_mark(None, &start, true),
            end: buffer.create_mark(None, &end, false),
        })
    }

    pub fn writing_unchanged(&self, held: &Held) -> bool {
        self.buffer
            .slice(
                &self.buffer.iter_at_mark(&held.start),
                &self.buffer.iter_at_mark(&held.end),
                true,
            )
            .as_str()
            == held.text
    }

    /// Applies reviewed plain text in one undo step, only while the held text agrees.
    pub fn apply_writing(&self, held: &Held, text: &str) -> bool {
        let buffer = &self.buffer;
        let mut start = buffer.iter_at_mark(&held.start);
        let mut end = buffer.iter_at_mark(&held.end);
        if !self.writing_unchanged(held) {
            return false;
        }
        self.busy.set(true);
        buffer.begin_user_action();
        let empty_before_signature = start.offset() == 0 && end.offset() == 0 && !end.is_end();
        let mut suffix: String = held.text.chars().rev().take_while(|c| *c == '\n').collect();
        if empty_before_signature {
            suffix = "\n\n".into();
        }
        buffer.delete(&mut start, &mut end);
        let from = start.offset();
        buffer.insert(&mut start, &format!("{}{suffix}", text.trim_end()));
        buffer.remove_all_tags(&buffer.iter_at_offset(from), &start);
        if self.format.get() == ComposeFormat::Rich {
            // The lines go out of step with their list: count them again.
            let first = buffer.iter_at_offset(from).line();
            self.renumber.set(Some((first, start.line())));
        }
        buffer.end_user_action();
        self.busy.set(false);
        true
    }

    /// Starts a link on the selected words. In Markdown the marks go in
    /// around them at once and there is nothing to ask; in rich text the
    /// words are held for [`Editor::link`] while the writer gives the
    /// address.
    pub fn start_link(&self) -> Option<Held> {
        let buffer = &self.buffer;
        if self.format.get() == ComposeFormat::Markdown {
            wrap_selection(buffer, "[", "]()");
            return None;
        }
        let (start, end) = buffer.selection_bounds().unwrap_or_else(|| {
            let cursor = buffer.iter_at_mark(&buffer.get_insert());
            (cursor, cursor)
        });
        Some(Held {
            text: buffer.text(&start, &end, false).to_string(),
            start: buffer.create_mark(None, &start, true),
            end: buffer.create_mark(None, &end, false),
        })
    }

    /// Lets go of held words without linking them.
    pub fn drop_link(&self, held: Held) {
        self.drop_link_owned(&held);
    }

    pub fn drop_link_owned(&self, held: &Held) {
        self.buffer.delete_mark(&held.start);
        self.buffer.delete_mark(&held.end);
    }

    /// Puts `text`, linked to `url`, where the held words were.
    pub fn link(&self, held: Held, text: &str, url: &str) {
        let buffer = &self.buffer;
        let tag = richbuffer::link_tag(buffer, url);
        self.busy.set(true);
        buffer.begin_user_action();
        let (mut start, mut end) = (
            buffer.iter_at_mark(&held.start),
            buffer.iter_at_mark(&held.end),
        );
        let kind = richbuffer::block_tag(richbuffer::kind_at(buffer, start.line()));
        buffer.delete(&mut start, &mut end);
        let offset = start.offset();
        buffer.insert(&mut start, text);
        let (from, to) = (
            buffer.iter_at_offset(offset),
            buffer.iter_at_offset(offset + text.chars().count() as i32),
        );
        buffer.apply_tag(&tag, &from, &to);
        buffer.apply_tag_by_name(kind, &from, &to);
        buffer.place_cursor(&to);
        buffer.end_user_action();
        self.busy.set(false);
        self.drop_link(held);
    }

    /// Takes every style off the selection, or off the whole body, and
    /// makes its lines plain paragraphs.
    pub fn clear(&self) {
        if self.format.get() == ComposeFormat::Markdown {
            return;
        }
        let buffer = &self.buffer;
        let (start, end) = buffer
            .selection_bounds()
            .unwrap_or_else(|| (buffer.start_iter(), buffer.end_iter()));
        let (first, last) = (start.line(), end.line());
        // Marks hold the range while the markers before it go.
        let held = (
            buffer.create_mark(None, &start, true),
            buffer.create_mark(None, &end, false),
        );
        self.busy.set(true);
        buffer.begin_user_action();
        // The markers go first, while their tag still says which characters
        // they are. Taking the tags off first left "• " and "1. " behind as
        // words the writer had never typed.
        for line in first..=last {
            richbuffer::set_kind(buffer, line, BlockKind::Paragraph);
        }
        let (start, end) = (buffer.iter_at_mark(&held.0), buffer.iter_at_mark(&held.1));
        buffer.remove_all_tags(&start, &end);
        // The sweep took the paragraph tag as well, which the lines keep.
        for line in first..=last {
            richbuffer::set_kind(buffer, line, BlockKind::Paragraph);
        }
        richbuffer::renumber(buffer, first, last);
        buffer.end_user_action();
        self.busy.set(false);
        buffer.delete_mark(&held.0);
        buffer.delete_mark(&held.1);
    }

    /// Enter inside a list or quote: another item, or out of the list when
    /// the line is empty. False when Enter should do what it always does.
    pub fn enter(&self) -> bool {
        if self.format.get() != ComposeFormat::Rich {
            return false;
        }
        let buffer = &self.buffer;
        let cursor = buffer.iter_at_mark(&buffer.get_insert());
        let line = cursor.line();
        let kind = richbuffer::kind_at(buffer, line);
        if matches!(kind, BlockKind::Paragraph | BlockKind::Heading(_)) {
            return false;
        }
        self.busy.set(true);
        buffer.begin_user_action();
        // Enter replaces the selection, as it does anywhere else in the text.
        buffer.delete_selection(true, true);
        let line = buffer.iter_at_mark(&buffer.get_insert()).line();
        // It cannot delete a marker, so the next item's can join this line.
        richbuffer::tidy_markers(buffer, line, line);
        if richbuffer::is_empty_line(buffer, line) {
            richbuffer::set_kind(buffer, line, BlockKind::Paragraph);
        } else {
            // Deleting a selection can leave the cursor ahead of the line's
            // marker, and a break there makes a line with no marker.
            let mut at = buffer.iter_at_mark(&buffer.get_insert());
            let text = richbuffer::text_start(buffer, line);
            if at < text {
                buffer.place_cursor(&text);
                at = text;
            }
            buffer.insert(&mut at, "\n");
            let line = buffer.iter_at_mark(&buffer.get_insert()).line();
            richbuffer::set_kind(buffer, line, kind);
            let end = richbuffer::text_start(buffer, line);
            buffer.place_cursor(&end);
        }
        richbuffer::renumber(buffer, line - 1, line + 1);
        buffer.end_user_action();
        self.busy.set(false);
        true
    }

    /// Backspace right after a list item's marker, which cannot be deleted
    /// as text: the item becomes a plain line. False when Backspace should
    /// do what it always does.
    pub fn backspace(&self) -> bool {
        if self.format.get() != ComposeFormat::Rich {
            return false;
        }
        // A selection of the marker alone is what deleting a whole item
        // leaves, and there is nothing in it to delete as text.
        if let Some((from, to)) = self.buffer.selection_bounds()
            && !(from.starts_line()
                && from.line() == to.line()
                && to <= richbuffer::text_start(&self.buffer, from.line()))
        {
            return false;
        }
        let cursor = self.buffer.iter_at_mark(&self.buffer.get_insert());
        let line = cursor.line();
        let listed = matches!(
            richbuffer::kind_at(&self.buffer, line),
            BlockKind::Bullet | BlockKind::Numbered
        );
        if !listed || cursor.offset() > richbuffer::text_start(&self.buffer, line).offset() {
            return false;
        }
        self.set_block(BlockKind::Paragraph);
        true
    }

    /// Answers every key that deletes backwards with [`Editor::backspace`]
    /// first, while `may` allows it: Backspace, and the ones that take a
    /// word or a line, which would reach past the marker into the item
    /// above. `took` runs when the item became a plain line.
    pub fn answer_backspace(
        self: &Rc<Self>,
        may: impl Fn() -> bool + 'static,
        took: impl Fn() + 'static,
    ) {
        let weak = Rc::downgrade(self);
        let answered = Rc::new(move || {
            let answered = may() && weak.upgrade().is_some_and(|editor| editor.backspace());
            if answered {
                took();
            }
            answered
        });
        let answer = Rc::clone(&answered);
        self.view.connect_backspace(move |view| {
            if answer() {
                view.stop_signal_emission_by_name("backspace");
            }
        });
        self.view.connect_delete_from_cursor(move |view, _, count| {
            if count < 0 && answered() {
                view.stop_signal_emission_by_name("delete-from-cursor");
            }
        });
    }

    /// Moves the body to the other way of writing. Rich text reads the
    /// buffer's text as Markdown and styles it, which is also how Format
    /// Markdown works while already in rich text. Markdown writes the
    /// styled body out as source.
    pub fn switch_format(&self, to: ComposeFormat, attachments: &[OutgoingAttachment]) {
        match to {
            // Formatting a rich body again reads the Markdown in its plain
            // lines and leaves the styles the writer gave alone, as one step
            // of Undo.
            ComposeFormat::Rich if self.format.get() == ComposeFormat::Rich => {
                let lines = self.rich();
                self.format_lines(&lines, stray_markdown::every_conversion);
            }
            ComposeFormat::Rich => {
                let source = self.source();
                let words = self.words_above_history();
                let body = RichBody::from_markdown(&source);
                self.format.set(ComposeFormat::Rich);
                self.busy.set(true);
                richbuffer::write(
                    &self.view,
                    &body,
                    attachments,
                    &mut self.anchors.borrow_mut(),
                );
                self.removals.borrow_mut().clear();
                self.find_history(words, &source);
                self.busy.set(false);
            }
            ComposeFormat::Markdown => {
                if self.format.get() == ComposeFormat::Markdown {
                    return;
                }
                let markdown = self.rich().to_markdown();
                let words = self.words_above_history();
                self.removals.borrow_mut().clear();
                self.format.set(ComposeFormat::Markdown);
                self.busy.set(true);
                self.anchors.borrow_mut().clear();
                self.buffer.set_text(&markdown);
                self.find_history(words, &markdown);
                style_quotes(&self.buffer, 0, self.buffer.line_count());
                self.busy.set(false);
            }
        }
    }

    /// Puts `body` in at the cursor: styled, or as Markdown.
    pub fn insert_body(&self, body: &RichBody) {
        self.busy.set(true);
        self.buffer.begin_user_action();
        match self.format.get() {
            ComposeFormat::Rich => richbuffer::insert(&self.buffer, body),
            ComposeFormat::Markdown => self.buffer.insert_at_cursor(&body.to_markdown()),
        }
        self.buffer.end_user_action();
        self.busy.set(false);
    }

    /// Puts `markdown`, read as Markdown and styled, in place of the
    /// selection or at the cursor, as one step of Undo. The paste stays
    /// held until [`Editor::unpaste`] or [`Editor::let_go`].
    pub fn paste_markdown(&self, markdown: &str) -> Pasted {
        let buffer = &self.buffer;
        self.busy.set(true);
        buffer.begin_user_action();
        buffer.delete_selection(true, true);
        let start = buffer.create_mark(None, &buffer.iter_at_mark(&buffer.get_insert()), true);
        richbuffer::insert(buffer, &stray_markdown::styled(markdown));
        let end = buffer.create_mark(None, &buffer.iter_at_mark(&buffer.get_insert()), false);
        let line = |mark| buffer.iter_at_mark(mark).line();
        richbuffer::tidy_markers(buffer, line(&start), line(&end));
        buffer.end_user_action();
        self.busy.set(false);
        let shown = self.between(&start, &end);
        Pasted {
            start,
            end,
            markdown: markdown.to_string(),
            shown,
        }
    }

    /// Puts the literal text of `pasted` back in place of its styled
    /// lines, as a plain paste would have left it. False, and nothing
    /// changed, when the writer has edited the pasted lines since.
    pub fn unpaste(&self, pasted: Pasted) -> bool {
        let buffer = &self.buffer;
        let same = self.between(&pasted.start, &pasted.end) == pasted.shown;
        if same {
            buffer.begin_user_action();
            let (mut from, mut to) = (
                buffer.iter_at_mark(&pasted.start),
                buffer.iter_at_mark(&pasted.end),
            );
            buffer.delete(&mut from, &mut to);
            buffer.insert(&mut from, &pasted.markdown);
            buffer.place_cursor(&from);
            buffer.end_user_action();
        }
        self.let_go(pasted);
        same
    }

    /// Stops holding a paste.
    pub fn let_go(&self, pasted: Pasted) {
        self.buffer.delete_mark(&pasted.start);
        self.buffer.delete_mark(&pasted.end);
    }

    fn between(&self, start: &gtk::TextMark, end: &gtk::TextMark) -> String {
        let buffer = &self.buffer;
        buffer
            .slice(&buffer.iter_at_mark(start), &buffer.iter_at_mark(end), true)
            .to_string()
    }

    /// Whether the writer's words in a rich body still hold Markdown that
    /// nobody formatted, such as marks typed by hand.
    pub fn markdown_left(&self) -> bool {
        self.format.get() == ComposeFormat::Rich && stray_markdown::left_in(&self.written_lines())
    }

    /// Styles the Markdown left in the writer's words, as one step of
    /// Undo. Lines already styled, the signature and the quoted history
    /// stay as they are. False when there was nothing to format.
    pub fn format_stray_markdown(&self) -> bool {
        if self.format.get() != ComposeFormat::Rich {
            return false;
        }
        let lines = self.written_lines();
        self.format_lines(&lines, stray_markdown::conversions)
    }

    /// Rewrites the runs of `lines`, the buffer's lines from the top, that
    /// `convert` finds, as one step of Undo. False when it found none.
    fn format_lines(
        &self,
        lines: &RichBody,
        convert: fn(&RichBody) -> Vec<stray_markdown::Conversion>,
    ) -> bool {
        // A picture goes through as a placeholder and stays in its anchor
        // where the placeholder lands.
        let found = pictures::converted(lines, convert);
        if found.is_empty() {
            return false;
        }
        let buffer = &self.buffer;
        // A cursor inside a run that is rewritten ends up after the new
        // lines, where the writer was typing.
        let cursor = buffer.create_mark(None, &buffer.iter_at_mark(&buffer.get_insert()), false);
        self.busy.set(true);
        buffer.begin_user_action();
        // From the bottom up, so the line numbers above stay true.
        for conversion in found.iter().rev() {
            let (first, last) = (
                conversion.lines.start as i32,
                conversion.lines.end as i32 - 1,
            );
            let from = buffer
                .iter_at_line(first)
                .unwrap_or_else(|| buffer.end_iter());
            let to = line_end(buffer, last);
            richbuffer::rewrite(buffer, &from, &to, &conversion.body);
        }
        buffer.end_user_action();
        self.busy.set(false);
        buffer.place_cursor(&buffer.iter_at_mark(&cursor));
        buffer.delete_mark(&cursor);
        true
    }

    /// The lines that may hold the writer's words: those above the history
    /// they unfolded, down to the first quoted line. Reading on through a
    /// long quote would cost a pause for lines that are never formatted.
    fn written_lines(&self) -> RichBody {
        let buffer = &self.buffer;
        let end = match self.history_present() {
            Some(true) => self
                .history_start
                .borrow()
                .as_ref()
                .map_or(buffer.line_count(), |(mark, _)| {
                    buffer.iter_at_mark(mark).line() + 1
                }),
            _ => buffer.line_count(),
        };
        let end = (0..end)
            .find(|line| richbuffer::quote_at(buffer, *line) > 0)
            .map_or(end, |quote| quote + 1);
        richbuffer::read_until(buffer, &self.anchors.borrow(), end)
    }

    /// Adds the history the writer unfolded at the end of the body, one
    /// blank line under their words, as one step of Undo. It makes the same
    /// body `compose::unfolded_markdown` and `compose::unfolded_rich` make,
    /// so an unfolded quote left alone goes out as a folded one would. The
    /// cursor stays where it was.
    pub fn append_history(&self, history: &Unfolding) {
        let buffer = &self.buffer;
        let cursor = buffer.create_mark(None, &buffer.iter_at_mark(&buffer.get_insert()), true);
        self.busy.set(true);
        buffer.begin_user_action();
        // The blank lines and spaces that end the body go, as the trim in
        // `unfolded_markdown` drops them.
        let mut cut = buffer.end_iter();
        loop {
            let mut before = cut;
            if !before.backward_char() || !before.char().is_whitespace() {
                break;
            }
            cut = before;
        }
        let mut end = buffer.end_iter();
        buffer.delete(&mut cut, &mut end);
        // Where the history starts. It stays left of anything inserted at
        // that spot, the blank lines an Undo puts back included, so the
        // text after it is the history and nothing else.
        let start = buffer.create_mark(None, &cut, true);
        self.history_gap.set(2);
        let old = self
            .history_start
            .replace(Some((start, history.rich.clone())));
        if let Some((old, _)) = old {
            buffer.delete_mark(&old);
        }
        match self.format.get() {
            ComposeFormat::Rich => {
                buffer.place_cursor(&buffer.end_iter());
                // The first empty block ends the writer's own line, the
                // second is the blank line above the history.
                let mut blocks = vec![Block::default(), Block::default()];
                blocks.extend(history.rich.blocks.iter().cloned());
                richbuffer::insert(buffer, &RichBody { blocks });
            }
            ComposeFormat::Markdown => {
                let mut at = buffer.end_iter();
                let first = at.line();
                buffer.insert(&mut at, &format!("\n\n{}", history.markdown));
                style_quotes(buffer, first, buffer.line_count());
            }
        }
        buffer.end_user_action();
        self.busy.set(false);
        buffer.place_cursor(&buffer.iter_at_mark(&cursor));
        buffer.delete_mark(&cursor);
    }

    /// Whether the history [`Editor::append_history`] added is still in
    /// the body: `false` once an Undo has taken it back out, `true` again
    /// after a Redo. `None` when nothing was unfolded here. The composer
    /// asks after each Undo and Redo, so the quote goes back to its fold
    /// rather than out of the message.
    pub fn history_present(&self) -> Option<bool> {
        let start = self.history_start.borrow().as_ref()?.0.clone();
        let buffer = &self.buffer;
        let from = buffer.iter_at_mark(&start);
        let text = buffer.text(&from, &buffer.end_iter(), false);
        Some(!text.trim().is_empty())
    }

    /// GTK's Undo keeps characters and no tags, so taking back a list takes
    /// out its marker and leaves the list tag on the words. Such a line,
    /// with a list kind and no marker, is a plain paragraph again.
    fn drop_orphan_list_kinds(&self) {
        let buffer = &self.buffer;
        if self.format.get() != ComposeFormat::Rich {
            return;
        }
        for line in 0..buffer.line_count() {
            let list = matches!(
                richbuffer::kind_at(buffer, line),
                BlockKind::Bullet | BlockKind::Numbered
            );
            let marked = buffer
                .iter_at_line(line)
                .is_some_and(|start| richbuffer::text_start(buffer, line) != start);
            if list && !marked {
                richbuffer::clear_kind(buffer, line);
            }
        }
    }

    /// What [`Editor::history_present`] said before the Undo or Redo that
    /// just ran.
    pub fn history_was(&self) -> Option<bool> {
        self.history_was.get()
    }

    /// The writer's words above the history, as Markdown, to find the
    /// history again after a switch of format rewrites the body.
    fn words_above_history(&self) -> Option<String> {
        let mark = self.history_start.borrow().as_ref()?.0.clone();
        let at = self.buffer.iter_at_mark(&mark);
        let words = match self.format.get() {
            ComposeFormat::Rich => {
                richbuffer::read_until(&self.buffer, &self.anchors.borrow(), at.line() + 1)
                    .to_markdown()
            }
            ComposeFormat::Markdown => self
                .buffer
                .text(&self.buffer.start_iter(), &at, false)
                .into(),
        };
        Some(words.trim_end().to_string())
    }

    /// Puts the history's mark back after the body was written again from
    /// `markdown`, where `words` is what stood above it.
    fn find_history(&self, words: Option<String>, markdown: &str) {
        let Some(words) = words.filter(|words| markdown.starts_with(words.as_str())) else {
            return;
        };
        let Some(mark) = self.history_start.borrow().as_ref().map(|h| h.0.clone()) else {
            return;
        };
        let buffer = &self.buffer;
        match self.format.get() {
            ComposeFormat::Markdown => {
                let at = buffer.iter_at_offset(words.chars().count() as i32);
                buffer.move_mark(&mark, &at);
            }
            ComposeFormat::Rich => {
                let blocks = RichBody::from_markdown(&words).blocks.len() as i32;
                let mut at = buffer
                    .iter_at_line(blocks.saturating_sub(1))
                    .unwrap_or(buffer.start_iter());
                if blocks > 0 {
                    at.forward_to_line_end();
                }
                buffer.move_mark(&mark, &at);
                self.history_gap.set(i32::from(blocks > 0));
            }
        }
    }

    /// Gives the unfolded history its line kinds back after a Redo put its
    /// text back. GTK's undo history holds text and not tags, so the quote
    /// would otherwise return as plain paragraphs and go out that way.
    fn restyle_history(&self) {
        // Only the Redo that brought the history back has lines to style.
        // Any other leaves the history's lines where they stand, and the
        // positions below would land on the writer's own words.
        if self.history_was.get() != Some(false) || self.history_present() != Some(true) {
            return;
        }
        // The Redo inside [`Editor::place`] puts back what was just pasted,
        // which already has its own tags.
        if !self.placing.borrow().is_empty() {
            return;
        }
        let Some((start, rich)) = self.history_start.borrow().clone() else {
            return;
        };
        let buffer = &self.buffer;
        let line = buffer.iter_at_mark(&start).line();
        self.busy.set(true);
        match self.format.get() {
            // Line one of what went in ends the writer's line and line two
            // is blank; the history's blocks follow.
            ComposeFormat::Rich => {
                for (index, block) in rich.blocks.iter().enumerate() {
                    let at = line + self.history_gap.get() + index as i32;
                    richbuffer::set_block(buffer, at, block);
                }
            }
            ComposeFormat::Markdown => {
                style_quotes(buffer, line, buffer.line_count());
            }
        }
        self.busy.set(false);
    }

    /// Shows the picture in `data` at the cursor, or names it there while
    /// the body is Markdown. `cid` is what the message calls it, and `alt`
    /// the words that describe it.
    pub fn insert_image(&self, cid: &str, alt: &str, data: &[u8]) {
        match self.format.get() {
            ComposeFormat::Rich if self.buffer.enables_undo() => {
                self.place_picture(cid, alt, data);
            }
            ComposeFormat::Rich => {
                let mut at = self.buffer.iter_at_mark(&self.buffer.get_insert());
                self.busy.set(true);
                richbuffer::insert_image(
                    &self.view,
                    &mut at,
                    cid,
                    alt,
                    data,
                    &mut self.anchors.borrow_mut(),
                );
                self.busy.set(false);
            }
            ComposeFormat::Markdown => {
                // A bracket would end the Markdown picture's words early.
                let alt: String = alt.chars().filter(|c| !matches!(c, '[' | ']')).collect();
                self.busy.set(true);
                self.buffer
                    .insert_at_cursor(&format!("![{alt}](cid:{cid})"));
                self.busy.set(false);
            }
        }
    }

    /// Puts a picture in at the cursor as a step of Undo of its own.
    fn place_picture(&self, cid: &str, alt: &str, data: &[u8]) {
        let picture = KeptPicture {
            widget: richbuffer::new_picture(alt, data).upcast(),
            src: format!("cid:{cid}"),
            alt: alt.to_string(),
        };
        let held = pictures::HELD.to_string();
        self.place(&held, &[], vec![(0, picture)], false, None);
    }

    /// Puts `text` in at the cursor, tagged as `runs`, as one step of Undo,
    /// with each of `pictures` at its place in it. The selection goes first
    /// when the text `replaces_selection`, and then the cursor goes `to` a
    /// mark when there is one.
    ///
    /// GTK's undo history records no anchor going into the buffer, so an
    /// anchor put in plainly would outlast every Undo. Each picture goes in
    /// first as the bare character that stands for one, which the history
    /// does record. One Undo and one Redo then replay that step, and the
    /// Redo, like any Redo, swaps the characters for the pictures' anchors
    /// in [`Editor::swap_pictures`]. The history is back where it was, ending
    /// with this step, and nothing is left to redo.
    fn place(
        &self,
        text: &str,
        runs: &[(i32, Vec<gtk::TextTag>)],
        pictures: Vec<(i32, KeptPicture)>,
        replaces_selection: bool,
        to: Option<&gtk::TextMark>,
    ) {
        let buffer = &self.buffer;
        self.busy.set(true);
        // GTK joins a step of one change onto the step before it, as it
        // joins typed letters into a word, and Undo would then take the
        // last word typed out with this. Two changes that cannot join stay
        // a step of their own: the text with a zero-width space after it,
        // and the space going again.
        buffer.begin_user_action();
        if replaces_selection {
            buffer.delete_selection(true, true);
        }
        if let Some(to) = to {
            buffer.place_cursor(&buffer.iter_at_mark(to));
        }
        let mut at = buffer.iter_at_mark(&buffer.get_insert());
        let offset = at.offset();
        let pictures = pictures.into_iter();
        self.placing.replace(
            pictures
                .map(|(index, picture)| (offset + index, picture))
                .collect(),
        );
        buffer.insert(&mut at, &format!("{text}{SPACER}"));
        let end = offset + text.chars().count() as i32;
        let (mut from, mut to) = (buffer.iter_at_offset(end), buffer.iter_at_offset(end + 1));
        buffer.delete(&mut from, &mut to);
        richbuffer::apply_runs(buffer, offset, runs);
        self.arrive(offset, end);
        let after = buffer.create_mark(None, &from, false);
        let first = buffer.iter_at_offset(offset).line();
        self.renumber.set(Some((first, from.line())));
        buffer.end_user_action();
        self.busy.set(false);
        buffer.undo();
        buffer.redo();
        // Redo leaves behind the barrier that kept later changes out of
        // the step, and the next change would join it. An empty user
        // action ends the step again, which puts a new barrier after it.
        buffer.begin_user_action();
        buffer.end_user_action();
        self.placing.take();
        buffer.place_cursor(&buffer.iter_at_mark(&after));
        buffer.delete_mark(&after);
    }

    /// Gives the picture in `anchor` `alt` as the words that describe it.
    pub fn describe_picture(&self, anchor: &gtk::TextChildAnchor, alt: &str) {
        let alt = alt.trim();
        let buffer = &self.buffer;
        let line = buffer.iter_at_child_anchor(anchor).line();
        let shape = {
            let anchors = self.anchors.borrow();
            richbuffer::read_line(buffer, &anchors, line).and_then(|mut block| {
                if block.kind != BlockKind::TableRow {
                    return None;
                }
                let target = picture_index_in_line(buffer, anchor, line)?;
                let mut seen = 0;
                let mut found = false;
                block.map_table_cells(|cell| {
                    for span in cell {
                        if span.image.is_none() {
                            continue;
                        }
                        if seen == target {
                            span.text = alt.to_string();
                            found = true;
                        }
                        seen += 1;
                    }
                });
                found.then_some(block)
            })
        };
        if let Some(placed) = self
            .anchors
            .borrow_mut()
            .iter_mut()
            .find(|placed| placed.anchor == *anchor)
        {
            placed.alt = alt.to_string();
        }
        for widget in anchor.widgets() {
            if let Ok(picture) = widget.downcast::<gtk::Picture>() {
                richbuffer::describe(&picture, alt);
            }
        }
        if let Some(row) = shape.as_ref().and_then(|block| block.table.as_ref()) {
            richbuffer::retag_table_shape(buffer, line, row);
        }
    }

    /// Puts the signature of `new` in place of `old`'s, when the one under
    /// the writer's words is still `old` as it was left. Only those lines
    /// change, so the cursor stays where it was and Undo still reaches
    /// everything typed before. False when nothing changed.
    pub fn swap_signature(&self, old: &str, new: &str, separator: bool) -> bool {
        if self.format.get() == ComposeFormat::Rich {
            let anchors = self.anchors.borrow();
            let blocks = (0..self.buffer.line_count())
                .filter_map(|line| richbuffer::read_line(&self.buffer, &anchors, line))
                .map(|block| self.without_defaults(block));
            let Some((first, removed, replacement)) =
                mailrs_client::compose::rich_signature_change(blocks, old, new, separator)
            else {
                return false;
            };
            let mut replacement = self.with_defaults(replacement);
            let start = self
                .buffer
                .iter_at_line(first as i32)
                .unwrap_or_else(|| self.buffer.end_iter());
            let end = self
                .buffer
                .iter_at_line((first + removed) as i32)
                .unwrap_or_else(|| self.buffer.end_iter());
            if first + removed < self.buffer.line_count() as usize && !replacement.blocks.is_empty()
            {
                // The line after the signature continues on this one, so it
                // keeps that line's kind and its quote.
                let after = (first + removed) as i32;
                replacement.blocks.push(
                    Block::new(richbuffer::kind_at(&self.buffer, after), Vec::new())
                        .quoted(richbuffer::quote_at(&self.buffer, after)),
                );
            }
            drop(anchors);
            let cursor = self.buffer.create_mark(
                None,
                &self.buffer.iter_at_mark(&self.buffer.get_insert()),
                false,
            );
            let bound = self.buffer.create_mark(
                None,
                &self.buffer.iter_at_mark(&self.buffer.selection_bound()),
                false,
            );
            self.busy.set(true);
            self.buffer.begin_user_action();
            richbuffer::rewrite(&self.buffer, &start, &end, &replacement);
            self.buffer.select_range(
                &self.buffer.iter_at_mark(&cursor),
                &self.buffer.iter_at_mark(&bound),
            );
            self.buffer.delete_mark(&cursor);
            self.buffer.delete_mark(&bound);
            self.buffer.end_user_action();
            self.busy.set(false);
            return true;
        }
        let Some(change) =
            signature_change(&self.lines_to_quote(old, separator), old, new, separator)
        else {
            return false;
        };
        self.replace_lines(&change);
        true
    }

    /// The lines of the body as text, down to the first quoted one. A
    /// quoted line in rich text has no `>` of its own, so it gets one here
    /// for [`signature_change`] to recognise it by. Read the expected signature's
    /// lines after its separator before stopping at a quote within it.
    fn lines_to_quote(&self, signature: &str, separator: bool) -> Vec<String> {
        let buffer = &self.buffer;
        let rich = self.format.get() == ComposeFormat::Rich;
        let mut lines = Vec::new();
        let signature_lines = signature.trim_end().lines().count() as i32;
        let mut signature_end = 0;
        for line in 0..buffer.line_count() {
            let start = match rich {
                true => richbuffer::text_start(buffer, line),
                false => buffer
                    .iter_at_line(line)
                    .unwrap_or_else(|| buffer.end_iter()),
            };
            let text = buffer
                .text(&start, &line_end(buffer, line), false)
                .to_string();
            // With no separator the signature starts at its own first line.
            let starts = match separator {
                true => text.trim_end() == "--",
                false => Some(text.trim_end()) == signature.trim_end().lines().next(),
            };
            if line >= signature_end && starts {
                signature_end = line + i32::from(separator) + signature_lines;
            }
            let depth = match rich {
                true => richbuffer::quote_at(buffer, line),
                false => 0,
            };
            let quoted = match rich {
                true => depth > 0,
                false => text.trim_start().starts_with('>'),
            };
            match depth {
                0 => lines.push(text),
                depth => lines.push(format!(
                    "{}{text}",
                    mailrs_client::richtext::quote_marks(depth)
                )),
            }
            if quoted && line >= signature_end {
                break;
            }
        }
        lines
    }

    /// Makes `change` to the buffer's lines as one step of Undo. In rich
    /// text each new line is read as Markdown, the way the signature first
    /// arrived, and becomes a paragraph.
    fn replace_lines(&self, change: &LineChange) {
        let buffer = &self.buffer;
        let count = buffer.line_count() as usize;
        let line_start = |line: usize| {
            buffer
                .iter_at_line(line as i32)
                .unwrap_or_else(|| buffer.end_iter())
        };
        let past = change.first + change.removed;
        // Removed lines that end the body leave no line after them to hold
        // the break, so the one before theirs goes instead.
        let to_end = past >= count;
        let mut start = line_start(change.first);
        let mut end = match to_end {
            true => buffer.end_iter(),
            false => line_start(past),
        };
        if to_end && change.lines.is_empty() && change.first > 0 {
            start.backward_char();
        }
        self.busy.set(true);
        buffer.begin_user_action();
        buffer.delete(&mut start, &mut end);
        let mut at = start;
        if change.first >= count && !change.lines.is_empty() {
            buffer.insert(&mut at, "\n");
        }
        for (index, line) in change.lines.iter().enumerate() {
            if index > 0 {
                buffer.insert(&mut at, "\n");
            }
            match self.format.get() {
                ComposeFormat::Rich => {
                    let body = RichBody::from_markdown(line);
                    let spans = body.blocks.first().map_or(&[][..], |b| &b.spans[..]);
                    richbuffer::insert_spans(buffer, &mut at, spans, BlockKind::Paragraph);
                }
                ComposeFormat::Markdown => buffer.insert(&mut at, line),
            }
        }
        if !to_end && !change.lines.is_empty() {
            buffer.insert(&mut at, "\n");
        }
        if self.format.get() == ComposeFormat::Markdown {
            let first = change.first as i32;
            style_quotes(buffer, first, first + change.lines.len() as i32);
        }
        buffer.end_user_action();
        self.busy.set(false);
    }

    /// The text in the buffer, markers and all.
    pub fn source(&self) -> String {
        self.buffer
            .text(&self.buffer.start_iter(), &self.buffer.end_iter(), false)
            .to_string()
    }

    /// The styled body. Only rich text has one to read.
    pub fn rich(&self) -> RichBody {
        #[cfg(test)]
        self.reads.set(self.reads.get() + 1);
        richbuffer::read(&self.buffer, &self.anchors.borrow())
    }

    /// The body as Markdown, whichever way it is being written.
    pub fn markdown(&self) -> String {
        match self.format.get() {
            ComposeFormat::Rich => self.rich().to_markdown(),
            ComposeFormat::Markdown => self.source(),
        }
    }

    /// The body in both forms a draft keeps.
    /// The body in both forms a draft keeps, read out of the buffer once:
    /// a long reply takes a fifth of a second to read.
    pub fn written(&self) -> Written {
        match self.format.get() {
            ComposeFormat::Rich => {
                let rich = self.rich();
                Written {
                    markdown: rich.to_markdown(),
                    rich: Some(rich),
                }
            }
            ComposeFormat::Markdown => Written {
                markdown: self.source(),
                rich: None,
            },
        }
    }

    /// The body as HTML on its own. The preview takes the sending path, which
    /// puts an HTML signature in, so only the checks read the body this way.
    #[cfg(test)]
    pub fn html(&self) -> String {
        match self.format.get() {
            ComposeFormat::Rich => self.rich().to_html(),
            ComposeFormat::Markdown => mailrs_client::compose::markdown_to_html(&self.source()),
        }
    }

    /// Whether nothing has been written.
    pub fn is_empty(&self) -> bool {
        match self.format.get() {
            ComposeFormat::Rich => self.rich().is_empty(),
            ComposeFormat::Markdown => self.source().trim().is_empty(),
        }
    }

    /// Styles text as it is typed and keeps list numbers in order.
    fn after_edit(&self) {
        let ranges: Vec<(i32, i32)> = self.inserted.borrow_mut().drain(..).collect();
        let touched = self.touched.take();
        // Before anything gives the text its own tags, so a marker the
        // editor puts in gets this one back.
        if !self.replaying.get() {
            for (offset, length) in &ranges {
                if !self.busy.get() && self.format.get() == ComposeFormat::Rich {
                    self.arrive(*offset, offset + length);
                }
                let buffer = &self.buffer;
                let (from, to) = (
                    buffer.iter_at_offset(*offset),
                    buffer.iter_at_offset(offset + length),
                );
                richbuffer::unmark(buffer, &from, &to);
            }
        }
        if self.busy.get() {
            return;
        }
        let Some((first, last)) = touched else {
            return;
        };
        let buffer = &self.buffer;
        if self.format.get() == ComposeFormat::Markdown {
            self.busy.set(true);
            let _looked = style_quotes(buffer, first, last);
            #[cfg(test)]
            self.looked_at.set(self.looked_at.get() + _looked);
            self.busy.set(false);
            return;
        }
        self.busy.set(true);
        let replaying = self.replaying.get();
        for (offset, length) in ranges {
            if replaying && self.put_back(offset, length) {
                continue;
            }
            let (from, to) = (
                buffer.iter_at_offset(offset),
                buffer.iter_at_offset(offset + length),
            );
            let (mut style, link) = self.next_style(&from);
            // The line keeps its kind, so typing at its end stays in it.
            // Text at the start of a line has no tags yet, so the line's own
            // first character, now behind it, says what the line is.
            let probe = if from.starts_line() && !to.ends_line() {
                to
            } else {
                from
            };
            let kind = richbuffer::kind_of(&probe);
            // The new characters carry no tags yet, so the quote depth comes
            // from the character before them.
            let mut before = from;
            if !before.starts_line() {
                before.backward_char();
            }
            let depth = richbuffer::quote_of(if probe == to { &to } else { &before });
            // New unquoted words take the writer's defaults where they chose
            // nothing, so the editor shows what goes out.
            if depth == 0 && kind != BlockKind::Code && !style.code {
                self.fill_defaults(&mut style, kind);
            }
            for tag in richbuffer::STYLES {
                if richbuffer::has(style, tag) {
                    buffer.apply_tag_by_name(tag, &from, &to);
                } else {
                    buffer.remove_tag_by_name(tag, &from, &to);
                }
            }
            if let Some(url) = &link {
                buffer.apply_tag(&richbuffer::link_tag(buffer, url), &from, &to);
            }
            richbuffer::paint_color(buffer, &from, &to, style.color);
            richbuffer::paint_highlight(buffer, &from, &to, style.highlight);
            richbuffer::set_font(buffer, &from, &to, style.font);
            richbuffer::set_size(buffer, &from, &to, style.size);
            buffer.apply_tag_by_name(richbuffer::block_tag(kind), &from, &to);
            if let Some(quote) = richbuffer::quote_tag(buffer, depth) {
                buffer.apply_tag(&quote, &from, &to);
            }
            *self.typing.borrow_mut() = Some((to.offset(), style, link));
        }
        // Undo and Redo bring the markers back as text with the rest, and
        // a change of ours in between would leave GTK's history out of
        // step with the buffer.
        if !replaying {
            let (from, to) = self.renumber.get().unwrap_or((first, last));
            self.renumber.set(Some((from.min(first), to.max(last))));
        }
        self.busy.set(false);
    }

    /// Where the editor asks for the writer's default text style.
    pub fn set_defaults(&self, source: Rc<dyn Fn() -> TypeDefaults>) {
        *self.defaults.borrow_mut() = Some(source);
    }

    /// `body` with the writer's defaults in its unstyled, unquoted text.
    fn with_defaults(&self, body: RichBody) -> RichBody {
        let source = self.defaults.borrow().clone();
        source.map_or(body.clone(), |source| body.with_defaults(&source()))
    }

    /// `block` with the writer's defaults taken back out, so a signature
    /// the editor styled with them still matches the one generated.
    fn without_defaults(&self, mut block: Block) -> Block {
        let Some(source) = self.defaults.borrow().clone() else {
            return block;
        };
        let defaults = source();
        let heading = matches!(block.kind, BlockKind::Heading(_));
        let spans = block.spans.iter_mut();
        for span in spans.filter(|s| block.quote == 0 && s.image.is_none() && !s.style.code) {
            let style = &mut span.style;
            style.font = style.font.filter(|f| Some(*f) != defaults.font);
            style.color = style.color.filter(|c| Some(*c) != defaults.color);
            if !heading {
                style.size = style.size.filter(|s| Some(*s) != defaults.size);
            }
        }
        block
    }

    /// Fills the font, size and color `style` leaves unset with the
    /// defaults. A heading keeps its own size.
    fn fill_defaults(&self, style: &mut Style, kind: BlockKind) {
        let Some(source) = self.defaults.borrow().clone() else {
            return;
        };
        let defaults = source();
        style.font = style.font.or(defaults.font);
        style.color = style.color.or(defaults.color);
        if !matches!(kind, BlockKind::Heading(_)) {
            style.size = style.size.or(defaults.size);
        }
    }

    fn arrive(&self, from: i32, to: i32) {
        let (first, last) = self.arrived.get().unwrap_or((from, to));
        self.arrived.set(Some((first.min(from), last.max(to))));
    }

    /// Keeps list markers and numbers in order once the edit is over.
    fn renumber_lists(&self) {
        if self.acting.get() {
            return;
        }
        let Some((first, last)) = self.renumber.take() else {
            return;
        };
        self.busy.set(true);
        if let Some((from, to)) = self.arrived.take() {
            richbuffer::join_line(
                &self.buffer,
                &self.buffer.iter_at_offset(from),
                &self.buffer.iter_at_offset(to),
            );
        }
        richbuffer::tidy_markers(&self.buffer, first, last);
        let _looked = richbuffer::renumber(&self.buffer, first, last);
        #[cfg(test)]
        self.looked_at.set(self.looked_at.get() + _looked);
        self.busy.set(false);
    }

    /// Nothing can be typed or deleted inside a list marker, so the cursor
    /// and the ends of a selection go to the item's text instead.
    fn keep_out_of_marker(&self, at: &gtk::TextIter, mark: &gtk::TextMark) {
        if self.format.get() != ComposeFormat::Rich || at.starts_line() {
            return;
        }
        let text = richbuffer::text_start(&self.buffer, at.line());
        if *at < text {
            self.buffer.move_mark(mark, &text);
        }
    }

    /// Moves the cursor past a marker the arrow key would take it into: to
    /// the start of the line going back, to the item's text going forward.
    /// The view says where the step goes, since in right-to-left text Left
    /// goes forward. False when the step lands elsewhere.
    fn pass_marker(&self, count: i32, extend: bool) -> bool {
        let buffer = &self.buffer;
        if self.format.get() != ComposeFormat::Rich || (!extend && buffer.has_selection()) {
            return false;
        }
        let at = buffer.iter_at_mark(&buffer.get_insert());
        let mut to = at;
        self.view.move_visually(&mut to, count);
        let text = richbuffer::text_start(buffer, to.line());
        if to.starts_line() || to >= text {
            return false;
        }
        let mut target = text;
        if to < at {
            target.set_line_offset(0);
        }
        match extend {
            true => buffer.move_mark(&buffer.get_insert(), &target),
            false => buffer.place_cursor(&target),
        }
        true
    }

    /// Forgets a style chosen for a place the cursor has left.
    fn cursor_moved(&self) {
        let cursor = self.buffer.iter_at_mark(&self.buffer.get_insert());
        let stale = self
            .typing
            .borrow()
            .as_ref()
            .is_some_and(|(offset, _, _)| *offset != cursor.offset());
        if stale {
            *self.typing.borrow_mut() = None;
        }
    }
}

/// The character that keeps a step of Undo made by [`Editor::place`] apart
/// from the one before it. Nobody sees it: it is gone again in the same
/// step.
const SPACER: char = '\u{200b}';

/// Where `line` ends, before its line break.
fn line_end(buffer: &gtk::TextBuffer, line: i32) -> gtk::TextIter {
    let mut end = buffer
        .iter_at_line(line)
        .unwrap_or_else(|| buffer.end_iter());
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    end
}

/// Which picture `anchor` is on `line`, counting from the start of the line.
fn picture_index_in_line(
    buffer: &gtk::TextBuffer,
    anchor: &gtk::TextChildAnchor,
    line: i32,
) -> Option<usize> {
    let mut at = buffer.iter_at_line(line)?;
    let end = line_end(buffer, line);
    let mut index = 0;
    while at < end {
        if let Some(child) = at.child_anchor() {
            if child == *anchor {
                return Some(index);
            }
            index += 1;
        }
        if !at.forward_char() {
            break;
        }
    }
    None
}

/// Whether every character of the selection carries `tag`.
fn whole_selection_has(buffer: &gtk::TextBuffer, tag: &str) -> bool {
    let Some((start, end)) = buffer.selection_bounds() else {
        return false;
    };
    let Some(tag) = buffer.tag_table().lookup(tag) else {
        return false;
    };
    let mut iter = start;
    while iter < end {
        if !iter.has_tag(&tag) {
            return false;
        }
        iter.forward_char();
    }
    true
}

/// Adds or removes a list or quote prefix on every line the selection
/// touches, then selects the changed lines.
fn prefix_lines(buffer: &gtk::TextBuffer, prefix: LinePrefix) {
    let (mut start, mut end) = buffer.selection_bounds().unwrap_or_else(|| {
        let cursor = buffer.iter_at_mark(&buffer.get_insert());
        (cursor, cursor)
    });
    start.set_line_offset(0);
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    let text = buffer.text(&start, &end, false).to_string();
    let changed = toggle_prefix(&text, prefix);
    buffer.begin_user_action();
    let offset = start.offset();
    buffer.delete(&mut start, &mut end);
    buffer.insert(&mut start, &changed);
    let first = buffer.iter_at_offset(offset);
    let last = buffer.iter_at_offset(offset + changed.chars().count() as i32);
    buffer.select_range(&first, &last);
    buffer.end_user_action();
}

/// Puts Markdown markers around the selection, or around the cursor when
/// nothing is selected. A link leaves the cursor between its parentheses.
/// Pressed again right before the closing marker, moves past it.
fn wrap_selection(buffer: &gtk::TextBuffer, before: &str, after: &str) {
    let (mut start, mut end) = buffer.selection_bounds().unwrap_or_else(|| {
        let cursor = buffer.iter_at_mark(&buffer.get_insert());
        (cursor, cursor)
    });
    let selected = start != end;
    // Pressed again inside empty markers: step out, or into a link's URL.
    if !selected {
        let mut ahead = start;
        ahead.forward_chars(after.chars().count() as i32);
        if buffer.text(&start, &ahead, false) == after {
            let step = if after == "]()" {
                2
            } else {
                after.len() as i32
            };
            buffer.place_cursor(&buffer.iter_at_offset(start.offset() + step));
            return;
        }
    }
    let text = buffer.text(&start, &end, false).to_string();
    buffer.begin_user_action();
    buffer.delete(&mut start, &mut end);
    let offset = start.offset();
    buffer.insert(&mut start, &format!("{before}{text}{after}"));
    let cursor = match (selected, after) {
        (true, "]()") => offset + (before.len() + text.chars().count() + 2) as i32,
        (true, _) => offset + (before.len() + text.chars().count() + after.len()) as i32,
        (false, _) => offset + before.len() as i32,
    };
    buffer.place_cursor(&buffer.iter_at_offset(cursor));
    buffer.end_user_action();
}

/// Dims the lines from `first` to `last` that start with `>`, so quoted
/// text reads as quoted while the body is Markdown. A line's look depends
/// on nothing but its own text, so an edit needs only its own lines done.
/// Returns how many lines it looked at.
fn style_quotes(buffer: &gtk::TextBuffer, first: i32, last: i32) -> usize {
    let last = last.min(buffer.line_count() - 1);
    let mut looked = 0;
    for line in first.max(0)..=last {
        let Some(start) = buffer.iter_at_line(line) else {
            continue;
        };
        looked += 1;
        let end = line_end(buffer, line);
        // Each `>` ahead of the words is one quote deeper.
        let text = buffer.text(&start, &end, false);
        let mut rest = text.trim_start();
        let mut depth = 0u8;
        while let Some(after) = rest.strip_prefix('>') {
            depth = depth.saturating_add(1);
            rest = after.trim_start();
        }
        richbuffer::set_quote(buffer, line, depth);
    }
    looked
}

/// The editor's checks. They run from the one GTK test in `richbuffer`,
/// because GTK belongs to the thread that starts it and the test harness
/// gives each test a thread of its own.
#[cfg(test)]
pub(super) mod checks {
    use super::*;
    use mailrs_client::compose::restyle_signature;
    use mailrs_client::richtext::Span;

    fn a_reviewed_suggestion_preserves_the_signature_and_can_be_undone() {
        for format in [ComposeFormat::Rich, ComposeFormat::Markdown] {
            for separator in [false, true] {
                let view = gtk::TextView::new();
                let editor = Editor::new(&view, format);
                editor.fill(
                    &mailrs_client::compose::with_signature(
                        "**Hello** [there](https://example.com)\n\n- First\n- Second",
                        "Dana",
                        separator,
                    ),
                    None,
                    &[],
                );
                let original = editor.source();
                let original_rich = editor.rich();
                let held = editor.hold_writing("Dana", separator).unwrap();
                assert!(!held.text.contains("Dana"));
                assert!(editor.apply_writing(&held, "Good morning"));
                assert!(editor.source().contains("Dana"));
                editor.buffer.undo();
                assert_eq!(editor.source(), original);
                if format == ComposeFormat::Rich {
                    assert_eq!(editor.rich(), original_rich);
                }
                editor.buffer.redo();
                assert!(editor.source().contains("Good morning"));
                editor.buffer.undo();
                assert_eq!(editor.source(), original);
                editor.drop_link(held);
                let held = editor.hold_writing("Dana", separator).unwrap();
                editor.buffer.insert_at_cursor("Changed");
                assert!(!editor.apply_writing(&held, "Too late"));
                editor.drop_link(held);
            }
        }
    }

    fn a_changed_signature_requires_an_explicit_selection() {
        for format in [ComposeFormat::Rich, ComposeFormat::Markdown] {
            let view = gtk::TextView::new();
            let editor = Editor::new(&view, format);
            for text in [
                mailrs_client::compose::with_signature("Hello", "Dana, Support", true),
                "Hello".into(),
            ] {
                editor.fill(&text, None, &[]);
                assert!(editor.hold_writing("Dana", true).is_err());
                let buffer = view.buffer();
                let original = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
                buffer.select_range(&buffer.start_iter(), &buffer.iter_at_offset(5));
                let held = editor.hold_writing("Dana", true).unwrap();
                assert!(editor.apply_writing(&held, "Hi"));
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), false),
                    original.replacen("Hello", "Hi", 1)
                );
                editor.drop_link(held);
            }
        }
    }

    /// Copies the text from `from` to `to` and pastes it at `at`, as
    /// Ctrl+C and Ctrl+V do.
    fn copy_and_paste(view: &gtk::TextView, editor: &Editor, from: i32, to: i32, at: i32) {
        select(editor, from, to);
        view.emit_copy_clipboard();
        cursor_at(editor, at);
        view.emit_paste_clipboard();
        crate::ui::composer::fixes::spin(std::time::Duration::from_millis(100));
    }

    fn lines(editor: &Editor) -> Vec<(BlockKind, String)> {
        let blocks = editor.rich().blocks;
        blocks.iter().map(|b| (b.kind, b.text())).collect()
    }

    fn line_end_offset(editor: &Editor, line: i32) -> i32 {
        line_end(&editor.buffer, line).offset()
    }

    /// GTK puts the copied tags on top of the ones typing gave the text, so
    /// a pasted item showed its bullet and went out as a paragraph.
    fn copied_lines_keep_their_kind_when_pasted() {
        use BlockKind::{Bullet, Heading, Numbered, Paragraph};
        for (source, at_line, joined) in [
            ("hello\n\n- a\n- b", 0, (Paragraph, "helloa")),
            ("1. x\n\ntext\n\n- a\n- b", 0, (Numbered, "xa")),
            ("- x\n\ntext\n\n1. a\n2. b", 0, (Bullet, "xa")),
        ] {
            let (view, editor) = opened(source);
            let before = editor.rich();
            let count = editor.buffer.line_count();
            let kind = richbuffer::kind_at(&editor.buffer, count - 1);
            let from = editor.buffer.iter_at_line(count - 2).unwrap().offset();
            let at = line_end_offset(&editor, at_line);
            copy_and_paste(&view, &editor, from, editor.buffer.end_iter().offset(), at);
            let after = lines(&editor);
            assert_eq!(after[0], (joined.0, joined.1.to_string()), "{source}");
            assert_eq!(after[1], (kind, "b".to_string()), "{source}");
            let pasted = editor.rich();
            editor.buffer.undo();
            assert_eq!(editor.rich(), before, "{source}");
            editor.buffer.redo();
            assert_eq!(editor.rich(), pasted, "{source}");
        }
        // A heading copied onto an empty line after a paragraph.
        let (view, editor) = opened("# Big\n\nbody");
        let end = editor.buffer.end_iter().offset();
        cursor_at(&editor, end);
        editor.buffer.insert_at_cursor("\n");
        copy_and_paste(&view, &editor, 0, 3, end + 1);
        let last = lines(&editor).pop().unwrap();
        assert_eq!(last, (Heading(1), "Big".to_string()));
    }

    fn backspace_still_answers_after_a_whole_item_is_deleted() {
        for all in [false, true] {
            let (view, editor) = opened("- soup\n- salad");
            editor.answer_backspace(|| true, || {});
            editor.buffer.place_cursor(&editor.buffer.end_iter());
            match all {
                true => view.emit_select_all(true),
                false => view.emit_move_cursor(gtk::MovementStep::DisplayLineEnds, -1, true),
            }
            view.emit_backspace();
            view.emit_backspace();
            let last = lines(&editor).pop().unwrap();
            assert_eq!(last, (BlockKind::Paragraph, String::new()), "all: {all}");
        }
    }

    fn assistant_text_over_a_numbered_list_counts_it_again() {
        for (from, to, text, left) in [
            (10, 13, "a\nb\nc", "1. one\n2. a\nb\nc\n1. three"),
            (3, 15, "new", "1. newthree"),
        ] {
            let (_view, editor) = opened("1. one\n2. two\n3. three");
            select(&editor, from, to);
            let held = editor.hold_writing("", false).unwrap();
            assert!(editor.apply_writing(&held, text));
            assert_eq!(editor.source(), left);
        }
    }

    fn redo_gives_an_unfolded_numbered_list_its_numbers_back() {
        let (_view, editor) = opened("hi");
        editor.append_history(&Unfolding {
            markdown: "> 1. a\n> 2. b\n> 3. c".into(),
            rich: RichBody::from_markdown("1. a\n2. b\n3. c"),
        });
        let unfolded = editor.source();
        cursor_at(&editor, 2);
        editor.buffer.begin_user_action();
        editor.buffer.insert_at_cursor(" there");
        editor.buffer.end_user_action();
        let typed = editor.source();
        editor.buffer.undo();
        editor.buffer.undo();
        assert_eq!(editor.source(), "hi");
        editor.buffer.redo();
        assert_eq!(editor.source(), unfolded);
        editor.buffer.redo();
        assert_eq!(editor.source(), typed);
    }

    fn a_picture_in_copied_text_is_pasted_with_it() {
        let (view, editor) = opened("see here");
        cursor_at(&editor, 3);
        editor.insert_image("p@x", "a cat", &png());
        let before = editor.source();
        let end = editor.buffer.end_iter().offset();
        copy_and_paste(&view, &editor, 0, 8, end);
        let twice = format!("{before}see\u{fffc} her");
        let text = |e: &Editor| {
            let (a, z) = e.buffer.bounds();
            e.buffer.slice(&a, &z, true).to_string()
        };
        assert_eq!(text(&editor), "see\u{fffc} heresee\u{fffc} her", "{twice}");
        let pictures = |e: &Editor| {
            let blocks = e.rich().blocks;
            let spans = blocks.iter().flat_map(|b| &b.spans);
            spans.filter(|s| s.image.is_some()).count()
        };
        assert_eq!(pictures(&editor), 2);
        editor.buffer.undo();
        assert_eq!(text(&editor), "see\u{fffc} here");
        assert_eq!(pictures(&editor), 1);
        editor.buffer.redo();
        assert_eq!(pictures(&editor), 2);
        // Pasted where an unfolded history once stood, the lines keep the
        // kinds they were copied with, not the history's.
        let (view, editor) = opened("hi");
        editor.append_history(&Unfolding {
            markdown: "> 1. a".into(),
            rich: RichBody::from_markdown("1. a"),
        });
        // Markers and all, so that nothing is left where the history was.
        let wipe = |editor: &Editor| {
            let (mut from, mut to) = editor.buffer.bounds();
            editor.buffer.delete(&mut from, &mut to);
        };
        wipe(&editor);
        editor.insert_body(&RichBody::from_markdown("- x\n- y\n- z"));
        cursor_at(&editor, line_end_offset(&editor, 0));
        editor.insert_image("p@x", "a cat", &png());
        let before = editor.rich();
        select(&editor, 0, editor.buffer.end_iter().offset());
        view.emit_copy_clipboard();
        wipe(&editor);
        view.emit_paste_clipboard();
        crate::ui::composer::fixes::spin(std::time::Duration::from_millis(100));
        assert_eq!(editor.rich(), before);
    }

    /// Nothing can be typed inside a marker, so a cursor there swallowed
    /// every key.
    fn the_cursor_stays_out_of_list_markers() {
        for (source, typed) in [("1. soup", "1. xsoup"), ("- soup", "- xsoup")] {
            let (_view, editor) = opened(source);
            cursor_at(&editor, 1);
            editor.buffer.insert_interactive_at_cursor("x", true);
            assert_eq!(editor.markdown(), typed);
        }
        // Left still leaves the item.
        let (view, editor) = opened("1. one\n2. two");
        let start = editor.buffer.iter_at_line(1).unwrap().offset();
        cursor_at(&editor, start + 3);
        let left = || view.emit_move_cursor(gtk::MovementStep::VisualPositions, -1, false);
        left();
        assert_eq!(editor.buffer.cursor_position(), start);
        left();
        assert_eq!(editor.buffer.cursor_position(), start - 1);
        // A selection that ends inside a bullet takes the whole of it.
        let (_view, editor) = opened("intro\n\n- soup");
        let start = editor.buffer.iter_at_line(2).unwrap().offset();
        select(&editor, start - 1, start + 1);
        editor.buffer.delete_selection(true, true);
        assert_eq!(editor.source(), "intro\n\u{2022} soup");
    }

    fn copied_pictures_keep_their_places() {
        let pictured = |editor: &Editor| {
            let (a, z) = editor.buffer.bounds();
            let text = editor.buffer.slice(&a, &z, true).to_string();
            let anchored = |(at, _): (usize, char)| {
                editor
                    .buffer
                    .iter_at_offset(at as i32)
                    .child_anchor()
                    .is_some()
            };
            text.chars()
                .enumerate()
                .filter(|(_, c)| *c == pictures::HELD)
                .map(anchored)
                .collect::<Vec<_>>()
        };
        // A bare object character does not take the picture after it.
        let (view, editor) = opened("a");
        cursor_at(&editor, 1);
        editor.buffer.insert_at_cursor("\u{fffc}b ");
        cursor_at(&editor, editor.buffer.end_iter().offset());
        editor.insert_image("p@x", "a cat", &png());
        let end = editor.buffer.end_iter().offset();
        copy_and_paste(&view, &editor, 0, end, end);
        assert_eq!(pictured(&editor), [false, true, false, true]);
        // Copy with nothing selected leaves the last copy alone.
        cursor_at(&editor, 0);
        view.emit_copy_clipboard();
        cursor_at(&editor, editor.buffer.end_iter().offset());
        view.emit_paste_clipboard();
        crate::ui::composer::fixes::spin(std::time::Duration::from_millis(100));
        assert_eq!(pictured(&editor), [false, true, false, true, false, true]);
        // The pictures go once the clipboard holds something else.
        select(&editor, 0, editor.buffer.end_iter().offset());
        view.emit_copy_clipboard();
        assert!(COPIED.with_borrow(Option::is_some));
        view.clipboard().set_text("other");
        crate::ui::composer::fixes::spin(std::time::Duration::from_millis(100));
        assert!(COPIED.with_borrow(Option::is_none));
    }

    fn styles_and_pictures_reach_another_composer() {
        let file = |cid: &str, data: Vec<u8>| OutgoingAttachment {
            filename: "cat.png".into(),
            mime_type: "image/png".into(),
            data: data.into(),
            content_id: Some(cid.into()),
        };
        let settle = || crate::ui::composer::fixes::spin(std::time::Duration::from_millis(100));
        let (view, from) =
            opened("# Big\n\n- **a** [b](https://example.com)\n- c\n\n1. one\n2. two");
        cursor_at(&from, line_end_offset(&from, 1));
        from.insert_image("p@x", "a cat", &png());
        from.files.borrow_mut().push(file("p@x", png()));
        from.files.borrow_mut().push(file("other@x", vec![1]));
        let written = from.rich();
        select(&from, 0, from.buffer.end_iter().offset());
        view.emit_copy_clipboard();
        // Into an empty message, after the first one's window has closed.
        drop((view, from));
        let (view, to) = opened("");
        let told = Rc::new(Cell::new(0));
        let count = Rc::clone(&told);
        to.connect_files(move || count.set(count.get() + 1));
        view.emit_paste_clipboard();
        settle();
        assert_eq!(to.rich(), written);
        assert_eq!(*to.files.borrow(), [file("p@x", png())]);
        assert_eq!(told.get(), 1);
        to.buffer.undo();
        assert_eq!(to.source(), "");
        to.buffer.redo();
        assert_eq!(to.rich(), written);
        // The same file is not added twice.
        view.emit_paste_clipboard();
        settle();
        assert_eq!(to.files.borrow().len(), 1);
        // Another file under the same id keeps it, and the picture that
        // comes in goes by a new one.
        let (view, to) = opened("");
        to.files.borrow_mut().push(file("p@x", vec![2]));
        view.emit_paste_clipboard();
        settle();
        let files = to.files.borrow().clone();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0], file("p@x", vec![2]));
        assert_ne!(files[1].content_id, files[0].content_id);
        let shown = to.rich().blocks.into_iter().flat_map(|b| b.spans);
        let sources: Vec<_> = shown.filter_map(|s| s.image).collect();
        assert_eq!(
            sources,
            [format!("cid:{}", files[1].content_id.clone().unwrap())]
        );
        view.emit_paste_clipboard();
        settle();
        assert_eq!(to.files.borrow().len(), 2);
    }

    fn every_style_reaches_another_composer() {
        let mut body = RichBody::from_markdown("one\n\ntwo\n\n| a |\n|---|\n| 1 |");
        body.blocks[0].spans[0].style = Style {
            color: Some([0x1a, 0x5f, 0xb4]),
            highlight: Some([0xf9, 0xf0, 0x6b]),
            font: Some(Font::ALL[1]),
            size: Some(18),
            ..Style::default()
        };
        body.blocks[2].quote = 7;
        body.blocks[2].spans[0].link = Some("https://example.com".into());
        let (_from_view, from) = opened("");
        from.fill("", Some(&body), &[]);
        let written = from.rich();
        let (_to_view, to) = opened("");
        select(&from, 0, from.buffer.end_iter().offset());
        assert!(to.drop_in(&from, &to.buffer.start_iter(), false));
        assert_eq!(to.rich(), written);
        // They look the same too: a link in a deep quote stays blue.
        let looks = |editor: &Editor| {
            let mut looks = Vec::new();
            editor.buffer.tag_table().foreach(|tag| {
                let name = tag.name().unwrap_or_default().to_string();
                let color = tag.foreground_rgba().map(|c| c.to_string());
                let back = tag.background_rgba().map(|c| c.to_string());
                looks.push((name, color, back, tag.left_margin(), tag.style()));
            });
            looks.sort_by(|a, b| a.0.cmp(&b.0));
            looks
        };
        assert_eq!(looks(&to), looks(&from));
        let rank = |name: &str| to.buffer.tag_table().lookup(name).unwrap().priority();
        let link = richbuffer::link_tag(&to.buffer, "https://example.com");
        assert!(link.priority() > rank("quote7"));
        // Inside one message too, GTK's own drop would leave plain text.
        let (_view, editor) = opened("**bold** x");
        select(&editor, 0, 4);
        assert!(editor.drop_in(&editor, &editor.buffer.end_iter(), true));
        assert_eq!(editor.markdown().trim(), "x**bold**");
    }

    fn dropped_words_leave_the_line_its_quote_and_alignment() {
        let mut body = RichBody::from_markdown("mine\n\n> theirs");
        let theirs = body.blocks.len() - 1;
        body.blocks[theirs].align = Align::Center;
        let opened_with = || {
            let (view, editor) = opened("");
            editor.fill("", Some(&body), &[]);
            (view, editor)
        };
        let line = |editor: &Editor, words: &str| {
            let rich = editor.rich();
            let block = rich.blocks.iter().find(|b| b.text() == words);
            block.map(|b| (b.quote, b.align))
        };
        // A quoted word ahead of the writer's own line.
        let (_view, editor) = opened_with();
        let end = editor.buffer.end_iter().offset();
        select(&editor, end - 3, end);
        assert!(editor.drop_in(&editor, &editor.buffer.start_iter(), true));
        assert_eq!(line(&editor, "irsmine"), Some((0, Align::Left)));
        // The writer's word ahead of a quoted line.
        let (_view, editor) = opened_with();
        select(&editor, 0, 2);
        let last = editor.buffer.line_count() - 1;
        let to = editor.buffer.iter_at_line(last).unwrap();
        assert!(editor.drop_in(&editor, &to, true));
        assert_eq!(line(&editor, "mitheirs"), Some((1, Align::Center)));
    }

    fn a_drop_beside_the_text_goes_to_the_nearest_place() {
        let (view, editor) = opened("");
        let long = "word ".repeat(40);
        let hebrew = "\u{5d0}\u{5d1}\u{5d2}";
        editor.buffer.set_text(&format!("ab\n\n{long}\n{hebrew}"));
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        let window = gtk::Window::builder()
            .default_width(400)
            .default_height(400)
            .child(&view)
            .build();
        window.present();
        crate::ui::composer::fixes::spin(std::time::Duration::from_millis(300));
        let line = |at: i32| editor.buffer.iter_at_line(at).unwrap();
        let middle = |at: &gtk::TextIter| {
            let shown = view.iter_location(at);
            shown.y() + shown.height() / 2
        };
        let place = |x: i32, y: i32| place_at(&view, x, y).offset();
        assert_eq!(place(390, middle(&line(0))), 2);
        assert_eq!(place(390, middle(&line(1))), 3);
        // The end of the first row of a wrapped line, not of the line.
        let mut row = line(2);
        assert!(view.forward_display_line(&mut row));
        let end = place(399, middle(&line(2)));
        assert!((row.offset() - 1..=row.offset()).contains(&end), "{end}");
        // A line of Hebrew starts on the right.
        let (start, end) = (line(3).offset(), editor.buffer.end_iter().offset());
        assert_eq!(place(399, middle(&line(3))), start);
        assert_eq!(place(1, middle(&line(3))), end);
        window.destroy();
    }

    fn a_dragged_picture_is_not_lost() {
        let (_from_view, from) = opened("- see\n- end");
        cursor_at(&from, line_end_offset(&from, 0));
        from.insert_image("p@x", "a cat", &png());
        let before = from.rich();
        let pictured = |e: &Editor, line: usize| {
            let spans = &e.rich().blocks[line].spans;
            spans.iter().filter(|s| s.image.is_some()).count()
        };
        let end = line_end_offset(&from, 0);
        select(&from, end - 1, end);
        // Into another message it is copied.
        let (_to_view, to) = opened("- x");
        assert!(to.drop_in(&from, &to.buffer.start_iter(), false));
        assert_eq!(pictured(&to, 0), 1);
        assert_eq!(lines(&to)[0].0, BlockKind::Bullet);
        assert_eq!(from.rich(), before);
        // In its own message it moves, as one step of Undo.
        select(&from, end - 1, end);
        assert!(!from.drop_in(&from, &from.buffer.iter_at_offset(end), true));
        let last = from.buffer.end_iter();
        assert!(from.drop_in(&from, &last, true));
        assert_eq!((pictured(&from, 0), pictured(&from, 1)), (0, 1));
        assert!(!from.buffer.has_selection());
        from.buffer.undo();
        assert_eq!(from.rich(), before);
    }

    fn undo_after_joining_lines_gives_the_second_its_kind_back() {
        for source in [
            "# Big\n\nbody",
            "```\ncode\n```\n\nbody",
            "| a |\n|---|\n| 1 |\n\nbody",
        ] {
            let (view, editor) = opened(source);
            let last = editor.buffer.line_count() - 1;
            let at = editor.buffer.iter_at_line(last).unwrap().offset();
            cursor_at(&editor, at);
            // The blank line first, then the join, which GTK keeps as one
            // step of Undo with it.
            let before = editor.rich();
            view.emit_backspace();
            cursor_at(&editor, editor.buffer.end_iter().offset() - 4);
            view.emit_backspace();
            editor.buffer.undo();
            assert_eq!(editor.rich(), before, "{source}");
        }
        // Words pasted at the start of a heading join it, and Undo takes
        // them back out.
        let (view, editor) = opened("# Big\n\nbody");
        let before = editor.rich();
        let end = editor.buffer.end_iter().offset();
        copy_and_paste(&view, &editor, end - 4, end, 0);
        assert_eq!(
            lines(&editor)[0],
            (BlockKind::Heading(1), "bodyBig".to_string())
        );
        editor.buffer.undo();
        assert_eq!(editor.rich(), before);
        // So does the last of several lines pasted there.
        let (view, editor) = opened("ab\n\ncd\n\n# Big");
        let before = editor.rich();
        let big = editor.buffer.end_iter().offset() - 3;
        let c = line_end_offset(&editor, 0) + 3;
        copy_and_paste(&view, &editor, 1, c, big);
        let line = editor.buffer.end_iter().line();
        let mut at = editor.buffer.iter_at_line(line).unwrap();
        while !at.ends_line() {
            assert_eq!(
                richbuffer::kind_of(&at),
                BlockKind::Heading(1),
                "{}",
                at.offset()
            );
            at.forward_char();
        }
        editor.buffer.undo();
        assert_eq!(editor.rich(), before);
    }

    /// In right-to-left text Left goes forward, and it went round and round
    /// the marker.
    fn arrows_pass_a_marker_in_either_direction() {
        for (source, back, forward) in [
            ("- one\n- two", -1, 1),
            (
                "- \u{5e9}\u{5dc}\u{5d5}\u{5dd}\n- \u{5e2}\u{5d5}\u{5dc}\u{5dd}",
                1,
                -1,
            ),
        ] {
            let (view, editor) = opened(source);
            let start = editor.buffer.iter_at_line(1).unwrap().offset();
            let step = |count| {
                view.emit_move_cursor(gtk::MovementStep::VisualPositions, count, false);
                editor.buffer.cursor_position()
            };
            cursor_at(&editor, start + 2);
            assert_eq!(step(back), start, "{source}");
            assert_eq!(step(back), start - 1, "{source}");
            assert_eq!(step(forward), start, "{source}");
            assert_eq!(step(forward), start + 2, "{source}");
            assert_eq!(step(forward), start + 3, "{source}");
        }
    }

    fn enter_over_a_selection_leaves_no_line_without_its_marker() {
        for source in ["- soup\n- salad\n- cake", "1. soup\n2. salad\n3. cake"] {
            let (_view, editor) = opened(source);
            let from = editor.buffer.iter_at_line(1).unwrap().offset();
            let to = richbuffer::text_start(&editor.buffer, 2).offset() + 1;
            select(&editor, from, to);
            assert!(editor.enter());
            for line in 0..editor.buffer.line_count() {
                let start = editor.buffer.iter_at_line(line).unwrap();
                let marked = richbuffer::text_start(&editor.buffer, line) != start;
                assert!(marked, "{source}: {:?}", editor.source());
            }
        }
    }

    /// The selection ends ahead of the next marker, which stays behind the
    /// break.
    fn enter_over_an_items_end_keeps_one_marker_a_line() {
        for from in [0, 2] {
            let (_view, editor) = opened("- qa\n- qb");
            select(&editor, from, 5);
            assert!(editor.enter());
            assert_eq!(editor.source(), "\u{2022} \n\u{2022} qb", "{from}");
        }
    }

    pub fn run() {
        a_changed_signature_requires_an_explicit_selection();
        a_reviewed_suggestion_preserves_the_signature_and_can_be_undone();
        a_large_signature_survives_paste_and_delete();
        a_style_goes_on_the_selection_and_comes_off_again();
        a_style_chosen_at_the_cursor_goes_on_what_is_typed();
        lines_become_lists_and_headings();
        enter_carries_a_list_on_and_leaves_it_on_an_empty_item();
        a_link_goes_where_the_held_words_were();
        the_body_moves_to_markdown_and_back();
        clearing_formatting_takes_the_list_markers_too();
        a_new_signature_leaves_the_cursor_and_undo_alone();
        a_new_signature_keeps_the_quote_below_it();
        markdown_signature_quotes_follow_the_sender();
        a_signature_with_no_separator_follows_the_sender();
        a_keystroke_looks_at_its_own_lines_only();
        the_body_is_read_once_for_a_draft();
        an_unfolded_quote_lands_where_the_folded_one_would_go();
        typed_markdown_formats_in_place_as_one_undo_step();
        typed_table_marks_format_as_a_table();
        enter_after_a_table_starts_a_paragraph();
        format_keeps_styled_words_and_the_quote();
        pasted_markdown_arrives_styled_and_goes_back_to_plain();
        a_markdown_draft_opens_styled();
        undo_after_format_brings_the_earlier_styles_back();
        undo_after_format_markdown_brings_the_earlier_body_back();
        undo_brings_deleted_words_back_with_their_styles();
        format_markdown_keeps_pictures_through_undo_and_redo();
        format_keeps_a_picture_in_the_lines_it_rewrites();
        format_keeps_a_table_rows_shape_with_a_picture();
        format_markdown_keeps_the_styles_the_words_had();
        undo_takes_out_a_picture_just_inserted_and_redo_puts_it_back();
        undo_brings_a_deleted_picture_back();
        backspace_over_a_picture_comes_back_on_undo();
        a_picture_keeps_the_words_that_describe_it();
        describing_a_table_picture_keeps_the_rows_shape();
        quotes_keep_their_depth_through_every_edit();
        redo_gives_an_unfolded_quote_its_depths_back();
        redo_gives_an_unfolded_table_its_shape_back();
        the_quote_button_goes_one_level_at_a_time();
        alignment_follows_the_lines_the_cursor_touches();
        paint_colors_the_selection_and_what_is_typed();
        font_and_size_style_the_selection_and_what_is_typed();
        typed_text_takes_the_defaults_but_a_quote_does_not();
        a_plain_signature_takes_the_defaults_and_a_swap_keeps_them();
        super::super::fixes::each(&[
            (
                "enter over an items end keeps one marker a line",
                enter_over_an_items_end_keeps_one_marker_a_line,
            ),
            (
                "copied pictures keep their places",
                copied_pictures_keep_their_places,
            ),
            (
                "styles and pictures reach another composer",
                styles_and_pictures_reach_another_composer,
            ),
            (
                "every style reaches another composer",
                every_style_reaches_another_composer,
            ),
            (
                "dropped words leave the line its quote and alignment",
                dropped_words_leave_the_line_its_quote_and_alignment,
            ),
            (
                "a drop beside the text goes to the nearest place",
                a_drop_beside_the_text_goes_to_the_nearest_place,
            ),
            (
                "a dragged picture is not lost",
                a_dragged_picture_is_not_lost,
            ),
            (
                "undo after joining lines gives the second its kind back",
                undo_after_joining_lines_gives_the_second_its_kind_back,
            ),
            (
                "arrows pass a marker in either direction",
                arrows_pass_a_marker_in_either_direction,
            ),
            (
                "enter over a selection leaves no line without its marker",
                enter_over_a_selection_leaves_no_line_without_its_marker,
            ),
            (
                "copied lines keep their kind when pasted",
                copied_lines_keep_their_kind_when_pasted,
            ),
            (
                "backspace still answers after a whole item is deleted",
                backspace_still_answers_after_a_whole_item_is_deleted,
            ),
            (
                "assistant text over a numbered list counts it again",
                assistant_text_over_a_numbered_list_counts_it_again,
            ),
            (
                "redo gives an unfolded numbered list its numbers back",
                redo_gives_an_unfolded_numbered_list_its_numbers_back,
            ),
            (
                "a picture in copied text is pasted with it",
                a_picture_in_copied_text_is_pasted_with_it,
            ),
            (
                "the cursor stays out of list markers",
                the_cursor_stays_out_of_list_markers,
            ),
            (
                "an answer between quoted lines stays unquoted through a picture",
                an_answer_between_quoted_lines_stays_unquoted_through_a_picture,
            ),
            (
                "an answer between quoted lines stays unquoted through undo and redo",
                an_answer_between_quoted_lines_stays_unquoted_through_undo_and_redo,
            ),
            (
                "the history keeps its place when the body changes format",
                the_history_keeps_its_place_when_the_body_changes_format,
            ),
            (
                "typing after a link leaves the link",
                typing_after_a_link_leaves_the_link,
            ),
            (
                "undo takes the bullet off the words",
                undo_takes_the_bullet_off_the_words,
            ),
            (
                "enter in a list replaces the selection",
                enter_in_a_list_replaces_the_selection,
            ),
            (
                "a selection across list items is deleted whole",
                a_selection_across_list_items_is_deleted_whole,
            ),
            (
                "words put between two markers stay words",
                words_put_between_two_markers_stay_words,
            ),
            (
                "keys that delete backwards take an item out of its list",
                keys_that_delete_backwards_take_an_item_out_of_its_list,
            ),
            (
                "backspace after a marker takes the item out of its list",
                backspace_after_a_marker_takes_the_item_out_of_its_list,
            ),
        ]);
    }

    fn typing_after_a_link_leaves_the_link() {
        let (_view, editor) = opened("see the menu");
        select(&editor, 4, 12);
        let held = editor.start_link().expect("rich text holds the words");
        editor.link(held, "our menu", "https://e.com");
        editor.buffer.insert_at_cursor(" today");
        assert_eq!(editor.markdown(), "see [our menu](https://e.com) today");
        // And at the start of a line that begins with a link.
        let (_view, editor) = opened("[menu](https://e.com) now");
        cursor_at(&editor, 0);
        editor.buffer.insert_at_cursor("The ");
        assert_eq!(editor.markdown(), "The [menu](https://e.com) now");
    }

    fn undo_takes_the_bullet_off_the_words() {
        let (_view, editor) = opened("milk");
        editor.list(BlockKind::Bullet);
        assert_eq!(editor.rich().blocks[0].kind, BlockKind::Bullet);
        editor.buffer.undo();
        assert_eq!(editor.rich().blocks[0].kind, BlockKind::Paragraph);
        editor.buffer.redo();
        assert_eq!(editor.rich().blocks[0].kind, BlockKind::Bullet);
    }

    /// Deleting from the first item of a numbered list into the second
    /// never ended, and in a bulleted one it left a marker mid-line.
    fn a_selection_across_list_items_is_deleted_whole() {
        let numbers = "1. one\n2. two\n3. three";
        let bullets = "- one\n- two\n- three";
        for (source, from, to, typed, left) in [
            (numbers, 5, 12, "", "1. ono\n2. three"),
            (numbers, 5, 12, "x", "1. onxo\n2. three"),
            (numbers, 0, 22, "", "1. "),
            (numbers, 0, 22, "x", "1. x"),
            (numbers, 6, 7, "", "1. onetwo\n2. three"),
            (numbers, 7, 17, "", "1. one\n2. three"),
            (numbers, 7, 17, "x", "1. one\n2. xthree"),
            (numbers, 5, 8, "", "1. ontwo\n2. three"),
            (bullets, 4, 9, "", "\u{2022} onwo\n\u{2022} three"),
            (bullets, 0, 19, "", "\u{2022} "),
            (
                "> 1. one\n> 2. two\n> 3. three",
                5,
                12,
                "",
                "1. ono\n2. three",
            ),
            ("one\n\n1. two\n2. three", 1, 16, "", "ohree"),
        ] {
            let (_view, editor) = opened(source);
            let buffer = &editor.buffer;
            let text = || buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
            let (before, body) = (text(), editor.markdown());
            select(&editor, from, to);
            // As GTK types over a selection: two steps, one for each.
            buffer.delete_selection(true, true);
            if !typed.is_empty() {
                buffer.insert_interactive_at_cursor(typed, true);
            }
            assert_eq!(text(), left, "{source:?} {from}..{to} {typed:?}");
            let after = editor.markdown();
            assert_eq!(after.contains('x'), !typed.is_empty(), "{after:?}");
            buffer.undo();
            if !typed.is_empty() {
                buffer.undo();
            }
            assert_eq!(text(), before, "Undo brings it all back");
            assert_eq!(editor.markdown(), body);
            buffer.redo();
            if !typed.is_empty() {
                buffer.redo();
            }
            assert_eq!(text(), left, "Redo");
            assert_eq!(editor.markdown(), after);
        }
    }

    /// GTK gives text put between two markers the marker's tag, which hid
    /// it from the message and then deleted it.
    fn words_put_between_two_markers_stay_words() {
        for source in ["1. soup\n2. salad\n3. cake", "- soup\n- salad\n- cake"] {
            // Cut the second item's words and line break, and paste them.
            let (_view, editor) = opened(source);
            let buffer = &editor.buffer;
            let from = richbuffer::text_start(buffer, 1).offset();
            select(&editor, from, from + 6);
            buffer.delete_selection(true, true);
            buffer.insert_interactive_at_cursor("salad\n", true);
            assert_eq!(editor.markdown(), opened(source).1.markdown());
            // Markdown pasted over the same words and line break.
            let (_view, editor) = opened(source);
            select(&editor, from, from + 6);
            let pasted = editor.paste_markdown("1. pa\n2. pb");
            let markdown = editor.markdown();
            for word in ["soup", "pa", "pb", "cake"] {
                assert!(markdown.contains(word), "{word} in {markdown:?}");
            }
            editor.let_go(pasted);
        }
        // A line the writer took out of the list stays out once emptied.
        let (_view, editor) = opened("- soup\n- salad\n- cake");
        cursor_at(
            &editor,
            richbuffer::text_start(&editor.buffer, 1).offset() + 3,
        );
        assert!(editor.enter());
        let from = richbuffer::text_start(&editor.buffer, 1).offset();
        cursor_at(&editor, from);
        assert!(editor.backspace());
        let start = editor.buffer.iter_at_line(1).unwrap().offset();
        select(&editor, start, start + 3);
        editor.buffer.delete_selection(true, true);
        editor.buffer.insert_interactive_at_cursor("y", true);
        assert_eq!(richbuffer::kind_at(&editor.buffer, 1), BlockKind::Paragraph);
        assert_eq!(richbuffer::text_start(&editor.buffer, 1).offset(), start);
        // Typed at the very start of an item, ahead of its bullet.
        let (_view, editor) = opened("- soup\n- salad");
        editor
            .buffer
            .place_cursor(&editor.buffer.iter_at_line(1).unwrap());
        editor.buffer.insert_interactive_at_cursor("x", true);
        let (start, end) = editor.buffer.bounds();
        assert_eq!(
            editor.buffer.text(&start, &end, true),
            "\u{2022} soup\n\u{2022} xsalad"
        );
    }

    /// Every key that deletes backwards leaves a list whole: its markers
    /// are no text to delete, and once stayed behind in the middle of a line.
    fn keys_that_delete_backwards_take_an_item_out_of_its_list() {
        use gtk::gdk::{Key, ModifierType as M};
        let keys: [fn(&gtk::TextView); 4] = [
            |view| view.emit_backspace(),
            // Ctrl+Backspace, and Option+Delete on a Mac.
            |view| view.emit_delete_from_cursor(gtk::DeleteType::WordEnds, -1),
            |view| crate::ui::press_mac_text_key(view, Key::BackSpace, M::META_MASK),
            |view| crate::ui::press_mac_text_key(view, Key::h, M::CONTROL_MASK),
        ];
        for (source, second) in [("- soup\n- salad", "salad"), ("1. soup\n2. salad", "salad")] {
            for press in keys {
                for before_marker in [false, true] {
                    let (view, editor) = opened(source);
                    editor.answer_backspace(|| true, || {});
                    let start = match before_marker {
                        true => editor.buffer.iter_at_line(1).unwrap(),
                        false => richbuffer::text_start(&editor.buffer, 1),
                    };
                    editor.buffer.place_cursor(&start);
                    press(&view);
                    let blocks = editor.rich().blocks;
                    let last = blocks.last().unwrap();
                    assert_eq!(
                        (last.kind, last.text().as_str()),
                        (BlockKind::Paragraph, second),
                        "{source}"
                    );
                    assert_ne!(blocks[0].kind, BlockKind::Paragraph, "the first item stays");
                }
            }
            // From the middle of the words, only the words before it go.
            let (view, editor) = opened(source);
            let mut at = richbuffer::text_start(&editor.buffer, 1);
            at.forward_chars(3);
            editor.buffer.place_cursor(&at);
            crate::ui::press_mac_text_key(&view, Key::BackSpace, M::META_MASK);
            let blocks = editor.rich().blocks;
            assert_eq!(blocks.last().unwrap().text(), "ad");
            assert_ne!(blocks.last().unwrap().kind, BlockKind::Paragraph);
        }
    }

    fn enter_in_a_list_replaces_the_selection() {
        let (_view, editor) = opened("- one two");
        let text = editor.source();
        let at = text.find("two").unwrap();
        let from = text[..at].chars().count() as i32;
        select(&editor, from, from + 3);
        assert!(editor.enter());
        let blocks = editor.rich().blocks;
        assert_eq!(blocks[0].text(), "one ");
        assert_eq!(blocks.len(), 2, "{blocks:?}");
    }

    fn backspace_after_a_marker_takes_the_item_out_of_its_list() {
        let start_of = |editor: &Editor, line: i32| {
            let at = richbuffer::text_start(&editor.buffer, line).offset();
            cursor_at(editor, at);
        };
        for (line, after) in [
            (0, "one\n1. two\n2. three"),
            (1, "1. one\ntwo\n1. three"),
            (2, "1. one\n2. two\nthree"),
        ] {
            let (_view, editor) = opened("1. one\n2. **two**\n3. three");
            let before = editor.rich();
            start_of(&editor, line);
            assert!(editor.backspace());
            let changed = editor.rich();
            // The buffer's own text, since `to_plain` counts by itself.
            assert_eq!(editor.source(), after);
            assert!(changed.blocks[1].spans[0].style.bold, "{changed:?}");
            let cursor = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
            assert_eq!((cursor.line(), cursor.line_offset()), (line, 0));
            // The next Backspace is the text view's own.
            assert!(!editor.backspace());
            editor.buffer.undo();
            assert_eq!(editor.rich(), before);
            editor.buffer.redo();
            assert_eq!(editor.rich(), changed);
        }
        let (_view, editor) = opened("- soup\n- salad");
        start_of(&editor, 1);
        editor.buffer.insert_at_cursor("a ");
        assert!(!editor.backspace(), "only right after the marker");
        start_of(&editor, 1);
        let at = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
        select(&editor, at.offset(), at.offset() + 2);
        assert!(!editor.backspace(), "a selection is deleted as text");
        // An item with no words yet.
        let (_view, editor) = opened("- soup");
        editor.buffer.place_cursor(&editor.buffer.end_iter());
        assert!(editor.enter());
        assert!(editor.backspace());
        let kinds: Vec<BlockKind> = editor.rich().blocks.iter().map(|b| b.kind).collect();
        assert_eq!(kinds, [BlockKind::Bullet, BlockKind::Paragraph]);
    }

    fn quote_depth_of(editor: &Editor, text: &str) -> u8 {
        editor
            .rich()
            .blocks
            .iter()
            .find(|b| b.spans.iter().any(|s| s.text.contains(text)))
            .unwrap_or_else(|| panic!("no line with {text}"))
            .quote
    }

    fn unfolded_with_an_answer() -> Rc<Editor> {
        let quoted = "On Monday, Ann wrote:\n> one\n> > two\n> > > three";
        let history = Unfolding {
            markdown: quoted.into(),
            rich: RichBody::from_markdown(quoted),
        };
        let (_view, editor) = opened("Thanks.");
        editor.append_history(&history);
        let one = editor.source().find("one").unwrap() as i32 + 3;
        cursor_at(&editor, one);
        editor.buffer.insert_at_cursor("\nmy answer");
        editor
    }

    fn an_answer_between_quoted_lines_stays_unquoted_through_a_picture() {
        let editor = unfolded_with_an_answer();
        let before = quote_depth_of(&editor, "my answer");
        editor.insert_image("dot@mailrs", "dot", &png());
        assert_eq!(quote_depth_of(&editor, "my answer"), before);
    }

    fn an_answer_between_quoted_lines_stays_unquoted_through_undo_and_redo() {
        let editor = unfolded_with_an_answer();
        let before = quote_depth_of(&editor, "my answer");
        cursor_at(&editor, 0);
        editor.buffer.insert_at_cursor("Hi. ");
        editor.buffer.undo();
        editor.buffer.redo();
        assert_eq!(quote_depth_of(&editor, "my answer"), before);
    }

    fn the_history_keeps_its_place_when_the_body_changes_format() {
        let quoted = "On Monday, Ann wrote:\n> one\n> two";
        let history = Unfolding {
            markdown: quoted.into(),
            rich: RichBody::from_markdown(quoted),
        };
        let (_view, editor) = opened("Thanks.");
        editor.append_history(&history);
        editor.switch_format(ComposeFormat::Markdown, &[]);
        let held = editor.hold_writing("", true).expect("the writer's words");
        assert_eq!(held.text, "Thanks.");
        editor.drop_link(held);
        editor.switch_format(ComposeFormat::Rich, &[]);
        let held = editor.hold_writing("", true).expect("the writer's words");
        assert_eq!(held.text, "Thanks.");
        editor.drop_link(held);
        // Redo after a change at the top leaves the writer's line alone.
        cursor_at(&editor, 0);
        editor.buffer.insert_at_cursor("Hi. ");
        editor.buffer.undo();
        editor.buffer.redo();
        assert_eq!(quote_depth_of(&editor, "Thanks."), 0);
        assert_eq!(editor.history_present(), Some(true));
    }

    fn a_plain_signature_takes_the_defaults_and_a_swap_keeps_them() {
        let defaults = TypeDefaults {
            font: Some(Font::Georgia),
            size: Some(12),
            color: Some([0x00, 0x00, 0xff]),
        };
        let view = gtk::TextView::new();
        let editor = Editor::new(&view, ComposeFormat::Rich);
        editor.set_defaults(Rc::new(move || defaults));
        editor.fill("\n\n-- \nDana", None, &[]);
        let styled = |editor: &Editor, text: &str| {
            let body = editor.rich();
            let span = body
                .blocks
                .iter()
                .flat_map(|b| &b.spans)
                .find(|s| s.text == text)
                .unwrap_or_else(|| panic!("no span {text}"))
                .style;
            (span.font, span.size, span.color)
        };
        let want = (Some(Font::Georgia), Some(12), Some([0x00, 0x00, 0xff]));
        assert_eq!(styled(&editor, "Dana"), want);
        // The editor already shows what the sent HTML holds.
        let shown = editor.rich().to_html();
        assert_eq!(shown, editor.rich().with_defaults(&defaults).to_html());
        assert!(shown.contains("font-family:Georgia"), "{shown}");
        // A new From address swaps the signature, which is styled too.
        assert!(editor.swap_signature("Dana", "Dana Reyes", true));
        assert_eq!(styled(&editor, "Dana Reyes"), want);
        assert_eq!(editor.rich().to_html(), shown.replace("Dana", "Dana Reyes"));
    }

    fn typed_text_takes_the_defaults_but_a_quote_does_not() {
        let defaults = TypeDefaults {
            font: Some(Font::Georgia),
            size: Some(12),
            color: Some([0x00, 0x00, 0xff]),
        };
        let (_view, editor) = opened("");
        editor.set_defaults(Rc::new(move || defaults));
        editor.buffer.insert_at_cursor("hello");
        let style = editor.rich().blocks[0].spans[0].style;
        assert_eq!(style.font, Some(Font::Georgia));
        assert_eq!(style.size, Some(12));
        assert_eq!(style.color, Some([0x00, 0x00, 0xff]));
        // Typing on the next line takes them too, and the sent HTML has them.
        editor.buffer.insert_at_cursor("\nworld");
        let html = editor.rich().with_defaults(&defaults).to_html();
        assert_eq!(html.matches("font-size:12pt").count(), 2, "{html}");
        assert!(html.contains("font-family:Georgia"), "{html}");
        // A chosen font beats the default, and a quote keeps its look.
        let (_view, editor) = opened("> old");
        editor.set_defaults(Rc::new(move || defaults));
        let end = editor.buffer.end_iter().offset();
        cursor_at(&editor, end);
        editor.buffer.insert_at_cursor(" more");
        let quote = &editor.rich().blocks[0];
        assert!(quote.quote > 0);
        assert!(quote.spans.iter().all(|s| s.style.font.is_none()));
    }

    fn font_and_size_style_the_selection_and_what_is_typed() {
        let (_view, editor) = opened("plain words");
        select(&editor, 6, 11);
        editor.set_font(Some(Font::Georgia));
        editor.set_size(Some(14));
        let style = editor.rich().blocks[0].spans[1].style;
        assert_eq!((style.font, style.size), (Some(Font::Georgia), Some(14)));
        // One font replaces another, and None takes it off.
        editor.set_font(Some(Font::Verdana));
        assert_eq!(
            editor.rich().blocks[0].spans[1].style.font,
            Some(Font::Verdana)
        );
        editor.set_font(None);
        editor.set_size(None);
        assert_eq!(editor.rich().blocks[0].spans.len(), 1);
        // With no selection they are what typing takes.
        let (_view, editor) = opened("plain");
        cursor_at(&editor, 5);
        editor.set_size(Some(18));
        editor.buffer.insert_at_cursor(" big");
        let spans = editor.rich().blocks[0].spans.clone();
        assert_eq!(spans.last().unwrap().style.size, Some(18));
        // Markdown has no mark for either, so the body stays as written.
        let (_view, editor) = opened("plain words");
        editor.switch_format(ComposeFormat::Markdown, &[]);
        select(&editor, 6, 11);
        editor.set_font(Some(Font::Georgia));
        assert_eq!(editor.source(), "plain words");
    }

    fn paint_colors_the_selection_and_what_is_typed() {
        let (_view, editor) = opened("plain words");
        select(&editor, 6, 11);
        editor.paint(Some([0xff, 0x00, 0x00]), false);
        assert_eq!(
            editor.markdown(),
            "plain <span style=\"color:#ff0000\">words</span>"
        );
        editor.paint(Some([0x00, 0xff, 0x00]), true);
        assert_eq!(
            editor.markdown(),
            "plain <span style=\"color:#ff0000;background-color:#00ff00\">words</span>"
        );
        // One color replaces another rather than mixing with it, and
        // painting nothing takes it off.
        editor.paint(Some([0x00, 0x00, 0xff]), false);
        assert_eq!(
            editor.markdown(),
            "plain <span style=\"color:#0000ff;background-color:#00ff00\">words</span>"
        );
        editor.paint(None, false);
        assert_eq!(
            editor.markdown(),
            "plain <span style=\"background-color:#00ff00\">words</span>"
        );
        editor.paint(None, true);
        assert_eq!(editor.markdown(), "plain words");
        // With no selection the color is what typing takes.
        let (_view, editor) = opened("plain");
        cursor_at(&editor, 5);
        editor.paint(Some([0xff, 0x00, 0x00]), false);
        editor.buffer.insert_at_cursor(" red");
        // The writer keeps the boundary space outside the span, the way
        // it does for every inline mark, since one inside would not parse.
        assert_eq!(
            editor.markdown(),
            "plain <span style=\"color:#ff0000\">red</span>"
        );
        // A Markdown body has no color mark, and inline HTML would go out
        // in its plain-text part, so a pick leaves the source alone.
        let (_view, editor) = opened("plain words");
        editor.switch_format(ComposeFormat::Markdown, &[]);
        select(&editor, 6, 11);
        editor.paint(Some([0xff, 0x00, 0x00]), false);
        assert_eq!(editor.source(), "plain words");
    }

    /// Each line's alignment in the rich body.
    fn aligns(editor: &Editor) -> Vec<Align> {
        editor.rich().blocks.iter().map(|b| b.align).collect()
    }

    fn alignment_follows_the_lines_the_cursor_touches() {
        let (_view, editor) = opened(
            "one
two
three",
        );
        // The cursor's own line centers with nothing selected.
        cursor_at(&editor, 0);
        editor.align(Align::Center);
        assert_eq!(aligns(&editor), [Align::Center, Align::Left, Align::Left]);
        assert_eq!(editor.align_here(), Align::Center);
        // A selection across the lines aligns them all.
        select(&editor, 0, editor.buffer.end_iter().offset());
        editor.align(Align::Right);
        assert_eq!(aligns(&editor), [Align::Right; 3]);
        // Left is the absence of a tag, so it clears again.
        cursor_at(&editor, 0);
        editor.align(Align::Left);
        assert_eq!(aligns(&editor), [Align::Left, Align::Right, Align::Right]);
        // The HTML the reader gets carries it.
        assert!(
            editor.rich().to_html().contains("text-align:right"),
            "{}",
            editor.rich().to_html()
        );
        // Markdown has no alignment mark of its own, so there the
        // command says nothing.
        let view = gtk::TextView::new();
        let editor = Editor::new(&view, ComposeFormat::Markdown);
        editor.fill("one", None, &[]);
        editor.align(Align::Center);
        assert_eq!(editor.markdown(), "one");
    }

    /// The quote depth of each line of the rich body.
    fn depths(editor: &Editor) -> Vec<u8> {
        editor.rich().blocks.iter().map(|b| b.quote).collect()
    }

    fn quotes_keep_their_depth_through_every_edit() {
        // Deeper than the editor indents for, and still read back whole.
        let deep = format!("{}deep", "> ".repeat(8));
        let (_view, editor) = opened(&deep);
        assert_eq!(depths(&editor), [8]);
        assert_eq!(editor.markdown(), deep);
        let buffer = editor.view.buffer();
        let link = richbuffer::link_tag(&buffer, "https://example.org/");
        let deeper = richbuffer::quote_tag(&buffer, 9).unwrap();
        assert!(
            deeper.priority() < link.priority(),
            "a deep quote leaves a link its colour"
        );
        // A line turned into a list keeps its quote, in either order.
        let (_view, editor) = opened("> said");
        cursor_at(&editor, 0);
        editor.list(BlockKind::Bullet);
        assert_eq!(depths(&editor), [1]);
        assert_eq!(editor.rich().blocks[0].kind, BlockKind::Bullet);
        // Renumbering rewrites a marker and keeps the quote on the line.
        let (_view, editor) = opened("> a\n>\n> b\n>\n> c");
        select(&editor, 0, editor.buffer.end_iter().offset());
        editor.list(BlockKind::Numbered);
        let numbered: Vec<_> = editor
            .rich()
            .blocks
            .iter()
            .filter(|b| !b.is_blank())
            .map(|b| (b.kind, b.quote))
            .collect();
        assert_eq!(numbered, [(BlockKind::Numbered, 1); 3]);
        // Text typed or pasted ahead of a quoted line is quoted too.
        let (_view, editor) = opened("> said");
        cursor_at(&editor, 0);
        editor.buffer.insert_at_cursor("so ");
        assert_eq!(depths(&editor), [1]);
        cursor_at(&editor, 0);
        editor.buffer.insert_at_cursor("a\nb");
        assert_eq!(depths(&editor), [1, 1]);
        // A line of 300 `>` does not overflow the count.
        let view = gtk::TextView::new();
        let editor = Editor::new(&view, ComposeFormat::Markdown);
        editor.fill(&format!("{} x", ">".repeat(300)), None, &[]);
        assert_eq!(richbuffer::quote_at(&editor.buffer, 0), u8::MAX);
    }

    fn redo_gives_an_unfolded_quote_its_depths_back() {
        let quoted = "On Monday, Ann wrote:\n> hi\n> > older\n> - soup";
        let history = Unfolding {
            markdown: quoted.into(),
            rich: RichBody::from_markdown(quoted),
        };
        let (_view, editor) = opened("Thanks.");
        editor.append_history(&history);
        let unfolded = depths(&editor);
        assert!(unfolded.contains(&2), "{unfolded:?}");
        editor.buffer.undo();
        editor.buffer.redo();
        assert_eq!(depths(&editor), unfolded);
    }

    fn redo_gives_an_unfolded_table_its_shape_back() {
        let quoted =
            "On Monday, Ann wrote:\n> | Day | Dish |\n> | --- | ---: |\n> | Mon | a \\| b |";
        let history = Unfolding {
            markdown: quoted.into(),
            rich: RichBody::from_markdown(quoted),
        };
        let (_view, editor) = opened("Thanks.");
        editor.append_history(&history);
        let unfolded = editor.rich();
        editor.buffer.undo();
        editor.buffer.redo();
        assert_eq!(editor.rich(), unfolded);
    }

    fn the_quote_button_goes_one_level_at_a_time() {
        let (_view, editor) = opened("a\nb\nc");
        for (line, depth) in [(0, 2), (1, 1)] {
            richbuffer::set_quote(&editor.buffer, line, depth);
        }
        select(&editor, 0, editor.buffer.end_iter().offset());
        editor.quote();
        assert_eq!(depths(&editor), [2, 1, 1]);
        editor.quote();
        assert_eq!(depths(&editor), [1, 0, 0]);
        // Markdown agrees: one `> ` per press.
        let view = gtk::TextView::new();
        let editor = Editor::new(&view, ComposeFormat::Markdown);
        editor.fill("> > a\n> b\nc", None, &[]);
        select(&editor, 0, editor.buffer.end_iter().offset());
        editor.quote();
        assert_eq!(editor.markdown(), "> > a\n> b\n> c");
        editor.quote();
        assert_eq!(editor.markdown(), "> a\nb\nc");
    }

    /// The anchor of the `index`th picture the buffer shows.
    fn anchor(editor: &Editor, index: usize) -> gtk::TextChildAnchor {
        let buffer = &editor.buffer;
        let mut found = Vec::new();
        let mut iter = buffer.start_iter();
        loop {
            if let Some(anchor) = iter.child_anchor() {
                found.push(anchor);
            }
            if !iter.forward_char() {
                break;
            }
        }
        found.swap_remove(index)
    }

    /// The picture widget the `index`th anchor shows.
    fn picture(editor: &Editor, index: usize) -> gtk::Picture {
        anchor(editor, index)
            .widgets()
            .into_iter()
            .find_map(|widget| widget.downcast::<gtk::Picture>().ok())
            .expect("a picture sits in the anchor")
    }

    /// A word made bold with Ctrl+B, and a list line made with the bar,
    /// keep their look through Format Markdown, beside a heading it makes.
    fn format_markdown_keeps_the_styles_the_words_had() {
        let (_view, editor) = opened("- soup\n\nHi Ann");
        editor.buffer.place_cursor(&editor.buffer.end_iter());
        editor.buffer.insert_at_cursor("\n# Plan");
        let ann = editor.source().chars().take_while(|c| *c != 'A').count() as i32;
        select(&editor, ann, ann + 3);
        editor.toggle("bold");
        let before = editor.rich();
        assert_eq!(before.blocks[0].kind, BlockKind::Bullet, "{before:?}");
        editor.switch_format(ComposeFormat::Rich, &[]);
        let formatted = editor.rich();
        assert_eq!(formatted.blocks[0], before.blocks[0], "{formatted:?}");
        let ann = formatted
            .blocks
            .iter()
            .flat_map(|b| &b.spans)
            .find(|s| s.text == "Ann")
            .unwrap_or_else(|| panic!("{formatted:?}"));
        assert!(ann.style.bold, "{formatted:?}");
        assert_eq!(
            formatted.blocks.last().map(|b| b.kind),
            Some(BlockKind::Heading(1)),
            "{formatted:?}"
        );
        editor.buffer.undo();
        assert_eq!(editor.rich(), before, "{}", editor.markdown());
    }

    /// Undo right after a picture goes in takes it out, as it would a
    /// typed word, and Redo puts the same picture back.
    fn undo_takes_out_a_picture_just_inserted_and_redo_puts_it_back() {
        let (_view, editor) = opened("Look");
        editor.buffer.place_cursor(&editor.buffer.end_iter());
        editor.buffer.begin_user_action();
        editor.buffer.insert_interactive_at_cursor(" here", true);
        editor.buffer.end_user_action();
        let before = editor.rich();
        editor.insert_image("dot@mailrs", "dot", &png());
        let with = editor.rich();
        let pictures = shown(&editor);
        assert_eq!(pictures.len(), 1, "{with:?}");
        assert!(
            !editor.buffer.can_redo(),
            "inserting leaves nothing to redo"
        );
        // The cursor sits after the picture, ready for the next word.
        let cursor = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
        assert!(cursor.is_end(), "{}", cursor.offset());
        editor.buffer.undo();
        assert_eq!(shown(&editor), vec![], "{}", editor.markdown());
        assert_eq!(editor.rich(), before, "{}", editor.markdown());
        editor.buffer.redo();
        assert_eq!(shown(&editor), pictures);
        assert_eq!(editor.rich(), with, "{}", editor.markdown());
        // The typing before the picture is a step of its own.
        editor.buffer.undo();
        editor.buffer.undo();
        assert_eq!(editor.source(), "Look");
        assert_eq!(shown(&editor), vec![]);
    }

    /// A picture deleted with the words around it comes back on Undo as
    /// the picture it was, not as an empty character, and goes again on
    /// Redo.
    fn undo_brings_a_deleted_picture_back() {
        let (_view, editor) = opened("Look");
        editor.buffer.place_cursor(&editor.buffer.end_iter());
        editor.insert_image("dot@mailrs", "dot", &png());
        editor.buffer.begin_user_action();
        editor.buffer.insert_interactive_at_cursor(" there", true);
        editor.buffer.end_user_action();
        let before = editor.rich();
        let pictures = shown(&editor);
        select(&editor, 2, 7);
        editor.buffer.begin_user_action();
        editor.buffer.delete_selection(true, true);
        editor.buffer.end_user_action();
        let after = editor.rich();
        assert_eq!(shown(&editor), vec![]);
        editor.buffer.undo();
        assert_eq!(shown(&editor), pictures, "{}", editor.markdown());
        assert_eq!(editor.rich(), before, "{}", editor.markdown());
        editor.buffer.redo();
        assert_eq!(shown(&editor), vec![]);
        assert_eq!(editor.rich(), after, "{}", editor.markdown());
        editor.buffer.undo();
        assert_eq!(shown(&editor), pictures, "{}", editor.markdown());
        assert_eq!(editor.rich(), before, "{}", editor.markdown());
    }

    /// Backspace presses over a word and the picture before it come back
    /// together on Undo, picture included.
    fn backspace_over_a_picture_comes_back_on_undo() {
        let (_view, editor) = opened("Look");
        editor.buffer.place_cursor(&editor.buffer.end_iter());
        editor.insert_image("dot@mailrs", "dot", &png());
        editor.buffer.begin_user_action();
        editor.buffer.insert_interactive_at_cursor("ab", true);
        editor.buffer.end_user_action();
        let before = editor.rich();
        let pictures = shown(&editor);
        for _ in 0..4 {
            editor.buffer.begin_user_action();
            let mut end = editor.buffer.end_iter();
            editor.buffer.backspace(&mut end, true, true);
            editor.buffer.end_user_action();
        }
        assert_eq!(editor.source(), "Loo");
        // The text leaves the picture out.
        while editor.buffer.can_undo() && editor.source() != "Lookab" {
            editor.buffer.undo();
        }
        assert_eq!(shown(&editor), pictures, "{}", editor.markdown());
        assert_eq!(editor.rich(), before, "{}", editor.markdown());
    }

    /// A picture keeps the words that describe it: from the body it came
    /// in, from the name of the file it was inserted from, and from the
    /// writer, who can change them. They go out as its alt text and name
    /// it for a screen reader.
    fn a_picture_keeps_the_words_that_describe_it() {
        let (_view, editor) = opened("Look");
        editor.buffer.place_cursor(&editor.buffer.end_iter());
        editor.insert_image("dot@mailrs", "Beach at dusk", &png());
        let alt = |editor: &Editor| {
            editor
                .rich()
                .blocks
                .iter()
                .flat_map(|b| b.spans.clone())
                .find(|s| s.image.is_some())
                .map(|s| s.text)
        };
        assert_eq!(alt(&editor).as_deref(), Some("Beach at dusk"));
        assert_eq!(
            picture(&editor, 0).alternative_text().as_deref(),
            Some("Beach at dusk")
        );
        assert!(
            editor.html().contains("alt=\"Beach at dusk\""),
            "{}",
            editor.html()
        );
        editor.describe_picture(&anchor(&editor, 0), "The pier at sunset");
        assert_eq!(alt(&editor).as_deref(), Some("The pier at sunset"));
        assert_eq!(
            picture(&editor, 0).alternative_text().as_deref(),
            Some("The pier at sunset")
        );
        // Format and Undo carry the words along with the picture.
        editor.buffer.insert_at_cursor("\n# Plan");
        editor.switch_format(ComposeFormat::Rich, &[]);
        assert_eq!(alt(&editor).as_deref(), Some("The pier at sunset"));
        editor.buffer.undo();
        assert_eq!(alt(&editor).as_deref(), Some("The pier at sunset"));
        // A body that arrives with a picture keeps its words too.
        let view = gtk::TextView::new();
        let editor = Editor::new(&view, ComposeFormat::Rich);
        let attachment = OutgoingAttachment {
            filename: "map.png".into(),
            mime_type: "image/png".into(),
            data: png().into(),
            content_id: Some("map@mailrs".into()),
        };
        let body =
            RichBody::from_html("<p>See <img src=\"cid:map@mailrs\" alt=\"Map of the venue\"></p>");
        editor.fill("", Some(&body), &[attachment]);
        assert_eq!(alt(&editor).as_deref(), Some("Map of the venue"));
        // A Markdown body names the picture the same way.
        let view = gtk::TextView::new();
        let editor = Editor::new(&view, ComposeFormat::Markdown);
        editor.fill("", None, &[]);
        editor.insert_image("dot@mailrs", "Beach at dusk", &png());
        assert_eq!(editor.source(), "![Beach at dusk](cid:dot@mailrs)");
    }

    /// New words for a picture in a table cell change the cell's length,
    /// not the number of columns the row has.
    fn describing_a_table_picture_keeps_the_rows_shape() {
        let view = gtk::TextView::new();
        let editor = Editor::new(&view, ComposeFormat::Rich);
        let attachment = OutgoingAttachment {
            filename: "map.png".into(),
            mime_type: "image/png".into(),
            data: png().into(),
            content_id: Some("map@mailrs".into()),
        };
        let body = RichBody::from_html(
            "<table><tr><th>Day</th><th>Note</th></tr><tr><td><img src=\"cid:map@mailrs\" alt=\"dot\"><img src=\"cid:map@mailrs\" alt=\"dot\"></td><td>a | b</td></tr></table>",
        );
        editor.fill("", Some(&body), &[attachment]);
        editor.describe_picture(&anchor(&editor, 1), "A much longer description");
        let rich = editor.rich();
        let alts: Vec<&str> = rich
            .blocks
            .iter()
            .flat_map(|block| block.spans.iter())
            .filter(|span| span.image.is_some())
            .map(|span| span.text.as_str())
            .collect();
        assert_eq!(alts, ["dot", "A much longer description"]);
        let html = rich.to_html();
        assert!(html.contains("alt=\"A much longer description\""), "{html}");
        assert!(html.contains("a | b</td>"), "{html}");
        assert!(!html.contains("<td>b</td>"), "{html}");
    }

    /// A small picture as a PNG file holds it.
    fn png() -> Vec<u8> {
        let texture = gtk::gdk::MemoryTexture::new(
            3,
            2,
            gtk::gdk::MemoryFormat::R8g8b8a8,
            &gtk::glib::Bytes::from(&[255u8, 0, 0, 255].repeat(6)[..]),
            12,
        );
        texture.save_to_png_bytes().to_vec()
    }

    /// The pictures the buffer shows, in order: where each one comes from
    /// and the size it is drawn at.
    fn shown(editor: &Editor) -> Vec<(String, (i32, i32))> {
        let buffer = &editor.buffer;
        let anchors = editor.anchors.borrow();
        let mut found = Vec::new();
        let mut iter = buffer.start_iter();
        loop {
            if let Some(anchor) = iter.child_anchor()
                && let Some(widget) = anchor.widgets().first()
            {
                let src = anchors
                    .iter()
                    .find(|placed| placed.anchor == anchor)
                    .map_or_else(String::new, |placed| placed.src.clone());
                found.push((src, widget.size_request()));
            }
            if !iter.forward_char() {
                break;
            }
        }
        found
    }

    /// Format Markdown styles the lines around a picture and leaves the
    /// picture where it was, at its size. Undo gives back the body before
    /// with the picture, and Redo formats again with it. The second picture
    /// starts a line that Format makes a code block, which Undo makes a
    /// plain line again.
    fn format_markdown_keeps_pictures_through_undo_and_redo() {
        let (_view, editor) = opened("Look here:");
        editor.buffer.place_cursor(&editor.buffer.end_iter());
        editor.insert_image("dot@mailrs", "dot", &png());
        editor.buffer.insert_at_cursor(" and\n# Plan\n```\n");
        editor.insert_image("dot2@mailrs", "dot", &png());
        editor.buffer.insert_at_cursor("\n```");
        let before = editor.rich();
        let pictures = shown(&editor);
        assert_eq!(pictures.len(), 2, "{before:?}");
        editor.switch_format(ComposeFormat::Rich, &[]);
        let formatted = editor.rich();
        assert_eq!(formatted.blocks[0], before.blocks[0], "{formatted:?}");
        let kinds: Vec<BlockKind> = formatted.blocks.iter().map(|b| b.kind).collect();
        assert!(kinds.contains(&BlockKind::Heading(1)), "{formatted:?}");
        assert_eq!(kinds.last(), Some(&BlockKind::Code), "{formatted:?}");
        assert_eq!(shown(&editor), pictures);
        editor.buffer.undo();
        assert_eq!(editor.rich(), before, "{}", editor.markdown());
        assert_eq!(shown(&editor), pictures);
        editor.buffer.redo();
        assert_eq!(editor.rich(), formatted, "{}", editor.markdown());
        assert_eq!(shown(&editor), pictures);
        editor.buffer.undo();
        assert_eq!(editor.rich(), before, "{}", editor.markdown());
        assert_eq!(shown(&editor), pictures);
    }

    /// The bar's Format keeps a picture that sits in a line it rewrites,
    /// through Undo and Redo as well.
    fn format_keeps_a_picture_in_the_lines_it_rewrites() {
        let (_view, editor) = opened("");
        editor.buffer.insert_at_cursor("# Plan ");
        editor.insert_image("dot@mailrs", "dot", &png());
        editor.buffer.insert_at_cursor("\n\n- soup\n- salad");
        let before = editor.rich();
        let pictures = shown(&editor);
        assert!(editor.format_stray_markdown());
        let formatted = editor.rich();
        assert_eq!(
            formatted.blocks[0].kind,
            BlockKind::Heading(1),
            "{formatted:?}"
        );
        assert_eq!(
            formatted.blocks[0].spans.last(),
            Some(&Span::image("dot", "cid:dot@mailrs")),
            "{formatted:?}"
        );
        assert_eq!(shown(&editor), pictures);
        editor.buffer.undo();
        assert_eq!(editor.rich(), before, "{}", editor.markdown());
        assert_eq!(shown(&editor), pictures);
        editor.buffer.redo();
        assert_eq!(editor.rich(), formatted, "{}", editor.markdown());
        assert_eq!(shown(&editor), pictures);
    }

    /// Format keeps the cells of a typed table apart when a picture in one
    /// changes size while the Markdown around it is rewritten.
    fn format_keeps_a_table_rows_shape_with_a_picture() {
        let (_view, editor) = opened("");
        editor
            .buffer
            .insert_at_cursor("| Day | Note |\n| --- | --- |\n| ");
        editor.insert_image("dot@mailrs", "image", &png());
        editor.buffer.insert_at_cursor(" | a \\| b |");
        let before = editor.rich();
        let pictures = shown(&editor);
        assert!(editor.format_stray_markdown());
        let formatted = editor.rich();
        let html = formatted.to_html();
        assert!(html.contains("a | b</td>"), "{html}");
        assert!(!html.contains("<td>b</td>"), "{html}");
        assert_eq!(shown(&editor), pictures);
        editor.buffer.undo();
        assert_eq!(editor.rich(), before, "{}", editor.markdown());
        editor.buffer.redo();
        assert_eq!(editor.rich(), formatted, "{}", editor.markdown());
        assert_eq!(shown(&editor), pictures);
    }

    /// The Markdown bar's Format, undone in one step, gives back the body
    /// as it was, bold word and all, and Redo gives back the lists.
    fn undo_after_format_brings_the_earlier_styles_back() {
        let (_view, editor) = opened("Hi **Ann**.");
        editor.buffer.place_cursor(&editor.buffer.end_iter());
        editor.buffer.insert_at_cursor("\n- soup\n- salad");
        let before = editor.rich();
        assert!(editor.format_stray_markdown());
        let formatted = editor.rich();
        assert_eq!(formatted.blocks[2].kind, BlockKind::Bullet, "{formatted:?}");
        editor.buffer.undo();
        assert_eq!(editor.rich(), before, "{}", editor.markdown());
        editor.buffer.redo();
        assert_eq!(editor.rich(), formatted, "{}", editor.markdown());
        editor.buffer.undo();
        assert_eq!(editor.rich(), before, "{}", editor.markdown());
    }

    /// Format Markdown in a rich body is one step of Undo too, and the
    /// step puts back the styles the body had.
    fn undo_after_format_markdown_brings_the_earlier_body_back() {
        let (_view, editor) = opened("Hi **Ann**.");
        editor.buffer.place_cursor(&editor.buffer.end_iter());
        editor.buffer.insert_at_cursor("\n# Plan");
        let before = editor.rich();
        editor.switch_format(ComposeFormat::Rich, &[]);
        let formatted = editor.rich();
        assert_eq!(
            formatted.blocks[2].kind,
            BlockKind::Heading(1),
            "{formatted:?}"
        );
        editor.buffer.undo();
        assert_eq!(editor.rich(), before, "{}", editor.markdown());
        editor.buffer.redo();
        assert_eq!(editor.rich(), formatted, "{}", editor.markdown());
    }

    /// Words typed over, deleted with Backspace or with Delete come back
    /// on Undo with the styles they had.
    fn undo_brings_deleted_words_back_with_their_styles() {
        let (_view, editor) = opened("plain **words** end");
        let before = editor.rich();
        select(&editor, 6, 11);
        editor.buffer.begin_user_action();
        editor.buffer.delete_selection(true, true);
        editor.buffer.insert_interactive_at_cursor("x", true);
        editor.buffer.end_user_action();
        editor.buffer.undo();
        assert_eq!(editor.rich(), before, "{}", editor.markdown());

        let (_view, editor) = opened("plain **words**");
        let before = editor.rich();
        for _ in 0..5 {
            editor.buffer.begin_user_action();
            let mut end = editor.buffer.end_iter();
            editor.buffer.backspace(&mut end, true, true);
            editor.buffer.end_user_action();
        }
        while editor.buffer.can_undo() && editor.source() != "plain words" {
            editor.buffer.undo();
        }
        assert_eq!(editor.rich(), before, "{}", editor.markdown());

        let (_view, editor) = opened("**bold** *it*");
        let before = editor.rich();
        for _ in 0..4 {
            editor.buffer.begin_user_action();
            let (mut from, mut to) = (editor.buffer.start_iter(), editor.buffer.iter_at_offset(1));
            editor.buffer.delete_interactive(&mut from, &mut to, true);
            editor.buffer.end_user_action();
        }
        assert_eq!(editor.source(), " it");
        while editor.buffer.can_undo() && editor.source() != "bold it" {
            editor.buffer.undo();
        }
        assert_eq!(editor.rich(), before, "{}", editor.markdown());
    }

    fn typed_markdown_formats_in_place_as_one_undo_step() {
        let typed = "Hi Ann,\n\n# Plan\n\n- soup\n- salad";
        let (_view, editor) = opened("");
        editor.buffer.insert_at_cursor(typed);
        assert!(editor.markdown_left());
        assert!(editor.format_stray_markdown());
        assert!(!editor.markdown_left());
        assert_eq!(
            richbuffer::kind_at(&editor.buffer, 2),
            BlockKind::Heading(1)
        );
        assert_eq!(richbuffer::kind_at(&editor.buffer, 5), BlockKind::Bullet);
        assert_eq!(
            editor.rich().to_plain(),
            "Hi Ann,\n\nPlan\n\n- soup\n- salad"
        );
        // The cursor stays at the end, where the writer was typing.
        let cursor = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
        assert!(cursor.is_end(), "{}", cursor.offset());
        editor.buffer.undo();
        assert_eq!(editor.source(), typed);
        // Nothing left to format is no change at all.
        let (_view, editor) = opened("Hi Ann,\n\nSee you Friday - bring soup.");
        assert!(!editor.markdown_left());
        assert!(!editor.format_stray_markdown());
    }

    fn typed_table_marks_format_as_a_table() {
        let typed = "| Day | Dish |\n| --- | ---: |\n| Mon | Soup |";
        let (_view, editor) = opened("");
        editor.buffer.insert_at_cursor(typed);
        assert!(editor.format_stray_markdown());
        let formatted = editor.rich();
        let kinds: Vec<BlockKind> = formatted.blocks.iter().map(|block| block.kind).collect();
        assert_eq!(kinds, [BlockKind::TableRow, BlockKind::TableRow]);
        let html = formatted.to_html();
        assert!(html.contains("<table"), "{html}");
        assert!(html.contains("text-align:right"), "{html}");
        assert_eq!(editor.markdown(), typed);
        editor.buffer.undo();
        assert_eq!(editor.source(), typed);
        editor.switch_format(ComposeFormat::Markdown, &[]);
        assert_eq!(editor.source(), typed);
        editor.switch_format(ComposeFormat::Rich, &[]);
        assert!(editor.rich().to_html().contains("<table"));
    }

    fn enter_after_a_table_starts_a_paragraph() {
        let (_view, editor) = opened("| Day | Dish |\n| --- | --- |\n| Mon | Soup |");
        let end = editor.buffer.end_iter();
        editor.buffer.place_cursor(&end);
        assert!(editor.enter());
        editor.buffer.insert_at_cursor("Notes");
        let kinds: Vec<BlockKind> = editor
            .rich()
            .blocks
            .iter()
            .map(|block| block.kind)
            .collect();
        assert_eq!(
            kinds,
            [
                BlockKind::TableRow,
                BlockKind::TableRow,
                BlockKind::Paragraph
            ]
        );
    }

    fn format_keeps_styled_words_and_the_quote() {
        let (_view, editor) =
            opened("Hi **Ann**.\n\nOn Monday, Ann wrote:\n\n> \\- one\n> \\- two\n> \\# three");
        assert_eq!(richbuffer::quote_at(&editor.buffer, 4), 1);
        let quoted_before: Vec<Block> = editor.rich().blocks[1..].to_vec();
        cursor_at(&editor, 7);
        editor.buffer.insert_at_cursor("\n- soup\n- salad");
        assert!(editor.format_stray_markdown());
        let after = editor.rich();
        assert!(after.blocks[0].spans[1].style.bold, "{after:?}");
        // A list sets itself apart from the paragraph above it, as it
        // does in any body read from Markdown.
        assert!(after.blocks[1].is_blank(), "{after:?}");
        assert_eq!(after.blocks[2].kind, BlockKind::Bullet, "{after:?}");
        assert_eq!(after.blocks[3].kind, BlockKind::Bullet, "{after:?}");
        assert_eq!(after.blocks[4..].to_vec(), quoted_before);
    }

    fn pasted_markdown_arrives_styled_and_goes_back_to_plain() {
        let markdown = "# Plan\n\n- soup\n- salad";
        let (_view, editor) = opened("Hi");
        cursor_at(&editor, 2);
        editor.buffer.insert_at_cursor("\n");
        let pasted = editor.paste_markdown(markdown);
        assert_eq!(
            richbuffer::kind_at(&editor.buffer, 1),
            BlockKind::Heading(1)
        );
        assert_eq!(editor.rich().to_plain(), "Hi\nPlan\n\n- soup\n- salad");
        assert!(!editor.markdown_left());
        assert!(editor.unpaste(pasted));
        assert_eq!(editor.source(), format!("Hi\n{markdown}"));
        assert!(editor.markdown_left());
        // One Undo takes the plain text out, and one more the whole paste.
        editor.buffer.undo();
        editor.buffer.undo();
        assert_eq!(editor.source(), "Hi\n");
        // A paste the writer has since edited stays as it is.
        let (_view, editor) = opened("");
        let pasted = editor.paste_markdown(markdown);
        cursor_at(&editor, 2);
        editor.buffer.insert_at_cursor("x");
        assert!(!editor.unpaste(pasted));
    }

    fn a_markdown_draft_opens_styled() {
        // What the assistant and a template hand over: Markdown, which a
        // rich body shows styled.
        let (_view, editor) = opened("Hi,\n\n## Agenda\n\n1. **Budget**\n2. [Plan](https://e.com)");
        assert!(!editor.markdown_left());
        assert_eq!(
            richbuffer::kind_at(&editor.buffer, 2),
            BlockKind::Heading(2)
        );
        assert_eq!(richbuffer::kind_at(&editor.buffer, 4), BlockKind::Numbered);
    }

    fn an_unfolded_quote_lands_where_the_folded_one_would_go() {
        use mailrs_client::compose::{unfolded_markdown, unfolded_rich};

        let quoted = "On Monday, Ann wrote:\n> hi\n>\n> there";
        let history = Unfolding {
            markdown: quoted.into(),
            rich: RichBody::from_markdown(quoted),
        };
        for typed in ["Thanks.\n\n-- \nDana\n\n", "\n\n", ""] {
            for format in [ComposeFormat::Rich, ComposeFormat::Markdown] {
                let view = gtk::TextView::new();
                let editor = Editor::new(&view, format);
                editor.fill(typed, None, &[]);
                cursor_at(&editor, 3);
                let cursor = editor
                    .buffer
                    .iter_at_mark(&editor.buffer.get_insert())
                    .offset();
                let before = editor.written();
                editor.append_history(&history);
                let after = editor.written();
                match format {
                    ComposeFormat::Markdown => assert_eq!(
                        after.markdown,
                        unfolded_markdown(&before.markdown, quoted),
                        "{typed:?}"
                    ),
                    ComposeFormat::Rich => {
                        let mut expected =
                            unfolded_rich(before.rich.as_ref().unwrap(), &history.rich);
                        // Blank separator lines have no quote tag in the buffer.
                        for block in &mut expected.blocks {
                            if block.kind == BlockKind::Paragraph && block.spans.is_empty() {
                                block.quote = 0;
                            }
                        }
                        assert_eq!(after.rich, Some(expected), "{typed:?}");
                    }
                }
                // The cursor stays among the words. In a body of blank lines
                // it sat in what the trim took, and goes to the top.
                let now = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
                let wanted = if typed.trim().is_empty() { 0 } else { cursor };
                assert_eq!(now.offset(), wanted, "{format:?} {typed:?}");
                assert_eq!(editor.history_present(), Some(true), "{format:?} {typed:?}");
                // One Undo takes the whole quote back out, and says so, for
                // the composer to fold it again.
                editor.buffer.undo();
                assert_eq!(
                    editor.written().markdown,
                    before.markdown,
                    "{format:?} {typed:?}"
                );
                assert_eq!(
                    editor.history_present(),
                    Some(false),
                    "{format:?} {typed:?}"
                );
                // Folded again, the reply sends as it did before the unfold.
                let folded = |written: &Written| {
                    let mut draft = mailrs_client::compose::Draft::new(
                        1,
                        mailrs_domain::Address {
                            name: None,
                            email: "dana@example.com".into(),
                        },
                    );
                    draft.markdown = written.markdown.clone();
                    draft.rich = written.rich.clone();
                    draft.quoted = Some(quoted.to_string());
                    let raw =
                        mailrs_client::compose::build_mime(&draft, 0, "id@example.com").unwrap();
                    let parsed = mail_parser::MessageParser::default().parse(&raw).unwrap();
                    (
                        parsed.body_text(0).map(|t| t.to_string()),
                        parsed.body_html(0).map(|h| h.to_string()),
                    )
                };
                assert_eq!(
                    folded(&editor.written()),
                    folded(&before),
                    "{format:?} {typed:?}"
                );
                // Redo puts it back in the body.
                editor.buffer.redo();
                assert_eq!(
                    editor.written().markdown,
                    after.markdown,
                    "{format:?} {typed:?}"
                );
                assert_eq!(editor.history_present(), Some(true), "{format:?} {typed:?}");
            }
        }
    }

    /// A long quoted reply: a line to write on, and 3,000 quoted lines.
    fn long_reply() -> String {
        let mut body = String::from("Hi Ann,\n\nOn Monday, Ann wrote:\n");
        for n in 0..3000 {
            body.push_str(&format!("> line {n}\n"));
        }
        body
    }

    fn a_keystroke_looks_at_its_own_lines_only() {
        for format in [ComposeFormat::Rich, ComposeFormat::Markdown] {
            let view = gtk::TextView::new();
            let editor = Editor::new(&view, format);
            editor.fill(&long_reply(), None, &[]);
            cursor_at(&editor, 3);
            editor.looked_at.set(0);
            editor.buffer.insert_at_cursor("x");
            assert!(
                editor.looked_at.get() < 5,
                "{format:?} looked at {} lines for one letter",
                editor.looked_at.get()
            );
        }
        // Lines still read as quoted and lists still count after edits.
        let (_view, editor) = opened("1. one\n2. two\n3. three\n\nafter");
        // Past the marker and the first letter.
        cursor_at(&editor, 4);
        editor.enter();
        editor.buffer.insert_at_cursor("half");
        assert_eq!(
            editor.rich().to_plain(),
            "1. o\n2. halfne\n3. two\n4. three\n\nafter"
        );
        let view = gtk::TextView::new();
        let editor = Editor::new(&view, ComposeFormat::Markdown);
        editor.fill("plain\nwords", None, &[]);
        cursor_at(&editor, 6);
        editor.buffer.insert_at_cursor("> ");
        assert_eq!(richbuffer::quote_at(&editor.buffer, 1), 1);
        assert_eq!(richbuffer::kind_at(&editor.buffer, 0), BlockKind::Paragraph);
    }

    fn the_body_is_read_once_for_a_draft() {
        let (_view, editor) = opened(&long_reply());
        editor.reads.set(0);
        let written = editor.written();
        assert_eq!(editor.reads.get(), 1);
        assert_eq!(written.markdown, written.rich.unwrap().to_markdown());
    }

    fn opened(markdown: &str) -> (gtk::TextView, Rc<Editor>) {
        let view = gtk::TextView::new();
        let editor = Editor::new(&view, ComposeFormat::Rich);
        editor.fill(markdown, None, &[]);
        (view, editor)
    }

    fn select(editor: &Editor, from: i32, to: i32) {
        let buffer = &editor.buffer;
        buffer.select_range(&buffer.iter_at_offset(from), &buffer.iter_at_offset(to));
    }

    fn cursor_at(editor: &Editor, offset: i32) {
        editor
            .buffer
            .place_cursor(&editor.buffer.iter_at_offset(offset));
    }

    fn a_style_goes_on_the_selection_and_comes_off_again() {
        let (_view, editor) = opened("plain words");
        select(&editor, 6, 11);
        editor.toggle("bold");
        assert_eq!(editor.markdown(), "plain **words**");
        assert!(editor.style_here().bold);
        editor.toggle("bold");
        assert_eq!(editor.markdown(), "plain words");
        editor.toggle("underline");
        assert_eq!(editor.markdown(), "plain <u>words</u>");
        assert!(editor.style_here().underline);
        editor.toggle("underline");
        assert_eq!(editor.markdown(), "plain words");
    }

    fn a_style_chosen_at_the_cursor_goes_on_what_is_typed() {
        let (_view, editor) = opened("plain");
        cursor_at(&editor, 5);
        editor.toggle("italic");
        assert!(editor.style_here().italic);
        editor.buffer.insert_at_cursor(" leaning");
        assert_eq!(editor.markdown(), "plain *leaning*");
    }

    fn lines_become_lists_and_headings() {
        let (_view, editor) = opened("one\ntwo\nthree");
        select(&editor, 0, 9);
        editor.list(BlockKind::Numbered);
        assert_eq!(editor.rich().to_plain(), "1. one\n2. two\n3. three");
        editor.list(BlockKind::Numbered);
        assert_eq!(editor.rich().to_plain(), "one\ntwo\nthree");
        cursor_at(&editor, 0);
        editor.list(BlockKind::Bullet);
        assert_eq!(editor.rich().to_plain(), "- one\ntwo\nthree");
        cursor_at(&editor, 12);
        editor.set_block(BlockKind::Heading(1));
        let kinds: Vec<BlockKind> = editor.rich().blocks.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            [
                BlockKind::Bullet,
                BlockKind::Paragraph,
                BlockKind::Heading(1)
            ]
        );
    }

    fn enter_carries_a_list_on_and_leaves_it_on_an_empty_item() {
        let (_view, editor) = opened("- soup");
        let end = editor.buffer.end_iter();
        editor.buffer.place_cursor(&end);
        assert!(editor.enter());
        editor.buffer.insert_at_cursor("salad");
        assert_eq!(editor.rich().to_plain(), "- soup\n- salad");
        assert!(editor.enter());
        // Enter on the empty item leaves the list.
        assert!(editor.enter());
        let kinds: Vec<BlockKind> = editor.rich().blocks.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            [BlockKind::Bullet, BlockKind::Bullet, BlockKind::Paragraph]
        );
        // A plain line leaves Enter to the text view.
        let (_view, editor) = opened("just words");
        assert!(!editor.enter());
    }

    fn a_link_goes_where_the_held_words_were() {
        let (_view, editor) = opened("see the menu today");
        select(&editor, 4, 12);
        let held = editor.start_link().expect("rich text holds the words");
        assert_eq!(held.text, "the menu");
        // Typing before the words while the dialog is open moves them on,
        // and the marks go with them.
        let mut start = editor.buffer.start_iter();
        editor.buffer.insert(&mut start, "Do ");
        editor.link(held, "our menu", "https://e.com");
        assert_eq!(editor.markdown(), "Do see [our menu](https://e.com) today");
    }

    fn the_body_moves_to_markdown_and_back() {
        let (_view, editor) = opened("Hi **Ann**\n\n- soup\n- salad\n\n> quoted");
        let rich = editor.rich();
        editor.switch_format(ComposeFormat::Markdown, &[]);
        assert_eq!(editor.format(), ComposeFormat::Markdown);
        assert_eq!(editor.source(), rich.to_markdown());
        assert_eq!(editor.written().rich, None);
        // Markdown has no styles to show on the bar.
        assert_eq!(editor.style_here(), Style::default());
        editor.switch_format(ComposeFormat::Rich, &[]);
        assert_eq!(editor.rich(), rich);
        assert_eq!(editor.written().rich, Some(rich));
    }

    fn clearing_formatting_takes_the_list_markers_too() {
        let (_view, editor) = opened("- **one**\n- two\n\n1. first\n2. second");
        editor.clear();
        assert_eq!(editor.rich().to_plain(), "one\ntwo\n\nfirst\nsecond");
        assert!(
            editor
                .rich()
                .blocks
                .iter()
                .all(|b| b.kind == BlockKind::Paragraph
                    && b.spans.iter().all(|s| s.style == Style::default()))
        );
        // Part of a list: the numbers after it count again from one.
        let (_view, editor) = opened("1. one\n2. two\n3. three");
        select(&editor, 3, 5);
        editor.clear();
        assert_eq!(editor.rich().to_plain(), "one\n1. two\n2. three");
    }

    fn markdown_signature_quotes_follow_the_sender() {
        let view = gtk::TextView::new();
        let editor = Editor::new(&view, ComposeFormat::Markdown);
        let old = "> me@example.com";
        let new = "> me+shop@example.com";
        let history = "\n\nOn Monday, Ann wrote:\n> Original message";
        editor.fill(
            &format!(
                "{}{}",
                mailrs_client::compose::with_signature("Hello", old, true),
                history
            ),
            None,
            &[],
        );
        assert!(editor.swap_signature(old, new, true));
        assert!(editor.markdown().contains(new));
        assert!(editor.swap_signature(new, "", true));
        assert!(!editor.markdown().contains("example.com"));
        assert!(editor.markdown().ends_with(history));
    }

    fn a_signature_with_no_separator_follows_the_sender() {
        const BODY: &str = "Hi Ann,\n\nDana\n\nOn Monday, Ann wrote:\n> hi";
        for format in [ComposeFormat::Rich, ComposeFormat::Markdown] {
            let view = gtk::TextView::new();
            let editor = Editor::new(&view, format);
            editor.fill(BODY, None, &[]);
            assert!(
                editor.swap_signature("Dana", "Dana Reyes", false),
                "{format:?}"
            );
            let text = match format {
                ComposeFormat::Markdown => editor.markdown(),
                ComposeFormat::Rich => editor.rich().to_plain(),
            };
            assert!(text.contains("Dana Reyes"), "{format:?} {text}");
            assert!(
                !text.contains("--") && text.contains("> hi"),
                "{format:?} {text}"
            );
        }
    }

    fn a_new_signature_keeps_the_quote_below_it() {
        for old in ["", "Dana", "> Dana\n> Sales"] {
            let view = gtk::TextView::new();
            let editor = Editor::new(&view, ComposeFormat::Rich);
            let mut body =
                RichBody::from_markdown(&mailrs_client::compose::with_signature("", old, true));
            let quote =
                Block::new(BlockKind::Paragraph, vec![Span::plain("Original message")]).quoted(1);
            body.blocks.push(quote.clone());
            editor.fill("", Some(&body), &[]);
            assert!(editor.swap_signature(old, "Dana Reyes", true));
            assert_eq!(editor.rich().blocks.last(), Some(&quote));
        }
    }

    /// GTK warns about a stale iterator when a handler changes the text
    /// inside an edit's signal, and a loop on such an iterator froze the
    /// composer. Counts those warnings; a watchdog ends a hang.
    fn a_large_signature_survives_paste_and_delete() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        static STALE: AtomicUsize = AtomicUsize::new(0);
        glib::log_set_writer_func(|level, fields| {
            let stale = fields.iter().any(|f| {
                f.key() == "MESSAGE"
                    && f.value_str()
                        .is_some_and(|m| m.contains("Invalid text buffer iterator"))
            });
            if stale {
                STALE.fetch_add(1, Ordering::SeqCst);
            }
            glib::log_writer_default(level, fields)
        });
        let finished = std::sync::Arc::new(AtomicBool::new(false));
        let watching = finished.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(120));
            if !watching.load(Ordering::SeqCst) {
                eprintln!("the composer hung on a large signature");
                std::process::abort();
            }
        });
        let mut sig = String::from("-- \n**Dana Reyes**  \nSales\n\n");
        for n in 0..20 {
            sig.push_str(&format!("| Name {n} | [site](https://example.com/{n}) |\n"));
        }
        for n in 0..20 {
            sig.push_str(&format!("- item {n} with *style* and **bold**\n"));
        }
        for n in 0..20 {
            sig.push_str(&format!("{}. numbered **{n}**\n", n + 1));
        }
        let body = format!("Hi Ann,\n\nSome words.\n\n{sig}\nOn Monday, Ann wrote:\n> hi\n");
        let (_view, editor) = opened(&body);
        let end = editor.buffer.end_iter().offset();
        for at in [0, 5, end / 2, end - 3] {
            cursor_at(&editor, at);
            editor.buffer.begin_user_action();
            editor.buffer.insert_at_cursor("pasted\nlines\n1. a\n2. b");
            editor.buffer.end_user_action();
            let _ = editor.written();
            select(&editor, at, at + 40);
            editor.buffer.begin_user_action();
            editor.buffer.delete_selection(true, true);
            editor.buffer.end_user_action();
            let _ = editor.written();
            editor.paste_markdown("# head\n\n- one\n- two\n\n**bold** text");
            for _ in 0..3 {
                editor.view.emit_by_name::<()>("backspace", &[]);
            }
            editor.buffer.undo();
            editor.buffer.undo();
            editor.buffer.redo();
        }
        finished.store(true, Ordering::SeqCst);
        assert_eq!(
            STALE.load(Ordering::SeqCst),
            0,
            "an edit left GTK a stale iterator"
        );
    }

    fn a_new_signature_leaves_the_cursor_and_undo_alone() {
        const BODY: &str = "Hi Ann,\n\n-- \nDana\n\nOn Monday, Ann wrote:\n> hi";
        for format in [ComposeFormat::Rich, ComposeFormat::Markdown] {
            let view = gtk::TextView::new();
            let editor = Editor::new(&view, format);
            editor.fill(BODY, None, &[]);
            cursor_at(&editor, 6);
            editor.buffer.begin_user_action();
            editor.buffer.insert_at_cursor("!");
            editor.buffer.end_user_action();
            let before = editor.markdown();
            let wanted = restyle_signature(&before, "Dana", "Dana Reyes\nSales", true);

            assert!(editor.swap_signature("Dana", "Dana Reyes\nSales", true));
            match format {
                ComposeFormat::Markdown => assert_eq!(editor.markdown(), wanted),
                ComposeFormat::Rich => assert_eq!(
                    editor.rich().to_plain(),
                    RichBody::from_markdown(&wanted).to_plain()
                ),
            }
            let cursor = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
            assert_eq!(cursor.offset(), 7, "{format:?}");
            assert!(editor.buffer.can_undo(), "{format:?}");
            // A signature the writer rewrote stays as they wrote it.
            assert!(!editor.swap_signature("Dana", "Sales", true), "{format:?}");
        }
    }
}

/// The picture the keyboard menu is for: the one right after the cursor,
/// else the one right before it, as after typing past a picture.
fn picture_beside<A>(ahead: Option<A>, behind: Option<A>) -> Option<A> {
    ahead.or(behind)
}

#[cfg(test)]
mod tests {
    use super::picture_beside;

    #[test]
    fn the_keyboard_menu_takes_the_picture_after_the_cursor_first() {
        assert_eq!(picture_beside(Some(1), Some(2)), Some(1));
    }

    #[test]
    fn the_keyboard_menu_takes_the_picture_just_typed_past() {
        assert_eq!(picture_beside(None, Some(2)), Some(2));
    }

    #[test]
    fn with_no_picture_beside_the_cursor_the_text_menu_opens() {
        assert_eq!(picture_beside::<i32>(None, None), None);
    }
}
