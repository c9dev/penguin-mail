//! What the Preferences pages show, as rows a window draws.

pub mod account;
pub mod ai;
pub mod gmail_signature;

/// One row of a pane.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Switch {
        key: String,
        title: String,
        line: Option<String>,
        on: bool,
        enabled: bool,
    },
}

/// A heading and the rows under it.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub title: Option<String>,
    pub description: Option<String>,
    pub rows: Vec<Row>,
}
