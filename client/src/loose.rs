//! The thread ids of loose messages: an `.eml` file or a `message/rfc822`
//! part, shown from its own bytes. Such a message has no thread in any
//! store, so the app gives it one of its own scheme, `loose:<n>`, that no
//! store or server call accepts.

const PREFIX: &str = "loose:";

/// The thread id of the `n`th loose message.
pub fn loose_row(n: u64) -> String {
    format!("{PREFIX}{n}")
}

/// The number a loose thread id carries, or `None` for any other id.
pub fn loose_id(thread_id: &str) -> Option<u64> {
    thread_id.strip_prefix(PREFIX)?.parse().ok()
}
