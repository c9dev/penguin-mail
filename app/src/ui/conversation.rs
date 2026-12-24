//! The right pane: the whole thread in one WebView.
//!
//! Page JavaScript is off (`enable-javascript-markup` is false), so email
//! cannot run scripts. The app still runs a few tiny scripts of its own
//! through the WebKit API: collapsing a message, scrolling to one,
//! [`MENU_SCRIPT`], which asks for the menu of the message under the
//! pointer, [`READY_SCRIPT`], which says the page is parsed, and
//! [`PATCH_SCRIPT`], which replaces the articles a change touched. Finding
//! text is WebKit's own, through [`FindBar`].
//!
//! The pictures an HTML body names by `cid:` never enter the page. It asks
//! for each at an address of the `mailrs-cid` scheme, which every view in
//! the process answers through one handler, from its own open thread. A
//! request that comes before the pictures arrive waits for them, so the
//! text goes on screen first and the pictures fill in where they belong.
//!
//! The open thread decides what the page needs, in `OpenThread::page`:
//! the whole document, or new HTML for some of its articles. A whole
//! document goes to `load_html`. A patch waits until the latest document
//! is parsed, since a script run before then reaches the page that was
//! there before it, and then replaces the articles in place, which keeps
//! the reader where they were.

#[cfg(test)]
pub(crate) mod checks;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::{Rc, Weak};

use crate::ui::safe_popover::{may_present, safe_popup_at};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_domain::{Category, FlagColor, Folder, MessageMeta, Target};

use super::card_place::Host as CardHost;
use super::find::FindBar;
use super::invitation::{self, EventCard};
use super::pgp::PgpCard;
use super::queued::QueuedCard;
use super::translation::TranslationCard;
use super::{name, name_with_shortcut};
use crate::web::{self, WebView};
use mailrs_client::compose::ReplyKind;
use mailrs_client::inline::{self, Address, Served};
use mailrs_client::invitation::Showing;
use mailrs_client::offered::Filing;
use mailrs_client::open_thread::Translation;
use mailrs_client::open_thread::run::{Fetched, InlinePictures};
use mailrs_client::open_thread::{Article, OpenThread, Page, Unsent};
use mailrs_client::protection::run::{Claimed, Installed};
use mailrs_client::protection::{self};
use mailrs_client::render::{FOLD_MS, Theme};
use mailrs_client::toolbar::{self, Holds};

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
    /// A button of a booking or account card.
    Card(mailrs_client::render::cards::Act),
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

/// The one script the page carries of its own accord. WebKit injects it
/// after each load, so it outlives the redraws a thread goes through.
///
/// It exists because the app cannot tell which message the pointer is
/// over: WebKit's own `context-menu` signal arrives with a hit test and no
/// way to run JavaScript, and the message bodies sit inside shadow roots
/// where the signal's node says little. The script reads the message under
/// the pointer and asks for its menu through the `mailrs:` scheme the app
/// already intercepts, by clicking a link the way the page's own links are
/// clicked.
///
/// The `.menu` button on each message's header asks the same way. A web or
/// mail link in an open message's body asks for its own menu through
/// `mailrs:link/`, at the pointer, or at the focused link for the Menu key.
///
/// A right click over selected words keeps WebKit's own menu, so Copy
/// still works on a quotation the reader picked out. On macOS, WKWebView
/// selects the word or link under the pointer between `mousedown` and
/// `contextmenu`; recording whether text was already selected on press
/// allows the script to clear that automatic selection and open our menu
/// instead.
const MENU_SCRIPT: &str = r#"(function () {
  var asked = 0;
  var ask = function (article, x, y) {
    var id = encodeURIComponent(article.id.substring(2));
    var link = document.createElement('a');
    link.href = 'mailrs:menu/' + id + '/' + Math.round(x) + '/' + Math.round(y) +
      '/' + (++asked);
    document.body.appendChild(link);
    link.click();
    link.remove();
  };
  var rangeNonEmpty = function (ranges) {
    return Boolean(
      ranges && ranges.length &&
      (ranges[0].startContainer !== ranges[0].endContainer ||
       ranges[0].startOffset !== ranges[0].endOffset)
    );
  };
  var hasSelection = function (path) {
    var sel = window.getSelection && window.getSelection();
    if (sel && (String(sel) || sel.type === 'Range' || sel.isCollapsed === false)) return true;
    if (!path) return false;
    for (var i = 0; i < path.length; i++) {
      var node = path[i];
      if (!(node instanceof ShadowRoot)) continue;
      if (node.getSelection && String(node.getSelection())) return true;
      if (sel && typeof sel.getComposedRanges === 'function') {
        try {
          if (rangeNonEmpty(sel.getComposedRanges({ shadowRoots: [node] }))) return true;
        } catch (_) {}
        try {
          if (rangeNonEmpty(sel.getComposedRanges(node))) return true;
        } catch (_) {}
      }
    }
    return false;
  };
  var clearSelection = function (path) {
    var sel = window.getSelection && window.getSelection();
    if (sel && sel.removeAllRanges) sel.removeAllRanges();
    if (!path) return;
    for (var i = 0; i < path.length; i++) {
      var node = path[i];
      if (node instanceof ShadowRoot && node.getSelection) {
        var shadowSel = node.getSelection();
        if (shadowSel && shadowSel.removeAllRanges) shadowSel.removeAllRanges();
      }
    }
  };
  var selectedAtPress = null;
  document.addEventListener('mousedown', function (event) {
    var menuPress = event.button === 2 || (event.button === 0 && event.ctrlKey);
    selectedAtPress = menuPress ? hasSelection(event.composedPath()) : null;
  }, true);
  document.addEventListener('keydown', function () { selectedAtPress = null; }, true);
  window.addEventListener('blur', function () { selectedAtPress = null; });
  var hasUserSelection = function (path) {
    var before = selectedAtPress;
    selectedAtPress = null;
    if (!hasSelection(path)) return false;
    if (before !== false) return true;
    clearSelection(path);
    return false;
  };
  // Exposed for the WebKit checks in checks.rs.
  window.mailrsHasSelection = hasSelection;
  var messageAt = function (node) {
    return node && node.closest ? node.closest('.message') : null;
  };
  var supportedLink = function (link) {
    return Boolean(link && link.href && /^(https?|mailto):/i.test(link.href.trim()));
  };
  var expandedArticle = function (node) {
    if (!(node instanceof Element) || node.getRootNode() !== document ||
        !node.classList.contains('body')) {
      return null;
    }
    return node.closest ? node.closest('.message.expanded') : null;
  };
  // A web or mail link inside an open message's body, paired with its article
  // so Rust can fall back to the message menu if the href is unusable. Walking
  // composedPath() crosses shadow roots and handles text nodes.
  var bodyLinkIn = function (path) {
    var link = null;
    for (var i = 0; i < path.length; i++) {
      var node = path[i];
      if (!link && node instanceof HTMLAnchorElement && node.hasAttribute('href')) {
        link = node;
      }
      var article = expandedArticle(node);
      if (article) return supportedLink(link) ? { link: link, article: article } : null;
    }
    return null;
  };
  var bodyLink = function (node) {
    var link = node && node.closest ? node.closest('a[href]') : null;
    if (!supportedLink(link)) return null;
    var root = link.getRootNode();
    var host = root instanceof ShadowRoot ? root.host : link;
    var body = host.closest && host.closest('.message.expanded .body');
    var article = body ? messageAt(body) : null;
    return article ? { link: link, article: article } : null;
  };
  var clamp = function (value, max) {
    return Math.max(0, Math.min(value, max));
  };
  var askLink = function (article, link, x, y) {
    var id = encodeURIComponent(article.id.substring(2));
    var anchor = document.createElement('a');
    anchor.href = 'mailrs:link/' + id + '/' + Math.round(x) + '/' + Math.round(y) + '/' +
      (++asked) + '/' + encodeURIComponent(link.href);
    document.body.appendChild(anchor);
    anchor.click();
    anchor.remove();
  };
  document.addEventListener('contextmenu', function (event) {
    var path = event.composedPath();
    if (hasUserSelection(path)) return;
    var target = bodyLinkIn(path);
    if (target) {
      event.preventDefault();
      askLink(target.article, target.link, event.clientX, event.clientY);
      return;
    }
    var article = messageAt(event.target);
    if (!article) return;
    event.preventDefault();
    ask(article, event.clientX, event.clientY);
  }, true);
  // The visible button opens the menu at itself, below its right edge:
  // it sits at the right of the header, so the menu opens leftwards.
  document.addEventListener('click', function (event) {
    var button = event.target.closest && event.target.closest('.message .menu');
    if (!button) return;
    event.preventDefault();
    var box = button.getBoundingClientRect();
    ask(messageAt(button), box.right, box.bottom + 2);
  });
  window.mailrsMenuKey = function () {
    var active = document.activeElement;
    while (active && active.shadowRoot && active.shadowRoot.activeElement) {
      active = active.shadowRoot.activeElement;
    }
    var target = bodyLink(active);
    if (target) {
      var at = target.link.getBoundingClientRect();
      if (at.width !== 0 || at.height !== 0) {
        var offscreen = at.top < 0 || at.left < 0 ||
          at.bottom > window.innerHeight || at.right > window.innerWidth;
        if (offscreen && target.link.scrollIntoView) {
          target.link.scrollIntoView({ block: 'nearest', inline: 'nearest' });
          at = target.link.getBoundingClientRect();
        }
        var x = clamp(at.left, window.innerWidth || at.left);
        var y = clamp(at.bottom + 2, window.innerHeight || (at.bottom + 2));
        askLink(target.article, target.link, x, y);
        return;
      }
    }
    var article = messageAt(document.activeElement) ||
      document.querySelector('.message.expanded');
    if (!article) return;
    var box = article.getBoundingClientRect();
    ask(article, box.left + 16, box.top + 16);
  };
})()"#;

/// Tells the view the page is parsed, with the number of the load it came
/// from, so a patch meant for it is not run against the page before. It
/// runs when the document is parsed, before its pictures arrive.
const READY_SCRIPT: &str = "window.webkit.messageHandlers.mailrsReady.postMessage(\
     document.documentElement.getAttribute('data-load') || '')";

/// Replaces articles, each by the `id` of its message, with new HTML that
/// holds its body in a declarative shadow root. Only `setHTMLUnsafe` reads
/// those roots out of a string, so a WebKit without it answers `whole` and
/// the view loads the page instead. The first article still on screen
/// keeps its place, since WebKit does no scroll anchoring of its own and
/// an article above the reader that grew would push them down. Each
/// replacement keeps disclosures open or closed as the reader left them,
/// including quoted history inside the body's shadow root.
const PATCH_SCRIPT: [&str; 2] = [
    r#"(function (patches) {
  if (window.mailrsHideLinkPreview) window.mailrsHideLinkPreview();
  var holder = document.createElement('template');
  if (typeof holder.setHTMLUnsafe !== 'function') return 'whole';
  function keepDisclosures(before, after) {
    var oldDetails = before.querySelectorAll('details');
    var newDetails = after.querySelectorAll('details');
    for (var i = 0; i < Math.min(oldDetails.length, newDetails.length); i++) {
      newDetails[i].open = oldDetails[i].open;
    }
    var oldBodies = before.querySelectorAll('.body.html');
    var newBodies = after.querySelectorAll('.body.html');
    for (var i = 0; i < Math.min(oldBodies.length, newBodies.length); i++) {
      if (oldBodies[i].shadowRoot && newBodies[i].shadowRoot) {
        keepDisclosures(oldBodies[i].shadowRoot, newBodies[i].shadowRoot);
      }
    }
  }
  var anchor = null;
  var messages = document.querySelectorAll('article.message');
  for (var i = 0; i < messages.length; i++) {
    if (messages[i].getBoundingClientRect().bottom > 0) { anchor = messages[i].id; break; }
  }
  var before = anchor ? document.getElementById(anchor).getBoundingClientRect().top : 0;
  var missed = 0;
  patches.forEach(function (patch) {
    var old = document.getElementById('m-' + patch[0]);
    holder.setHTMLUnsafe(patch[1]);
    var fresh = holder.content.firstElementChild;
    if (old && fresh) {
      keepDisclosures(old, fresh);
      old.replaceWith(fresh);
    } else missed++;
  });
  if (anchor) {
    var now = document.getElementById(anchor);
    if (now) window.scrollBy(0, now.getBoundingClientRect().top - before);
  }
  return missed ? 'whole' : 'done';
})("#,
    ")",
];

/// Asks the page for the menu of the message holding the focus, as the Menu
/// key or Shift+F10 does. The app sends the keys here instead of letting the
/// page see them: WebKit keeps an empty text field inside the view, and GTK
/// gives that field the same two keys for its Cut and Paste menu, which then
/// opens in the window's corner and leaves no room for the message's own.
const MENU_KEY_SCRIPT: &str = "window.mailrsMenuKey && window.mailrsMenuKey()";

struct Buttons {
    archive: gtk::Button,
    trash: gtk::Button,
    junk: gtk::Button,
    read: gtk::Button,
    print: gtk::Button,
    source: gtk::Button,
    add_task: gtk::Button,
    star: adw::SplitButton,
    reply: gtk::Button,
    reply_all: gtk::Button,
    forward: gtk::Button,
    edit: gtk::Button,
    more: gtk::MenuButton,
}

/// The widget behind one slot of the header bar.
fn slot_widget(
    buttons: &Buttons,
    labels: &adw::SplitButton,
    tags: &gtk::MenuButton,
    slot: toolbar::Slot,
) -> gtk::Widget {
    use toolbar::Slot;
    match slot {
        Slot::Reply => buttons.reply.clone().upcast(),
        Slot::ReplyAll => buttons.reply_all.clone().upcast(),
        Slot::Forward => buttons.forward.clone().upcast(),
        Slot::Edit => buttons.edit.clone().upcast(),
        Slot::Archive => buttons.archive.clone().upcast(),
        Slot::Trash => buttons.trash.clone().upcast(),
        Slot::Junk => buttons.junk.clone().upcast(),
        Slot::Read => buttons.read.clone().upcast(),
        Slot::Print => buttons.print.clone().upcast(),
        Slot::Source => buttons.source.clone().upcast(),
        Slot::AddTask => buttons.add_task.clone().upcast(),
        Slot::Flag => buttons.star.clone().upcast(),
        Slot::Labels => labels.clone().upcast(),
        Slot::Tags => tags.clone().upcast(),
    }
}

/// The More menu of a loose message's window: the replies; Print, View
/// Source and Export; and Always Load Images. Everything that acts on a
/// mailbox is left out, since the message is in none.
fn loose_menu() -> gio::Menu {
    let more = gio::Menu::new();
    let replies = gio::Menu::new();
    replies.append(Some(&gettext("Reply")), Some("win.reply"));
    replies.append(Some(&gettext("Reply All")), Some("win.reply-all"));
    replies.append(Some(&gettext("Forward")), Some("win.forward"));
    more.append_section(None, &replies);
    let views = gio::Menu::new();
    views.append(Some(&gettext("Print…")), Some("win.print"));
    views.append(Some(&gettext("View Source")), Some("win.view-source"));
    views.append(Some(&gettext("Export…")), Some("win.export"));
    more.append_section(None, &views);
    more.append(
        Some(&gettext("Customize Toolbar…")),
        Some("win.customize-toolbar"),
    );
    let sender = gio::Menu::new();
    sender.append(
        Some(&gettext("Always Load Images…")),
        Some("win.always-load-images"),
    );
    more.append_section(None, &sender);
    more
}

/// Fills `menu` with one Categorize Sender item for each of `set`. The key
/// is the provider's own name for the category and stays as it is.
fn fill_categorize(menu: &gio::Menu, set: &[Category]) {
    for category in set {
        let item = gio::MenuItem::new(Some(&category.name()), None);
        item.set_action_and_target_value(
            Some("win.categorize-sender"),
            Some(&category.key().to_variant()),
        );
        menu.append_item(&item);
    }
}

pub struct ConversationView {
    pub page: adw::NavigationPage,
    /// Applies or removes labels; the window fills its popover. A split
    /// button like the flag's beside it, whose two parts both open the
    /// labels.
    pub label_button: adw::SplitButton,
    /// Applies or removes tags on an account that keeps them; the window
    /// fills its popover each time it opens. Shown only where
    /// `toolbar::shows` says, beside the Labels button.
    pub tag_button: gtk::MenuButton,
    /// Opens or closes the assistant beside the mail. The window wires
    /// it to the assistant panel's own toggle path (R12) and hides it
    /// with `set_detached`, since a conversation of its own has no
    /// assistant panel to open.
    pub assistant_toggle: gtk::ToggleButton,
    /// The bar of buttons above the conversation, the widest part the
    /// pane cannot shrink.
    header: adw::HeaderBar,
    many: adw::StatusPage,
    /// The empty pane in season: the scene and its greeting.
    season: super::seasonal::Page,
    seasoned: Cell<bool>,
    many_read: gtk::Button,
    many_star: gtk::Button,
    many_mute: gtk::Button,
    many_junk: gtk::Button,
    many_trash: gtk::Button,
    stack: gtk::Stack,
    webview: WebView,
    banner: adw::Banner,
    /// The event card, shown inside the message that carries an
    /// invitation.
    pub card: Rc<EventCard>,
    /// Lays the card over its place in the page.
    card_host: Rc<CardHost>,
    /// One strip for each open task made from this conversation.
    pub task_strips: gtk::Box,
    /// The band [`Self::task_strips`] sits in, shown while it holds one.
    pub task_band: adw::Clamp,
    /// The card above that, shown when gpg has something to say about the
    /// message.
    seal: Rc<PgpCard>,
    /// The card above the message, shown when the message is in a
    /// language the interface is not in.
    pub translate: Rc<TranslationCard>,
    /// The card at the top, shown for a queued message: when it goes, or
    /// why it has not gone, and what the person can do about it.
    queued: QueuedCard,
    /// Ctrl+F over the message. WebKit finds the text; the bar says where
    /// in the matches the reader is.
    find: Rc<FindBar>,
    /// The messages the find bar opened, kept so they close again when it
    /// goes away.
    find_closed: RefCell<Vec<String>>,
    /// The mailing list band: words, Unsubscribe and a close button.
    list_banner: gtk::Revealer,
    /// Senders whose band the person hid; the settings' copy.
    hidden_lists: RefCell<BTreeSet<String>>,
    /// The menu section whose first item adds or removes the sender as a VIP.
    sender_menu: gio::Menu,
    /// The Categorize Sender submenu, last in the sender section while
    /// the account can sort a sender's mail.
    categorize_menu: gio::Menu,
    /// The menu section holding Mute, whose wording follows the thread.
    mark_menu: gio::Menu,
    /// The menu section holding Archive, Trash and Junk, whose wording
    /// follows the mailbox.
    filing_menu: gio::Menu,
    /// Everything that can be done to the conversations on screen. More
    /// Actions shows it, and so does a right click in the list.
    thread_menu: gio::Menu,
    /// Remind Me times, recomputed whenever a conversation opens.
    remind: gio::Menu,
    buttons: Buttons,
    /// Capsules in the saved order, with the slots each one holds.
    capsules: RefCell<Vec<(gtk::Box, Vec<toolbar::Slot>)>>,
    toolbar_layout: RefCell<Option<Vec<toolbar::Slot>>>,
    /// The menu for one message. One popover serves the whole thread: the
    /// model changes with the message the menu was asked for.
    menu: gtk::PopoverMenu,
    /// Where that menu last opened, in the web view's coordinates, so a
    /// popover an item leads to comes up in the same place.
    menu_at: Cell<(i32, i32)>,
    /// The popover an item led to, such as the label list. Held so the one
    /// before it lets go of the view.
    menu_popover: RefCell<Option<gtk::Popover>>,
    filter: RefCell<Option<web::Filter>>,
    open: RefCell<Option<OpenThread>>,
    /// Counts the threads asked for, so a store read that answers after a
    /// later click can tell it lost.
    loading: Cell<u64>,
    /// The thread on its way into this view, until it shows or the view
    /// clears. Keys and buttons act on it, not on the thread being left.
    loading_for: RefCell<Option<Target>>,
    /// When the page was last drawn again after a crash.
    crash_redraw: Cell<Option<std::time::Instant>>,
    scroll_to: RefCell<Option<String>>,
    /// The message the page scrolled to once parsed. Pictures arriving
    /// later can push it down, so it is scrolled to again when the load
    /// finishes, unless the reader has moved.
    scrolled: RefCell<Option<String>>,
    /// The number of the latest whole page given to WebKit.
    loads: Cell<u64>,
    /// The number of the latest page WebKit has parsed.
    ready: Cell<u64>,
    /// Articles waiting for the latest page to be parsed.
    waiting: RefCell<Vec<Article>>,
    /// The page's requests for pictures that have not arrived yet.
    held: RefCell<Vec<(Address, web::Request)>>,
    compact: Cell<bool>,
    /// The bar's narrowest width with every button it would show while not
    /// compact, without the window's buttons.
    full_bar: Cell<i32>,
    detached: Cell<bool>,
    /// A loose message's window, which has no mailbox to act on.
    loose: Cell<bool>,
    /// The mail the header acts on comes from one account that keeps tags.
    tags: Cell<bool>,
    /// Whether the head of the page offers Summarize.
    summarize: Cell<bool>,
    /// This view, for the answers WebKit gives later.
    this: Weak<ConversationView>,
}

impl ConversationView {
    /// Keeps adjoining toolbar containers at the same height as their bars change.
    pub(crate) fn group_toolbar_height(&self, group: &gtk::SizeGroup) {
        if let Some(bar) = super::top_bar(&self.header) {
            group.add_widget(&bar);
        }
    }

    /// The assistant takes the main window controls while it occupies the outer edge.
    pub(crate) fn set_assistant_docked(&self, docked: bool) {
        self.header.set_show_end_title_buttons(!docked);
    }

    pub fn new(on_action: impl Fn(Action) + 'static) -> Rc<ConversationView> {
        let on_action: Rc<dyn Fn(Action)> = Rc::new(on_action);
        // The page asks for its pictures before the view around it exists,
        // so the handler finds the view through this once it does.
        let owner: Rc<RefCell<Weak<ConversationView>>> = Rc::default();
        let webview = {
            let owner = Rc::clone(&owner);
            WebView::reading(inline::SCHEME, move |request| {
                match owner.borrow().upgrade() {
                    Some(view) => view.serve(request),
                    None => request.refuse(),
                }
            })
        };
        for script in [MENU_SCRIPT, READY_SCRIPT] {
            webview.add_script(script);
        }
        super::link_preview::attach(&webview);

        let empty = adw::StatusPage::builder()
            .icon_name("penguin-mail-mark-symbolic")
            .title(gettext("No Conversation Selected"))
            .css_classes(["compact", "nothing-open"])
            .build();
        // An empty pane recedes: the compact size and a dimmed title
        // (style.css, .nothing-open), below an open conversation's subject.
        let banner = adw::Banner::builder()
            .title(gettext("Remote images are hidden to protect your privacy"))
            .button_label(gettext("Load Images"))
            .revealed(false)
            .build();
        let (list_banner, unsubscribe, hide_list) = list_band();
        let bulk = adw::WrapBox::builder()
            .child_spacing(10)
            .line_spacing(10)
            .align(0.5)
            .build();
        let (mut many_read, mut many_star, mut many_mute, mut many_junk, mut many_trash) =
            (None, None, None, None, None);
        for (label, action) in [
            (gettext("Archive"), "win.archive"),
            (gettext("Mark as Read"), "win.toggle-read"),
            (gettext("Flag"), "win.toggle-star"),
            (gettext("Mute"), "win.mute"),
            (gettext("Junk"), "win.junk"),
            (gettext("Move to Trash"), "win.trash"),
        ] {
            let pill = gtk::Button::builder()
                .label(label)
                .action_name(action)
                .css_classes(["pill"])
                .build();
            match action {
                "win.archive" => pill.add_css_class("suggested-action"),
                "win.toggle-read" => many_read = Some(pill.clone()),
                "win.toggle-star" => many_star = Some(pill.clone()),
                "win.mute" => many_mute = Some(pill.clone()),
                "win.junk" => many_junk = Some(pill.clone()),
                "win.trash" => many_trash = Some(pill.clone()),
                _ => {}
            }
            bulk.append(&pill);
        }
        let (many_read, many_star, many_mute, many_junk, many_trash) = (
            many_read.expect("the bulk actions include read"),
            many_star.expect("the bulk actions include star"),
            many_mute.expect("the bulk actions include mute"),
            many_junk.expect("the bulk actions include junk"),
            many_trash.expect("the bulk actions include trash"),
        );
        let many = adw::StatusPage::builder()
            .icon_name("penguin-mail-inbox-symbolic")
            .title(gettext("Several Conversations Selected"))
            .description(gettext(
                "Actions and shortcuts apply to all of them. Esc clears the selection.",
            ))
            .child(&bulk)
            .build();
        let card = {
            let on_action = Rc::clone(&on_action);
            EventCard::new(move |action| on_action(Action::Invitation(action)))
        };
        let seal = PgpCard::new();
        let translate = {
            let on_action = Rc::clone(&on_action);
            let never = Rc::clone(&on_action);
            TranslationCard::new(
                move || on_action(Action::Translate),
                move |code| never(Action::NeverTranslate(code)),
            )
        };
        let queued = QueuedCard::new();
        let web_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        super::narrow_with_page(&web_box);
        web_box.append(&queued.widget);
        web_box.append(&list_banner);
        web_box.append(&banner);
        web_box.append(&seal.widget);
        web_box.append(&translate.widget);
        let task_strips = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["tk-strips"])
            .build();
        let task_band = super::page_column(&task_strips, "task-area");
        web_box.append(&task_band);
        // The event card sits inside the message that carries the
        // invitation, laid over the place the page keeps for it.
        let card_host = CardHost::new(&webview, &card.widget);
        web_box.append(&card_host.overlay);
        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .build();
        stack.add_named(&empty, Some("empty"));
        let season = super::seasonal::Page::new(super::seasonal::Words::Reading);
        stack.add_named(&season.widget, Some("season"));
        stack.add_named(&web_box, Some("thread"));
        stack.add_named(&many, Some("many"));

        let button = |icon: &str, tip: String| {
            let button = gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(&tip)
                .build();
            name_with_shortcut(&button, &tip);
            button
        };
        let buttons = Buttons {
            print: button("document-print-symbolic", gettext("Print…")),
            source: button("text-x-generic-symbolic", gettext("View Source")),
            add_task: {
                let add = gtk::Button::builder()
                    .child(
                        &adw::ButtonContent::builder()
                            .icon_name("penguin-mail-task-symbolic")
                            .label(gettext("Add Task"))
                            .build(),
                    )
                    .tooltip_text(gettext("Add a task for this message"))
                    .build();
                name(&add, &gettext("Add Task"));
                add
            },
            archive: button(
                "penguin-mail-archive-symbolic",
                gettext("Archive (E or Ctrl+Alt+A)"),
            ),
            trash: button("user-trash-symbolic", gettext("Move to Trash (Delete)")),
            junk: button("mail-mark-junk-symbolic", gettext("Junk (Ctrl+Shift+J)")),
            read: button(
                "mail-unread-symbolic",
                gettext("Mark as Unread (Ctrl+Shift+U)"),
            ),
            star: {
                let star = adw::SplitButton::builder()
                    .icon_name("penguin-mail-flag-outline-symbolic")
                    .tooltip_text(gettext("Flag (Ctrl+Shift+L)"))
                    .dropdown_tooltip(gettext("Choose Flag Color"))
                    .popover(&flag_colors())
                    .build();
                name_with_shortcut(&star, &gettext("Flag (Ctrl+Shift+L)"));
                name_arrow(
                    &star,
                    &gettext("Choose Flag Color"),
                    &gettext("Flags it in the color you chose last, or takes the flag off"),
                );
                star
            },
            reply: button("mail-reply-sender-symbolic", gettext("Reply (Ctrl+R)")),
            reply_all: button(
                "mail-reply-all-symbolic",
                gettext("Reply All (Ctrl+Shift+R)"),
            ),
            forward: button("mail-forward-symbolic", gettext("Forward (Ctrl+Shift+F)")),
            edit: gtk::Button::builder()
                .label(gettext("Edit Draft"))
                .css_classes(["suggested-action"])
                .visible(false)
                .build(),
            more: {
                let more = gtk::MenuButton::builder()
                    .icon_name("view-more-symbolic")
                    .tooltip_text(gettext("More Actions"))
                    .visible(false)
                    .build();
                name(&more, &gettext("More Actions"));
                super::name_menu_items_of(&more);
                more
            },
        };
        // The window binds this to the assistant panel's own open state
        // (R12); a conversation of its own has none, so it starts hidden
        // and stays that way (set_detached).
        let assistant_toggle = gtk::ToggleButton::builder()
            .icon_name("penguin-mail-sparkle-symbolic")
            .tooltip_text(gettext("Assistant (Ctrl+J)"))
            .css_classes(["flat", "assistant-toggle"])
            .visible(false)
            .build();
        name_with_shortcut(&assistant_toggle, &gettext("Assistant (Ctrl+J)"));
        let more = gio::Menu::new();
        // Only the Outbox turns these three on, and GTK leaves an item whose
        // action is off out of the menu rather than greying it.
        let waiting = gio::Menu::new();
        for (text, action) in [
            (gettext("Edit…"), "win.outbox-edit"),
            (gettext("Send Now"), "win.outbox-send"),
            (gettext("Delete"), "win.outbox-delete"),
        ] {
            let item = gio::MenuItem::new(Some(&text), Some(action));
            item.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
            waiting.append_item(&item);
        }
        more.append_section(None, &waiting);
        let replies = gio::Menu::new();
        replies.append(Some(&gettext("Reply")), Some("win.reply"));
        replies.append(Some(&gettext("Reply All")), Some("win.reply-all"));
        replies.append(Some(&gettext("Forward")), Some("win.forward"));
        more.append_section(None, &replies);
        // set_folder words the last two for the mailbox on screen.
        let filing = gio::Menu::new();
        filing.append(Some(&gettext("Archive")), Some("win.archive"));
        filing.append(Some(&gettext("Move to Trash")), Some("win.trash"));
        filing.append(Some(&gettext("Junk")), Some("win.junk"));
        more.append_section(None, &filing);
        let marks = gio::Menu::new();
        marks.append(Some(&gettext("Flag or Unflag")), Some("win.toggle-star"));
        marks.append(
            Some(&gettext("Mark Read or Unread")),
            Some("win.toggle-read"),
        );
        marks.append(Some(&gettext("Mute")), Some("win.mute"));
        // set_filing words this one for how the accounts file mail.
        marks.append(Some(&Filing::Labels.menu_item()), Some("win.label"));
        // Only an account that keeps tags has this; the item is hidden
        // while the window disables the action.
        let tags_item = gio::MenuItem::new(Some(&gettext("Tags…")), Some("win.tag"));
        tags_item.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
        marks.append_item(&tags_item);
        marks.append(Some(&gettext("Add Task…")), Some("win.add-task"));
        let remind_menu = gio::Menu::new();
        marks.append_submenu(Some(&gettext("Remind Me")), &remind_menu);
        more.append_section(None, &marks);
        let views = gio::Menu::new();
        views.append(
            Some(&gettext("Open in New Window")),
            Some("win.open-window"),
        );
        views.append(Some(&gettext("Print…")), Some("win.print"));
        views.append(Some(&gettext("View Source")), Some("win.view-source"));
        views.append(Some(&gettext("Export…")), Some("win.export"));
        views.append(
            Some(&gettext("Create Rule from This Message…")),
            Some("win.create-rule"),
        );
        more.append_section(None, &views);
        // The person's own message actions, shared by every view and
        // listed from the settings.
        more.append_section(None, &crate::ui::message_actions::section());
        more.append(
            Some(&gettext("Customize Toolbar…")),
            Some("win.customize-toolbar"),
        );
        let sender = gio::Menu::new();
        sender.append(Some(&gettext("Add Sender to VIPs")), Some("win.toggle-vip"));
        sender.append(Some(&gettext("Unsubscribe…")), Some("win.unsubscribe"));
        sender.append(
            Some(&gettext("Always Load Images…")),
            Some("win.always-load-images"),
        );
        // Both sender items leave a rule on the server, so an account
        // without rules turns them off, and the menu leaves them out.
        let block = gio::MenuItem::new(Some(&gettext("Block Sender…")), Some("win.block-sender"));
        block.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
        sender.append_item(&block);
        let categories = gio::Menu::new();
        fill_categorize(
            &categories,
            &mailrs_client::offered::categorize_choices(mailrs_sync::Offers::EVERYTHING),
        );
        sender.append_submenu(Some(&gettext("Categorize Sender")), &categories);
        more.append_section(None, &sender);
        buttons.more.set_menu_model(Some(&more));
        let sender_menu = sender.clone();
        let categorize_menu = categories.clone();
        let mark_menu = marks.clone();
        let filing_menu = filing.clone();
        let thread_menu = more.clone();
        let remind = remind_menu.clone();
        let header = adw::HeaderBar::builder()
            .title_widget(&gtk::Label::new(None))
            .css_classes(["conversation-header"])
            .build();
        let label_button = adw::SplitButton::builder()
            .icon_name(Filing::Labels.icon())
            .tooltip_text(Filing::Labels.tooltip())
            .dropdown_tooltip(Filing::Labels.arrow())
            .build();
        name_with_shortcut(&label_button, &Filing::Labels.tooltip());
        name_arrow(&label_button, &Filing::Labels.arrow(), "");
        // The labels have no one-press action of their own, so the icon
        // opens the same list as the arrow, as the whole button did
        // before it took the flag's shape.
        label_button.connect_clicked(|button| {
            if may_present(button) {
                button.popup();
            }
        });
        // The window fills the popover each time it opens, so it lists the
        // tags and ticks of the mail the button reaches then.
        let tag_button = gtk::MenuButton::builder()
            .icon_name("penguin-mail-tag-symbolic")
            .tooltip_text(gettext("Tags"))
            .build();
        name(&tag_button, &gettext("Tags"));
        header.pack_end(&buttons.more);
        header.pack_end(&assistant_toggle);
        let menu_popover = gtk::PopoverMenu::from_model(None::<&gio::Menu>);
        super::name_menu_items(&menu_popover);
        menu_popover.set_has_arrow(false);
        menu_popover.set_halign(gtk::Align::Start);
        menu_popover.set_parent(&webview.widget());
        let find = FindBar::new(&webview);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_css_class("conversation-toolbar");
        toolbar.add_top_bar(&header);
        toolbar.add_top_bar(&find.widget);
        toolbar.set_content(Some(&stack));
        let page = adw::NavigationPage::builder()
            .title(gettext("Conversation"))
            .tag("thread")
            .child(&toolbar)
            .build();

        let wire = |widget: &gtk::Button, make: fn() -> Action| {
            let on_action = Rc::clone(&on_action);
            widget.connect_clicked(move |_| on_action(make()));
        };
        wire(&buttons.archive, || Action::Archive);
        wire(&buttons.junk, || Action::Junk);
        wire(&buttons.trash, || Action::Trash);
        wire(&buttons.read, || Action::ToggleRead);
        buttons.print.set_action_name(Some("win.print"));
        buttons.source.set_action_name(Some("win.view-source"));
        buttons.add_task.set_action_name(Some("win.add-task"));
        {
            let on_action = Rc::clone(&on_action);
            buttons
                .star
                .connect_clicked(move |_| on_action(Action::ToggleStar));
        }
        wire(&buttons.reply, || Action::Reply(ReplyKind::Reply));
        wire(&buttons.reply_all, || Action::Reply(ReplyKind::ReplyAll));
        wire(&buttons.forward, || Action::Reply(ReplyKind::Forward));
        wire(&buttons.edit, || Action::EditDraft);
        {
            let on_action = Rc::clone(&on_action);
            banner.connect_button_clicked(move |_| on_action(Action::LoadImages));
        }
        {
            let on_action = Rc::clone(&on_action);
            unsubscribe.connect_clicked(move |_| on_action(Action::Unsubscribe));
        }
        {
            let on_action = Rc::clone(&on_action);
            let band = list_banner.clone();
            hide_list.connect_clicked(move |_| {
                // A message with no sender has nothing to remember it for,
                // so the band only goes for now.
                band.set_reveal_child(false);
                on_action(Action::HideListNotice);
            });
        }

        let view = Rc::new_cyclic(|this| ConversationView {
            page,
            label_button,
            tag_button,
            assistant_toggle,
            header: header.clone(),
            many,
            season,
            seasoned: Cell::new(false),
            many_read,
            many_star,
            many_mute,
            many_junk,
            many_trash,
            stack,
            webview,
            banner,
            card,
            card_host,
            task_strips,
            task_band,
            seal,
            translate,
            queued,
            find,
            find_closed: RefCell::new(Vec::new()),
            list_banner,
            hidden_lists: RefCell::new(BTreeSet::new()),
            sender_menu,
            categorize_menu,
            mark_menu,
            filing_menu,
            thread_menu,
            remind,
            buttons,
            capsules: RefCell::new(Vec::new()),
            toolbar_layout: RefCell::new(None),
            menu: menu_popover,
            menu_at: Cell::new((0, 0)),
            menu_popover: RefCell::new(None),
            filter: RefCell::new(None),
            open: RefCell::new(None),
            loading: Cell::new(0),
            loading_for: RefCell::new(None),
            crash_redraw: Cell::new(None),
            scroll_to: RefCell::new(None),
            scrolled: RefCell::new(None),
            loads: Cell::new(0),
            ready: Cell::new(0),
            waiting: RefCell::new(Vec::new()),
            held: RefCell::new(Vec::new()),
            compact: Cell::new(false),
            full_bar: Cell::new(0),
            detached: Cell::new(false),
            loose: Cell::new(false),
            tags: Cell::new(false),
            summarize: Cell::new(false),
            this: this.clone(),
        });

        view.apply_toolbar(Holds::Nothing);
        *owner.borrow_mut() = Rc::downgrade(&view);
        // A popover parented on a widget has to let go of it before the
        // widget goes, or GTK finalizes a widget that still has a parent.
        let weak = Rc::downgrade(&view);
        view.webview.widget().connect_destroy(move |_| {
            let Some(view) = weak.upgrade() else { return };
            view.menu.unparent();
            if let Some(popover) = view.menu_popover.take() {
                popover.unparent();
            }
        });
        let weak = Rc::downgrade(&view);
        let actions = Rc::clone(&on_action);
        view.webview.on_navigate(move |uri| {
            if let Some(view) = weak.upgrade() {
                view.follow(uri, &actions);
            }
        });
        let weak = Rc::downgrade(&view);
        view.set_toolbar(None);
        view.webview.on_message("mailrsReady", move |value| {
            if let (Some(view), Ok(load)) = (weak.upgrade(), value.parse()) {
                view.page_ready(load);
            }
        });
        let weak = Rc::downgrade(&view);
        view.webview.on_loaded(move || {
            let Some(view) = weak.upgrade() else { return };
            // The pictures above the message have come in by now and may
            // have pushed it down. A reader who scrolled meanwhile stays.
            if let Some(id) = view.scrolled.take() {
                view.webview.run(
                    &format!(
                        "(function(){{var m=document.getElementById({id});\
                         if(m&&window.mailrsAt===window.scrollY){{m.scrollIntoView({{block:'start'}});\
                         window.mailrsAt=window.scrollY;}}}})()"
                    ),
                );
            }
        });
        let weak = Rc::downgrade(&view);
        view.webview.on_crashed(move || {
            // Whatever the page held went with the process, so the next
            // change draws the whole page rather than patching nothing.
            if let Some(view) = weak.upgrade() {
                let parsed = view.ready.get() == view.loads.get();
                view.change(OpenThread::page_lost);
                // WebKit ends the process of an unseen window or pane to
                // give its memory back, and the person finds the open
                // conversation as it was. A page that went before it was
                // parsed is not drawn again, or it would end the process
                // in a loop.
                // A page that crashes again soon after its redraw is drawing
                // the crash itself, a broken image for one, and stays blank.
                let now = std::time::Instant::now();
                if parsed && may_redraw_after_crash(view.crash_redraw.get(), now) {
                    view.crash_redraw.set(Some(now));
                    view.render(false);
                }
            }
        });
        let weak = Rc::downgrade(&view);
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(view) = weak.upgrade() {
                view.render(false);
            }
        });
        let weak = Rc::downgrade(&view);
        view.find.on_running(move |running| {
            let Some(view) = weak.upgrade() else { return };
            match running {
                true => *view.find_closed.borrow_mut() = view.open_every_message(),
                false => {
                    let closed = view.find_closed.take();
                    view.close_messages(&closed);
                }
            }
        });
        // Escape takes the bar down wherever the focus is in the
        // conversation, and before the window makes Escape its own. The
        // menu keys are caught here too, before WebKit's text field inside
        // the view can answer them with a menu of its own.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&view);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(view) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let menu_key = key == gdk::Key::Menu
                || (key == gdk::Key::F10 && state.contains(gdk::ModifierType::SHIFT_MASK));
            if menu_key && view.webview.has_focus() {
                view.webview.run(MENU_KEY_SCRIPT);
                return glib::Propagation::Stop;
            }
            if key != gdk::Key::Escape || !view.find.is_open() {
                return glib::Propagation::Proceed;
            }
            view.find.close();
            glib::Propagation::Stop
        });
        view.page.add_controller(keys);
        view
    }

    /// The senders whose mailing list band stays hidden.
    pub fn set_hidden_lists(&self, hidden: BTreeSet<String>) {
        *self.hidden_lists.borrow_mut() = hidden;
        self.render_buttons();
    }

    /// Words the VIP menu item for whether the sender is one already.
    pub fn set_sender_vip(&self, vip: bool) {
        self.sender_menu.remove(0);
        self.sender_menu.insert(
            0,
            Some(&if vip {
                gettext("Remove Sender from VIPs")
            } else {
                gettext("Add Sender to VIPs")
            }),
            Some("win.toggle-vip"),
        );
    }

    /// Keeps Categorize Sender in the menu only while `offered`. GTK shows
    /// a submenu whose items are all off, where it leaves out a single
    /// item that is off, so the submenu comes and goes from the end of
    /// the sender section.
    pub fn offer_categorize_sender(&self, offered: bool) {
        let last = self.sender_menu.n_items() - 1;
        let shown = self
            .sender_menu
            .item_link(last, gio::MENU_LINK_SUBMENU)
            .is_some();
        if shown && !offered {
            self.sender_menu.remove(last);
        } else if offered && !shown {
            self.sender_menu
                .append_submenu(Some(&gettext("Categorize Sender")), &self.categorize_menu);
        }
    }

    /// Words the Mute menu item for whether the thread is muted already.
    /// It sits third in the section, after the two mark items.
    pub fn set_muted(&self, muted: bool) {
        self.mark_menu.remove(2);
        self.mark_menu.insert(
            2,
            Some(&if muted {
                gettext("Unmute")
            } else {
                gettext("Mute")
            }),
            Some("win.mute"),
        );
    }

    /// The arrow half of the Labels button, which asks the window for a
    /// fresh list of labels each time it opens. libadwaita builds a split
    /// button from a plain button and a menu button.
    pub fn label_arrow(&self) -> Option<gtk::MenuButton> {
        arrow_of(&self.label_button)
    }

    /// The narrowest the pane can go with all its buttons, and then the
    /// width of the window's buttons (`ui::header_least`). The bar sets it
    /// while a message is open, which reflows to any width, and the page's
    /// own words do while none is.
    pub fn least_width(&self) -> (i32, i32) {
        let (bar, buttons) = crate::ui::header_least(&self.header);
        // Compact, the bar still answers for all its buttons: the window
        // would otherwise make room for the short bar and bring them back.
        let bar = if self.compact.get() {
            self.full_bar.get()
        } else {
            bar
        };
        let page = self.page.measure(gtk::Orientation::Horizontal, -1).0;
        (bar.max(page - buttons), buttons)
    }

    /// Words the Labels button and its menu item for how the accounts in
    /// reach file mail. The item sits fourth in the section, after Mute.
    pub fn set_filing(&self, filing: Filing) {
        let tip = filing.tooltip();
        self.label_button.set_tooltip_text(Some(&tip));
        self.label_button.set_dropdown_tooltip(&filing.arrow());
        self.label_button.set_icon_name(filing.icon());
        name_with_shortcut(&self.label_button, &tip);
        name_arrow(&self.label_button, &filing.arrow(), "");
        self.mark_menu.remove(3);
        self.mark_menu
            .insert(3, Some(&filing.menu_item()), Some("win.label"));
    }

    /// Opens `model` as the menu for one message, at the point the reader
    /// asked from. The page measures in CSS pixels and the widget in its
    /// own, so the zoom level stands between the two.
    pub fn popup_message_menu(&self, model: &gio::Menu, x: f64, y: f64) {
        super::link_preview::clear(&self.webview);
        let zoom = self.webview.zoom();
        let at = ((x * zoom) as i32, (y * zoom) as i32);
        self.menu_at.set(at);
        self.menu.set_menu_model(Some(model));
        self.menu
            .set_halign(opens_towards(at.0, self.webview.widget().width()));
        let rect = gdk::Rectangle::new(at.0, at.1, 1, 1);
        let _ = safe_popup_at(&self.menu, &rect);
    }

    /// Puts `popover` where the message menu was, for an item that leads
    /// to a popover of its own, such as the label list.
    pub fn popup_where_menu_was(&self, popover: &gtk::Popover) {
        if let Some(before) = self.menu_popover.replace(Some(popover.clone())) {
            before.unparent();
        }
        let (x, y) = self.menu_at.get();
        popover.set_has_arrow(false);
        popover.set_halign(opens_towards(x, self.webview.widget().width()));
        popover.set_parent(&self.webview.widget());
        let rect = gdk::Rectangle::new(x, y, 1, 1);
        let _ = safe_popup_at(popover, &rect);
    }

    /// The screenshot hook's way in: asks for the menu of the message at
    /// `position`, counting from one, by pressing its menu button. It
    /// goes through the page rather than around it, so a screenshot shows
    /// what a reader's own click shows.
    pub fn ask_message_menu(&self, position: usize) {
        self.webview.run(&format!(
            "(function(){{var b=document.querySelectorAll('.message .menu')[{}];\
                 if(b)b.click();}})()",
            position.saturating_sub(1)
        ));
    }

    /// Opens the print dialog for the conversation on screen.
    pub fn print(&self) {
        if self.open.borrow().is_none() {
            return;
        }
        let window = self.page.root().and_downcast::<gtk::Window>();
        self.webview.print(window.as_ref());
    }

    /// For a conversation in its own window: labels stay in the main window.
    pub fn set_detached(&self) {
        self.label_button.set_visible(false);
        self.tag_button.set_visible(false);
        self.assistant_toggle.set_visible(false);
        self.detached.set(true);
    }

    /// A loose message's window: detached, with the mailbox buttons and
    /// menu items gone rather than greyed, since the message is in no
    /// mailbox for them to act on.
    pub fn set_loose(&self) {
        self.set_detached();
        self.loose.set(true);
        self.buttons.more.set_menu_model(Some(&loose_menu()));
    }

    /// Names the window's header: the subject over where the message
    /// came from.
    pub fn set_origin_title(&self, title: &str, subtitle: &str) {
        self.header
            .set_title_widget(Some(&adw::WindowTitle::new(title, subtitle)));
    }

    /// Whether this conversation is in a window of its own, which has no
    /// thread list and so no row selection to act on.
    pub fn detached(&self) -> bool {
        self.detached.get()
    }

    /// Offers Summarize above the thread, or takes it away. The head of
    /// the page changes, so the page loads again.
    pub fn offer_summary(&self, offered: bool) {
        if self.summarize.replace(offered) != offered {
            self.render(false);
        }
    }

    /// The window this conversation is in, which a dialog raised from it
    /// sits over.
    pub fn window(&self) -> Option<gtk::Window> {
        self.page.root().and_downcast::<gtk::Window>()
    }

    /// Closes the window a detached conversation lives in. The main
    /// window's conversation stays where it is.
    pub fn close_detached(&self) {
        if self.detached.get()
            && let Some(window) = self.window()
        {
            window.close();
        }
    }

    /// Installs the compiled filter that blocks remote content.
    pub fn set_filter(&self, filter: web::Filter) {
        self.webview.set_filter(Some(&filter));
        *self.filter.borrow_mut() = Some(filter);
    }

    /// Adjusts the trash and junk buttons to the folder on screen: in the
    /// Trash, trash erases the mail; in Junk, junk marks it as not junk.
    /// A Trash whose server cannot erase mail, as `erases` says, has no
    /// trash button or item, since there is nowhere further to move it.
    pub fn set_folder(&self, folder: Option<Folder>, erases: bool) {
        let shown = erases || folder != Some(Folder::Trash);
        self.buttons.trash.set_visible(shown);
        self.many_trash.set_visible(shown);
        let (trash_icon, trash_tip) = match folder {
            Some(Folder::Trash) => ("edit-delete-symbolic", gettext("Delete Forever (Delete)")),
            _ => ("user-trash-symbolic", gettext("Move to Trash (Delete)")),
        };
        self.buttons.trash.set_icon_name(trash_icon);
        self.buttons.trash.set_tooltip_text(Some(&trash_tip));
        name_with_shortcut(&self.buttons.trash, &trash_tip);
        let (junk_icon, junk_tip) = match folder {
            Some(Folder::Junk) => (
                "mail-mark-notjunk-symbolic",
                gettext("Not Junk (Ctrl+Shift+J)"),
            ),
            _ => ("mail-mark-junk-symbolic", gettext("Junk (Ctrl+Shift+J)")),
        };
        self.buttons.junk.set_icon_name(junk_icon);
        self.buttons.junk.set_tooltip_text(Some(&junk_tip));
        name_with_shortcut(&self.buttons.junk, &junk_tip);
        let trash = match folder {
            Some(Folder::Trash) => gettext("Delete Forever"),
            _ => gettext("Move to Trash"),
        };
        self.many_trash.set_label(&trash);
        let junk = match folder {
            Some(Folder::Junk) => gettext("Not Junk"),
            _ => gettext("Junk"),
        };
        self.many_junk.set_label(&junk);
        // The section is built again rather than edited in place, because
        // the trash item comes and goes and would move the junk item.
        self.filing_menu.remove_all();
        self.filing_menu
            .append(Some(&gettext("Archive")), Some("win.archive"));
        if shown {
            self.filing_menu.append(Some(&trash), Some("win.trash"));
        }
        self.filing_menu.append(Some(&junk), Some("win.junk"));
    }

    /// Says what the trash button and its menu item do in a mailbox where
    /// they do not move mail to the Trash. `tip` is the button's tooltip,
    /// with its key.
    pub fn set_trash_words(&self, word: &str, tip: &str) {
        self.many_trash.set_label(word);
        self.buttons.trash.set_tooltip_text(Some(tip));
        name_with_shortcut(&self.buttons.trash, tip);
        self.set_filing_word(1, word, "win.trash");
    }

    /// Words the item at `index` of the Archive, Trash and Junk section.
    fn set_filing_word(&self, index: i32, word: &str, action: &str) {
        self.filing_menu.remove(index);
        self.filing_menu.insert(index, Some(word), Some(action));
    }

    /// Everything that can be done to the conversations on screen, for a
    /// menu somewhere other than the header to show.
    pub fn thread_menu(&self) -> gio::MenuModel {
        self.thread_menu.clone().upcast()
    }

    pub fn showing_many(&self) -> bool {
        self.stack.visible_child_name().as_deref() == Some("many")
    }

    /// The page for a multiple selection. `any_unread`, `all_starred`, and
    /// `all_muted` decide what the read, star, and mute buttons do.
    pub fn show_many(
        &self,
        count: usize,
        threaded: bool,
        any_unread: bool,
        all_starred: bool,
        all_muted: bool,
    ) {
        self.many_read.set_label(&if any_unread {
            gettext("Mark as Read")
        } else {
            gettext("Mark as Unread")
        });
        self.many_star.set_label(&if all_starred {
            gettext("Unflag")
        } else {
            gettext("Flag")
        });
        self.many_mute.set_label(&if all_muted {
            gettext("Unmute")
        } else {
            gettext("Mute")
        });
        self.find.close();
        *self.open.borrow_mut() = None;
        self.refuse_held();
        let values = [("count", count.to_string())];
        let values: Vec<(&str, &str)> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.many.set_title(&match threaded {
            true => fill_plural(
                "{count} Conversation Selected",
                "{count} Conversations Selected",
                count,
                &values,
            ),
            false => fill_plural(
                "{count} Message Selected",
                "{count} Messages Selected",
                count,
                &values,
            ),
        });
        self.stack.set_visible_child_name("many");
        self.banner.set_revealed(false);
        self.list_banner.set_reveal_child(false);
        self.show_invitation(None);
        self.seal.hide();
        self.translate.hide();
        self.queued.hide();
        self.apply_toolbar(Holds::Many);
    }

    /// Stops the WebKit process that draws mail. It holds about 80 MB, and
    /// a closed window has no use for it. WebKit starts a new one when this
    /// view loads its next message.
    pub fn stop_rendering(&self) {
        self.clear();
        self.webview.stop();
    }

    /// Puts the find bar over the message and the cursor in it. Nothing
    /// happens when no message is on screen.
    pub fn open_find(&self) {
        if self.stack.visible_child_name().as_deref() == Some("thread") {
            self.find.open();
        }
    }

    /// Whether the focus is in this conversation: the message itself, or
    /// the find bar over it. Ctrl+F asks, so that the mailbox search
    /// keeps the key everywhere else.
    pub fn has_focus(&self) -> bool {
        let Some(window) = self.page.root().and_downcast::<gtk::Window>() else {
            return false;
        };
        GtkWindowExt::focus(&window)
            .is_some_and(|focus| focus.is_ancestor(self.page.upcast_ref::<gtk::Widget>()))
    }

    /// Clears the view and drops the thread on its way into it. Use this
    /// when the reader leaves the mail on screen for other mail, such as
    /// another mailbox or category: a thread clicked just before would
    /// otherwise land there once its store read answers.
    pub fn leave(&self) {
        self.stop_loading();
        self.clear();
    }

    /// The page for a pane with nothing open: the scene in season, the
    /// plain status page otherwise.
    fn empty_page(&self) -> &'static str {
        if self.seasoned.get() {
            "season"
        } else {
            "empty"
        }
    }

    /// Dresses the empty pane for `holiday`, or strips it.
    pub fn set_season(&self, holiday: Option<mailrs_client::seasonal::Holiday>, motion: bool) {
        self.seasoned.set(holiday.is_some());
        self.season.set(holiday, motion);
        let showing = self.stack.visible_child_name();
        if matches!(showing.as_deref(), Some("empty" | "season")) {
            self.stack.set_visible_child_name(self.empty_page());
        }
    }

    pub fn clear(&self) {
        super::link_preview::clear(&self.webview);
        self.find.close();
        *self.loading_for.borrow_mut() = None;
        *self.open.borrow_mut() = None;
        self.refuse_held();
        self.stack.set_visible_child_name(self.empty_page());
        self.apply_toolbar(Holds::Nothing);
        self.banner.set_revealed(false);
        self.list_banner.set_reveal_child(false);
        self.show_invitation(None);
        self.seal.hide();
        self.translate.hide();
        self.queued.hide();
    }

    /// Puts an invitation on the card, inside the message that carries it,
    /// or takes the card away when the thread carries none. The page keeps
    /// the card's place in that message, so it is patched too.
    pub fn show_invitation(&self, showing: Option<Showing>) {
        let at = showing.as_ref().map(|showing| showing.message_id.clone());
        match showing {
            Some(showing) => self.card.show(showing),
            None => self.card.hide(),
        }
        if self.change(|open| open.take_invitation_place(at)).is_some() {
            self.render(false);
        }
    }

    /// What else the user has on while the event on the card runs. The
    /// card keeps it only while it still shows the invitation `uid` names.
    pub fn clashes(&self, uid: &str, busy: &[String]) {
        self.card.set_busy(uid, busy);
    }

    /// The calendars a file's events can go on, for the card's picker.
    pub fn add_targets_known(&self, uid: &str, targets: Vec<mailrs_client::invitation::AddTo>) {
        self.card.set_targets(uid, targets);
    }

    /// Says the events of the file on the card went on `calendar`.
    pub fn events_added(&self, uid: &str, calendar: &str, spots: &[mailrs_sync::Spot]) {
        self.card.set_added(uid, calendar, spots);
    }

    /// How the series behind the invitation `uid` runs, in words.
    pub fn series_known(&self, uid: &str, line: String) {
        self.card.set_series(uid, line);
    }

    /// Where the event on the card sits on the calendar, which puts Show
    /// in Calendar on the card. The card keeps it only while it still
    /// shows the invitation `uid` names.
    pub fn found_on_calendar(&self, uid: &str, spot: mailrs_sync::Spot) {
        self.card.set_on_calendar(uid, spot);
    }

    /// The hours around the event on the card, from the calendar's copy.
    /// The card keeps them only while it still shows the invitation `uid`
    /// names.
    pub fn strip_arrived(&self, uid: &str, strip: &mailrs_client::invitation::strip::Strip) {
        self.card.set_strip(uid, strip);
    }

    /// Offers Grant Access for the calendar on the card.
    pub fn offer_calendar_access(&self) {
        self.card.offer_calendar_access();
    }

    /// The answer the card shows for the invitation `uid`: the one that
    /// went, or the one from before an answer that did not.
    pub fn invitation_answered(
        &self,
        uid: &str,
        answer: Option<mailrs_domain::invitation::Answer>,
    ) {
        self.card.set_answer(uid, answer);
    }

    /// Where the last answer or proposal for the invitation `uid` went.
    pub fn invitation_went(&self, uid: &str, went: Option<String>) {
        self.card.set_went(uid, went);
    }

    /// Whether an answer on the card covers one occurrence or the series.
    pub fn invitation_scope(&self) -> mailrs_domain::invitation::Scope {
        self.card.scope()
    }

    /// Reads what the card shows. `None` means no invitation is on screen.
    pub fn with_invitation<R>(&self, f: impl FnOnce(&Showing) -> R) -> Option<R> {
        self.card.with_showing(f)
    }

    /// Whether `row` is what the view shows now.
    pub fn is_showing_row(&self, row: &mailrs_domain::ThreadSummary) -> bool {
        self.is_showing(&Target::from_row(row))
    }

    pub fn set_zoom(&self, zoom: f64) {
        self.webview.set_zoom(zoom);
    }

    /// Starts loading a thread into this view and returns its ticket. Two
    /// quick clicks can have their store reads answer out of order; only
    /// the thread holding the latest ticket may be shown.
    pub fn start_loading(&self) -> u64 {
        let ticket = self.loading.get() + 1;
        self.loading.set(ticket);
        ticket
    }

    /// Notes the thread now on its way into this view.
    pub fn loading_thread(&self, target: Target) {
        *self.loading_for.borrow_mut() = Some(target);
    }

    /// The thread on its way into this view, if one is.
    pub fn loading_target(&self) -> Option<Target> {
        self.loading_for.borrow().clone()
    }

    /// Whether `ticket` is still the latest thread asked for.
    pub fn still_loading(&self, ticket: u64) -> bool {
        self.loading.get() == ticket
    }

    /// Drops the thread on its way into this view, so a store read that
    /// answers after the reader left its mailbox shows nothing.
    pub fn stop_loading(&self) {
        self.loading.set(self.loading.get() + 1);
    }

    /// Drops a thread on its way in, unless it is the one on screen being
    /// read again.
    pub fn stop_loading_another(&self) {
        if self.loading_target().is_some_and(|t| !self.is_showing(&t)) {
            self.stop_loading();
            *self.loading_for.borrow_mut() = None;
        }
    }

    /// Whether `target` is what the view shows now: the same account and
    /// thread, and the same one message when it shows one.
    pub fn is_showing(&self, target: &Target) -> bool {
        self.open
            .borrow()
            .as_ref()
            .is_some_and(|o| o.target() == *target)
    }

    /// Reads the open thread. `None` means no conversation is on screen.
    pub fn read<R>(&self, f: impl FnOnce(&OpenThread) -> R) -> Option<R> {
        self.open.borrow().as_ref().map(f)
    }

    /// Reads the open thread for something it may not hold, such as one
    /// message's body. `None` covers both: no conversation on screen, and
    /// nothing there to read.
    pub fn find<R>(&self, f: impl FnOnce(&OpenThread) -> Option<R>) -> Option<R> {
        self.open.borrow().as_ref().and_then(f)
    }

    /// The one way the thread changes. Each named change below goes
    /// through here and then redraws whatever its own change touched, so
    /// no caller has to know which of the fields the page is drawn from.
    fn change<R>(&self, f: impl FnOnce(&mut OpenThread) -> R) -> Option<R> {
        self.open.borrow_mut().as_mut().map(f)
    }

    /// The thread's messages as the store now has them. One that arrived
    /// unread opens, since the reader has not seen it. Gives back the ids
    /// whose bodies are still missing. With some missing nothing is
    /// redrawn: those bodies are what the caller fetches next, and they
    /// bring a redraw with them. With none missing the page takes whatever
    /// changed, which is often nothing at all.
    pub fn messages_arrived(&self, fresh: &[MessageMeta]) -> Vec<String> {
        let Some(missing) = self.change(|open| open.take_messages(fresh)) else {
            return Vec::new();
        };
        if missing.is_empty() {
            self.render(false);
        }
        missing
    }

    /// Replaces the messages after the store changed under the thread, and
    /// answers whether the ids differ from what was on screen. Same ids
    /// means no fetch follows, so the page takes what the store brought
    /// here: a read mark set while the thread was open goes off the message
    /// as it does off the row. New ids are the caller's fetch to make, and
    /// the bodies that come with them bring their own redraw.
    pub fn replace_messages(&self, fresh: Vec<MessageMeta>) -> bool {
        let changed = self.change(|open| open.replace_messages(fresh));
        if changed == Some(false) {
            self.render(false);
        }
        changed.unwrap_or(false)
    }

    /// Bodies as they come back from Gmail with their HTML cleaned, and the
    /// redraw that puts them on screen. The pictures they name come later.
    pub fn bodies_arrived(&self, fetched: Fetched) {
        self.change(|open| open.take_bodies(fetched.bodies, fetched.cleaned));
        self.render(false);
    }

    /// Cleaned copies of the bodies the page said were loading, and the
    /// redraw that puts them in place.
    pub fn cleaned(&self, cleaned: HashMap<String, mailrs_client::open_thread::Cleaned>) {
        self.change(|open| open.take_cleaned(cleaned));
        self.render(false);
    }

    /// The pictures the bodies name, which the page has been waiting for.
    /// They change no article: the requests waiting for them are answered,
    /// and WebKit draws each where it belongs.
    pub fn images_arrived(&self, found: InlinePictures) {
        self.change(|open| open.take_images(found));
        self.release_held();
    }

    /// The pictures for the attachment rows, and the redraw that shows
    /// them.
    pub fn thumbnails_arrived(&self, found: HashMap<String, String>) {
        self.change(|open| open.thumbnails.extend(found));
        self.render(false);
    }

    /// The senders' photos, and the redraw that puts them in the message
    /// headers.
    pub fn set_photos(&self, photos: mailrs_client::render::Photos) {
        self.change(|open| open.photos = photos);
        self.render(false);
    }

    /// What the outbox now says about the queued message on screen. Only
    /// the card changes; the message is the one the writer queued.
    pub fn unsent_changed(&self, unsent: Unsent) {
        self.change(|open| open.take_unsent(unsent));
        self.render_buttons();
    }

    /// The colour this thread is flagged in. The page says nothing about
    /// it, so only the header buttons are drawn again.
    pub fn set_flag_color(&self, color: Option<FlagColor>) {
        self.change(|open| open.flag_color = color);
        self.render_buttons();
    }

    /// Lets this thread load remote images, and draws it again without the
    /// filter that was blocking them.
    pub fn allow_images(&self) {
        self.change(|open| open.images_allowed = true);
        self.render(false);
    }

    /// Notes that the list has been unsubscribed from, which takes its
    /// banner down. The message itself does not change.
    pub fn mark_unsubscribed(&self) {
        self.change(|open| open.unsubscribed = true);
        self.render_buttons();
    }

    /// The thread's protected messages, claimed for one engine run. See
    /// [`OpenThread::take_protected`] for the once-per-message rule.
    pub fn take_protected(&self, installed: Installed) -> Vec<Claimed> {
        self.change(|open| open.take_protected(installed))
            .unwrap_or_default()
    }

    /// What the engine made of that message: the mark for the card, and,
    /// when it opened one, the body and the files that were inside. Those
    /// go no further than this window, since Gmail holds the ciphertext
    /// and nothing else. The message on screen may now be the opened one,
    /// so the thread is drawn again. Returns whether the engine opened a
    /// body, since whatever was read from the ciphertext, such as an
    /// invitation or the language, has to be read again from it.
    pub fn engine_answered(&self, message_id: String, read: protection::Read) -> bool {
        let opened = self
            .change(|open| open.take_engine_answer(message_id, read))
            .unwrap_or(false);
        // The opened body's pictures come under new addresses, and a request
        // for one of the old ones reaches nothing now.
        self.release_held();
        self.render(false);
        opened
    }

    /// One message's translation, the card that says where it came from,
    /// and the redraw that puts the translated words in the page.
    pub fn translated(&self, message_id: String, translation: Translation) {
        let (from, cut) = (translation.from, translation.cut);
        let kept = self.change(|open| open.take_translation(message_id, translation));
        if kept.is_none() {
            return;
        }
        self.translate.done(from, cut, true);
        self.render(false);
    }

    /// Puts the read receipt card up, marks it at work, or takes it down,
    /// and patches the article it sits in.
    pub fn receipt_card(&self, card: mailrs_client::open_thread::run::ReceiptCard) {
        if self.change(|open| open.take_receipt_card(card)).is_some() {
            self.render(false);
        }
    }

    /// Puts the booking and account cards in the message they belong to.
    pub fn bookings_known(
        &self,
        message_id: String,
        cards: Vec<mailrs_client::render::cards::Card>,
    ) {
        if self
            .change(|open| open.take_cards(message_id, cards))
            .is_some()
        {
            self.render(false);
        }
    }

    /// Redraws booking `id`'s card for its calendar events now filed from
    /// version `synced`, or gone with `None`.
    pub fn card_synced(&self, id: i64, synced: Option<i64>) {
        if self.change(|open| open.card_synced(id, synced)) == Some(true) {
            self.render(false);
        }
    }

    /// Takes booking `id`'s card off the page.
    pub fn hide_card(&self, id: i64) {
        if self.change(|open| open.hide_card(id)) == Some(true) {
            self.render(false);
        }
    }

    /// Takes booking `id`'s card off the page and gives it back, with its
    /// message, so a report can put it back.
    pub fn take_card(&self, id: i64) -> Option<(String, mailrs_client::render::cards::Card)> {
        let taken = self.change(|open| open.take_card(id)).flatten();
        if taken.is_some() {
            self.render(false);
        }
        taken
    }

    /// Puts a reported card back, only while the thread it came from is on
    /// screen: an Undo that arrives after the reader moved on changes nothing.
    pub fn restore_card(
        &self,
        target: &Target,
        message_id: String,
        card: mailrs_client::render::cards::Card,
    ) {
        if !self.is_showing(target) {
            return;
        }
        if self
            .change(|open| open.restore_card(message_id, card))
            .is_some()
        {
            self.render(false);
        }
    }

    /// Whether a receipt answers mail the person sent. One that does is
    /// drawn again as one line.
    pub fn report_checked(&self, message_id: String, sent: bool) {
        if self
            .change(|open| open.report_checked(message_id, sent))
            .is_some()
            && sent
        {
            self.render(false);
        }
    }

    /// Shows the original wherever the cached translation used another language.
    pub fn keep_translations(&self, into: &str) {
        if self.change(|open| open.keep_translations(into)) == Some(true) {
            self.render(false);
        }
    }

    /// Turns the message over: the translation, or what arrived, whichever
    /// is not on screen. Both are kept, so this costs no second request.
    /// `false` when the message has no translation to turn.
    pub fn turn_translation(&self, message_id: &str) -> bool {
        let turned = self
            .change(|open| open.turn_translation(message_id))
            .flatten();
        let Some((from, cut, shown)) = turned else {
            return false;
        };
        self.translate.done(from, cut, shown);
        self.render(false);
        true
    }

    /// Shows a thread. `scroll` jumps to the first expanded message.
    pub fn show(&self, thread: OpenThread, scroll: bool) {
        super::link_preview::clear(&self.webview);
        // Before the thread changes, so the old search stops colouring
        // the new message and the old messages close again.
        self.find.close();
        // The card belongs to the thread that is leaving.
        self.translate.hide();
        *self.loading_for.borrow_mut() = None;
        *self.open.borrow_mut() = Some(thread);
        // What the page before asked for belongs to the thread before.
        self.refuse_held();
        self.stack.set_visible_child_name("thread");
        self.render(scroll);
    }

    /// Brings the page up to date with the open thread, for example after
    /// its bodies arrive: a whole load when the open thread asks for one,
    /// and otherwise the articles that changed, in place.
    ///
    /// The thread is read in one short borrow and the page and the header
    /// are changed after it ends: WebKit and GTK calls can emit signals
    /// whose handlers read or change the thread again.
    pub fn render(&self, scroll: bool) {
        let theme = self.theme();
        let drawn = {
            let mut open = self.open.borrow_mut();
            let Some(open) = open.as_mut() else { return };
            let page = open.page(&theme);
            let first_open = (scroll && open.messages.len() > 2).then(|| {
                open.messages
                    .iter()
                    .find(|m| open.expanded.contains(&m.id))
                    .map(|m| script_id(&m.id))
            });
            Drawn {
                page,
                first_open,
                images_allowed: open.images_allowed,
                remote: open.has_remote_images(),
                card: open.card().cloned(),
                header: Header::of(open),
            }
        };
        let blocks = self.filter.borrow().clone();
        self.webview
            .set_filter(blocks.as_ref().filter(|_| !drawn.images_allowed));
        let background = match crate::ui::theme_page_colors(&self.webview.widget()) {
            Some((_, background, _)) => background,
            // #1e1e21, the view colour style.css sets for dark windows.
            None if theme.dark => gdk::RGBA::new(30.0 / 255.0, 30.0 / 255.0, 33.0 / 255.0, 1.0),
            None => gdk::RGBA::WHITE,
        };
        self.webview.set_background(&background);
        match drawn.page {
            Page::Whole(document) => {
                if let Some(first_open) = drawn.first_open {
                    *self.scroll_to.borrow_mut() = first_open;
                }
                // The new page holds everything a waiting patch would put
                // in it.
                self.waiting.borrow_mut().clear();
                let load = self.loads.get() + 1;
                self.loads.set(load);
                let html = document.html(&format!(
                    " data-load=\"{load}\"{}",
                    self.card_host.root_style()
                ));
                self.webview.load_html(&html);
            }
            Page::Patch(patch) if patch.is_empty() => {}
            Page::Patch(patch) => match self.ready.get() == self.loads.get() {
                true => self.patch(patch),
                false => self.waiting.borrow_mut().extend(patch),
            },
        }
        match &drawn.card {
            Some(mark) => self.seal.show(mark),
            None => self.seal.hide(),
        }
        self.banner
            .set_revealed(!drawn.images_allowed && drawn.remote);
        self.show_header(drawn.header);
    }

    /// What the page is drawn in now: the light or dark style, the accent,
    /// the desktop's font, and whether the head offers Summarize.
    fn theme(&self) -> Theme {
        let style = adw::StyleManager::default();
        let (colors, dark) = match crate::ui::theme_page_colors(&self.webview.widget()) {
            Some((colors, _, dark)) => (Some(colors), dark),
            None => (None, style.is_dark()),
        };
        // A theme from Preferences that sets the accent names it for the page.
        #[allow(deprecated)]
        let named = |name: &str| {
            self.webview
                .widget()
                .style_context()
                .lookup_color(name)
                .map(|c| c.to_str().to_string())
        };
        Theme {
            dark,
            colors,
            accent: named("penguin_accent")
                .unwrap_or_else(|| style.accent_color_rgba().to_str().to_string()),
            accent_text: named("penguin_accent_text").unwrap_or_else(|| {
                style
                    .accent_color()
                    .to_standalone_rgba(dark)
                    .to_str()
                    .to_string()
            }),
            // A conversation in its own window has no assistant beside it.
            summarize: self.summarize.get() && !self.detached.get(),
            font: gtk::Settings::default()
                .and_then(|settings| settings.gtk_font_name())
                .map(|name| crate::ui::css_family(&name))
                .unwrap_or_default(),
        }
    }

    /// The page from load number `load` is parsed. What waited for it goes
    /// in now, then the view scrolls to the message it was asked to and
    /// finds again what the find bar holds. A page an older load parsed is
    /// on its way out, so nothing waits on it.
    fn page_ready(&self, load: u64) {
        if load != self.loads.get() {
            return;
        }
        self.ready.set(load);
        let waiting = self.waiting.take();
        if !waiting.is_empty() {
            self.patch(waiting);
        }
        if let Some(id) = self.scroll_to.take() {
            self.webview.run(
                &format!(
                    "(function(){{var m=document.getElementById({id});\
                     if(m){{m.scrollIntoView({{block:'start'}});window.mailrsAt=window.scrollY;}}}})()"
                ),
            );
            *self.scrolled.borrow_mut() = Some(id);
        }
        self.find.refresh();
    }

    /// Puts each article in place of the one with the same message id, on
    /// the page that is parsed now. A page that cannot take it, or that
    /// lacks one of them, is loaded whole instead.
    fn patch(&self, patch: Vec<Article>) {
        // The script hides too, in case this run is still queued when the
        // articles are already gone.
        super::link_preview::clear(&self.webview);
        let pairs: Vec<(&str, &str)> = patch
            .iter()
            .map(|article| (article.message_id.as_str(), &*article.html))
            .collect();
        let Ok(json) = serde_json::to_string(&pairs) else {
            return;
        };
        let script = [PATCH_SCRIPT[0], &json, PATCH_SCRIPT[1]].concat();
        let load = self.loads.get();
        let this = self.this.clone();
        self.webview.eval(&script, move |done| {
            let Some(view) = this.upgrade() else { return };
            let whole = match done {
                Ok(value) => value == "whole",
                Err(err) => {
                    tracing::warn!(error = %err, "could not patch the conversation");
                    true
                }
            };
            // A later load already holds everything this carried.
            if whole && load == view.loads.get() {
                view.change(OpenThread::page_lost);
                view.render(false);
            }
        });
        // The find bar's highlights in the other articles stay. The count
        // may have changed with the words.
        self.find.recount();
    }

    /// Answers the page's request for an inline picture, or holds it until
    /// the thread's pictures arrive. A request for another account, or for
    /// a message or version no longer on screen, reaches nothing.
    fn serve(&self, request: web::Request) {
        let Some(address) = request.uri().and_then(|uri| Address::parse(&uri)) else {
            return request.refuse();
        };
        match self.served(&address) {
            Served::Waiting => self.held.borrow_mut().push((address, request)),
            served => answer(&request, served),
        }
    }

    fn served(&self, address: &Address) -> Served {
        self.find(|open| {
            (open.account_id == address.account_id)
                .then(|| open.picture(&address.message_id, address.version, &address.cid))
        })
        .unwrap_or(Served::Gone)
    }

    /// Answers the requests that were waiting, now that the thread holds
    /// more, and keeps the ones still waiting.
    fn release_held(&self) {
        let held = self.held.take();
        let mut waiting = Vec::new();
        for (address, request) in held {
            match self.served(&address) {
                Served::Waiting => waiting.push((address, request)),
                served => answer(&request, served),
            }
        }
        self.held.borrow_mut().extend(waiting);
    }

    /// Turns away every request still waiting, when the thread they asked
    /// about leaves the view.
    fn refuse_held(&self) {
        for (_, request) in self.held.take() {
            request.refuse();
        }
    }

    /// Updates the header buttons after label changes, without redrawing.
    pub fn render_buttons(&self) {
        if let Some(header) = self.read(Header::of) {
            self.show_header(header);
        }
    }

    /// Fills Remind Me with times that make sense now.
    fn refresh_remind_menu(&self) {
        self.remind.remove_all();
        let presets = gio::Menu::new();
        for (label, at) in mailrs_client::format::remind_presets(chrono::Local::now()) {
            let item = gio::MenuItem::new(Some(&label), None);
            item.set_action_and_target_value(Some("win.remind-at"), Some(&at.to_variant()));
            presets.append_item(&item);
        }
        self.remind.append_section(None, &presets);
        let custom = gio::Menu::new();
        custom.append(Some(&gettext("Choose a Time…")), Some("win.remind-custom"));
        self.remind.append_section(None, &custom);
    }

    fn show_header(&self, header: Header) {
        // A queued message is not in Gmail yet, so the mail buttons have
        // nothing to act on. The card above it carries what does.
        if let Some(unsent) = &header.queued {
            self.apply_toolbar(Holds::Nothing);
            self.list_banner.set_reveal_child(false);
            self.queued.show(unsent);
            return;
        }
        self.queued.hide();
        self.refresh_remind_menu();
        self.apply_toolbar(if let Some(answerable) = header.loose {
            Holds::Loose { answerable }
        } else if header.draft {
            Holds::Draft
        } else {
            Holds::Message
        });
        let hidden = header
            .unsubscribe
            .as_ref()
            .is_some_and(|sender| self.hidden_lists.borrow().contains(sender));
        self.list_banner
            .set_reveal_child(header.unsubscribe.is_some() && !hidden);
        let starred = header.starred;
        let star = &self.buttons.star;
        star.set_icon_name(if starred {
            "penguin-mail-flag-symbolic"
        } else {
            "penguin-mail-flag-outline-symbolic"
        });
        for color in FlagColor::ALL {
            star.remove_css_class(&format!("flag-{}", color.as_str()));
        }
        if starred {
            star.add_css_class(&format!(
                "flag-{}",
                header.flag_color.unwrap_or(FlagColor::Red).as_str()
            ));
        }
        let said = match starred {
            true => gettext("Unflag (Ctrl+Shift+L)"),
            false => gettext("Flag (Ctrl+Shift+L)"),
        };
        star.set_tooltip_text(Some(&said));
        name_with_shortcut(star, &said);
        self.set_muted(header.muted);
        let unread = header.unread;
        self.buttons.read.set_icon_name(if unread {
            "mail-read-symbolic"
        } else {
            "mail-unread-symbolic"
        });
        let said = match unread {
            true => gettext("Mark as Read (U)"),
            false => gettext("Mark as Unread (U)"),
        };
        self.buttons.read.set_tooltip_text(Some(&said));
        name_with_shortcut(&self.buttons.read, &said);
    }

    /// Shows the Tags button when the mail the header acts on comes from
    /// one account that keeps tags, and hides it otherwise.
    pub fn set_tags_on(&self, on: bool) {
        if self.tags.replace(on) != on {
            self.follow_holds();
        }
    }

    /// Rebuilds Categorize Sender for the slices the account offers:
    /// Gmail's four, or Focused and Other.
    pub fn set_categorize_choices(&self, set: &[Category]) {
        self.categorize_menu.remove_all();
        fill_categorize(&self.categorize_menu, set);
    }

    /// What the New Task popover points at: the Add Task button, or the
    /// whole pane when the toolbar keeps it in More.
    pub fn add_task_anchor(&self) -> gtk::Widget {
        let button = &self.buttons.add_task;
        if button.is_mapped() {
            button.clone().upcast()
        } else {
            self.page.clone().upcast()
        }
    }

    /// The Add Task button says so once the conversation has a task.
    pub fn set_task_added(&self, added: bool) {
        if let Some(content) = self
            .buttons
            .add_task
            .child()
            .and_downcast::<adw::ButtonContent>()
        {
            content.set_label(&if added {
                gettext("Task Added")
            } else {
                gettext("Add Task")
            });
        }
    }

    pub fn set_toolbar(&self, saved: Option<&[toolbar::Slot]>) {
        for (capsule, _) in self.capsules.borrow_mut().drain(..) {
            while let Some(child) = capsule.first_child() {
                capsule.remove(&child);
            }
            self.header.remove(&capsule);
        }
        *self.toolbar_layout.borrow_mut() = saved.map(Vec::from);
        for (index, slots) in toolbar::capsules(saved).into_iter().enumerate() {
            let draft = slots.contains(&toolbar::Slot::Edit);
            let capsule = gtk::Box::builder()
                .css_classes([if draft {
                    "draft-capsule"
                } else {
                    "toolbar-capsule"
                }])
                .valign(gtk::Align::Center)
                .margin_start(if index == 0 { 10 } else { 0 })
                .margin_end(4)
                .build();
            for &slot in &slots {
                let widget = slot_widget(&self.buttons, &self.label_button, &self.tag_button, slot);
                if !draft {
                    widget.add_css_class("flat");
                }
                capsule.append(&widget);
            }
            self.header.pack_start(&capsule);
            self.capsules.borrow_mut().push((capsule, slots));
        }
        self.follow_holds();
    }

    /// Where the whole bar does not fit, secondary actions move into the
    /// "more" menu.
    pub fn set_compact(&self, compact: bool) {
        if self.compact.replace(compact) != compact {
            self.follow_holds();
        }
    }

    /// Shows the header buttons for what the pane holds now.
    fn follow_holds(&self) {
        if self.showing_many() {
            return self.apply_toolbar(Holds::Many);
        }
        match self.read(Header::of) {
            Some(header) => self.show_header(header),
            None => self.apply_toolbar(Holds::Nothing),
        }
    }

    /// Shows the header buttons `holds` calls for, and each capsule while
    /// it holds a button that shows.
    fn apply_toolbar(&self, holds: Holds) {
        if self.compact.get() {
            self.show_buttons(holds, false);
            self.full_bar.set(crate::ui::header_least(&self.header).0);
        }
        self.show_buttons(holds, self.compact.get());
    }

    fn show_buttons(&self, holds: Holds, compact: bool) {
        let on = toolbar::On {
            holds,
            compact,
            detached: self.detached.get(),
            tags: self.tags.get(),
        };
        let chosen = toolbar::layout(self.toolbar_layout.borrow().as_deref());
        for slot in toolbar::Slot::ALL {
            slot_widget(&self.buttons, &self.label_button, &self.tag_button, slot)
                .set_visible(chosen.contains(&slot) && toolbar::shows(slot, on));
        }
        for (capsule, slots) in self.capsules.borrow().iter() {
            capsule.set_visible(slots.iter().any(|&slot| toolbar::shows(slot, on)));
        }
        self.buttons.more.set_visible(toolbar::more_shows(on));
    }

    fn follow(&self, uri: &str, actions: &Rc<dyn Fn(Action)>) {
        if let Some(id) = uri.strip_prefix("mailrs:toggle/") {
            self.toggle(id);
        } else if let Some(rest) = uri.strip_prefix("mailrs:attachment/") {
            if let Some((message_id, index)) = rest.rsplit_once('/')
                && let Ok(index) = index.parse()
            {
                actions(Action::SaveAttachment {
                    message_id: message_id.to_string(),
                    index,
                });
            }
        } else if let Some(rest) = uri.strip_prefix("mailrs:preview/") {
            if let Some((message_id, index)) = rest.rsplit_once('/')
                && let Ok(index) = index.parse()
            {
                actions(Action::PreviewAttachment {
                    message_id: message_id.to_string(),
                    index,
                });
            }
        } else if let Some(message_id) = uri.strip_prefix("mailrs:attachments/") {
            actions(Action::SaveAllAttachments {
                message_id: message_id.to_string(),
            });
        } else if let Some(rest) = uri.strip_prefix("mailrs:menu/") {
            if let Some((message_id, x, y)) = parse_menu_uri(rest) {
                actions(Action::MessageMenu { message_id, x, y });
            }
        } else if let Some(rest) = uri.strip_prefix("mailrs:link/") {
            if let Some((message_id, href, x, y)) = parse_link_uri(rest) {
                actions(Action::LinkMenu {
                    message_id,
                    href,
                    x,
                    y,
                });
            }
        } else if let Some(message_id) = mailrs_client::render::source_of(uri) {
            actions(Action::ViewSource {
                message_id: message_id.to_string(),
            });
        } else if let Some(address) = uri.strip_prefix("mailrs:contact/") {
            actions(Action::ShowContact(address.to_string()));
        } else if uri == "mailrs:summarize" {
            actions(Action::Summarize);
        } else if uri == "mailrs:explain" {
            actions(Action::Explain);
        } else if let Some((message_id, send)) = mailrs_client::render::receipt::answer_of(uri) {
            actions(Action::Receipt {
                message_id: message_id.to_string(),
                send,
            });
        } else if let Some(act) = mailrs_client::render::cards::action_of(uri) {
            actions(Action::Card(act));
        } else if let Some(address) = uri.strip_prefix("mailto:") {
            actions(Action::Mailto(address.to_string()));
        } else if uri.starts_with("https://") || uri.starts_with("http://") {
            actions(Action::OpenLink(uri.to_string()));
        }
    }

    fn toggle(&self, id: &str) {
        if let Some(expanded) = self.change(|open| open.toggle(id)) {
            self.show_message(id, expanded);
        }
    }

    /// Opens every message of the thread and answers the ones that were
    /// closed, so the find bar can close them again. The stylesheet hides
    /// a closed message's body, and WebKit finds nothing in it.
    fn open_every_message(&self) -> Vec<String> {
        let closed = self
            .change(OpenThread::open_every_message)
            .unwrap_or_default();
        for id in &closed {
            self.show_message(id, true);
        }
        closed
    }

    /// Closes the messages the find bar opened.
    fn close_messages(&self, ids: &[String]) {
        self.change(|open| open.close_messages(ids));
        for id in ids {
            self.show_message(id, false);
        }
    }

    /// Opens or closes one message in the page itself. Redrawing would do
    /// it too, and would throw away the find highlight and the place the
    /// reader had scrolled to. The page's own stylesheet grows and shrinks
    /// the fold: its row goes from no height to the content's, which needs
    /// no measuring here and follows a body that grows later, as a picture
    /// loading does. A second click turns the movement around from
    /// wherever it had reached.
    ///
    /// A closed message is shut once the fold has stopped moving, which
    /// takes its body out of layout. Shutting it at once would leave the
    /// fold no height to close from.
    fn show_message(&self, id: &str, expanded: bool) {
        let id = script_id(id);
        let (add, remove) = match expanded {
            true => ("expanded", "'collapsed','shut'"),
            false => ("collapsed", "'expanded'"),
        };
        self.webview.run(&format!(
            "(function(){{var m=document.getElementById({id});\
                   if(m){{m.classList.add('{add}');m.classList.remove({remove});}}}})()"
        ));
        if expanded {
            return;
        }
        let webview = self.webview.downgrade();
        let settled = std::time::Duration::from_millis(u64::from(FOLD_MS) + 40);
        glib::timeout_add_local_once(settled, move || {
            if let Some(webview) = webview.upgrade() {
                webview.run(&format!(
                    "(function(){{var m=document.getElementById({id});\
                         if(m&&m.classList.contains('collapsed'))m.classList.add('shut');}})()"
                ));
            }
        });
    }
}

/// The flag button's menu: seven colours in a row, then Clear Flag.
/// The arrow half of a split button, a menu button among its children.
/// What one render read off the open thread, to change the page and the
/// header with once the thread is let go.
struct Drawn {
    page: Page,
    /// Set when a whole load scrolls: the first open message to scroll to,
    /// if any.
    first_open: Option<Option<String>>,
    images_allowed: bool,
    remote: bool,
    card: Option<protection::Mark>,
    header: Header,
}

/// What the header buttons show for the open thread.
struct Header {
    queued: Option<Unsent>,
    /// A loose message, and whether an account exists to answer it from.
    loose: Option<bool>,
    draft: bool,
    /// Whether the list banner offers to unsubscribe, and for which
    /// sender; empty when the message names none, which the band cannot
    /// remember hiding.
    unsubscribe: Option<String>,
    starred: bool,
    flag_color: Option<FlagColor>,
    muted: bool,
    unread: bool,
}

impl Header {
    fn of(open: &OpenThread) -> Header {
        Header {
            queued: open.queued.clone(),
            loose: open.loose.as_ref().map(|loose| loose.has_account),
            draft: open.is_draft(),
            // A loose message is in no list to leave.
            unsubscribe: (!open.is_loose()
                && !open.unsubscribed
                && open.list_unsubscribe().is_some())
            .then(|| open.list_sender().unwrap_or_default()),
            starred: open.starred(),
            flag_color: open.flag_color,
            muted: open.muted(),
            unread: open.unread(),
        }
    }
}

/// The band above a message from a mailing list, in the look of the Follow
/// Up band: a tint, the words, Unsubscribe and a close button.
fn list_band() -> (gtk::Revealer, gtk::Button, gtk::Button) {
    let title = gtk::Label::builder()
        .label(gettext("This message is from a mailing list"))
        .xalign(0.0)
        .wrap(true)
        .build();
    let unsubscribe = gtk::Button::builder()
        .label(gettext("Unsubscribe"))
        .valign(gtk::Align::Center)
        .build();
    let close = gtk::Button::builder()
        .icon_name("window-close-symbolic")
        .tooltip_text(gettext("Hide for This Sender"))
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    crate::ui::name(
        &close,
        &gettext("Hide the Mailing List Notice for This Sender"),
    );
    // The words and Unsubscribe share a line where there is room, and
    // Unsubscribe drops under the words where there is not.
    let words = adw::WrapBox::builder()
        .child_spacing(10)
        .line_spacing(6)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    words.append(&title);
    words.append(&unsubscribe);
    let content = gtk::Box::builder()
        .spacing(10)
        .css_classes(["follow-up-banner"])
        .accessible_role(gtk::AccessibleRole::Group)
        .build();
    content.append(&gtk::Image::from_icon_name("mail-unread-symbolic"));
    content.append(&words);
    content.append(&close);
    let revealer = gtk::Revealer::builder()
        .child(&content)
        .reveal_child(false)
        .transition_type(gtk::RevealerTransitionType::SlideDown)
        .build();
    (revealer, unsubscribe, close)
}

fn arrow_of(split: &adw::SplitButton) -> Option<gtk::MenuButton> {
    let mut child = split.first_child();
    while let Some(widget) = child {
        if let Ok(arrow) = widget.clone().downcast::<gtk::MenuButton>() {
            return Some(arrow);
        }
        child = widget.next_sibling();
    }
    None
}

/// Names a split button's arrow `said`, and gives the main half the
/// description `main` in place of the arrow's words, which libadwaita
/// copies onto it. A screen reader then says each half once: "Flag" and
/// "Choose Flag Color", not "Flag, Flag Color" and "Flag Color".
fn name_arrow(split: &adw::SplitButton, said: &str, main: &str) {
    let mut child = split.first_child();
    while let Some(widget) = child {
        if widget.is::<gtk::MenuButton>() {
            name(&widget, said);
        } else if widget.is::<gtk::Button>() {
            // libadwaita points the main half's DescribedBy at the arrow,
            // and GTK reads that relation before the property.
            widget.reset_relation(gtk::AccessibleRelation::DescribedBy);
            widget.update_property(&[gtk::accessible::Property::Description(main)]);
        }
        child = widget.next_sibling();
    }
}

fn flag_colors() -> gtk::Popover {
    let row = gtk::Box::builder().spacing(2).build();
    for color in FlagColor::ALL {
        let tip = fill(
            &gettext("{color} (Ctrl+Alt+{number})"),
            &[
                ("color", &color.name()),
                ("number", &(color_index(color) + 1).to_string()),
            ],
        );
        let button = gtk::Button::builder()
            .icon_name("penguin-mail-flag-symbolic")
            .tooltip_text(&tip)
            .action_name("win.flag-color")
            .action_target(&color.as_str().to_variant())
            .css_classes(["flat", "flag-swatch", &format!("flag-{}", color.as_str())])
            .build();
        name_with_shortcut(&button, &tip);
        row.append(&button);
    }
    let clear = gtk::Button::builder()
        .label(gettext("Clear Flag"))
        .action_name("win.flag-color")
        .action_target(&"none".to_variant())
        .css_classes(["flat"])
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .build();
    content.append(&row);
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    content.append(&clear);
    let popover = gtk::Popover::builder().child(&content).build();
    // Picking a colour closes the menu.
    let pop = popover.clone();
    let mut child = row.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        if let Some(button) = widget.downcast_ref::<gtk::Button>() {
            let pop = pop.clone();
            button.connect_clicked(move |_| pop.popdown());
        }
    }
    clear.connect_clicked(move |_| pop.popdown());
    popover
}

fn color_index(color: FlagColor) -> usize {
    FlagColor::ALL.iter().position(|c| *c == color).unwrap_or(0)
}

/// Gives the page a picture, or says there is none.
fn answer(request: &web::Request, served: Served) {
    match served {
        Served::Ready(picture) => request.finish(picture.bytes, &picture.mime),
        _ => request.refuse(),
    }
}

/// Quotes the DOM id without changing the server's message id.
fn script_id(id: &str) -> String {
    serde_json::to_string(&format!("m-{id}")).expect("a message id is a JSON string")
}

fn unescape_utf8(raw: &str) -> Option<String> {
    let bytes = gtk::glib::Uri::unescape_bytes(raw, None).ok()?;
    std::str::from_utf8(&bytes).ok().map(str::to_owned)
}

fn parse_menu_uri(rest: &str) -> Option<(String, f64, f64)> {
    let mut parts = rest.split('/');
    let (id, x, y) = (parts.next()?, parts.next()?, parts.next()?);
    let message_id = unescape_utf8(id).filter(|id| !id.is_empty())?;
    let (x, y) = (x.parse().ok()?, y.parse().ok()?);
    Some((message_id, x, y))
}

fn parse_link_uri(rest: &str) -> Option<(String, String, f64, f64)> {
    let mut parts = rest.splitn(5, '/');
    let (id, x, y, _, href) = (
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
    );
    let message_id = unescape_utf8(id).filter(|id| !id.is_empty())?;
    let (x, y) = (x.parse().ok()?, y.parse().ok()?);
    let href = unescape_utf8(href)?;
    Some((message_id, href, x, y))
}

#[cfg(test)]
#[allow(deprecated)]
pub(crate) fn check_custom_theme_accent() {
    let style = adw::StyleManager::default();
    let old = style.color_scheme();
    style.set_color_scheme(adw::ColorScheme::ForceLight);
    let view = ConversationView::new(|_| {});
    let css = gtk::CssProvider::new();
    css.load_from_data("@define-color view_bg_color #303030; @define-color window_fg_color white;");
    view.webview
        .widget()
        .style_context()
        .add_provider(&css, gtk::STYLE_PROVIDER_PRIORITY_USER);
    let theme = view.theme();
    style.set_color_scheme(old);
    assert!(theme.dark, "the custom page is dark in a light application");
    assert_eq!(
        gtk::gdk::RGBA::parse(&theme.accent_text).unwrap(),
        gtk::gdk::RGBA::parse(style.accent_color().to_standalone_rgba(true).to_str()).unwrap()
    );
}

/// The window decides from this width whether the bar goes compact, so a
/// compact bar that asked for less would come back in full at once.
#[cfg(test)]
pub(crate) fn check_compact_bar_asks_for_all_its_buttons() {
    let view = ConversationView::new(|_| {});
    view.apply_toolbar(Holds::Message);
    let short = || crate::ui::header_least(&view.header).0;
    let (full, asked) = (short(), view.least_width().0);
    view.compact.set(true);
    view.apply_toolbar(Holds::Message);
    assert!(short() < full, "the compact bar is shorter");
    assert_eq!(view.least_width().0, asked);
}

/// How soon after a redraw a page that crashes again stays as it is.
const CRASH_REDRAW_GAP: std::time::Duration = std::time::Duration::from_secs(5);

/// Whether a page that crashed at `now` is drawn again, given when it was
/// last drawn after a crash.
fn may_redraw_after_crash(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last.is_none_or(|last| now.saturating_duration_since(last) >= CRASH_REDRAW_GAP)
}

/// Which way a menu opened at `x` grows: rightwards from a point in the
/// left half of a view `width` wide, leftwards from one in the right half,
/// so it stays inside a narrow window instead of running past its edge.
fn opens_towards(x: i32, width: i32) -> gtk::Align {
    if x > width / 2 {
        gtk::Align::End
    } else {
        gtk::Align::Start
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CRASH_REDRAW_GAP, may_redraw_after_crash, opens_towards, parse_link_uri, parse_menu_uri,
        script_id,
    };

    #[test]
    fn a_page_that_crashes_again_at_once_is_not_drawn_again() {
        let first = std::time::Instant::now();
        assert!(may_redraw_after_crash(None, first));
        assert!(!may_redraw_after_crash(Some(first), first));
        assert!(may_redraw_after_crash(
            Some(first),
            first + CRASH_REDRAW_GAP
        ));
    }

    #[test]
    fn menu_and_link_uris_decode_imap_pop3_and_microsoft_ids() {
        for id in [
            "INBOX/1001/42",
            "Work/Clients/1007/1",
            "Šablony/1008/1",
            "pop3/uidl-1/0",
            "AAMkAGI2==",
        ] {
            let encoded = gtk::glib::Uri::escape_string(id, None, false);
            assert_eq!(
                parse_menu_uri(&format!("{encoded}/10/20/1")),
                Some((id.to_string(), 10.0, 20.0))
            );
            assert_eq!(
                parse_link_uri(&format!("{encoded}/10/20/2/https%3A%2F%2Fexample.com")),
                Some((
                    id.to_string(),
                    "https://example.com".to_string(),
                    10.0,
                    20.0
                ))
            );
        }
        assert!(parse_menu_uri("%FF/10/20/1").is_none());
        assert!(parse_link_uri("new/10/20/1/%FF").is_none());
    }

    #[test]
    fn a_menu_opened_in_the_right_half_grows_leftwards() {
        assert_eq!(opens_towards(380, 400), gtk::Align::End);
        assert_eq!(opens_towards(40, 400), gtk::Align::Start);
        assert_eq!(opens_towards(200, 400), gtk::Align::Start);
    }

    #[test]
    fn message_scripts_keep_imap_paths_and_quote_special_characters() {
        assert_eq!(script_id("INBOX/1001/42"), r#""m-INBOX/1001/42""#);
        assert_eq!(
            script_id("Work/Clients/1007/1"),
            r#""m-Work/Clients/1007/1""#
        );
        for id in [
            "Šablony/1008/1",
            "O'Brien/1009/2",
            "x\");throw 'bad';//\\\n/1/2",
        ] {
            let quoted = script_id(id);
            assert_eq!(
                serde_json::from_str::<String>(&quoted).unwrap(),
                format!("m-{id}")
            );
            assert!(!quoted.contains('\n'));
        }
    }
}
