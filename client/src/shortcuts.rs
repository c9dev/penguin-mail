//! Keyboard shortcuts: the table, moving its keys, and a Mac key press as a
//! recording. The GTK app and the Mac app read the same table and write the
//! same settings.

pub mod edit;
pub mod letters;
pub mod mac;
pub mod names;
mod table;

pub use table::*;
