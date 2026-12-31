//! What a press in the conversation view asks the window to do.

use crate::compose::ReplyKind;
use crate::invitation;

pub enum Action {
    /// The event card asked for something: an answer, or a hand-off to the
    /// desktop calendar.
    Invitation(invitation::Action),
    /// The Summarize pill above the thread: ask the assistant to sum up
    /// the conversation on screen.
    Summarize,
    Explain,
    /// The read receipt card's buttons: send the receipt for the message,
    /// or decline it.
    Receipt {
        message_id: String,
        send: bool,
    },
    /// Move to Junk on a sender warning, which only ever moves mail there.
    MoveToJunk,
    /// I Know This Address on a sender warning, and its Undo.
    KnowSender {
        message_id: String,
        known: bool,
    },
    /// A button of a booking or account card.
    Card(crate::render::cards::Act),
    Reply(ReplyKind),
    EditDraft,
    Archive,
    Trash,
    Junk,
    ToggleStar,
    ToggleRead,
    /// Mark read or unread whatever the thread is now, for the keys that
    /// say which.
    MarkRead,
    MarkUnread,
    LoadImages,
    /// A folded message opened in place.
    Unfolded,
    Unsubscribe,
    /// Close the mailing list band, for good when the message names a
    /// sender to remember it for.
    HideListNotice,
    SaveAttachment {
        message_id: String,
        index: usize,
    },
    /// Show one attachment without leaving the window.
    PreviewAttachment {
        message_id: String,
        index: usize,
    },
    /// Write every attachment of one message into a folder.
    SaveAllAttachments {
        message_id: String,
    },
    /// Show one message as it arrived, from where it could save it as an
    /// .eml file: the way out for a body the page could not draw.
    ViewSource {
        message_id: String,
    },
    Mailto(String),
    /// The card for one sender, asked for by clicking their name.
    ShowContact(String),
    /// The menu for one message of the thread, asked for by a right click
    /// or the Menu key. The point is where the pointer was, in the web
    /// view's own coordinates.
    MessageMenu {
        message_id: String,
        x: f64,
        y: f64,
    },
    /// A web link the reader clicked in a message body.
    OpenLink(String),
    /// The menu for a web or mail link in a message body, asked for by a
    /// right click or the Menu key at the focused link. Carries the enclosing
    /// `message_id` so the window can fall back to the message menu when
    /// `href` has no usable address. The point is in the web view's own
    /// coordinates.
    LinkMenu {
        message_id: String,
        href: String,
        x: f64,
        y: f64,
    },
    /// The translation card's button: translate the open message, or turn
    /// the translation it already has over.
    Translate,
    /// The translation card's Never Translate: stop offering to translate
    /// messages in this language, by its code.
    NeverTranslate(&'static str),
}
