//! The composer's editable table: a grid of small editors the body carries
//! anchored on a line of its own. While the table is mounted its cell
//! buffers are the content; reading the editor turns them back into rows
//! at that moment, never depending on focus going elsewhere first.

use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use mailrs_client::richtext::{
    Align, Font, MAX_TABLE_COLUMNS, MAX_TABLE_ROWS, MIN_TABLE_COLUMNS, MIN_TABLE_ROWS, Span, Style,
    TableData, TableLine,
};

use super::richbuffer;
use crate::ui::safe_popover::safe_popup_at;
use mailrs_domain::translate::{fill, gettext};

/// One mounted table, registered by the identity of its anchor rather
/// than any position, which editing shifts.
/// How wide every column of a table sits in the width the body offers:
/// the outer widths in whole pixels, and whether even the smallest
/// legible widths do not fit and the table must scroll as a last resort.
/// Pure arithmetic, so the checks can prove the shares without a window.
///
/// The minimums keep a column legible: its widest unbreakable word with
/// the padding and cursor it carries. The preferences are what the
/// content asks for, never less than the minimum. Manual proportions,
/// when the writer dragged a divider, keep the writer's shares as the
/// width changes, still over the minimums.
pub fn distribute_widths(
    usable: i32,
    minimums: &[i32],
    preferences: &[i32],
    proportions: Option<&[f64]>,
) -> (Vec<i32>, bool) {
    let columns = minimums.len();
    if columns == 0 {
        return (Vec::new(), false);
    }
    let total_min: i32 = minimums.iter().sum();
    // When even the minimums do not fit, the columns keep them and the
    // scroller does the rest: squeezing further makes text unreadable.
    if total_min >= usable || usable <= 0 {
        return (minimums.to_vec(), total_min > usable);
    }
    // A preference never reads under its minimum.
    let preferences: Vec<i32> = (0..columns)
        .map(|index| preferences[index].max(minimums[index]))
        .collect();
    let total_pref: i32 = preferences.iter().sum();
    // Automatic geometry starts as a proportion of the letter rather than
    // filling it. Content can ask for more, up to the full offer; it never
    // asks for less than the opening proportion or the legible minimums.
    let opening = (usable as f64 * INITIAL_WIDTH_SHARE).round() as i32;
    let target = opening.max(total_pref).max(total_min).min(usable);
    if let Some(shares) = proportions.filter(|shares| shares.len() == columns) {
        let mut widths = vec![0; columns];
        // Columns under their minimum are reserved first; the rest of
        // the table's width is shared by the writer's proportions.
        for (index, width) in widths.iter_mut().enumerate() {
            *width = (shares[index] * target as f64).round() as i32;
        }
        for index in 0..columns {
            if widths[index] < minimums[index] {
                widths[index] = minimums[index];
            }
        }
        let mut over: i32 = widths.iter().sum::<i32>() - target;
        while over > 0 {
            // The excess comes off the widest columns first, never below
            // their minimum, one pass at a time until the sum is exact.
            let widest = (0..columns)
                .filter(|index| widths[*index] > minimums[*index])
                .max_by_key(|index| widths[*index]);
            let Some(widest) = widest else { break };
            widths[widest] -= 1;
            over -= 1;
        }
        let mut missing = target - widths.iter().sum::<i32>();
        while missing > 0 {
            // Rounding can leave a pixel or two. They go where the share's
            // exact width is furthest ahead of the rounded one.
            let widest = (0..columns).max_by(|a, b| {
                let exact_a = shares[*a] * target as f64 - f64::from(widths[*a]);
                let exact_b = shares[*b] * target as f64 - f64::from(widths[*b]);
                exact_a
                    .partial_cmp(&exact_b)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let Some(widest) = widest else { break };
            widths[widest] += 1;
            missing -= 1;
        }
        return (widths, total_min > usable);
    }
    if total_pref <= target {
        // The content fits inside the table's width: every column keeps
        // its preference and only the width still left is shared evenly,
        // rounding by largest remainder so the widths add up to the pixel.
        let even = vec![1.0; columns];
        return (share_exact(target, &preferences, &even), false);
    }
    // The width left over the minimums goes in proportion to how much
    // every column's preference outgrows its minimum; an even split when
    // every column is empty or flat.
    let weights: Vec<f64> = (0..columns)
        .map(|index| {
            (preferences[index].min(PREF_CAP).max(minimums[index]) - minimums[index]) as f64
        })
        .collect();
    if weights.iter().all(|weight| *weight == 0.0) {
        return (share_exact(target, minimums, &vec![1.0; columns]), false);
    }
    (share_exact(target, minimums, &weights), false)
}

/// `floor` for every column plus the width still free, shared in
/// proportion to `weights`. Largest remainder rounding, so the widths
/// sum exactly to the usable width.
fn share_exact(usable: i32, floor: &[i32], weights: &[f64]) -> Vec<i32> {
    let free = usable - floor.iter().sum::<i32>();
    let total: f64 = weights.iter().sum();
    let columns = floor.len();
    let mut widths = floor.to_vec();
    if free <= 0 || total <= 0.0 {
        return widths;
    }
    let mut remainders = Vec::with_capacity(columns);
    let mut given = 0;
    for index in 0..columns {
        let exact = free as f64 * weights[index] / total;
        let whole = exact.floor() as i32;
        widths[index] += whole;
        given += whole;
        remainders.push((exact - whole as f64, index));
    }
    remainders.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    for (_, index) in remainders.iter().take((free - given) as usize) {
        widths[*index] += 1;
    }
    widths
}

/// The widths after a divider moves `delta` pixels from column `col + 1`
/// into column `col`, or the other way, never below either minimum.
fn adjacent_widths(widths: &[i32], minimums: &[i32], col: usize, delta: i32) -> Vec<i32> {
    let mut next = widths.to_vec();
    let d = delta.clamp(
        minimums[col] - widths[col],
        widths[col + 1] - minimums[col + 1],
    );
    next[col] += d;
    next[col + 1] -= d;
    next
}

/// Whether a table of `rows` lines can take one more without passing the
/// creation dimensions.
fn can_insert_row(rows: usize) -> bool {
    rows < MAX_TABLE_ROWS
}

/// Whether a table of `rows` lines can lose one without passing the
/// creation dimensions.
fn can_remove_row(rows: usize) -> bool {
    rows > MIN_TABLE_ROWS
}

/// Whether a table of `columns` cells across can take one more without
/// passing the creation dimensions.
fn can_insert_column(columns: usize) -> bool {
    columns < MAX_TABLE_COLUMNS
}

/// Whether a table of `columns` cells across can lose one without
/// passing the creation dimensions.
fn can_remove_column(columns: usize) -> bool {
    columns > MIN_TABLE_COLUMNS
}

/// The writer's column shares after a column is inserted at `index`: the
/// existing shares scaled down so the new column takes its even share of
/// the widened table. Empty when `index` is outside the insertion range.
fn inserted_column_shares(shares: &[f64], index: usize) -> Vec<f64> {
    if index > shares.len() {
        return Vec::new();
    }
    let columns = shares.len() as f64;
    let scale = columns / (columns + 1.0);
    let mut next: Vec<f64> = shares.iter().map(|share| share * scale).collect();
    next.insert(index, 1.0 / (columns + 1.0));
    next
}

/// The writer's column shares after the column at `index` is removed, the
/// remaining shares renormalized over what is left. A column of zero
/// shares leaves nothing to renormalize, so the width is shared evenly.
/// Empty when the removal is outside the row or would leave the last column.
fn removed_column_shares(shares: &[f64], index: usize) -> Vec<f64> {
    if shares.len() <= 1 || index >= shares.len() {
        return Vec::new();
    }
    let mut next = shares.to_vec();
    next.remove(index);
    let sum: f64 = next.iter().sum();
    if sum > 0.0 {
        for share in &mut next {
            *share /= sum;
        }
    } else {
        let even = 1.0 / next.len() as f64;
        next.fill(even);
    }
    next
}

/// The writer's column shares with the removed column's `share` restored
/// at `index` on undo: the current shares keep their proportions inside
/// the room `share` does not take. Empty when `index` is outside the
/// insertion range or `share` is outside 0 to 1.
fn restored_column_shares(shares: &[f64], index: usize, share: f64) -> Vec<f64> {
    if index > shares.len() || !(0.0..=1.0).contains(&share) {
        return Vec::new();
    }
    let mut next: Vec<f64> = shares.iter().map(|s| s * (1.0 - share)).collect();
    next.insert(index, share);
    let sum: f64 = next.iter().sum();
    if sum > 0.0 && sum.is_finite() {
        for s in &mut next {
            *s /= sum;
        }
    }
    next
}

/// The writer's own geometry: column shares once a divider moves, and
/// row minimum heights. Empty is the table's automatic fit.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct TableSizing {
    proportions: Option<Vec<f64>>,
    row_minimums: Vec<i32>,
}

#[cfg(test)]
impl TableSizing {
    pub(crate) fn manual_columns(&self) -> bool {
        self.proportions.is_some()
    }

    pub(crate) fn automatic_columns(&self) -> bool {
        self.proportions.is_none()
    }

    pub(crate) fn column_shares(&self) -> Option<Vec<f64>> {
        self.proportions.clone()
    }

    pub(crate) fn row_minimum(&self, row: usize) -> i32 {
        self.row_minimums.get(row).copied().unwrap_or(0)
    }

    pub(crate) fn has_row_minimum(&self) -> bool {
        self.row_minimums.iter().any(|height| *height > 0)
    }
}

/// One movable edge of the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Divider {
    Column(usize),
    Row(usize),
}

/// A resize edge floating over a cell, with its key controller kept for
/// the GTK check to send real controller signals.
struct TableHandle {
    button: gtk::Button,
    divider: Divider,
    keys: std::cell::RefCell<Option<gtk::EventControllerKey>>,
}

/// The geometry at the start of a drag, so a cancellation puts it back
/// exactly rather than stepping the divider backwards.
#[derive(Clone)]
struct DragState {
    divider: Divider,
    previous: TableSizing,
    widths: Vec<i32>,
    minimums: Vec<i32>,
    row_height: i32,
    active: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct CellSnapshot {
    spans: Vec<Span>,
    align: Align,
}

#[derive(Clone)]
struct RowSnapshot {
    cells: Vec<CellSnapshot>,
    header: bool,
    height: i32,
}

#[derive(Clone)]
struct ColumnSnapshot {
    cells: Vec<CellSnapshot>,
    share: Option<f64>,
}

enum StructureEdit {
    InsertRow {
        index: usize,
        origin: (usize, usize),
        snapshot: Option<RowSnapshot>,
    },
    RemoveRow {
        index: usize,
        origin: (usize, usize),
        snapshot: RowSnapshot,
    },
    InsertColumn {
        index: usize,
        origin: (usize, usize),
        snapshot: Option<ColumnSnapshot>,
    },
    RemoveColumn {
        index: usize,
        origin: (usize, usize),
        snapshot: ColumnSnapshot,
    },
}

pub struct PlacedTable {
    pub anchor: gtk::TextChildAnchor,
    pub widget: Rc<TableWidget>,
    resize: Option<(gtk::Adjustment, gtk::glib::SignalHandlerId)>,
}

impl Drop for PlacedTable {
    fn drop(&mut self) {
        if let Some((adjustment, handler)) = self.resize.take() {
            adjustment.disconnect(handler);
        }
    }
}

/// The mounted tables of one editor.
pub type Tables = Vec<PlacedTable>;

/// A notice registered for a cell taking the focus, called with the
/// editor that took it.
type CellFocus = Rc<dyn Fn(&gtk::TextView)>;

/// Whether the composer's shared budget can mount that many more cells.
type CanGrow = Rc<dyn Fn(usize) -> bool>;

/// What the measured ink does not count: the cell's padding of 8 a side,
/// its right border and room for the caret at the end, all from the
/// sheet's `penguin-table-cell` rule.
const CELL_CHROME: i32 = 19;
/// Content wider than this stops raising its column's weight once the
/// table must compress, so one long cell never hogs the full width. It
/// never caps the table's own growth while the offered width can fit the words.
const PREF_CAP: i32 = 320;
/// Narrower than this a column is not a column anymore: below it the
/// table keeps the minimums and scrolls instead, the exception the
/// document reserves for what cannot fit.
const MIN_COLUMN: i32 = 48;
/// The opening width of automatic geometry, as a share of the body's
/// offer. Content can grow the table from there to the full offer.
const INITIAL_WIDTH_SHARE: f64 = 0.6;

/// Drops the registrations whose anchors are gone, so a deleted table
/// never reads back nor holds its widgets alive. The manual menu is
/// parented to the body rather than the table, so a dead anchor does not
/// take it down with the hierarchy: close it here, or it floats over
/// nothing while the writer's last focus target keeps the table alive.
pub fn prune(tables: &mut Tables) {
    for placed in tables.iter() {
        if placed.anchor.is_deleted() {
            placed.widget.release_x11_overlays();
        }
    }
    tables.retain(|placed| !placed.anchor.is_deleted());
}

/// The heading a header cell currently shows, trimmed the way the
/// accessibility name uses it.
fn live_heading(cell: &gtk::TextView) -> Option<String> {
    let buffer = cell.buffer();
    let text = buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), false)
        .trim()
        .to_string();
    (!text.is_empty()).then_some(text)
}

/// What a cell calls itself to the accessibility bus: its row and
/// column, and its column's heading when there is one. An emptied
/// heading leaves the bare row and column, still translated.
fn cell_label(row: usize, col: usize, heading: Option<&str>) -> String {
    match heading {
        Some(heading) => fill(
            &gettext("Row {row}, column {column}, {heading}"),
            &[
                ("row", &(row + 1).to_string()),
                ("column", &(col + 1).to_string()),
                ("heading", heading),
            ],
        ),
        None => fill(
            &gettext("Row {row}, column {column}"),
            &[
                ("row", &(row + 1).to_string()),
                ("column", &(col + 1).to_string()),
            ],
        ),
    }
}

/// Whether this display is the backend whose embedded-textview popovers
/// GTK closes as soon as they map.
fn on_x11() -> bool {
    gdk::Display::default().is_some_and(|display| display.backend().is_x11())
}

/// The states the standard editing rows share, calculated once so the
/// menu and the cell's own class actions cannot disagree.
struct CellMenuState {
    selection: bool,
    editable: bool,
    paste: bool,
    chars: bool,
    emoji: bool,
}

fn cell_menu_state(cell: &gtk::TextView) -> CellMenuState {
    let buffer = cell.buffer();
    let editable = cell.is_editable();
    let insert = buffer.iter_at_mark(&buffer.get_insert());
    let can_insert = insert.can_insert(editable);
    let clipboard_text = cell.clipboard().formats().contains_type(glib::Type::STRING);
    CellMenuState {
        selection: buffer.has_selection(),
        editable,
        paste: can_insert && clipboard_text,
        chars: buffer.char_count() > 0,
        emoji: editable && !cell.input_hints().contains(gtk::InputHints::NO_EMOJI),
    }
}

/// One item of GTK's standard editing menu, including the symbolic name
/// touch layouts show for it.
fn gtk_menu_item(label: &str, action: &str, icon: &str) -> gio::MenuItem {
    let item = gio::MenuItem::new(Some(label), None);
    item.set_action_and_target_value(Some(action), None);
    item.set_attribute_value("touch-icon", Some(&icon.to_variant()));
    item
}

/// The editable grid itself: one compact text view per cell, inside a
/// scroller that keeps a wide table from widening the composer.
pub struct TableWidget {
    /// What the anchor carries.
    pub container: gtk::ScrolledWindow,

    grid: gtk::Grid,
    cells: std::cell::RefCell<Vec<Vec<gtk::TextView>>>,
    /// Every cell's wrapper, present whether the cell currently carries a
    /// divider or not, so structural edits never rebuild the grid.
    overlays: std::cell::RefCell<Vec<Vec<gtk::Overlay>>>,
    handles: std::cell::RefCell<Vec<Rc<TableHandle>>>,
    drag: std::cell::RefCell<Option<DragState>>,
    headers: std::cell::RefCell<Vec<bool>>,
    alignments: std::cell::RefCell<Vec<Vec<Align>>>,
    /// The anchor the body carries the grid on, once mounted. Leaving the
    /// table by keyboard places the body's cursor from it.
    anchor: std::cell::RefCell<Option<gtk::TextChildAnchor>>,
    /// The style typing in a cell takes next, when a toggle was hit with
    /// no selection: which cell's buffer, at which offset, and the look.
    typing: std::cell::RefCell<Option<CellTyping>>,
    /// The body the grid floats in, so the active cell can tell a focus
    /// that went back to it apart from one that merely visits the bar.
    body: std::cell::RefCell<Option<glib::WeakRef<gtk::TextView>>>,
    /// The measured widths of every column, the widest word and the
    /// widest content, None meaning the column needs measuring again.
    measures: std::cell::RefCell<Vec<Option<(i32, i32)>>>,
    /// How many column measurements this table made, for the GTK check.
    #[cfg(test)]
    measure_count: std::cell::Cell<usize>,
    /// How many times the manual menu was presented, for the GTK check:
    /// a repeat press of one sequence must never add to it.
    #[cfg(test)]
    x11_present_count: std::cell::Cell<usize>,
    /// The width the body offered the table last, in outer pixels.
    usable: std::cell::Cell<i32>,
    /// The writer's own geometry once a divider moves. Default is the
    /// content's automatic fit.
    sizing: std::cell::RefCell<TableSizing>,
    /// A reflow is already waiting on the loop, so keystrokes in a row
    /// measure once a frame rather than once a character.
    reflow_pending: std::cell::Cell<bool>,
    /// Multiline pastes flattened for insertion once the emission ends,
    /// by buffer. Reading the table's data performs them first, so a
    /// save in the same breath never loses the pasted words.
    pending_pastes: std::cell::RefCell<Vec<(gtk::TextBuffer, gtk::TextMark, String)>>,
    /// Text-change notices registered independently of when their cells
    /// were wired, read when the edit happens rather than captured then.
    cells_changed: std::cell::RefCell<Vec<Rc<dyn Fn()>>>,
    /// Focus notices registered for every cell, present and future.
    focused: std::cell::RefCell<Vec<CellFocus>>,
    /// True once the table's one-time controllers exist and newly added
    /// cells may be wired on arrival.
    cells_wired: std::cell::Cell<bool>,
    /// The composer's shared cell budget, asked before new structure grows.
    can_grow: std::cell::RefCell<Option<CanGrow>>,
    structure_undo: std::cell::RefCell<Vec<StructureEdit>>,
    structure_redo: std::cell::RefCell<Vec<StructureEdit>>,
    applying_structure: std::cell::Cell<bool>,
    replaying_text: std::cell::Cell<bool>,
    /// The six structure actions, registered on every cell and on the
    /// container as the design's shared ancestor.
    structure_actions: std::cell::RefCell<Option<gio::SimpleActionGroup>>,
    /// The one menu model every cell shares: the target is the table's
    /// memory, never a row of the model.
    structure_menu_model: std::cell::RefCell<Option<gio::Menu>>,
    /// The cell the structure menu acts on, held weakly so a removed
    /// cell is simply a target that answers nothing.
    menu_cell: std::cell::RefCell<Option<glib::WeakRef<gtk::TextView>>>,
    /// The manual menu shown only on X11, parented to the outer body,
    /// and the proxy group its standard rows activate, kept beside it
    /// so each presentation can refresh their sensitivity.
    x11_menu: std::cell::RefCell<Option<gtk::PopoverMenu>>,
    x11_proxies: std::cell::RefCell<Option<gio::SimpleActionGroup>>,
    /// The emoji chooser shown only on X11, parented to the outer body
    /// for the same reason the menu is, and the cell its picked emoji
    /// types into, held weakly so a removed cell answers nothing.
    x11_emoji_chooser: std::cell::RefCell<Option<gtk::EmojiChooser>>,
    x11_chooser_cell: std::cell::RefCell<Option<glib::WeakRef<gtk::TextView>>>,
}

/// A style chosen in a cell with no selection, waiting for the next
/// typed character at one offset of one cell's buffer.
struct CellTyping {
    buffer: gtk::TextBuffer,
    at: i32,
    style: Style,
    link: Option<String>,
}

impl Drop for TableWidget {
    fn drop(&mut self) {
        self.release_x11_overlays();
        // Some input methods keep a reference to their client after it
        // leaves the window. Detach them only when editing has ended.
        for view in self.cells.get_mut().iter().flatten() {
            view.set_im_module(Some("simple"));
        }
    }
}

/// One transparent edge handle. It is a button so keyboard focus and the
/// accessibility bus have somewhere real to be, but activation is wired
/// by key and double press rather than by an ordinary click.
fn resize_handle(divider: Divider, number: usize) -> gtk::Button {
    let handle = gtk::Button::new();
    handle.set_focus_on_click(false);
    handle.add_css_class("flat");
    handle.add_css_class("penguin-table-resizer");
    let (name, detail) = match divider {
        Divider::Column(_) => (
            fill(
                &gettext("Resize column {column}"),
                &[("column", &number.to_string())],
            ),
            gettext("Use arrow keys to resize. Enter restores automatic sizing."),
        ),
        Divider::Row(_) => (
            fill(
                &gettext("Resize row {row}"),
                &[("row", &number.to_string())],
            ),
            gettext("Use arrow keys to resize. Enter restores automatic sizing."),
        ),
    };
    crate::ui::describe(&handle, &name, &detail);
    handle
}

/// Builds one cell and the uniform wrapper structural edits keep. The
/// wrapper exists even when no divider sits in it, so a divider can arrive
/// later without re-parenting the editor.
fn build_cell(spans: &[Span], align: Align, header: bool) -> (gtk::Overlay, gtk::TextView) {
    let view = gtk::TextView::new();
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.add_css_class("penguin-table-cell");
    if header {
        view.add_css_class("penguin-table-header");
    }
    richbuffer::install_styles(&view.buffer());
    fill_cell(&view, spans);
    justify(&view, align);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&view));
    (overlay, view)
}

impl TableWidget {
    /// Builds the grid for `data`, filling its cells with the data's text.
    pub fn new(data: &TableData) -> TableWidget {
        let columns = data.rows.first().map_or(0, |line| line.cells.len());
        let grid = gtk::Grid::new();
        grid.add_css_class("penguin-table");
        let alignments: Vec<Vec<Align>> = data
            .rows
            .iter()
            .map(|line| {
                let mut row = line.alignments.clone();
                row.resize(line.cells.len(), Align::Left);
                row
            })
            .collect();
        let mut cells = Vec::new();
        let mut overlays = Vec::new();
        for (row, line) in data.rows.iter().enumerate() {
            let mut views = Vec::new();
            let mut wrappers = Vec::new();
            for (col, cell) in line.cells.iter().enumerate() {
                let (overlay, view) = build_cell(cell, alignments[row][col], line.header);
                grid.attach(&overlay, col as i32, row as i32, 1, 1);
                views.push(view);
                wrappers.push(overlay);
            }
            cells.push(views);
            overlays.push(wrappers);
        }
        let container = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .build();
        container.add_css_class("penguin-table-scroll");
        container.set_child(Some(&grid));
        let widget = TableWidget {
            container,

            grid,
            cells: std::cell::RefCell::new(cells),
            overlays: std::cell::RefCell::new(overlays),
            handles: std::cell::RefCell::new(Vec::new()),
            drag: std::cell::RefCell::new(None),
            headers: std::cell::RefCell::new(data.rows.iter().map(|line| line.header).collect()),
            alignments: std::cell::RefCell::new(alignments),
            anchor: std::cell::RefCell::new(None),
            typing: std::cell::RefCell::new(None),
            body: std::cell::RefCell::new(None),
            measures: std::cell::RefCell::new(vec![None; columns]),
            #[cfg(test)]
            measure_count: std::cell::Cell::new(0),
            #[cfg(test)]
            x11_present_count: std::cell::Cell::new(0),
            usable: std::cell::Cell::new(0),
            sizing: std::cell::RefCell::new(TableSizing::default()),
            reflow_pending: std::cell::Cell::new(false),
            pending_pastes: std::cell::RefCell::new(Vec::new()),
            cells_changed: std::cell::RefCell::new(Vec::new()),
            focused: std::cell::RefCell::new(Vec::new()),
            cells_wired: std::cell::Cell::new(false),
            can_grow: std::cell::RefCell::new(None),
            structure_undo: std::cell::RefCell::new(Vec::new()),
            structure_redo: std::cell::RefCell::new(Vec::new()),
            applying_structure: std::cell::Cell::new(false),
            replaying_text: std::cell::Cell::new(false),
            structure_actions: std::cell::RefCell::new(None),
            structure_menu_model: std::cell::RefCell::new(None),
            menu_cell: std::cell::RefCell::new(None),
            x11_menu: std::cell::RefCell::new(None),
            x11_proxies: std::cell::RefCell::new(None),
            x11_emoji_chooser: std::cell::RefCell::new(None),
            x11_chooser_cell: std::cell::RefCell::new(None),
        };
        widget.relabel_all();
        widget
    }

    pub(super) fn cell_count(&self) -> usize {
        self.cells.borrow().iter().map(Vec::len).sum()
    }

    pub(crate) fn row_count(&self) -> usize {
        self.cells.borrow().len()
    }

    fn is_attached(&self, overlay: &gtk::Overlay) -> bool {
        overlay.parent().as_ref() == Some(self.grid.upcast_ref())
    }

    /// The grid's width from the positions of the children still attached
    /// to it. The backing matrix is metadata here: GTK owns the positions.
    pub(crate) fn column_count(&self) -> usize {
        let overlays = self.overlays.borrow().clone();
        let mut columns = 0;
        for overlay in overlays.iter().flatten() {
            if self.is_attached(overlay) {
                let position = self.grid.query_child(overlay).0;
                columns = columns.max((position + 1).max(0) as usize);
            }
        }
        columns
    }

    /// Whether the matrices and row metadata still describe one rectangular
    /// grid. The structural primitives refuse to guess when they do not.
    fn shape_is_coherent(&self, rows: usize, columns: usize) -> bool {
        let cells = self.cells.borrow();
        let overlays = self.overlays.borrow();
        let headers = self.headers.borrow();
        let alignments = self.alignments.borrow();
        cells.len() == rows
            && overlays.len() == rows
            && headers.len() == rows
            && alignments.len() == rows
            && cells.iter().all(|line| line.len() == columns)
            && overlays.iter().all(|line| line.len() == columns)
            && alignments.iter().all(|line| line.len() == columns)
    }

    fn normalize_row_minimums(&self, rows: usize) {
        let mut sizing = self.sizing.borrow_mut();
        sizing.row_minimums.truncate(rows);
        sizing.row_minimums.resize(rows, 0);
    }

    /// Keeps exactly one header: the first physical row. The CSS class is
    /// part of the same fact, since the sheet draws what the data reads back.
    fn normalize_headers(&self) {
        {
            let mut headers = self.headers.borrow_mut();
            for (row, header) in headers.iter_mut().enumerate() {
                *header = row == 0;
            }
        }
        let cells = self.cells.borrow().clone();
        for (row, line) in cells.iter().enumerate() {
            for cell in line {
                let header = row == 0;
                if header && !cell.has_css_class("penguin-table-header") {
                    cell.add_css_class("penguin-table-header");
                }
                if !header && cell.has_css_class("penguin-table-header") {
                    cell.remove_css_class("penguin-table-header");
                }
            }
        }
    }

    fn invalidate_measurements(&self) {
        let mut measures = self.measures.borrow_mut();
        for measure in measures.iter_mut() {
            *measure = None;
        }
    }

    /// Starts a structural operation: cancel the drag bookkeeping without
    /// replaying stale offsets, then materialize paste edits while they can
    /// still invalidate structural redo as user input.
    fn prepare_structure_edit(&self, redo: bool) -> bool {
        self.drag.replace(None);
        self.flush_pastes();
        !(redo && self.structure_redo.borrow().is_empty())
    }

    fn clear_structural_redo_for_edit(&self) {
        if !self.applying_structure.get() && !self.replaying_text.get() {
            self.structure_redo.borrow_mut().clear();
        }
    }

    /// Captures a row as data and geometry only. Reading performs any paste
    /// still waiting so the snapshot is what the writer sees.
    fn capture_row(&self, index: usize) -> Option<RowSnapshot> {
        self.flush_pastes();
        let (line, alignments, header, height) = {
            let line = self.cells.borrow().get(index).cloned()?;
            let alignments = self.alignments.borrow().get(index).cloned()?;
            let header = self.headers.borrow().get(index).copied()?;
            let height = self
                .sizing
                .borrow()
                .row_minimums
                .get(index)
                .copied()
                .unwrap_or(0);
            (line, alignments, header, height)
        };
        let cells = line
            .iter()
            .enumerate()
            .map(|(col, cell)| CellSnapshot {
                spans: read_cell(cell),
                align: alignments.get(col).copied().unwrap_or(Align::Left),
            })
            .collect();
        Some(RowSnapshot {
            cells,
            header,
            height,
        })
    }

    /// Captures a column as data and its own geometry share only. The rows
    /// keep their header metadata because a column never moves it.
    fn capture_column(&self, index: usize) -> Option<ColumnSnapshot> {
        self.flush_pastes();
        let (matrix, alignments, share) = {
            let matrix = self.cells.borrow().clone();
            let alignments = self.alignments.borrow().clone();
            let share = match self.sizing.borrow().proportions.as_ref() {
                Some(shares) => shares.get(index).copied(),
                None => None,
            };
            (matrix, alignments, share)
        };
        let mut cells = Vec::with_capacity(matrix.len());
        for (row, line) in matrix.iter().enumerate() {
            let cell = line.get(index)?;
            let align = alignments
                .get(row)
                .and_then(|line| line.get(index))
                .copied()
                .unwrap_or(Align::Left);
            cells.push(CellSnapshot {
                spans: read_cell(cell),
                align,
            });
        }
        Some(ColumnSnapshot { cells, share })
    }

    /// Whether the column geometry vectors still describe the grid's exact
    /// width. Undo playback repairs structure only when its arithmetic has
    /// one entry per column.
    fn column_geometry_is_coherent(&self, columns: usize) -> bool {
        self.measures.borrow().len() == columns
            && self
                .sizing
                .borrow()
                .proportions
                .as_ref()
                .is_none_or(|shares| shares.len() == columns)
    }

    /// Inserts one column in the live grid, optionally restoring captured
    /// content. Restored shares follow the geometry mode current at playback:
    /// automatic geometry stays automatic, while manual geometry takes either
    /// the captured share or the uniform insertion share when none existed.
    fn insert_column_now(self: &Rc<Self>, index: usize, snapshot: Option<&ColumnSnapshot>) -> bool {
        let rows = self.row_count();
        let columns = self.column_count();
        if index > columns
            || rows == 0
            || !self.shape_is_coherent(rows, columns)
            || !self.column_geometry_is_coherent(columns)
            || snapshot.is_some_and(|snapshot| snapshot.cells.len() != rows)
        {
            return false;
        }

        let current_proportions = self.sizing.borrow().proportions.clone();
        let proportions = match current_proportions {
            None => None,
            Some(shares) => {
                let captured = snapshot.and_then(|snapshot| snapshot.share);
                let next = match captured {
                    Some(share) => restored_column_shares(&shares, index, share),
                    None => inserted_column_shares(&shares, index),
                };
                if next.len() != columns + 1 {
                    return false;
                }
                Some(next)
            }
        };

        let headers = self.headers.borrow().clone();
        let mut new_cells = Vec::with_capacity(rows);
        let mut new_overlays = Vec::with_capacity(rows);
        let mut new_alignments = Vec::with_capacity(rows);
        for (row, &header) in headers.iter().enumerate().take(rows) {
            let align = snapshot.map_or(Align::Left, |snapshot| snapshot.cells[row].align);
            let (overlay, cell) = build_cell(&[], align, header);
            if let Some(snapshot) = snapshot {
                // Restored content is table history, not typing for local undo.
                cell.buffer().set_enable_undo(false);
                fill_cell(&cell, &snapshot.cells[row].spans);
                cell.buffer().set_enable_undo(true);
            }
            new_cells.push(cell);
            new_overlays.push(overlay);
            new_alignments.push(align);
        }

        {
            let mut cells = self.cells.borrow_mut();
            let mut overlays = self.overlays.borrow_mut();
            let mut alignments = self.alignments.borrow_mut();
            let mut measures = self.measures.borrow_mut();
            let mut sizing = self.sizing.borrow_mut();
            for row in 0..rows {
                cells[row].insert(index, new_cells[row].clone());
                overlays[row].insert(index, new_overlays[row].clone());
                alignments[row].insert(index, new_alignments[row]);
            }
            measures.insert(index, None);
            sizing.proportions = proportions;
        }

        self.grid.insert_column(index as i32);
        for (row, overlay) in new_overlays.iter().enumerate() {
            self.grid.attach(overlay, index as i32, row as i32, 1, 1);
        }
        if self.cells_wired.get() {
            for cell in &new_cells {
                self.wire_cell(cell);
            }
        }
        self.rebuild_handles();
        self.relabel_all();
        self.invalidate_measurements();
        self.reflow();
        true
    }

    /// Removes one column in place and returns its data capture. The widgets
    /// leave with the grid column; the capture never holds them.
    fn remove_column_now(self: &Rc<Self>, index: usize) -> Option<ColumnSnapshot> {
        let rows = self.row_count();
        let columns = self.column_count();
        if index >= columns
            || rows == 0
            || !self.shape_is_coherent(rows, columns)
            || !self.column_geometry_is_coherent(columns)
        {
            return None;
        }
        let snapshot = self.capture_column(index)?;
        let current_proportions = self.sizing.borrow().proportions.clone();
        let proportions = match current_proportions {
            None => None,
            Some(shares) => {
                let next = removed_column_shares(&shares, index);
                if next.len() != columns.saturating_sub(1) {
                    return None;
                }
                Some(next)
            }
        };

        let mut removed_cells = Vec::with_capacity(rows);
        {
            let mut cells = self.cells.borrow_mut();
            let mut overlays = self.overlays.borrow_mut();
            let mut alignments = self.alignments.borrow_mut();
            let mut measures = self.measures.borrow_mut();
            let mut sizing = self.sizing.borrow_mut();
            for row in 0..rows {
                removed_cells.push(cells[row].remove(index));
                overlays[row].remove(index);
                alignments[row].remove(index);
            }
            measures.remove(index);
            sizing.proportions = proportions;
        }
        for cell in &removed_cells {
            cell.set_im_module(Some("simple"));
        }
        let typing = self
            .typing
            .borrow()
            .as_ref()
            .map(|typing| typing.buffer.clone());
        if typing.is_some_and(|buffer| removed_cells.iter().any(|cell| cell.buffer() == buffer)) {
            self.typing.replace(None);
        }

        self.grid.remove_column(index as i32);
        drop(removed_cells);
        self.rebuild_handles();
        self.relabel_all();
        self.invalidate_measurements();
        self.reflow();
        Some(snapshot)
    }

    /// Focuses a logical cell once the loop breathes. The indices clamp at
    /// execution time because another structural edit may land first.
    fn schedule_focus(self: &Rc<Self>, row: usize, col: usize) {
        let me = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(table) = me.upgrade() else { return };
            let rows = table.row_count();
            let columns = table.column_count();
            if rows == 0 || columns == 0 {
                return;
            }
            let cell = table
                .cells
                .borrow()
                .get(row.min(rows - 1))
                .and_then(|line| line.get(col.min(columns - 1)))
                .cloned();
            if let Some(cell) = cell {
                cell.grab_focus();
            }
        });
    }

    /// Inserts one row in the live grid, optionally restoring its captured
    /// content. Geometry, names and dividers move here; history, focus and
    /// notification are the public operation's consequences.
    fn insert_row_now(self: &Rc<Self>, index: usize, snapshot: Option<&RowSnapshot>) -> bool {
        let rows = self.row_count();
        let columns = self.column_count();
        if index > rows
            || columns == 0
            || !self.shape_is_coherent(rows, columns)
            || snapshot.is_some_and(|snapshot| snapshot.cells.len() != columns)
        {
            return false;
        }
        self.normalize_row_minimums(rows);

        let header = snapshot.map_or(index == 0, |snapshot| snapshot.header);
        let mut new_cells = Vec::with_capacity(columns);
        let mut new_overlays = Vec::with_capacity(columns);
        let mut new_alignments = Vec::with_capacity(columns);
        for col in 0..columns {
            let align = snapshot.map_or(Align::Left, |snapshot| snapshot.cells[col].align);
            let (overlay, cell) = build_cell(&[], align, header);
            if let Some(snapshot) = snapshot {
                // Restored content is table history, not typing for local undo.
                cell.buffer().set_enable_undo(false);
                fill_cell(&cell, &snapshot.cells[col].spans);
                cell.buffer().set_enable_undo(true);
            }
            new_cells.push(cell);
            new_overlays.push(overlay);
            new_alignments.push(align);
        }

        self.cells.borrow_mut().insert(index, new_cells.clone());
        self.overlays
            .borrow_mut()
            .insert(index, new_overlays.clone());
        self.headers.borrow_mut().insert(index, header);
        self.alignments.borrow_mut().insert(index, new_alignments);
        let height = snapshot.map_or(0, |snapshot| snapshot.height);
        self.sizing.borrow_mut().row_minimums.insert(index, height);
        self.normalize_headers();

        self.grid.insert_row(index as i32);
        for (col, overlay) in new_overlays.iter().enumerate() {
            self.grid.attach(overlay, col as i32, index as i32, 1, 1);
        }
        if self.cells_wired.get() {
            for cell in &new_cells {
                self.wire_cell(cell);
            }
        }
        self.rebuild_handles();
        self.relabel_all();
        self.invalidate_measurements();
        self.reflow();
        true
    }

    /// Removes one row in place and returns its data capture. The widgets
    /// leave with the grid row; the capture never holds them.
    fn remove_row_now(self: &Rc<Self>, index: usize) -> Option<RowSnapshot> {
        let rows = self.row_count();
        let columns = self.column_count();
        if index >= rows || columns == 0 || !self.shape_is_coherent(rows, columns) {
            return None;
        }
        self.normalize_row_minimums(rows);
        let snapshot = self.capture_row(index)?;

        let removed_cells = self.cells.borrow_mut().remove(index);
        self.overlays.borrow_mut().remove(index);
        self.headers.borrow_mut().remove(index);
        self.alignments.borrow_mut().remove(index);
        self.sizing.borrow_mut().row_minimums.remove(index);
        for cell in &removed_cells {
            cell.set_im_module(Some("simple"));
        }
        let typing = self
            .typing
            .borrow()
            .as_ref()
            .map(|typing| typing.buffer.clone());
        if typing.is_some_and(|buffer| removed_cells.iter().any(|cell| cell.buffer() == buffer)) {
            self.typing.replace(None);
        }

        self.grid.remove_row(index as i32);
        drop(removed_cells);
        self.normalize_headers();
        self.rebuild_handles();
        self.relabel_all();
        self.invalidate_measurements();
        self.reflow();
        Some(snapshot)
    }

    /// Inserts an empty row at `index`, with focus returning to the column
    /// the writer invoked it from. False when table dimensions or the shared
    /// mounted-cell budget refuse the growth.
    pub(crate) fn insert_row_at(self: &Rc<Self>, index: usize, source_column: usize) -> bool {
        let rows = self.row_count();
        let columns = self.column_count();
        if index > rows || source_column >= columns || !can_insert_row(rows) {
            return false;
        }
        let can_grow = self.can_grow.borrow().clone();
        if can_grow.is_some_and(|can_grow| !can_grow(columns)) {
            return false;
        }
        self.prepare_structure_edit(false);
        self.applying_structure.set(true);
        let inserted = self.insert_row_now(index, None);
        self.applying_structure.set(false);
        if !inserted {
            return false;
        }
        let origin = (index, source_column);
        self.structure_undo
            .borrow_mut()
            .push(StructureEdit::InsertRow {
                index,
                origin,
                snapshot: None,
            });
        self.structure_redo.borrow_mut().clear();
        self.schedule_focus(origin.0, origin.1);
        self.update_structure_actions();
        self.notify_cells_changed();
        true
    }

    /// Removes the row at `index`, capturing its content and manual height
    /// for structural Undo. False when the creation dimensions would be lost.
    pub(crate) fn remove_row_at(self: &Rc<Self>, index: usize, source_column: usize) -> bool {
        let rows = self.row_count();
        let columns = self.column_count();
        if index >= rows || source_column >= columns || !can_remove_row(rows) {
            return false;
        }
        self.prepare_structure_edit(false);
        self.applying_structure.set(true);
        let snapshot = self.remove_row_now(index);
        self.applying_structure.set(false);
        let Some(snapshot) = snapshot else {
            return false;
        };
        let origin = (index, source_column);
        self.structure_undo
            .borrow_mut()
            .push(StructureEdit::RemoveRow {
                index,
                origin,
                snapshot,
            });
        self.structure_redo.borrow_mut().clear();
        self.schedule_focus(origin.0, origin.1);
        self.update_structure_actions();
        self.notify_cells_changed();
        true
    }

    /// Inserts an empty column at `index`, with focus returning to the row
    /// the writer invoked it from. False when table dimensions or the shared
    /// mounted-cell budget refuse the growth.
    pub(crate) fn insert_column_at(self: &Rc<Self>, index: usize, source_row: usize) -> bool {
        let rows = self.row_count();
        let columns = self.column_count();
        if index > columns || source_row >= rows || !can_insert_column(columns) {
            return false;
        }
        let can_grow = self.can_grow.borrow().clone();
        if can_grow.is_some_and(|can_grow| !can_grow(rows)) {
            return false;
        }
        self.prepare_structure_edit(false);
        self.applying_structure.set(true);
        let inserted = self.insert_column_now(index, None);
        self.applying_structure.set(false);
        if !inserted {
            return false;
        }
        let origin = (source_row, index);
        self.structure_undo
            .borrow_mut()
            .push(StructureEdit::InsertColumn {
                index,
                origin,
                snapshot: None,
            });
        self.structure_redo.borrow_mut().clear();
        self.schedule_focus(origin.0, origin.1);
        self.update_structure_actions();
        self.notify_cells_changed();
        true
    }

    /// Removes the column at `index`, capturing its content and manual share
    /// for structural Undo. False when the creation dimensions would be lost.
    pub(crate) fn remove_column_at(self: &Rc<Self>, index: usize, source_row: usize) -> bool {
        let rows = self.row_count();
        let columns = self.column_count();
        if index >= columns || source_row >= rows || !can_remove_column(columns) {
            return false;
        }
        self.prepare_structure_edit(false);
        self.applying_structure.set(true);
        let snapshot = self.remove_column_now(index);
        self.applying_structure.set(false);
        let Some(snapshot) = snapshot else {
            return false;
        };
        let origin = (source_row, index);
        self.structure_undo
            .borrow_mut()
            .push(StructureEdit::RemoveColumn {
                index,
                origin,
                snapshot,
            });
        self.structure_redo.borrow_mut().clear();
        self.schedule_focus(origin.0, origin.1);
        self.update_structure_actions();
        self.notify_cells_changed();
        true
    }

    /// Plays back the newest structural change. Undo of an insertion first
    /// captures what the writer put into that row or column, so Redo returns
    /// it whole.
    pub(crate) fn undo_structure(self: &Rc<Self>) -> bool {
        self.prepare_structure_edit(false);
        self.applying_structure.set(true);
        let entry = self.structure_undo.borrow_mut().pop();
        let mut succeeded = false;
        let mut focus = None;
        if let Some(mut edit) = entry {
            let (worked, origin) = match &mut edit {
                StructureEdit::InsertRow {
                    index,
                    origin,
                    snapshot,
                } => {
                    let captured = self.remove_row_now(*index);
                    let worked = captured.is_some();
                    if let Some(captured) = captured {
                        *snapshot = Some(captured);
                    }
                    (worked, *origin)
                }
                StructureEdit::RemoveRow {
                    index,
                    origin,
                    snapshot,
                } => (self.insert_row_now(*index, Some(&*snapshot)), *origin),
                StructureEdit::InsertColumn {
                    index,
                    origin,
                    snapshot,
                } => {
                    let captured = self.remove_column_now(*index);
                    let worked = captured.is_some();
                    if let Some(captured) = captured {
                        *snapshot = Some(captured);
                    }
                    (worked, *origin)
                }
                StructureEdit::RemoveColumn {
                    index,
                    origin,
                    snapshot,
                } => (self.insert_column_now(*index, Some(&*snapshot)), *origin),
            };
            if worked {
                self.structure_redo.borrow_mut().push(edit);
            } else {
                self.structure_undo.borrow_mut().push(edit);
            }
            succeeded = worked;
            focus = Some(origin);
        }
        self.applying_structure.set(false);
        if succeeded {
            if let Some((row, col)) = focus {
                self.schedule_focus(row, col);
            }
            self.update_structure_actions();
            self.notify_cells_changed();
        }
        succeeded
    }

    /// Replays the newest undone structural change. A paste materialized just
    /// before Redo is a user edit first, and can empty this stack before it runs.
    pub(crate) fn redo_structure(self: &Rc<Self>) -> bool {
        if !self.prepare_structure_edit(true) {
            return false;
        }
        self.applying_structure.set(true);
        let entry = self.structure_redo.borrow_mut().pop();
        let mut succeeded = false;
        let mut focus = None;
        if let Some(mut edit) = entry {
            let (worked, origin) = match &mut edit {
                StructureEdit::InsertRow {
                    index,
                    origin,
                    snapshot,
                } => (self.insert_row_now(*index, snapshot.as_ref()), *origin),
                StructureEdit::RemoveRow { index, origin, .. } => {
                    (self.remove_row_now(*index).is_some(), *origin)
                }
                StructureEdit::InsertColumn {
                    index,
                    origin,
                    snapshot,
                } => (self.insert_column_now(*index, snapshot.as_ref()), *origin),
                StructureEdit::RemoveColumn { index, origin, .. } => {
                    (self.remove_column_now(*index).is_some(), *origin)
                }
            };
            if worked {
                self.structure_undo.borrow_mut().push(edit);
            } else {
                self.structure_redo.borrow_mut().push(edit);
            }
            succeeded = worked;
            focus = Some(origin);
        }
        self.applying_structure.set(false);
        if succeeded {
            if let Some((row, col)) = focus {
                self.schedule_focus(row, col);
            }
            self.update_structure_actions();
            self.notify_cells_changed();
        }
        succeeded
    }

    /// The six structure rows of a cell's context menu: the four insertions
    /// in one section, the two deletions in the next. One shared model
    /// serves every cell because the target never lives in the model: it
    /// is the table's own memory of the cell the menu was offered from.
    fn append_structure_sections(menu: &gio::Menu) {
        let inserts = gio::Menu::new();
        for (label, name) in [
            (gettext("Insert Row Above"), "insert-row-above"),
            (gettext("Insert Row Below"), "insert-row-below"),
            (gettext("Insert Column Before"), "insert-column-before"),
            (gettext("Insert Column After"), "insert-column-after"),
        ] {
            let item = gio::MenuItem::new(Some(&label), None);
            item.set_action_and_target_value(Some(&format!("table.{name}")), None);
            inserts.append_item(&item);
        }
        menu.append_section(None, &inserts);
        let deletions = gio::Menu::new();
        for (label, name) in [
            (gettext("Delete Row"), "delete-row"),
            (gettext("Delete Column"), "delete-column"),
        ] {
            let item = gio::MenuItem::new(Some(&label), None);
            item.set_action_and_target_value(Some(&format!("table.{name}")), None);
            deletions.append_item(&item);
        }
        menu.append_section(None, &deletions);
    }

    fn structure_menu() -> gio::Menu {
        let menu = gio::Menu::new();
        Self::append_structure_sections(&menu);
        menu
    }

    /// GTK's standard editing rows followed by the table rows. The first
    /// eight labels come from GTK's own translation domain rather than
    /// becoming new strings of this application.
    fn x11_menu_model() -> gio::Menu {
        let menu = gio::Menu::new();
        let editing = gio::Menu::new();
        for (msgid, action, icon) in [
            ("Cu_t", "cell.cut", "edit-cut-symbolic"),
            ("_Copy", "cell.copy", "edit-copy-symbolic"),
            ("_Paste", "cell.paste", "edit-paste-symbolic"),
            ("_Delete", "cell.delete", "edit-delete-symbolic"),
        ] {
            editing.append_item(&gtk_menu_item(
                &gettextrs::dgettext("gtk40", msgid),
                action,
                icon,
            ));
        }
        menu.append_section(None, &editing);

        let history = gio::Menu::new();
        for (msgid, action, icon) in [
            ("_Undo", "cell.undo", "edit-undo-symbolic"),
            ("_Redo", "cell.redo", "edit-redo-symbolic"),
        ] {
            history.append_item(&gtk_menu_item(
                &gettextrs::dgettext("gtk40", msgid),
                action,
                icon,
            ));
        }
        menu.append_section(None, &history);

        let general = gio::Menu::new();
        general.append_item(&gtk_menu_item(
            &gettextrs::dgettext("gtk40", "Select _All"),
            "cell.select-all",
            "edit-select-all-symbolic",
        ));
        let emoji = gtk_menu_item(
            &gettextrs::dgettext("gtk40", "Insert _Emoji"),
            "cell.insert-emoji",
            "face-smile-symbolic",
        );
        emoji.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
        general.append_item(&emoji);
        menu.append_section(None, &general);

        Self::append_structure_sections(&menu);
        menu
    }

    /// Installs the six structure actions and the one model every cell
    /// shows. The container registration is the design's shared ancestor;
    /// activation relies on the per-cell registration in `wire_cell`
    /// instead, because a text view carries class actions of its own and
    /// GTK never repairs the parent link of the muxer they cost it. Each
    /// activation captures the table weakly: the actions are kept by the
    /// table itself, and a strong capture would hold it alive after the
    /// body deleted it.
    fn install_structure_menu(self: &Rc<Self>) {
        let actions = gio::SimpleActionGroup::new();
        for name in [
            "insert-row-above",
            "insert-row-below",
            "insert-column-before",
            "insert-column-after",
            "delete-row",
            "delete-column",
        ] {
            let action = gio::SimpleAction::new(name, None);
            let me = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(table) = me.upgrade() {
                    table.activate_structure_action(name);
                }
            });
            actions.add_action(&action);
        }
        self.container.insert_action_group("table", Some(&actions));
        self.structure_actions.replace(Some(actions));
        self.structure_menu_model
            .replace(Some(Self::structure_menu()));
        self.update_structure_actions();
    }

    /// The cell the structure menu acts on. Taking the focus counts as
    /// pointing: a keyboard writer never opens the menu to aim it.
    fn set_menu_cell(&self, cell: &gtk::TextView) {
        self.menu_cell.replace(Some(cell.downgrade()));
    }

    /// Points the structure actions at `cell` for the menu about to open:
    /// the sensitivity answers the table's shape and budget of this moment,
    /// and the items take their accessibility names on Linux.
    pub(crate) fn offer_structure_menu(self: &Rc<Self>, cell: &gtk::TextView) {
        self.set_menu_cell(cell);
        self.update_structure_actions();
        #[cfg(target_os = "linux")]
        crate::ui::name_menu_items_under(cell);
    }

    /// One structure action fired. The target is the cell the menu was
    /// last offered from, resolved to its position now: a cell whose row
    /// or column has since gone is not a position, and edits nothing.
    fn activate_structure_action(self: &Rc<Self>, name: &str) {
        let cell = self
            .menu_cell
            .borrow()
            .as_ref()
            .and_then(|cell| cell.upgrade());
        let Some(cell) = cell else { return };
        let Some((row, col)) = self.cell_position(&cell) else {
            return;
        };
        match name {
            "insert-row-above" => {
                self.insert_row_at(row, col);
            }
            "insert-row-below" => {
                self.insert_row_at(row + 1, col);
            }
            "insert-column-before" => {
                self.insert_column_at(col, row);
            }
            "insert-column-after" => {
                self.insert_column_at(col + 1, row);
            }
            "delete-row" => {
                self.remove_row_at(row, col);
            }
            "delete-column" => {
                self.remove_column_at(col, row);
            }
            _ => {}
        }
    }

    /// The sensitivity of the six actions at the table's current shape:
    /// insertions stop at the creation dimensions, and where the shared
    /// budget cannot pay for the new row's or column's cells; deletions
    /// stop at the minimums. Asking the budget costs nothing when no
    /// composer registered one, the same rule the mutations apply.
    fn update_structure_actions(&self) {
        let actions = self.structure_actions.borrow().clone();
        let Some(actions) = actions else { return };
        let rows = self.row_count();
        let columns = self.column_count();
        let can_grow = self.can_grow.borrow().clone();
        let affords = |cost: usize| can_grow.as_ref().is_none_or(|can_grow| can_grow(cost));
        let insert_row = can_insert_row(rows) && affords(columns);
        let insert_column = can_insert_column(columns) && affords(rows);
        for (name, enabled) in [
            ("insert-row-above", insert_row),
            ("insert-row-below", insert_row),
            ("insert-column-before", insert_column),
            ("insert-column-after", insert_column),
            ("delete-row", can_remove_row(rows)),
            ("delete-column", can_remove_column(columns)),
        ] {
            if let Some(action) = actions
                .lookup_action(name)
                .and_then(|action| action.downcast::<gio::SimpleAction>().ok())
            {
                action.set_enabled(enabled);
            }
        }
    }

    /// Whether the anchor still carries this table in a body. A copied or
    /// removed table keeps widgets alive only as objects, not as a menu target.
    fn is_mounted(&self) -> bool {
        self.anchor
            .borrow()
            .as_ref()
            .is_some_and(|anchor| !anchor.is_deleted())
    }

    fn live_menu_cell(&self, cell: &gtk::TextView) -> bool {
        self.is_mounted() && self.cell_position(cell).is_some()
    }

    fn body_widget(&self) -> Option<gtk::TextView> {
        self.body.borrow().as_ref().and_then(|body| body.upgrade())
    }

    /// Updates the cell's own class actions the way GTK does before it
    /// opens its native menu, since the proxy rows delegate to them.
    fn update_native_menu_actions(cell: &gtk::TextView) {
        let state = cell_menu_state(cell);
        // Insert Emoji is missing here on purpose: the manual menu never
        // delegates to it, since its chooser is the body-parented one, and
        // outside X11 GTK's own menu keeps the action's state by itself.
        for (name, enabled) in [
            ("clipboard.cut", state.selection && state.editable),
            ("clipboard.copy", state.selection),
            ("clipboard.paste", state.paste),
            ("selection.delete", state.selection && state.editable),
            ("selection.select-all", state.chars),
        ] {
            cell.action_set_enabled(name, enabled);
        }
    }

    /// Sensitivity of the proxy rows immediately before presentation.
    /// Undo and Redo count the local text history only, exactly like the
    /// native rows they mirror: structural history answers Ctrl+Z/Ctrl+Y,
    /// never a menu row that speaks of text.
    fn update_x11_proxy_actions(&self, actions: &gio::SimpleActionGroup, cell: &gtk::TextView) {
        let state = cell_menu_state(cell);
        // GTK's own sensitivity notify includes the editable bit, even
        // though the composer's cells are normally editable throughout.
        let undo = state.editable && cell.buffer().can_undo();
        let redo = state.editable && cell.buffer().can_redo();
        for (name, enabled) in [
            ("cut", state.selection && state.editable),
            ("copy", state.selection),
            ("paste", state.paste),
            ("delete", state.selection && state.editable),
            ("select-all", state.chars),
            ("insert-emoji", state.emoji),
            ("undo", undo),
            ("redo", redo),
        ] {
            if let Some(action) = actions
                .lookup_action(name)
                .and_then(|action| action.downcast::<gio::SimpleAction>().ok())
            {
                action.set_enabled(enabled);
            }
        }
    }

    /// The proxy group of the manual menu, one per table because the
    /// target is never baked into it: like the structural rows, every
    /// activation reads the cell the menu was last offered from. The
    /// table is held weakly, so a destroyed table is simply a no-op
    /// rather than a kept-alive editing surface.
    fn x11_proxy_actions(self: &Rc<Self>) -> gio::SimpleActionGroup {
        let actions = gio::SimpleActionGroup::new();
        for name in [
            "cut",
            "copy",
            "paste",
            "delete",
            "undo",
            "redo",
            "select-all",
            "insert-emoji",
        ] {
            let action = gio::SimpleAction::new(name, None);
            let me = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(table) = me.upgrade() {
                    table.activate_x11_proxy(name);
                }
            });
            actions.add_action(&action);
        }
        actions
    }

    /// One standard row fired through its proxy. Editing rows delegate to
    /// the class actions of the cell the menu was offered from; Undo and
    /// Redo keep the native row's textual meaning: they flatten pending
    /// pastes first and replay the local history under the same guard the
    /// cell key handler uses, but they never reach structural history,
    /// which belongs to Ctrl+Z/Ctrl+Y alone. A removed or unmounted target
    /// answers nothing. Because the menu is parented to the body, GTK's
    /// popdown moves focus there, so the menu is dropped first, whatever
    /// order the real close runs in, and every editing row hands focus
    /// back to the live target cell it spoke for.
    fn activate_x11_proxy(self: &Rc<Self>, name: &str) {
        let cell = self
            .menu_cell
            .borrow()
            .as_ref()
            .and_then(|target| target.upgrade());
        let Some(cell) = cell else {
            return;
        };
        if !self.live_menu_cell(&cell) {
            return;
        }
        // cascade_popdown grabs focus to the popover's parent, the body,
        // whenever the menu hides, and a focus leaving the popover menu
        // hides it again. Closing it first here makes both cascades land
        // before the restoration below rather than after it.
        if let Some(popover) = self.x11_menu.borrow().as_ref()
            && popover.is_visible()
        {
            popover.popdown();
        }
        let mut restore_focus = true;
        match name {
            "cut" | "copy" | "paste" | "delete" | "select-all" => {
                let native = match name {
                    "cut" => "clipboard.cut",
                    "copy" => "clipboard.copy",
                    "paste" => "clipboard.paste",
                    "delete" => "selection.delete",
                    _ => "selection.select-all",
                };
                Self::update_native_menu_actions(&cell);
                let _ = cell.activate_action(native, None);
            }
            "insert-emoji" => {
                // The chooser it opens belongs to the body, never to
                // GTK's own action: that one parents it to the embedded
                // cell, and X11 takes the popup down as it appears. The
                // presentation owns focus while the chooser is open.
                restore_focus = false;
                self.present_x11_emoji_chooser(&cell);
            }
            "undo" | "redo" => {
                self.flush_pastes();
                let buffer = cell.buffer();
                // GTK's rows answer in editable views alone.
                let can = cell.is_editable()
                    && if name == "undo" {
                        buffer.can_undo()
                    } else {
                        buffer.can_redo()
                    };
                if can {
                    self.replaying_text.set(true);
                    if name == "undo" {
                        buffer.undo();
                    } else {
                        buffer.redo();
                    }
                    self.replaying_text.set(false);
                }
            }
            _ => {}
        }
        if restore_focus {
            cell.grab_focus();
        }
        // Every activation shifts what the rows may do: Undo lights Redo,
        // a cut empties the selection it rode on. A menu still open after
        // the click reads the fresh state, never the one it was drawn with.
        if let Some(actions) = self.x11_proxies.borrow().as_ref() {
            self.update_x11_proxy_actions(actions, &cell);
        }
    }

    /// Closes the manual popups when one is open. True means the key or
    /// destruction that asked for it had a visible popup to spend itself
    /// on, menu or chooser alike, since Escape cancels either without
    /// leaving the table. The popovers themselves stay parented to the
    /// body for reuse, the way GTK keeps the native one per text view.
    fn close_x11_menu(&self) -> bool {
        let popover = self.x11_menu.borrow().clone();
        let chooser = self.x11_emoji_chooser.borrow().clone();
        let mut spent = false;
        if let Some(chooser) = chooser
            && chooser.is_visible()
        {
            chooser.popdown();
            spent = true;
        }
        if let Some(popover) = popover
            && popover.is_visible()
        {
            popover.popdown();
            spent = true;
        }
        spent
    }

    /// Hides and unparents the manual popups without waiting for the
    /// table object to die: a focus target or an Undo snapshot can keep
    /// it alive long after its anchor is deleted, and the body must not
    /// keep hosting popups of a table that is no longer in it. Logical
    /// deletion, prune, is the caller; Drop is the backstop.
    fn release_x11_overlays(&self) {
        if let Some(chooser) = self.x11_emoji_chooser.borrow().as_ref() {
            chooser.popdown();
            if chooser.parent().is_some() {
                chooser.unparent();
            }
        }
        if let Some(popover) = self.x11_menu.borrow().as_ref() {
            popover.popdown();
            if popover.parent().is_some() {
                popover.unparent();
            }
        }
    }

    /// GTK's own anchor for the chooser, recreated step for step: the
    /// cursor rectangle clamped to the visible part of the cell, or a
    /// zero-size point in the middle of what is visible when the cursor
    /// is scrolled away. The rectangle is delivered in the body's
    /// coordinates, because the chooser is parented there.
    fn chooser_rect_in_body(cell: &gtk::TextView, body: &gtk::TextView) -> Option<gdk::Rectangle> {
        let buffer = cell.buffer();
        let insert = buffer.iter_at_mark(&buffer.get_insert());
        let place = cell.iter_location(&insert);
        let (x, y) =
            cell.buffer_to_window_coords(gtk::TextWindowType::Widget, place.x(), place.y());
        let cursor = gdk::Rectangle::new(x, y, place.width().max(1), place.height().max(1));
        let visible = cell.visible_rect();
        let (vx, vy) =
            cell.buffer_to_window_coords(gtk::TextWindowType::Widget, visible.x(), visible.y());
        let showing = gdk::Rectangle::new(vx, vy, visible.width(), visible.height());
        let in_cell = match showing.intersect(&cursor) {
            Some(clamped) => clamped,
            None => gdk::Rectangle::new(showing.width() / 2, showing.height() / 2, 0, 0),
        };
        Self::menu_rect_in_body(cell, body, in_cell)
    }

    /// The table's one emoji chooser, built the first time the manual
    /// menu needs it and parented to the outer body for the same reason
    /// the menu is: childed to the embedded cell, X11 would take it down
    /// with the popover it cannot keep. A pick types like GTK's own
    /// handler, selection first, then the emoji at the cursor, one
    /// undoable step, into the cell the chooser was opened from.
    fn build_x11_emoji_chooser(self: &Rc<Self>, body: &gtk::TextView) -> gtk::EmojiChooser {
        let chooser = gtk::EmojiChooser::new();
        chooser.set_parent(body);
        // Escape is the keyboard-cancel path: GTK's own popover handler
        // closes on the bare keyval whatever modifiers ride with it, and
        // it sits in the bubble phase, so it answers even the presses
        // this capture controller lets pass. Intercepting them all keeps
        // the cancel's focus behavior consistent: the popdown cascade
        // would otherwise leave focus in the body the chooser is parented
        // to, and the grab after popdown returns the keyboard to the cell
        // the chooser serves. Cancelling by clicking another widget never
        // passes through here, so nothing steals that focus back.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        let weak_chooser = chooser.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key != gdk::Key::Escape {
                return glib::Propagation::Proceed;
            }
            if let Some(chooser) = weak_chooser.upgrade() {
                chooser.popdown();
            }
            if let Some(table) = me.upgrade() {
                let cell = table
                    .x11_chooser_cell
                    .borrow()
                    .as_ref()
                    .and_then(|target| target.upgrade());
                if let Some(cell) = cell
                    && table.live_menu_cell(&cell)
                {
                    cell.grab_focus();
                }
            }
            glib::Propagation::Stop
        });
        chooser.add_controller(keys);
        let me = Rc::downgrade(self);
        chooser.connect_emoji_picked(move |chooser, emoji| {
            chooser.popdown();
            let Some(table) = me.upgrade() else {
                return;
            };
            let cell = table
                .x11_chooser_cell
                .borrow()
                .as_ref()
                .and_then(|target| target.upgrade());
            let Some(cell) = cell else {
                return;
            };
            if !table.live_menu_cell(&cell) {
                return;
            }
            cell.grab_focus();
            let buffer = cell.buffer();
            buffer.begin_user_action();
            buffer.delete_selection(true, true);
            buffer.insert_at_cursor(emoji);
            buffer.end_user_action();
        });
        chooser
    }

    /// Opens the chooser for `cell` the way GTK's own Insert Emoji does,
    /// except for where it is anchored. False-ish silent returns are the
    /// stale-hierarchy answers: no body, no position, no presentation.
    /// GTK binds the keys and enables the row only for editable views
    /// without the no-emoji hint, so the same gate answers here. The cell
    /// takes focus before the popup: the chooser is a body-parented
    /// surface like the menu, and the keyboard must belong to the cell it
    /// types into both while it is open and once it leaves.
    fn present_x11_emoji_chooser(self: &Rc<Self>, cell: &gtk::TextView) {
        if !self.live_menu_cell(cell) {
            return;
        }
        if !cell_menu_state(cell).emoji {
            return;
        }
        let Some(body) = self.body_widget() else {
            return;
        };
        let existing = self.x11_emoji_chooser.borrow().clone();
        let chooser = match existing {
            Some(chooser) => chooser,
            None => {
                let chooser = self.build_x11_emoji_chooser(&body);
                self.x11_emoji_chooser.replace(Some(chooser.clone()));
                chooser
            }
        };
        let Some(rect) = Self::chooser_rect_in_body(cell, &body) else {
            return;
        };
        self.x11_chooser_cell.replace(Some(cell.downgrade()));
        cell.grab_focus();
        chooser.set_pointing_to(Some(&rect));
        chooser.popup();
    }

    /// Moves `rect` from the cell's coordinates into the body's. None is
    /// the stale-hierarchy answer: there is no safe position to present at.
    fn menu_rect_in_body(
        cell: &gtk::TextView,
        body: &gtk::TextView,
        rect: gdk::Rectangle,
    ) -> Option<gdk::Rectangle> {
        let origin = cell.compute_point(
            body,
            &gtk::graphene::Point::new(rect.x() as f32, rect.y() as f32),
        )?;
        Some(gdk::Rectangle::new(
            origin.x().round() as i32,
            origin.y().round() as i32,
            rect.width().max(1),
            rect.height().max(1),
        ))
    }

    /// GTK's keyboard position: the visible insertion cursor, converted
    /// from buffer to widget coordinates first, or the cell's own bounds
    /// when that cursor is outside the visible text.
    fn keyboard_menu_rect(cell: &gtk::TextView, body: &gtk::TextView) -> Option<gdk::Rectangle> {
        let buffer = cell.buffer();
        let insert = buffer.iter_at_mark(&buffer.get_insert());
        let place = cell.iter_location(&insert);
        let visible = cell.visible_rect();
        let insert_visible = place.x() + place.width() > visible.x()
            && place.x() < visible.x() + visible.width()
            && place.y() + place.height() > visible.y()
            && place.y() < visible.y() + visible.height();
        let in_cell = if insert_visible {
            let (x, y) =
                cell.buffer_to_window_coords(gtk::TextWindowType::Widget, place.x(), place.y());
            gdk::Rectangle::new(x, y, place.width().max(1), place.height().max(1))
        } else {
            gdk::Rectangle::new(0, 0, cell.width().max(1), cell.height().max(1))
        };
        Self::menu_rect_in_body(cell, body, in_cell)
    }

    /// The table's one manual menu, built the first time a presentation
    /// needs it and reused after that, as GTK reuses the native popover
    /// of a text view.
    fn build_x11_menu(self: &Rc<Self>, body: &gtk::TextView) -> gtk::PopoverMenu {
        let model = Self::x11_menu_model();
        let popover = gtk::PopoverMenu::from_model(Some(&model));
        let proxies = self.x11_proxy_actions();
        popover.insert_action_group("cell", Some(&proxies));
        self.x11_proxies.replace(Some(proxies));
        let structure = self.structure_actions.borrow().clone();
        if let Some(actions) = structure {
            popover.insert_action_group("table", Some(&actions));
        }
        crate::ui::name_menu_items(&popover);
        // GTK/X11 closes popovers childed to embedded text views; anchor this one to the outer body.
        popover.set_parent(body);
        popover.set_position(gtk::PositionType::Bottom);
        popover.set_has_arrow(false);
        popover.set_halign(gtk::Align::Start);
        popover.update_property(&[gtk::accessible::Property::Label(&gettextrs::dgettext(
            "gtk40",
            "Context menu",
        ))]);

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        let weak_popover = popover.downgrade();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let significant = modifiers & gtk::accelerator_get_default_mod_mask();
            if key != gdk::Key::Escape || !significant.is_empty() {
                return glib::Propagation::Proceed;
            }
            if let Some(popover) = weak_popover.upgrade() {
                popover.popdown();
            }
            if let Some(cell) = me
                .upgrade()
                .and_then(|table| table.menu_cell.borrow().as_ref().and_then(|c| c.upgrade()))
            {
                cell.grab_focus();
            }
            glib::Propagation::Stop
        });
        popover.add_controller(keys);
        popover
    }

    /// Presents the manual menu at a rectangle already expressed in the
    /// body's coordinates, updating every row's sensitivity for the cell
    /// it is offered from first.
    fn present_x11_menu(
        self: &Rc<Self>,
        cell: &gtk::TextView,
        body: &gtk::TextView,
        rect: gdk::Rectangle,
    ) {
        if !self.live_menu_cell(cell) {
            return;
        }
        let existing = self.x11_menu.borrow().clone();
        let popover = match existing {
            Some(popover) => popover,
            None => {
                let popover = self.build_x11_menu(body);
                self.x11_menu.replace(Some(popover.clone()));
                popover
            }
        };
        if let Some(proxies) = self.x11_proxies.borrow().clone() {
            self.update_x11_proxy_actions(&proxies, cell);
        }
        Self::update_native_menu_actions(cell);
        self.update_structure_actions();
        #[cfg(test)]
        self.x11_present_count.set(self.x11_present_count.get() + 1);
        let _ = safe_popup_at(&popover, &rect);
    }

    /// Offers the manual menu for a secondary click at `(x, y)` in the
    /// cell, or for GTK's internal path on backends that do not need the
    /// workaround. The click target is captured before either path opens.
    fn offer_click_menu(self: &Rc<Self>, cell: &gtk::TextView, x: f64, y: f64) -> bool {
        self.offer_structure_menu(cell);
        if !on_x11() || !self.live_menu_cell(cell) {
            return false;
        }
        let Some(body) = self.body_widget() else {
            return false;
        };
        let Some(origin) =
            cell.compute_point(&body, &gtk::graphene::Point::new(x as f32, y as f32))
        else {
            return false;
        };
        let rect = gdk::Rectangle::new(origin.x().round() as i32, origin.y().round() as i32, 1, 1);
        self.present_x11_menu(cell, &body, rect);
        true
    }

    /// Offers the manual menu at the keyboard cursor on X11. False means
    /// the native Wayland/backend path may still handle the key.
    fn offer_keyboard_menu(self: &Rc<Self>, cell: &gtk::TextView) -> bool {
        self.offer_structure_menu(cell);
        if !on_x11() || !self.live_menu_cell(cell) {
            return false;
        }
        let Some(body) = self.body_widget() else {
            return false;
        };
        let Some(rect) = Self::keyboard_menu_rect(cell, &body) else {
            return false;
        };
        self.present_x11_menu(cell, &body, rect);
        true
    }

    #[cfg(test)]
    pub(crate) fn structure_action_enabled_for_test(&self, name: &str) -> bool {
        self.structure_actions
            .borrow()
            .as_ref()
            .and_then(|actions| actions.lookup_action(name))
            .and_then(|action| action.downcast::<gio::SimpleAction>().ok())
            .is_some_and(|action| action.is_enabled())
    }

    #[cfg(test)]
    pub(crate) fn menu_target_is_for_test(&self, cell: &gtk::TextView) -> bool {
        self.menu_cell
            .borrow()
            .as_ref()
            .and_then(|target| target.upgrade())
            .is_some_and(|target| target == *cell)
    }

    #[cfg(test)]
    pub(crate) fn measure_count(&self) -> usize {
        self.measure_count.get()
    }

    #[cfg(test)]
    pub(crate) fn x11_present_count(&self) -> usize {
        self.x11_present_count.get()
    }

    /// The writer's geometry, as Undo snapshots it.
    pub(super) fn sizing(&self) -> TableSizing {
        self.sizing.borrow().clone()
    }

    /// Puts back the writer's geometry and lays the grid out again.
    pub(super) fn set_sizing(&self, sizing: TableSizing) {
        self.sizing.replace(sizing);
        self.reflow();
    }

    /// The widths the first row currently asks for. A table just built
    /// has no fit yet, and negative requests mean the drag must wait.
    fn current_widths(&self) -> Vec<i32> {
        let first = self.cells.borrow().first().cloned();
        first
            .map(|line| line.iter().map(|cell| cell.width_request()).collect())
            .unwrap_or_default()
    }

    /// The height a row shows at, or its manual request while layout is
    /// still catching up.
    fn row_height(&self, row: usize) -> i32 {
        let line = self.cells.borrow().get(row).cloned();
        let shown = line
            .map(|line| line.iter().map(|cell| cell.height()).max().unwrap_or(0))
            .unwrap_or(0);
        if shown > 0 {
            return shown;
        }
        self.sizing()
            .row_minimums
            .get(row)
            .copied()
            .unwrap_or(1)
            .max(1)
    }

    fn horizontal_sign(&self) -> i32 {
        match self.grid.direction() {
            gtk::TextDirection::Rtl => -1,
            _ => 1,
        }
    }

    /// Moves a column divider by `delta`, keeping the two affected
    /// columns' sum and saving their new shares of the whole table.
    fn move_column(&self, col: usize, delta: i32) {
        let widths = self.current_widths();
        let minimums = self.minimums();
        if widths.len() != minimums.len()
            || col + 1 >= widths.len()
            || widths.iter().any(|width| *width <= 0)
            || widths[col] < minimums[col]
            || widths[col + 1] < minimums[col + 1]
        {
            return;
        }
        let next = adjacent_widths(&widths, &minimums, col, delta);
        let sum: i32 = next.iter().sum();
        if sum <= 0 {
            return;
        }
        let mut sizing = self.sizing();
        sizing.proportions = Some(
            next.iter()
                .map(|width| f64::from(*width) / f64::from(sum))
                .collect(),
        );
        self.set_sizing(sizing);
    }

    fn set_row_minimum(&self, row: usize, height: i32) {
        let mut sizing = self.sizing();
        let rows = self.row_count();
        if sizing.row_minimums.len() < rows {
            sizing.row_minimums.resize(rows, 0);
        }
        if row < sizing.row_minimums.len() {
            sizing.row_minimums[row] = height;
            self.set_sizing(sizing);
        }
    }

    /// Moves a row divider by `delta`. Once a manual minimum is set,
    /// repeated keys move that minimum even when overflowing text makes
    /// the actual row taller.
    fn move_row(&self, row: usize, delta: i32) {
        let sizing = self.sizing();
        let current = sizing
            .row_minimums
            .get(row)
            .copied()
            .filter(|height| *height > 0)
            .unwrap_or_else(|| self.row_height(row));
        let next = current.saturating_add(delta).clamp(1, 4096);
        self.set_row_minimum(row, next);
    }

    /// Enter or a double press on a divider restores its automatic edge.
    fn reset_divider(&self, divider: Divider) {
        match divider {
            Divider::Column(_) => {
                let mut sizing = self.sizing();
                sizing.proportions = None;
                self.set_sizing(sizing);
            }
            Divider::Row(row) => self.set_row_minimum(row, 0),
        }
    }

    /// One arrow press on a handle. Horizontal arrows are physical, so
    /// their sign follows the grid's text direction.
    fn resize_key(&self, divider: Divider, key: gdk::Key) -> bool {
        match (divider, key) {
            (Divider::Column(col), gdk::Key::Right) => {
                self.move_column(col, 12 * self.horizontal_sign());
                true
            }
            (Divider::Column(col), gdk::Key::Left) => {
                self.move_column(col, -12 * self.horizontal_sign());
                true
            }
            (Divider::Row(row), gdk::Key::Down) => {
                self.move_row(row, 12);
                true
            }
            (Divider::Row(row), gdk::Key::Up) => {
                self.move_row(row, -12);
                true
            }
            _ => false,
        }
    }

    fn focus_divider(&self, divider: Divider) -> bool {
        let button = self
            .handles
            .borrow()
            .iter()
            .find(|handle| handle.divider == divider)
            .map(|handle| handle.button.clone());
        let Some(button) = button else { return false };
        button.grab_focus();
        true
    }

    /// The cell beside a handle, where Escape puts the writing focus back.
    fn focus_adjacent_cell(&self, divider: Divider) -> bool {
        let cell = {
            let cells = self.cells.borrow();
            match divider {
                Divider::Column(col) => cells.first().and_then(|line| line.get(col)).cloned(),
                Divider::Row(row) => cells.get(row).and_then(|line| line.first()).cloned(),
            }
        };
        let Some(cell) = cell else { return false };
        cell.grab_focus();
        true
    }

    #[cfg(test)]
    pub(crate) fn column_handle(&self, col: usize) -> Option<gtk::Button> {
        self.handles
            .borrow()
            .iter()
            .find(|handle| handle.divider == Divider::Column(col))
            .map(|handle| handle.button.clone())
    }

    #[cfg(test)]
    pub(crate) fn row_handle(&self, row: usize) -> Option<gtk::Button> {
        self.handles
            .borrow()
            .iter()
            .find(|handle| handle.divider == Divider::Row(row))
            .map(|handle| handle.button.clone())
    }

    #[cfg(test)]
    pub(crate) fn drag_controller(&self) -> Option<gtk::GestureDrag> {
        let controllers = self.grid.observe_controllers();
        for index in 0..controllers.n_items() {
            if let Some(drag) = controllers
                .item(index)
                .and_then(|object| object.downcast::<gtk::GestureDrag>().ok())
            {
                return Some(drag);
            }
        }
        None
    }

    #[cfg(test)]
    pub(crate) fn grid_key_controller(&self) -> Option<gtk::EventControllerKey> {
        let controllers = self.grid.observe_controllers();
        for index in 0..controllers.n_items() {
            if let Some(keys) = controllers
                .item(index)
                .and_then(|object| object.downcast::<gtk::EventControllerKey>().ok())
            {
                return Some(keys);
            }
        }
        None
    }

    #[cfg(test)]
    pub(crate) fn column_key_controller(&self, col: usize) -> Option<gtk::EventControllerKey> {
        self.handles
            .borrow()
            .iter()
            .find(|handle| handle.divider == Divider::Column(col))
            .and_then(|handle| handle.keys.borrow().clone())
    }

    #[cfg(test)]
    pub(crate) fn row_key_controller(&self, row: usize) -> Option<gtk::EventControllerKey> {
        self.handles
            .borrow()
            .iter()
            .find(|handle| handle.divider == Divider::Row(row))
            .and_then(|handle| handle.keys.borrow().clone())
    }

    /// Measures one column and keeps it: the widest unbreakable word as
    /// the legible minimum, the widest content as the preference, both
    /// in ink pixels over the cells. `None` marks it stale.
    fn measure_column(&self, col: usize) -> (i32, i32) {
        #[cfg(test)]
        self.measure_count.set(self.measure_count.get() + 1);
        let mut word = 0;
        let mut content = 0;
        let cells = self.cells.borrow().clone();
        for line in &cells {
            if let Some(cell) = line.get(col) {
                let (cell_word, cell_content) = measure_cell(cell);
                word = word.max(cell_word);
                content = content.max(cell_content);
            }
        }
        (word, content)
    }

    /// The width the body last offered, for the mount to tell. Resizes
    /// come far apart, so the fit happens in the same frame rather than
    /// on the idle grouping of typing.
    pub fn offer_width(self: &Rc<Self>, usable: i32) {
        if self.usable.get() != usable {
            self.usable.set(usable);
            self.reflow();
        }
    }

    /// The legible outer width of every column, measuring whichever
    /// columns went stale.
    fn minimums(&self) -> Vec<i32> {
        let columns = self.column_count();
        if columns == 0 {
            return Vec::new();
        }
        {
            let mut measures = self.measures.borrow_mut();
            if measures.len() != columns {
                measures.resize(columns, None);
            }
        }
        for col in 0..columns {
            let stale = self
                .measures
                .borrow()
                .get(col)
                .is_none_or(|measure| measure.is_none());
            if stale {
                let measured = self.measure_column(col);
                if let Some(slot) = self.measures.borrow_mut().get_mut(col) {
                    *slot = Some(measured);
                }
            }
        }
        self.measures
            .borrow()
            .iter()
            .map(|measure| (measure.map_or(0, |measure| measure.0) + CELL_CHROME).max(MIN_COLUMN))
            .collect()
    }

    /// Lays the columns out over the width the body offers: measure what
    /// went stale, share the width by the pure arithmetic the checks
    /// prove, and ask every cell of a column for the same width. One
    /// request is the whole column's width, chrome included, and the
    /// requests sum to the offer: nothing is left for the grid to hand
    /// out its own way.
    pub fn reflow(&self) {
        let usable = self.usable.get();
        let cells = self.cells.borrow().clone();
        let Some(columns) = cells.first().map(|line| line.len()) else {
            return;
        };
        if usable <= 0 || columns == 0 {
            return;
        }
        let minimums = self.minimums();
        let measures = self.measures.borrow();
        let preferences: Vec<i32> = (0..columns)
            .map(|col| measures[col].map_or(0, |measure| measure.1) + CELL_CHROME)
            .collect();
        drop(measures);
        let sizing = self.sizing();
        let (widths, scrolls) = distribute_widths(
            usable,
            &minimums,
            &preferences,
            sizing.proportions.as_deref(),
        );
        for (col, width) in widths.iter().enumerate() {
            for line in &cells {
                if let Some(cell) = line.get(col)
                    && cell.width_request() != *width
                {
                    cell.set_width_request(*width);
                }
            }
        }
        for (row, line) in cells.iter().enumerate() {
            let minimum = sizing.row_minimums.get(row).copied().unwrap_or(0);
            let request = match minimum > 0 {
                true => minimum.max(1),
                false => -1,
            };
            for cell in line {
                if cell.height_request() != request {
                    cell.set_height_request(request);
                }
            }
        }
        // The scroller asks only for the width the arithmetic chose: an
        // automatic table starts proportionally, content grows it, and
        // only illegible minimums make it wider than the letter. When no
        // column is out of reach the bar stays off entirely rather than
        // trusting GTK's transient natural-width measurement.
        let table_width: i32 = widths.iter().sum();
        let container_width = table_width.min(usable);
        if self.container.min_content_width() != container_width {
            self.container.set_min_content_width(container_width);
        }
        let policy = match scrolls {
            true => gtk::PolicyType::Automatic,
            false => gtk::PolicyType::Never,
        };
        if self.container.hscrollbar_policy() != policy {
            self.container.set_hscrollbar_policy(policy);
        }
        // An anchored child's queue_resize does not relayout the anchor's
        // line in the body on its own: the body hears it explicitly, or
        // the paragraph after the table keeps a stale place for it.
        let body = {
            let body = self.body.borrow();
            body.as_ref().and_then(|body| body.upgrade())
        };
        if let Some(body) = body {
            body.queue_resize();
        }
    }

    /// Measures again when the loop breathes: typing several characters
    /// in a row costs one measuring pass a frame, not one a character.
    fn queue_reflow(self: &Rc<Self>) {
        if self.reflow_pending.replace(true) {
            return;
        }
        let me = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(table) = me.upgrade() {
                table.reflow_pending.set(false);
                table.reflow();
            }
        });
    }

    fn invalidate_column(self: &Rc<Self>, col: usize) {
        {
            let mut measures = self.measures.borrow_mut();
            if let Some(measure) = measures.get_mut(col) {
                *measure = None;
            }
        }
        self.queue_reflow();
    }

    /// A scale change makes every measured ink width stale. The table
    /// measures again once the loop breathes, not once per cell.
    fn wire_scale_reflow(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        self.container.connect_scale_factor_notify(move |_| {
            if let Some(table) = me.upgrade() {
                {
                    let mut measures = table.measures.borrow_mut();
                    for measure in measures.iter_mut() {
                        *measure = None;
                    }
                }
                table.queue_reflow();
            }
        });
    }

    /// Ends pointer propagation at the table once the cell or handle under
    /// it has answered. The table floats inside another text view, whose own
    /// click handling would otherwise run afterwards and take the focus back.
    fn wire_pointer_isolation(&self) {
        let pointer = gtk::EventControllerLegacy::new();
        pointer.set_propagation_phase(gtk::PropagationPhase::Bubble);
        pointer.connect_event(|_, event| {
            if matches!(
                event.event_type(),
                gdk::EventType::ButtonPress | gdk::EventType::TouchBegin
            ) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.container.add_controller(pointer);
    }

    /// Wires one edge: double press or Enter restores, arrows resize, and
    /// Escape returns to writing. An ordinary single click has no activation,
    /// so it cannot reset a divider by accident.
    fn wire_handle(self: &Rc<Self>, handle: &Rc<TableHandle>) {
        let click = gtk::GestureClick::new();
        click.set_button(1);
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        let divider = handle.divider;
        click.connect_pressed(move |_, presses, _, _| {
            if presses == 2
                && let Some(table) = me.upgrade()
            {
                table.reset_divider(divider);
            }
        });
        handle.button.add_controller(click);

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        let divider = handle.divider;
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(table) = me.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if !modifiers.is_empty() {
                return glib::Propagation::Proceed;
            }
            let spent = match key {
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => {
                    table.reset_divider(divider);
                    true
                }
                gdk::Key::Escape => table.focus_adjacent_cell(divider),
                _ => table.resize_key(divider, key),
            };
            match spent {
                true => glib::Propagation::Stop,
                false => glib::Propagation::Proceed,
            }
        });
        handle.button.add_controller(keys.clone());
        handle.keys.replace(Some(keys));
    }

    /// Rebuilds the overlay edges from the grid's current shape. Column
    /// edges live in the header row between columns; row edges live in the
    /// first column of every row.
    fn rebuild_handles(self: &Rc<Self>) {
        let old: Vec<_> = self.handles.borrow_mut().drain(..).collect();
        for handle in old {
            if let Some(overlay) = handle
                .button
                .parent()
                .and_then(|parent| parent.downcast::<gtk::Overlay>().ok())
            {
                overlay.remove_overlay(&handle.button);
            }
        }
        let columns = self.column_count();
        let overlays = self.overlays.borrow().clone();
        let mut handles = Vec::new();
        for (row, line) in overlays.iter().enumerate() {
            for (col, overlay) in line.iter().enumerate() {
                if row == 0 && col + 1 < columns {
                    let button = resize_handle(Divider::Column(col), col + 1);
                    button.set_size_request(8, 24);
                    button.set_halign(gtk::Align::End);
                    button.set_valign(gtk::Align::Center);
                    button.set_cursor_from_name(Some("col-resize"));
                    overlay.add_overlay(&button);
                    handles.push(Rc::new(TableHandle {
                        button,
                        divider: Divider::Column(col),
                        keys: std::cell::RefCell::new(None),
                    }));
                }
                if col == 0 {
                    let button = resize_handle(Divider::Row(row), row + 1);
                    button.set_size_request(24, 8);
                    button.set_halign(gtk::Align::Center);
                    button.set_valign(gtk::Align::End);
                    button.set_cursor_from_name(Some("row-resize"));
                    overlay.add_overlay(&button);
                    handles.push(Rc::new(TableHandle {
                        button,
                        divider: Divider::Row(row),
                        keys: std::cell::RefCell::new(None),
                    }));
                }
            }
        }
        for handle in &handles {
            self.wire_handle(handle);
        }
        self.handles.replace(handles);
    }

    /// Wires one stable drag gesture to the grid. Hit-testing the handles
    /// in the capture phase keeps drags starting in text selecting text,
    /// while a drag that starts on a handle uses the geometry frozen at
    /// its beginning and can be cancelled back to it.
    #[allow(deprecated)]
    fn wire_drag(self: &Rc<Self>) {
        let gesture = gtk::GestureDrag::new();
        gesture.set_button(1);
        gesture.set_propagation_phase(gtk::PropagationPhase::Capture);

        let me = Rc::downgrade(self);
        gesture.connect_drag_begin(move |gesture, x, y| {
            let Some(table) = me.upgrade() else { return };
            let point = gtk::graphene::Point::new(x as f32, y as f32);
            let handles: Vec<_> = table.handles.borrow().iter().cloned().collect();
            let hit = handles.iter().find(|handle| {
                handle
                    .button
                    .compute_bounds(&table.grid)
                    .is_some_and(|bounds| bounds.contains_point(&point))
            });
            let Some(handle) = hit else {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            };
            let divider = handle.divider;
            let widths = table.current_widths();
            let minimums = table.minimums();
            let columns = table.column_count();
            let stale = match divider {
                Divider::Column(col) => {
                    widths.len() != columns
                        || col + 1 >= widths.len()
                        || widths.iter().any(|width| *width <= 0)
                        || widths[col] < minimums[col]
                        || widths[col + 1] < minimums[col + 1]
                }
                Divider::Row(row) => row >= table.row_count(),
            };
            if stale {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            handle.button.grab_focus();
            table.drag.replace(Some(DragState {
                divider,
                previous: table.sizing(),
                widths,
                minimums,
                row_height: match divider {
                    Divider::Row(row) => table.row_height(row),
                    _ => 1,
                },
                active: false,
            }));
        });

        let me = Rc::downgrade(self);
        gesture.connect_drag_update(move |gesture, offset_x, offset_y| {
            let Some(table) = me.upgrade() else { return };
            let Some(state) = table.drag.borrow().clone() else {
                return;
            };
            let horizontal = matches!(state.divider, Divider::Column(_));
            let raw = match horizontal {
                true => offset_x,
                false => offset_y,
            };
            if !state.active && raw.abs() < 2.0 {
                return;
            }
            let rounded = match horizontal {
                true => offset_x.round() as i32,
                false => offset_y.round() as i32,
            };
            if state.active && rounded == 0 {
                table.set_sizing(state.previous);
                return;
            }
            if !state.active {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                if let Some(state) = table.drag.borrow_mut().as_mut() {
                    state.active = true;
                }
            }
            match state.divider {
                Divider::Column(col) => {
                    let delta = (offset_x.round() as i32) * table.horizontal_sign();
                    let next = adjacent_widths(&state.widths, &state.minimums, col, delta);
                    let sum: i32 = next.iter().sum();
                    if sum <= 0 {
                        return;
                    }
                    let mut sizing = table.sizing();
                    sizing.proportions = Some(
                        next.iter()
                            .map(|width| f64::from(*width) / f64::from(sum))
                            .collect(),
                    );
                    table.set_sizing(sizing);
                }
                Divider::Row(row) => {
                    let next = state
                        .row_height
                        .saturating_add(offset_y.round() as i32)
                        .clamp(1, 4096);
                    table.set_row_minimum(row, next);
                }
            }
        });

        let me = Rc::downgrade(self);
        gesture.connect_drag_end(move |_, _, _| {
            if let Some(table) = me.upgrade() {
                table.drag.replace(None);
            }
        });
        let me = Rc::downgrade(self);
        gesture.connect_cancel(move |gesture, _| {
            if let Some(table) = me.upgrade()
                && let Some(state) = table.drag.replace(None)
            {
                table.set_sizing(state.previous);
            }
            gesture.set_state(gtk::EventSequenceState::Denied);
        });
        self.grid.add_controller(gesture.clone());

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        let drag = gesture.clone();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(table) = me.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if key != gdk::Key::Escape || !modifiers.is_empty() || table.drag.borrow().is_none() {
                return glib::Propagation::Proceed;
            }
            if let Some(state) = table.drag.replace(None) {
                table.set_sizing(state.previous);
            }
            drag.set_state(gtk::EventSequenceState::Denied);
            glib::Propagation::Stop
        });
        self.grid.add_controller(keys);
    }

    /// Names every cell of `col` but the header's own after the header
    /// row's live text, so a screen reader never announces a heading
    /// the writer already changed.
    fn relabel_column(&self, col: usize) {
        let headers = self.headers.borrow().clone();
        let cells = self.cells.borrow().clone();
        let header_row = headers.iter().position(|header| *header).unwrap_or(0);
        let Some(header) = cells.get(header_row).and_then(|line| line.get(col)) else {
            return;
        };
        let heading = live_heading(header);
        for (row, line) in cells.iter().enumerate() {
            if row == header_row {
                continue;
            }
            if let Some(cell) = line.get(col) {
                crate::ui::name(cell, &cell_label(row, col, heading.as_deref()));
            }
        }
    }

    /// Names every cell from the header row's live text. The header cells
    /// themselves carry only their row and column, and a table without a
    /// header row announces no headings at all.
    fn relabel_all(&self) {
        let headers = self.headers.borrow().clone();
        let cells = self.cells.borrow().clone();
        let header_row = headers.iter().position(|header| *header);
        let headings: Vec<Option<String>> = header_row
            .and_then(|row| cells.get(row))
            .map(|line| line.iter().map(live_heading).collect())
            .unwrap_or_default();
        for (row, line) in cells.iter().enumerate() {
            for (col, cell) in line.iter().enumerate() {
                let heading = match Some(row) == header_row {
                    true => None,
                    false => headings.get(col).cloned().flatten(),
                };
                crate::ui::name(cell, &cell_label(row, col, heading.as_deref()));
            }
        }
    }

    /// The anchor the grid is mounted on, for leaving it by keyboard.
    pub fn set_anchor(&self, anchor: &gtk::TextChildAnchor) {
        self.anchor.replace(Some(anchor.clone()));
    }

    /// Wires the keyboard walking of the cells: Tab and Shift+Tab a cell
    /// forward or back and out of the grid at its ends, Enter a row down
    /// and out at the bottom, Escape out after the table. One controller
    /// a cell, since each needs its own place in the grid. The body is a
    /// weak loan: the composer outlives the cells, and a dead one simply
    /// never answers.
    ///
    /// A input method composing in a cell sees Enter as confirmation, not
    /// navigation; telling the two apart is the follow-up audit's work.
    pub fn wire_keys(self: &Rc<Self>, body: &gtk::TextView) {
        self.body.replace(Some(body.downgrade()));
        if self.cells_wired.replace(true) {
            return;
        }
        self.install_structure_menu();
        self.wire_scale_reflow();
        self.wire_pointer_isolation();
        let cells = self.cells.borrow().clone();
        for cell in cells.iter().flatten() {
            self.wire_cell(cell);
        }
        self.rebuild_handles();
        self.wire_drag();
    }

    /// Wires one cell's editing, navigation, focus and change notice. The
    /// callbacks find the cell's place when they fire, so a structural edit
    /// can move a wired cell without wiring it again.
    fn wire_cell(self: &Rc<Self>, cell: &gtk::TextView) {
        let menu = self.structure_menu_model.borrow().clone();
        if let Some(menu) = menu {
            cell.set_extra_menu(Some(&menu));
        }
        // The group goes on the cell itself, not only the scroller above:
        // a text view carries class actions of its own, so GTK gives it an
        // action muxer whose parent link is fixed the moment it is made,
        // and that moment can precede the grid's mounting. Activation from
        // the cell or its menu must never depend on that link.
        let actions = self.structure_actions.borrow().clone();
        if let Some(actions) = actions {
            cell.insert_action_group("table", Some(&actions));
        }

        // Capture phase, so the menu's target is this cell before GTK
        // builds and opens the native context menu the press propagates to.
        // The X11 trigger mimics GTK's own exactly: presentation only for
        // the first press of a sequence whose event triggers a context
        // menu. A chorded press, another button held, is not the menu's
        // at all, so it is neither presented nor claimed nor given the IM
        // reset GTK's own handler performs itself when the press reaches
        // it. A repeat press never presents again, but it is still claimed:
        // the first claim denied the sequence to GTK's internal gesture,
        // whose press counter therefore restarts. Unclaimed, the repeat
        // would arrive there as its n_press 1 and fire the broken popover.
        let gesture = gtk::GestureClick::new();
        gesture.set_button(gdk::BUTTON_SECONDARY);
        gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        let weak_cell = cell.downgrade();
        gesture.connect_pressed(move |gesture, presses, x, y| {
            if let (Some(table), Some(cell)) = (me.upgrade(), weak_cell.upgrade()) {
                if on_x11() {
                    let triggers = gtk::prelude::EventControllerExt::current_event(
                        gesture.upcast_ref::<gtk::EventController>(),
                    )
                    .is_some_and(|event| event.triggers_context_menu());
                    if !triggers {
                        return;
                    }
                    if presses == 1 {
                        cell.grab_focus();
                        // GTK's own first press resets any preedit before
                        // the menu opens; the claimed press never reaches
                        // that path.
                        cell.reset_im_context();
                        table.offer_click_menu(&cell, x, y);
                    }
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                } else {
                    table.offer_structure_menu(&cell);
                }
            }
        });
        cell.add_controller(gesture);

        let buffer = cell.buffer();
        let me = Rc::downgrade(self);
        let weak_cell = cell.downgrade();
        buffer.connect_changed(move |_| {
            let (Some(table), Some(cell)) = (me.upgrade(), weak_cell.upgrade()) else {
                return;
            };
            let Some((row, col)) = table.cell_position(&cell) else {
                return;
            };
            table.invalidate_column(col);
            // A heading the writer edits, erases or undoes renames its whole
            // column: the labels read the header cell's live text, never the
            // draft the grid opened with.
            let header = table.headers.borrow().get(row).copied().unwrap_or(false);
            if header {
                table.relabel_column(col);
            }
        });

        let me = Rc::downgrade(self);
        let weak_cell = cell.downgrade();
        buffer.connect_apply_tag(
            move |_: &gtk::TextBuffer, tag: &gtk::TextTag, _: &gtk::TextIter, _: &gtk::TextIter| {
                let width_affecting = matches!(
                    tag.name().as_deref(),
                    Some("bold") | Some("italic") | Some("code")
                );
                if width_affecting
                    && let (Some(table), Some(cell)) = (me.upgrade(), weak_cell.upgrade())
                    && let Some((_, col)) = table.cell_position(&cell)
                {
                    table.invalidate_column(col);
                }
            },
        );
        let me = Rc::downgrade(self);
        let weak_cell = cell.downgrade();
        buffer.connect_remove_tag(
            move |_: &gtk::TextBuffer, tag: &gtk::TextTag, _: &gtk::TextIter, _: &gtk::TextIter| {
                let width_affecting = matches!(
                    tag.name().as_deref(),
                    Some("bold") | Some("italic") | Some("code")
                );
                if width_affecting
                    && let (Some(table), Some(cell)) = (me.upgrade(), weak_cell.upgrade())
                    && let Some((_, col)) = table.cell_position(&cell)
                {
                    table.invalidate_column(col);
                }
            },
        );

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        let weak_cell = cell.downgrade();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let (Some(table), Some(cell)) = (me.upgrade(), weak_cell.upgrade()) else {
                return glib::Propagation::Proceed;
            };
            let Some((row, col)) = table.cell_position(&cell) else {
                return glib::Propagation::Proceed;
            };
            // Every answer a cell gives, even Undo, rides on the body the
            // grid floats in: a dead one means the table is going away
            // with it, so the keys fall through.
            let body = {
                let body = table.body.borrow();
                body.as_ref().and_then(|body| body.upgrade())
            };
            let Some(body) = body else {
                return glib::Propagation::Proceed;
            };
            let cell_buffer = cell.buffer();
            // Caps Lock and its kin are not accelerators, so the close
            // keys read the modifiers GTK counts as significant.
            let significant = modifiers & gtk::accelerator_get_default_mod_mask();
            if significant.is_empty() && key == gdk::Key::Escape && table.close_x11_menu() {
                cell.grab_focus();
                return glib::Propagation::Stop;
            }
            // Undo and redo belong to the cell while the focus is in
            // it, and they never reach the body: the cell's own
            // binding switches off when its history empties, and a
            // key GTK leaves unconsumed climbs out of the grid into
            // the body it floats in, where one more press unwinds
            // the table's insertion and takes the cells with it.
            let ctrl = significant == gdk::ModifierType::CONTROL_MASK;
            let ctrl_shift =
                significant == gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK;
            // Caps Lock uppercases the letter a Control chord carries; the
            // cell's answers compare the letter itself, not its case.
            let letter = key.to_lower();
            let undo = (ctrl && letter == gdk::Key::z)
                || (significant.is_empty() && key == gdk::Key::Undo);
            let redo = (ctrl && letter == gdk::Key::y)
                || (ctrl_shift && letter == gdk::Key::z)
                || (significant.is_empty() && key == gdk::Key::Redo);
            if undo || redo {
                table.flush_pastes();
                if undo {
                    if cell_buffer.can_undo() {
                        table.replaying_text.set(true);
                        cell_buffer.undo();
                        table.replaying_text.set(false);
                    } else {
                        table.undo_structure();
                    }
                }
                if redo {
                    if cell_buffer.can_redo() {
                        table.replaying_text.set(true);
                        cell_buffer.redo();
                        table.replaying_text.set(false);
                    } else {
                        table.redo_structure();
                    }
                }
                return glib::Propagation::Stop;
            }
            // Cut and copy with nothing selected in the cell are
            // the cell's no-ops, not the body's: their bindings
            // switch off without a selection and the keys would
            // climb out and cut or copy whatever the body holds.
            let cut_copy = ctrl && (letter == gdk::Key::x || letter == gdk::Key::c);
            if cut_copy && !cell_buffer.has_selection() {
                return glib::Propagation::Stop;
            }
            // Ctrl+. and Ctrl+; are GTK's own emoji bindings, answered
            // natively with a chooser parented to the embedded cell.
            // X11 cannot keep that popup, so the cell opens the
            // body-parented one itself there, and only where GTK's
            // action is enabled: non-editable or no-emoji views answer
            // nothing. The key is still spent either way, because GTK's
            // shortcut layer swallows a binding whose trigger matches
            // even when the action it names is disabled.
            let emoji_key = ctrl && (key == gdk::Key::period || key == gdk::Key::semicolon);
            if emoji_key && on_x11() {
                if cell_menu_state(&cell).emoji {
                    table.present_x11_emoji_chooser(&cell);
                }
                return glib::Propagation::Stop;
            }
            // On backends with working native menus the menu keys only aim
            // the structure rows and proceed to GTK's binding; X11 opens the
            // manual menu here so that binding never builds its broken popover.
            let menu_key = (significant.is_empty() && key == gdk::Key::Menu)
                || (significant == gdk::ModifierType::SHIFT_MASK && key == gdk::Key::F10);
            if menu_key {
                if on_x11() {
                    table.offer_keyboard_menu(&cell);
                    return glib::Propagation::Stop;
                }
                table.offer_structure_menu(&cell);
                return glib::Propagation::Proceed;
            }
            let plain = significant.is_empty();
            let shift = significant == gdk::ModifierType::SHIFT_MASK;
            // Walking off an end leaves the table: the grid never
            // swallows a key into a cell as a stray character.
            let spent = match (key, plain, shift) {
                (gdk::Key::Tab, true, false) => {
                    table.step(row, col, 1).is_some() || table.leave(&body, true).is_some()
                }
                (gdk::Key::Tab, false, true) | (gdk::Key::ISO_Left_Tab, false, true) => {
                    table.step(row, col, -1).is_some() || table.leave(&body, false).is_some()
                }
                (gdk::Key::F6, true, false) => {
                    let columns = table.column_count();
                    columns > 1
                        && table.focus_divider(Divider::Column(col.min(columns.saturating_sub(2))))
                }
                (gdk::Key::F6, false, true) => table.focus_divider(Divider::Row(row)),
                (gdk::Key::Return | gdk::Key::KP_Enter, true, false) => {
                    table.down(row, col).is_some() || table.leave(&body, true).is_some()
                }
                (gdk::Key::Escape, true, false) => table.leave(&body, true).is_some(),
                _ => false,
            };
            match spent {
                true => glib::Propagation::Stop,
                false => glib::Propagation::Proceed,
            }
        });
        cell.add_controller(keys);

        let focus = gtk::EventControllerFocus::new();
        let me = Rc::downgrade(self);
        let weak_cell = cell.downgrade();
        focus.connect_enter(move |_| {
            let (Some(table), Some(cell)) = (me.upgrade(), weak_cell.upgrade()) else {
                return;
            };
            if table.cell_position(&cell).is_none() {
                return;
            }
            table.set_menu_cell(&cell);
            let focused: Vec<_> = table.focused.borrow().iter().cloned().collect();
            for notify in focused {
                notify(&cell);
            }
        });
        cell.add_controller(focus);

        self.watch_typing(cell);

        let me = Rc::downgrade(self);
        let weak_cell = cell.downgrade();
        buffer.connect_changed(move |_| {
            let (Some(table), Some(cell)) = (me.upgrade(), weak_cell.upgrade()) else {
                return;
            };
            if table.cell_position(&cell).is_some() {
                table.clear_structural_redo_for_edit();
                table.notify_cells_changed();
            }
        });
    }

    /// Focuses the cell `stride` places from (`row`, `col`) in reading
    /// order, or leaves the grid when that walks off either end: forward
    /// past the last cell puts the body's cursor after the table, back
    /// before the first puts it ahead. True when the key is spent.
    pub(crate) fn step(&self, row: usize, col: usize, stride: i32) -> Option<bool> {
        let width = self.column_count() as i32;
        if width == 0 {
            return None;
        }
        let length = self.row_count() as i32 * width;
        let at = row as i32 * width + col as i32 + stride;
        if (0..length).contains(&at) {
            let (row, col) = (at.div_euclid(width), at.rem_euclid(width));
            let cell = self
                .cells
                .borrow()
                .get(row as usize)
                .and_then(|line| line.get(col as usize))
                .cloned();
            if let Some(cell) = cell {
                cell.grab_focus();
                return Some(true);
            }
        }
        // The body's view is not in the cells' hands here; the caller's
        // controller passes it for the leaving half of the walk.
        None
    }

    /// Focuses the cell a row below (`row`, `col`), or leaves the table
    /// from its last row. True when the key is spent.
    pub(crate) fn down(&self, row: usize, col: usize) -> Option<bool> {
        let cell = self
            .cells
            .borrow()
            .get(row + 1)
            .and_then(|line| line.get(col))
            .cloned();
        if let Some(cell) = cell {
            cell.grab_focus();
            return Some(true);
        }
        None
    }

    /// Moves the focus and the body's cursor out of the table: after it
    /// when `forward`, before it otherwise.
    pub(crate) fn leave(&self, body: &gtk::TextView, forward: bool) -> Option<bool> {
        let anchor = self.anchor.borrow().clone()?;
        if anchor.is_deleted() {
            return None;
        }
        let buffer = body.buffer();
        let line = buffer.iter_at_child_anchor(&anchor).line();
        let at = match forward {
            true => buffer
                .iter_at_line(line + 1)
                .unwrap_or_else(|| buffer.end_iter()),
            false => {
                let mut at = buffer
                    .iter_at_line(line)
                    .unwrap_or_else(|| buffer.end_iter());
                at.backward_char();
                at
            }
        };
        buffer.place_cursor(&at);
        body.grab_focus();
        Some(true)
    }

    /// The cell editors, row by row. The widgets themselves are cheap
    /// references; cloning the matrix keeps no table borrow across a
    /// reentrant GTK callback.
    pub fn cells(&self) -> Vec<Vec<gtk::TextView>> {
        self.cells.borrow().clone()
    }

    /// Calls `changed` when the text of any cell changes. Registration is
    /// additive and independent of when the cell was wired, but building
    /// the grid still reports nothing: only the writer does.
    pub fn connect_changed(&self, changed: impl Fn() + 'static) {
        self.cells_changed.borrow_mut().push(Rc::new(changed));
    }

    /// Calls `focused` when any cell takes the focus.
    pub fn connect_focused(&self, focused: impl Fn(&gtk::TextView) + 'static) {
        self.focused.borrow_mut().push(Rc::new(focused));
    }

    /// Asks `can_grow` whether the shared composer budget can mount
    /// `additional` cells before new structure grows into them.
    pub(crate) fn connect_can_grow(&self, can_grow: impl Fn(usize) -> bool + 'static) {
        self.can_grow.replace(Some(Rc::new(can_grow)));
        self.update_structure_actions();
    }

    fn notify_cells_changed(&self) {
        if self.applying_structure.get() {
            return;
        }
        let callbacks: Vec<_> = self.cells_changed.borrow().iter().cloned().collect();
        for changed in callbacks {
            changed();
        }
    }

    /// The style typing in `buffer` at `at` takes, a pending toggle first
    /// and the look of the character before it otherwise, the body's own
    /// rule.
    fn next_style(&self, buffer: &gtk::TextBuffer, at: &gtk::TextIter) -> (Style, Option<String>) {
        if let Some(typing) = self.typing.borrow().as_ref()
            && typing.buffer == *buffer
            && typing.at == at.offset()
        {
            return (typing.style, typing.link.clone());
        }
        richbuffer::style_before(at)
    }

    /// Applies the typing style to what an edit just inserted in `buffer`,
    /// the way the body styles its own typing. The inserted ranges are
    /// offsets of the moment, and a cell has no markers or objects to
    /// look out for.
    fn style_typed(&self, buffer: &gtk::TextBuffer, ranges: Vec<(i32, i32)>) {
        for (offset, length) in ranges {
            let (from, to) = (
                buffer.iter_at_offset(offset),
                buffer.iter_at_offset(offset + length),
            );
            let (style, link) = self.next_style(buffer, &from);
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
            self.typing.replace(Some(CellTyping {
                buffer: buffer.clone(),
                at: to.offset(),
                style,
                link,
            }));
        }
    }

    /// Toggles `tag` in the focused cell: on its selection when it has
    /// one, or as the look typing takes next. False when no cell has the
    /// focus, so the body can take the key instead.
    pub fn toggle_in_cell(&self, cell: &gtk::TextView, tag: &'static str) -> bool {
        let buffer = cell.buffer();
        if let Some((start, end)) = buffer.selection_bounds() {
            self.clear_structural_redo_for_edit();
            let on = !whole_range_has(&buffer, tag);
            if on {
                buffer.apply_tag_by_name(tag, &start, &end);
            } else {
                buffer.remove_tag_by_name(tag, &start, &end);
            }
            return true;
        }
        let cursor = buffer.iter_at_mark(&buffer.get_insert());
        let (mut style, link) = self.next_style(&buffer, &cursor);
        let on = !richbuffer::has(style, tag);
        match tag {
            "bold" => style.bold = on,
            "italic" => style.italic = on,
            "strike" => style.strike = on,
            "underline" => style.underline = on,
            _ => style.code = on,
        }
        self.clear_structural_redo_for_edit();
        self.typing.replace(Some(CellTyping {
            buffer,
            at: cursor.offset(),
            style,
            link,
        }));
        false
    }

    /// Paints the focused cell's selection `color`, or takes the color
    /// off when `None`; with no selection it is what typing takes next.
    /// False when no cell has the focus.
    pub fn paint_in_cell(
        &self,
        cell: &gtk::TextView,
        color: Option<[u8; 3]>,
        background: bool,
    ) -> bool {
        let buffer = cell.buffer();
        if let Some((start, end)) = buffer.selection_bounds() {
            self.clear_structural_redo_for_edit();
            match background {
                true => richbuffer::paint_highlight(&buffer, &start, &end, color),
                false => richbuffer::paint_color(&buffer, &start, &end, color),
            }
            return true;
        }
        let cursor = buffer.iter_at_mark(&buffer.get_insert());
        let (mut style, link) = self.next_style(&buffer, &cursor);
        match background {
            true => style.highlight = color,
            false => style.color = color,
        }
        self.clear_structural_redo_for_edit();
        self.typing.replace(Some(CellTyping {
            buffer,
            at: cursor.offset(),
            style,
            link,
        }));
        false
    }

    /// Sets the font of the cell's selection, or of what typing takes
    /// next there; `None` is the mail's own font. The cell's buffer is
    /// the body's in small, so the tags are the same ones the bar writes.
    pub fn set_font_in_cell(&self, cell: &gtk::TextView, font: Option<Font>) {
        let buffer = cell.buffer();
        if let Some((start, end)) = buffer.selection_bounds() {
            self.clear_structural_redo_for_edit();
            richbuffer::set_font(&buffer, &start, &end, font);
            return;
        }
        let cursor = buffer.iter_at_mark(&buffer.get_insert());
        let (mut style, link) = self.next_style(&buffer, &cursor);
        style.font = font;
        self.clear_structural_redo_for_edit();
        self.typing.replace(Some(CellTyping {
            buffer,
            at: cursor.offset(),
            style,
            link,
        }));
    }

    /// Sets the size, in points, of the cell's selection or of what
    /// typing takes next there; `None` is the mail's own size.
    pub fn set_size_in_cell(&self, cell: &gtk::TextView, points: Option<u8>) {
        let buffer = cell.buffer();
        if let Some((start, end)) = buffer.selection_bounds() {
            self.clear_structural_redo_for_edit();
            richbuffer::set_size(&buffer, &start, &end, points);
            return;
        }
        let cursor = buffer.iter_at_mark(&buffer.get_insert());
        let (mut style, link) = self.next_style(&buffer, &cursor);
        style.size = points;
        self.clear_structural_redo_for_edit();
        self.typing.replace(Some(CellTyping {
            buffer,
            at: cursor.offset(),
            style,
            link,
        }));
    }

    /// Takes every style off the cell's selection, or off the whole
    /// cell when nothing is selected. The text stays.
    pub fn clear_in_cell(&self, cell: &gtk::TextView) {
        self.clear_structural_redo_for_edit();
        let buffer = cell.buffer();
        let (start, end) = buffer
            .selection_bounds()
            .unwrap_or_else(|| (buffer.start_iter(), buffer.end_iter()));
        buffer.remove_all_tags(&start, &end);
        self.typing.replace(None);
    }

    fn cell_position(&self, cell: &gtk::TextView) -> Option<(usize, usize)> {
        self.cells
            .borrow()
            .iter()
            .enumerate()
            .find_map(|(row, line)| {
                line.iter()
                    .position(|candidate| candidate == cell)
                    .map(|col| (row, col))
            })
    }

    /// Sits this cell across the width as `align` says: the metadata the
    /// table reads back out, and the view on screen, move together while
    /// every other cell keeps its own alignment.
    pub fn align_cell(&self, cell: &gtk::TextView, align: Align) -> bool {
        let Some((row, col)) = self.cell_position(cell) else {
            return false;
        };
        let mut alignments = self.alignments.borrow_mut();
        let Some(place) = alignments.get_mut(row).and_then(|line| line.get_mut(col)) else {
            return false;
        };
        *place = align;
        drop(alignments);
        justify(cell, align);
        self.clear_structural_redo_for_edit();
        true
    }

    /// How this cell aligns, for the menu's mark.
    pub fn align_here(&self, cell: &gtk::TextView) -> Option<Align> {
        let (row, col) = self.cell_position(cell)?;
        self.alignments.borrow().get(row)?.get(col).copied()
    }

    /// The style the formatting bar should show for the cell: the
    /// selection's first character's, or what typing would take.
    pub fn style_here(&self, cell: &gtk::TextView) -> Style {
        let buffer = cell.buffer();
        match buffer.selection_bounds() {
            Some((start, _)) => richbuffer::style_at(&start).0,
            None => {
                let cursor = buffer.iter_at_mark(&buffer.get_insert());
                self.next_style(&buffer, &cursor).0
            }
        }
    }

    /// Watches a cell's typing for the styling pass: the offsets go in on
    /// insertion and `style_typed` spends them when the change lands.
    fn watch_typing(self: &Rc<Self>, cell: &gtk::TextView) {
        let buffer = cell.buffer();
        let inserted = Rc::new(std::cell::RefCell::new(Vec::<(i32, i32)>::new()));
        let ranges = inserted.clone();
        let me = Rc::downgrade(self);
        let weak_cell = cell.downgrade();
        buffer.connect_insert_text(move |buffer, at, text| {
            let (Some(table), Some(cell)) = (me.upgrade(), weak_cell.upgrade()) else {
                return;
            };
            if table.cell_position(&cell).is_none() {
                return;
            }
            if text.contains('\n') || text.contains('\r') {
                // Rows are single lines, so a paste carrying breaks lands
                // as spaces instead, and Windows' carriage returns go with
                // them. The buffer is mid-insert here: like the assistant's
                // own Enter, the replacement waits for the emission to end.
                // It waits on a mark rather than an offset, which an edit
                // in between cannot strand, and reading the table performs
                // it first, so saving in the same breath loses nothing.
                buffer.stop_signal_emission_by_name("insert-text");
                let flat = text.replace("\r\n", " ").replace(['\n', '\r'], " ");
                let mark = buffer.create_mark(None, at, true);
                table
                    .pending_pastes
                    .borrow_mut()
                    .push((buffer.clone(), mark, flat));
                let me = me.clone();
                glib::idle_add_local_once(move || {
                    if let Some(table) = me.upgrade() {
                        table.flush_pastes();
                    }
                });
                return;
            }
            let length = text.chars().count() as i32;
            ranges.borrow_mut().push((at.offset(), length));
        });
        let me = Rc::downgrade(self);
        let weak_cell = cell.downgrade();
        buffer.connect_changed(move |buffer| {
            let ranges: Vec<(i32, i32)> = inserted.borrow_mut().drain(..).collect();
            if ranges.is_empty() {
                return;
            }
            if let (Some(table), Some(cell)) = (me.upgrade(), weak_cell.upgrade())
                && table.cell_position(&cell).is_some()
            {
                table.style_typed(buffer, ranges);
            }
        });
        let me = Rc::downgrade(self);
        let weak_cell = cell.downgrade();
        buffer.connect_mark_set(move |buffer, iter, mark| {
            if *mark != buffer.get_insert() {
                return;
            }
            let (Some(table), Some(cell)) = (me.upgrade(), weak_cell.upgrade()) else {
                return;
            };
            if table.cell_position(&cell).is_none() {
                return;
            }
            let stale = table
                .typing
                .borrow()
                .as_ref()
                .is_some_and(|typing| typing.buffer == *buffer && typing.at != iter.offset());
            if stale {
                table.typing.replace(None);
            }
        });
    }

    /// Performs the flattened pastes still waiting, as one step of Undo
    /// each: what the idle does for the screen, and what reading the
    /// table does first so no capture of the letter misses them. A paste
    /// whose buffer or place is gone cancels cleanly.
    pub fn flush_pastes(&self) {
        let pending: Vec<_> = self.pending_pastes.borrow_mut().drain(..).collect();
        for (buffer, mark, flat) in pending {
            if mark.is_deleted() {
                continue;
            }
            let mut at = buffer.iter_at_mark(&mark);
            buffer.begin_user_action();
            buffer.insert(&mut at, &flat);
            buffer.end_user_action();
            buffer.delete_mark(&mark);
        }
    }

    /// What the cells hold right now as table data. Newlines inside a cell
    /// read as spaces: the rows a body carries are single lines, and how
    /// Enter behaves in a cell is the keyboard pass's question, not the
    /// reader's.
    pub fn data(&self) -> TableData {
        self.flush_pastes();
        let alignments = self.alignments.borrow().clone();
        let headers = self.headers.borrow().clone();
        let cells = self.cells.borrow().clone();
        let rows = cells
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let mut row_alignments = alignments.get(index).cloned().unwrap_or_default();
                row_alignments.resize_with(line.len(), Default::default);
                TableLine {
                    header: headers.get(index).copied().unwrap_or(false),
                    cells: line.iter().map(read_cell).collect(),
                    alignments: row_alignments,
                }
            })
            .collect();
        TableData { rows }
    }

    /// Focuses the first cell, where the writer starts typing.
    pub fn focus_first_cell(&self) {
        let first = self
            .cells
            .borrow()
            .first()
            .and_then(|line| line.first())
            .cloned();
        if let Some(cell) = first {
            // A grab before the grid is drawn is a no-op: the mount is
            // barely out of the undo dance, and the cells have yet to be
            // mapped. Wait for the run loop to breathe first.
            let cell = cell.downgrade();
            glib::idle_add_local_once(move || {
                if let Some(cell) = cell.upgrade() {
                    cell.grab_focus();
                }
            });
        }
    }
}

/// Sits a cell's text across the width as its own alignment says.
fn justify(cell: &gtk::TextView, align: Align) {
    cell.set_justification(match align {
        Align::Left => gtk::Justification::Left,
        Align::Center => gtk::Justification::Center,
        Align::Right => gtk::Justification::Right,
        Align::Justify => gtk::Justification::Fill,
    });
}

/// The widths one cell's ink asks for: its widest unbreakable word as
/// the legible minimum, floored at a small measure of the font so an
/// empty column still fits a word, and its whole content as the
/// preference. Every run is measured in its own look, since bold ink is
/// wider than plain and monospace wider still.
fn measure_cell(cell: &gtk::TextView) -> (i32, i32) {
    let buffer = cell.buffer();
    let mut content = 0;
    let mut widest = 0;
    let mut iter = buffer.start_iter();
    let end = buffer.end_iter();
    while iter < end {
        let mut next = iter;
        if !next.forward_to_tag_toggle(None::<&gtk::TextTag>) || next > end {
            next = end;
        }
        let text = buffer.slice(&iter, &next, true);
        let (style, _) = richbuffer::style_at(&iter);
        let layout = styled_layout(cell, style);
        layout.set_text(&text);
        content += layout.pixel_size().0;
        for word in text.split_whitespace() {
            layout.set_text(word);
            widest = widest.max(layout.pixel_size().0);
        }
        iter = next;
    }
    (widest, content)
}

/// A layout of the cell measured as `style` renders: bold ink is wider
/// than plain, and monospace wider still, so a measured preference that
/// ignored them would wrap the words it had just measured.
fn styled_layout(cell: &gtk::TextView, style: Style) -> gtk::pango::Layout {
    let layout = cell.create_pango_layout(None::<&str>);
    if let Some(mut font) = layout.context().font_description() {
        if style.bold {
            font.set_weight(gtk::pango::Weight::Bold);
        }
        if style.italic {
            font.set_style(gtk::pango::Style::Italic);
        }
        if style.code {
            font.set_family("monospace");
        }
        layout.set_font_description(Some(&font));
    }
    layout
}

/// One cell's content as spans: one run of text per stretch of a look,
/// with links, colors and the five styles. Newlines read as spaces: the
/// rows a body carries are single lines.
fn read_cell(cell: &gtk::TextView) -> Vec<Span> {
    let buffer = cell.buffer();
    let (start, end) = (buffer.start_iter(), buffer.end_iter());
    let mut spans = Vec::new();
    let mut iter = start;
    while iter < end {
        let mut next = iter;
        if !next.forward_to_tag_toggle(None::<&gtk::TextTag>) || next > end {
            next = end;
        }
        let (style, link) = richbuffer::style_at(&iter);
        let text = buffer.slice(&iter, &next, true).replace('\n', " ");
        richbuffer::push_text(&mut spans, &text, style, &link);
        iter = next;
    }
    spans
}

/// Writes `spans` into the cell, each run of text with the look it
/// carries: what a rebuilt grid restores, and what Undo and Redo show
/// again.
fn fill_cell(cell: &gtk::TextView, spans: &[Span]) {
    let buffer = cell.buffer();
    let mut at = buffer.start_iter();
    for span in spans {
        if span.text.is_empty() {
            continue;
        }
        buffer.insert(&mut at, &span.text);
        let end = at;
        let mut start = end;
        start.backward_chars(span.text.chars().count() as i32);
        for tag in richbuffer::STYLES {
            if richbuffer::has(span.style, tag) {
                buffer.apply_tag_by_name(tag, &start, &end);
            }
        }
        if let Some(url) = &span.link {
            buffer.apply_tag(&richbuffer::link_tag(&buffer, url), &start, &end);
        }
        richbuffer::paint_color(&buffer, &start, &end, span.style.color);
        richbuffer::paint_highlight(&buffer, &start, &end, span.style.highlight);
    }
}

/// Whether every character of the selection carries `tag`.
fn whole_range_has(buffer: &gtk::TextBuffer, tag: &str) -> bool {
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

/// Turns the bare object character at `offset` into an anchor carrying the
/// table, inside whatever undo step is current: the caller makes sure one
/// is, since changes outside a replay truncate Redo. Registers the table
/// by its anchor's identity.
pub fn mount(
    view: &gtk::TextView,
    offset: i32,
    widget: Rc<TableWidget>,
    tables: &std::cell::RefCell<Tables>,
) -> bool {
    let buffer = view.buffer();
    let (mut from, mut to) = (
        buffer.iter_at_offset(offset),
        buffer.iter_at_offset(offset + 1),
    );
    if from.char() != '\u{fffc}' || from.child_anchor().is_some() {
        return false;
    }
    let quote = richbuffer::quote_of(&from);
    buffer.delete(&mut from, &mut to);
    let mut at = buffer.iter_at_offset(offset);
    let anchor = buffer.create_child_anchor(&mut at);
    if let Some(tag) = richbuffer::quote_tag(&buffer, quote) {
        buffer.apply_tag(
            &tag,
            &buffer.iter_at_offset(offset),
            &buffer.iter_at_offset(offset + 1),
        );
    }
    // An anchored scroller otherwise requests only the scrollbar's
    // width. The table lays out over the body's visible width, margins,
    // the quote's indent and the borders' couple of pixels discounted
    // once, and the pure arithmetic shares it between the columns.
    let weak_widget = Rc::downgrade(&widget);
    let resize = view.hadjustment().map(|adjustment| {
        let body = view.downgrade();
        let anchor = anchor.downgrade();
        let widget = weak_widget.clone();
        let fit = move |a: &gtk::Adjustment| {
            if let (Some(widget), Some(body), Some(anchor)) =
                (widget.upgrade(), body.upgrade(), anchor.upgrade())
                && !anchor.is_deleted()
                && a.page_size() > 0.0
            {
                let iter = body.buffer().iter_at_child_anchor(&anchor);
                let margin = richbuffer::quote_tag(&body.buffer(), richbuffer::quote_of(&iter))
                    .map_or(0, |tag| tag.left_margin());
                let available =
                    a.page_size() as i32 - body.left_margin() - body.right_margin() - margin - 2;
                widget.offer_width(available.max(1));
            }
        };
        fit(&adjustment);
        let id = adjustment.connect_changed(fit);
        (adjustment, id)
    });
    view.add_child_at_anchor(&widget.container, &anchor);
    widget.container.set_visible(true);
    widget.set_anchor(&anchor);
    // The borrow starts here and not before: the surgery above fires the
    // composer's own cursor handlers, which read this same cell, and a
    // borrow already held across it would panic in their middle.
    let mut tables = tables.borrow_mut();
    prune(&mut tables);
    tables.push(PlacedTable {
        anchor,
        widget,
        resize,
    });
    true
}

#[cfg(test)]
mod tests {
    use super::{
        adjacent_widths, can_insert_column, can_insert_row, can_remove_column, can_remove_row,
        distribute_widths, inserted_column_shares, removed_column_shares, restored_column_shares,
    };

    fn assert_shares(actual: &[f64], expected: &[f64]) {
        assert_eq!(
            actual.len(),
            expected.len(),
            "{actual:?} and {expected:?} differ in length"
        );
        for (actual, expected) in actual.iter().zip(expected.iter()) {
            assert!(
                (actual - expected).abs() < 1e-9,
                "{actual} is not {expected}"
            );
        }
    }

    #[test]
    fn inserting_a_column_scales_manual_shares() {
        assert_shares(&inserted_column_shares(&[0.5, 0.5], 0), &[1.0 / 3.0; 3]);
        assert_shares(
            &inserted_column_shares(&[0.25, 0.75], 2),
            &[1.0 / 6.0, 0.5, 1.0 / 3.0],
        );
        assert!(inserted_column_shares(&[0.5, 0.5], 3).is_empty());
    }

    #[test]
    fn removing_a_column_renormalizes_manual_shares() {
        assert_shares(&removed_column_shares(&[0.2, 0.5, 0.3], 1), &[0.4, 0.6]);
        assert_shares(&removed_column_shares(&[1.0, 0.0, 0.0], 0), &[0.5, 0.5]);
        assert!(removed_column_shares(&[1.0], 0).is_empty());
    }

    #[test]
    fn restoring_a_column_share_preserves_the_other_shares_relatively() {
        assert_shares(
            &restored_column_shares(&[0.4, 0.6], 1, 0.5),
            &[0.2, 0.5, 0.3],
        );
        assert_shares(
            &restored_column_shares(&[0.7, 0.3], 0, 0.25),
            &[0.25, 0.525, 0.225],
        );
        assert_shares(
            &restored_column_shares(&[0.5, 0.5], 1, 1.0),
            &[0.0, 1.0, 0.0],
        );
        assert_shares(
            &restored_column_shares(&[0.5, 0.5], 1, 0.0),
            &[0.5, 0.0, 0.5],
        );
        assert!(restored_column_shares(&[1.0], 2, 0.5).is_empty());
    }

    #[test]
    fn table_structure_bounds_match_the_creation_dimensions() {
        assert!(can_insert_row(19) && !can_insert_row(20) && !can_insert_row(25));
        assert!(can_remove_row(3) && !can_remove_row(2));
        assert!(can_insert_column(7) && !can_insert_column(8) && !can_insert_column(12));
        assert!(can_remove_column(2) && !can_remove_column(1));
    }

    #[test]
    fn a_divider_moves_only_its_adjacent_columns() {
        let widths = [100, 120, 180];
        let minimums = [48, 60, 75];
        assert_eq!(
            adjacent_widths(&widths, &minimums, 0, 80),
            vec![160, 60, 180]
        );
        assert_eq!(
            adjacent_widths(&widths, &minimums, 0, -80),
            vec![48, 172, 180]
        );
        assert_eq!(widths.iter().sum::<i32>(), 400);
    }

    #[test]
    fn shares_follow_the_documents_example() {
        // 598 net px, minimums of 48, preferences of 320 and 320.
        let (widths, scroll) = distribute_widths(598, &[48, 48], &[320, 320], None);
        assert_eq!(widths, vec![299, 299]);
        assert!(!scroll);
        let (widths, scroll) = distribute_widths(358, &[48, 48], &[320, 320], None);
        assert_eq!(widths, vec![179, 179]);
        assert!(!scroll);
    }

    #[test]
    fn empty_columns_open_at_the_proportional_width() {
        let (widths, scroll) = distribute_widths(900, &[48, 48, 48], &[48, 48, 48], None);
        assert_eq!(widths, vec![180, 180, 180]);
        assert_eq!(widths.iter().sum::<i32>(), 540);
        assert!(!scroll);
        // Rounding is exact by largest remainder.
        let (widths, _) = distribute_widths(901, &[48, 48, 48], &[48, 48, 48], None);
        assert_eq!(widths.iter().sum::<i32>(), 541);
        assert!(widths.iter().all(|width| *width >= 48));
    }

    #[test]
    fn legible_minimums_can_widen_the_opening_share() {
        let minimums = [48; 8];
        let (widths, scroll) = distribute_widths(600, &minimums, &minimums, None);
        assert_eq!(widths, minimums);
        assert_eq!(widths.iter().sum::<i32>(), 384);
        assert!(!scroll);
    }

    #[test]
    fn content_grows_the_table_until_the_offer() {
        // Short content keeps the opening width, with its spare width shared.
        let (widths, scroll) = distribute_widths(600, &[48, 48], &[100, 100], None);
        assert_eq!(widths, vec![180, 180]);
        assert_eq!(widths.iter().sum::<i32>(), 360);
        assert!(!scroll);
        // Content past that width grows the table to what it asks for.
        let (widths, scroll) = distribute_widths(600, &[48, 48], &[250, 250], None);
        assert_eq!(widths, vec![250, 250]);
        assert_eq!(widths.iter().sum::<i32>(), 500);
        assert!(!scroll);
        // Content past the compression cap still grows the table while the
        // offer can fit it exactly.
        let (widths, scroll) = distribute_widths(900, &[48, 48], &[500, 100], None);
        assert_eq!(widths, vec![500, 100]);
        assert_eq!(widths.iter().sum::<i32>(), 600);
        assert!(!scroll);
        // Past the offer the columns compress and wrap rather than scroll.
        let (widths, scroll) = distribute_widths(600, &[48, 48], &[320, 320], None);
        assert_eq!(widths, vec![300, 300]);
        assert_eq!(widths.iter().sum::<i32>(), 600);
        assert!(!scroll);
    }

    #[test]
    fn heavy_columns_take_their_weight() {
        // One column full, one nearly empty: when their content fits, the
        // columns keep exactly those preferences within the table's width.
        let (widths, scroll) = distribute_widths(400, &[48, 48], &[320, 60], None);
        assert_eq!(widths, vec![320, 60]);
        assert_eq!(widths.iter().sum::<i32>(), 380);
        assert!(!scroll);
    }

    #[test]
    fn minimums_that_do_not_fit_ask_for_the_scroll() {
        let (widths, scroll) = distribute_widths(90, &[48, 48], &[320, 320], None);
        assert_eq!(widths, vec![48, 48]);
        assert!(scroll);
        // Degenerate widths do the same rather than divide by nothing.
        let (_, scroll) = distribute_widths(0, &[48, 48], &[320, 320], None);
        assert!(scroll);
    }

    #[test]
    fn exact_minimum_width_does_not_count_as_overflow() {
        let shares = [0.5, 0.5];
        let (widths, scroll) = distribute_widths(96, &[48, 48], &[320, 320], Some(&shares));
        assert_eq!(widths, vec![48, 48]);
        assert!(!scroll);
    }

    #[test]
    fn manual_proportions_keep_the_writers_shares() {
        let shares = [0.75, 0.25];
        let (widths, scroll) = distribute_widths(600, &[48, 48], &[320, 320], Some(&shares));
        assert_eq!(widths, vec![450, 150]);
        assert!(!scroll);
        // The same shares apply inside the proportional width of empty geometry.
        let (widths, scroll) = distribute_widths(600, &[48, 48], &[48, 48], Some(&shares));
        assert_eq!(widths, vec![270, 90]);
        assert_eq!(widths.iter().sum::<i32>(), 360);
        assert!(!scroll);
        // Narrowing keeps the proportions, never below the minimums.
        let (widths, _) = distribute_widths(200, &[48, 48], &[320, 320], Some(&shares));
        assert_eq!(widths.iter().sum::<i32>(), 200);
        assert!(widths[0] > widths[1]);
        assert!(widths.iter().all(|width| *width >= 48));
    }
}
