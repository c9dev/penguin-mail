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
use std::rc::Rc;

use crate::ui::safe_popover::{PopoverResult, safe_popup_at};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use mailrs_domain::translate::gettext;

use super::pictures;
use super::removals::{Playback, Removal, Removals};
use super::richbuffer::{self, Anchors};
use super::table::{PlacedTable, TableSizing, TableWidget, Tables};
use mailrs_client::compose::{
    LineChange, LinePrefix, OutgoingAttachment, Unfolding, signature_change, toggle_prefix,
};
use mailrs_client::richtext::{
    Align, Block, BlockKind, Font, RichBody, Style, TableData, TypeDefaults,
};
use mailrs_client::settings::ComposeFormat;
use mailrs_client::stray_markdown;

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
    /// How many pasted tables stayed in their pipe lines.
    pub pipe_tables: usize,
    /// The pasted table fragment as it first read, when it held rows: the
    /// cell text lives in widgets, outside the buffer slice `shown` compares.
    shown_table_body: Option<RichBody>,
}

/// Why a rich body is going in at the cursor, which decides whether a
/// selection is replaced and whether flattening a table is a refusal.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyInsertion {
    Template,
    MarkdownPaste,
    StructuredPaste,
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

#[derive(Clone)]
enum KeptObject {
    Picture(KeptPicture),
    Table(TableData, TableSizing),
}

type TablesChanged = Rc<RefCell<Option<Rc<dyn Fn()>>>>;
type CellTarget = Rc<RefCell<Option<(Rc<TableWidget>, gtk::TextView)>>>;

/// Cells still mounted in the composer. Deleted anchors never spend the
/// shared budget, no matter which caller filtered the tables before this sum.
fn mounted_table_cells<'a>(placed: impl IntoIterator<Item = &'a PlacedTable>) -> usize {
    placed
        .into_iter()
        .filter(|placed| !placed.anchor.is_deleted())
        .map(|placed| placed.widget.cell_count())
        .sum()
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
    removals: RefCell<Removals<gtk::TextTag, KeptObject>>,
    /// Pictures going into the body, each with the offset of the character
    /// that stands for it while its step of Undo is made.
    placing: RefCell<Vec<(i32, KeptPicture)>>,
    /// The mounted tables, by anchor identity.
    tables: Rc<RefCell<Tables>>,
    /// The table and cell a writing action belongs to, while the focus
    /// merely visits the bar: one target per composer, so a press never
    /// lands in a table the writer already left for another.
    target: CellTarget,
    /// How many imported tables kept their pipe lines in the last
    /// fill, too big or too rich for the cell editor.
    pipe_tables: Cell<usize>,
    /// Tables going into the body, each with the offset of the character
    /// that stands for it while its step of Undo is made. The mount
    /// happens inside the step's own replay, as the picture's does.
    placing_tables: RefCell<Vec<(i32, TableData)>>,
    /// Pictures to show again once the insertion under way is over, each
    /// with the offset of the bare character standing in for it.
    swaps: RefCell<Vec<(i32, KeptObject)>>,
    /// The picture whose menu is open.
    describing: RefCell<Option<gtk::TextChildAnchor>>,
    /// Told when the writer changes the words that describe a picture.
    on_described: RefCell<Option<Box<dyn Fn()>>>,
    /// What to tell when the text of a table's cell changes: the letter
    /// is dirty the same as when the body is. Shared with the closures
    /// every mounted table carries, so a table mounted before the caller
    /// registered, as an imported draft's is, still reaches the callback
    /// once it exists.
    on_tables_changed: TablesChanged,
    /// True while an Undo or Redo changes the buffer.
    replaying: Cell<bool>,
    /// Which way the step under way is playing, for the removals cursor:
    /// the signal carrying the replay says it, since GTK does not.
    playback: Cell<Playback>,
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
    /// Lines the per-keystroke upkeep looked at, for the checks.
    #[cfg(test)]
    looked_at: Cell<usize>,
    /// Times the styled body was read out of the buffer.
    #[cfg(test)]
    reads: Cell<usize>,
}

/// `markdown` without its `![alt](cid:…)` pictures, and whether any was there.
fn without_cid_pictures(markdown: &str) -> (String, bool) {
    let mut out = String::new();
    let mut rest = markdown;
    let mut left = false;
    while let Some(at) = rest.find("![") {
        let picture = rest[at..]
            .find("](cid:")
            .and_then(|mid| rest[at + mid..].find(')').map(|end| at + mid + end + 1));
        match picture {
            Some(end) => {
                out.push_str(&rest[..at]);
                rest = &rest[end..];
                left = true;
            }
            None => {
                out.push_str(&rest[..at + 2]);
                rest = &rest[at + 2..];
            }
        }
    }
    out.push_str(rest);
    (out, left)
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
            tables: Rc::new(RefCell::new(Vec::new())),
            target: Rc::new(RefCell::new(None)),
            pipe_tables: Cell::new(0),
            placing_tables: RefCell::new(Vec::new()),
            placing: RefCell::new(Vec::new()),
            swaps: RefCell::new(Vec::new()),
            describing: RefCell::new(None),
            on_described: RefCell::new(None),
            on_tables_changed: Rc::new(RefCell::new(None)),
            replaying: Cell::new(false),
            playback: Cell::new(Playback::Undo),
            history_start: RefCell::new(None),
            history_gap: Cell::new(2),
            history_was: Cell::new(None),
            touched: Cell::new(None),
            renumber: Cell::new(None),
            #[cfg(test)]
            looked_at: Cell::new(0),
            #[cfg(test)]
            reads: Cell::new(0),
        });
        editor.wire();
        editor
    }

    /// Typed text takes the style it follows and the kind of its line, and
    /// a cursor that moves away drops a style chosen for the old place.
    fn wire(self: &Rc<Self>) {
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
                let direction = match signal {
                    "undo" => Playback::Undo,
                    _ => Playback::Redo,
                };
                let weak = Rc::downgrade(self);
                self.buffer.connect_local(signal, after, move |_| {
                    if let Some(editor) = weak.upgrade() {
                        editor.replaying.set(replaying);
                        if replaying {
                            editor.history_was.set(editor.history_present());
                            editor.playback.set(direction);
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

    /// Calls `changed` each time the writer changes the text of a table's
    /// cell. The body's own changes do not come through here; they have
    /// the buffer's signal, as before.
    pub fn connect_tables_changed(&self, changed: impl Fn() + 'static) {
        self.on_tables_changed.replace(Some(Rc::new(changed)));
    }

    /// The buffer of one mounted cell, for the composer-level checks that
    /// type where the writer would.
    #[cfg(test)]
    pub fn cell_buffer_for_test(
        &self,
        table: usize,
        row: usize,
        col: usize,
    ) -> Option<gtk::TextBuffer> {
        Some(
            self.tables
                .borrow()
                .get(table)?
                .widget
                .cells()
                .get(row)?
                .get(col)?
                .buffer(),
        )
    }

    /// One mounted cell's widget, for the composer-level input checks.
    #[cfg(test)]
    pub fn cell_widget_for_test(
        &self,
        table: usize,
        row: usize,
        col: usize,
    ) -> Option<gtk::TextView> {
        Some(
            self.tables
                .borrow()
                .get(table)?
                .widget
                .cells()
                .get(row)?
                .get(col)?
                .clone(),
        )
    }

    /// One mounted table's container, for the composer-level input checks.
    #[cfg(test)]
    pub fn tables_container_for_test(&self, table: usize) -> Option<gtk::ScrolledWindow> {
        Some(self.tables.borrow().get(table)?.widget.container.clone())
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
        let playback = self.replaying.get().then(|| self.playback.get());
        self.removals.borrow_mut().removed(
            Removal {
                at: start.offset(),
                text,
                runs: richbuffer::tag_runs(start, end),
                picture_before,
                picture_after: richbuffer::picture_tags(end),
                pictures,
            },
            playback,
        );
    }

    /// The pictures in `text`, which starts at offset `at`, each with its
    /// place in `text`: those the buffer shows, and the one going in.
    fn pictures_in(&self, at: i32, text: &str) -> Vec<(i32, KeptObject)> {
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
            if let Some(anchor) = self.buffer.iter_at_offset(offset).child_anchor()
                && let Some(table) = self.tables.borrow().iter().find(|p| p.anchor == anchor)
            {
                found.push((
                    index as i32,
                    KeptObject::Table(table.widget.data(), table.widget.sizing()),
                ));
                continue;
            }
            if let Some((_, data)) = self
                .placing_tables
                .borrow()
                .iter()
                .find(|(place, _)| *place == offset)
            {
                found.push((
                    index as i32,
                    KeptObject::Table(data.clone(), TableSizing::default()),
                ));
                continue;
            }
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
            let going_in = placing
                .iter()
                .find(|(place, _)| *place == offset)
                .map(|(_, picture)| picture.clone());
            if let Some(picture) = shown.or(going_in) {
                found.push((index as i32, KeptObject::Picture(picture)));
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
        let direction = self.playback.get();
        let Some(removal) = self
            .removals
            .borrow_mut()
            .find_playback(offset, &text, direction)
        else {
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
        let swaps: Vec<(i32, KeptObject)> = self.swaps.borrow_mut().drain(..).collect();
        // The flag only flips when there is something to swap or mount:
        // touching it on every insertion would end a surrounding user
        // action's hold on the editor's own handlers before its time.
        if swaps.is_empty() {
            return;
        }
        self.busy.set(true);
        for (offset, object) in swaps {
            let picture = match object {
                KeptObject::Table(data, sizing) => {
                    let widget = Rc::new(TableWidget::new(&data));
                    widget.set_sizing(sizing);
                    self.wire_table(&widget);
                    super::table::mount(&self.view, offset, widget, &self.tables);
                    continue;
                }
                KeptObject::Picture(picture) => picture,
            };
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

    /// Wires a table going into the body: the keys, focus tracking, and one
    /// change notice that reads the callback registered at the time it fires.
    /// The order of mount and registration stops mattering, which is what a
    /// draft filled before the composer wired itself needs.
    fn wire_table(&self, widget: &Rc<TableWidget>) {
        widget.wire_keys(&self.view);
        let target = Rc::downgrade(&self.target);
        let table = Rc::downgrade(widget);
        widget.connect_focused(move |cell| {
            if let Some(target) = target.upgrade()
                && let Some(table) = table.upgrade()
            {
                target.replace(Some((table, cell.clone())));
            }
        });
        let on_changed = Rc::clone(&self.on_tables_changed);
        widget.connect_changed(move || {
            if let Some(changed) = on_changed.borrow().clone() {
                changed();
            }
        });
        let tables = Rc::downgrade(&self.tables);
        widget.connect_can_grow(move |additional| {
            tables.upgrade().is_some_and(|tables| {
                let used = mounted_table_cells(tables.borrow().iter());
                IMPORT_CELL_BUDGET.saturating_sub(used) >= additional
            })
        });
    }

    /// Mounts the table an imported body brought, on the empty line the
    /// write left for it. The line's own look, quote depth included, is
    /// already on it, and the mount keeps it the way it does for one the
    /// writer inserted.
    fn mount_imported(&self, line: i32, data: &TableData, quote: u8) {
        let buffer = &self.buffer;
        let Some(mut at) = buffer.iter_at_line(line) else {
            return;
        };
        // forward_to_line_end on a line already ended jumps to the next
        // one's, and the table would mount a line below its own.
        if !at.ends_line() {
            at.forward_to_line_end();
        }
        let offset = at.offset();
        buffer.insert(&mut at, "\u{fffc}");
        // The depth the table came in at goes on the placeholder ink now:
        // a tag holds on a character, and the empty line never had one
        // for the mount to read back.
        richbuffer::set_quote(buffer, line, quote);
        let widget = Rc::new(TableWidget::new(data));
        self.wire_table(&widget);
        super::table::mount(&self.view, offset, widget, &self.tables);
    }

    /// Writes a whole body styled, mounting the tables the rows admit:
    /// the one way a replacement route does it, so a draft opened, a
    /// template applied or a return from Markdown all grid the same.
    fn write_mounting(&self, body: &RichBody, attachments: &[OutgoingAttachment]) {
        let (flattened, tables, kept_as_pipes) = split_tables(body, true, IMPORT_CELL_BUDGET);
        self.pipe_tables.set(kept_as_pipes);
        richbuffer::write(
            &self.view,
            &flattened,
            attachments,
            &mut self.anchors.borrow_mut(),
        );
        for (line, data, quote) in &tables {
            self.mount_imported(*line, data, *quote);
        }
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
                self.write_mounting(body, attachments);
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

    /// How many cells the cell budget still has, leaving out the tables a
    /// paste selection wholly covers because those anchors are going away.
    fn available_table_cells(&self, replacing: Option<(gtk::TextIter, gtk::TextIter)>) -> usize {
        let selected = replacing.map(|(from, to)| (from.offset(), to.offset()));
        let tables = self.tables.borrow();
        let kept = tables.iter().filter(|placed| {
            selected.is_none_or(|(from, to)| {
                if placed.anchor.is_deleted() {
                    // A deleted anchor has no iter to compare; the sum drops it.
                    return true;
                }
                let at = self.buffer.iter_at_child_anchor(&placed.anchor).offset();
                !(at >= from && at < to)
            })
        });
        let used = mounted_table_cells(kept);
        IMPORT_CELL_BUDGET.saturating_sub(used)
    }

    /// How many tables in the body the last fill left as pipe lines
    /// because they would not fit the cell editor.
    pub fn pipe_tables(&self) -> usize {
        self.pipe_tables.get()
    }

    /// Turns a style on or off: over the selection, or for what comes next.
    /// In Markdown it puts the marks around the selection instead.
    pub fn toggle(&self, tag: &'static str) -> bool {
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
            // The marks are text: the buffer's own change notice tells.
            return false;
        }
        if let Some((widget, cell)) = self.target_cell() {
            return widget.toggle_in_cell(&cell, tag);
        }
        self.busy.set(true);
        let changed = if let Some((start, end)) = buffer.selection_bounds() {
            let on = !whole_selection_has(buffer, tag);
            if on {
                buffer.apply_tag_by_name(tag, &start, &end);
            } else {
                buffer.remove_tag_by_name(tag, &start, &end);
            }
            true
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
            false
        };
        self.busy.set(false);
        changed
    }

    /// Paints the selection `color`, or takes the color off when `None`;
    /// with no selection it is what typing takes next. `background` picks
    /// the highlight rather than the text's own color. Markdown has no
    /// color mark, and inline HTML would go out in the plain-text part, so
    /// there the bar hides the pickers and this says nothing.
    pub fn paint(&self, color: Option<[u8; 3]>, background: bool) -> bool {
        let buffer = &self.buffer;
        if self.format.get() == ComposeFormat::Markdown {
            return false;
        }
        if let Some((widget, cell)) = self.target_cell() {
            return widget.paint_in_cell(&cell, color, background);
        }
        self.busy.set(true);
        let changed = if let Some((start, end)) = buffer.selection_bounds() {
            match background {
                true => richbuffer::paint_highlight(buffer, &start, &end, color),
                false => richbuffer::paint_color(buffer, &start, &end, color),
            }
            true
        } else {
            let cursor = buffer.iter_at_mark(&buffer.get_insert());
            let (mut style, link) = self.next_style(&cursor);
            match background {
                true => style.highlight = color,
                false => style.color = color,
            }
            *self.typing.borrow_mut() = Some((cursor.offset(), style, link));
            false
        };
        self.busy.set(false);
        changed
    }

    /// Sets the font of the selection, or of what typing takes next, to
    /// `font`; `None` is the mail's own font. Markdown has no font mark, so
    /// there the bar hides the picker and this says nothing.
    pub fn set_font(&self, font: Option<Font>) {
        if let Some((widget, cell)) = self.target_cell() {
            widget.set_font_in_cell(&cell, font);
            return;
        }
        self.restyle(
            |style| style.font = font,
            |buffer, from, to| richbuffer::set_font(buffer, from, to, font),
        );
    }

    /// Sets the size, in points, of the selection or of what typing takes
    /// next; `None` is the mail's own size.
    pub fn set_size(&self, points: Option<u8>) {
        if let Some((widget, cell)) = self.target_cell() {
            widget.set_size_in_cell(&cell, points);
            return;
        }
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
        if let Some((widget, cell)) = self.target_cell() {
            return widget.style_here(&cell);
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

    /// Puts the writing focus back where a formatting action acted: the
    /// targeted cell when there is one, the body otherwise.
    pub fn restore_focus(&self) {
        if let Some((_, cell)) = self.target_cell() {
            cell.grab_focus();
        } else {
            self.view.grab_focus();
        }
    }

    /// The alignment of the line the cursor is on, for the alignment menu.
    pub fn align_here(&self) -> Align {
        if let Some((widget, cell)) = self.target_cell()
            && let Some(align) = widget.align_here(&cell)
        {
            return align;
        }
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
        if let Some((widget, cell)) = self.target_cell()
            && widget.align_cell(&cell, align)
        {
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
                let mut body = richbuffer::read_until(
                    buffer,
                    &self.anchors.borrow(),
                    &self.tables.borrow(),
                    upto,
                );
                let mut left = false;
                for block in &mut body.blocks {
                    block.spans.retain(|span| {
                        left |= span.image.is_some();
                        span.image.is_none()
                    });
                }
                while body.blocks.last().is_some_and(Block::is_blank) {
                    body.blocks.pop();
                }
                (body.to_markdown(), left)
            }
            ComposeFormat::Markdown => {
                let text = buffer.text(&buffer.start_iter(), &end, false).to_string();
                let (text, left) = without_cid_pictures(&text);
                (text.trim_end().to_string(), left)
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

    /// Whether the body has a selection.
    pub fn has_selection(&self) -> bool {
        self.buffer.has_selection()
    }

    /// The selection as a rich body when it holds a mounted table. The
    /// second value is false when the stretch cannot round-trip exactly:
    /// an object in it is unknown, selected text shares a table anchor's
    /// physical line, or two adjacent selected table anchors would merge
    /// into one table.
    pub fn selected_body_with_tables(&self) -> Option<(RichBody, bool)> {
        if self.format.get() != ComposeFormat::Rich {
            return None;
        }
        let buffer = &self.buffer;
        let (start, end) = buffer.selection_bounds()?;
        let tables = self.tables.borrow();
        let anchors = self.anchors.borrow();
        let mut table = false;
        let mut known = true;
        let mut positions = Vec::new();
        let mut iter = start;
        while iter < end {
            if iter.char() == '\u{fffc}' {
                match iter.child_anchor() {
                    Some(anchor)
                        if tables.iter().any(|placed| {
                            !placed.anchor.is_deleted() && placed.anchor == anchor
                        }) =>
                    {
                        table = true;
                        positions.push((iter.line(), richbuffer::quote_of(&iter), iter.offset()));
                    }
                    Some(anchor) if anchors.iter().any(|placed| placed.anchor == anchor) => {}
                    _ => known = false,
                }
            }
            iter.forward_char();
        }
        if !table {
            return None;
        }
        let mut structural = positions
            .windows(2)
            .any(|pair| pair[0].0 + 1 == pair[1].0 && pair[0].1 == pair[1].1);
        for (line, _, offset) in &positions {
            let Some(line_start) = buffer.iter_at_line(*line) else {
                continue;
            };
            let mut line_end = line_start;
            if !line_end.ends_line() {
                line_end.forward_to_line_end();
            }
            let from = if *line == start.line() && start > line_start {
                start
            } else {
                line_start
            };
            let stop = if *line == end.line() && end < line_end {
                end
            } else {
                line_end
            };
            let at = buffer.iter_at_offset(*offset);
            let mut after = at;
            after.forward_char();
            if (from < at && at <= stop) || after < stop {
                structural = true;
            }
        }
        let exact = known && !structural;
        let body = richbuffer::read_selection(buffer, &anchors, &tables, start, end);
        Some((body, exact))
    }

    /// The table and cell a writing action belongs to: the cell the
    /// window's focus is registered on, or, while the focus merely
    /// visits the bar, the one it was last on. There is one target per
    /// composer: the focus moving into another table moves it, the body
    /// taking the focus back clears it, and a target whose table was
    /// unmounted dies with it.
    fn target_cell(&self) -> Option<(Rc<TableWidget>, gtk::TextView)> {
        let window = self.view.root().and_downcast::<gtk::Window>()?;
        let focus = gtk::prelude::GtkWindowExt::focus(&window);
        if focus.as_ref() == Some(self.view.upcast_ref()) {
            self.target.replace(None);
            return None;
        }
        let tables = self.tables.borrow();
        for placed in tables.iter() {
            if let Some(cell) = placed
                .widget
                .cells()
                .iter()
                .flatten()
                .find(|cell| focus.as_ref() == Some(cell.upcast_ref()))
            {
                let found = (placed.widget.clone(), cell.clone());
                drop(tables);
                self.target.replace(Some(found.clone()));
                return Some(found);
            }
        }
        let kept = self.target.borrow().clone();
        if let Some((widget, cell)) = kept {
            let alive = tables.iter().any(|placed| {
                Rc::ptr_eq(&placed.widget, &widget)
                    && placed
                        .widget
                        .cells()
                        .iter()
                        .flatten()
                        .any(|candidate| *candidate == cell)
            });
            drop(tables);
            if alive {
                return Some((widget, cell));
            }
            self.target.replace(None);
        }
        None
    }

    /// Whether the keyboard focus is in one of the body's tables. Lists,
    /// quotes, images, tables and links are the body's own: a cell cannot
    /// hold them, and aiming them at the body from a cell would surprise.
    pub fn focus_in_table(&self) -> bool {
        self.target_cell().is_some()
    }

    /// Takes every style off the selection, or off the whole body, and
    /// makes its lines plain paragraphs.
    pub fn clear(&self) {
        if self.format.get() == ComposeFormat::Markdown {
            return;
        }
        if let Some((widget, cell)) = self.target_cell() {
            widget.clear_in_cell(&cell);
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
        if richbuffer::is_empty_line(buffer, line) {
            richbuffer::set_kind(buffer, line, BlockKind::Paragraph);
        } else {
            let mut at = buffer.iter_at_mark(&buffer.get_insert());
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
        if self.format.get() != ComposeFormat::Rich || self.buffer.has_selection() {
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
                super::table::prune(&mut self.tables.borrow_mut());
                let read = richbuffer::read_mapped(
                    &self.buffer,
                    &self.anchors.borrow(),
                    &self.tables.borrow(),
                );
                self.format_lines(&read, stray_markdown::every_conversion);
            }
            ComposeFormat::Rich => {
                let source = self.source();
                let words = self.words_above_history();
                let body = RichBody::from_markdown(&source);
                self.format.set(ComposeFormat::Rich);
                self.busy.set(true);
                self.write_mounting(&body, attachments);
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

    /// Puts `body` in at the cursor: styled, or as Markdown, and says how
    /// many tables stayed in their pipe lines.
    pub fn insert_body(&self, body: &RichBody) -> usize {
        self.insert_body_at_cursor(body, &[], BodyInsertion::Template)
            .unwrap_or(0)
    }

    /// Pastes a structured fragment, carrying the pictures its parts hold,
    /// unless part of it would have to flatten into pipe lines.
    pub fn paste_rich_fragment(&self, body: &RichBody, parts: &[OutgoingAttachment]) -> bool {
        self.insert_body_at_cursor(body, parts, BodyInsertion::StructuredPaste)
            .is_some()
    }

    /// Places one table's object character exactly at `at`, holding its own
    /// position with a left-gravity mark while the insertion step finishes.
    fn stage_table(
        &self,
        mut at: gtk::TextIter,
        data: &TableData,
        quote: u8,
    ) -> (gtk::TextMark, TableData) {
        let mark = self.buffer.create_mark(None, &at, true);
        self.buffer.insert(&mut at, "\u{fffc}");
        let from = self.buffer.iter_at_mark(&mark);
        let mut to = from;
        to.forward_char();
        richbuffer::set_quote_range(&self.buffer, &from, &to, quote);
        (mark, data.clone())
    }

    /// Replays the insertion step that carried bare object characters, so
    /// GTK's Undo history sees the same step while its Redo mounts every
    /// table and picture the characters stood for.
    fn replay_inserted_objects(
        &self,
        tables: Vec<(gtk::TextMark, TableData)>,
        pictures: Vec<(gtk::TextMark, KeptPicture)>,
    ) {
        if tables.is_empty() && pictures.is_empty() {
            return;
        }
        let mut going_tables = Vec::new();
        for (mark, data) in tables {
            if !mark.is_deleted() {
                going_tables.push((self.buffer.iter_at_mark(&mark).offset(), data));
            }
            self.buffer.delete_mark(&mark);
        }
        let mut going_pictures = Vec::new();
        for (mark, picture) in pictures {
            if !mark.is_deleted() {
                going_pictures.push((self.buffer.iter_at_mark(&mark).offset(), picture));
            }
            self.buffer.delete_mark(&mark);
        }
        if going_tables.is_empty() && going_pictures.is_empty() {
            return;
        }
        going_tables.sort_by_key(|(offset, _)| *offset);
        going_pictures.sort_by_key(|(offset, _)| *offset);
        self.placing.replace(going_pictures);
        self.placing_tables.replace(going_tables);
        self.buffer.undo();
        self.buffer.redo();
        // The barrier after the step, the same one a table inserted by
        // hand carries, so the next change does not join it.
        self.buffer.begin_user_action();
        self.buffer.end_user_action();
        self.placing.borrow_mut().clear();
        self.placing_tables.borrow_mut().clear();
    }

    fn insert_body_at_cursor(
        &self,
        body: &RichBody,
        parts: &[OutgoingAttachment],
        mode: BodyInsertion,
    ) -> Option<usize> {
        let replaces = mode != BodyInsertion::Template;
        let exact = mode == BodyInsertion::StructuredPaste;
        if self.format.get() == ComposeFormat::Markdown {
            self.busy.set(true);
            self.buffer.begin_user_action();
            if replaces {
                self.buffer.delete_selection(true, true);
            }
            self.buffer.insert_at_cursor(&body.to_markdown());
            self.buffer.end_user_action();
            self.busy.set(false);
            return Some(0);
        }
        let replacing = replaces.then(|| self.buffer.selection_bounds()).flatten();
        let available = self.available_table_cells(replacing);
        let (flattened, tables, kept_as_pipes) = split_tables(body, !exact, available);
        if exact && kept_as_pipes != 0 {
            return None;
        }
        self.busy.set(true);
        self.buffer.begin_user_action();
        if replaces {
            self.buffer.delete_selection(true, true);
        }
        // A template or paste carrying tables mounts them the way a fill
        // does, inside the insertion's own step of Undo. The same replay
        // swaps the bare characters of pasted pictures for their anchors.
        let insertion = self.buffer.iter_at_mark(&self.buffer.get_insert());
        let first_line = insertion.line();
        let start_mark = self.buffer.create_mark(None, &insertion, true);
        let last_block = flattened.blocks.len().saturating_sub(1) as i32;
        let mut picture_marks = Vec::new();
        richbuffer::insert_with_images(&self.buffer, &flattened, |at, span| {
            let Some(src) = span.image.as_ref() else {
                return;
            };
            let Some(cid) = src.strip_prefix("cid:") else {
                return;
            };
            let Some(part) = parts
                .iter()
                .find(|part| part.content_id.as_deref() == Some(cid))
            else {
                return;
            };
            let picture = richbuffer::new_picture(&span.text, &part.data);
            let mark = self.buffer.create_mark(None, at, true);
            self.buffer.insert(at, "\u{fffc}");
            picture_marks.push((
                mark,
                KeptPicture {
                    widget: picture.upcast(),
                    src: src.clone(),
                    alt: span.text.clone(),
                },
            ));
        });
        let end_mark = self.buffer.create_mark(
            None,
            &self.buffer.iter_at_mark(&self.buffer.get_insert()),
            false,
        );
        let mut table_marks = Vec::new();
        for (relative, data, quote) in &tables {
            let at = if *relative == 0 {
                self.buffer.iter_at_mark(&start_mark)
            } else if *relative == last_block {
                self.buffer.iter_at_mark(&end_mark)
            } else {
                self.buffer
                    .iter_at_line(first_line + relative)
                    .expect("prepared block was written")
            };
            table_marks.push(self.stage_table(at, data, *quote));
        }
        self.buffer.end_user_action();
        self.busy.set(false);
        self.replay_inserted_objects(table_marks, picture_marks);
        if !end_mark.is_deleted() {
            self.buffer
                .place_cursor(&self.buffer.iter_at_mark(&end_mark));
        }
        self.buffer.delete_mark(&start_mark);
        self.buffer.delete_mark(&end_mark);
        Some(kept_as_pipes)
    }

    /// Puts an empty table of `rows` by `columns` on lines of its own,
    /// with the cursor in its first cell, as one step of Undo. The first
    /// row is the heading, so a table has two rows at least.
    pub fn insert_table(&self, rows: usize, columns: usize) -> bool {
        if self.format.get() == ComposeFormat::Rich {
            let full = rows
                .checked_mul(columns)
                .is_none_or(|cells| cells > self.available_table_cells(None));
            if full || self.buffer.has_selection() {
                return false;
            }
            self.place_table(rows, columns);
            return true;
        }
        let buffer = &self.buffer;
        self.busy.set(true);
        buffer.begin_user_action();
        buffer.delete_selection(true, true);
        let at = buffer.iter_at_mark(&buffer.get_insert());
        // A table only starts on an empty line: a line holding words is
        // closed first, and the table begins below it.
        if !richbuffer::is_empty_line(buffer, at.line()) {
            let end = line_end(buffer, at.line());
            buffer.place_cursor(&end);
            buffer.insert_at_cursor("\n");
        }
        let first = buffer.iter_at_mark(&buffer.get_insert()).line();
        let skeleton = empty_table_markdown(rows, columns);
        let mut body = RichBody::from_markdown(&skeleton);
        body.blocks.push(Block::default());
        buffer.insert_at_cursor(&body.to_markdown());
        if let Some(mut cell) = buffer.iter_at_line(first) {
            cell.forward_chars(2);
            buffer.place_cursor(&cell);
        }
        buffer.end_user_action();
        self.busy.set(false);
        true
    }

    /// Mounts an editable table at the cursor: an empty 2 x 2 grid in this
    /// slice, with the dimensions popover still to come. The object
    /// character goes in as text inside one step of Undo and the grid
    /// mounts during the step's own replay, the way a picture does, so the
    /// anchor's creation never fragments the history. With a selection the
    /// first version does nothing, rather than deleting words the writer
    /// meant to keep.
    fn place_table(&self, rows: usize, columns: usize) {
        let buffer = &self.buffer;
        if buffer.has_selection() {
            return;
        }
        let data = TableData::empty(rows, columns).expect("the popover's range is a valid table");
        self.busy.set(true);
        buffer.begin_user_action();
        // A table only starts on an empty line: a line holding words is
        // closed first, inside the same step, and the table begins below.
        let at = buffer.iter_at_mark(&buffer.get_insert());
        if !richbuffer::is_empty_line(buffer, at.line()) {
            let end = line_end(buffer, at.line());
            buffer.place_cursor(&end);
            buffer.insert_at_cursor("\n");
        }
        let offset = buffer.iter_at_mark(&buffer.get_insert()).offset();
        self.placing_tables.replace(vec![(offset, data)]);
        let mut at = buffer.iter_at_offset(offset);
        // The object character on a line of its own, then a newline so a
        // paragraph always follows the table. The zero-width spacer and its
        // deletion keep the step from joining the typing around it.
        buffer.insert(&mut at, &format!("{}{SPACER}\n", pictures::HELD));
        let (mut from, mut to) = (
            buffer.iter_at_offset(offset + 1),
            buffer.iter_at_offset(offset + 2),
        );
        buffer.delete(&mut from, &mut to);
        buffer.end_user_action();
        self.busy.set(false);
        buffer.undo();
        buffer.redo();
        // Redo leaves behind the barrier that kept later changes out of
        // the step, and the next change would join it. An empty user
        // action ends the step again, which puts a new barrier after it.
        buffer.begin_user_action();
        buffer.end_user_action();
        self.placing_tables.borrow_mut().clear();
        // The body's cursor waits on the paragraph after the table, where
        // writing continues when the writer leaves the grid.
        buffer.place_cursor(&buffer.iter_at_offset(offset + 2));
        let widget = self.tables.borrow().last().map(|p| p.widget.clone());
        if let Some(widget) = widget {
            widget.focus_first_cell();
        }
    }

    /// Puts `markdown`, read as Markdown and styled, in place of the
    /// selection or at the cursor, as one step of Undo. The paste stays
    /// held until [`Editor::unpaste`] or [`Editor::let_go`].
    pub fn paste_markdown(&self, markdown: &str) -> Pasted {
        let buffer = &self.buffer;
        let styled = stray_markdown::styled(markdown);
        let has_rows = styled
            .blocks
            .iter()
            .any(|block| block.kind == BlockKind::TableRow);
        let original_start = buffer
            .selection_bounds()
            .map(|(start, _)| start)
            .unwrap_or_else(|| buffer.iter_at_mark(&buffer.get_insert()));
        let start = buffer.create_mark(None, &original_start, true);
        let pipe_tables = self
            .insert_body_at_cursor(&styled, &[], BodyInsertion::MarkdownPaste)
            .unwrap_or(0);
        let end = buffer.create_mark(None, &buffer.iter_at_mark(&buffer.get_insert()), false);
        let shown = self.between(&start, &end);
        let shown_table_body = has_rows.then(|| {
            richbuffer::read_selection(
                buffer,
                &self.anchors.borrow(),
                &self.tables.borrow(),
                buffer.iter_at_mark(&start),
                buffer.iter_at_mark(&end),
            )
        });
        Pasted {
            start,
            end,
            markdown: markdown.to_string(),
            shown,
            pipe_tables,
            shown_table_body,
        }
    }

    /// Puts the literal text of `pasted` back in place of its styled
    /// lines, as a plain paste would have left it. False, and nothing
    /// changed, when the writer has edited the pasted lines since.
    pub fn unpaste(&self, pasted: Pasted) -> bool {
        let buffer = &self.buffer;
        let same_text = self.between(&pasted.start, &pasted.end) == pasted.shown;
        let same_table = match &pasted.shown_table_body {
            Some(shown) => {
                richbuffer::read_selection(
                    buffer,
                    &self.anchors.borrow(),
                    &self.tables.borrow(),
                    buffer.iter_at_mark(&pasted.start),
                    buffer.iter_at_mark(&pasted.end),
                ) == *shown
            }
            None => true,
        };
        let same = same_text && same_table;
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
        self.format.get() == ComposeFormat::Rich
            && stray_markdown::left_in(&self.written_lines().body)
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

    /// Rewrites the runs of `read`'s body that `convert` finds, as one
    /// step of Undo. False when it found none. The conversion counts
    /// blocks, the buffer counts lines, and a mounted table reads as one
    /// block per row on a single line: the rewrite goes by the line each
    /// block sits on, never by its number in the body.
    fn format_lines(
        &self,
        read: &richbuffer::MappedBody,
        convert: fn(&RichBody) -> Vec<stray_markdown::Conversion>,
    ) -> bool {
        self.pipe_tables.set(0);
        let lines = &read.body;
        // A picture goes through as a placeholder, which no Markdown reads
        // as anything, and stays in its anchor where the placeholder lands.
        let mut held_lines = lines.clone();
        pictures::hold(&mut held_lines);
        let mut found = convert(&held_lines);
        let buffer = &self.buffer;
        // Rewriting whole lines must never carry away a mounted grid that
        // shares one of them, whether the conversion's blocks happen to
        // name table rows or only the text beside the object.
        let mut mounted_lines = vec![false; buffer.line_count().max(0) as usize];
        for placed in self.tables.borrow().iter() {
            if placed.anchor.is_deleted() {
                continue;
            }
            let line = buffer.iter_at_child_anchor(&placed.anchor).line();
            if let Some(held) = mounted_lines.get_mut(line as usize) {
                *held = true;
            }
        }
        found.retain(|conversion| {
            if conversion.lines.start >= conversion.lines.end
                || conversion.lines.end > read.lines.len()
            {
                return false;
            }
            let first = read.lines[conversion.lines.start];
            let last = read.lines[conversion.lines.end - 1];
            !lines.blocks[conversion.lines.clone()]
                .iter()
                .any(|block| block.kind == BlockKind::TableRow)
                && !(first..=last).any(|line| {
                    usize::try_from(line)
                        .ok()
                        .and_then(|line| mounted_lines.get(line))
                        .copied()
                        .unwrap_or(false)
                })
        });
        // A line the mapped read cannot resolve is not a license to rewrite
        // the end of the buffer.
        found.retain(|conversion| {
            conversion.lines.start < read.lines.len()
                && buffer
                    .iter_at_line(read.lines[conversion.lines.start])
                    .is_some()
        });
        if found.is_empty() {
            return false;
        }
        for conversion in &mut found {
            let mut part = RichBody {
                blocks: lines.blocks[conversion.lines.clone()].to_vec(),
            };
            let held = pictures::hold(&mut part);
            pictures::restore(&mut conversion.body, &held);
        }
        // A cursor inside a run that is rewritten ends up after the new
        // lines, where the writer was typing.
        let cursor = buffer.create_mark(None, &buffer.iter_at_mark(&buffer.get_insert()), false);
        let mut available = self.available_table_cells(None);
        let mut pipe_tables = 0;
        let mut staged_tables = Vec::new();
        self.busy.set(true);
        buffer.begin_user_action();
        // From the bottom up, so the line numbers above stay true.
        for conversion in found.iter().rev() {
            let (first, last) = (
                read.lines[conversion.lines.start],
                read.lines[conversion.lines.end - 1],
            );
            let Some(from) = buffer.iter_at_line(first) else {
                continue;
            };
            let to = line_end(buffer, last);
            let (flattened, mounts, count) = split_tables(&conversion.body, false, available);
            let used: usize = mounts
                .iter()
                .map(|(_, data, _)| {
                    let width = data.rows.first().map_or(0, |line| line.cells.len());
                    data.rows.len() * width
                })
                .sum();
            available = available.saturating_sub(used);
            pipe_tables += count;
            richbuffer::rewrite(buffer, &from, &to, &flattened);
            for (relative, data, quote) in mounts {
                let at = buffer
                    .iter_at_line(first + relative)
                    .expect("rewritten block was written");
                staged_tables.push(self.stage_table(at, &data, quote));
            }
        }
        buffer.end_user_action();
        self.busy.set(false);
        self.replay_inserted_objects(staged_tables, Vec::new());
        self.pipe_tables.set(pipe_tables);
        buffer.place_cursor(&buffer.iter_at_mark(&cursor));
        buffer.delete_mark(&cursor);
        true
    }

    /// The lines that may hold the writer's words: those above the history
    /// they unfolded, down to the first quoted line. Reading on through a
    /// long quote would cost a pause for lines that are never formatted.
    fn written_lines(&self) -> richbuffer::MappedBody {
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
        richbuffer::read_until_mapped(buffer, &self.anchors.borrow(), &self.tables.borrow(), end)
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
            ComposeFormat::Rich => richbuffer::read_until(
                &self.buffer,
                &self.anchors.borrow(),
                &self.tables.borrow(),
                at.line() + 1,
            )
            .to_markdown(),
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
    ///
    /// GTK's undo history records no anchor going into the buffer, so an
    /// anchor put in plainly would outlast every Undo. The picture goes in
    /// first as the bare character that stands for one, which the history
    /// does record. One Undo and one Redo then replay that step, and the
    /// Redo, like any Redo, swaps the character for the picture's anchor
    /// in [`Editor::swap_pictures`]. The history is back where it was, ending
    /// with the picture's own step, and nothing is left to redo.
    fn place_picture(&self, cid: &str, alt: &str, data: &[u8]) {
        let buffer = &self.buffer;
        let at = buffer.iter_at_mark(&buffer.get_insert());
        let offset = at.offset();
        let picture = richbuffer::new_picture(alt, data);
        self.placing.replace(vec![(
            offset,
            KeptPicture {
                widget: picture.upcast(),
                src: format!("cid:{cid}"),
                alt: alt.to_string(),
            },
        )]);
        self.busy.set(true);
        // GTK joins a step of one change onto the step before it, as it
        // joins typed letters into a word, and Undo would then take the
        // last word typed out with the picture. Two changes that cannot
        // join stay a step of their own: the picture's character with a
        // zero-width space after it, and the space going again.
        buffer.begin_user_action();
        let mut at = at;
        buffer.insert(&mut at, &format!("{}{SPACER}", pictures::HELD));
        let (mut from, mut to) = (
            buffer.iter_at_offset(offset + 1),
            buffer.iter_at_offset(offset + 2),
        );
        buffer.delete(&mut from, &mut to);
        buffer.end_user_action();
        self.busy.set(false);
        buffer.undo();
        buffer.redo();
        // Redo leaves behind the barrier that kept later changes out of
        // the step, and the next change would join it. An empty user
        // action ends the step again, which puts a new barrier after it.
        buffer.begin_user_action();
        buffer.end_user_action();
        self.placing.borrow_mut().clear();
        buffer.place_cursor(&buffer.iter_at_offset(offset + 1));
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
        super::table::prune(&mut self.tables.borrow_mut());
        richbuffer::read(&self.buffer, &self.anchors.borrow(), &self.tables.borrow())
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
        // An insertion of the writer's own, outside any replay, drops the
        // steps GTK was keeping for Redo; their stretches go too.
        if !self.replaying.get() && !ranges.is_empty() {
            self.removals.borrow_mut().fresh_edit();
        }
        if self.busy.get() {
            return;
        }
        super::table::prune(&mut self.tables.borrow_mut());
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
            self.removals.borrow_mut().fresh_edit();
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

    /// Keeps list numbers in order once the edit's own signal is over.
    fn renumber_lists(&self) {
        let Some((first, last)) = self.renumber.take() else {
            return;
        };
        self.busy.set(true);
        let _looked = richbuffer::renumber(&self.buffer, first, last);
        #[cfg(test)]
        self.looked_at.set(self.looked_at.get() + _looked);
        self.busy.set(false);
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

/// The character that keeps a picture's step of Undo apart from the one
/// before it, in [`Editor::place_picture`]. Nobody sees it: it is gone
/// again in the same step.
const SPACER: char = '\u{200b}';

/// Where `line` ends, before its line break.
/// The pipe form of an empty table: a heading row, the separator that
/// makes it one, and the body rows, each cell two spaces wide the way
/// the fixed skeleton before it was.
fn empty_table_markdown(rows: usize, columns: usize) -> String {
    let empty = format!("|{}", "  |".repeat(columns));
    let separator = format!("|{}", " --- |".repeat(columns));
    let mut lines = vec![empty.clone(), separator];
    lines.extend((1..rows).map(|_| empty.clone()));
    lines.join("\n")
}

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
/// How many cells an imported table can hold and still mount: the most
/// the insert popover can ask for, so a table the writer made themselves
/// always comes back as one. Bigger ones keep their pipe lines, where
/// nothing of them is lost.
const IMPORT_CELL_BUDGET: usize = 160;

/// Splits the tables out of an imported body: each run of rows of one
/// depth, small enough to mount, becomes a single empty line of the same
/// depth plus the data to mount on it after the write, in the order the
/// lines land. Rows too big, or too broken to read as a table, stay in
/// their pipe lines.
fn split_tables(
    body: &RichBody,
    trailing_line: bool,
    mut available: usize,
) -> (RichBody, Vec<(i32, TableData, u8)>, usize) {
    let mut kept_as_pipes = 0;
    let mut blocks: Vec<Block> = Vec::new();
    let mut tables = Vec::new();
    let mut index = 0;
    while index < body.blocks.len() {
        let block = &body.blocks[index];
        if block.kind != BlockKind::TableRow {
            blocks.push(block.clone());
            index += 1;
            continue;
        }
        let quote = block.quote;
        let mut end = index;
        while end < body.blocks.len()
            && body.blocks[end].kind == BlockKind::TableRow
            && body.blocks[end].quote == quote
        {
            end += 1;
        }
        let run = &body.blocks[index..end];
        let mounted = TableData::from_rows_bounded(run, available)
            .ok()
            .filter(|data| {
                // A cell editor is text: a picture in a cell would be lost in
                // the mount, so that table keeps its pipe lines, where the
                // pictures live as the body's own anchors.
                let pictures = data
                    .rows
                    .iter()
                    .flat_map(|line| line.cells.iter())
                    .flatten()
                    .any(|span| span.image.is_some());
                !pictures
            });
        match mounted {
            Some(data) => {
                let width = data.rows.first().map_or(0, |line| line.cells.len());
                available = available.saturating_sub(data.rows.len() * width);
                // The depth travels with the mount: the empty line the
                // anchor lands on cannot carry a tag, which needs ink.
                tables.push((blocks.len() as i32, data, quote));
                blocks.push(Block::default().quoted(quote));
                // A table closing the body leaves the writer nowhere to
                // write below it. The empty line after it is the same one
                // a table inserted by hand carries.
                if trailing_line && end == body.blocks.len() {
                    blocks.push(Block::default());
                }
            }
            None => {
                blocks.extend(run.iter().cloned());
                kept_as_pipes += 1;
            }
        }
        index = end;
    }
    (RichBody { blocks }, tables, kept_as_pipes)
}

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
    use mailrs_client::richtext::{Span, TableLine};

    fn table_cells_sit_in_overlay_wrappers() {
        let data = TableData::empty(2, 2).expect("valid dimensions");
        let widget = TableWidget::new(&data);
        for (row, line) in widget.cells().iter().enumerate() {
            for (col, cell) in line.iter().enumerate() {
                assert!(
                    cell.parent()
                        .is_some_and(|parent| parent.is::<gtk::Overlay>()),
                    "cell {row},{col} has no uniform overlay wrapper"
                );
            }
        }
    }

    fn text_table(rows: usize, columns: usize) -> TableData {
        let mut data = TableData::empty(rows, columns).expect("valid dimensions");
        for (row, line) in data.rows.iter_mut().enumerate() {
            for (col, cell) in line.cells.iter_mut().enumerate() {
                *cell = vec![Span::plain(format!("r{row}c{col}"))];
            }
        }
        data
    }

    fn inserting_a_row_keeps_cells_and_makes_a_new_top_row_the_header() {
        let data = text_table(3, 2);
        let widget = Rc::new(TableWidget::new(&data));
        let old_header = widget.cells()[0][0].clone();
        let old_first_body = widget.cells()[1][0].clone();
        let change_count = Rc::new(Cell::new(0));
        let count = Rc::clone(&change_count);
        widget.connect_changed(move || count.set(count.get() + 1));

        assert!(widget.insert_row_at(0, 0));
        assert_eq!(widget.row_count(), 4);
        assert_eq!(widget.cells()[1][0], old_header);
        assert_eq!(widget.cells()[2][0], old_first_body);
        assert!(widget.data().rows[0].header);
        assert!(!widget.data().rows[1].header);
        assert!(
            widget.data().rows[0]
                .cells
                .iter()
                .all(|cell| cell.is_empty())
        );
        assert_eq!(change_count.get(), 1);
    }

    fn wired_table(data: &TableData) -> (gtk::TextView, Rc<TableWidget>) {
        let body = gtk::TextView::new();
        let widget = Rc::new(TableWidget::new(data));
        widget.wire_keys(&body);
        (body, widget)
    }

    fn key_controller(widget: &impl IsA<gtk::Widget>) -> gtk::EventControllerKey {
        let controllers = widget.as_ref().observe_controllers();
        (0..controllers.n_items())
            .filter_map(|index| controllers.item(index))
            .find_map(|object| object.downcast::<gtk::EventControllerKey>().ok())
            .expect("the widget carries its key controller")
    }

    fn press_keys(
        controller: &gtk::EventControllerKey,
        key: gdk::Key,
        modifiers: gdk::ModifierType,
    ) -> bool {
        controller.emit_by_name::<bool>("key-pressed", &[&key, &0u32, &modifiers])
    }

    fn cell_text(cell: &gtk::TextView) -> String {
        let buffer = cell.buffer();
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .to_string()
    }

    fn type_in_cell(cell: &gtk::TextView, text: &str) {
        let buffer = cell.buffer();
        buffer.begin_user_action();
        buffer.insert_at_cursor(text);
        buffer.end_user_action();
    }

    fn change_counter(widget: &TableWidget) -> Rc<Cell<usize>> {
        let count = Rc::new(Cell::new(0usize));
        let counted = Rc::clone(&count);
        widget.connect_changed(move || counted.set(counted.get() + 1));
        count
    }

    fn assert_header_class_only_on_first_row(widget: &TableWidget) {
        for (row, line) in widget.cells().iter().enumerate() {
            for cell in line {
                assert_eq!(
                    cell.has_css_class("penguin-table-header"),
                    row == 0,
                    "row {row} carries the wrong header class"
                );
            }
        }
    }

    fn styled_row_table() -> TableData {
        let mut data = TableData::empty(3, 2).expect("valid dimensions");
        data.rows[1].cells[0] = vec![Span {
            text: "styled".into(),
            style: Style {
                bold: true,
                color: Some([0x12, 0x34, 0x56]),
                ..Style::default()
            },
            link: Some("https://example.com/".into()),
            image: None,
        }];
        data.rows[1].alignments[0] = Align::Center;
        data
    }

    fn row_deletion_undo_and_redo_restore_the_exact_row() {
        let data = styled_row_table();
        let widget = Rc::new(TableWidget::new(&data));
        let before = widget.data().rows[1].clone();
        let change_count = change_counter(&widget);
        let removed = widget.cells()[1][0].clone();
        let weak_removed = removed.downgrade();
        drop(removed);

        assert!(widget.remove_row_at(1, 0));
        assert_eq!(widget.row_count(), 2);
        assert_eq!(change_count.get(), 1, "one notice for the deletion");
        assert!(
            weak_removed.upgrade().is_none(),
            "the removed cell is released"
        );

        assert!(widget.undo_structure());
        assert_eq!(change_count.get(), 2, "one notice for the undo");
        assert_eq!(widget.data().rows[1], before, "the exact row returns");
        let restored = widget.cells()[1][0].clone();
        assert!(
            !restored.buffer().can_undo(),
            "restored content is not local user undo"
        );

        assert!(widget.redo_structure());
        assert_eq!(widget.row_count(), 2);
        assert_eq!(change_count.get(), 3, "one notice for the redo");
        assert!(widget.undo_structure());
        assert_eq!(widget.data().rows[1], before, "the row returns again");
        assert_eq!(change_count.get(), 4, "one notice for the second undo");
    }

    fn inserting_a_column_keeps_cell_identity_and_reads_back() {
        let data = text_table(2, 2);
        let widget = Rc::new(TableWidget::new(&data));
        let old_header = widget.cells()[0][1].clone();
        let old_body = widget.cells()[1][1].clone();
        let change_count = change_counter(&widget);

        assert!(widget.insert_column_at(1, 0));
        assert_eq!((widget.row_count(), widget.column_count()), (2, 3));
        assert_eq!(widget.cells()[0][2], old_header);
        assert_eq!(widget.cells()[1][2], old_body);
        assert!(widget.cells()[0][1].has_css_class("penguin-table-header"));
        assert!(!widget.cells()[1][1].has_css_class("penguin-table-header"));
        assert!(
            widget
                .cells()
                .iter()
                .all(|line| cell_text(&line[1]).is_empty())
        );
        assert_eq!(change_count.get(), 1, "one notice for the insertion");

        let data = widget.data();
        assert_eq!(data.rows.len(), 2);
        assert!(data.rows.iter().all(|line| line.cells.len() == 3));
        assert_eq!(data.rows[0].cells[0], vec![Span::plain("r0c0")]);
        assert!(data.rows[0].cells[1].is_empty());
        assert_eq!(data.rows[0].cells[2], vec![Span::plain("r0c1")]);
        assert_eq!(data.rows[1].cells[0], vec![Span::plain("r1c0")]);
        assert!(data.rows[1].cells[1].is_empty());
        assert_eq!(data.rows[1].cells[2], vec![Span::plain("r1c1")]);
    }

    fn styled_column_table() -> TableData {
        let mut data = TableData::empty(2, 2).expect("valid dimensions");
        data.rows[0].cells[1] = vec![Span {
            text: "styled head".into(),
            style: Style {
                bold: true,
                color: Some([0x12, 0x34, 0x56]),
                ..Style::default()
            },
            link: Some("https://example.com/".into()),
            image: None,
        }];
        data.rows[1].cells[1] = vec![Span {
            text: "styled body".into(),
            style: Style {
                bold: true,
                color: Some([0x65, 0x43, 0x21]),
                ..Style::default()
            },
            link: Some("https://example.com/body".into()),
            image: None,
        }];
        data.rows[0].alignments[1] = Align::Center;
        data.rows[1].alignments[1] = Align::Right;
        data
    }

    fn column_deletion_undo_and_redo_restore_exact_cells_and_alignment() {
        let data = styled_column_table();
        let widget = Rc::new(TableWidget::new(&data));
        let before: Vec<(Vec<Span>, Align)> = (0..data.rows.len())
            .map(|row| {
                (
                    widget.data().rows[row].cells[1].clone(),
                    widget.data().rows[row].alignments[1],
                )
            })
            .collect();
        let change_count = change_counter(&widget);
        let weak_removed = widget.cells()[1][1].downgrade();
        assert!(widget.sizing().automatic_columns());

        assert!(widget.remove_column_at(1, 0));
        assert_eq!((widget.row_count(), widget.column_count()), (2, 1));
        assert_eq!(change_count.get(), 1, "one notice for the deletion");
        assert!(
            weak_removed.upgrade().is_none(),
            "the removed cell is released"
        );
        assert!(widget.sizing().automatic_columns());

        assert!(widget.undo_structure());
        assert_eq!(change_count.get(), 2, "one notice for the undo");
        assert_eq!((widget.row_count(), widget.column_count()), (2, 2));
        let data = widget.data();
        for (row, (spans, align)) in before.iter().enumerate() {
            assert_eq!(&data.rows[row].cells[1], spans, "row {row} content");
            assert_eq!(data.rows[row].alignments[1], *align, "row {row} alignment");
        }
        assert!(
            weak_removed.upgrade().is_none(),
            "structural history keeps no widget alive"
        );
        let restored = widget.cells()[1][1].clone();
        assert!(
            !restored.buffer().can_undo(),
            "restored content is not local user undo"
        );
        assert!(widget.sizing().automatic_columns());

        assert!(widget.redo_structure());
        assert_eq!((widget.row_count(), widget.column_count()), (2, 1));
        assert_eq!(change_count.get(), 3, "one notice for the redo");
        assert!(widget.sizing().automatic_columns());
    }

    fn mixed_row_and_column_structure_edits_undo_in_reverse_order() {
        let data = text_table(2, 2);
        let widget = Rc::new(TableWidget::new(&data));
        let initial = widget.data();

        assert!(widget.insert_row_at(1, 0));
        assert!(widget.insert_column_at(1, 0));
        assert!(widget.remove_row_at(2, 0));
        assert!(widget.remove_column_at(2, 0));
        for expected in [(2, 3), (3, 3), (3, 2), (2, 2)] {
            assert!(widget.undo_structure());
            assert_eq!((widget.row_count(), widget.column_count()), expected);
        }
        assert_eq!(widget.data(), initial);
    }

    fn assert_column_redo_cleared_by(edit: impl FnOnce(&TableWidget, &gtk::TextView)) {
        let data = TableData::empty(2, 2).expect("valid dimensions");
        let widget = Rc::new(TableWidget::new(&data));
        assert!(widget.insert_column_at(1, 0));
        assert!(widget.undo_structure());
        assert_eq!((widget.row_count(), widget.column_count()), (2, 2));

        let cell = widget.cells()[0][0].clone();
        edit(&widget, &cell);
        assert!(!widget.redo_structure(), "the direct edit clears redo");
        assert_eq!(
            (widget.row_count(), widget.column_count()),
            (2, 2),
            "the dimensions do not change"
        );
    }

    fn style_and_alignment_edits_clear_structural_redo() {
        assert_column_redo_cleared_by(|table, cell| {
            table.toggle_in_cell(cell, "bold");
        });
        assert_column_redo_cleared_by(|table, cell| {
            table.paint_in_cell(cell, Some([0x12, 0x34, 0x56]), false);
        });
        assert_column_redo_cleared_by(|table, cell| {
            table.clear_in_cell(cell);
        });
        assert_column_redo_cleared_by(|table, cell| {
            table.align_cell(cell, Align::Center);
        });
    }

    fn column_growth_respects_the_shared_cell_budget() {
        let (_view, editor) = opened("");
        assert!(editor.insert_table(19, 7));
        assert!(editor.insert_table(2, 2));
        let first = editor.tables.borrow()[0].widget.clone();
        // 19x7 + 2x2 are 137 cells, 23 free. The row costs 7 and leaves 16;
        // the column then costs 20, so the budget rejects it.
        assert!(first.insert_row_at(1, 0));
        assert!(!first.insert_column_at(1, 0));
        assert_eq!((first.row_count(), first.column_count()), (20, 7));
    }

    fn structural_undo_is_exempt_from_the_shared_cell_budget() {
        let (_view, editor) = opened("");
        assert!(editor.insert_table(20, 8));
        let first = editor.tables.borrow()[0].widget.clone();
        assert!(first.remove_row_at(19, 0));
        // The deletion leaves 8 free cells; filling them with another table
        // exhausts the shared budget. Undoing the deleted row must restore it
        // anyway: it is not new growth by the writer.
        assert!(editor.insert_table(2, 4));
        assert!(first.undo_structure());
        assert_eq!((first.row_count(), first.column_count()), (20, 8));
    }

    fn deleting_the_header_promotes_and_undo_restores_exactly_one_header() {
        let data = text_table(3, 2);
        let widget = Rc::new(TableWidget::new(&data));

        assert!(widget.remove_row_at(0, 0));
        assert_eq!(widget.row_count(), 2);
        assert!(widget.data().rows[0].header);
        assert!(!widget.data().rows[1].header);
        assert_eq!(cell_text(&widget.cells()[0][0]), "r1c0");
        assert_header_class_only_on_first_row(&widget);

        assert!(widget.undo_structure());
        assert_eq!(widget.row_count(), 3);
        assert!(widget.data().rows[0].header);
        assert!(!widget.data().rows[1].header);
        assert_eq!(cell_text(&widget.cells()[0][0]), "r0c0");
        assert_eq!(cell_text(&widget.cells()[1][0]), "r1c0");
        assert_header_class_only_on_first_row(&widget);

        assert!(widget.redo_structure());
        assert_eq!(widget.row_count(), 2);
        assert!(widget.data().rows[0].header);
        assert!(!widget.data().rows[1].header);
        assert_eq!(cell_text(&widget.cells()[0][0]), "r1c0");
        assert_header_class_only_on_first_row(&widget);
    }

    fn structural_undo_restores_an_imported_table_over_the_creation_limit() {
        let data = TableData {
            rows: (0..21)
                .map(|row| TableLine {
                    header: row == 0,
                    cells: vec![vec![Span::plain(format!("imported{row}"))]],
                    alignments: vec![Align::Left],
                })
                .collect(),
        };
        let widget = Rc::new(TableWidget::new(&data));

        assert!(!widget.insert_row_at(21, 0));
        assert!(widget.remove_row_at(20, 0));
        assert_eq!(widget.row_count(), 20);
        assert!(widget.undo_structure());
        assert_eq!(widget.row_count(), 21);
        assert_eq!(cell_text(&widget.cells()[20][0]), "imported20");
    }

    /// One attribute of every item in a menu model, following the section
    /// and submenu links down, so a nested menu reads as one flat list.
    fn menu_attribute_strings(menu: &gio::MenuModel, attribute: &str) -> Vec<String> {
        let mut out = Vec::new();
        for index in 0..menu.n_items() {
            if let Some(text) = menu
                .item_attribute_value(index, attribute, None)
                .and_then(|value| value.get::<String>())
            {
                out.push(text);
            }
            for link in [gio::MENU_LINK_SECTION, gio::MENU_LINK_SUBMENU] {
                if let Some(inner) = menu.item_link(index, link) {
                    out.extend(menu_attribute_strings(&inner, attribute));
                }
            }
        }
        out
    }

    fn menu_labels(menu: &gio::MenuModel) -> Vec<String> {
        menu_attribute_strings(menu, gio::MENU_ATTRIBUTE_LABEL)
    }

    fn menu_actions(menu: &gio::MenuModel) -> Vec<String> {
        menu_attribute_strings(menu, gio::MENU_ATTRIBUTE_ACTION)
    }

    fn table_cell_menu_lists_the_six_structure_actions() {
        let (_view, editor) = opened("");
        assert!(editor.insert_table(2, 2));
        let cell = editor.tables.borrow()[0].widget.cells()[0][0].clone();
        let menu = cell.extra_menu().expect("the cell carries an extra menu");
        assert_eq!(
            menu_labels(&menu),
            [
                "Insert Row Above",
                "Insert Row Below",
                "Insert Column Before",
                "Insert Column After",
                "Delete Row",
                "Delete Column",
            ]
        );
        assert_eq!(
            menu_actions(&menu),
            [
                "table.insert-row-above",
                "table.insert-row-below",
                "table.insert-column-before",
                "table.insert-column-after",
                "table.delete-row",
                "table.delete-column",
            ]
        );
    }

    fn assert_actions(widget: &TableWidget, enabled: &[&str], disabled: &[&str]) {
        for action in enabled {
            assert!(
                widget.structure_action_enabled_for_test(action),
                "{action} is enabled"
            );
        }
        for action in disabled {
            assert!(
                !widget.structure_action_enabled_for_test(action),
                "{action} is disabled"
            );
        }
    }

    fn table_menu_actions_disable_at_the_structure_bounds() {
        let inserts = [
            "insert-row-above",
            "insert-row-below",
            "insert-column-before",
            "insert-column-after",
        ];
        let (_view, editor) = opened("");
        assert!(editor.insert_table(2, 1));
        let small = editor.tables.borrow()[0].widget.clone();
        assert_actions(&small, &inserts, &["delete-row", "delete-column"]);

        let (_view, editor) = opened("");
        assert!(editor.insert_table(20, 1));
        let tall = editor.tables.borrow()[0].widget.clone();
        assert_actions(
            &tall,
            &["insert-column-before", "insert-column-after", "delete-row"],
            &["insert-row-above", "insert-row-below", "delete-column"],
        );

        let (_view, editor) = opened("");
        assert!(editor.insert_table(2, 8));
        let wide = editor.tables.borrow()[0].widget.clone();
        assert_actions(
            &wide,
            &["insert-row-above", "insert-row-below", "delete-column"],
            &["insert-column-before", "insert-column-after", "delete-row"],
        );
    }

    fn table_menu_actions_follow_the_shared_cell_budget() {
        let (_view, editor) = opened("");
        assert!(editor.insert_table(19, 7));
        assert!(editor.insert_table(2, 2));
        let first = editor.tables.borrow()[0].widget.clone();
        // 19x7 + 2x2 are 137 cells, 23 free. The row costs 7 and leaves 16;
        // a column then costs one cell a row, 20, which the budget refuses.
        assert!(first.insert_row_at(1, 0));
        assert_eq!((first.row_count(), first.column_count()), (20, 7));
        assert_actions(
            &first,
            &["delete-row", "delete-column"],
            &[
                "insert-row-above",
                "insert-row-below",
                "insert-column-before",
                "insert-column-after",
            ],
        );
    }

    /// The cell text of a table with `rows` lines and `columns` cells
    /// across, filled so every position reads its own coordinates.
    fn fill_positions(widget: &TableWidget) {
        for (row, line) in widget.cells().iter().enumerate() {
            for (col, cell) in line.iter().enumerate() {
                cell.buffer().set_text(&format!("r{row}c{col}"));
            }
        }
    }

    fn menu_keys_offer_the_menu_without_navigating() {
        let data = text_table(2, 2);
        let (_body, widget) = wired_table(&data);
        let cell = widget.cells()[1][1].clone();
        let keys = key_controller(&cell);
        let x11 = gdk::Display::default().is_some_and(|display| display.backend().is_x11());
        assert!(
            !widget.menu_target_is_for_test(&cell),
            "nothing is aimed before the key"
        );

        assert_eq!(
            press_keys(&keys, gdk::Key::Menu, gdk::ModifierType::empty()),
            x11,
            "the Menu key proceeds to GTK's own binding only outside X11"
        );
        assert!(widget.menu_target_is_for_test(&cell));
        assert_eq!((widget.row_count(), widget.column_count()), (2, 2));

        assert_eq!(
            press_keys(&keys, gdk::Key::F10, gdk::ModifierType::SHIFT_MASK),
            x11,
            "Shift+F10 proceeds to GTK's own binding only outside X11"
        );
        assert!(widget.menu_target_is_for_test(&cell));
        assert_eq!((widget.row_count(), widget.column_count()), (2, 2));
    }

    /// Caps Lock and Num Lock are not accelerators: like GTK's own
    /// keybindings, the menu keys answer through them rather than falling
    /// to the native binding, which on X11 would open the broken popover.
    fn menu_keys_answer_through_lock_modifiers() {
        let data = text_table(2, 2);
        let (_body, widget) = wired_table(&data);
        let cell = widget.cells()[1][1].clone();
        let keys = key_controller(&cell);
        let x11 = gdk::Display::default().is_some_and(|display| display.backend().is_x11());
        let caps = gdk::ModifierType::LOCK_MASK;

        assert_eq!(
            press_keys(&keys, gdk::Key::Menu, caps),
            x11,
            "Caps Lock does not steal the Menu key"
        );
        assert!(
            widget.menu_target_is_for_test(&cell),
            "the Menu key aims despite the lock modifier"
        );

        widget.offer_structure_menu(&widget.cells()[0][0].clone());
        assert!(!widget.menu_target_is_for_test(&cell));
        assert_eq!(
            press_keys(&keys, gdk::Key::F10, gdk::ModifierType::SHIFT_MASK | caps),
            x11,
            "Caps Lock does not steal Shift+F10"
        );
        assert!(
            widget.menu_target_is_for_test(&cell),
            "Shift+F10 aims despite the lock modifier"
        );
        assert_eq!((widget.row_count(), widget.column_count()), (2, 2));
    }

    /// Caps Lock turns the letter of a Control combination uppercase, and
    /// the cell's own answers, text undo before structural, redo, the
    /// cut/copy no-op guard, must not fall through because of it: a key
    /// the cell misses climbs into the body, where it would undo the
    /// table's insertion or cut the body's text.
    fn caps_lock_does_not_bypass_the_cell_editing_keys() {
        let data = TableData::empty(2, 2).expect("valid dimensions");
        let (_body, widget) = wired_table(&data);
        let cell = widget.cells()[1][0].clone();
        type_in_cell(&cell, "typed");
        let keys = key_controller(&cell);
        let caps_ctrl = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::LOCK_MASK;

        assert!(press_keys(&keys, gdk::Key::Z, caps_ctrl));
        assert_eq!(cell_text(&cell), "", "Caps Lock ctrl+z undoes text");
        assert!(press_keys(&keys, gdk::Key::Y, caps_ctrl));
        assert_eq!(cell_text(&cell), "typed", "Caps Lock ctrl+y redoes text");

        let buffer = cell.buffer();
        buffer.place_cursor(&buffer.end_iter());
        assert!(
            !buffer.has_selection(),
            "nothing is selected for the cut/copy guard"
        );
        assert!(
            press_keys(&keys, gdk::Key::X, caps_ctrl),
            "Caps Lock ctrl+x with no selection is spent in the cell"
        );
        assert!(
            press_keys(&keys, gdk::Key::C, caps_ctrl),
            "Caps Lock ctrl+c with no selection is spent in the cell"
        );
    }

    /// GTK's shortcut layer spends a key whose binding trigger matches
    /// even when the action it names is disabled: the activation no-ops
    /// inside, but the key never climbs to the body's own binding. The
    /// cell's X11 interception mirrors that: Ctrl+. and Ctrl+; are spent
    /// whether or not the cell may take emoji. Whether the chooser truly
    /// opens or stays away is the mounted checks' business: this table
    /// sits in no window, so presentation never gets far enough to see
    /// here, and only the spending is pinned down.
    fn the_emoji_keys_are_spent_whether_or_not_they_answer() {
        let data = text_table(2, 2);
        let (_body, widget) = wired_table(&data);
        let cell = widget.cells()[1][1].clone();
        let keys = key_controller(&cell);
        let x11 = gdk::Display::default().is_some_and(|display| display.backend().is_x11());

        assert_eq!(
            press_keys(&keys, gdk::Key::period, gdk::ModifierType::CONTROL_MASK),
            x11,
            "Ctrl+. is spent on the cell's own answer only on X11"
        );

        cell.set_editable(false);
        assert_eq!(
            press_keys(&keys, gdk::Key::period, gdk::ModifierType::CONTROL_MASK),
            x11,
            "Ctrl+. in a non-editable cell answers nothing but is spent, \
             the way GTK's shortcut layer swallows a matched binding whose \
             action is disabled"
        );
        assert_eq!(
            press_keys(&keys, gdk::Key::semicolon, gdk::ModifierType::CONTROL_MASK),
            x11,
            "Ctrl+; answers the same in a non-editable cell"
        );

        cell.set_editable(true);
        cell.set_input_hints(gtk::InputHints::NO_EMOJI);
        assert_eq!(
            press_keys(&keys, gdk::Key::period, gdk::ModifierType::CONTROL_MASK),
            x11,
            "Ctrl+. with the no-emoji hint answers nothing but is spent"
        );
    }

    fn a_menu_action_whose_cell_is_gone_changes_nothing() {
        let data = text_table(3, 2);
        let (_body, widget) = wired_table(&data);
        // No window and no idle turns, so no focus enter replaces the
        // target the offer just aimed.
        let cell = widget.cells()[1][0].clone();
        widget.offer_structure_menu(&cell);
        assert!(widget.menu_target_is_for_test(&cell));
        assert!(widget.remove_row_at(1, 0));
        let remaining = widget.data();
        // The strong copy the test keeps is not the point: the cell is
        // alive, but it is no longer a position of the table.
        let other = widget.cells()[0][0].clone();
        other
            .activate_action("table.insert-row-below", None)
            .expect("the action is enabled and fires");
        assert_eq!(
            widget.data(),
            remaining,
            "the stale target's activation edits nothing"
        );
        assert_eq!((widget.row_count(), widget.column_count()), (2, 2));
    }

    fn ctrl_z_in_a_cell_uses_text_history_before_row_structure() {
        let data = TableData::empty(2, 2).expect("valid dimensions");
        let (_body, widget) = wired_table(&data);
        assert!(widget.insert_row_at(1, 0));
        let cell = widget.cells()[1][0].clone();
        type_in_cell(&cell, "typed");
        let keys = key_controller(&cell);

        assert!(press_keys(
            &keys,
            gdk::Key::z,
            gdk::ModifierType::CONTROL_MASK
        ));
        assert_eq!(cell_text(&cell), "", "the first undo removes only text");
        assert_eq!(widget.row_count(), 3, "the inserted row remains");
        assert!(press_keys(
            &keys,
            gdk::Key::z,
            gdk::ModifierType::CONTROL_MASK
        ));
        assert_eq!(widget.row_count(), 2, "the second undo removes the row");
    }

    fn redoing_an_inserted_row_restores_the_text_it_had_when_structure_was_undone() {
        let data = TableData::empty(2, 2).expect("valid dimensions");
        let (_body, widget) = wired_table(&data);
        assert!(widget.insert_row_at(1, 0));
        let cell = widget.cells()[1][0].clone();
        type_in_cell(&cell, "kept through structure");
        let foreign = widget.cells()[0][1].clone();
        foreign.grab_focus();
        let keys = key_controller(&foreign);

        assert!(press_keys(
            &keys,
            gdk::Key::z,
            gdk::ModifierType::CONTROL_MASK
        ));
        assert_eq!(widget.row_count(), 2, "the whole row is withdrawn");
        assert!(press_keys(
            &keys,
            gdk::Key::y,
            gdk::ModifierType::CONTROL_MASK
        ));
        assert_eq!(widget.row_count(), 3, "the row is inserted again");
        let restored = widget.cells()[1][0].clone();
        assert_eq!(cell_text(&restored), "kept through structure");
        assert!(
            !restored.buffer().can_undo(),
            "the structural refill is not local user undo"
        );
    }

    fn ctrl_z_after_a_pending_multiline_paste_undoes_text_before_structure() {
        let data = TableData::empty(2, 2).expect("valid dimensions");
        let (_body, widget) = wired_table(&data);
        assert!(widget.insert_row_at(1, 0));
        let cell = widget.cells()[1][0].clone();
        cell.buffer()
            .insert(&mut cell.buffer().end_iter(), "one\ntwo");
        let keys = key_controller(&cell);

        assert!(press_keys(
            &keys,
            gdk::Key::z,
            gdk::ModifierType::CONTROL_MASK
        ));
        assert_eq!(cell_text(&cell), "", "the paste undo is text first");
        assert_eq!(widget.row_count(), 3, "the inserted row remains");
        assert!(press_keys(
            &keys,
            gdk::Key::z,
            gdk::ModifierType::CONTROL_MASK
        ));
        assert_eq!(widget.row_count(), 2, "the second undo removes the row");
    }

    fn row_deletion_undo_captures_a_pending_paste() {
        let data = TableData::empty(3, 2).expect("valid dimensions");
        let (_body, widget) = wired_table(&data);
        let cell = widget.cells()[1][0].clone();
        cell.buffer()
            .insert(&mut cell.buffer().end_iter(), "one\ntwo");

        assert!(widget.remove_row_at(1, 0));
        assert_eq!(widget.row_count(), 2);
        assert!(widget.undo_structure());
        let restored = widget.cells()[1][0].clone();
        assert_eq!(cell_text(&restored), "one two");
    }

    fn text_undo_does_not_clear_structural_redo() {
        let data = TableData::empty(2, 2).expect("valid dimensions");
        let (_body, widget) = wired_table(&data);
        let initial = widget.cells()[0][0].clone();
        type_in_cell(&initial, "local text");
        assert!(widget.insert_row_at(1, 0));
        assert!(widget.undo_structure());
        assert_eq!(widget.row_count(), 2);

        let keys = key_controller(&initial);
        assert!(press_keys(
            &keys,
            gdk::Key::z,
            gdk::ModifierType::CONTROL_MASK
        ));
        assert_eq!(cell_text(&initial), "", "only the local text is undone");
        assert!(
            widget.redo_structure(),
            "structural redo survives text undo"
        );
        assert_eq!(widget.row_count(), 3);
    }

    fn a_direct_cell_edit_clears_structural_redo() {
        let data = TableData::empty(2, 2).expect("valid dimensions");
        let (_body, widget) = wired_table(&data);
        assert!(widget.insert_row_at(1, 0));
        assert!(widget.undo_structure());
        assert_eq!(widget.row_count(), 2);

        type_in_cell(&widget.cells()[0][0], "fresh");
        assert!(!widget.redo_structure(), "the direct edit clears redo");
        assert_eq!(widget.row_count(), 2, "the dimensions do not change");
    }

    fn structure_edits_round_trip_through_markdown_and_html() {
        let (_view, editor) = opened("| H0 | H1 |\n| --- | --- |\n| A0 | A1 |\n| B0 | B1 |");
        let initial_markdown = editor.markdown();
        let initial_html = editor.html();
        let markdown_rows = |markdown: &str| {
            markdown
                .lines()
                .filter(|line| line.trim_start().starts_with('|'))
                .count()
        };
        let html_rows = |html: &str| html.matches("<tr>").count();
        let (markdown_count, html_count) =
            (markdown_rows(&initial_markdown), html_rows(&initial_html));
        let widget = editor.tables.borrow()[0].widget.clone();

        assert!(widget.insert_row_at(1, 0));
        assert_eq!(markdown_rows(&editor.markdown()), markdown_count + 1);
        assert_eq!(html_rows(&editor.html()), html_count + 1);
        assert!(widget.undo_structure());
        assert_eq!(editor.markdown(), initial_markdown);
        assert_eq!(editor.html(), initial_html);

        assert!(widget.remove_row_at(1, 0));
        assert_eq!(markdown_rows(&editor.markdown()), markdown_count - 1);
        assert_eq!(html_rows(&editor.html()), html_count - 1);
        assert!(widget.undo_structure());
        assert_eq!(editor.markdown(), initial_markdown);
        assert_eq!(editor.html(), initial_html);
        assert!(widget.redo_structure());
        assert_eq!(markdown_rows(&editor.markdown()), markdown_count - 1);
        assert_eq!(html_rows(&editor.html()), html_count - 1);
    }

    /// A table quoted two deep keeps its depth through the import: the
    /// empty line it mounts on cannot carry the tag, so the depth comes
    /// with the mount data, and reading the body back quotes every row.
    fn an_imported_table_keeps_its_quote_depth() {
        let quoted = ">> lead\n>>\n>> | H |\n>> | --- |\n>> | a |\n\nplain";
        let (_view, editor) = opened(quoted);
        assert!(
            editor.html().contains("<table"),
            "the quoted table mounted: {}",
            editor.html()
        );
        let rich = editor.rich();
        let rows: Vec<u8> = rich
            .blocks
            .iter()
            .filter(|block| block.kind == BlockKind::TableRow)
            .map(|block| block.quote)
            .collect();
        assert!(!rows.is_empty(), "rows read back");
        assert!(
            rows.iter().all(|quote| *quote == 2),
            "every row keeps quote depth 2: {rows:?}"
        );
        // And the markdown round trip quotes the pipes again.
        let markdown = editor.markdown();
        assert!(
            markdown.contains("> > | H |"),
            "the quote marks the table in markdown: {markdown}"
        );
    }

    /// P0-3: a conversion's block numbers are not the buffer's line
    /// numbers once a mounted table expands one line into several rows:
    /// formatting the Markdown of a paragraph after the table must touch
    /// that paragraph and nothing else.
    fn markdown_after_a_table_formats_only_its_own_lines() {
        let (_view, editor) = opened("intro");
        editor.insert_table(5, 2);
        let buffer = editor.buffer.clone();
        buffer.place_cursor(&buffer.end_iter());
        buffer.insert_at_cursor("plain\n\n**cambiar**");
        let before = editor.html();
        assert!(before.contains("<table"), "the table is mounted");
        assert!(editor.format_stray_markdown(), "the stray marks convert");
        let after = editor.html();
        assert!(
            after.contains("<table"),
            "P0-3: the table survives the conversion"
        );
        assert!(
            after.contains("<strong>cambiar</strong>"),
            "P0-3: the paragraph's marks became style: {after}"
        );
        assert!(
            after.contains("plain"),
            "P0-3: the plain words around the marks survive"
        );
        assert!(
            !after.contains("**"),
            "P0-3: no stray marks are left behind"
        );
    }

    /// P0-4: one destination per composer. With the focus in table B,
    /// a style goes to B and never to the table it visited before.
    pub async fn a_style_goes_to_the_table_the_focus_is_in() {
        let (view, editor) = opened("");
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&view));
        let window = gtk::Window::builder()
            .child(&scroll)
            .default_width(480)
            .default_height(300)
            .build();
        window.present();
        editor.insert_table(2, 2);
        editor.insert_table(2, 2);
        let (a, b) = {
            let tables = editor.tables.borrow();
            assert!(tables.len() >= 2, "two tables mounted");
            (tables[0].widget.clone(), tables[1].widget.clone())
        };
        let cell_a = a.cells()[0][0].clone();
        let cell_b = b.cells()[0][0].clone();
        cell_a.buffer().set_text("in a");
        cell_b.buffer().set_text("in b");
        // The writer selects the words in B: a selection is what a style
        // rewrites; without one the press only sets what typing takes.
        let bb0 = cell_b.buffer();
        bb0.select_range(&bb0.start_iter(), &bb0.end_iter());
        // The writer works in A, where the bar reads the cell's style and
        // so registers it as the place actions belong to, then clicks
        // straight into B and hits bold.
        cell_a.grab_focus();
        let _ = editor.style_here();
        cell_b.grab_focus();
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        editor.toggle("bold");
        let (ba, bb) = (cell_a.buffer(), cell_b.buffer());
        let bold_in = |buffer: &gtk::TextBuffer| {
            let tag = buffer.tag_table().lookup("bold").expect("bold tag");
            let mut hits = 0;
            let mut iter = buffer.start_iter();
            while !iter.is_end() {
                if iter.has_tag(&tag) {
                    hits += 1;
                }
                iter.forward_char();
            }
            hits
        };
        assert_eq!(
            bold_in(&bb),
            "in b".len(),
            "every letter in B's cell takes the style"
        );
        assert_eq!(
            bold_in(&ba),
            0,
            "P0-4 REPRODUCTION: nothing in table A changes while the focus is in B"
        );
        window.close();
    }

    /// P1-8: two tables inserted in the same place and deleted one
    /// after the other are the same characters at the same offset to a
    /// plain lookup, so Undo walking back must still tell them apart:
    /// the first table back is the second one deleted, and further back
    /// the first one, each with its own words.
    fn undo_tells_two_tables_deleted_in_the_same_place_apart() {
        let (_view, editor) = opened("");
        editor.insert_table(2, 2);
        let cell = editor.cell_buffer_for_test(0, 0, 0).expect("a cell");
        cell.insert(&mut cell.end_iter(), "AAA");
        editor.buffer.begin_user_action();
        editor.buffer.delete(
            &mut editor.buffer.start_iter(),
            &mut editor.buffer.end_iter(),
        );
        editor.buffer.end_user_action();
        assert!(!editor.html().contains("<table"), "the first table went");
        editor.insert_table(2, 2);
        let cell = editor.cell_buffer_for_test(0, 0, 0).expect("a cell");
        cell.insert(&mut cell.end_iter(), "BBB");
        editor.buffer.begin_user_action();
        editor.buffer.delete(
            &mut editor.buffer.start_iter(),
            &mut editor.buffer.end_iter(),
        );
        editor.buffer.end_user_action();
        assert!(!editor.html().contains("<table"), "the second table went");
        // Undo walks the steps back one at a time.
        editor.buffer.undo();
        let html = editor.html();
        assert!(
            html.contains("BBB") && !html.contains("AAA"),
            "the newest table back is the second one: {html}"
        );
        editor.buffer.undo();
        assert!(
            !editor.html().contains("<table"),
            "the second table's insertion undone"
        );
        editor.buffer.undo();
        let html = editor.html();
        assert!(
            html.contains("AAA") && !html.contains("BBB"),
            "P1-8: the table further back is the first one, not the second again: {html}"
        );
        editor.buffer.undo();
        assert!(
            !editor.html().contains("<table"),
            "the first table's insertion undone"
        );
        // Redo walks the same steps forward, the content riding the
        // stretch each step's undo kept for it: the first table with its
        // own letters, never the second one's.
        editor.buffer.redo();
        let html = editor.html();
        assert!(
            html.contains("AAA") && !html.contains("BBB"),
            "redo brings the first table back with its own words: {html}"
        );
        editor.buffer.redo();
        assert!(!editor.html().contains("<table"), "the first deleted again");
        editor.buffer.redo();
        let html = editor.html();
        assert!(
            html.contains("BBB") && !html.contains("AAA"),
            "redo brings the second table back with its own words: {html}"
        );
        editor.buffer.redo();
        assert!(
            !editor.html().contains("<table"),
            "and the round trip ends where it started"
        );
    }

    /// P1-8: a change of the writer's own halfway back cuts the steps
    /// still waiting to redo: undoing on from there finds the first
    /// table, never the second again, because its step is gone from the
    /// history GTK keeps.
    fn an_edit_halfway_back_drops_the_redo_side() {
        let (_view, editor) = opened("");
        editor.insert_table(2, 2);
        let cell = editor.cell_buffer_for_test(0, 0, 0).expect("a cell");
        cell.insert(&mut cell.end_iter(), "AAA");
        editor.buffer.begin_user_action();
        editor.buffer.delete(
            &mut editor.buffer.start_iter(),
            &mut editor.buffer.end_iter(),
        );
        editor.buffer.end_user_action();
        editor.insert_table(2, 2);
        let cell = editor.cell_buffer_for_test(0, 0, 0).expect("a cell");
        cell.insert(&mut cell.end_iter(), "BBB");
        editor.buffer.begin_user_action();
        editor.buffer.delete(
            &mut editor.buffer.start_iter(),
            &mut editor.buffer.end_iter(),
        );
        editor.buffer.end_user_action();
        // One step back: the second table returns. Then a word of the
        // writer's own, which cuts the redo side away.
        editor.buffer.undo();
        assert!(editor.html().contains("BBB"), "the second table back");
        editor.buffer.place_cursor(&editor.buffer.end_iter());
        editor.buffer.begin_user_action();
        editor.buffer.insert_at_cursor("fresh");
        editor.buffer.end_user_action();
        // Undoing the word and on down finds only the first table.
        editor.buffer.undo();
        editor.buffer.undo();
        editor.buffer.undo();
        let html = editor.html();
        assert!(
            html.contains("AAA") && !html.contains("BBB"),
            "the first table, the second one's step gone: {html}"
        );
    }

    /// P1-7: a paste carrying line breaks waits out its insertion
    /// flattened, but reading the letter cannot wait: the text is in the
    /// table by the time the draft reads it, Windows carriage returns
    /// and all as spaces, in one step of the cell's Undo, or nowhere if
    /// the table went first.
    fn a_multiline_paste_is_flat_before_the_draft_reads() {
        let (_view, editor) = opened("");
        editor.insert_table(2, 2);
        let cell = editor.cell_buffer_for_test(0, 0, 0).expect("a cell");
        cell.insert(&mut cell.end_iter(), "one\ntwo\r\nthree\rfour");
        // No wait for the idle: reading resolves the paste first.
        let html = editor.html();
        assert!(
            html.contains("one two three four"),
            "the paste lands flat before the read: {html}"
        );
        // The whole substitution is one step of the cell's Undo.
        cell.undo();
        let html = editor.html();
        assert!(
            !html.contains("one two"),
            "one undo takes the paste back out: {html}"
        );
        cell.redo();
        assert!(
            editor.html().contains("one two three four"),
            "and redo puts it back"
        );
    }

    /// P1-7: typing right after the paste cannot strand it. The place
    /// is a mark, not a count of characters, so the words land in order.
    fn typing_after_a_paste_keeps_the_words_in_order() {
        let (_view, editor) = opened("");
        editor.insert_table(2, 2);
        let cell = editor.cell_buffer_for_test(0, 0, 0).expect("a cell");
        cell.insert(&mut cell.end_iter(), "pasted\nlines");
        cell.insert(&mut cell.end_iter(), " typed");
        let data = editor.tables.borrow()[0].widget.data();
        let first = data.rows[0].cells[0]
            .iter()
            .map(|span| span.text.as_str())
            .collect::<String>();
        assert_eq!(first, "pasted lines typed", "paste first, typing after");
    }

    /// P1-7: a table deleted with a paste still waiting takes the paste
    /// with it: nothing lands in the letter, nothing panics.
    fn a_paste_cancels_when_its_table_goes() {
        let (_view, editor) = opened("");
        editor.insert_table(2, 2);
        let cell = editor.cell_buffer_for_test(0, 0, 0).expect("a cell");
        cell.insert(&mut cell.end_iter(), "never\nlands");
        editor.buffer.begin_user_action();
        editor.buffer.delete(
            &mut editor.buffer.start_iter(),
            &mut editor.buffer.end_iter(),
        );
        editor.buffer.end_user_action();
        let html = editor.html();
        assert!(
            !html.contains("never") && !html.contains("lands"),
            "the paste went with the table: {html}"
        );
    }

    fn table_source(marker: &str, rows: usize, columns: usize) -> String {
        let mut source = String::new();
        for row in 0..rows {
            source.push('|');
            for col in 0..columns {
                source.push_str(&format!(" {marker}{row}x{col} |"));
            }
            source.push('\n');
            if row == 0 {
                source.push_str(&"| --- ".repeat(columns));
                source.push_str("|\n");
            }
        }
        source
    }

    /// Two tables that each fill the whole cell budget mount only the
    /// first. Deleting that one makes room again, while Undo puts its
    /// content back rather than leaving the grid that later filled the
    /// room behind.
    fn the_cell_budget_is_shared_and_undo_restores_the_first_table() {
        let first = table_source("first", 20, 8);
        let second = table_source("second", 20, 8);
        let source = format!("{first}\nbetween\n\n{second}");
        let rich = RichBody::from_markdown(&source);
        let (_view, editor) = opened("");
        editor.fill("", Some(&rich), &[]);
        assert_eq!(
            editor.tables.borrow().len(),
            1,
            "only the first table mounts"
        );
        assert_eq!(
            editor.pipe_tables(),
            1,
            "the second table is the one fallback"
        );
        let html = editor.html();
        for row in 0..20 {
            for col in 0..8 {
                assert!(
                    html.contains(&format!("second{row}x{col}")),
                    "second row {row} column {col} stayed in the pipe table: {html}"
                );
            }
        }
        assert!(
            html.contains("first0x0"),
            "the first table is present: {html}"
        );

        let before = editor.markdown();
        assert!(
            !editor.insert_table(2, 2),
            "the full budget refuses another grid"
        );
        assert_eq!(editor.markdown(), before, "the refusal writes nothing");

        let mut from = editor
            .buffer
            .iter_at_line(0)
            .expect("the first anchor line");
        let mut to = editor
            .buffer
            .iter_at_line(0)
            .expect("the first anchor line");
        to.forward_char();
        editor.buffer.begin_user_action();
        editor.buffer.delete(&mut from, &mut to);
        editor.buffer.end_user_action();
        assert!(
            !editor.html().contains("first0x0"),
            "the first table went out with its anchor"
        );
        assert!(
            editor.insert_table(2, 2),
            "the deleted table freed its cells"
        );
        editor.buffer.undo();
        assert_eq!(
            editor.tables.borrow().len(),
            0,
            "one Undo takes the inserted grid back out"
        );
        editor.buffer.undo();
        let html = editor.html();
        assert!(
            html.contains("first0x0"),
            "the next Undo restores the first table's content: {html}"
        );
        let tables = editor.tables.borrow();
        assert_eq!(
            tables.len(),
            1,
            "the restored content is mounted, not a blank extra grid"
        );
        let text = tables[0].widget.data().rows[0].cells[0]
            .iter()
            .map(|span| span.text.as_str())
            .collect::<String>();
        assert!(
            text.contains("first0x0"),
            "the mounted cell holds its words: {text}"
        );
    }

    /// An inserted template that cannot mount keeps every row in its pipe
    /// table and reports that one fallback to its caller.
    fn an_inserted_template_reports_a_pipe_table_without_dropping_it() {
        let body = RichBody::from_markdown(&table_source("template", 30, 6));
        let (_view, editor) = opened("");
        assert_eq!(
            editor.insert_body(&body),
            1,
            "the oversized table is the fallback"
        );
        assert_eq!(editor.tables.borrow().len(), 0, "nothing mounts");
        let html = editor.html();
        for row in 0..30 {
            for col in 0..6 {
                assert!(
                    html.contains(&format!("template{row}x{col}")),
                    "row {row} column {col} survived the fallback: {html}"
                );
            }
        }
    }

    fn buffer_text(buffer: &gtk::TextBuffer) -> String {
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .to_string()
    }

    /// A pasted Markdown table becomes editable cells. Taking the paste
    /// as plain text restores exactly what the clipboard held, while an
    /// edit inside one of those cells makes that destructive choice
    /// unavailable.
    fn a_markdown_table_paste_mounts_cells_and_protects_edits() {
        let md = "| H | Other |\n| - | - |\n| A \\| B | |";
        let (_view, editor) = opened("before");
        let end = editor.buffer.end_iter();
        editor.buffer.place_cursor(&end);
        editor.buffer.insert_at_cursor("\n\n");
        let pasted = editor.paste_markdown(md);
        assert_eq!(pasted.pipe_tables, 0, "the small table mounts");
        let first = editor
            .cell_buffer_for_test(0, 1, 0)
            .expect("the pasted table mounted");
        assert_eq!(buffer_text(&first), "A | B");
        let second = editor
            .cell_buffer_for_test(0, 1, 1)
            .expect("the empty cell mounted");
        assert_eq!(buffer_text(&second), "");
        assert!(editor.unpaste(pasted), "the unchanged paste can flatten");
        assert_eq!(editor.source(), format!("before\n\n{md}"));

        let (_view, editor) = opened("");
        let pasted = editor.paste_markdown(md);
        let cell = editor
            .cell_buffer_for_test(0, 1, 0)
            .expect("the pasted table mounted");
        cell.set_text("edited");
        assert!(
            !editor.unpaste(pasted),
            "an edited table is not deletable as a stale paste"
        );
        let cell = editor
            .cell_buffer_for_test(0, 1, 0)
            .expect("the edited table stays mounted");
        assert_eq!(buffer_text(&cell), "edited");
    }

    /// A structured fragment inserted in the middle of a word mounts its
    /// table exactly there rather than at the end of the physical line.
    fn a_structured_table_paste_keeps_the_exact_insertion_point() {
        let md = "| H | Other |\n| - | - |\n| A \\| B | |";
        let body = RichBody::from_markdown(md);
        let (_view, editor) = opened("LeftRight");
        cursor_at(&editor, 4);
        assert!(editor.paste_rich_fragment(&body, &[]));
        let raw = editor
            .buffer
            .slice(&editor.buffer.start_iter(), &editor.buffer.end_iter(), true);
        assert_eq!(raw, "Left\u{fffc}Right");
        assert!(
            editor.buffer.iter_at_offset(4).child_anchor().is_some(),
            "the object anchor sits at insertion offset four"
        );
        assert_eq!(editor.tables.borrow().len(), 1, "the pasted table mounted");
        editor.buffer.undo();
        assert_eq!(
            editor.source(),
            "LeftRight",
            "one undo removes the inserted object"
        );
    }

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

    pub fn run() {
        table_cells_sit_in_overlay_wrappers();
        inserting_a_row_keeps_cells_and_makes_a_new_top_row_the_header();
        row_deletion_undo_and_redo_restore_the_exact_row();
        inserting_a_column_keeps_cell_identity_and_reads_back();
        column_deletion_undo_and_redo_restore_exact_cells_and_alignment();
        mixed_row_and_column_structure_edits_undo_in_reverse_order();
        a_storm_of_structure_edits_keeps_the_table_in_shape();
        cells_of_removed_rows_are_released_through_edit_cycles();
        style_and_alignment_edits_clear_structural_redo();
        column_growth_respects_the_shared_cell_budget();
        structural_undo_is_exempt_from_the_shared_cell_budget();
        deleting_the_header_promotes_and_undo_restores_exactly_one_header();
        structural_undo_restores_an_imported_table_over_the_creation_limit();
        table_cell_menu_lists_the_six_structure_actions();
        table_menu_actions_disable_at_the_structure_bounds();
        table_menu_actions_follow_the_shared_cell_budget();
        menu_keys_offer_the_menu_without_navigating();
        menu_keys_answer_through_lock_modifiers();
        caps_lock_does_not_bypass_the_cell_editing_keys();
        the_emoji_keys_are_spent_whether_or_not_they_answer();
        a_menu_action_whose_cell_is_gone_changes_nothing();
        ctrl_z_in_a_cell_uses_text_history_before_row_structure();
        redoing_an_inserted_row_restores_the_text_it_had_when_structure_was_undone();
        ctrl_z_after_a_pending_multiline_paste_undoes_text_before_structure();
        row_deletion_undo_captures_a_pending_paste();
        text_undo_does_not_clear_structural_redo();
        a_direct_cell_edit_clears_structural_redo();
        structure_edits_round_trip_through_markdown_and_html();
        a_multiline_paste_is_flat_before_the_draft_reads();
        typing_after_a_paste_keeps_the_words_in_order();
        a_paste_cancels_when_its_table_goes();
        undo_tells_two_tables_deleted_in_the_same_place_apart();
        an_edit_halfway_back_drops_the_redo_side();
        an_imported_table_keeps_its_quote_depth();
        markdown_after_a_table_formats_only_its_own_lines();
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
        writing_after_a_table_lands_in_the_paragraph_below_it();
        a_template_with_a_table_inserts_mounted_as_one_undo_step();
        insert_table_starts_an_editable_table();
        an_imported_table_opens_mounted();
        an_oversized_imported_table_keeps_its_pipe_lines();
        a_table_of_mixed_alignments_mounts_as_a_grid();
        insert_table_after_words_starts_on_lines_of_its_own();
        insert_table_in_markdown_writes_the_pipe_form();
        insert_table_sizes_the_grid_as_asked();
        the_cell_budget_is_shared_and_undo_restores_the_first_table();
        an_inserted_template_reports_a_pipe_table_without_dropping_it();
        format_keeps_styled_words_and_the_quote();
        pasted_markdown_arrives_styled_and_goes_back_to_plain();
        a_markdown_table_paste_mounts_cells_and_protects_edits();
        a_structured_table_paste_keeps_the_exact_insertion_point();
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
        let md = "| H | Other |\n| - | - |\n| A \\| B | |";
        let typed = format!("{md}\n\nafter");
        let (_view, editor) = opened("");
        editor.buffer.insert_at_cursor(&typed);
        assert!(editor.format_stray_markdown());
        let first = editor
            .cell_buffer_for_test(0, 1, 0)
            .expect("the typed table mounted");
        assert_eq!(buffer_text(&first), "A | B");
        let second = editor
            .cell_buffer_for_test(0, 1, 1)
            .expect("the empty cell mounted");
        assert_eq!(buffer_text(&second), "");
        let rich = editor.rich();
        assert_eq!(
            rich.blocks.last().map(|block| block.text()),
            Some("after".to_string()),
            "the following paragraph stays outside the table: {rich:?}"
        );
        editor.buffer.undo();
        assert_eq!(
            editor.source(),
            typed,
            "one undo restores the literal Markdown"
        );
        let _ = editor.rich();
        assert!(
            editor.tables.borrow().is_empty(),
            "the literal lines have no mounted grid"
        );
        editor.buffer.redo();
        assert!(
            editor.cell_buffer_for_test(0, 1, 0).is_some(),
            "one redo mounts the grid again"
        );
        assert_eq!(
            editor.rich().blocks.last().map(|block| block.text()),
            Some("after".to_string()),
            "the following paragraph survives redo"
        );
    }

    /// P1-5: a template carrying a table goes in at the insertion
    /// point as one step of Undo, its grid mounted the way a fill mounts
    /// it: editable cells, not pipe lines, and one Undo takes the whole
    /// insertion out while the words before it stay.
    fn a_template_with_a_table_inserts_mounted_as_one_undo_step() {
        let (_view, editor) = opened("first paragraph\n\nlast paragraph");
        // The insertion point is the blank line between the paragraphs.
        let at = editor.buffer.iter_at_line(1).unwrap();
        editor.buffer.place_cursor(&at);
        let mut body = RichBody::from_markdown("| Day | Dish |\n| --- | --- |\n| Mon | Soup |");
        body.blocks.push(Block::default());
        editor.insert_body(&body);
        let html = editor.html();
        assert!(html.contains(">Day</th>"), "the rows read: {html}");
        assert!(
            html.contains("first paragraph") && html.contains("last paragraph"),
            "the paragraphs around it stay: {html}"
        );
        assert_eq!(
            editor.tables.borrow().len(),
            1,
            "P1-5: the inserted table mounts an editable grid, the way a fill mounts it"
        );
        // The words before the insertion survive its Undo: one step
        // takes the template out, the next still reaches the typing.
        editor.buffer.undo();
        let html = editor.html();
        assert!(
            !html.contains(">Day</th>"),
            "one Undo takes the whole insertion out: {html}"
        );
        assert!(
            html.contains("first paragraph") && html.contains("last paragraph"),
            "the earlier words were never part of the step: {html}"
        );
    }

    fn writing_after_a_table_lands_in_the_paragraph_below_it() {
        let (_view, editor) = opened("| Day | Dish |\n| --- | --- |\n| Mon | Soup |");
        let end = editor.buffer.end_iter();
        editor.buffer.place_cursor(&end);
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

    fn cells_text(widget: &Rc<TableWidget>, row: usize, col: usize) -> Option<gtk::TextBuffer> {
        widget
            .cells()
            .get(row)
            .and_then(|line| line.get(col))
            .map(|cell| cell.buffer())
    }

    fn widget_grid(container: &gtk::ScrolledWindow) -> Option<gtk::Widget> {
        container
            .first_child()
            .and_then(|child| child.first_child())
    }

    /// Whether the window's focus is registered on `widget`. Bare Xvfb
    /// has no window manager to activate the window, so `has_focus`
    /// never reports there, while the focus itself, what a real, active
    /// composer window puts on screen, is this registration.
    pub(crate) fn focuses(window: &gtk::Window, widget: &gtk::Widget) -> bool {
        gtk::prelude::GtkWindowExt::focus(window).as_ref() == Some(widget)
    }

    /// Sends one real primary click through XTest. GTK
    /// controller emission answers what a handler does with input, but not
    /// which widget the window system gave that input to.
    pub(crate) fn xtest_click(x: i32, y: i32) {
        xtest_click_button(x, y, 1);
    }

    /// Moves the real pointer to (`x`, `y`) and clicks `button` there.
    pub(crate) fn xtest_click_button(x: i32, y: i32, button: u32) {
        let program = format!(
            r#"import ctypes, time
x11 = ctypes.CDLL('libX11.so.6')
xtst = ctypes.CDLL('libXtst.so.6')
x11.XOpenDisplay.restype = ctypes.c_void_p
display = ctypes.c_void_p(x11.XOpenDisplay(None))
if not display:
    raise SystemExit(2)
def flush():
    x11.XFlush(display)
xtst.XTestFakeMotionEvent(display, -1, {x}, {y}, 0)
flush()
time.sleep(0.1)
for pressed in (1, 0):
    xtst.XTestFakeButtonEvent(display, {button}, pressed, 0)
    flush()
    time.sleep(0.05)
time.sleep(0.1)
"#
        );
        let status = std::process::Command::new("python3")
            .arg("-c")
            .arg(program)
            .status()
            .expect("python3 starts for XTest input");
        assert!(status.success(), "XTest input was sent");
    }

    /// Sends one real right click through XTest.
    pub(crate) fn xtest_right_click(x: i32, y: i32) {
        xtest_click_button(x, y, 3);
    }

    /// Sends two right clicks close enough in time and space that GTK
    /// counts the second as the same sequence's repeat press.
    pub(crate) fn xtest_double_right_click(x1: i32, y1: i32, x2: i32, y2: i32) {
        let program = format!(
            r#"import ctypes, time
x11 = ctypes.CDLL('libX11.so.6')
xtst = ctypes.CDLL('libXtst.so.6')
x11.XOpenDisplay.restype = ctypes.c_void_p
display = ctypes.c_void_p(x11.XOpenDisplay(None))
if not display:
    raise SystemExit(2)
def flush():
    x11.XFlush(display)
xtst.XTestFakeMotionEvent(display, -1, {x1}, {y1}, 0)
flush()
time.sleep(0.05)
for pressed in (1, 0):
    xtst.XTestFakeButtonEvent(display, 3, pressed, 0)
    flush()
    time.sleep(0.04)
xtst.XTestFakeMotionEvent(display, -1, {x2}, {y2}, 0)
flush()
time.sleep(0.04)
for pressed in (1, 0):
    xtst.XTestFakeButtonEvent(display, 3, pressed, 0)
    flush()
    time.sleep(0.04)
"#
        );
        let status = std::process::Command::new("python3")
            .arg("-c")
            .arg(program)
            .status()
            .expect("python3 starts for XTest input");
        assert!(status.success(), "XTest input was sent");
    }

    pub(crate) fn xtest_input_is_available() -> bool {
        // Real input is safe on the private server xvfb-run starts, or
        // where the caller explicitly opted into it.
        let private_server =
            std::env::var("XAUTHORITY").is_ok_and(|authority| authority.contains("xvfb-run"));
        if std::env::var_os("PENGUIN_MAIL_ALLOW_XTEST").is_none() && !private_server {
            return false;
        }
        std::process::Command::new("python3")
            .arg("-c")
            .arg("import ctypes; ctypes.CDLL('libX11.so.6'); ctypes.CDLL('libXtst.so.6')")
            .status()
            .is_ok_and(|status| status.success())
    }

    /// Moves the real pointer in steps with its primary button held.
    pub(crate) fn xtest_drag(from: (i32, i32), to: (i32, i32)) {
        let (from_x, from_y) = from;
        let (to_x, to_y) = to;
        let program = format!(
            r#"import ctypes, time
x11 = ctypes.CDLL('libX11.so.6')
xtst = ctypes.CDLL('libXtst.so.6')
x11.XOpenDisplay.restype = ctypes.c_void_p
display = ctypes.c_void_p(x11.XOpenDisplay(None))
if not display:
    raise SystemExit(2)
xtst.XTestFakeMotionEvent(display, -1, {from_x}, {from_y}, 0)
x11.XFlush(display)
time.sleep(0.03)
xtst.XTestFakeButtonEvent(display, 1, 1, 0)
x11.XFlush(display)
time.sleep(0.03)
for step in range(1, 9):
    x = round({from_x} + ({to_x} - {from_x}) * step / 8)
    y = round({from_y} + ({to_y} - {from_y}) * step / 8)
    xtst.XTestFakeMotionEvent(display, -1, x, y, 0)
    x11.XFlush(display)
    time.sleep(0.025)
xtst.XTestFakeButtonEvent(display, 1, 0, 0)
x11.XFlush(display)
time.sleep(0.05)
"#
        );
        let status = std::process::Command::new("python3")
            .arg("-c")
            .arg(program)
            .status()
            .expect("python3 starts for XTest input");
        assert!(status.success(), "XTest drag input was sent");
    }

    /// Sends one real key through XTest, with no pointer move or click.
    pub(crate) fn xtest_type(keysym: u32) {
        let program = format!(
            r#"import ctypes, time
x11 = ctypes.CDLL('libX11.so.6')
xtst = ctypes.CDLL('libXtst.so.6')
x11.XOpenDisplay.restype = ctypes.c_void_p
display = ctypes.c_void_p(x11.XOpenDisplay(None))
if not display:
    raise SystemExit(2)
code = x11.XKeysymToKeycode(display, {keysym})
for pressed in (1, 0):
    xtst.XTestFakeKeyEvent(display, code, pressed, 0)
    x11.XFlush(display)
    time.sleep(0.05)
"#
        );
        let status = std::process::Command::new("python3")
            .arg("-c")
            .arg(program)
            .status()
            .expect("python3 starts for XTest input");
        assert!(status.success(), "XTest key input was sent");
    }

    pub(crate) fn xtest_backspace() {
        xtest_type(0xff08);
    }

    /// Sends one real Shift+F10 through XTest.
    pub(crate) fn xtest_shift_f10() {
        let program = r#"import ctypes, time
x11 = ctypes.CDLL('libX11.so.6')
xtst = ctypes.CDLL('libXtst.so.6')
x11.XOpenDisplay.restype = ctypes.c_void_p
display = ctypes.c_void_p(x11.XOpenDisplay(None))
if not display:
    raise SystemExit(2)
shift = x11.XKeysymToKeycode(display, 0xffe1)
f10 = x11.XKeysymToKeycode(display, 0xffc7)
for code, pressed in ((shift, 1), (f10, 1), (f10, 0), (shift, 0)):
    xtst.XTestFakeKeyEvent(display, code, pressed, 0)
    x11.XFlush(display)
    time.sleep(0.05)
"#;
        let status = std::process::Command::new("python3")
            .arg("-c")
            .arg(program)
            .status()
            .expect("python3 starts for XTest input");
        assert!(status.success(), "XTest key input was sent");
    }

    /// Runs after every idle callback already queued, insertion-time focus
    /// grabs included.
    pub(crate) async fn after_idle() {
        let (send, receive) = futures::channel::oneshot::channel();
        glib::idle_add_local_once(move || {
            let _ = send.send(());
        });
        let _ = receive.await;
    }

    async fn settled<T: PartialEq>(mut sample: impl FnMut() -> T) -> T {
        let mut last: Option<T> = None;
        let mut stable = 0;
        for _ in 0..120 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
            let now = sample();
            stable = if last.as_ref() == Some(&now) {
                stable + 1
            } else {
                0
            };
            if stable >= 2 {
                return now;
            }
            last = Some(now);
        }
        sample()
    }

    /// Waits until `ready` sees the change before asking `settled` for a
    /// stable reading. A plain settled reading can otherwise end before an
    /// idle reflow or a window resize reaches the widgets under load.
    async fn settled_when<T: PartialEq>(
        mut sample: impl FnMut() -> T,
        ready: impl Fn(&T) -> bool,
    ) -> T {
        for _ in 0..120 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
            if ready(&sample()) {
                break;
            }
        }
        settled(sample).await
    }

    /// The keyboard walk: the focus starts in the first cell, moves cell
    /// to cell and row to row, and off either end it leaves the table
    /// with the body's cursor waiting on that side. The keys themselves
    /// are a thin adapter over these moves; the walk here drives the same
    /// methods.
    pub async fn table_keys_walk_the_cells() {
        let (view, editor) = opened("");
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&view));
        let window = gtk::Window::builder()
            .child(&scroll)
            .default_width(480)
            .default_height(300)
            .build();
        window.present();
        editor.insert_table(2, 2);
        let widget = editor.tables.borrow()[0].widget.clone();
        // Inserting grabs the first cell's focus on idle, once the grid
        // is mapped.
        for _ in 0..100 {
            if focuses(&window, widget.cells()[0][0].upcast_ref()) {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            focuses(&window, widget.cells()[0][0].upcast_ref()),
            "the first cell takes the focus"
        );
        let header = widget.cells()[0][0].clone();
        header.buffer().insert(&mut header.buffer().end_iter(), "q");
        let header_keys = (0..header.observe_controllers().n_items())
            .filter_map(|index| header.observe_controllers().item(index))
            .find_map(|item| item.downcast::<gtk::EventControllerKey>().ok())
            .expect("the cell carries its key controller");
        assert!(
            header_keys.emit_by_name::<bool>(
                "key-pressed",
                &[&gdk::Key::z, &0u32, &gdk::ModifierType::CONTROL_MASK],
            ),
            "Ctrl+Z stays in the header cell"
        );
        assert_eq!(
            header
                .buffer()
                .text(
                    &header.buffer().start_iter(),
                    &header.buffer().end_iter(),
                    false,
                )
                .as_str(),
            "",
            "one cell undo clears the header without unwinding the table"
        );
        assert!(
            editor.html().contains("<table"),
            "the table itself survived the cell undo"
        );
        assert!(widget.down(0, 0).is_some());
        assert!(
            focuses(&window, widget.cells()[1][0].upcast_ref()),
            "Enter walks a row down"
        );
        assert!(widget.step(1, 0, 1).is_some());
        assert!(
            focuses(&window, widget.cells()[1][1].upcast_ref()),
            "Tab walks a cell across"
        );
        // Past the last cell nothing inside answers; leaving forward puts
        // the body after the table, on the paragraph that follows it.
        assert!(widget.step(1, 1, 1).is_none());
        assert!(widget.leave(&view, true).is_some());
        assert!(
            focuses(&window, view.upcast_ref()),
            "the body takes the focus back"
        );
        let anchor_line = {
            let buffer = &editor.buffer;
            let tables = editor.tables.borrow();
            buffer.iter_at_child_anchor(&tables[0].anchor).line()
        };
        let cursor = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
        assert_eq!(cursor.line(), anchor_line + 1, "after the table");
        // And back before the first cell leaves ahead of the table: the
        // start of the buffer here, since nothing precedes it.
        widget.cells()[0][0].grab_focus();
        assert!(widget.step(0, 0, -1).is_none());
        assert!(widget.leave(&view, false).is_some());
        assert!(focuses(&window, view.upcast_ref()));
        let cursor = editor.buffer.iter_at_mark(&editor.buffer.get_insert());
        assert_eq!(cursor.offset(), 0, "before the table");
        window.close();
    }

    /// A click inside a mounted cell leaves the focus there, so real
    /// typing lands in the cell rather than in the body that carries it.
    pub async fn a_click_into_a_table_cell_takes_real_typing() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let display = gtk::gdk::Display::default().expect("the X11 display is open");
        adw::init().expect("libadwaita starts");
        let provider = gtk::CssProvider::new();
        provider.load_from_string(include_str!("../../../data/style.css"));
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let view = super::super::body_view::BodyView::new().upcast::<gtk::TextView>();
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_top_margin(super::super::BODY_MARGIN);
        view.set_bottom_margin(super::super::BODY_MARGIN);
        view.set_left_margin(20);
        view.set_right_margin(20);
        view.set_css_classes(&["composer-body"]);
        let editor = Editor::new(&view, ComposeFormat::Rich);
        editor.fill("", None, &[]);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&view));
        let window = gtk::Window::builder()
            .child(&scroll)
            .default_width(480)
            .default_height(300)
            .build();
        window.present();
        editor.insert_table(2, 2);
        let widget = editor.tables.borrow()[0].widget.clone();
        let cell = widget.cells()[0][1].clone();
        for _ in 0..100 {
            if cell.width() > 20 && cell.height() > 8 {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            cell.width() > 20 && cell.height() > 8,
            "the cell is laid out"
        );
        // Let the insertion-time focus grab finish before the check moves
        // the focus itself.
        after_idle().await;
        let container = widget.container.clone();
        let corner = container
            .compute_point(&window, &gtk::graphene::Point::new(0.0, 0.0))
            .expect("the table has a position in the window");
        let below =
            (corner.y() + container.height() as f32 + 20.0).min(window.height() as f32 - 12.0);
        xtest_click(12, below.round() as i32);
        for _ in 0..100 {
            if focuses(&window, view.upcast_ref()) {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            focuses(&window, view.upcast_ref()),
            "the body starts focused"
        );
        xtest_type(u32::from(b'z'));
        for _ in 0..100 {
            if editor.markdown().trim_end().ends_with('z') {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            editor.markdown().trim_end().ends_with('z'),
            "the body takes its own typing first"
        );
        let point = cell
            .compute_point(&window, &gtk::graphene::Point::new(12.0, 12.0))
            .expect("the cell has a position in the window");
        // The hidden X server has no window manager, so the only presented
        // window starts at the screen's origin and widget coordinates are
        // screen coordinates.
        xtest_click(point.x().round() as i32, point.y().round() as i32);
        for _ in 0..100 {
            if focuses(&window, cell.upcast_ref()) {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        xtest_type(u32::from(b'q'));
        for _ in 0..100 {
            if buffer_text(&cell.buffer()) == "q" {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            focuses(&window, cell.upcast_ref()),
            "the click leaves the cell focused"
        );
        assert_eq!(
            buffer_text(&cell.buffer()),
            "q",
            "real typing lands in the cell"
        );
        let markdown = editor.markdown();
        assert!(
            markdown.contains("|  | q |"),
            "the typing serializes as the cell's own: {markdown}"
        );
        assert!(
            markdown.trim_end().ends_with('z'),
            "the body's own text is untouched: {markdown}"
        );
        xtest_backspace();
        for _ in 0..100 {
            if buffer_text(&cell.buffer()).is_empty() {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            buffer_text(&cell.buffer()).is_empty(),
            "Backspace edits the cell"
        );
        xtest_backspace();
        for _ in 0..20 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        let markdown = editor.markdown();
        assert!(
            markdown.contains("| --- | --- |") && markdown.trim_end().ends_with('z'),
            "Backspace in an empty cell does not reach the body: {markdown}"
        );
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// A real pointer drag on a column edge moves width between the two
    /// adjacent columns. Controller signals cannot prove the operating
    /// system's press, motion and release reach that edge.
    pub async fn a_real_pointer_drag_moves_a_column_divider() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let display = gtk::gdk::Display::default().expect("the X11 display is open");
        adw::init().expect("libadwaita starts");
        let provider = gtk::CssProvider::new();
        provider.load_from_string(include_str!("../../../data/style.css"));
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let view = super::super::body_view::BodyView::new().upcast::<gtk::TextView>();
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_top_margin(super::super::BODY_MARGIN);
        view.set_bottom_margin(super::super::BODY_MARGIN);
        view.set_left_margin(20);
        view.set_right_margin(20);
        view.set_css_classes(&["composer-body"]);
        let editor = Editor::new(&view, ComposeFormat::Rich);
        editor.fill("", None, &[]);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&view));
        let window = gtk::Window::builder()
            .child(&scroll)
            .default_width(600)
            .default_height(420)
            .build();
        window.present();
        editor.insert_table(2, 2);
        let widget = editor.tables.borrow()[0].widget.clone();
        let first = widget.cells()[0][0].clone();
        let second = widget.cells()[0][1].clone();
        let handle = widget
            .column_handle(0)
            .expect("the first column divider is mounted");
        for _ in 0..100 {
            if handle.width() >= 8 && handle.height() >= 8 && first.width() > 48 {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            handle.width() >= 8 && handle.height() >= 8 && first.width() > 48,
            "the column divider is laid out"
        );
        after_idle().await;
        let widths = settled(|| (first.width(), second.width())).await;
        assert!(
            widths.0 > 48 && widths.1 > 48,
            "the columns have settled widths: {widths:?}"
        );
        let center =
            gtk::graphene::Point::new(handle.width() as f32 / 2.0, handle.height() as f32 / 2.0);
        let start = handle
            .compute_point(&window, &center)
            .expect("the divider has a position in the window");
        let start_x = start.x().round() as i32;
        let start_y = start.y().round() as i32;
        xtest_drag((start_x, start_y), (start_x + 48, start_y));
        let dragged = settled(|| (first.width(), second.width())).await;
        assert!(
            widget.sizing().manual_columns(),
            "the real drag made the column shares manual"
        );
        assert!(
            (dragged.0 - (widths.0 + 48)).abs() <= 2,
            "the left column follows the pointer: {widths:?} -> {dragged:?}"
        );
        assert!(
            (dragged.1 - (widths.1 - 48)).abs() <= 2,
            "the adjacent column pays for the drag: {widths:?} -> {dragged:?}"
        );
        assert_eq!(
            dragged.0 + dragged.1,
            widths.0 + widths.1,
            "the drag moves width inside the table rather than resizing it"
        );
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// The project's own sheet, for geometry checks. Table geometry depends
    /// on it, so a bare text view cannot accept the table's paint or margins.
    fn project_css() -> (gtk::gdk::Display, gtk::CssProvider) {
        let display = gtk::gdk::Display::default().expect("the display is open");
        adw::init().expect("libadwaita starts");
        let provider = gtk::CssProvider::new();
        provider.load_from_string(include_str!("../../../data/style.css"));
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        (display, provider)
    }

    /// One composer body with the margins the composer itself uses.
    fn project_body_window(width: i32, height: i32) -> (gtk::TextView, Rc<Editor>, gtk::Window) {
        let view = super::super::body_view::BodyView::new().upcast::<gtk::TextView>();
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_top_margin(super::super::BODY_MARGIN);
        view.set_bottom_margin(super::super::BODY_MARGIN);
        view.set_left_margin(20);
        view.set_right_margin(20);
        view.set_css_classes(&["composer-body"]);
        let editor = Editor::new(&view, ComposeFormat::Rich);
        editor.fill("", None, &[]);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&view));
        let window = gtk::Window::builder()
            .child(&scroll)
            .default_width(width)
            .default_height(height)
            .build();
        window.present();
        (view, editor, window)
    }

    /// Geometry 1, width: an automatic table opens proportionally rather
    /// than filling the letter, content can grow it to the full offer, and
    /// only minimums that cannot fit open the exceptional horizontal scroll.
    pub async fn tables_lie_inside_the_width_the_body_offers() {
        fn expected_opening(usable: i32, columns: usize) -> (i32, bool) {
            let minimum = columns as i32 * 48;
            if minimum > usable {
                return (minimum, true);
            }
            let opening = (usable as f64 * 0.6).round() as i32;
            (opening.max(minimum).min(usable), false)
        }

        let (display, provider) = project_css();
        for (rows, cols) in [(2usize, 2usize), (3, 4), (5, 8)] {
            for width in [360, 600, 900] {
                let (view, editor, window) = project_body_window(width, 420);
                editor.insert_table(rows, cols);
                let widget = editor.tables.borrow()[0].widget.clone();
                let container = widget.container.clone();
                let grid = widget_grid(&container).expect("the grid inside the scroller");
                let hbar = container.hscrollbar();
                let hadj = container.hadjustment();
                let first_row = widget.cells()[0].clone();
                let (visible, content, bar_visible, policy, upper, hpage, cells) = settled(|| {
                    (
                        container.width(),
                        grid.width(),
                        hbar.is_child_visible(),
                        container.hscrollbar_policy(),
                        hadj.upper() as i32,
                        hadj.page_size() as i32,
                        first_row
                            .iter()
                            .map(|cell| cell.width())
                            .collect::<Vec<_>>(),
                    )
                })
                .await;
                let page = view
                    .hadjustment()
                    .map(|adjustment| adjustment.page_size() as i32)
                    .unwrap_or(-1);
                let usable = page - view.left_margin() - view.right_margin() - 2;
                let (expected_content, overflows) = expected_opening(usable, cols);
                let expected_visible = expected_content.min(usable);
                assert!(
                    (visible - expected_visible).abs() <= 2,
                    "{rows}x{cols}@{width}: visible {visible}, expected {expected_visible} from usable {usable}"
                );
                assert!(
                    (content - expected_content).abs() <= 2,
                    "{rows}x{cols}@{width}: content {content}, expected {expected_content} from usable {usable}"
                );
                assert!(
                    (cells.iter().sum::<i32>() - expected_content).abs() <= cols as i32 + 2,
                    "{rows}x{cols}@{width}: cells {cells:?} do not sum to content {expected_content}"
                );
                if overflows {
                    assert!(
                        bar_visible,
                        "{rows}x{cols}@{width}: minimums overflow usable {usable}, so the bar is reachable"
                    );
                    assert_eq!(policy, gtk::PolicyType::Automatic);
                    assert!(
                        upper > hpage,
                        "{rows}x{cols}@{width}: adjustment upper {upper} exceeds page {hpage}"
                    );
                } else {
                    assert!(
                        !bar_visible,
                        "{rows}x{cols}@{width}: everything fits, so no horizontal bar is allocated"
                    );
                    assert_eq!(policy, gtk::PolicyType::Never);
                    assert!(
                        content <= visible + 2,
                        "{rows}x{cols}@{width}: content {content} inside visible {visible}"
                    );
                    let last = widget.cells()[rows - 1][cols - 1].clone();
                    let right = last
                        .compute_bounds(&container)
                        .map(|rect| rect.x() as i32 + last.width())
                        .unwrap_or(-1);
                    assert!(
                        right <= visible + 2,
                        "{rows}x{cols}@{width}: the last cell's edge {right} within {visible}"
                    );
                }
                window.close();
            }
        }
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// Geometry 1, live editing: the same automatic width follows the
    /// window, grows as content asks for room, caps at the offer and wraps,
    /// shrinks back when the content goes, and scrolls only for an
    /// unbreakable minimum wider than the letter.
    pub async fn table_width_follows_content_window_and_minimums() {
        let (display, provider) = project_css();
        let (view, editor, window) = project_body_window(600, 420);
        editor.insert_table(2, 2);
        let widget = editor.tables.borrow()[0].widget.clone();
        let container = widget.container.clone();
        let hbar = container.hscrollbar();
        let usable_for = || {
            view.hadjustment()
                .map(|adjustment| adjustment.page_size() as i32)
                .unwrap_or(-1)
                - view.left_margin()
                - view.right_margin()
                - 2
        };
        let opening_for = |usable: i32| (usable as f64 * 0.6).round() as i32;
        let width_state = || {
            (
                container.width(),
                hbar.is_child_visible(),
                widget.cells()[1][0].width(),
                widget.cells()[1][0].height(),
            )
        };
        let initial = settled_when(width_state, |state| state.0 > 0).await;
        let initial_usable = usable_for();
        assert!(
            (initial.0 - opening_for(initial_usable)).abs() <= 2,
            "the empty table opens near 60%: {} of usable {initial_usable}",
            initial.0
        );
        assert!(!initial.1, "the empty table has no horizontal bar");

        window.set_default_size(900, 420);
        let wider = settled_when(width_state, |state| state.0 != initial.0).await;
        let wide_usable = usable_for();
        assert!(
            (wider.0 - opening_for(wide_usable)).abs() <= 2,
            "widening the window widens the empty table: {} of usable {wide_usable}",
            wider.0
        );
        window.set_default_size(600, 420);
        let restored = settled_when(width_state, |state| state.0 != wider.0).await;
        assert!(
            (restored.0 - initial.0).abs() <= 2,
            "narrowing it back restores the opening width: {initial:?} -> {restored:?}"
        );

        let cell = widget.cells()[1][0].clone();
        cell.buffer()
            .set_text(&"words that need room and keep asking for more ".repeat(12));
        let grown = settled_when(width_state, |state| state.0 != restored.0).await;
        let usable = usable_for();
        assert!(
            (grown.0 - usable).abs() <= 2,
            "long content grows the table to the full offer: {} of {usable}",
            grown.0
        );
        assert!(!grown.1, "wrapping content still has no horizontal bar");
        assert!(
            grown.3 > restored.3,
            "the compressed text wraps and grows its row: {} -> {}",
            restored.3,
            grown.3
        );

        window.set_default_size(420, 420);
        let narrower = settled_when(width_state, |state| state.0 != grown.0).await;
        let narrow_usable = usable_for();
        assert!(
            narrow_usable < usable,
            "the narrower window really offers less: {usable} -> {narrow_usable}"
        );
        assert!(
            (narrower.0 - narrow_usable).abs() <= 2,
            "narrowing the window compresses the long table to the new offer: {} of {narrow_usable}",
            narrower.0
        );
        assert!(
            !narrower.1,
            "wrapping content still compresses rather than opening a horizontal bar"
        );
        window.set_default_size(600, 420);
        let expanded = settled_when(width_state, |state| state.0 != narrower.0).await;
        let expanded_usable = usable_for();
        assert_eq!(
            expanded_usable, usable,
            "the restored window offers its first width again"
        );
        assert!(
            (expanded.0 - expanded_usable).abs() <= 2,
            "widening it again uses the wider offer: {} of {expanded_usable}",
            expanded.0
        );

        cell.buffer().set_text("");
        let shrunk = settled_when(width_state, |state| state.0 != expanded.0).await;
        assert!(
            (shrunk.0 - initial.0).abs() <= 2,
            "clearing the content shrinks the table back: {} -> {}",
            grown.0,
            shrunk.0
        );
        assert!(!shrunk.1, "the bar stays away after shrinking");

        cell.buffer()
            .set_text(&"supercalifragilisticexpialidocious".repeat(8));
        let overflow = settled_when(width_state, |state| state.1).await;
        assert!(
            overflow.1,
            "an unbreakable minimum wider than the letter opens the local scroll"
        );
        assert!(
            widget_grid(&container).expect("grid").width() > overflow.0,
            "the grid keeps the legible width beyond the visible {} px",
            overflow.0
        );
        cell.buffer().set_text("");
        let cleared = settled_when(width_state, |state| !state.1).await;
        assert!(
            !cleared.1,
            "clearing the unbreakable word retires the scroll again"
        );
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// Geometry, height and scroll: a row grows with what wraps inside
    /// its cells and shrinks back when it goes, no cell scrolls inside
    /// itself, and the paragraph after the table follows it, never a
    /// window-height away, never under the grid.
    pub async fn rows_grow_with_their_cells_and_the_next_paragraph_follows() {
        // Measures one settled state: the grid's height, the cell's
        // vertical fit, and where the paragraph after the table begins,
        // in the body's own coordinates.
        async fn measure(
            view: &gtk::TextView,
            editor: &Rc<Editor>,
            widget: &Rc<TableWidget>,
        ) -> (i32, i32, f64, f64) {
            let container = widget.container.clone();
            // A layout pass takes a frame: two equal readings only say
            // settled when whole frames fit between them, or the pair
            // can freeze mid-pass and read a stale place as final.
            let mut last = (-1, -1);
            let mut stable = 0;
            for _ in 0..150 {
                glib::timeout_future(std::time::Duration::from_millis(25)).await;
                let now = (
                    container.height(),
                    view.iter_location(&editor.buffer.end_iter()).y(),
                );
                stable = if now == last { stable + 1 } else { 0 };
                if stable >= 2 && now.0 > 0 {
                    break;
                }
                last = now;
            }
            let grid_height = container.height();
            let line = editor.buffer.line_count() - 1;
            let fin = editor.buffer.iter_at_line(line).unwrap();
            let fin_y = view.iter_location(&fin).y();
            let bottom = widget
                .container
                .compute_bounds(view)
                .map(|rect| {
                    view.window_to_buffer_coords(
                        gtk::TextWindowType::Widget,
                        rect.x() as i32,
                        (rect.y() + rect.height()) as i32,
                    )
                    .1
                })
                .unwrap_or(-1);
            let cell = widget.cells()[1][0].clone();
            let (upper, page) = cell
                .vadjustment()
                .map(|adjustment| (adjustment.upper(), adjustment.page_size()))
                .unwrap_or((-1.0, -1.0));
            (grid_height, fin_y - bottom, upper, page)
        }
        let (display, provider) = project_css();
        for width in [360, 600, 900] {
            let (view, editor, window) = project_body_window(width, 420);
            editor.insert_table(2, 2);
            let end = editor.buffer.end_iter();
            editor.buffer.place_cursor(&end);
            editor.buffer.insert_at_cursor("Fin");
            let widget = editor.tables.borrow()[0].widget.clone();
            // The empty table settles first: short rows, the paragraph close.
            let (short_height, _, _, _) = measure(&view, &editor, &widget).await;
            // Words that wrap several times over inside one cell, and a
            // long unbroken address in the other: the row grows either way.
            if let Some(buffer) = cells_text(&widget, 1, 0) {
                buffer.set_text(&"palabra larga que envuelve varias veces ".repeat(4));
            }
            if let Some(buffer) = cells_text(&widget, 1, 1) {
                buffer.set_text(
                    "https://example.com/una/direccion/bastante/larga/sin/espacios/para/nada",
                );
            }
            let (tall_height, tall_gap, upper, page) = measure(&view, &editor, &widget).await;
            // And back out when the words go.
            if let Some(buffer) = cells_text(&widget, 1, 0) {
                buffer.set_text("");
            }
            if let Some(buffer) = cells_text(&widget, 1, 1) {
                buffer.set_text("");
            }
            let (shrunk_height, shrunk_gap, _, _) = measure(&view, &editor, &widget).await;
            assert!(
                tall_height > short_height,
                "@{width}: the row grows with what wraps inside it: {short_height} -> {tall_height}"
            );
            assert!(
                upper <= page + 1.0,
                "@{width}: no scrolling inside a cell: upper {upper} page {page}"
            );
            assert!(
                (4..=32).contains(&tall_gap),
                "@{width}: the paragraph follows the grown table, gap {tall_gap}"
            );

            let (_, body_page_before) = settled(|| {
                view.vadjustment()
                    .map(|adjustment| (adjustment.upper(), adjustment.page_size()))
                    .unwrap_or((-1.0, -1.0))
            })
            .await;
            window.set_default_size(width, 100);
            let (body_upper, body_page) = settled(|| {
                view.vadjustment()
                    .map(|adjustment| (adjustment.upper(), adjustment.page_size()))
                    .unwrap_or((-1.0, -1.0))
            })
            .await;
            assert!(
                body_page < body_page_before,
                "@{width}: the shorter window really offers less height: {body_page_before} -> {body_page}"
            );
            assert!(
                body_upper > body_page + 1.0,
                "@{width}: a window shorter than the table scrolls the body: upper {body_upper} page {body_page}"
            );
            window.set_default_size(width, 420);

            assert!(
                shrunk_height <= short_height + 2,
                "@{width}: the row shrinks back when the words go: {shrunk_height} vs {short_height}"
            );
            assert!(
                (4..=32).contains(&shrunk_gap),
                "@{width}: the paragraph follows the shrunken table, gap {shrunk_gap}"
            );
            window.close();
        }
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// Geometry 3, what the body shows under a table: a capture of the
    /// view once the cells hold long content, for the reviewer's eye.
    /// The HTML being clean says nothing about what the paint leaves.
    pub async fn the_paint_under_a_table_is_reviewed() {
        let display = gtk::gdk::Display::default().unwrap();
        adw::init().expect("libadwaita starts");
        let provider = gtk::CssProvider::new();
        provider.load_from_string(include_str!("../../../data/style.css"));
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let view = super::super::body_view::BodyView::new().upcast::<gtk::TextView>();
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_top_margin(super::super::BODY_MARGIN);
        view.set_bottom_margin(super::super::BODY_MARGIN);
        view.set_left_margin(20);
        view.set_right_margin(20);
        view.set_css_classes(&["composer-body"]);
        let editor = Editor::new(&view, ComposeFormat::Rich);
        editor.fill("before the table", None, &[]);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&view));
        let window = gtk::Window::builder()
            .child(&scroll)
            .default_width(600)
            .default_height(420)
            .build();
        window.present();
        editor.insert_table(2, 2);
        let end = editor.buffer.end_iter();
        editor.buffer.place_cursor(&end);
        editor.buffer.insert_at_cursor("Fin del párrafo");
        let widget = editor.tables.borrow()[0].widget.clone();
        if let Some(buffer) = cells_text(&widget, 0, 0) {
            buffer.set_text("Encabezado con acentos y emojis \u{1f4c5}");
        }
        if let Some(buffer) = cells_text(&widget, 0, 1) {
            buffer.set_text("control derecho 42");
        }
        if let Some(buffer) = cells_text(&widget, 1, 0) {
            buffer.set_text(&"palabra larga que envuelve varias veces ".repeat(3));
        }
        if let Some(buffer) = cells_text(&widget, 1, 1) {
            buffer.set_text("marca-derecha-987654321");
        }
        let cell_text = |row, col| {
            cells_text(&widget, row, col).map(|buffer| {
                buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), true)
                    .as_str()
                    .to_owned()
            })
        };
        assert_eq!(cell_text(0, 1).as_deref(), Some("control derecho 42"));
        assert_eq!(cell_text(1, 1).as_deref(), Some("marca-derecha-987654321"));
        let container = widget.container.clone();
        let mut last = (-1, -1, -1, -1);
        let mut stable = 0;
        // The anchor's line catches up after the grid does, so only the
        // grown row with its final gap counts as settled.
        for _ in 0..150 {
            glib::timeout_future(std::time::Duration::from_millis(25)).await;
            let bottom = widget
                .container
                .compute_bounds(&view)
                .map(|rect| {
                    view.window_to_buffer_coords(
                        gtk::TextWindowType::Widget,
                        rect.x() as i32,
                        (rect.y() + rect.height()) as i32,
                    )
                    .1
                })
                .unwrap_or(-1);
            let following = view.iter_location(&editor.buffer.end_iter()).y();
            let header = widget.cells()[0]
                .iter()
                .map(|cell| cell.height())
                .max()
                .unwrap_or(0);
            let row = widget.cells()[1]
                .iter()
                .map(|cell| cell.height())
                .max()
                .unwrap_or(0);
            let now = (container.height(), following, bottom, row);
            stable = if now == last { stable + 1 } else { 0 };
            let grown = row > header + 10;
            let gap = following - bottom;
            if stable >= 2 && grown && (4..=32).contains(&gap) {
                break;
            }
            last = now;
        }
        assert!(stable >= 2, "the table's paint geometry settles");
        let header = widget.cells()[0]
            .iter()
            .map(|cell| cell.height())
            .max()
            .unwrap_or(0);
        let row = widget.cells()[1]
            .iter()
            .map(|cell| cell.height())
            .max()
            .unwrap_or(0);
        assert!(
            row > header + 10,
            "the long cell grows its row: {header} -> {row}"
        );
        let grid = widget_grid(&container).expect("the grid inside the scroller");
        let horizontal = container.hadjustment();
        assert!(
            grid.width() <= container.width() + 2,
            "the capture's table needs no sideways scroll: grid {} in {}",
            grid.width(),
            container.width()
        );
        assert!(
            horizontal.upper() <= horizontal.page_size() + 2.0,
            "the scroller agrees there is nothing hidden sideways: upper {} page {}",
            horizontal.upper(),
            horizontal.page_size()
        );
        let bottom = widget
            .container
            .compute_bounds(&view)
            .map(|rect| {
                view.window_to_buffer_coords(
                    gtk::TextWindowType::Widget,
                    rect.x() as i32,
                    (rect.y() + rect.height()) as i32,
                )
                .1
            })
            .unwrap_or(-1);
        let following = view.iter_location(&editor.buffer.end_iter()).y();
        let gap = following - bottom;
        assert!(
            gap >= 4,
            "the paragraph clears the grid and its CSS bottom margin, gap {gap}"
        );
        assert!(
            gap <= 32,
            "the paragraph follows the table rather than floating away, gap {gap}"
        );
        // The rendering itself is what is reviewed, so the capture is
        // the X server's own pixels: ImageMagick reading the root window
        // with the compositor's window up on it.
        if let Some(path) = std::env::var_os("PENGUIN_TEST_TABLE_SHOT") {
            assert!(
                std::process::Command::new("import")
                    .args(["-window", "root"])
                    .arg(path)
                    .status()
                    .expect("capture X11 table")
                    .success()
            );
        }
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// A structural column edit keeps manual proportions exact: insertion
    /// takes its uniform share, deletion renormalizes, and Undo scales only
    /// the geometry current at playback around the captured share.
    pub async fn column_structure_edits_keep_manual_proportions() {
        let (display, provider) = project_css();
        let (_view, editor, window) = project_body_window(600, 420);
        assert!(editor.insert_table(2, 3));
        let widget = editor.tables.borrow()[0].widget.clone();
        settled_when(
            || {
                widget.cells()[0]
                    .iter()
                    .map(|cell| cell.width())
                    .collect::<Vec<_>>()
            },
            |widths| widths.iter().all(|width| *width > 0),
        )
        .await;

        let keys = widget
            .column_key_controller(0)
            .expect("the first column carries a resize controller");
        assert!(press_keys(
            &keys,
            gdk::Key::Right,
            gdk::ModifierType::empty()
        ));
        let before = widget.sizing().column_shares().expect("manual shares");
        assert_eq!(before.len(), 3);

        assert!(widget.insert_column_at(1, 0));
        let after = widget.sizing().column_shares().expect("still manual");
        assert_eq!(after.len(), 4);
        assert!((after[1] - 0.25).abs() < 1e-9);
        for (index, old_index) in [(0, 0), (2, 1), (3, 2)] {
            assert!((after[index] - before[old_index] * 0.75).abs() < 1e-9);
        }

        assert!(widget.remove_column_at(1, 0));
        let removed = widget.sizing().column_shares().expect("still manual");
        assert_eq!(removed.len(), 3);
        for index in 0..3 {
            assert!((removed[index] - before[index]).abs() < 1e-9);
        }

        // Resize an unaffected pair after the deletion. Undo restores only
        // the deleted column's captured share and scales the later geometry;
        // it must not revive the whole old TableSizing.
        let keys = widget
            .column_key_controller(0)
            .expect("the first column still carries a resize controller");
        assert!(press_keys(
            &keys,
            gdk::Key::Right,
            gdk::ModifierType::empty()
        ));
        let later = widget.sizing().column_shares().expect("still manual");
        assert_ne!(later, removed);
        assert!(widget.undo_structure());
        let restored = widget.sizing().column_shares().expect("still manual");
        assert_eq!(restored.len(), 4);
        assert!((restored[1] - after[1]).abs() < 1e-9);
        for (index, old_index) in [(0, 0), (2, 1), (3, 2)] {
            assert!((restored[index] - later[old_index] * (1.0 - after[1])).abs() < 1e-9);
        }
        assert!(widget.redo_structure());
        let again = widget.sizing().column_shares().expect("still manual");
        assert_eq!(again.len(), 3);
        for index in 0..3 {
            assert!((again[index] - later[index]).abs() < 1e-9);
        }
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// Empty rows and columns never bring scrollbars by themselves: only
    /// illegible content minimums may open the table's exceptional bar.
    pub async fn structure_edits_do_not_add_scrollbars_by_themselves() {
        let (display, provider) = project_css();
        let (_view, editor, window) = project_body_window(800, 420);
        assert!(editor.insert_table(2, 2));
        let widget = editor.tables.borrow()[0].widget.clone();
        let container = widget.container.clone();
        settled_when(
            || {
                widget.cells()[0]
                    .iter()
                    .map(|cell| cell.width())
                    .collect::<Vec<_>>()
            },
            |widths| widths.iter().all(|width| *width > 0),
        )
        .await;
        let before =
            settled(|| (container.hscrollbar_policy(), container.vscrollbar_policy())).await;

        assert!(widget.insert_row_at(1, 0));
        assert!(widget.insert_column_at(1, 0));
        let inserted =
            settled(|| (container.hscrollbar_policy(), container.vscrollbar_policy())).await;
        assert_eq!(inserted, before, "empty insertion keeps the policies");

        assert!(widget.remove_column_at(1, 0));
        assert!(widget.remove_row_at(1, 0));
        let removed =
            settled(|| (container.hscrollbar_policy(), container.vscrollbar_policy())).await;
        assert_eq!(removed, before, "empty deletion keeps the policies");
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// A structural row edit keeps writing focus on the logical cell it
    /// touched, while Undo restores only the removed row's manual height.
    pub async fn row_structure_edits_move_focus_and_keep_row_geometry() {
        let (view, editor) = opened("");
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&view));
        let window = gtk::Window::builder()
            .child(&scroll)
            .default_width(600)
            .default_height(420)
            .build();
        window.present();
        assert!(editor.insert_table(3, 2));
        let widget = editor.tables.borrow()[0].widget.clone();
        let focused = |row: usize, col: usize| {
            let cells = widget.cells();
            focuses(&window, cells[row][col].upcast_ref())
        };
        assert!(settled_when(|| focused(0, 0), |yes| *yes).await);
        widget.cells()[1][1].grab_focus();
        assert!(settled_when(|| focused(1, 1), |yes| *yes).await);

        assert!(widget.insert_row_at(2, 1));
        assert!(
            settled_when(|| focused(2, 1), |yes| *yes).await,
            "the inserted row takes focus at its source column"
        );
        let row_keys = widget
            .row_key_controller(2)
            .expect("the inserted row carries a resize controller");
        assert!(press_keys(
            &row_keys,
            gdk::Key::Down,
            gdk::ModifierType::empty()
        ));
        let manual = widget.sizing().row_minimum(2);
        assert!(manual > 0);
        assert!(widget.remove_row_at(2, 1));
        assert!(
            settled_when(|| focused(2.min(widget.row_count() - 1), 1), |yes| *yes).await,
            "the row below the removed one takes focus"
        );

        // Resize an unaffected row after the deletion; Undo must not put
        // back the whole old geometry and erase that later resize.
        let first_row_keys = widget
            .row_key_controller(0)
            .expect("the first row carries a resize controller");
        assert!(press_keys(
            &first_row_keys,
            gdk::Key::Down,
            gdk::ModifierType::empty()
        ));
        let other_manual = widget.sizing().row_minimum(0);
        assert!(other_manual > 0);
        assert!(widget.undo_structure());
        assert!(
            settled_when(|| focused(2, 1), |yes| *yes).await,
            "the restored row takes focus back"
        );
        assert_eq!(widget.sizing().row_minimum(2), manual);
        assert_eq!(widget.sizing().row_minimum(0), other_manual);
        assert!(widget.redo_structure());
        assert!(
            settled_when(|| focused(2.min(widget.row_count() - 1), 1), |yes| *yes).await,
            "the row below the redone removal takes focus"
        );
        assert_eq!(widget.row_count(), 3);
        window.close();
    }

    /// Waits for a GTK condition without freezing on one frame's layout.
    async fn wait_until(mut ready: impl FnMut() -> bool) -> bool {
        for _ in 0..120 {
            if ready() {
                return true;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        false
    }

    /// Lets GTK's multi-press counting of the click before die of old
    /// age, so the next real click is genuinely n_press 1 rather than a
    /// repeat of the previous sequence. 500 ms covers the default
    /// gtk-double-click-time of 400 ms with margin.
    async fn wait_out_double_click_window() {
        glib::timeout_future(std::time::Duration::from_millis(500)).await;
    }

    /// The menu popovers directly parented to `parent`.
    fn popovers_parented_to(parent: &gtk::Widget) -> Vec<gtk::PopoverMenu> {
        let mut out = Vec::new();
        let mut child = parent.first_child();
        while let Some(widget) = child {
            if let Some(popover) = widget.downcast_ref::<gtk::PopoverMenu>() {
                out.push(popover.clone());
            }
            child = widget.next_sibling();
        }
        out
    }

    fn visible_body_menu(body: &gtk::TextView) -> Option<gtk::PopoverMenu> {
        popovers_parented_to(body.upcast_ref())
            .into_iter()
            .find(|popover| popover.is_visible())
    }

    /// The emoji choosers directly parented to `parent`.
    fn emoji_choosers_parented_to(parent: &gtk::Widget) -> Vec<gtk::EmojiChooser> {
        let mut out = Vec::new();
        let mut child = parent.first_child();
        while let Some(widget) = child {
            if let Some(chooser) = widget.downcast_ref::<gtk::EmojiChooser>() {
                out.push(chooser.clone());
            }
            child = widget.next_sibling();
        }
        out
    }

    fn visible_body_chooser(body: &gtk::TextView) -> Option<gtk::EmojiChooser> {
        emoji_choosers_parented_to(body.upcast_ref())
            .into_iter()
            .find(|chooser| chooser.is_visible())
    }

    fn widget_bounds_in(
        widget: &impl IsA<gtk::Widget>,
        parent: &impl IsA<gtk::Widget>,
    ) -> Option<gdk::Rectangle> {
        let origin = widget.compute_point(parent, &gtk::graphene::Point::new(0.0, 0.0))?;
        Some(gdk::Rectangle::new(
            origin.x().round() as i32,
            origin.y().round() as i32,
            widget.as_ref().width(),
            widget.as_ref().height(),
        ))
    }

    fn assert_menu_points_inside_cell(
        body: &gtk::TextView,
        cell: &gtk::TextView,
        popover: &impl IsA<gtk::Popover>,
    ) {
        let (has_point, pointing) = popover.as_ref().pointing_to();
        assert!(has_point, "the menu carries a pointing rectangle");
        let bounds = widget_bounds_in(cell, body).expect("the cell transforms to the body");
        assert!(
            pointing.x() >= bounds.x()
                && pointing.x() < bounds.x() + bounds.width()
                && pointing.y() >= bounds.y()
                && pointing.y() < bounds.y() + bounds.height(),
            "pointing {:?} is outside the cell's body bounds {:?}",
            (
                pointing.x(),
                pointing.y(),
                pointing.width(),
                pointing.height()
            ),
            (bounds.x(), bounds.y(), bounds.width(), bounds.height())
        );
    }

    fn menu_button_states_under(widget: &gtk::Widget, out: &mut Vec<(String, bool)>) {
        let mut child = widget.first_child();
        while let Some(item) = child {
            if item.type_().name() == "GtkModelButton" {
                let text = item.property::<Option<String>>("text").unwrap_or_default();
                out.push((text, item.is_sensitive()));
            }
            menu_button_states_under(&item, out);
            child = item.next_sibling();
        }
    }

    fn menu_button_states(popover: &gtk::PopoverMenu) -> Vec<(String, bool)> {
        let mut out = Vec::new();
        menu_button_states_under(popover.upcast_ref(), &mut out);
        out
    }

    /// The middle of `cell` in the one X11 window's screen coordinates.
    fn cell_middle_in_window(window: &gtk::Window, cell: &gtk::TextView) -> (i32, i32) {
        let middle =
            gtk::graphene::Point::new(cell.width() as f32 / 2.0, cell.height() as f32 / 2.0);
        let point = cell
            .compute_point(window, &middle)
            .expect("the cell has a position in the window");
        (point.x().round() as i32, point.y().round() as i32)
    }

    /// Sends a real right click to `cell` and waits for the body-parented
    /// menu. None means either targeting or presentation never happened.
    async fn open_menu_with_right_click(
        body: &gtk::TextView,
        window: &gtk::Window,
        widget: &Rc<TableWidget>,
        cell: &gtk::TextView,
    ) -> Option<gtk::PopoverMenu> {
        let (x, y) = cell_middle_in_window(window, cell);
        xtest_right_click(x, y);
        if !wait_until(|| widget.menu_target_is_for_test(cell)).await {
            return None;
        }
        if !wait_until(|| visible_body_menu(body).is_some()).await {
            return None;
        }
        visible_body_menu(body)
    }

    /// One composer window with a positioned table of identifiable cells.
    /// The mount grabs the first cell once the loop first breathes, so the
    /// window answers with that one-shot spent and the cells mapped: a grab
    /// the test then asks for is neither undone nor a no-op.
    async fn menu_table_window() -> (gtk::TextView, Rc<Editor>, gtk::Window, Rc<TableWidget>) {
        let (view, editor) = opened("");
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&view));
        let window = gtk::Window::builder()
            .child(&scroll)
            .default_width(600)
            .default_height(420)
            .build();
        window.present();
        assert!(editor.insert_table(2, 2));
        let widget = editor.tables.borrow()[0].widget.clone();
        fill_positions(&widget);
        let mut mapped = false;
        for _ in 0..200 {
            if widget.cells()[0][0].width() > 0 {
                mapped = true;
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(mapped, "the cells are laid out");
        after_idle().await;
        after_idle().await;
        (view, editor, window, widget)
    }

    /// One window with two mounted tables, both laid out for real input.
    async fn two_menu_table_window() -> (
        gtk::TextView,
        Rc<Editor>,
        gtk::Window,
        Rc<TableWidget>,
        Rc<TableWidget>,
    ) {
        let (view, editor) = opened("");
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&view));
        let window = gtk::Window::builder()
            .child(&scroll)
            .default_width(600)
            .default_height(420)
            .build();
        window.present();
        assert!(editor.insert_table(2, 2));
        assert!(editor.insert_table(2, 2));
        let (first, second) = {
            let tables = editor.tables.borrow();
            (tables[0].widget.clone(), tables[1].widget.clone())
        };
        fill_positions(&first);
        for (row, line) in second.cells().iter().enumerate() {
            for (col, cell) in line.iter().enumerate() {
                cell.buffer().set_text(&format!("s{row}c{col}"));
            }
        }
        assert!(
            wait_until(|| { first.cells()[0][0].width() > 0 && second.cells()[0][0].width() > 0 })
                .await,
            "both tables are laid out"
        );
        after_idle().await;
        after_idle().await;
        (view, editor, window, first, second)
    }

    async fn assert_focus_lands(
        window: &gtk::Window,
        widget: &Rc<TableWidget>,
        row: usize,
        col: usize,
    ) {
        assert!(
            settled_when(
                || focuses(window, widget.cells()[row][col].upcast_ref()),
                |yes| *yes
            )
            .await,
            "focus lands in cell {row},{col}"
        );
    }

    /// The menu's insertions and deletions act on the cell they were
    /// offered from, and one empty round trip reads back as the start.
    pub async fn table_menu_actions_insert_and_delete_at_the_focused_cell() {
        let (_view, _editor, window, widget) = menu_table_window().await;
        let start = widget.data();
        let focused = |row: usize, col: usize| widget.cells()[row][col].clone();

        let cell = focused(0, 1);
        cell.grab_focus();
        assert_focus_lands(&window, &widget, 0, 1).await;
        widget.offer_structure_menu(&cell);
        cell.activate_action("table.insert-row-below", None)
            .expect("insert-row-below activates");
        assert_eq!((widget.row_count(), widget.column_count()), (3, 2));
        assert!(
            widget.cells()[1]
                .iter()
                .all(|cell| cell_text(cell).is_empty()),
            "the inserted row is empty"
        );
        assert_eq!(cell_text(&widget.cells()[2][0]), "r1c0");
        assert_eq!(cell_text(&widget.cells()[2][1]), "r1c1");
        assert_focus_lands(&window, &widget, 1, 1).await;

        let cell = focused(1, 1);
        widget.offer_structure_menu(&cell);
        cell.activate_action("table.insert-column-after", None)
            .expect("insert-column-after activates");
        assert_eq!((widget.row_count(), widget.column_count()), (3, 3));
        assert_focus_lands(&window, &widget, 1, 2).await;

        let cell = focused(1, 2);
        widget.offer_structure_menu(&cell);
        cell.activate_action("table.delete-row", None)
            .expect("delete-row activates");
        assert_eq!((widget.row_count(), widget.column_count()), (2, 3));
        assert_focus_lands(&window, &widget, 1, 2).await;

        let cell = focused(1, 2);
        widget.offer_structure_menu(&cell);
        cell.activate_action("table.delete-column", None)
            .expect("delete-column activates");
        assert_eq!((widget.row_count(), widget.column_count()), (2, 2));
        assert_eq!(widget.data(), start, "the empty round trip reads back");
        window.close();
    }

    /// The mirror image: inserting above and before keeps the focus in
    /// the new row and column, and deleting them again reads back exact.
    pub async fn table_menu_actions_insert_above_and_before_at_the_focused_cell() {
        let (_view, _editor, window, widget) = menu_table_window().await;
        let start = widget.data();
        let focused = |row: usize, col: usize| widget.cells()[row][col].clone();

        let cell = focused(1, 1);
        cell.grab_focus();
        assert_focus_lands(&window, &widget, 1, 1).await;
        widget.offer_structure_menu(&cell);
        cell.activate_action("table.insert-row-above", None)
            .expect("insert-row-above activates");
        assert_eq!((widget.row_count(), widget.column_count()), (3, 2));
        assert!(
            widget.cells()[1]
                .iter()
                .all(|cell| cell_text(cell).is_empty()),
            "the inserted row is empty"
        );
        assert_eq!(cell_text(&widget.cells()[2][0]), "r1c0");
        assert_eq!(cell_text(&widget.cells()[2][1]), "r1c1");
        assert_focus_lands(&window, &widget, 1, 1).await;

        let cell = focused(1, 1);
        widget.offer_structure_menu(&cell);
        cell.activate_action("table.insert-column-before", None)
            .expect("insert-column-before activates");
        assert_eq!((widget.row_count(), widget.column_count()), (3, 3));
        assert!(
            widget
                .cells()
                .iter()
                .all(|line| cell_text(&line[1]).is_empty()),
            "the inserted column is empty"
        );
        assert_eq!(cell_text(&widget.cells()[0][2]), "r0c1");
        assert_eq!(cell_text(&widget.cells()[2][2]), "r1c1");
        assert_focus_lands(&window, &widget, 1, 1).await;

        let cell = focused(1, 1);
        widget.offer_structure_menu(&cell);
        cell.activate_action("table.delete-row", None)
            .expect("delete-row activates");
        assert_eq!((widget.row_count(), widget.column_count()), (2, 3));
        assert_focus_lands(&window, &widget, 1, 1).await;

        let cell = focused(1, 1);
        widget.offer_structure_menu(&cell);
        cell.activate_action("table.delete-column", None)
            .expect("delete-column activates");
        assert_eq!((widget.row_count(), widget.column_count()), (2, 2));
        assert_eq!(widget.data(), start, "the empty round trip reads back");
        window.close();
    }

    /// A real right click inside a cell aims the structure actions at that
    /// cell: the insertion lands below its row, not the focused one's.
    pub async fn a_right_click_chooses_the_cell_under_the_pointer() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (_view, _editor, window, widget) = menu_table_window().await;
        let target = widget.cells()[1][1].clone();
        assert!(
            target.width() > 0 && target.height() > 0,
            "the cell is laid out"
        );
        // The middle of the cell, away from every resize divider.
        let middle =
            gtk::graphene::Point::new(target.width() as f32 / 2.0, target.height() as f32 / 2.0);
        let point = target
            .compute_point(&window, &middle)
            .expect("the cell has a position in the window");
        // The hidden X server has no window manager, so widget coordinates
        // in the one presented window are screen coordinates.
        xtest_right_click(point.x().round() as i32, point.y().round() as i32);
        let mut aimed = false;
        for _ in 0..100 {
            if widget.menu_target_is_for_test(&target) {
                aimed = true;
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(aimed, "the right click aims the menu at the clicked cell");
        // Escape closes the native menu the click opened.
        xtest_type(0xff1b);
        for _ in 0..20 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        widget.cells()[0][0]
            .activate_action("table.insert-row-below", None)
            .expect("insert-row-below activates");
        assert_eq!((widget.row_count(), widget.column_count()), (3, 2));
        let cells = widget.cells();
        assert_eq!(cell_text(&cells[0][0]), "r0c0");
        assert_eq!(
            cell_text(&cells[1][0]),
            "r1c0",
            "the clicked cell's row keeps its text"
        );
        assert!(
            cells[2].iter().all(|cell| cell_text(cell).is_empty()),
            "the new row landed below the clicked cell's row"
        );
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// A real right click opens a menu the writer can actually use on X11:
    /// visible, parented outside the embedded cell, pointed at that cell,
    /// and gone on Escape without the focus leaving the table.
    pub async fn a_right_click_keeps_the_cell_menu_visible_on_x11() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, _editor, window, widget) = menu_table_window().await;
        let target = widget.cells()[1][1].clone();
        let popover = open_menu_with_right_click(&view, &window, &widget, &target)
            .await
            .expect("the right click keeps a body-parented menu visible");
        assert!(
            popovers_parented_to(target.upcast_ref()).is_empty(),
            "GTK's embedded-cell menu was not suppressed"
        );
        assert_menu_points_inside_cell(&view, &target, &popover);

        xtest_type(0xff1b);
        assert!(
            wait_until(|| !popover.is_visible()).await,
            "Escape closes the menu"
        );
        assert_focus_lands(&window, &widget, 1, 1).await;
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// A real Shift+F10 opens the same visible menu on X11, positioned
    /// inside the focused cell rather than over the whole composer body.
    pub async fn shift_f10_keeps_the_cell_menu_visible_on_x11() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, _editor, window, widget) = menu_table_window().await;
        let target = widget.cells()[0][1].clone();
        let (x, y) = cell_middle_in_window(&window, &target);
        xtest_click(x, y);
        assert_focus_lands(&window, &widget, 0, 1).await;

        xtest_shift_f10();
        assert!(
            wait_until(|| widget.menu_target_is_for_test(&target)).await,
            "Shift+F10 aims the menu at the focused cell"
        );
        assert!(
            wait_until(|| visible_body_menu(&view).is_some()).await,
            "Shift+F10 keeps a body-parented menu visible"
        );
        let popover = visible_body_menu(&view).expect("the menu is present");
        assert!(
            popovers_parented_to(target.upcast_ref()).is_empty(),
            "GTK's embedded-cell menu was not suppressed"
        );
        assert_menu_points_inside_cell(&view, &target, &popover);

        xtest_type(0xff1b);
        assert!(
            wait_until(|| !popover.is_visible()).await,
            "Escape closes the menu"
        );
        assert_focus_lands(&window, &widget, 0, 1).await;
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// The standard Select All row is proxied to the cell the menu belongs
    /// to, never to the composer body or to another cell of the table.
    pub async fn the_menu_select_all_proxy_stays_in_the_target_cell() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, _editor, window, widget) = menu_table_window().await;
        let target = widget.cells()[1][1].clone();
        let other = widget.cells()[0][1].clone();
        let popover = open_menu_with_right_click(&view, &window, &widget, &target)
            .await
            .expect("the right click keeps a body-parented menu visible");

        popover
            .activate_action("cell.select-all", None)
            .expect("the proxied Select All activates");
        let buffer = target.buffer();
        let (start, end) = buffer
            .selection_bounds()
            .expect("the target cell has a selection");
        assert_eq!(buffer.slice(&start, &end, true), "r1c1");
        assert!(
            !other.buffer().has_selection(),
            "another cell carries no selection"
        );
        assert!(
            !view.buffer().has_selection(),
            "the composer body carries no selection"
        );
        popover.popdown();
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// Cut and Copy follow the target cell's selection: both rows are
    /// insensitive without one and become sensitive once the cell has one.
    pub async fn the_menu_marks_cut_and_copy_by_the_selection() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, _editor, window, widget) = menu_table_window().await;
        let target = widget.cells()[1][1].clone();
        let popover = open_menu_with_right_click(&view, &window, &widget, &target)
            .await
            .expect("the right click keeps a body-parented menu visible");
        assert!(
            wait_until(|| menu_button_states(&popover).len() == 14).await,
            "the standard and structural rows are all built"
        );
        let states = menu_button_states(&popover);
        assert!(!states[0].1, "Cut starts insensitive without a selection");
        assert!(!states[1].1, "Copy starts insensitive without a selection");
        popover.popdown();
        assert!(
            wait_until(|| !popover.is_visible()).await,
            "the first menu finishes closing"
        );

        let buffer = target.buffer();
        buffer.select_range(&buffer.start_iter(), &buffer.end_iter());
        let other = widget.cells()[0][0].clone();
        other.grab_focus();
        assert_focus_lands(&window, &widget, 0, 0).await;
        // GTK answers a repeat press of one sequence with no menu at all,
        // so the reopening click must be a sequence of its own.
        wait_out_double_click_window().await;
        let popover = open_menu_with_right_click(&view, &window, &widget, &target)
            .await
            .expect("the menu opens again over the selected cell");
        assert!(
            wait_until(|| menu_button_states(&popover).len() == 14).await,
            "the rows build again"
        );
        let states = menu_button_states(&popover);
        assert!(states[0].1, "Cut is sensitive with a selection");
        assert!(states[1].1, "Copy is sensitive with a selection");
        popover.popdown();
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// The menu's Undo and Redo rows speak for the cell's text and nothing
    /// else, exactly as GTK's native rows do: a paste still flattening
    /// materializes before the undo, the local history is spent in order,
    /// and an empty one is a no-op. Structural history answers Ctrl+Z
    /// only, never a menu row labeled Undo. Once the target's row is gone,
    /// a proxy aimed at it selects nothing anywhere: not the removed cell,
    /// not whichever cell inherited its index, not the body.
    pub async fn the_menu_undo_and_redo_stay_textual() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, _editor, window, widget) = menu_table_window().await;
        assert!(widget.insert_row_at(1, 0));
        let target = widget.cells()[1][0].clone();
        type_in_cell(&target, "typed");
        assert!(
            wait_until(|| target.width() > 0).await,
            "the inserted cell is laid out"
        );
        let popover = open_menu_with_right_click(&view, &window, &widget, &target)
            .await
            .expect("the right click keeps a body-parented menu visible");

        // The paste carries a newline, so it waits pending as a flattening
        // mark: no idle turn runs before the activation, and the undo must
        // materialize it first; otherwise it would undo the typing beneath
        // a paste that has not even landed.
        target.buffer().insert_at_cursor("one\ntwo");
        popover
            .activate_action("cell.undo", None)
            .expect("the proxied Undo activates");
        assert_eq!(
            cell_text(&target),
            "typed",
            "the flushed paste is the first thing undone"
        );
        assert_eq!(widget.row_count(), 3, "no structure moves");

        popover
            .activate_action("cell.undo", None)
            .expect("the proxied Undo activates again");
        assert_eq!(cell_text(&target), "", "the typing is undone next");
        assert_eq!(widget.row_count(), 3, "the inserted row still remains");

        popover
            .activate_action("cell.undo", None)
            .expect("the proxied Undo activates once more");
        assert_eq!(
            widget.row_count(),
            3,
            "an empty local history never reaches structural Undo"
        );

        popover
            .activate_action("cell.redo", None)
            .expect("the proxied Redo activates");
        assert_eq!(cell_text(&target), "typed", "Redo is textual too");
        assert_eq!(widget.row_count(), 3, "structure never moves either way");

        popover
            .activate_action("table.delete-row", None)
            .expect("the structural row activates");
        assert_eq!(widget.row_count(), 2, "the target's row is gone");
        popover
            .activate_action("cell.select-all", None)
            .expect("the stale proxy activation reaches the action");
        assert!(
            !target.buffer().has_selection(),
            "a removed cell's proxy edits nothing"
        );
        for line in widget.cells().iter() {
            for cell in line {
                assert!(
                    !cell.buffer().has_selection(),
                    "no surviving cell is selected by the stale activation"
                );
            }
        }
        assert!(
            !view.buffer().has_selection(),
            "the body is not selected either"
        );
        popover.popdown();
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// Insert Emoji cannot borrow GTK's class action on X11: the chooser
    /// it opens is parented to the embedded cell and dies with the menu's
    /// own defect. The manual one is parented to the body, stays visible,
    /// points inside the cell, and its pick lands in the target cell as
    /// one user action that replaces the selection the way GTK does.
    pub async fn the_menu_insert_emoji_presents_a_body_parented_chooser_on_x11() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, _editor, window, widget) = menu_table_window().await;
        let target = widget.cells()[1][1].clone();
        let popover = open_menu_with_right_click(&view, &window, &widget, &target)
            .await
            .expect("the right click keeps a body-parented menu visible");

        popover
            .activate_action("cell.insert-emoji", None)
            .expect("the emoji row activates");
        assert!(
            wait_until(|| visible_body_chooser(&view).is_some()).await,
            "the emoji chooser stays visible on X11"
        );
        let chooser = visible_body_chooser(&view).expect("the chooser is present");
        assert!(
            emoji_choosers_parented_to(target.upcast_ref()).is_empty(),
            "GTK's embedded-cell chooser was not used"
        );
        assert_menu_points_inside_cell(&view, &target, &chooser);

        let buffer = target.buffer();
        buffer.place_cursor(&buffer.end_iter());
        chooser.emit_by_name::<()>("emoji-picked", &[&"🐧"]);
        assert_eq!(
            cell_text(&target),
            "r1c1🐧",
            "the picked emoji lands at the target cell's cursor"
        );
        buffer.select_range(&buffer.start_iter(), &buffer.end_iter());
        chooser.emit_by_name::<()>("emoji-picked", &[&"🦀"]);
        assert_eq!(
            cell_text(&target),
            "🦀",
            "the pick replaces the selection the way GTK does"
        );
        assert!(
            !view.buffer().has_selection(),
            "the body is never part of the insertion"
        );
        chooser.popdown();
        popover.popdown();
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// Ctrl+. and Ctrl+; are GTK's own emoji keybindings, answered
    /// natively with a chooser parented to the embedded cell, the popup
    /// X11 cannot keep. The cell answers them with the body-parented one
    /// itself; the emission drives the controller because the key needs
    /// no pointer to be real.
    pub async fn ctrl_period_presents_the_body_parented_chooser_on_x11() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, _editor, window, widget) = menu_table_window().await;
        let target = widget.cells()[1][1].clone();
        target.grab_focus();
        let keys = key_controller(&target);

        assert!(
            press_keys(&keys, gdk::Key::period, gdk::ModifierType::CONTROL_MASK),
            "Ctrl+. is spent on the cell's own answer"
        );
        assert!(
            wait_until(|| visible_body_chooser(&view).is_some()).await,
            "Ctrl+. presents the body-parented chooser"
        );
        assert!(
            emoji_choosers_parented_to(target.upcast_ref()).is_empty(),
            "GTK's embedded-cell chooser was not used"
        );
        if let Some(chooser) = visible_body_chooser(&view) {
            chooser.popdown();
        }
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// The same keys in a cell that may not take emoji answer nothing at
    /// all: GTK enables insert-emoji only in editable views without the
    /// no-emoji hint, so the manual interception must not present where
    /// GTK would present nothing, yet the key is still spent, the way
    /// the native binding is spent whenever its trigger matches. The
    /// closing control proves the window can show a chooser at all, so
    /// the absences above are the gate's work and not a broken rig.
    pub async fn ctrl_period_in_a_cell_without_emoji_presents_no_chooser() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, _editor, window, widget) = menu_table_window().await;
        let target = widget.cells()[1][1].clone();
        target.grab_focus();
        let keys = key_controller(&target);

        target.set_editable(false);
        assert!(
            press_keys(&keys, gdk::Key::period, gdk::ModifierType::CONTROL_MASK),
            "Ctrl+. is spent even with nothing to answer"
        );
        assert!(
            !wait_until(|| visible_body_chooser(&view).is_some()).await,
            "a non-editable cell's Ctrl+. presents no chooser"
        );

        target.set_editable(true);
        target.set_input_hints(gtk::InputHints::NO_EMOJI);
        assert!(
            press_keys(&keys, gdk::Key::semicolon, gdk::ModifierType::CONTROL_MASK),
            "Ctrl+; is spent even with nothing to answer"
        );
        assert!(
            !wait_until(|| visible_body_chooser(&view).is_some()).await,
            "a no-emoji cell's Ctrl+; presents no chooser"
        );

        target.set_input_hints(gtk::InputHints::empty());
        assert!(
            press_keys(&keys, gdk::Key::period, gdk::ModifierType::CONTROL_MASK),
            "the control key is spent as well"
        );
        assert!(
            wait_until(|| visible_body_chooser(&view).is_some()).await,
            "the editable no-hints cell answers again, so the rig can show a chooser"
        );
        if let Some(chooser) = visible_body_chooser(&view) {
            chooser.popdown();
        }
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// The manual popups are parented to the body, and GTK's popdown moves
    /// focus to that parent: after a standard editing row fires, the live
    /// target cell must hold the focus again, or the next keystroke types
    /// into the body while the cell still shows its selection.
    pub async fn standard_menu_rows_return_focus_to_the_target_cell() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, _editor, window, widget) = menu_table_window().await;
        let target = widget.cells()[1][1].clone();
        let popover = open_menu_with_right_click(&view, &window, &widget, &target)
            .await
            .expect("the right click keeps a body-parented menu visible");

        popover
            .activate_action("cell.select-all", None)
            .expect("the proxied Select All activates");
        assert!(
            target.buffer().has_selection(),
            "select-all did its work in the target cell"
        );
        assert_focus_lands(&window, &widget, 1, 1).await;

        // Focus stranded in the body lands real typing there while the
        // cell keeps showing its selection. Typing one letter must
        // replace the cell's selection.
        xtest_type(u32::from(b'z'));
        assert!(
            wait_until(|| cell_text(&target) == "z").await,
            "the typed letter replaces the selection in the target cell"
        );
        assert!(
            !view
                .buffer()
                .text(&view.buffer().start_iter(), &view.buffer().end_iter(), true)
                .contains('z'),
            "nothing typed into the composer body"
        );

        // One history row stands for the rest of the proxy family, offered
        // from a freshly opened menu so its sensitivity answers the typing
        // above and GTK lets the activation through at all.
        popover.popdown();
        assert!(
            wait_until(|| !popover.is_visible()).await,
            "the first menu finishes closing"
        );
        wait_out_double_click_window().await;
        let popover = open_menu_with_right_click(&view, &window, &widget, &target)
            .await
            .expect("the menu opens again for the undo row");
        popover
            .activate_action("cell.undo", None)
            .expect("the proxied Undo activates");
        assert_ne!(cell_text(&target), "z", "the undo activation really fired");
        assert_focus_lands(&window, &widget, 1, 1).await;

        popover.popdown();
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// Cancelling the emoji chooser with Escape is the keyboard-cancel
    /// path: the chooser closes and the cell it was opened for keeps the
    /// keyboard, instead of focus cascading to the body the chooser is
    /// parented to. The real key drives the whole path, because whoever
    /// holds it when Escape arrives, the chooser's focus or the cell,
    /// decides which controller answers.
    pub async fn the_chooser_escape_returns_focus_to_the_target_cell() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, _editor, window, widget) = menu_table_window().await;
        let target = widget.cells()[1][1].clone();
        let popover = open_menu_with_right_click(&view, &window, &widget, &target)
            .await
            .expect("the right click keeps a body-parented menu visible");
        popover
            .activate_action("cell.insert-emoji", None)
            .expect("the emoji row activates");
        assert!(
            wait_until(|| visible_body_chooser(&view).is_some()).await,
            "the chooser is visible"
        );
        let chooser = visible_body_chooser(&view).expect("the chooser is present");

        xtest_type(0xff1b);
        assert!(
            wait_until(|| !chooser.is_visible()).await,
            "Escape closes the chooser"
        );
        assert_focus_lands(&window, &widget, 1, 1).await;

        popover.popdown();
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// GTK gates both the sensitivity of text.undo/text.redo and their
    /// activation on the view being editable; the proxy rows mirror that
    /// exactly, even though the composer's cells are normally editable.
    pub async fn the_menu_history_rows_respect_editable() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, _editor, window, widget) = menu_table_window().await;
        let target = widget.cells()[1][1].clone();
        type_in_cell(&target, "typed");
        assert!(target.buffer().can_undo(), "the cell carries local history");

        let popover = open_menu_with_right_click(&view, &window, &widget, &target)
            .await
            .expect("the right click keeps a body-parented menu visible");
        assert!(
            wait_until(|| menu_button_states(&popover).len() >= 6).await,
            "the menu rows are built"
        );
        let states = menu_button_states(&popover);
        assert!(states[4].1, "Undo is sensitive in the editable cell");
        // The sensitivity GTK drew the row with goes stale on purpose:
        // the cell turns non-editable while the menu still stands, so the
        // activation below reaches the handler, which a disabled action
        // would never do, and only the guard inside can refuse it.
        target.set_editable(false);
        popover
            .activate_action("cell.undo", None)
            .expect("the proxy activation is attempted");
        assert_eq!(
            cell_text(&target),
            "r1c1typed",
            "a non-editable cell's Undo activates nothing"
        );
        // The refresh after every activation recomputes with the editable
        // bit, the way GTK's own sensitivity notify does.
        assert!(
            wait_until(|| !menu_button_states(&popover)[4].1).await,
            "Undo turns insensitive once the cell is not editable"
        );
        assert!(
            wait_until(|| !menu_button_states(&popover)[5].1).await,
            "Redo turns insensitive once the cell is not editable"
        );
        popover.popdown();
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// Lock modifiers are not accelerators on the close paths either:
    /// Escape with Caps Lock active still spends itself on closing the
    /// menu, whether the key lands in the cell or in the popover. The
    /// emission drives the controllers directly because XTest cannot hold
    /// a lock modifier without leaking it into the rest of the harness.
    pub async fn escape_with_lock_modifiers_still_closes_the_menu() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, _editor, window, widget) = menu_table_window().await;
        let target = widget.cells()[1][1].clone();
        let caps = gdk::ModifierType::LOCK_MASK;

        let popover = open_menu_with_right_click(&view, &window, &widget, &target)
            .await
            .expect("the right click keeps a body-parented menu visible");
        let keys = key_controller(&target);
        assert!(
            press_keys(&keys, gdk::Key::Escape, caps),
            "the cell's Escape handler spends itself on the menu despite Caps Lock"
        );
        assert!(
            wait_until(|| !popover.is_visible()).await,
            "Escape with Caps Lock closes the menu"
        );

        // A repeat press of the first click's sequence is no menu trigger
        // in GTK; the reopening click waits its counting out so it is
        // genuinely n_press 1 of a new sequence.
        wait_out_double_click_window().await;
        let popover = open_menu_with_right_click(&view, &window, &widget, &target)
            .await
            .expect("the menu opens again");
        let popover_keys = key_controller(&popover);
        assert!(
            press_keys(&popover_keys, gdk::Key::Escape, caps),
            "the popover's Escape handler answers despite Caps Lock"
        );
        assert!(
            wait_until(|| !popover.is_visible()).await,
            "the popover closes through its own controller too"
        );
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// GTK itself only presents on the first press of a click sequence:
    /// the repeat press of a rapid double right click must neither move
    /// nor reopen the menu. It is only claimed, so the native popover
    /// this backend cannot keep open never fires either.
    pub async fn a_double_right_click_presents_the_menu_only_once() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, _editor, window, widget) = menu_table_window().await;
        let target = widget.cells()[1][1].clone();
        let (x, y) = cell_middle_in_window(&window, &target);
        // The repeat press lands three pixels above the first: within the
        // double-click distance, so it is the same sequence with n_press
        // 2, and above the popover that opens downward from the click, so
        // it really reaches the cell instead of the menu's own window.
        xtest_double_right_click(x, y, x, y - 3);
        assert!(
            wait_until(|| visible_body_menu(&view).is_some()).await,
            "the first click keeps a body-parented menu visible"
        );
        let popover = visible_body_menu(&view).expect("the menu is present");
        assert!(
            popovers_parented_to(target.upcast_ref()).is_empty(),
            "GTK's embedded-cell menu was not opened by the repeat press"
        );
        let body_origin = view
            .compute_point(&window, &gtk::graphene::Point::new(0.0, 0.0))
            .expect("the body has a position in the window");
        let (has_point, pointing) = popover.pointing_to();
        assert!(has_point, "the menu carries a pointing rectangle");
        assert!(
            (pointing.x() - (x - body_origin.x().round() as i32)).abs() <= 1
                && (pointing.y() - (y - body_origin.y().round() as i32)).abs() <= 1,
            "the repeat press must not move the menu: pointing {:?} is not the first click",
            (pointing.x(), pointing.y())
        );
        // The repeat press is behind the first in the server's queue by
        // the time the helper returns; two idle turns are the certainty
        // it has been answered before the counting happens.
        after_idle().await;
        after_idle().await;
        assert_eq!(
            widget.x11_present_count(),
            1,
            "the repeat press is the same sequence's n_press 2, never a new presentation"
        );
        popover.popdown();
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// Logical deletion cannot wait for Drop: a focus target can keep the
    /// table object alive after its anchor dies, so prune itself releases
    /// both popups. This test never lets go of the table: if the release
    /// happened only in Drop, nothing here would ever unparent.
    pub async fn prune_releases_the_popups_while_the_table_lives() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, editor, window, widget) = menu_table_window().await;
        let target = widget.cells()[1][1].clone();
        let popover = open_menu_with_right_click(&view, &window, &widget, &target)
            .await
            .expect("the right click keeps a body-parented menu visible");
        popover
            .activate_action("cell.insert-emoji", None)
            .expect("the emoji row activates");
        assert!(
            wait_until(|| visible_body_chooser(&view).is_some()).await,
            "the emoji chooser is visible"
        );
        let chooser = visible_body_chooser(&view).expect("the chooser is present");

        editor.buffer.begin_user_action();
        editor.buffer.delete(
            &mut editor.buffer.start_iter(),
            &mut editor.buffer.end_iter(),
        );
        editor.buffer.end_user_action();
        let _ = editor.markdown();
        assert!(
            wait_until(|| !popover.is_visible() && popover.parent().is_none()).await,
            "the menu is released at prune while the table object lives on"
        );
        assert!(
            wait_until(|| !chooser.is_visible() && chooser.parent().is_none()).await,
            "the chooser is released at prune while the table object lives on"
        );
        assert!(
            wait_until(|| popovers_parented_to(view.upcast_ref()).is_empty()
                && emoji_choosers_parented_to(view.upcast_ref()).is_empty())
            .await,
            "no popup child remains in the body"
        );
        drop(widget);
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// Two tables in one body keep separate targets and separate popover
    /// objects: a structural row activated through one menu never edits
    /// the other table.
    pub async fn menus_of_two_tables_keep_their_own_targets() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, _editor, window, first, second) = two_menu_table_window().await;
        let first_cell = first.cells()[1][1].clone();
        let first_popover = open_menu_with_right_click(&view, &window, &first, &first_cell)
            .await
            .expect("the first table's menu opens");
        first_popover
            .activate_action("table.insert-row-below", None)
            .expect("the first menu's structural action activates");
        assert_eq!(first.row_count(), 3);
        assert_eq!(second.row_count(), 2, "the second table is untouched");
        first_popover.popdown();
        assert!(
            wait_until(|| !first_popover.is_visible()).await,
            "the first menu finishes closing"
        );
        after_idle().await;
        after_idle().await;

        let second_cell = second.cells()[1][1].clone();
        let second_popover = open_menu_with_right_click(&view, &window, &second, &second_cell)
            .await
            .expect("the second table's menu opens");
        assert!(
            first_popover != second_popover,
            "each table owns its menu object"
        );
        assert!(second.menu_target_is_for_test(&second_cell));
        assert!(!first.menu_target_is_for_test(&second_cell));
        second_popover
            .activate_action("table.insert-row-below", None)
            .expect("the second menu's structural action activates");
        assert_eq!(second.row_count(), 3);
        assert_eq!(first.row_count(), 3, "the first table is untouched now");
        second_popover.popdown();
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// Deleting the table drops the menu with it: even a test-held popover
    /// object is hidden and unparented instead of remaining a strong child
    /// of the composer body.
    pub async fn destroying_a_table_leaves_no_menu_in_the_body() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !xtest_input_is_available()
        {
            eprintln!("skipping: real-input table checks need X11 XTest input");
            return;
        }
        let (display, provider) = project_css();
        let (view, editor, window, widget) = menu_table_window().await;
        let popover = {
            let target = widget.cells()[1][1].clone();
            open_menu_with_right_click(&view, &window, &widget, &target)
                .await
                .expect("the right click keeps a body-parented menu visible")
        };
        let weak_widget = Rc::downgrade(&widget);
        drop(widget);

        editor.buffer.begin_user_action();
        editor.buffer.delete(
            &mut editor.buffer.start_iter(),
            &mut editor.buffer.end_iter(),
        );
        editor.buffer.end_user_action();
        let _ = editor.markdown();
        assert!(!editor.focus_in_table(), "the dead table is not a target");
        assert!(
            wait_until(|| weak_widget.upgrade().is_none()).await,
            "the deleted table is released"
        );
        assert!(
            wait_until(|| !popover.is_visible() && popover.parent().is_none()).await,
            "the menu is hidden and unparented with the table"
        );
        assert!(
            wait_until(|| popovers_parented_to(view.upcast_ref()).is_empty()).await,
            "no menu child remains in the body"
        );
        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// Geometry 4, keyboard-controlled resize edges in a mounted table:
    /// manual shares survive a window resize, row minimums yield to tall
    /// content, reset goes automatic, and Undo restores the geometry with
    /// the table rather than serializing it into Markdown.
    pub async fn table_resizing_keeps_manual_geometry_through_undo() {
        let display = gtk::gdk::Display::default().unwrap();
        adw::init().expect("libadwaita starts");
        let provider = gtk::CssProvider::new();
        provider.load_from_string(include_str!("../../../data/style.css"));
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let view = super::super::body_view::BodyView::new().upcast::<gtk::TextView>();
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_top_margin(super::super::BODY_MARGIN);
        view.set_bottom_margin(super::super::BODY_MARGIN);
        view.set_left_margin(20);
        view.set_right_margin(20);
        view.set_css_classes(&["composer-body"]);
        let editor = Editor::new(&view, ComposeFormat::Rich);
        editor.fill("", None, &[]);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&view));
        let window = gtk::Window::builder()
            .child(&scroll)
            .default_width(600)
            .default_height(420)
            .build();
        window.present();
        editor.insert_table(2, 2);
        let widget = editor.tables.borrow()[0].widget.clone();
        let key = |controller: &gtk::EventControllerKey, key: gdk::Key| {
            controller
                .emit_by_name::<bool>("key-pressed", &[&key, &0u32, &gdk::ModifierType::empty()])
        };

        let widths = settled(|| (widget.cells()[0][0].width(), widget.cells()[0][1].width())).await;
        assert!(
            widths.0 > 48 && widths.1 > 48,
            "the table has settled widths: {widths:?}"
        );
        let requests_before = (
            widget.cells()[0][0].width_request(),
            widget.cells()[0][1].width_request(),
        );
        assert!(
            requests_before.0 > 0 && requests_before.1 > 0,
            "reflow wrote column requests: {requests_before:?}"
        );
        let preferred = |button: &gtk::Button| {
            (
                button.measure(gtk::Orientation::Horizontal, -1).0,
                button.measure(gtk::Orientation::Vertical, -1).0,
            )
        };
        let column_handle = widget.column_handle(0).expect("a column handle");
        let row_handle = widget.row_handle(0).expect("a row handle");
        assert_eq!(
            preferred(&column_handle),
            (8, 24),
            "the column edge keeps its thin hit area"
        );
        assert_eq!(
            preferred(&row_handle),
            (24, 8),
            "the row edge keeps its thin hit area"
        );
        let column_keys = widget
            .column_key_controller(0)
            .expect("the first column has a resize controller");
        assert!(
            key(&column_keys, gdk::Key::Right),
            "the column arrow is spent"
        );
        let requests_after = (
            widget.cells()[0][0].width_request(),
            widget.cells()[0][1].width_request(),
        );
        assert_eq!(
            requests_after.0,
            requests_before.0 + 12,
            "the left request grows: {requests_before:?} -> {requests_after:?}"
        );
        assert_eq!(
            requests_after.1,
            requests_before.1 - 12,
            "the right request gives the width back: {requests_before:?} -> {requests_after:?}"
        );
        let manual = settled(|| (widget.cells()[0][0].width(), widget.cells()[0][1].width())).await;
        assert_eq!(
            manual.0 + manual.1,
            widths.0 + widths.1,
            "the divider moves width between adjacent columns only"
        );
        assert!(
            (manual.0 - (widths.0 + 12)).abs() <= 1,
            "before {widths:?} after {manual:?}"
        );
        assert!(
            (manual.1 - (widths.1 - 12)).abs() <= 1,
            "before {widths:?} after {manual:?}"
        );
        assert!(
            widget.sizing().manual_columns(),
            "the column shares became manual"
        );

        window.set_default_size(900, 420);
        let before_sum = manual.0 + manual.1;
        let resized = settled_when(
            || (widget.cells()[0][0].width(), widget.cells()[0][1].width()),
            |widths| widths.0 + widths.1 != before_sum,
        )
        .await;
        let after_sum = resized.0 + resized.1;
        assert!(
            after_sum > before_sum + 100,
            "the window resize reached the table: {before_sum} -> {after_sum}"
        );
        let share = f64::from(manual.0) / f64::from(before_sum);
        let expected = (share * f64::from(after_sum)).round() as i32;
        assert!(
            (resized.0 - expected).abs() <= 2,
            "manual ratio lost across resize: before {manual:?}, after {resized:?}, expected first {expected}"
        );

        let row_keys = widget
            .row_key_controller(1)
            .expect("the second row has a resize controller");
        let automatic_height = settled(|| widget.cells()[1][0].height()).await;
        for _ in 0..4 {
            assert!(key(&row_keys, gdk::Key::Down), "the row arrow is spent");
        }
        let minimum = widget.sizing().row_minimum(1);
        assert_eq!(minimum, automatic_height + 48, "four arrows add 48 px");
        let manual_height = settled(|| widget.cells()[1][0].height()).await;
        assert!(
            manual_height >= minimum - 1,
            "height {manual_height} honors minimum {minimum} within the shared border"
        );

        let cell = widget.cells()[1][0].clone();
        let long_text = "long wrapped words that need more room ".repeat(12);
        cell.buffer().set_text(&long_text);
        let tall_height = settled(|| widget.cells()[1][0].height()).await;
        assert!(
            tall_height > manual_height,
            "long text stays inside the minimum rather than being clipped: {manual_height} -> {tall_height}"
        );
        let markdown_with_text = editor.markdown();
        assert!(
            key(&row_keys, gdk::Key::Return),
            "Enter resets the row edge"
        );
        assert_eq!(widget.sizing().row_minimum(1), 0);
        assert_eq!(cell.height_request(), -1, "the row is automatic again");
        assert!(
            key(&column_keys, gdk::Key::Return),
            "Enter resets the column edge"
        );
        assert!(
            widget.sizing().automatic_columns(),
            "the columns are automatic again"
        );
        assert_eq!(
            editor.markdown(),
            markdown_with_text,
            "resize geometry does not serialize"
        );

        // The same edges move through the grid's drag controller. These
        // signal emissions exercise its hit test and state machine, but are
        // not operating-system pointer evidence. The long cell goes first:
        // with one column already asking for the whole offer its neighbour
        // sits at the legible minimum, where a drag rightfully cannot move.
        cell.buffer().set_text("");
        after_idle().await;
        let drag = widget
            .drag_controller()
            .expect("the grid carries one drag controller");
        let grid_keys = widget
            .grid_key_controller()
            .expect("the grid carries its Escape controller");
        let automatic_requests = settled(|| {
            (
                widget.cells()[0][0].width_request(),
                widget.cells()[0][1].width_request(),
            )
        })
        .await;
        let automatic_sizing = widget.sizing();
        let start_x = f64::from(widget.cells()[0][0].width() - 2);
        let start_y = f64::from(widget.cells()[0][0].height() / 2);
        drag.emit_by_name::<()>("drag-begin", &[&start_x, &start_y]);
        drag.emit_by_name::<()>("drag-update", &[&12.0, &0.0]);
        drag.emit_by_name::<()>("drag-end", &[&12.0, &0.0]);
        assert!(
            widget.sizing().manual_columns(),
            "the drag made column shares manual"
        );
        let dragged_requests = (
            widget.cells()[0][0].width_request(),
            widget.cells()[0][1].width_request(),
        );
        assert!(
            dragged_requests.0 > automatic_requests.0,
            "the drag moved the edge right: {automatic_requests:?} -> {dragged_requests:?}"
        );
        assert!(
            dragged_requests.1 < automatic_requests.1,
            "the adjacent column paid for the drag: {automatic_requests:?} -> {dragged_requests:?}"
        );
        assert_eq!(
            dragged_requests.0 + dragged_requests.1,
            automatic_requests.0 + automatic_requests.1
        );

        assert!(
            key(&column_keys, gdk::Key::Return),
            "Enter resets the drag's shares"
        );
        drag.emit_by_name::<()>("drag-begin", &[&start_x, &start_y]);
        drag.emit_by_name::<()>("drag-update", &[&24.0, &0.0]);
        assert!(
            widget.sizing().manual_columns(),
            "the returning drag first moved the edge"
        );
        drag.emit_by_name::<()>("drag-update", &[&0.0, &0.0]);
        assert_eq!(
            widget.sizing(),
            automatic_sizing,
            "returning to the drag origin restores the exact starting size"
        );
        assert_eq!(
            (
                widget.cells()[0][0].width_request(),
                widget.cells()[0][1].width_request(),
            ),
            automatic_requests,
            "returning to the origin restores the starting requests"
        );
        drag.emit_by_name::<()>("drag-end", &[&0.0, &0.0]);

        drag.emit_by_name::<()>("drag-begin", &[&start_x, &start_y]);
        drag.emit_by_name::<()>("drag-update", &[&24.0, &0.0]);
        assert!(
            widget.sizing().manual_columns(),
            "the cancelled drag first moved the edge"
        );
        assert!(key(&grid_keys, gdk::Key::Escape), "Escape cancels the drag");
        assert_eq!(
            widget.sizing(),
            automatic_sizing,
            "Escape restores the pre-drag geometry"
        );
        assert_eq!(
            (
                widget.cells()[0][0].width_request(),
                widget.cells()[0][1].width_request(),
            ),
            automatic_requests,
            "the cancelled drag leaves the column requests untouched"
        );

        // Put manual geometry back, then delete the table. Undo must mount
        // the same shares and row minimum again, not merely the same words.
        cell.buffer().set_text(&long_text);
        assert!(
            key(&column_keys, gdk::Key::Right),
            "the column arrow is spent"
        );
        assert!(key(&row_keys, gdk::Key::Down), "the row arrow is spent");
        let kept_sizing = widget.sizing();
        assert!(kept_sizing.manual_columns());
        assert!(kept_sizing.has_row_minimum());
        editor.buffer.begin_user_action();
        editor.buffer.delete(
            &mut editor.buffer.start_iter(),
            &mut editor.buffer.end_iter(),
        );
        editor.buffer.end_user_action();
        assert!(!editor.html().contains("<table"), "the table was deleted");
        editor.buffer.undo();
        for _ in 0..30 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            editor.html().contains("<table"),
            "undo mounted the table again"
        );
        let restored = editor.tables.borrow()[0].widget.clone();
        assert_eq!(
            restored.sizing(),
            kept_sizing,
            "undo restores manual shares and row height"
        );
        assert_eq!(
            editor.markdown(),
            markdown_with_text,
            "Markdown still carries no sizing"
        );

        window.close();
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    /// P2-10: editing or styling one cell measures that cell's column
    /// again, never the unchanged column nor the other mounted tables.
    pub async fn table_remeasures_only_the_changed_column() {
        async fn settled_counts(widgets: &[Rc<TableWidget>]) -> Vec<usize> {
            let mut last: Option<Vec<usize>> = None;
            let mut stable = 0;
            for _ in 0..120 {
                glib::timeout_future(std::time::Duration::from_millis(10)).await;
                let now = widgets
                    .iter()
                    .map(|widget| widget.measure_count())
                    .collect::<Vec<_>>();
                stable = if last.as_ref() == Some(&now) {
                    stable + 1
                } else {
                    0
                };
                if stable >= 2 {
                    return now;
                }
                last = Some(now);
            }
            widgets
                .iter()
                .map(|widget| widget.measure_count())
                .collect()
        }

        let display = gtk::gdk::Display::default().unwrap();
        adw::init().expect("libadwaita starts");
        let provider = gtk::CssProvider::new();
        provider.load_from_string(include_str!("../../../data/style.css"));
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        for count in [1usize, 5, 10] {
            let view = super::super::body_view::BodyView::new().upcast::<gtk::TextView>();
            view.set_wrap_mode(gtk::WrapMode::WordChar);
            view.set_top_margin(super::super::BODY_MARGIN);
            view.set_bottom_margin(super::super::BODY_MARGIN);
            view.set_left_margin(20);
            view.set_right_margin(20);
            view.set_css_classes(&["composer-body"]);
            let editor = Editor::new(&view, ComposeFormat::Rich);
            editor.fill("", None, &[]);
            let scroll = gtk::ScrolledWindow::new();
            scroll.set_child(Some(&view));
            let window = gtk::Window::builder()
                .child(&scroll)
                .default_width(600)
                .default_height(420)
                .build();
            window.present();
            for _ in 0..count {
                assert!(
                    editor.insert_table(2, 2),
                    "the budget holds ten 2 x 2 tables"
                );
            }
            let widgets = editor
                .tables
                .borrow()
                .iter()
                .map(|placed| placed.widget.clone())
                .collect::<Vec<_>>();
            assert_eq!(widgets.len(), count);
            let target = count - 1;
            let cell = widgets[target].cells()[1][0].clone();
            cell.buffer()
                .set_text(&"the widest words in this column ".repeat(8));
            let before = settled_counts(&widgets).await;

            cell.buffer().insert(&mut cell.buffer().end_iter(), "x");
            let after_edit = settled_counts(&widgets).await;
            for (index, (before, after)) in before.iter().zip(&after_edit).enumerate() {
                let expected = before + usize::from(index == target);
                assert_eq!(
                    *after, expected,
                    "{count} tables, editing: table {index} measured {after} after {before}"
                );
            }

            let (start, end) = (cell.buffer().start_iter(), cell.buffer().end_iter());
            cell.buffer().apply_tag_by_name("bold", &start, &end);
            let after_bold = settled_counts(&widgets).await;
            for (index, (before, after)) in after_edit.iter().zip(&after_bold).enumerate() {
                let expected = before + usize::from(index == target);
                assert_eq!(
                    *after, expected,
                    "{count} tables, bold: table {index} measured {after} after {before}"
                );
            }

            let (mut start, mut end) = (cell.buffer().start_iter(), cell.buffer().end_iter());
            cell.buffer().delete(&mut start, &mut end);
            let after_clear = settled_counts(&widgets).await;
            for (index, (before, after)) in after_bold.iter().zip(&after_clear).enumerate() {
                let expected = before + usize::from(index == target);
                assert_eq!(
                    *after, expected,
                    "{count} tables, clearing the widest cell: table {index} measured {after} after {before}"
                );
            }
            window.close();
        }
        gtk::style_context_remove_provider_for_display(&display, &provider);
    }

    pub async fn a_cell_alignment_stays_in_that_cell() {
        let (view, editor) = opened("");
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&view));
        let window = gtk::Window::builder()
            .child(&scroll)
            .default_width(480)
            .default_height(300)
            .build();
        window.present();
        editor.insert_table(3, 2);
        let widget = editor.tables.borrow()[0].widget.clone();
        let target = widget.cells()[1][0].clone();
        target.buffer().set_text("alpha beta");
        target.grab_focus();
        for _ in 0..100 {
            if focuses(&window, target.upcast_ref()) {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(focuses(&window, target.upcast_ref()));
        let buffer = target.buffer();
        buffer.select_range(&buffer.iter_at_offset(0), &buffer.iter_at_offset(5));
        editor.toggle("bold");
        editor.align(Align::Center);
        assert_eq!(target.justification(), gtk::Justification::Center);
        assert_eq!(
            widget.cells()[0][0].justification(),
            gtk::Justification::Left,
            "the header in the same column stays left"
        );
        assert_eq!(
            widget.cells()[2][0].justification(),
            gtk::Justification::Left,
            "the next row in the same column stays left"
        );
        assert_eq!(
            widget.cells()[1][1].justification(),
            gtk::Justification::Left,
            "the neighbouring cell stays left"
        );
        let rows: Vec<_> = editor
            .rich()
            .blocks
            .iter()
            .filter_map(|block| block.table.as_ref())
            .map(|row| row.alignments.clone())
            .collect();
        assert_eq!(
            rows,
            vec![
                vec![Align::Left, Align::Left],
                vec![Align::Center, Align::Left],
                vec![Align::Left, Align::Left],
            ],
            "only the edited cell's row and column carries the alignment"
        );
        let html = editor.rich().to_html();
        assert!(html.contains("<strong>alpha</strong>"), "{html}");
        assert!(!html.contains("<strong>beta</strong>"), "{html}");
        assert_eq!(
            html.matches("text-align:center").count(),
            1,
            "the mail HTML centers one cell only: {html}"
        );
        window.close();
    }

    /// The format bar's styles reach inside the cells: a toggle with no
    /// selection is what typing takes next, a toggle with one paints it,
    /// reading gives the spans back, clearing takes them off, and a paste
    /// with line breaks lands flattened.
    pub async fn table_cells_carry_their_own_styles() {
        let (view, editor) = opened("");
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&view));
        let window = gtk::Window::builder()
            .child(&scroll)
            .default_width(480)
            .default_height(300)
            .build();
        window.present();
        editor.insert_table(2, 2);
        let widget = editor.tables.borrow()[0].widget.clone();
        for _ in 0..100 {
            if focuses(&window, widget.cells()[0][0].upcast_ref()) {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(focuses(&window, widget.cells()[0][0].upcast_ref()));
        // With no selection the toggle is the style typing takes next.
        editor.toggle("bold");
        assert!(editor.style_here().bold, "the bar follows the cell");
        {
            let cell = widget.cells()[0][0].clone();
            let buffer = cell.buffer();
            buffer.insert(&mut buffer.iter_at_offset(0), "Day");
        }
        glib::timeout_future(std::time::Duration::from_millis(10)).await;
        // A selection takes the toggle directly, in another cell.
        {
            let cell = widget.cells()[0][1].clone();
            let buffer = cell.buffer();
            buffer.insert(&mut buffer.iter_at_offset(0), "Dish");
            cell.grab_focus();
            let (start, end) = (buffer.iter_at_offset(0), buffer.iter_at_offset(4));
            buffer.select_range(&start, &end);
        }
        editor.toggle("italic");
        let html = editor.rich().to_html();
        assert!(html.contains("<strong>Day</strong>"), "{html}");
        assert!(html.contains("<em>Dish</em>"), "{html}");
        // Clearing the focused cell strips its own styles and no other's.
        editor.clear();
        let html = editor.rich().to_html();
        assert!(!html.contains("<em>Dish</em>"), "{html}");
        assert!(html.contains("<strong>Day</strong>"), "{html}");
        // A paste carrying line breaks lands flattened, as spaces.
        {
            let cell = widget.cells()[1][0].clone();
            let buffer = cell.buffer();
            buffer.insert(&mut buffer.iter_at_offset(0), "one\ntwo");
        }
        for _ in 0..100 {
            if widget.cells()[1][0]
                .buffer()
                .text(
                    &widget.cells()[1][0].buffer().start_iter(),
                    &widget.cells()[1][0].buffer().end_iter(),
                    true,
                )
                .as_str()
                == "one two"
            {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        let cell = widget.cells()[1][0].buffer();
        let text = cell.text(&cell.start_iter(), &cell.end_iter(), true);
        assert_eq!(text.as_str(), "one two", "the paste flattened");
        // Aligning inside a cell moves that cell only, in the metadata
        // the table reads back out and so in the mail's HTML.
        widget.cells()[1][1].grab_focus();
        editor.align(mailrs_client::richtext::Align::Right);
        let rows: Vec<_> = editor
            .rich()
            .blocks
            .iter()
            .filter_map(|block| block.table.as_ref())
            .map(|row| row.alignments.clone())
            .collect();
        assert_eq!(
            rows,
            vec![
                vec![Align::Left, Align::Left],
                vec![Align::Left, Align::Right],
            ]
        );
        assert_eq!(
            widget.cells()[0][1].justification(),
            gtk::Justification::Left,
            "the header above the aligned cell does not move"
        );
        let html = editor.rich().to_html();
        assert!(html.contains("text-align:right"), "{html}");
        window.close();
    }

    /// The bar's table button starts an empty table, leaves the cursor in
    /// its first cell, and Undo takes the whole table back out.
    fn insert_table_starts_an_editable_table() {
        let (_view, editor) = opened("");
        let before = editor.markdown();
        let changed = Rc::new(Cell::new(0));
        let count = changed.clone();
        editor.connect_tables_changed(move || count.set(count.get() + 1));
        editor.insert_table(2, 2);
        let cell = editor.tables.borrow()[0].widget.cells()[0][0].downgrade();
        assert_eq!(
            editor.tables.borrow().len(),
            1,
            "one table is mounted and registered"
        );
        // Geometry 3, the ink under the grid is exactly the object
        // character and the newline, the anchor real on the first one,
        // and no zero-width spacer the mount's surgery left behind.
        let slice =
            editor
                .buffer
                .slice(&editor.buffer.start_iter(), &editor.buffer.end_iter(), true);
        assert_eq!(
            slice.as_str(),
            "\u{fffc}\n",
            "the body under a fresh table, geometry 3: {slice:?}"
        );
        let first = editor.buffer.start_iter();
        assert!(
            first.child_anchor().is_some(),
            "the object character carries a real anchor"
        );
        // Typing goes into the cell editors, and reading the editor turns
        // them back into rows at that moment.
        {
            let tables = editor.tables.borrow();
            let cells = tables[0].widget.cells();
            cells[0][0].buffer().set_text("Day");
            cells[0][1].buffer().set_text("Dish");
            cells[1][0].buffer().set_text("Mon");
        }
        assert_eq!(
            changed.get(),
            3,
            "every cell edit reports itself, and building the grid reported nothing"
        );
        let rich = editor.rich();
        let kinds: Vec<BlockKind> = rich.blocks.iter().map(|block| block.kind).collect();
        assert_eq!(
            kinds,
            [
                BlockKind::TableRow,
                BlockKind::TableRow,
                BlockKind::Paragraph
            ],
            "{}",
            editor.markdown()
        );
        let html = rich.to_html();
        assert!(html.contains("<table"), "{html}");
        assert!(html.contains(">Day</th>"), "{html}");
        assert!(html.contains(">Mon</td>"), "{html}");
        // No object character or spacer reaches the words that go out.
        assert!(!editor.markdown().contains('\u{fffc}'));
        editor.buffer.undo();
        assert_eq!(editor.markdown(), before);
        assert!(cell.upgrade().is_none(), "Undo releases the cell editor");
        editor.buffer.redo();
        assert_eq!(editor.rich().to_html(), html);
        let buffer = &editor.buffer;
        buffer.begin_user_action();
        buffer.insert(&mut buffer.iter_at_offset(1), "after");
        buffer.insert(&mut buffer.start_iter(), "ñ before");
        buffer.end_user_action();
        let rich = editor.rich();
        assert_eq!(rich.blocks[0].text(), "ñ before");
        assert_eq!(rich.blocks[1].kind, BlockKind::TableRow);
        assert_eq!(rich.blocks[3].text(), "after");
        richbuffer::set_quote(buffer, 0, 2);
        buffer.begin_user_action();
        buffer.delete(&mut buffer.iter_at_offset(8), &mut buffer.iter_at_offset(9));
        buffer.end_user_action();
        buffer.undo();
        let restored = editor.rich();
        assert_eq!(restored.blocks[1].quote, 2);
        assert!(restored.to_html().contains(">Mon</td>"));
    }

    /// A table asked for on a line with words starts below them rather
    /// than glued into them.
    fn insert_table_after_words_starts_on_lines_of_its_own() {
        let (_view, editor) = opened("words");
        cursor_at(&editor, 2);
        editor.insert_table(2, 2);
        {
            let tables = editor.tables.borrow();
            assert_eq!(tables.len(), 1);
            tables[0].widget.cells()[0][0].buffer().set_text("Day");
        }
        let rich = editor.rich();
        assert_eq!(rich.blocks[0].text(), "words");
        let kinds: Vec<BlockKind> = rich.blocks.iter().map(|block| block.kind).collect();
        assert_eq!(
            kinds,
            [
                BlockKind::Paragraph,
                BlockKind::TableRow,
                BlockKind::TableRow,
                BlockKind::Paragraph
            ],
            "{}",
            editor.markdown()
        );
        let html = rich.to_html();
        assert!(html.contains("<table"), "{html}");
        assert!(html.contains(">Day</th>"), "{html}");
    }

    /// A draft or a mail that brings a table opens with the table
    /// mounted and editable, its text and styling in the cells, the words
    /// around it in place, and the whole reading back out as it came.
    fn an_imported_table_opens_mounted() {
        let (_view, editor) = opened("");
        let rich = RichBody::from_markdown(
            "before\n\n| Day | Dish |\n| --- | --- |\n| Mon | Soup |\n\nafter",
        );
        editor.fill("", Some(&rich), &[]);
        assert_eq!(editor.tables.borrow().len(), 1, "the table mounts");
        assert_eq!(editor.pipe_tables(), 0, "nothing fell back");
        {
            let tables = editor.tables.borrow();
            let cells = tables[0].widget.cells();
            let cell = cells[0][0].buffer();
            assert_eq!(
                cell.text(&cell.start_iter(), &cell.end_iter(), true)
                    .as_str(),
                "Day"
            );
            let cell = cells[1][1].buffer();
            assert_eq!(
                cell.text(&cell.start_iter(), &cell.end_iter(), true)
                    .as_str(),
                "Soup"
            );
        }
        let back = editor.rich();
        assert_eq!(back.blocks[0].text(), "before");
        assert_eq!(back.blocks[2].kind, BlockKind::TableRow);
        assert_eq!(back.blocks[3].kind, BlockKind::TableRow);
        assert_eq!(back.blocks[5].text(), "after");
        let html = back.to_html();
        assert!(html.contains("<table"), "{html}");
        assert!(html.contains(">Soup</td>"), "{html}");
        // The editing is live in the mounted cells: typing in one is what
        // the mail then carries.
        {
            let tables = editor.tables.borrow();
            let cells = tables[0].widget.cells();
            cells[1][0].buffer().set_text("Tue");
        }
        assert!(editor.rich().to_html().contains(">Tue</td>"));
    }

    /// An imported table too big for the widget budget keeps its pipe
    /// lines, where nothing of it is lost.
    fn an_oversized_imported_table_keeps_its_pipe_lines() {
        let (_view, editor) = opened("");
        let mut source =
            String::from("| h | h | h | h | h | h |\n| --- | --- | --- | --- | --- | --- |\n");
        for row in 0..30 {
            source.push_str(&format!(
                "| r{row} | r{row} | r{row} | r{row} | r{row} | r{row} |\n"
            ));
        }
        let rich = RichBody::from_markdown(&source);
        editor.fill("", Some(&rich), &[]);
        assert_eq!(editor.tables.borrow().len(), 0, "nothing mounts");
        assert!(editor.rich().to_html().contains("<table"));
        assert_eq!(editor.pipe_tables(), 1, "the fallback is reported");
    }

    fn a_table_of_mixed_alignments_mounts_as_a_grid() {
        let (_view, editor) = opened("");
        let html = concat!(
            "<table>",
            "<tr><th style=\"text-align:center\">H</th></tr>",
            "<tr><td style=\"text-align:right\">42</td></tr>",
            "</table>"
        );
        let body = RichBody::from_html(html);
        let aligns: Vec<Vec<Align>> = body
            .blocks
            .iter()
            .filter_map(|block| block.table.as_ref().map(|row| row.alignments.clone()))
            .collect();
        assert_eq!(
            aligns,
            vec![vec![Align::Center], vec![Align::Right]],
            "the import itself carries rows that disagree: {aligns:?}"
        );
        editor.fill("", Some(&body), &[]);
        assert_eq!(editor.tables.borrow().len(), 1, "the table mounts");
        assert_eq!(editor.pipe_tables(), 0, "no fallback is reported");
        let widget = editor.tables.borrow()[0].widget.clone();
        assert_eq!(
            widget.cells()[0][0].justification(),
            gtk::Justification::Center
        );
        assert_eq!(
            widget.cells()[1][0].justification(),
            gtk::Justification::Right
        );
        let read = editor.rich();
        let alignments: Vec<Vec<Align>> = read
            .blocks
            .iter()
            .filter_map(|block| block.table.as_ref().map(|row| row.alignments.clone()))
            .collect();
        assert_eq!(
            alignments,
            vec![vec![Align::Center], vec![Align::Right]],
            "each row keeps its own alignment through the read"
        );
        let (_view2, reopened) = opened("");
        reopened.fill("", Some(&read), &[]);
        assert_eq!(reopened.tables.borrow().len(), 1, "the read table remounts");
        let widget = reopened.tables.borrow()[0].widget.clone();
        assert_eq!(
            widget.cells()[0][0].justification(),
            gtk::Justification::Center
        );
        assert_eq!(
            widget.cells()[1][0].justification(),
            gtk::Justification::Right
        );
    }

    /// In a Markdown body the button writes the same table in pipe form,
    /// as wide and as tall as asked.
    fn insert_table_in_markdown_writes_the_pipe_form() {
        let view = gtk::TextView::new();
        let editor = Editor::new(&view, ComposeFormat::Markdown);
        editor.fill("", None, &[]);
        editor.insert_table(2, 2);
        assert!(
            editor.source().contains("| --- | --- |"),
            "{}",
            editor.source()
        );
        let view = gtk::TextView::new();
        let editor = Editor::new(&view, ComposeFormat::Markdown);
        editor.fill("", None, &[]);
        editor.insert_table(4, 3);
        let source = editor.source();
        assert!(source.contains("| --- | --- | --- |"), "{source}");
        assert_eq!(
            source
                .lines()
                .filter(|line| line.starts_with("|  "))
                .count(),
            4,
            "a heading and three rows: {source}"
        );
    }

    /// The dimensions the popover asks for are the grid the writer gets:
    /// four rows of three cells, the first a heading.
    fn insert_table_sizes_the_grid_as_asked() {
        let (_view, editor) = opened("");
        editor.insert_table(4, 3);
        {
            let tables = editor.tables.borrow();
            let cells = tables[0].widget.cells();
            assert_eq!(cells.len(), 4, "rows");
            assert!(cells.iter().all(|line| line.len() == 3), "columns");
        }
        let rich = editor.rich();
        let rows: Vec<BlockKind> = rich
            .blocks
            .iter()
            .map(|block| block.kind)
            .filter(|kind| *kind == BlockKind::TableRow)
            .collect();
        assert_eq!(rows.len(), 4, "{}", editor.markdown());
        let html = rich.to_html();
        assert_eq!(html.matches("</th>").count(), 3, "{html}");
        assert_eq!(html.matches("</td>").count(), 9, "{html}");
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

    /// A storm of structural edits, undo and redo in no kind order
    /// leaves every row as wide as the next and the alignments with them.
    fn a_storm_of_structure_edits_keeps_the_table_in_shape() {
        let data = styled_row_table();
        let widget = Rc::new(TableWidget::new(&data));
        // deterministic pseudo-random sequence, xorshift
        let mut state = 0x9e3779b9u32;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        for step in 0..300 {
            let rows = widget.row_count();
            let cols = widget.column_count();
            match next() % 6 {
                0 => {
                    let at = (next() as usize) % (rows + 1);
                    widget.insert_row_at(at, 0);
                }
                1 => {
                    if rows > 1 {
                        widget.remove_row_at((next() as usize) % rows, 0);
                    }
                }
                2 => {
                    let at = (next() as usize) % (cols + 1);
                    widget.insert_column_at(at, 0);
                }
                3 => {
                    if cols > 1 {
                        widget.remove_column_at((next() as usize) % cols, 0);
                    }
                }
                4 => {
                    widget.undo_structure();
                }
                _ => {
                    widget.redo_structure();
                }
            }
            // invariants after every single step
            let data = widget.data();
            let width = data.rows.first().map(|row| row.cells.len()).unwrap_or(0);
            assert!(
                data.rows.iter().all(|row| row.cells.len() == width),
                "step {step}: ragged rows, widths {:?}",
                data.rows
                    .iter()
                    .map(|row| row.cells.len())
                    .collect::<Vec<_>>()
            );
            assert!(
                data.rows.iter().all(|row| row.alignments.len() == width),
                "step {step}: alignments out of shape"
            );
        }
    }

    /// The cells a row came with are gone with it, through edit cycles
    /// that drop every undo's hold on them.
    fn cells_of_removed_rows_are_released_through_edit_cycles() {
        let data = styled_row_table();
        let widget = Rc::new(TableWidget::new(&data));
        let mut weak_cells = Vec::new();
        for cycle in 0..30 {
            assert!(widget.insert_row_at(1, 0));
            let cell = widget.cells()[1][0].clone();
            weak_cells.push(cell.downgrade());
            drop(cell);
            assert!(widget.remove_row_at(1, 0));
            // dropping the undo history entry as well: redo then a fresh
            // structural edit clears it
            if cycle % 3 == 0 {
                widget.insert_column_at(0, 0);
                widget.remove_column_at(0, 0);
            }
        }
        let leaked = weak_cells
            .iter()
            .filter(|weak| weak.upgrade().is_some())
            .count();
        assert_eq!(leaked, 0, "cells from removed rows must be released");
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
