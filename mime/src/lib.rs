//! Reads mail as it arrives from any server: RFC 822 bytes into the body,
//! the files and the headers the window shows, and the text helpers that
//! go with them (charsets, address lists, HTML to text).

pub mod address;
pub mod charset;
pub mod delivery;
pub mod effort;
pub mod head;
pub mod html;
pub use html::{INLINE_LIMIT, shown_images};
pub mod markup;
pub mod notes;
mod parts;
pub mod pkpass;
pub mod provenance;
mod read;
mod receipt;
pub mod snippet;
mod summary;

pub use parts::{
    MAX_DEPTH, Part, Parts, body, content_id, is_calendar, is_hidden, is_readable, numbered,
};
pub use read::{
    Span, Spans, Transfer, decode_span, files, opened, outline, outline_from, part, parts, read,
    undo_transfer_encoding,
};
pub use summary::{
    Summary, first_recipient, headers, preview, preview_text, preview_up_to, summary,
};
