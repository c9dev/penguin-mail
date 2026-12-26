//! The signature box's helpers: the marks Bold, Italic and Link write, and
//! the page its Preview shows.

use mailrs_client::compose::signature_marks::{self, Mark};
use mailrs_domain::translate::gettext;

/// What a signature button or shortcut makes of the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SignatureMark {
    Bold,
    Italic,
    Link,
}

impl From<SignatureMark> for Mark {
    fn from(mark: SignatureMark) -> Self {
        match mark {
            SignatureMark::Bold => Mark::Bold,
            SignatureMark::Italic => Mark::Italic,
            SignatureMark::Link => Mark::Link,
        }
    }
}

/// A signature after a mark went on or came off, and what to select in it.
/// Offsets count Unicode scalars, as Swift's `unicodeScalars` does.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MarkedSignature {
    pub text: String,
    pub start: u32,
    pub end: u32,
}

/// `mark` written around the scalars `start..end` of the signature `text`,
/// or taken off when they already wear it. Markdown or HTML marks follow
/// what the signature is written in.
#[uniffi::export]
pub fn mark_signature(text: String, start: u32, end: u32, mark: SignatureMark) -> MarkedSignature {
    let marked = signature_marks::mark_signature(&text, start as usize..end as usize, mark.into());
    let count = |at: usize| u32::try_from(at).unwrap_or(u32::MAX);
    MarkedSignature {
        text: marked.text,
        start: count(marked.selection.start),
        end: count(marked.selection.end),
    }
}

/// The sealed page a signature box's Preview shows: the signature
/// `template` makes for `email` as a message carries it, drawn dark when
/// the app is. It runs no script and loads nothing.
#[uniffi::export]
pub fn signature_preview_page(template: String, email: String, dark: bool) -> String {
    mailrs_client::compose::signature_preview_page(&gettext("Preview"), &template, &email, dark)
}
