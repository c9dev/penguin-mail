//! The words Swift shows, from the same catalogue the GTK app reads, so a
//! string the two share is translated once.
//!
//! Swift writes the English source string, as Rust code does, and asks
//! here for it in the person's language. A value goes into a sentence
//! through [`fill`] with a named `{placeholder}`, never by joining strings,
//! so a translator can move it.

use mailrs_domain::translate;

/// One value for a `{name}` in a sentence.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Pair {
    pub name: String,
    pub value: String,
}

/// `msgid` in the person's language, or as it is when no catalogue has it.
#[uniffi::export]
pub fn tr(msgid: String) -> String {
    translate::gettext(msgid)
}

/// The form of `one` or `many` that `n` takes in the person's language,
/// which may have more than two.
#[uniffi::export]
pub fn tr_plural(one: String, many: String, n: u32) -> String {
    translate::ngettext(one, many, n)
}

/// `text` with every `{name}` replaced by its value from `pairs`. A name
/// with no value stays as it is.
#[uniffi::export]
pub fn fill(text: String, pairs: Vec<Pair>) -> String {
    let values: Vec<(&str, &str)> = pairs
        .iter()
        .map(|pair| (pair.name.as_str(), pair.value.as_str()))
        .collect();
    translate::fill(&text, &values)
}
