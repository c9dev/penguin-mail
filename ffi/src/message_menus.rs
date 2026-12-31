//! The menu of one message in the open conversation, the menu of a link in
//! its body, and the warning a hovered link carries, for Swift. The
//! decisions and the words are `mailrs_client::open_thread::{menus, links}`.

use std::rc::Rc;

use futures::future::LocalBoxFuture;
use mailrs_client::open_thread::links::{self, Kind};
use mailrs_client::open_thread::menus::{self, Item};
use mailrs_domain::AccountId;

use crate::accounts::{self, MailboxKey};
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// What an item of a message's menu does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MessageItemKind {
    Reply,
    ReplyAll,
    Forward,
    Archive,
    Trash,
    DeleteForever,
    MarkRead,
    MarkUnread,
    Flag,
    Unflag,
    /// Opens the flag colors; the colors are the Flag Color command's.
    FlagColor,
    Label,
    MoveToFolder,
    Tags,
    Export,
    CopyAddress,
    CreateRule,
}

impl From<Item> for MessageItemKind {
    fn from(item: Item) -> MessageItemKind {
        match item {
            Item::Reply => MessageItemKind::Reply,
            Item::ReplyAll => MessageItemKind::ReplyAll,
            Item::Forward => MessageItemKind::Forward,
            Item::Archive => MessageItemKind::Archive,
            Item::Trash => MessageItemKind::Trash,
            Item::DeleteForever => MessageItemKind::DeleteForever,
            Item::MarkRead => MessageItemKind::MarkRead,
            Item::MarkUnread => MessageItemKind::MarkUnread,
            Item::Flag => MessageItemKind::Flag,
            Item::Unflag => MessageItemKind::Unflag,
            Item::FlagColor => MessageItemKind::FlagColor,
            Item::Label => MessageItemKind::Label,
            Item::MoveToFolder => MessageItemKind::MoveToFolder,
            Item::Tags => MessageItemKind::Tags,
            Item::Export => MessageItemKind::Export,
            Item::CopyAddress => MessageItemKind::CopyAddress,
            Item::CreateRule => MessageItemKind::CreateRule,
        }
    }
}

/// One item of a message's menu.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MessageItemData {
    pub kind: MessageItemKind,
    pub title: String,
}

/// The menu of one message: a heading naming the message, then groups of
/// items the menu draws apart. `address` is what Copy Address copies.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MessageMenuData {
    pub heading: String,
    pub groups: Vec<Vec<MessageItemData>>,
    pub address: Option<String>,
    /// The person's own message actions, by name, in a group of their own.
    pub actions: Vec<String>,
}

/// What an item of a link's menu does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LinkItemKind {
    CopyLink,
    CopyLinkWithoutTrackers,
    CopyAddress,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LinkItemData {
    pub kind: LinkItemKind,
    pub title: String,
    /// What the item copies.
    pub value: String,
}

/// The menu of a link: the site or address as its heading, and its items.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LinkMenuData {
    pub heading: String,
    pub items: Vec<LinkItemData>,
}

/// What a hovered link shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LinkPreviewData {
    pub site: String,
    pub address: String,
    /// Why the link looks unsafe, in words; empty when it does not.
    pub reason: String,
}

/// The menu of `message` of a thread on `account`, as `mailbox` lists it.
pub(crate) async fn menu(
    owned: &Rc<Owned>,
    message: menus::Message,
    account: AccountId,
    mailbox: MailboxKey,
) -> Option<MessageMenuData> {
    let settings = owned.settings.settings();
    let read = accounts::read(&owned.core, &settings).await.ok()?;
    let mailbox = mailbox.mailbox(&read.mail, &settings);
    let running = owned.core.account(account);
    let offers = mailrs_client::offered::offers_for(running.as_ref().map(|sync| sync.services()));
    let groups = menus::groups(&message, &mailbox, offers)
        .into_iter()
        .map(|group| {
            group
                .into_iter()
                .map(|item| MessageItemData {
                    kind: item.into(),
                    title: item.label(),
                })
                .collect()
        })
        .collect();
    Some(MessageMenuData {
        heading: menus::heading(&message),
        groups,
        address: message.sender.clone(),
        actions: match menus::runs_actions(&message) {
            true => crate::message_actions::listed(owned),
            false => Vec::new(),
        },
    })
}

/// The scripts a message page runs for its menus and its link preview.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PageScriptsData {
    /// Asks for the menu of the message under the pointer, or of a link in
    /// its body, by clicking a `mailrs:menu/` or `mailrs:link/` address.
    pub menu: String,
    /// Asks for the menu of the message holding the focus, as the Menu key
    /// does.
    pub menu_key: String,
    /// Tells the window which link the pointer is on, through the
    /// `mailrsLink` script message, and shows what the window answers
    /// through `window.mailrsShowLinkPreview`.
    pub link_preview: String,
}

/// What a message page asked its window for.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum PageRequestData {
    Menu {
        message_id: String,
        x: f64,
        y: f64,
    },
    Link {
        message_id: String,
        href: String,
        x: f64,
        y: f64,
    },
}

#[uniffi::export]
impl PenguinMail {
    /// The scripts a message page runs for its menus.
    pub fn page_scripts(&self) -> PageScriptsData {
        use mailrs_client::open_thread::scripts;
        PageScriptsData {
            menu: scripts::MENU.to_string(),
            menu_key: scripts::MENU_KEY.to_string(),
            link_preview: scripts::LINK_PREVIEW.to_string(),
        }
    }

    /// What the page asked for by navigating to `uri`, when it is a menu
    /// request.
    pub fn page_request(&self, uri: String) -> Option<PageRequestData> {
        use mailrs_client::open_thread::scripts::{Request, request};
        Some(match request(&uri)? {
            Request::Menu { message_id, x, y } => PageRequestData::Menu { message_id, x, y },
            Request::Link {
                message_id,
                href,
                x,
                y,
            } => PageRequestData::Link {
                message_id,
                href,
                x,
                y,
            },
        })
    }

    /// The menu of a link in a message body, or none for a link that is
    /// neither a web nor a mail link, which falls back to the message's
    /// menu.
    pub fn link_menu(&self, href: String) -> Option<LinkMenuData> {
        let (heading, items) = links::entries(&href)?;
        Some(LinkMenuData {
            heading,
            items: items
                .into_iter()
                .map(|entry| LinkItemData {
                    kind: match entry.kind {
                        Kind::CopyLink => LinkItemKind::CopyLink,
                        Kind::CopyLinkWithoutTrackers => LinkItemKind::CopyLinkWithoutTrackers,
                        Kind::CopyAddress => LinkItemKind::CopyAddress,
                    },
                    title: entry.label,
                    value: entry.text,
                })
                .collect(),
        })
    }

    /// The link to open for a click on `href`: without its tracking
    /// parameters when the preference asks for that.
    pub async fn open_link(&self, href: String) -> Result<String, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, String> {
            Box::pin(async move {
                let strip = owned.settings.settings().remove_trackers;
                let opened = links::opened(&href, strip);
                if opened != href {
                    links::count_cleaned(&owned.core);
                }
                opened
            })
        })
        .await
    }

    /// Counts a link copied without its tracking codes, for the Privacy
    /// page. Nothing waits for it.
    pub fn link_copied_without_trackers(&self) {
        self.post(|owned| links::count_cleaned(&owned.core));
    }

    /// What hovering `href`, shown as `text`, says: the site, the
    /// address, and a warning when the link looks unsafe. None for a link
    /// with no preview.
    pub fn link_preview(&self, href: String, text: String) -> Option<LinkPreviewData> {
        links::preview(&href, &text).map(|shown| LinkPreviewData {
            site: shown.site,
            address: shown.address,
            reason: shown.reason,
        })
    }
}
