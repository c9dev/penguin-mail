//! What the sidebar lists, and how its labels nest and move.
//!
//! The GTK sidebar and the Mac app's both draw from here: the order of the
//! unified mailboxes under their headings, the rows of an account's labels,
//! and where a dragged label lands. Widgets and drag handlers stay with
//! each app.

pub mod customize;
pub mod menus;
pub mod rows;
pub mod sections;
pub mod tree;
