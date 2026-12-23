# Composer tables

A table in a message being written is edited as a grid, not as pipe
text. Cells take typing in place, a menu on each cell inserts and
removes rows and columns, and the dividers between them adjust sizes.
What goes out is a real HTML table, with the pipe form in the plain
text part for readers without HTML.

## Inserting one

**Insert Table** on the format bar asks for the dimensions: 2 to 20
rows counting the heading, 1 to 8 columns. The first row is the
heading, and its cells go out as `th` elements.

An empty table opens at about 60 percent of the width available, wide
enough to be read as a grid without claiming the window. Typing grows
it toward the full width, and deleting shrinks it back. When the words
no longer fit, columns compress and text wraps before any scrollbar
appears; a horizontal scroll inside the table is the last resort, for
content whose smallest legible width is wider than the window itself.
Vertical overflow belongs to the message body, the way it does for a
long message without a table.

## Writing in it

Click a cell and type. Bold, italic, color, highlight, font and size
apply to the selection inside the cell, or to what you type next when
there is no selection, and alignment applies to the cell the caret is
in. None of them leak into the neighboring cells: centering one cell
leaves the rest of its column as it was.

Cutting, copying and pasting carry the table's structure along with
its text, including images and styles, when both ends are Penguin Mail
composers. A cut whose contents cannot be held whole by the clipboard
changes nothing rather than deleting what it cannot keep.

## Rows and columns after the fact

Right-click a cell, or press Shift+F10 in one, and the menu offers six
actions beside the usual editing ones: insert a row above or below,
delete the row, insert a column before or after, delete the column.
The table changes in place, and the same bounds as creation apply, so
a table can never grow past 20 rows or shrink below 2, nor pass 8
columns or lose its last one.

Undo inside a cell is the cell's own text undo first. Once that is
empty, Ctrl+Z reaches the structural edit, and the structure comes
back exactly as it was: cells, alignment, and column widths. Undoing
restores even a table too large to create, since a table that arrives
in a draft may hold more than the composer would let you build. One
composer mounts at most 160 cells across all its tables; the menu
actions stop at that ceiling, while undo stays exempt from it.

## Resizing

Dragging a divider moves it, and the proportions of a column survive
the window growing or shrinking around them. The keyboard reaches the
same dividers: F6 for the next column divider, Shift+F6 for a row
divider, the arrow keys to move, Enter to hand the column back to the
automatic layout.

Sizes set this way are for the writing session. They are not saved in
the draft and not sent, because the recipient's client lays the table
out on its own terms, in a window of its own width.

## Replies and Markdown

Replying to a message with a table quotes it as a table, so the grid
is still there under your answer instead of a spill of escaped pipes.
The same holds for a table the sender typed in pipe form, since the
quote keeps what Markdown reads as a table and escapes only what it
does not. A table whose rows do not all keep the same width quotes
as the words themselves, since the shape would cost some of them.

**Edit as Markdown** shows the pipe form, where rows are lines and a
`|` inside a cell's text is written `\|`. The pipe spelling cannot
write every shape the grid can hold: a row aligned differently from
its neighbors, for one, has no way to say so. Switching back warns
when the shape would change, and canceling keeps the draft untouched.

## What a screen reader gets

Each cell is named by its row and column, and once its column's
heading carries words, the name ends with them: `Row 2, column 1,
Price`. Typing or clearing a heading renames the cells below it at
once. The six structure actions read their names in the cell menu,
and after a row or column goes, focus lands on the cell nearest to
where it was.

## What is not yet known

The 160 cell budget keeps the ceiling the editor always had for one
table; it is not a number measured against a machine, and neither
memory use nor repaint cost of a large table has been timed. The
grid's behavior with a physical touch screen or a screen reader
running for real, rather than the automatic checks, is unverified.
