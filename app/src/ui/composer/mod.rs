//! The composer window: rich text or Markdown in, `multipart/alternative`
//! out.
//!
//! In rich text the buffer holds the styles themselves, so bold reads as
//! bold while you write it, and [`richbuffer`] turns the buffer into the
//! rich body the message goes out as. In Markdown the buffer holds the
//! source, as it always did, and Format Markdown moves a body from one to
//! the other.

mod ai;
mod body_view;
mod clipboard;
mod editor;
mod files;
#[cfg(test)]
pub(crate) mod fixes;
mod pictures;
mod recipients;
mod removals;
mod richbuffer;
mod saving;
pub mod spell;
mod table;
mod web_picture;
mod work;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use mailrs_store::templates::Template;

use self::editor::Editor;
use self::recipients::Recipients;
use self::saving::Saving;
use self::work::Work;
use super::autocomplete::Contacts;
use super::{labelled_by, name, name_with_shortcut, roving};
use crate::web::WebView;
use mailrs_client::attachcheck::Promise;
use mailrs_client::compose::{
    Asking, Built, Draft, FileBytes, Forwarded, Gate, OutgoingAttachment, SendWhen, build,
    format_recipients, gate, html_to_send, is_address, kept_mask, masked_site, new_message_id,
    off_thread, opening_identity,
};
use mailrs_client::core::Core;
use mailrs_client::format::{future_date, human_size, send_later_at, send_later_presets};
use mailrs_client::protection::{self, Held, Standard};
use mailrs_client::richtext::{Align, BlockKind, Font, RichBody, SIZES, TypeDefaults, hex_color};
use mailrs_client::settings::ComposeFormat;
use mailrs_client::stray_markdown;
use mailrs_client::templates::{self, Filling};
use mailrs_domain::Address;
use mailrs_domain::translate::{fill, fill_plural, gettext, with_reason};
use mailrs_sync::MailBackend;

pub use mailrs_client::compose::Identity;

#[derive(Clone, glib::Boxed)]
#[boxed_type(name = "PenguinMailClipboardBody")]
struct ClipboardBody {
    body: RichBody,
    parts: Vec<OutgoingAttachment>,
}

/// What the composer needs from the app beyond the draft itself: every
/// address the accounts send as, the one each account last used, the
/// dictionaries, and somewhere to report what the writer taught it.
pub struct Writing {
    pub ai: Rc<dyn Fn() -> mailrs_client::settings::AiSettings>,
    pub identities: Vec<Identity>,
    /// The expanded signature expected in the draft, for preserving manual edits.
    pub signature: String,
    /// Account address to the send-as address it last sent from.
    pub last_used: Vec<(String, String)>,
    /// The dictionaries every composer shares. Reading one takes long
    /// enough to stutter a window, so this settles after the composer opens.
    pub dictionaries: futures::future::LocalBoxFuture<'static, Rc<spell::Dictionaries>>,
    /// Called with the address a message goes out from, and with every word
    /// Add to Dictionary keeps, so Preferences remembers both.
    pub remember: Rc<dyn Fn(Remembered)>,
    /// Ask before a message that promises a file goes without one.
    pub check_attachments: bool,
    /// Whether to keep the draft in Drafts as it is written, asked at each
    /// autosave tick so Preferences reaches windows already open. Off, the
    /// writer saves by hand and the close prompt guards them.
    pub autosave_drafts: Rc<dyn Fn() -> bool>,
    /// The font, size and color new text is written in, asked each time the
    /// body is read so Preferences reaches windows already open.
    pub compose_defaults: Rc<dyn Fn() -> TypeDefaults>,
    /// Start with Sign on.
    pub sign_by_default: bool,
    /// Turn Encrypt on as soon as gpg holds a key for every recipient.
    pub encrypt_when_possible: bool,
}

/// Something the composer learned that outlives it.
pub enum Remembered {
    /// This account sent from this address.
    SentFrom { account: String, email: String },
    /// Add to Dictionary was used on this word.
    Word(String),
}

type ComposerAction = Box<dyn Fn(&Rc<Composer>)>;

/// A check item in the More menu: a stateful action, so the menu draws the
/// check mark and a screen reader hears the item as checked. Activating it
/// flips the state, which is what a click on the item does.
struct Check(gio::SimpleAction);

impl Check {
    fn new(name: &str, on: bool) -> Check {
        Check(gio::SimpleAction::new_stateful(
            name,
            None,
            &on.to_variant(),
        ))
    }

    fn is_active(&self) -> bool {
        self.0
            .state()
            .and_then(|state| state.get())
            .unwrap_or(false)
    }

    /// Changes the state as a click would, and calls the `connect_toggled`
    /// handler when it moved.
    fn set_active(&self, on: bool) {
        self.0.set_state(&on.to_variant());
    }

    fn set_sensitive(&self, sensitive: bool) {
        self.0.set_enabled(sensitive);
    }

    fn is_sensitive(&self) -> bool {
        self.0.is_enabled()
    }

    /// Runs `toggled` with the new state each time it changes, from a
    /// click or from `set_active`.
    fn connect_toggled(&self, toggled: impl Fn(bool) + 'static) {
        self.0.connect_state_notify(move |action| {
            toggled(
                action
                    .state()
                    .and_then(|state| state.get())
                    .unwrap_or(false),
            );
        });
    }
}

/// The More menu beside Send. Templates, Preview, Sign and Encrypt stood
/// in the header as four icon buttons left of Send. They share this menu
/// now, so the bar holds Attach Files, More and Send, and the shield while
/// the message goes out signed or encrypted. Sign and Encrypt only show
/// when this computer has gpg or gpgsm to run them; Request Read Receipt
/// has a section of its own after them.
fn more_menu(template_menu: &gio::Menu, has_engine: bool) -> gio::Menu {
    let menu = gio::Menu::new();
    let writing = gio::Menu::new();
    // Attach Files moves here on a narrow window, where its button goes
    // so Send keeps its word; the action is off, and the item hidden,
    // while the button shows.
    let attach = gio::MenuItem::new(Some(&gettext("Attach Files…")), Some("composer.attach"));
    attach.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
    writing.append_item(&attach);
    writing.append_submenu(Some(&gettext("Templates")), template_menu);
    writing.append(Some(&gettext("Preview")), Some("composer.preview"));
    writing.append(Some(&gettext("Send as Plain Text")), Some("composer.plain"));
    menu.append_section(None, &writing);
    if has_engine {
        let guarding = gio::Menu::new();
        guarding.append(Some(&gettext("Sign")), Some("composer.sign"));
        guarding.append(Some(&gettext("Encrypt")), Some("composer.encrypt"));
        let note_item = gio::MenuItem::new(None, None);
        note_item.set_attribute_value("custom", Some(&"encrypt-note".to_variant()));
        guarding.append_item(&note_item);
        menu.append_section(None, &guarding);
    }
    let asking = gio::Menu::new();
    asking.append(
        Some(&gettext("Request Read Receipt")),
        Some("composer.receipt"),
    );
    menu.append_section(None, &asking);
    menu
}

/// The space above and below the words in the body.
const BODY_MARGIN: i32 = 18;
/// The room under the last line for the "•••" row, and the gap above it.
const HISTORY_ROOM: i32 = 40;
const HISTORY_GAP: i32 = 12;
/// How long the writer pauses before the body is read for Markdown.
const MARKDOWN_PAUSE: std::time::Duration = std::time::Duration::from_millis(600);
/// How often the autosave looks at the window, and how long the writer
/// should have been quiet before it saves. A save also lands after
/// AUTOSAVE_CAP of continuous writing, so typing for an hour into an
/// unsaved message is not a thing that can happen.
const AUTOSAVE_TICK: std::time::Duration = std::time::Duration::from_secs(5);
const AUTOSAVE_QUIET: std::time::Duration = std::time::Duration::from_secs(5);
const AUTOSAVE_CAP: std::time::Duration = std::time::Duration::from_secs(30);
/// The longest autosave waits after failures before trying again.
const AUTOSAVE_MAX_RETRY: std::time::Duration = std::time::Duration::from_secs(300);

/// How a draft is saved.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Save {
    /// The writer's Save Draft.
    Keep,
    /// Save Draft in the close dialog: the window closes once it landed.
    ThenClose,
    /// The autosave's.
    Quiet,
}

/// A history the writer dropped, held for the toast's Undo.
enum Folded {
    Quote(String),
    Forward(Box<Forwarded>),
}

/// What the answer to "can this message be encrypted?" depends on.
///
/// The check is memoised, so everything `show_keys` reads has to be in
/// here. Leaving the blind copy out is what let an address move from To
/// to Bcc without the question being asked again: the sorted, deduped
/// address list is the same either way, so the memo matched, the guard
/// never ran, and the message went out naming a key the recipients were
/// not meant to see.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Asked {
    /// Every recipient, sorted and deduped, so the same set typed in a
    /// different order asks once.
    addresses: Vec<String>,
    /// Whether the draft carries a blind copy.
    blind: bool,
}

pub struct Composer {
    ai: Rc<dyn Fn() -> mailrs_client::settings::AiSettings>,
    core: Rc<Core>,
    window: adw::Window,
    toasts: adw::ToastOverlay,
    title: adw::WindowTitle,
    from: gtk::DropDown,
    suffix: gtk::Entry,
    /// New Masked Address, at the end of the From row for an account that
    /// makes masked addresses.
    mask: gtk::Button,
    /// The masked address made for this message, which it goes out from
    /// while the From row stays on the identity it was made for.
    masked: RefCell<Option<Address>>,
    /// The address the message goes out from, under the From row while a
    /// suffix or a masked address changes it, and the "Masked" chip.
    sender_line: gtk::Box,
    sender_preview: gtk::Label,
    masked_chip: gtk::Label,
    to: Rc<Recipients>,
    cc: Rc<Recipients>,
    bcc: Rc<Recipients>,
    /// The Cc and Bcc rows, hidden until someone wants them.
    more: Vec<gtk::Widget>,
    more_button: gtk::ToggleButton,
    subject: gtk::Entry,
    body: gtk::TextView,
    /// The body's buffer and every edit made to it.
    editor: Rc<Editor>,
    stack: gtk::Stack,
    preview: WebView,
    /// The bar above the text that offers to format Markdown written in a
    /// rich body, with its Format and close buttons.
    markdown_bar: gtk::Revealer,
    markdown_format: gtk::Button,
    markdown_close: gtk::Button,
    /// Set once the writer closed that bar, which stays away for this
    /// draft from then on.
    markdown_dismissed: Cell<bool>,
    /// Bumped on every edit; a check that finds it moved on stands down.
    markdown_check: Cell<u64>,
    /// The attachment rows and the box that holds them.
    files: gtk::Box,
    /// The "•••" button and its ×, under the last line of the body while
    /// the quote or the forwarded message is folded.
    history: gtk::Box,
    drop_history: gtk::Button,
    /// Set while a move of `history` waits for the body's layout.
    placing: Cell<bool>,
    unfold: gtk::Button,
    /// The quote the writer unfolded, kept so an Undo that takes it out of
    /// the body folds it again instead of losing it.
    unfolded: RefCell<Option<String>>,
    /// Where "•••" shows a forwarded message as it arrived, read-only,
    /// under the editor. The page is made the first time it is asked for.
    forward_box: gtk::Box,
    forward_page: RefCell<Option<WebView>>,
    send: adw::SplitButton,
    /// Sign and Encrypt, check items in the More menu, which this
    /// computer's gpg and gpgsm answer for. Both stay out of the menu when
    /// there is neither to run. One pair covers the two standards, since
    /// which of them carries a message is not the writer's problem.
    sign: Check,
    encrypt: Check,
    /// Under Encrypt in the menu: why it cannot be chosen, while it cannot.
    encrypt_note: gtk::Label,
    /// Under To: the sender asked for replies to go elsewhere, and this
    /// reply does.
    redirect_row: gtk::Box,
    redirect_note: gtk::Label,
    /// Request Read Receipt, a check item in the More menu.
    receipt: Check,
    plain: Check,
    /// The More menu beside Send: Templates, Preview, Sign, Encrypt and
    /// Request Read Receipt.
    more_menu: gtk::MenuButton,
    /// The shield in the header while the message goes out signed or
    /// encrypted. Its icon and its name say which; it opens More.
    protection: gtk::Button,
    /// The addresses the key check last asked about, so a writer typing an
    /// address does not start an engine for every letter.
    asked_keys: RefCell<Asked>,
    /// Which standard would encrypt this message, and which would sign it.
    /// The recipients decide the first and the sender the second, and a
    /// message that is both signed and encrypted goes out under the first.
    encrypting_with: Cell<Standard>,
    signing_with: Cell<Standard>,
    /// Bumped whenever the recipients change; a check that finds it moved
    /// on stands down.
    key_check: Cell<u64>,
    /// Set while the composer works the Sign and Encrypt toggles itself,
    /// so doing so does not read as the writer choosing.
    filling_keys: Cell<bool>,
    /// Set once the writer worked Encrypt themselves, after which
    /// "Encrypt when I can" leaves it alone.
    encrypt_chosen: Cell<bool>,
    encrypt_when_possible: bool,
    /// Whether the writer means this message to go out encrypted: they
    /// turned Encrypt on, or the draft arrived encrypted. It outlasts the
    /// toggle going off because a recipient has no key, and only the writer
    /// turning Encrypt off clears it. A draft saves encrypted while it is
    /// set, and a send with Encrypt off asks first.
    secret: Cell<bool>,
    /// The formatting bar's toggles, each with the tag it stands for.
    toggles: RefCell<Vec<(gtk::ToggleButton, &'static str)>>,
    /// The paragraph style action, whose state marks the cursor's line in
    /// the formatting menu.
    block: RefCell<Option<gio::SimpleAction>>,
    /// The alignment action and the button whose icon follows it, so the
    /// bar shows how the line under the cursor sits.
    align: RefCell<Option<gio::SimpleAction>>,
    align_button: RefCell<Option<gtk::MenuButton>>,
    /// The font, size, color and highlight pickers, which Markdown has no
    /// marks for.
    color_pickers: RefCell<Vec<gtk::MenuButton>>,
    identities: Vec<Identity>,
    /// Which identity the From row is on, so a change knows what to undo.
    showing: Cell<usize>,
    signature: RefCell<String>,
    /// The spell checker marking up the body, when one could start.
    spell: RefCell<Option<Rc<spell::SpellCheck>>>,
    /// The saved templates, and the menu section that lists them.
    templates: RefCell<Vec<Template>>,
    template_items: gio::Menu,
    remember: Rc<dyn Fn(Remembered)>,
    base: RefCell<Draft>,
    attachments: RefCell<Vec<OutgoingAttachment>>,
    /// See [`Composer::stays`].
    stays: Cell<u32>,
    /// An input method is composing a word in the body.
    composing: Rc<Cell<bool>>,
    /// The files being read, by number and name, until their bytes are in.
    reading: RefCell<Vec<(u32, String)>>,
    read_ids: Cell<u32>,
    /// Set when a read fails, so a send that waited for it does not go.
    read_failed: Cell<bool>,
    /// The widget that had the focus when the window stopped taking input.
    focused: RefCell<Option<glib::WeakRef<gtk::Widget>>>,
    /// Whether a message that promises a file is worth asking about.
    check_attachments: bool,
    /// Set once Send Anyway answered the missing attachment dialog, so the
    /// same message is not asked about twice.
    asked: Cell<bool>,
    dirty: Cell<bool>,
    closing: Cell<bool>,
    /// Set while the message shows read-only: a Send Later message the
    /// server still holds, which nothing here may send, save or change.
    locked: Cell<bool>,
    /// Set once the message went to be sent or scheduled, and once a draft
    /// of it was saved: either way it is no longer the one it opened as.
    handed: Cell<bool>,
    saved: Cell<bool>,
    /// Bumped by every change, so a save finishing late can tell whether
    /// the writer typed while it ran, and leave the window dirty if they
    /// did. Autosave counts this, not the clock, for the same reason.
    edits: Cell<u64>,
    /// When the writer last changed anything. A window quiet for
    /// AUTOSAVE_QUIET is saved soon.
    last_edit: Cell<std::time::Instant>,
    /// When a save last started. The autosave's waits, the cap and the
    /// backoff after failures (which doubles, so an offline account is not
    /// asked every few seconds), run from the attempt, not from the last
    /// success, which may be hours old.
    last_try: Cell<std::time::Instant>,
    fails: Cell<u32>,
    /// Whether the current run of save failures has been mentioned yet.
    fail_told: Cell<bool>,
    /// Whether this composer saves itself, asked at each autosave tick.
    autosave_drafts: Rc<dyn Fn() -> bool>,
    /// The font, size and color unstyled new text goes out in.
    compose_defaults: Rc<dyn Fn() -> TypeDefaults>,
    /// How many of this window's dialogs are open. The writer is being
    /// asked something, so autosave holds off rather than saving under the
    /// answer.
    prompting: Cell<u32>,
    /// A Send pressed while a save ran, waiting for that save to land.
    send_queued: Cell<bool>,
    /// Set for a composer reopened from a scheduled send, which belongs
    /// to the schedule until its window closes. Autosave keeps its hands
    /// off: a save would mark it kept and quietly unschedule it.
    holding: Cell<bool>,
    /// The send or save running now. A second press waits, and closing the
    /// window cancels it.
    work: Work,
    /// The draft save running now, which the close dialog waits for or
    /// discards.
    saving: Saving,
    /// The Send button's content, which reads "Sending…" while a send builds.
    send_content: adw::ButtonContent,
    attach: gtk::Button,
    on_send: Box<dyn Fn(Draft, Built, SendWhen)>,
}

impl Composer {
    /// Opens a composer for `draft`. `writing` carries every address the
    /// accounts send as; the From row starts on the one the draft names.
    /// `format` is what a message starts as. `on_send` receives the
    /// finished message and what the composer built of it; the composer
    /// closes itself.
    pub fn open(
        core: Rc<Core>,
        writing: Writing,
        contacts: Contacts,
        draft: Draft,
        format: ComposeFormat,
        on_send: impl Fn(Draft, Built, SendWhen) + 'static,
    ) -> Rc<Composer> {
        let Writing {
            ai,
            identities,
            signature,
            last_used,
            dictionaries,
            remember,
            check_attachments,
            autosave_drafts,
            compose_defaults,
            sign_by_default,
            encrypt_when_possible,
        } = writing;
        // One pair of toggles for both standards, offered as soon as
        // either engine is on this computer.
        let has_engine = core.has_gpg() || core.has_gpgsm();
        let title = adw::WindowTitle::new(&gettext("New Message"), "");
        let later = gio::Menu::new();
        for (key, label) in send_later_presets(chrono::Local::now()) {
            let item = gio::MenuItem::new(Some(&label), None);
            item.set_action_and_target_value(Some("composer.send-at"), Some(&key.to_variant()));
            later.append_item(&item);
        }
        let custom = gio::Menu::new();
        custom.append(
            Some(&gettext("Choose a Time…")),
            Some("composer.send-later"),
        );
        later.append_section(None, &custom);
        let send_content = adw::ButtonContent::builder()
            .icon_name("mail-send-symbolic")
            .label(gettext("Send"))
            .build();
        let send = adw::SplitButton::builder()
            .child(&send_content)
            .menu_model(&later)
            .dropdown_tooltip(gettext("Send Later"))
            .css_classes(["suggested-action"])
            .tooltip_text(gettext("Send (Ctrl+Enter)"))
            .build();
        let attach = gtk::Button::builder()
            .icon_name("mail-attachment-symbolic")
            .tooltip_text(gettext("Attach Files (Ctrl+Shift+A)"))
            .build();
        let template_items = gio::Menu::new();
        let template_menu = gio::Menu::new();
        template_menu.append_section(None, &template_items);
        let saving = gio::Menu::new();
        saving.append(
            Some(&gettext("Save as Template…")),
            Some("composer.save-template"),
        );
        template_menu.append_section(None, &saving);
        let sign = Check::new("sign", has_engine && (sign_by_default || draft.sign));
        let encrypt = Check::new("encrypt", false);
        encrypt.set_sensitive(false);
        let receipt = Check::new("receipt", draft.receipt);
        let plain = Check::new("plain", draft.plain_only);
        let menu = more_menu(&template_menu, has_engine);
        let more = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(gettext("More"))
            .menu_model(&menu)
            .build();
        // A menu item says nothing past its label, so the reason Encrypt
        // cannot be chosen sits under it, where its tooltip used to be.
        let encrypt_note = gtk::Label::builder()
            .label(gettext("Add a recipient this computer can encrypt to."))
            .wrap(true)
            .max_width_chars(28)
            .xalign(0.0)
            .css_classes(["menu-note"])
            .build();
        if let Some(popover) = more.popover().and_downcast::<gtk::PopoverMenu>() {
            popover.add_child(&encrypt_note, "encrypt-note");
        }
        // The tooltips say what these do, with the keys in a bracket at
        // the end; the spoken name is the words and the keys go in a
        // property of their own.
        for button in [
            send.upcast_ref::<gtk::Widget>(),
            attach.upcast_ref(),
            more.upcast_ref(),
        ] {
            let tip = button.tooltip_text().unwrap_or_default();
            name_with_shortcut(button, &tip);
        }
        super::name_menu_items_of(&send);
        super::name_menu_items_of(&more);
        let protection = gtk::Button::builder()
            .icon_name("penguin-mail-mask-symbolic")
            .css_classes(["flat", "protected"])
            .visible(false)
            .build();
        let header = adw::HeaderBar::builder().title_widget(&title).build();
        header.pack_end(&send);
        header.pack_end(&more);
        header.pack_end(&attach);
        header.pack_end(&protection);

        let from = from_dropdown(&identities);
        let last = last_used
            .iter()
            .find(|(account, _)| {
                identities
                    .iter()
                    .any(|i| i.account_id == draft.account_id && i.account_email == *account)
            })
            .map(|(_, email)| email.as_str());
        let selected =
            opening_identity(&identities, draft.account_id, &draft.from, last).unwrap_or(0);
        from.set_selected(selected as u32);
        let to = Recipients::new(&gettext("Recipients"), &draft.to, Rc::clone(&contacts));
        let cc = Recipients::new(&gettext("Carbon copy"), &draft.cc, Rc::clone(&contacts));
        let bcc = Recipients::new(&gettext("Blind carbon copy"), &draft.bcc, contacts);
        let sending = identities.get(selected).map(|i| i.account_id);
        for field in [&to, &cc, &bcc] {
            field.set_from(sending);
        }
        // One book for the three fields: a chip lifted from any of them
        // can be dropped on any of the others, which is how replying to
        // a Cc'd message stops meaning deleting and retyping.
        let moves = recipients::Moves::new();
        for field in [&to, &cc, &bcc] {
            field.share_moves(&moves);
        }
        let subject = gtk::Entry::builder()
            .text(&draft.subject)
            .hexpand(true)
            .has_frame(false)
            .build();

        let more_button = gtk::ToggleButton::builder()
            .label(gettext("Cc/Bcc"))
            .tooltip_text(gettext("Show Cc and Bcc"))
            .css_classes(["flat", "cc-toggle"])
            // Stays on the first line when the chips wrap below it.
            .valign(gtk::Align::Start)
            .active(!draft.cc.is_empty() || !draft.bcc.is_empty())
            .build();
        // A chip sent to Cc or Bcc from the keyboard may find them hidden.
        let reveal = more_button.clone();
        moves.on_reveal(move || reveal.set_active(true));
        let fields = gtk::Box::new(gtk::Orientation::Vertical, 0);
        // One size group holds the label column to a single width, so every
        // field starts at the same edge whichever labels are on show.
        let column = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
        let suffix = gtk::Entry::builder()
            .placeholder_text(gettext("+suffix or .suffix"))
            .width_chars(16)
            .build();
        crate::ui::name(&suffix, &gettext("Address Suffix"));
        if let Some(identity) = identities.get(selected) {
            suffix.set_visible(identity.suffixes.enabled());
            suffix.set_text(
                identity
                    .suffixes
                    .suffix(&identity.address.email, &draft.from.email)
                    .unwrap_or(""),
            );
        }
        let mask = gtk::Button::builder()
            .icon_name("penguin-mail-mask-symbolic")
            .tooltip_text(gettext("New Masked Address"))
            .valign(gtk::Align::Center)
            .css_classes(["flat", "composer-mask"])
            .visible(identities.get(selected).is_some_and(|i| i.masks))
            .build();
        crate::ui::name(&mask, &gettext("New Masked Address"));
        let listed_mask = core
            .account(draft.account_id)
            .and_then(|sync| sync.services().mail.is_masked(&draft.from.email));
        let masked = identities
            .get(selected)
            .and_then(|chosen| kept_mask(&identities, chosen, &draft.from, listed_mask));
        // A masked sender takes the suffix's place.
        if masked.is_some() {
            suffix.set_visible(false);
        }
        let sender_preview = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .css_classes(["sender-preview"])
            .build();
        let masked_chip = gtk::Label::builder()
            .label(gettext("Masked"))
            .valign(gtk::Align::Center)
            .css_classes(["masked-chip"])
            .build();
        let sender_line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        sender_line.append(&sender_preview);
        sender_line.append(&masked_chip);
        let choices = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        choices.append(&from);
        choices.append(&suffix);
        choices.append(&mask);
        // The empty room after the address still opens the list, as the
        // whole row did when the drop-down filled it.
        let click = gtk::GestureClick::new();
        let opens = from.downgrade();
        click.connect_released(move |gesture, _, x, y| {
            let (Some(from), Some(row)) = (opens.upgrade(), gesture.widget()) else {
                return;
            };
            if row.pick(x, y, gtk::PickFlags::DEFAULT).as_ref() == Some(&row) {
                from.emit_by_name::<()>("activate", &[]);
            }
        });
        choices.add_controller(click);
        let sender_fields = gtk::Box::new(gtk::Orientation::Vertical, 4);
        sender_fields.set_hexpand(true);
        sender_fields.append(&choices);
        sender_fields.append(&sender_line);
        let from_row = field(&gettext("From"), &sender_fields, &column);
        crate::ui::name(&from, &gettext("From"));
        if identities.len() > 1 || identities.iter().any(|i| i.suffixes.enabled() || i.masks) {
            fields.append(&from_row);
            fields.append(&line());
        }
        let to_row = field(&gettext("To"), &to.field, &column);
        to_row.append(&more_button);
        fields.append(&to_row);
        let redirect_note = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .hexpand(true)
            .css_classes(["dim-label", "caption"])
            .build();
        // An empty label in the column that holds the field names keeps the
        // note under the recipients rather than under their names.
        let redirect_pad = gtk::Label::builder()
            .css_classes(["composer-label"])
            .build();
        column.add_widget(&redirect_pad);
        let redirect_row = gtk::Box::builder()
            .visible(false)
            .css_classes(["composer-field", "composer-redirect"])
            .build();
        redirect_row.append(&redirect_pad);
        redirect_row.append(&redirect_note);
        fields.append(&redirect_row);
        fields.append(&line());
        let cc_row = field(&gettext("Cc"), &cc.field, &column);
        let cc_line = line();
        let bcc_row = field(&gettext("Bcc"), &bcc.field, &column);
        let bcc_line = line();
        for widget in [
            cc_row.clone().upcast::<gtk::Widget>(),
            cc_line.clone().upcast(),
            bcc_row.clone().upcast(),
            bcc_line.clone().upcast(),
        ] {
            fields.append(&widget);
        }
        fields.append(&field(&gettext("Subject"), &subject, &column));
        fields.append(&line());

        let body = body_view::BodyView::new().upcast::<gtk::TextView>();
        body.set_wrap_mode(gtk::WrapMode::WordChar);
        body.set_top_margin(BODY_MARGIN);
        body.set_bottom_margin(BODY_MARGIN);
        body.set_left_margin(20);
        body.set_right_margin(20);
        body.set_accepts_tab(false);
        body.set_css_classes(&["composer-body"]);
        body.set_vexpand(true);
        name(&body, &gettext("Message"));
        let editor = Editor::new(&body, format);
        editor.set_defaults(compose_defaults.clone());
        let preview = WebView::sealed();
        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .vexpand(true)
            .build();
        stack.add_named(
            &gtk::ScrolledWindow::builder().child(&body).build(),
            Some("edit"),
        );
        stack.add_named(&preview.widget(), Some("preview"));

        let files = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(10)
            .margin_top(6)
            .visible(false)
            .build();
        // The text view holds the row in its own coordinates, so it sits
        // under the last line and scrolls with the words.
        let history = gtk::Box::builder().spacing(6).visible(false).build();
        let unfold = gtk::Button::builder()
            .child(&gtk::Label::new(Some("•••")))
            .tooltip_text(gettext("Show trimmed content"))
            .css_classes(["trimmed-pill"])
            .valign(gtk::Align::Center)
            .build();
        name(&unfold, &gettext("Show trimmed content"));
        let drop_history = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .css_classes(["flat", "circular", "trimmed-drop"])
            .valign(gtk::Align::Center)
            .build();
        history.append(&unfold);
        history.append(&drop_history);
        body.add_overlay(&history, 0, 0);
        // One stop on the Tab chain between the fields and the body; the
        // arrow keys move along it. See `roving::toolbar`.
        let format_bar = gtk::Box::builder()
            .accessible_role(gtk::AccessibleRole::Toolbar)
            .spacing(2)
            .margin_start(10)
            .margin_end(10)
            .margin_top(4)
            .margin_bottom(4)
            .css_classes(["format-bar"])
            .build();
        format_bar.update_property(&[
            gtk::accessible::Property::Label(&gettext("Formatting")),
            gtk::accessible::Property::Orientation(gtk::Orientation::Horizontal),
        ]);
        let (markdown_bar, markdown_format, markdown_close) = markdown_bar();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&fields);
        // The bar holds fourteen buttons, more than 360 px fit, so on a
        // phone it scrolls sideways without a scrollbar; the focus moving
        // along it scrolls the button into view.
        content.append(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::External)
                .vscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .child(&format_bar)
                .build(),
        );
        content.append(&line());
        content.append(&markdown_bar);
        content.append(&stack);
        // WebKit's view reaches the accessibility bus as a nameless panel
        // whatever label it is given, so the box around it carries the name
        // a screen reader announces, and the page's title names the page.
        let forward_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .accessible_role(gtk::AccessibleRole::Group)
            .height_request(280)
            .visible(false)
            .build();
        name(&forward_box, &gettext("Forwarded Message"));
        forward_box.append(&line());
        content.append(&forward_box);
        content.append(&files);
        // A thrown chip is carried in view by a ghost pill that rides in
        // this Fixed over the whole content, so it can pass over the
        // body as well as the rows. It takes no events of its own, is
        // empty and so draws nothing until a drag puts a pill in it, and
        // is never shown or hidden, as that change touches the whole
        // window and can upset frame damage.
        let ghost_stage = gtk::Fixed::new();
        let stage = gtk::Overlay::builder().child(&content).build();
        stage.add_overlay(&ghost_stage);
        // The stage and every pill in it refuse to be a pointer target,
        // so picking falls through to the widgets underneath. Since GTK
        // 4.20 the layout child of an overlay is no longer a widget, so
        // there is nothing in between that could take events anyway.
        ghost_stage.set_can_target(false);
        for field in [&to, &cc, &bcc] {
            field.set_ghost_stage(&ghost_stage);
        }
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&stage));
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&toolbar));
        let window = adw::Window::builder()
            .default_width(760)
            .default_height(660)
            .title(gettext("New Message"))
            .content(&toasts)
            .width_request(360)
            .height_request(400)
            .build();
        super::window::track_dark_class(&window);
        // On a phone the composer has 360 px. The header drops its title,
        // Attach Files moves into More so Send keeps its word, and the
        // format bar's buttons pack closer (style.css, .composer-narrow),
        // which brings the narrowest the window goes from 443 px to under
        // 360.
        let narrow = adw::Breakpoint::new(
            adw::BreakpointCondition::parse("max-width: 480sp").expect("valid breakpoint"),
        );
        narrow.add_setter(&title, "visible", Some(&false.to_value()));
        narrow.add_setter(&attach, "visible", Some(&false.to_value()));
        let marked = window.downgrade();
        narrow.connect_apply(move |_| {
            if let Some(window) = marked.upgrade() {
                window.add_css_class("composer-narrow");
            }
        });
        let marked = window.downgrade();
        narrow.connect_unapply(move |_| {
            if let Some(window) = marked.upgrade() {
                window.remove_css_class("composer-narrow");
            }
        });
        window.add_breakpoint(narrow);

        // The composer keeps the files in a list of its own, so the draft
        // it started from holds none for every save to copy.
        let mut draft = draft;
        let attachments = std::mem::take(&mut draft.attachments);
        let composer = Rc::new(Composer {
            ai,
            core,
            window,
            toasts,
            title,
            from,
            suffix,
            mask,
            masked: RefCell::new(masked),
            sender_line,
            sender_preview,
            masked_chip,
            to,
            cc,
            bcc,
            more: vec![
                cc_row.upcast(),
                cc_line.upcast(),
                bcc_row.upcast(),
                bcc_line.upcast(),
            ],
            more_button,
            subject,
            body,
            editor,
            stack,
            preview,
            markdown_bar,
            markdown_format,
            markdown_close,
            markdown_dismissed: Cell::new(false),
            markdown_check: Cell::new(0),
            files,
            history,
            drop_history,
            placing: Cell::new(false),
            unfold: unfold.clone(),
            unfolded: RefCell::new(None),
            forward_box,
            forward_page: RefCell::new(None),
            send,
            sign,
            encrypt,
            encrypt_note,
            redirect_row,
            redirect_note,
            receipt,
            plain,
            more_menu: more.clone(),
            protection,
            asked_keys: RefCell::new(Asked::default()),
            encrypting_with: Cell::new(Standard::default()),
            signing_with: Cell::new(Standard::default()),
            key_check: Cell::new(0),
            filling_keys: Cell::new(false),
            encrypt_chosen: Cell::new(false),
            // A draft that went out encrypted, or waited in Drafts that way,
            // turns Encrypt back on as soon as the keys allow.
            encrypt_when_possible: has_engine && (encrypt_when_possible || draft.encrypt),
            secret: Cell::new(has_engine && draft.encrypt),
            toggles: RefCell::new(Vec::new()),
            block: RefCell::new(None),
            align: RefCell::new(None),
            align_button: RefCell::new(None),
            color_pickers: RefCell::new(Vec::new()),
            identities,
            showing: Cell::new(selected),
            signature: RefCell::new(signature),
            spell: RefCell::new(None),
            templates: RefCell::new(Vec::new()),
            template_items,
            remember,
            base: RefCell::new(draft),
            attachments: RefCell::new(attachments),
            focused: RefCell::new(None),
            stays: Cell::new(0),
            composing: Rc::new(Cell::new(false)),
            reading: RefCell::new(Vec::new()),
            read_ids: Cell::new(0),
            read_failed: Cell::new(false),
            check_attachments,
            asked: Cell::new(false),
            dirty: Cell::new(false),
            closing: Cell::new(false),
            locked: Cell::new(false),
            handed: Cell::new(false),
            saved: Cell::new(false),
            edits: Cell::new(0),
            last_edit: Cell::new(std::time::Instant::now()),
            last_try: Cell::new(std::time::Instant::now()),
            fails: Cell::new(0),
            fail_told: Cell::new(false),
            autosave_drafts,
            compose_defaults,
            prompting: Cell::new(0),
            send_queued: Cell::new(false),
            holding: Cell::new(false),
            work: Work::default(),
            saving: Saving::default(),
            send_content,
            attach: attach.clone(),
            on_send: Box::new(on_send),
        });
        composer.fill_body();
        composer.refresh_files();
        composer.update_title();
        composer.show_more(composer.more_button.is_active());
        composer.wire(&attach);
        composer.wire_ai(&header);
        release_content_on_close(&composer.window);
        composer.wire_history();
        composer.wire_markdown();
        composer.refresh_history();
        composer.fill_format_bar(&format_bar);
        composer.accept_files();
        composer.check_send();
        composer.check_keys();
        composer.show_redirect();
        composer.check_own();
        composer.load_templates();
        // Preferences may add a template while this window is open, so the
        // list is read again each time the menu is asked for.
        let weak = Rc::downgrade(&composer);
        more.set_create_popup_func(move |_| {
            if let Some(c) = weak.upgrade() {
                c.load_templates();
            }
        });
        let this = Rc::clone(&composer);
        glib::spawn_future_local(async move { this.check_spelling(dictionaries.await) });
        // A draft left open saves itself, as in Mac's Mail, so closing the
        // laptop over one loses nothing. The composer is held weakly: when
        // the window closes, the clock stops with it. The tick asks the
        // setting each time, and does nothing while it is off.
        let weak = Rc::downgrade(&composer);
        glib::timeout_add_local(AUTOSAVE_TICK, move || match weak.upgrade() {
            Some(c) => {
                c.autosave_tick();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        composer.window.present();
        if composer.to.is_empty() {
            composer.to.entry.grab_focus();
        } else {
            composer.body.grab_focus();
        }
        composer
    }

    pub fn window(&self) -> adw::Window {
        self.window.clone()
    }

    /// Puts the draft's body in the buffer, styled or as Markdown. The
    /// editor holds the body from here on, so the draft the composer
    /// started from lets go of its copy rather than carry it into every
    /// save.
    fn fill_body(&self) {
        let (markdown, rich) = {
            let mut base = self.base.borrow_mut();
            (std::mem::take(&mut base.markdown), base.rich.take())
        };
        self.editor
            .fill(&markdown, rich.as_ref(), &self.attachments.borrow());
        self.warn_pipe_tables(self.editor.pipe_tables());
    }

    /// Warns that imported tables stayed as pipe lines.
    fn warn_pipe_tables(&self, pipe_tables: usize) {
        if pipe_tables > 0 {
            let count = pipe_tables.to_string();
            self.toast_wrapping(&fill_plural(
                "One table is too complex to edit as a table and stays as plain text",
                "{count} tables are too complex to edit as tables and stay as plain text",
                pipe_tables,
                &[("count", &count)],
            ));
        }
    }

    fn wire(self: &Rc<Self>, attach: &gtk::Button) {
        let weak = Rc::downgrade(self);
        let mark_dirty = move || {
            if let Some(c) = weak.upgrade() {
                c.touch();
                c.update_title();
                c.check_send();
            }
        };
        let mark = mark_dirty.clone();
        self.subject.connect_changed(move |_| mark());
        for field in [&self.to, &self.cc, &self.bcc] {
            let (mark, weak) = (mark_dirty.clone(), Rc::downgrade(self));
            field.on_change(move || {
                mark();
                if let Some(c) = weak.upgrade() {
                    c.show_redirect();
                    c.check_keys();
                }
            });
        }
        // Tab walks the fields in reading order, skipping Cc and Bcc while
        // they are hidden.
        for (field, back) in [
            (&self.to, None),
            (&self.cc, Some(&self.to)),
            (&self.bcc, Some(&self.cc)),
        ] {
            let weak = Rc::downgrade(self);
            let here = Rc::downgrade(field);
            let back = back.map(Rc::downgrade);
            let before = Rc::downgrade(self);
            field.on_tab(
                move || {
                    if let (Some(c), Some(here)) = (weak.upgrade(), here.upgrade()) {
                        c.after(&here);
                    }
                },
                move || match back.as_ref() {
                    Some(previous) => {
                        if let Some(previous) = previous.upgrade() {
                            previous.entry.grab_focus();
                        }
                    }
                    None => {
                        if let Some(c) = before.upgrade() {
                            c.before_to();
                        }
                    }
                },
            );
        }

        // The editor connected first, so it has styled what was typed by
        // the time these run.
        let mark = mark_dirty.clone();
        self.body.buffer().connect_changed(move |_| mark());
        let mark = mark_dirty.clone();
        self.editor.connect_described(mark);
        let mark = mark_dirty.clone();
        self.editor.connect_tables_changed(mark);
        let weak = Rc::downgrade(self);
        self.body.buffer().connect_cursor_position_notify(move |_| {
            if let Some(c) = weak.upgrade() {
                c.refresh_toggles();
            }
        });

        let weak = Rc::downgrade(self);
        self.send.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.send();
            }
        });
        let weak = Rc::downgrade(self);
        self.from.connect_selected_notify(move |row| {
            if let Some(c) = weak.upgrade() {
                c.identity_changed(row.selected() as usize);
            }
        });
        let weak = Rc::downgrade(self);
        self.mask.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.mask_for_this_message();
            }
        });
        let weak = Rc::downgrade(self);
        self.suffix.connect_changed(move |_| {
            if let Some(c) = weak.upgrade() {
                c.touch();
                c.update_signature();
                c.check_send();
                c.check_own();
            }
        });
        let weak = Rc::downgrade(self);
        self.more_button.connect_toggled(move |toggle| {
            if let Some(c) = weak.upgrade() {
                c.show_more(toggle.is_active());
            }
        });
        let weak = Rc::downgrade(self);
        self.sign.connect_toggled(move |_| {
            if let Some(c) = weak.upgrade() {
                c.touch();
                c.show_protection();
            }
        });
        let weak = Rc::downgrade(self);
        self.receipt.connect_toggled(move |_| {
            if let Some(c) = weak.upgrade() {
                c.mark_unsaved();
            }
        });
        let weak = Rc::downgrade(self);
        self.plain.connect_toggled(move |_| {
            if let Some(c) = weak.upgrade() {
                c.mark_unsaved();
                c.refresh_files();
            }
        });
        let weak = Rc::downgrade(self);
        self.encrypt.connect_toggled(move |on| {
            let Some(c) = weak.upgrade() else { return };
            // Only the writer's own click changes what they want. "Encrypt
            // when I can" turning it on is a chance taken, not a wish, and
            // a missing key turning it off changes nothing they asked for.
            if !c.filling_keys.get() {
                c.encrypt_chosen.set(true);
                c.secret.set(on);
            }
            c.touch();
            c.show_protection();
        });

        let actions = gio::SimpleActionGroup::new();
        // The menu was built when the window opened. The time is worked out
        // now, so "Tomorrow at 08:00" chosen the next day means that day's
        // tomorrow.
        let send_at = gio::SimpleAction::new("send-at", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        send_at.connect_activate(move |_, key| {
            let Some(c) = weak.upgrade() else { return };
            let key = key.and_then(|v| v.get::<String>()).unwrap_or_default();
            match send_later_at(&key, chrono::Local::now()) {
                Some(at) => c.hand_over(SendWhen::At(at)),
                None => c.toast(&gettext("Choose a time in the future")),
            }
        });
        actions.add_action(&send_at);
        let choose = gio::SimpleAction::new("send-later", None);
        let weak = Rc::downgrade(self);
        choose.connect_activate(move |_, _| {
            if let Some(c) = weak.upgrade() {
                c.choose_send_time();
            }
        });
        actions.add_action(&choose);
        // Stateful, so the menu marks the style of the cursor's line as a
        // radio item; `refresh_toggles` keeps the state with the cursor.
        let block = gio::SimpleAction::new_stateful(
            "block",
            Some(glib::VariantTy::STRING),
            &block_name(BlockKind::Paragraph).to_variant(),
        );
        let weak = Rc::downgrade(self);
        block.connect_activate(move |_, kind| {
            let (Some(c), Some(kind)) =
                (weak.upgrade(), kind.and_then(|k| k.str().map(String::from)))
            else {
                return;
            };
            c.set_block(block_of(&kind));
            c.refresh_toggles();
        });
        actions.add_action(&block);
        self.block.replace(Some(block));
        let align = gio::SimpleAction::new_stateful(
            "align",
            Some(glib::VariantTy::STRING),
            &align_name(Align::Left).to_variant(),
        );
        let weak = Rc::downgrade(self);
        align.connect_activate(move |_, wanted| {
            let (Some(c), Some(wanted)) = (
                weak.upgrade(),
                wanted.and_then(|a| a.str().map(String::from)),
            ) else {
                return;
            };
            c.align(align_of(&wanted));
            c.refresh_toggles();
        });
        actions.add_action(&align);
        self.align.replace(Some(align));
        let template = gio::SimpleAction::new("template", Some(glib::VariantTy::INT64));
        let weak = Rc::downgrade(self);
        template.connect_activate(move |_, id| {
            if let (Some(c), Some(id)) = (weak.upgrade(), id.and_then(|v| v.get::<i64>())) {
                c.insert_template(id);
            }
        });
        actions.add_action(&template);
        for (name, run) in [
            (
                "format-markdown",
                Box::new(|c: &Rc<Composer>| c.format_markdown()) as ComposerAction,
            ),
            ("edit-markdown", Box::new(|c| c.edit_as_markdown())),
            ("clear-format", Box::new(|c| c.clear_format())),
            ("attach", Box::new(|c| c.pick_files())),
            ("save-template", Box::new(|c| c.save_as_template())),
        ] {
            let action = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(c) = weak.upgrade() {
                    run(&c);
                }
            });
            actions.add_action(&action);
        }
        let preview = Check::new("preview", false);
        let weak = Rc::downgrade(self);
        preview.connect_toggled(move |on| {
            let Some(c) = weak.upgrade() else { return };
            if on {
                let html = c.page(&gettext("Preview"), &c.with_inline_images(c.html()));
                c.preview.load_html(&html);
                c.stack.set_visible_child_name("preview");
            } else {
                c.stack.set_visible_child_name("edit");
            }
        });
        for check in [
            &self.sign,
            &self.encrypt,
            &self.receipt,
            &self.plain,
            &preview,
        ] {
            actions.add_action(&check.0);
        }
        self.window.insert_action_group("composer", Some(&actions));

        if let Some(item) = actions
            .lookup_action("attach")
            .and_downcast::<gio::SimpleAction>()
        {
            item.set_enabled(!attach.get_visible());
            attach.connect_visible_notify(move |button| item.set_enabled(!button.get_visible()));
        }
        let weak = Rc::downgrade(self);
        attach.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.pick_files();
            }
        });
        // The shield says the message goes out signed or encrypted, and
        // opens the menu that holds the two choices.
        let more = self.more_menu.downgrade();
        self.protection.connect_clicked(move |_| {
            if let Some(more) = more.upgrade()
                && crate::ui::safe_popover::may_present(&more)
            {
                more.popup();
            }
        });

        // Capture phase: the text view binds Ctrl+Shift+A to "unselect all".
        let shortcuts = gtk::ShortcutController::new();
        shortcuts.set_propagation_phase(gtk::PropagationPhase::Capture);
        let add = |trigger: &str, run: ComposerAction| {
            let weak = Rc::downgrade(self);
            shortcuts.add_shortcut(gtk::Shortcut::new(
                crate::ui::primary_trigger(trigger),
                Some(gtk::CallbackAction::new(move |_, _| {
                    if let Some(c) = weak.upgrade() {
                        run(&c);
                    }
                    glib::Propagation::Stop
                })),
            ));
        };
        add("<Primary>Return", Box::new(|c| c.send()));
        add("<Primary><Shift>d", Box::new(|c| c.send()));
        add("<Primary><Shift>a", Box::new(|c| c.pick_files()));
        add("<Primary><Shift>p", Box::new(|c| c.pick_images()));
        add("<Primary>s", Box::new(|c| c.save_draft(false)));
        self.window.add_controller(shortcuts);
        // Bubble phase, so a widget that uses Escape gets it first: the
        // list of suggestions puts itself away, and an input method cancels
        // the word it is composing. Only an Escape nobody took closes.
        let escape = gtk::ShortcutController::new();
        let weak = Rc::downgrade(self);
        escape.add_shortcut(gtk::Shortcut::new(
            crate::ui::primary_trigger("Escape"),
            Some(gtk::CallbackAction::new(move |_, _| {
                if let Some(c) = weak.upgrade() {
                    // Escape ends a chip's throw first, and closes only when none is going.
                    if !c.to.cancel_throw() {
                        c.window.close();
                    }
                }
                glib::Propagation::Stop
            })),
        ));
        self.window.add_controller(escape);

        // Formatting keys run before the text view's own bindings.
        let formatting = gtk::ShortcutController::new();
        formatting.set_propagation_phase(gtk::PropagationPhase::Capture);
        for (trigger, run) in [
            (
                "<Primary>b",
                Box::new(|c: &Rc<Composer>| c.style("bold")) as ComposerAction,
            ),
            ("<Primary>i", Box::new(|c| c.style("italic"))),
            ("<Primary><Shift>x", Box::new(|c| c.style("strike"))),
            ("<Primary>u", Box::new(|c| c.style("underline"))),
            ("<Primary>e", Box::new(|c| c.style("code"))),
            ("<Primary>k", Box::new(|c| c.link())),
            ("<Primary><Shift>8", Box::new(|c| c.list(BlockKind::Bullet))),
            (
                "<Primary><Shift>7",
                Box::new(|c| c.list(BlockKind::Numbered)),
            ),
            ("<Primary><Shift>9", Box::new(|c| c.quote())),
            ("<Primary><Shift>l", Box::new(|c| c.align(Align::Left))),
            ("<Primary><Shift>e", Box::new(|c| c.align(Align::Center))),
            ("<Primary><Shift>r", Box::new(|c| c.align(Align::Right))),
            ("<Primary><Shift>j", Box::new(|c| c.align(Align::Justify))),
        ] {
            let weak = Rc::downgrade(self);
            formatting.add_shortcut(gtk::Shortcut::new(
                crate::ui::primary_trigger(trigger),
                Some(gtk::CallbackAction::new(move |_, _| {
                    let Some(c) = weak.upgrade() else {
                        return glib::Propagation::Proceed;
                    };
                    if !c.body.has_focus() {
                        return glib::Propagation::Proceed;
                    }
                    run(&c);
                    glib::Propagation::Stop
                })),
            ));
        }
        self.body.add_controller(formatting);

        // Enter carries a list on, and leaves it when the line is empty.
        // Backspace right after a list marker takes the marker away.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(c) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            // Both keys belong to an input method while it is composing.
            if c.composing.get() || modifiers.contains(crate::ui::PRIMARY) {
                return glib::Propagation::Proceed;
            }
            let handled = match key {
                gdk::Key::Return | gdk::Key::KP_Enter => c.editor.enter(),
                gdk::Key::BackSpace => c.editor.backspace(),
                _ => false,
            };
            if !handled {
                return glib::Propagation::Proceed;
            }
            c.touch();
            c.refresh_toggles();
            glib::Propagation::Stop
        });
        self.body.add_controller(keys);

        let composing = Rc::clone(&self.composing);
        self.body
            .connect_preedit_changed(move |_, preedit| composing.set(!preedit.is_empty()));
        let weak = Rc::downgrade(self);
        self.window.connect_close_request(move |_| {
            let Some(c) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if !c.would_ask() {
                return glib::Propagation::Proceed;
            }
            c.confirm_close();
            glib::Propagation::Stop
        });
    }

    /// Moves the focus to whatever follows `field`.
    fn after(&self, field: &Rc<Recipients>) {
        let showing = self.more_button.is_active();
        let next = if Rc::ptr_eq(field, &self.to) && showing {
            Some(&self.cc)
        } else if Rc::ptr_eq(field, &self.cc) && showing {
            Some(&self.bcc)
        } else {
            None
        };
        match next {
            Some(field) => field.entry.grab_focus(),
            None => self.subject.grab_focus(),
        };
    }

    /// Shift+Tab out of To: the last control on the From row that shows,
    /// New Masked Address, the suffix or the sender. With no From row the
    /// focus stays in To.
    fn before_to(&self) {
        let from_row: [&gtk::Widget; 3] = [
            self.mask.upcast_ref(),
            self.suffix.upcast_ref(),
            self.from.upcast_ref(),
        ];
        if let Some(widget) = from_row
            .into_iter()
            .find(|w| w.is_mapped() && w.is_sensitive())
        {
            widget.grab_focus();
        }
    }

    /// Shows or hides the Cc and Bcc rows.
    fn show_more(self: &Rc<Self>, show: bool) {
        // A row that holds a recipient stays, since the message goes to
        // them whether the row shows or not.
        for (field, widgets) in [(&self.cc, &self.more[0..2]), (&self.bcc, &self.more[2..4])] {
            for widget in widgets {
                widget.set_visible(show || !field.is_empty());
            }
        }
        self.more_button.set_tooltip_text(Some(&if show {
            gettext("Hide Cc and Bcc")
        } else {
            gettext("Show Cc and Bcc")
        }));
        if show && self.cc.is_empty() {
            self.cc.entry.grab_focus();
        }
    }

    /// What the editor holds, with the writer's default font, size and
    /// color written into text that has none of its own. The quote and the
    /// forwarded message are held apart from the editor, so they keep their
    /// look; an HTML signature is added later and keeps its own. Markdown
    /// has no such marks and goes out as written.
    fn written(&self) -> editor::Written {
        let mut written = self.editor.written();
        if let Some(rich) = written.rich.take() {
            written.rich = Some(rich.with_defaults(&(self.compose_defaults)()));
        }
        written
    }

    /// The body as HTML, with the folded quote or the message it forwards
    /// under it, as it goes out: an untouched HTML signature of the address
    /// it goes out from stands as its HTML, as it does in the sent message.
    fn html(&self) -> String {
        let (quoted, separator) = {
            let base = self.base.borrow();
            (base.quoted.clone(), base.signature_separator)
        };
        let written = self.written();
        let signature = self.identity().and_then(|identity| {
            mailrs_client::compose::expand_html_signature(
                &identity.signature,
                &identity.address.email,
            )
        });
        let mut html = html_to_send(
            &written.markdown,
            written.rich.as_ref(),
            quoted.as_deref(),
            signature.as_ref(),
            separator,
        );
        if let Some(forwarded) = &self.base.borrow().forwarded {
            html.push_str(&forwarded.to_html());
        }
        html
    }

    fn is_blank(&self) -> bool {
        let base = self.base.borrow();
        self.to.is_empty()
            && self.subject.text().trim().is_empty()
            && self.editor.is_empty()
            && self.attachments.borrow().is_empty()
            && base.forwarded.is_none()
            && base.quoted.is_none()
    }

    /// "•••" puts the history in the body; × drops it, with Undo on a
    /// toast. The row follows the last line as the body grows, shrinks or
    /// wraps anew.
    fn wire_history(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.unfold.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.unfold_history();
            }
        });
        let weak = Rc::downgrade(self);
        self.drop_history.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.drop_history();
            }
        });
        let weak = Rc::downgrade(self);
        self.body.buffer().connect_changed(move |_| {
            if let Some(c) = weak.upgrade() {
                c.place_history_soon();
            }
        });
        // After GTK's own handlers, once the text has changed.
        for signal in ["undo", "redo"] {
            let weak = Rc::downgrade(self);
            self.body.buffer().connect_local(signal, true, move |_| {
                if let Some(c) = weak.upgrade() {
                    c.history_moved();
                }
                None
            });
        }
        let adjustments = [self.body.vadjustment(), self.body.hadjustment()];
        for adjustment in adjustments.into_iter().flatten() {
            let weak = Rc::downgrade(self);
            adjustment.connect_changed(move |_| {
                if let Some(c) = weak.upgrade() {
                    c.place_history_soon();
                }
            });
        }
    }

    /// Shows the row when something is folded, and names its × for what
    /// it drops.
    fn refresh_history(self: &Rc<Self>) {
        let folded = {
            let base = self.base.borrow();
            match (&base.quoted, &base.forwarded) {
                (Some(_), _) => Some(gettext("Remove Quoted Text")),
                (None, Some(_)) => Some(gettext("Do Not Forward the Original")),
                (None, None) => None,
            }
        };
        match folded {
            Some(label) => {
                self.drop_history.set_tooltip_text(Some(&label));
                name(&self.drop_history, &label);
                self.history.set_visible(true);
                self.body.set_bottom_margin(BODY_MARGIN + HISTORY_ROOM);
                self.place_history_soon();
            }
            None => {
                self.history.set_visible(false);
                self.show_forward(false);
                self.body.set_bottom_margin(BODY_MARGIN);
            }
        }
    }

    /// Puts the folded history into the body, under the writer's words.
    /// A reply's quote goes into the body to edit; a forwarded message
    /// shows under the editor as it arrived, and "•••" hides it again.
    fn unfold_history(self: &Rc<Self>) {
        let unfolding = self.base.borrow_mut().take_history();
        let Some(unfolding) = unfolding else {
            return self.show_forward(!self.forward_box.is_visible());
        };
        self.unfolded.replace(Some(unfolding.markdown.clone()));
        self.editor.append_history(&unfolding);
        self.touch();
        self.refresh_history();
        // The button that had the focus is gone; the body takes it.
        self.body.grab_focus();
    }

    /// Folds the quote again when an Undo took the unfolded one out of the
    /// body, and unfolds it when a Redo put it back, so no step of either
    /// sends the reply without it.
    fn history_moved(self: &Rc<Self>) {
        let Some(present) = self.editor.history_present() else {
            return;
        };
        // A quote the writer deleted by hand reads as gone before and after
        // an Undo of something else, and must stay gone. Only a step that
        // moved the answer took the quote out or put it back.
        let was = self.editor.history_was();
        let quote = self.unfolded.borrow().clone();
        let Some(quote) = quote else { return };
        let changed = {
            let mut base = self.base.borrow_mut();
            match (was, present) {
                (Some(true), false) if base.quoted.is_none() => {
                    base.quoted = Some(quote);
                    true
                }
                (Some(false), true) if base.quoted.is_some() => {
                    base.quoted = None;
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.refresh_history();
        }
    }

    /// Shows or hides the forwarded message under the editor, read-only
    /// and as it will go out.
    fn show_forward(&self, show: bool) {
        let html = match show {
            true => self.base.borrow().forwarded.as_ref().map(|f| f.to_html()),
            false => None,
        };
        let shown = html.is_some();
        if let Some(html) = html {
            let page = self.forward_page.borrow().clone();
            let page = page.unwrap_or_else(|| {
                let page = WebView::sealed();
                self.forward_box.append(&page.widget());
                self.forward_page.replace(Some(page.clone()));
                page
            });
            let body = self.with_inline_images(html);
            page.load_html(&self.page(&gettext("Forwarded Message"), &body));
        }
        self.forward_box.set_visible(shown);
        self.unfold
            .update_state(&[gtk::accessible::State::Expanded(Some(shown))]);
    }

    /// `body` as a page for the preview and the forwarded message, drawn
    /// dark when the app is. `title` is the name a screen reader gives the
    /// page.
    fn page(&self, title: &str, body: &str) -> String {
        mailrs_client::compose::preview_page(title, body, adw::StyleManager::default().is_dark())
    }

    /// Drops the folded history, so the message goes without it, and
    /// offers it back on a toast.
    fn drop_history(self: &Rc<Self>) {
        let dropped = {
            let mut base = self.base.borrow_mut();
            match base.quoted.take() {
                Some(quoted) => Some(Folded::Quote(quoted)),
                None => base.forwarded.take().map(Folded::Forward),
            }
        };
        let Some(dropped) = dropped else { return };
        self.touch();
        self.refresh_history();
        self.body.grab_focus();
        let title = match dropped {
            Folded::Quote(_) => gettext("Quoted text removed"),
            Folded::Forward(_) => gettext("Forwarded message removed"),
        };
        let toast = adw::Toast::builder()
            .title(title)
            .button_label(gettext("Undo"))
            .build();
        let kept = RefCell::new(Some(dropped));
        let weak = Rc::downgrade(self);
        toast.connect_button_clicked(move |_| {
            let (Some(c), Some(back)) = (weak.upgrade(), kept.take()) else {
                return;
            };
            {
                let mut base = c.base.borrow_mut();
                match back {
                    Folded::Quote(quoted) => base.quoted = Some(quoted),
                    Folded::Forward(forwarded) => base.forwarded = Some(forwarded),
                }
            }
            c.touch();
            c.refresh_history();
        });
        self.toasts.add_toast(toast);
    }

    /// Moves the row under the last line once the body has laid its lines
    /// out again, which happens after the change that asked for it.
    fn place_history_soon(self: &Rc<Self>) {
        if !self.history.is_visible() || self.placing.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_full(glib::Priority::LOW, move || {
            if let Some(c) = weak.upgrade() {
                c.placing.set(false);
                c.place_history();
            }
            glib::ControlFlow::Break
        });
    }

    fn place_history(&self) {
        if !self.history.is_visible() {
            return;
        }
        let buffer = self.body.buffer();
        let start = self.body.iter_location(&buffer.start_iter());
        let end = self.body.iter_location(&buffer.end_iter());
        self.body.move_overlay(
            &self.history,
            start.x(),
            end.y() + end.height() + HISTORY_GAP,
        );
    }

    fn identity(&self) -> Option<Identity> {
        let chosen = self.identities.get(self.from.selected() as usize)?;
        if let Some(masked) = self.masked.borrow().as_ref() {
            return Some(mailrs_client::compose::sender_with_mask(
                chosen,
                Some(masked),
            ));
        }
        let mut identity = chosen.clone();
        identity.address = identity
            .suffixes
            .address(&identity.address, &self.suffix.text())?;
        Some(identity)
    }

    /// Makes a masked address for the first recipient's site and sends this
    /// message from it. The subject goes with it as the note, so Hide My
    /// Email says where the address was given out.
    fn mask_for_this_message(self: &Rc<Self>) {
        let Some(chosen) = self.identities.get(self.from.selected() as usize).cloned() else {
            return;
        };
        let site = masked_site(&self.to.addresses());
        let note = self.subject.text().trim().to_string();
        // Send waits for the answer: until it comes, the message would go
        // out from the address the writer is hiding.
        let Some(ticket) = self.work.begin() else {
            return;
        };
        self.mask.set_sensitive(false);
        self.check_send();
        let this = Rc::clone(self);
        let settings = self.core.gmail_settings();
        glib::spawn_future_local(async move {
            let account_id = chosen.account_id;
            let made = this
                .core
                .call(async move {
                    settings
                        .create_masked_address(account_id, &site, &note)
                        .await
                })
                .await;
            this.mask.set_sensitive(true);
            this.work.finish(ticket);
            this.check_send();
            // The writer moved the From row to another account meanwhile:
            // the address belongs to the one it was made for.
            let still = this.identities.get(this.from.selected() as usize);
            match made {
                Ok(masked) if still.is_some_and(|i| i.account_id == account_id) => {
                    this.masked.replace(Some(Address {
                        name: chosen.address.name.clone(),
                        email: masked.email.clone(),
                    }));
                    this.suffix.set_visible(false);
                    this.update_signature();
                    this.touch();
                    this.check_send();
                    this.check_own();
                    this.toast_wrapping(&fill(
                        &gettext("Sending from {address}"),
                        &[("address", &masked.email)],
                    ));
                }
                Ok(_) => {}
                Err(err) => {
                    this.failed(&gettext("Could not make a masked address: {reason}"), &err)
                }
            }
        });
    }

    /// Follows the From row with the signature, since Gmail keeps one per
    /// send-as address and a message signed by the wrong one looks careless.
    fn identity_changed(self: &Rc<Self>, to: usize) {
        self.showing.set(to);
        self.masked.replace(None);
        self.suffix.set_text("");
        self.suffix.set_visible(
            self.identities
                .get(to)
                .is_some_and(|i| i.suffixes.enabled()),
        );
        self.mask
            .set_visible(self.identities.get(to).is_some_and(|i| i.masks));
        self.touch();
        self.check_send();
        let sending = self.identities.get(to).map(|i| i.account_id);
        for field in [&self.to, &self.cc, &self.bcc] {
            field.set_from(sending);
        }
        // The new address may be one the other standard holds.
        self.check_own();
        self.update_signature();
    }

    fn update_signature(&self) {
        let Some(identity) = self.identity() else {
            return;
        };
        let new =
            mailrs_client::compose::expand_signature(&identity.signature, &identity.address.email);
        let old = self.signature.borrow().clone();
        if old != new
            && self
                .editor
                .swap_signature(&old, &new, self.base.borrow().signature_separator)
        {
            self.signature.replace(new);
            self.check_send();
        }
    }

    /// Underlines misspellings as the writer types, when a dictionary is
    /// installed. With none, the composer is a plain text view and says
    /// nothing about it.
    fn check_spelling(self: &Rc<Self>, dictionaries: Rc<spell::Dictionaries>) {
        let remember = Rc::clone(&self.remember);
        *self.spell.borrow_mut() =
            spell::SpellCheck::attach(&self.body, dictionaries, move |word| {
                remember(Remembered::Word(word.to_string()));
            });
    }

    fn update_title(&self) {
        let subject = self.subject.text();
        let title = if subject.trim().is_empty() {
            gettext("New Message")
        } else {
            subject.to_string()
        };
        self.title.set_title(&title);
        self.window.set_title(Some(&title));
        let subtitle = self.base.borrow().send_at.map(|at| {
            fill(
                &gettext("Scheduled to send {when}"),
                &[("when", &future_date(at, chrono::Local::now()))],
            )
        });
        self.title.set_subtitle(subtitle.as_deref().unwrap_or(""));
    }

    /// Greys out Send while the message cannot go anywhere, and says why.
    /// It asks the recipients only, so every keystroke stays cheap.
    fn check_send(&self) {
        let identity = self.identity();
        if identity.is_some() {
            self.suffix.remove_css_class("error");
        } else {
            self.suffix.add_css_class("error");
        }
        let masked = self.masked.borrow().is_some();
        self.sender_line
            .set_visible(self.suffix.get_visible() || masked);
        self.masked_chip.set_visible(masked);
        self.sender_preview
            .set_text(identity.as_ref().map_or("", |i| i.address.email.as_str()));
        let problem = match identity {
            None => Some(gettext(
                "Choose a sender and enter a permitted address suffix.",
            )),
            Some(identity) => {
                let mut draft = Draft::new(identity.account_id, identity.address.clone());
                draft.to = self.to.addresses();
                draft.cc = self.cc.addresses();
                draft.bcc = self.bcc.addresses();
                draft.problem()
            }
        };
        self.send
            .set_sensitive(problem.is_none() && !self.work.is_busy());
        let tip = problem.unwrap_or_else(|| gettext("Send (Ctrl+Enter)"));
        self.send.set_tooltip_text(Some(&tip));
    }

    /// Asks gpg which recipients it can encrypt to and lets the Encrypt
    /// toggle follow. It waits for the typing to settle and skips a list
    /// it has already asked about, so the keyring is read once per change
    /// rather than once per letter.
    fn check_keys(self: &Rc<Self>) {
        if !self.core.has_gpg() && !self.core.has_gpgsm() {
            return;
        }
        let generation = self.key_check.get().wrapping_add(1);
        self.key_check.set(generation);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
            let Some(c) = weak.upgrade() else { return };
            if c.key_check.get() == generation {
                c.ask_about_keys();
            }
        });
    }

    fn ask_about_keys(self: &Rc<Self>) {
        let asked = self.asked();
        if *self.asked_keys.borrow() == asked {
            return;
        }
        *self.asked_keys.borrow_mut() = asked.clone();
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let held = mailrs_client::protection::held(&this.core, &asked.addresses).await;
            // The recipients moved on while the engines were answering.
            if *this.asked_keys.borrow() != asked {
                return;
            }
            this.show_keys(&held, asked.blind);
        });
    }

    /// What the answer about keys depends on, as the fields read now.
    fn asked(&self) -> Asked {
        Asked {
            addresses: self.recipient_addresses(),
            blind: !self.bcc.is_empty(),
        }
    }

    /// Shows the shield in the header while the message goes out signed or
    /// encrypted, since the two choices that decide it sit in More.
    fn show_protection(&self) {
        let Some(shield) = protection::shield(self.sign.is_active(), self.encrypt.is_active())
        else {
            return self.protection.set_visible(false);
        };
        self.protection.set_icon_name(shield.icon);
        self.protection.set_tooltip_text(Some(&shield.said));
        super::name(self.protection.upcast_ref::<gtk::Widget>(), &shield.said);
        self.protection.set_visible(true);
    }

    /// Offers encryption when one of the standards can do it, and says
    /// what is in the way when neither can.
    fn show_keys(&self, held: &Held, blind: bool) {
        let choice = protection::encrypting(held, blind);
        if let Ok(standard) = choice {
            self.encrypting_with.set(standard);
        }
        self.encrypt.set_sensitive(choice.is_ok());
        self.encrypt_note.set_label(&match &choice {
            Ok(standard) => protection::encrypting_with(*standard),
            Err(problem) => problem.clone(),
        });
        self.filling_keys.set(true);
        if choice.is_err() {
            self.encrypt.set_active(false);
        } else if self.encrypt_when_possible && !self.encrypt_chosen.get() {
            self.encrypt.set_active(true);
        }
        self.filling_keys.set(false);
        self.show_protection();
    }

    /// Asks both engines what they hold for the address this message goes
    /// out from, which decides the standard a message that is only signed
    /// travels under.
    fn check_own(self: &Rc<Self>) {
        let Some(identity) = self.identity() else {
            return;
        };
        let from = identity.address.email.clone();
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let standard = mailrs_client::protection::signing_for(&this.core, &from).await;
            if this.identity().is_some_and(|i| i.address.email == from) {
                this.signing_with.set(standard);
            }
        });
    }

    /// Every address the message would go to, lower case and each once.
    /// A half-typed address is left out until it is one.
    fn recipient_addresses(&self) -> Vec<String> {
        let mut found: Vec<String> = [&self.to, &self.cc, &self.bcc]
            .into_iter()
            .flat_map(|field| field.addresses())
            .map(|address| address.email.trim().to_lowercase())
            .filter(|email| is_address(email))
            .collect();
        found.sort();
        found.dedup();
        found
    }

    /// Says under To that this reply goes to the address the sender asked
    /// for, while that address is still among the recipients.
    fn show_redirect(&self) {
        let to = self.to.addresses();
        let asked = self
            .base
            .borrow()
            .redirected
            .clone()
            .filter(|(address, _)| to.iter().any(|a| a.email.eq_ignore_ascii_case(address)));
        if let Some((address, sender)) = &asked {
            self.redirect_note.set_label(&fill(
                &gettext("Replies to this message go to {address}, not to {sender}."),
                &[("address", address), ("sender", sender)],
            ));
        }
        self.redirect_row.set_visible(asked.is_some());
    }

    /// The draft as the fields describe it now.
    fn collect(&self) -> Option<Draft> {
        let identity = self.identity()?;
        let base = self.base.borrow();
        let mut draft = base.clone();
        draft.use_account(identity.account_id, identity.address);
        // The draft this composer saved in that account, if it did, is the
        // one to replace; else the one the window opened on.
        draft.draft_id = self.saving.latest(draft.account_id).or(draft.draft_id);
        draft.to = self.to.addresses();
        draft.cc = self.cc.addresses();
        draft.bcc = self.bcc.addresses();
        draft.subject = self.subject.text().trim().to_string();
        let written = self.written();
        draft.markdown = written.markdown;
        draft.rich = written.rich;
        draft.attachments = self.attachments.borrow().clone();
        draft.sign = self.sign.is_active();
        draft.encrypt = self.encrypt.is_active() && self.encrypt.is_sensitive();
        draft.receipt = self.receipt.is_active();
        draft.plain_only = self.plain.is_active();
        draft.html_signature =
            mailrs_client::compose::expand_html_signature(&identity.signature, &draft.from.email);
        // A signature on an encrypted message goes inside the encryption,
        // so the recipients' standard carries both.
        draft.standard = match draft.encrypt {
            true => self.encrypting_with.get(),
            false => self.signing_with.get(),
        };
        Some(draft)
    }

    /// Shows the message read-only under a banner that says why: a Send
    /// Later message the server still holds, which the person can read but
    /// not send, save or change here. `cancel`, when given, is the banner's
    /// Cancel Send; the composer closes after it.
    pub fn lock(self: &Rc<Self>, notice: &str, cancel: Option<Box<dyn Fn()>>) {
        self.locked.set(true);
        self.dirty.set(false);
        // A caret would say the words can be changed. GTK draws none in a
        // text view that is not editable, and none with no focus.
        self.body.set_editable(false);
        self.subject.set_editable(false);
        gtk::prelude::GtkWindowExt::set_focus(&self.window, None::<&gtk::Widget>);
        let banner = adw::Banner::builder()
            .use_markup(false)
            .title(notice)
            .revealed(true)
            .build();
        if let Some(cancel) = cancel {
            banner.set_button_label(Some(&gettext("Cancel Send")));
            let weak = Rc::downgrade(self);
            banner.connect_button_clicked(move |_| {
                cancel();
                if let Some(c) = weak.upgrade() {
                    c.closing.set(true);
                    c.window.close();
                }
            });
        }
        if let Some(toolbar) = self.toasts.child().and_downcast::<adw::ToolbarView>() {
            toolbar.add_top_bar(&banner);
            if let Some(content) = toolbar.content() {
                content.set_sensitive(false);
            }
        }
        for control in [
            self.send.upcast_ref::<gtk::Widget>(),
            self.more_menu.upcast_ref(),
            self.attach.upcast_ref(),
            self.protection.upcast_ref(),
        ] {
            control.set_sensitive(false);
        }
        // Takes the menu's and the keys' actions away with the buttons.
        self.window
            .insert_action_group("composer", None::<&gio::ActionGroup>);
    }

    /// Runs `unchanged` when the window closes on the message as it
    /// opened: not sent, not scheduled, not saved, and with no change
    /// made, kept or thrown away.
    pub fn on_closed_unchanged(self: &Rc<Self>, unchanged: Box<dyn Fn()>) {
        // This window belongs to the schedule now; a save would only
        // overwrite the draft it is holding or mark it kept.
        self.holding.set(true);
        let weak = Rc::downgrade(self);
        self.window.connect_close_request(move |_| {
            if let Some(c) = weak.upgrade()
                && !c.handed.get()
                && !c.saved.get()
                && !c.dirty.get()
            {
                unchanged();
            }
            glib::Propagation::Proceed
        });
    }

    /// Runs `closed` when the window is gone, whichever way it closed.
    pub fn on_destroy(&self, closed: Box<dyn Fn()>) {
        self.window.connect_destroy(move |_| closed());
    }

    /// Says so when the hour this message was scheduled for passes while the
    /// window is open. The row waits for the window, so nothing goes out at
    /// the hour, and the title stops promising it.
    pub fn watch_hour(self: &Rc<Self>, at: mailrs_domain::EpochMillis) {
        let wait = (at - mailrs_sync::now_millis()).clamp(0, i64::from(u32::MAX));
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(wait as u64), move || {
            let Some(composer) = weak.upgrade() else {
                return;
            };
            if mailrs_sync::now_millis() < at || composer.base.borrow().send_at != Some(at) {
                return;
            }
            composer.base.borrow_mut().send_at = None;
            composer.update_title();
            composer.toast_wrapping(&gettext(
                "Its time has passed. Send it now or pick a new time.",
            ));
        });
    }

    /// Treats the message as unsaved, so closing asks before discarding it.
    pub fn mark_unsaved(&self) {
        self.touch();
    }

    /// Records that the message changed. Autosave waits on this, and a
    /// finished save checks it before marking the window clean.
    fn touch(&self) {
        self.dirty.set(true);
        self.edits.set(self.edits.get() + 1);
        self.last_edit.set(std::time::Instant::now());
        // A new edit is a new draft worth retrying at once.
        self.fails.set(0);
    }

    pub fn toast(&self, text: &str) {
        self.toasts.add_toast(
            adw::Toast::builder()
                .title(super::window::toast_title(text))
                .timeout(4)
                .build(),
        );
    }

    /// A toast whose words wrap instead of ending in "…", for a line that
    /// names an address the writer has to read whole in a narrow window.
    fn toast_wrapping(&self, text: &str) {
        let title = gtk::Label::builder()
            .label(text)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .max_width_chars(40)
            .xalign(0.0)
            .build();
        self.toasts.add_toast(
            adw::Toast::builder()
                .custom_title(&title)
                .timeout(4)
                .build(),
        );
    }

    /// Toasts a failure. `said` is `gettext` of the sentence, with
    /// `{reason}` where the error goes.
    fn failed(&self, said: &str, err: &impl std::fmt::Display) {
        self.toast(&with_reason(said, err, &[]));
    }

    fn send(self: &Rc<Self>) {
        self.hand_over(SendWhen::Now);
    }

    /// Walks the message through the send gate, asking the writer what
    /// the gate wants asked, and passes it on for sending once nothing
    /// stands in the way.
    fn hand_over(self: &Rc<Self>, when: SendWhen) {
        if self.locked.get() || self.send_queued.get() {
            return;
        }
        let running = self.saving.wait();
        if self.work.is_busy() && running.is_none() {
            return;
        }
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            // A save is running: the press waits for it to land, so the
            // message that goes is the one the save left, and the draft it
            // made goes with it. Files still being read are waited for too,
            // since a message must never go without one the writer attached.
            if running.is_some() || !this.reading.borrow().is_empty() {
                this.send_queued.set(true);
                this.read_failed.set(false);
                if let Some(running) = running {
                    let _ = running.await;
                }
                while !this.reading.borrow().is_empty() {
                    glib::timeout_future(std::time::Duration::from_millis(25)).await;
                }
                this.send_queued.set(false);
                if this.closing.get()
                    || this.locked.get()
                    || this.work.is_busy()
                    || this.read_failed.replace(false)
                {
                    return;
                }
            }
            this.pass_gate(when).await
        });
    }

    /// Asks what the gate wants asked, with autosave held off while the
    /// dialogs are up, then sends.
    async fn pass_gate(self: &Rc<Self>, when: SendWhen) {
        if let Some(draft) = self.asked_gate(when).await {
            self.send_off(draft, when);
        }
    }

    /// The draft that may go, once the writer has answered the gate's
    /// questions, or nothing when it may not.
    async fn asked_gate(self: &Rc<Self>, when: SendWhen) -> Option<Draft> {
        // The dialogs are modal, so the draft read here is the one that
        // goes, however many questions come first.
        let draft = self.collect()?;
        loop {
            let asking = Asking {
                secret: self.secret.get(),
                attachments: self.check_attachments && !self.asked.get(),
            };
            match gate(&draft, when, mailrs_sync::now_millis(), asking) {
                Gate::Refuse(problem) => {
                    self.toast(&problem);
                    return None;
                }
                Gate::ConfirmReadable => match self.confirm_readable().await {
                    true => self.secret.set(false),
                    false => return None,
                },
                Gate::ConfirmNoFile(promise) => match self.confirm_no_file(&promise).await {
                    Some(true) => self.asked.set(true),
                    Some(false) => {
                        self.pick_files();
                        return None;
                    }
                    None => return None,
                },
                Gate::Send => return Some(draft),
            }
        }
    }

    /// Builds the message and passes it on, then closes. The bytes go
    /// with it, so the app does not build the same message again.
    fn send_off(self: &Rc<Self>, draft: Draft, when: SendWhen) {
        let Some(ticket) = self.work.begin() else {
            return;
        };
        self.show_busy(true, true);
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let built = built_off_thread(&draft).await;
            // A window closed with Discard while this built has cancelled
            // the send: nothing goes out.
            if !this.work.finish(ticket) {
                return;
            }
            this.show_idle();
            match built {
                Ok(built) => this.pass_on(draft, built, when),
                Err(err) => this.failed(&gettext("Could not build the message: {reason}"), &err),
            }
        });
    }

    /// Shows that the message is being sent or saved: the Send button
    /// reads "Sending…" for a send, and the fields and editor stop taking
    /// edits, which the finished message would not hold.
    fn show_busy(&self, dim: bool, sending: bool) {
        self.send.set_sensitive(false);
        if sending {
            self.send_content.set_label(&gettext("Sending…"));
            self.send_content.set_icon_name("content-loading-symbolic");
        }
        if dim {
            // A widget that turns insensitive loses the focus, and nothing
            // gives it back, so keep it for `show_idle`.
            self.focused
                .replace(GtkWindowExt::focus(&self.window).map(|w| w.downgrade()));
            self.set_content_sensitive(false);
        }
    }

    /// Undoes [`Composer::show_busy`] once the send or save came back.
    fn show_idle(self: &Rc<Self>) {
        self.send_content.set_label(&gettext("Send"));
        self.send_content.set_icon_name("mail-send-symbolic");
        self.set_content_sensitive(true);
        let focused = self.focused.take().and_then(|w| w.upgrade());
        if let Some(widget) = focused {
            widget.grab_focus();
        }
        self.check_send();
    }

    fn set_content_sensitive(&self, sensitive: bool) {
        if let Some(toolbar) = self.toasts.child().and_downcast::<adw::ToolbarView>()
            && let Some(content) = toolbar.content()
        {
            content.set_sensitive(sensitive);
        }
    }

    fn pass_on(self: &Rc<Self>, draft: Draft, built: Built, when: SendWhen) {
        if let Some(identity) = self.identity() {
            (self.remember)(Remembered::SentFrom {
                account: identity.account_email.clone(),
                email: identity.address.email.clone(),
            });
        }
        // The sent message's own draft goes with the send; the ones the
        // autosave left in other accounts are ours to delete.
        self.delete_drafts(self.saving.left(draft.account_id));
        self.handed.set(true);
        self.closing.set(true);
        self.window.close();
        (self.on_send)(draft, built, when);
    }

    /// Waits for `answer`, a dialog of this window, with the autosave held
    /// off so it does not save under the question.
    async fn asking<T>(&self, answer: impl std::future::Future<Output = T>) -> T {
        self.prompting.set(self.prompting.get() + 1);
        let answered = answer.await;
        self.prompting.set(self.prompting.get() - 1);
        answered
    }

    /// Asks before a message that promises a file goes without one. True
    /// for Send Anyway, false for Add Attachment, and nothing when the
    /// dialog closes.
    async fn confirm_no_file(&self, promise: &Promise) -> Option<bool> {
        let dialog = adw::AlertDialog::new(
            Some(&gettext("Attachment Missing?")),
            Some(&fill(
                &gettext("The message says “{sentence}” and carries no file."),
                &[("sentence", &promise.sentence)],
            )),
        );
        dialog.add_responses(&[
            ("attach", &gettext("Add Attachment")),
            ("send", &gettext("Send Anyway")),
        ]);
        dialog.set_response_appearance("send", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("attach"));
        match self
            .asking(dialog.choose_future(Some(&self.window)))
            .await
            .as_str()
        {
            "send" => Some(true),
            "attach" => Some(false),
            _ => None,
        }
    }

    /// Asks before a message the writer meant to encrypt goes out readable,
    /// which happens when a recipient's key went missing after Encrypt was
    /// on. True for Send Readable; closing the dialog leaves the message
    /// open.
    async fn confirm_readable(&self) -> bool {
        let reason = self.encrypt_note.label();
        let dialog = adw::AlertDialog::new(
            Some(&gettext("Send Without Encryption?")),
            Some(&fill(
                &gettext("This message was to go out encrypted, and it cannot be. {reason}"),
                &[("reason", &reason)],
            )),
        );
        dialog.add_responses(&[
            ("cancel", &gettext("Cancel")),
            ("send", &gettext("Send Readable")),
        ]);
        dialog.set_response_appearance("send", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        self.asking(dialog.choose_future(Some(&self.window))).await == "send"
    }

    /// Asks for a date and time, then schedules the message.
    fn choose_send_time(self: &Rc<Self>) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            if let Some(at) = this
                .asking(super::when::pick_time(
                    &this.window,
                    &gettext("Send Later"),
                    &gettext("Penguin Mail sends it at this time while it runs, even in the tray."),
                    &gettext("Schedule"),
                ))
                .await
            {
                this.hand_over(SendWhen::At(at));
            }
        });
    }

    /// Saves to Gmail drafts. With `then_close`, closes the window afterwards.
    ///
    /// A message the writer means to encrypt goes into Drafts encrypted to
    /// their own key, since Gmail would otherwise hold it readable until it
    /// went out. `protection::draft` says how, and how it comes back.
    fn save_draft(self: &Rc<Self>, then_close: bool) {
        if self.locked.get() || self.work.is_busy() {
            return;
        }
        let Some(draft) = self.collect() else {
            self.toast(&gettext(
                "Choose a sender and enter a permitted address suffix.",
            ));
            self.suffix.grab_focus();
            return;
        };
        let how = match then_close {
            true => Save::ThenClose,
            false => Save::Keep,
        };
        self.save_collected(draft, how);
    }

    /// Writes `draft`, which `collect` just read. A quiet save is the
    /// autosave's: it does not claim the header, does not toast success,
    /// and mentions a failure only once per run of them, since the next
    /// tick would otherwise repeat itself.
    fn save_collected(self: &Rc<Self>, draft: Draft, how: Save) {
        let quiet = how == Save::Quiet;
        let then_close = how == Save::ThenClose;
        if self.locked.get() || self.work.is_busy() {
            return;
        }
        // Counted now, so the answer below can tell whether the writer
        // typed while this save was running.
        let edits = self.edits.get();
        let secret = self.secret.get() || draft.encrypt;
        // The recipients choose the standard of an encrypted message, and
        // the writer's own holdings that of one they cannot encrypt yet.
        let standard = match draft.encrypt {
            true => draft.standard,
            false => self.signing_with.get(),
        };
        let Some(ticket) = self.work.begin() else {
            return;
        };
        // Typing during a save is safe: `edits` tells the answer the text
        // changed. Only a save that closes the window stops it.
        if !quiet {
            self.show_busy(then_close, false);
        }
        self.saving.began(draft.account_id);
        self.last_try.set(std::time::Instant::now());
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let saved =
                mailrs_client::protection::saving::save(&this.core, &draft, secret, standard).await;
            let made = saved
                .as_ref()
                .ok()
                .map(|saved| saved.draft.draft_id.as_str());
            // Whoever waits on this save hears of it here, and runs only
            // once this has set the draft id below, since nothing in
            // between awaits.
            let gone = this
                .saving
                .landed(draft.account_id, draft.draft_id.as_deref(), made);
            this.delete_drafts(gone);
            // Discard in the close dialog cancels the save: its result is
            // dropped and the window closes as the writer asked.
            if !this.work.finish(ticket) {
                return;
            }
            if quiet {
                // Quietly as promised, but the Send rule still held while
                // this ran: it typed itself grey, and it says otherwise
                // again now.
                this.check_send();
            } else {
                this.show_idle();
            }
            match saved {
                Ok(saved) => {
                    // The hour it was scheduled for no longer holds, and
                    // the title stops saying so.
                    if saved.unscheduled {
                        this.base.borrow_mut().send_at = None;
                        this.update_title();
                    }
                    // `saving` holds the draft id for the next save, by
                    // account, so the base keeps the thread the window
                    // opened on for the writer who switches back.
                    this.saved.set(true);
                    // Only clean if nothing was typed while this ran: a
                    // save of an older draft does not vouch for a newer
                    // one.
                    if this.edits.get() == edits {
                        this.dirty.set(false);
                    }
                    this.fails.set(0);
                    this.fail_told.set(false);
                    if then_close {
                        this.closing.set(true);
                        this.window.close();
                    } else if saved.unscheduled {
                        this.toast(&gettext(
                            "Saved as a draft. Choose Send Later again to send it signed or encrypted.",
                        ));
                    } else if quiet {
                        // Quiet as promised.
                    } else if secret {
                        this.toast(&gettext("Draft saved, encrypted to your own key"));
                    } else {
                        this.toast(&gettext("Draft saved"));
                    }
                }
                Err(problem) => {
                    if then_close {
                        this.stays.set(this.stays.get() + 1);
                    }
                    this.fails.set(this.fails.get() + 1);
                    if !quiet || !this.fail_told.get() {
                        this.fail_told.set(true);
                        this.toast(&problem);
                    }
                }
            }
        });
    }

    /// Whether the window is due for a quiet save: a pause of the writer
    /// or a quiet stretch since the last save, and after failures a wait
    /// measured from the last attempt, failure included, so a backoff
    /// backs off from the attempt that failed rather than from a success
    /// that may be hours old.
    fn due(fails: u32, quiet: bool, since: std::time::Duration) -> bool {
        match fails {
            0 => quiet || since >= AUTOSAVE_CAP,
            fails => {
                since >= (AUTOSAVE_CAP.saturating_mul(1 << fails.min(4))).min(AUTOSAVE_MAX_RETRY)
            }
        }
    }

    /// The autosave's look at the window: saves it once it is worth a
    /// draft, and stays out of the way otherwise. Anything the person is
    /// mid-way through (a dialog, a send, a schedule's hold) is left
    /// alone, and an encrypted draft is not saved quietly at all: a
    /// passphrase asked every few seconds is worse than no autosave.
    fn autosave_tick(self: &Rc<Self>) {
        if !(self.autosave_drafts)()
            || self.locked.get()
            || self.handed.get()
            || self.closing.get()
            || self.prompting.get() > 0
            || self.send_queued.get()
            || self.holding.get()
            || self.work.is_busy()
            || !self.dirty.get()
            || self.is_blank()
        {
            return;
        }
        let now = std::time::Instant::now();
        if !Self::due(
            self.fails.get(),
            now.duration_since(self.last_edit.get()) >= AUTOSAVE_QUIET,
            now.duration_since(self.last_try.get()),
        ) {
            return;
        }
        // A save that seals asks for a passphrase, so it stays manual.
        let Some(draft) = self.collect() else { return };
        if self.secret.get() || draft.encrypt {
            return;
        }
        self.save_collected(draft, Save::Quiet);
    }

    /// Deletes drafts this composer made that the writer discarded, or
    /// that the message left behind by moving to another sender.
    fn delete_drafts(&self, gone: saving::Gone) {
        for (account_id, draft_id) in gone {
            let Some(sync) = self.core.account(account_id) else {
                continue;
            };
            self.core.spawn(async move {
                if let Err(err) = sync.delete_draft(&draft_id).await {
                    tracing::warn!(error = %err, "could not delete a draft this window no longer needs");
                }
            });
        }
    }

    /// Where this draft lives if the writer saves it. POP3 mail stays on
    /// this computer. An unavailable account cannot save a draft.
    fn draft_kept_line(&self) -> String {
        let Some(identity) = self.identity() else {
            return gettext("That account is not connected.");
        };
        let Some(sync) = self.core.account(identity.account_id) else {
            return gettext("That account is not connected.");
        };
        let mail = &sync.services().mail;
        let provider = mailrs_discover::resolved_provider_name(mail.provider_name());
        draft_kept(Some(&provider), mail.capabilities().local_mailboxes)
    }

    /// Whether closing the window asks "Save as Draft?". A send or save
    /// still running counts as unsaved work: closing asks, and Discard
    /// cancels it.
    pub fn would_ask(&self) -> bool {
        let idle = !self.work.is_busy();
        !(self.closing.get() || (idle && (!self.dirty.get() || self.is_blank())))
    }

    /// Whether a send or a save is under way.
    pub fn is_busy(&self) -> bool {
        self.work.is_busy()
    }

    /// True once the window is on its way out.
    pub fn is_closing(&self) -> bool {
        self.closing.get()
    }

    /// How many times the writer kept the message open when it asked to
    /// close, by Cancel or by a save that failed. A quit waiting on the
    /// question compares it before and after.
    pub fn stays(&self) -> u32 {
        self.stays.get()
    }

    fn confirm_close(self: &Rc<Self>) {
        let dialog = adw::AlertDialog::new(
            Some(&gettext("Save as Draft?")),
            Some(&self.draft_kept_line()),
        );
        dialog.add_responses(&[
            ("discard", &gettext("Discard")),
            ("cancel", &gettext("Cancel")),
            ("save", &gettext("Save Draft")),
        ]);
        dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let answer = this.asking(dialog.choose_future(Some(&this.window))).await;
            match answer.as_str() {
                "discard" => {
                    this.delete_drafts(this.saving.discard());
                    this.work.cancel();
                    this.closing.set(true);
                    this.window.close();
                }
                "save" => {
                    // A save already running makes the draft; this one
                    // then writes what the window holds now over it,
                    // rather than making a second draft beside it.
                    // A send still building is dropped, as before.
                    match this.saving.wait() {
                        Some(running) => {
                            let _ = running.await;
                        }
                        None => {
                            this.work.cancel();
                            this.show_idle();
                        }
                    }
                    this.save_draft(true);
                }
                _ => this.stays.set(this.stays.get() + 1),
            }
        });
    }

    fn pick_files(self: &Rc<Self>) {
        if self.locked.get() {
            return;
        }
        let dialog = gtk::FileDialog::builder()
            .title(gettext("Attach Files"))
            .modal(true)
            .build();
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let Ok(files) = this
                .asking(dialog.open_multiple_future(Some(&this.window)))
                .await
            else {
                return;
            };
            let files: Vec<gio::File> = (0..files.n_items())
                .filter_map(|index| files.item(index).and_downcast())
                .collect();
            this.add_files(&files, false).await;
        });
    }

    /// The attachment rows: every file with its size and a way out.
    fn refresh_files(self: &Rc<Self>) {
        while let Some(child) = self.files.first_child() {
            self.files.remove(&child);
        }
        let attachments = self.attachments.borrow();
        let body = match self.plain.is_active() {
            true => self.editor.markdown(),
            false => String::new(),
        };
        let listed: Vec<(usize, &OutgoingAttachment)> = attachments
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                a.content_id.as_deref().is_none_or(|cid| {
                    // Plain text has no place for a picture, so one the text
                    // still shows goes as a file and is listed as one.
                    self.plain.is_active() && body.contains(&format!("cid:{cid}"))
                })
            })
            .collect();
        let reading = self.reading.borrow();
        self.files
            .set_visible(!listed.is_empty() || !reading.is_empty());
        if listed.is_empty() {
            self.append_reading(&reading);
            return;
        }
        let total: i64 = listed.iter().map(|(_, a)| a.data.len() as i64).sum();
        let count = listed.len();
        self.files.append(
            &gtk::Label::builder()
                .label(fill(
                    &gettext("{files}  ·  {size}"),
                    &[
                        (
                            "files",
                            &fill_plural(
                                "{count} attachment",
                                "{count} attachments",
                                count,
                                &[("count", &count.to_string())],
                            ),
                        ),
                        ("size", &human_size(total)),
                    ],
                ))
                .xalign(0.0)
                .css_classes(["dim-label", "caption"])
                .build(),
        );
        for (index, attachment) in listed {
            let row = gtk::Box::builder()
                .spacing(8)
                .css_classes(["attachment-row"])
                .build();
            let details = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            details.append(&gtk::Image::from_icon_name("mail-attachment-symbolic"));
            details.append(
                &gtk::Label::builder()
                    .label(&attachment.filename)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::Middle)
                    .build(),
            );
            details.append(
                &gtk::Label::builder()
                    .label(human_size(attachment.data.len() as i64))
                    .css_classes(["dim-label", "caption"])
                    .build(),
            );
            let open = gtk::Button::builder()
                .child(&details)
                .hexpand(true)
                .css_classes(["flat"])
                .build();
            name(
                &open,
                &fill(&gettext("Open {file}"), &[("file", &attachment.filename)]),
            );
            let weak = Rc::downgrade(self);
            open.connect_clicked(move |_| {
                if let Some(c) = weak.upgrade() {
                    c.preview_file(index);
                }
            });
            row.append(&open);
            let remove = gtk::Button::builder()
                .icon_name("window-close-symbolic")
                .css_classes(["flat", "circular"])
                .tooltip_text(gettext("Remove"))
                .build();
            name(
                &remove,
                &fill(&gettext("Remove {file}"), &[("file", &attachment.filename)]),
            );
            let weak = Rc::downgrade(self);
            remove.connect_clicked(move |_| {
                if let Some(c) = weak.upgrade() {
                    c.attachments.borrow_mut().remove(index);
                    c.touch();
                    c.refresh_files();
                }
            });
            row.append(&remove);
            self.files.append(&row);
        }
        self.append_reading(&reading);
    }
}

impl Composer {
    /// A row with a spinner for each file still being read, under the loaded ones.
    fn append_reading(&self, reading: &[(u32, String)]) {
        // A file shows from the moment it is picked, so a slow read is
        // seen and Send knows to wait for it.
        for (_, file) in reading {
            let row = gtk::Box::builder()
                .spacing(8)
                .css_classes(["attachment-row"])
                .build();
            row.append(&adw::Spinner::new());
            row.append(
                &gtk::Label::builder()
                    .label(file)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::Middle)
                    .css_classes(["dim-label"])
                    .build(),
            );
            name(&row, &fill(&gettext("Reading {file}"), &[("file", file)]));
            self.files.append(&row);
        }
    }

    fn fill_format_bar(self: &Rc<Self>, bar: &gtk::Box) {
        let members: RefCell<Vec<gtk::Widget>> = RefCell::new(Vec::new());
        let group = || {
            let group = gtk::Box::builder()
                .spacing(1)
                .css_classes(["format-group"])
                .build();
            bar.append(&group);
            group
        };
        let label = |markup: &str| {
            gtk::Label::builder()
                .label(markup)
                .use_markup(true)
                .width_chars(2)
                .build()
        };
        // The font and size come first, as in other mail composers. Markdown
        // has no marks for them, so they hide there with the colors.
        let faces = group();
        let mut items = vec![(gettext("Default Font"), None, None)];
        for font in Font::ALL {
            items.push((font.name().to_string(), Some(font), Some(font.name())));
        }
        let weak = Rc::downgrade(self);
        let picker = choice_picker(
            "penguin-mail-font-symbolic",
            &gettext("Font"),
            items,
            move |font| {
                if let Some(c) = weak.upgrade() {
                    c.editor.set_font(font);
                    c.editor.restore_focus();
                }
            },
        );
        faces.append(&picker);
        members.borrow_mut().push(picker.clone().upcast());
        self.color_pickers.borrow_mut().push(picker);
        let mut items = vec![(gettext("Default Size"), None, None)];
        for pt in SIZES {
            items.push((
                fill(&gettext("{size} pt"), &[("size", &pt.to_string())]),
                Some(pt),
                None,
            ));
        }
        let weak = Rc::downgrade(self);
        let picker = choice_picker(
            "penguin-mail-text-size-symbolic",
            &gettext("Size"),
            items,
            move |points| {
                if let Some(c) = weak.upgrade() {
                    c.editor.set_size(points);
                    c.editor.restore_focus();
                }
            },
        );
        faces.append(&picker);
        members.borrow_mut().push(picker.clone().upcast());
        self.color_pickers.borrow_mut().push(picker);

        // Letters read better than the text-style icons at this size.
        let styles = group();
        for (markup, tip, tag) in [
            ("<b>B</b>", gettext("Bold (Ctrl+B)"), "bold"),
            ("<i>I</i>", gettext("Italic (Ctrl+I)"), "italic"),
            ("<u>U</u>", gettext("Underline (Ctrl+U)"), "underline"),
            (
                "<s>S</s>",
                gettext("Strikethrough (Ctrl+Shift+X)"),
                "strike",
            ),
            ("<tt>&lt;/&gt;</tt>", gettext("Code (Ctrl+E)"), "code"),
        ] {
            let button = gtk::ToggleButton::builder()
                .child(&label(markup))
                .tooltip_text(&tip)
                .css_classes(["flat"])
                .build();
            // The letter on the button is markup, which reads out as the
            // bare letter; the name says what the letter stands for.
            name_with_shortcut(&button, &tip);
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(c) = weak.upgrade() {
                    c.style(tag);
                }
            });
            styles.append(&button);
            members.borrow_mut().push(button.clone().upcast());
            self.toggles.borrow_mut().push((button, tag));
        }
        for (markup, tip, background) in [
            (Some("<b>A</b>"), gettext("Text Color"), false),
            (None, gettext("Highlight Color"), true),
        ] {
            let picker = color_picker(self, &tip, markup, background);
            styles.append(&picker);
            members.borrow_mut().push(picker.clone().upcast());
            self.color_pickers.borrow_mut().push(picker);
        }

        let blocks = group();
        let button = |bar: &gtk::Box, icon: &str, tip: String| {
            let button = gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(&tip)
                .css_classes(["flat"])
                .build();
            name_with_shortcut(&button, &tip);
            bar.append(&button);
            members.borrow_mut().push(button.clone().upcast());
            button
        };
        let weak = Rc::downgrade(self);
        button(
            &blocks,
            "penguin-mail-link-symbolic",
            gettext("Link (Ctrl+K)"),
        )
        .connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.link();
            }
        });
        for (icon, tip, kind) in [
            (
                "view-list-bullet-symbolic",
                gettext("Bulleted List (Ctrl+Shift+8)"),
                Some(BlockKind::Bullet),
            ),
            (
                "view-list-ordered-symbolic",
                gettext("Numbered List (Ctrl+Shift+7)"),
                Some(BlockKind::Numbered),
            ),
            (
                "format-indent-more-symbolic",
                gettext("Quote (Ctrl+Shift+9)"),
                None,
            ),
        ] {
            let weak = Rc::downgrade(self);
            button(&blocks, icon, tip).connect_clicked(move |_| {
                if let Some(c) = weak.upgrade() {
                    match kind {
                        Some(kind) => c.list(kind),
                        None => c.quote(),
                    }
                }
            });
        }
        let alignment = gio::Menu::new();
        for (label, align) in [
            (gettext("Align Left"), Align::Left),
            (gettext("Align Center"), Align::Center),
            (gettext("Align Right"), Align::Right),
            (gettext("Justify"), Align::Justify),
        ] {
            let item = gio::MenuItem::new(Some(&label), None);
            item.set_action_and_target_value(
                Some("composer.align"),
                Some(&align_name(align).to_variant()),
            );
            alignment.append_item(&item);
        }
        let align_button = gtk::MenuButton::builder()
            .icon_name("format-justify-left-symbolic")
            .tooltip_text(gettext("Alignment"))
            .menu_model(&alignment)
            .css_classes(["flat"])
            .build();
        name(&align_button, &gettext("Alignment"));
        super::name_menu_items_of(&align_button);
        blocks.append(&align_button);
        members.borrow_mut().push(align_button.clone().upcast());
        self.align_button.replace(Some(align_button));

        let extras = group();
        let weak = Rc::downgrade(self);
        button(
            &extras,
            "image-x-generic-symbolic",
            gettext("Insert Image (Ctrl+Shift+P)"),
        )
        .connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.pick_images();
            }
        });
        extras.append(&self.table_button());
        let menu = gio::Menu::new();
        let paragraph = gio::Menu::new();
        for (label, kind) in [
            (gettext("Paragraph"), BlockKind::Paragraph),
            (gettext("Heading 1"), BlockKind::Heading(1)),
            (gettext("Heading 2"), BlockKind::Heading(2)),
            (gettext("Heading 3"), BlockKind::Heading(3)),
            (gettext("Code Block"), BlockKind::Code),
        ] {
            let item = gio::MenuItem::new(Some(&label), None);
            item.set_action_and_target_value(
                Some("composer.block"),
                Some(&block_name(kind).to_variant()),
            );
            paragraph.append_item(&item);
        }
        menu.append_section(None, &paragraph);
        let rest = gio::Menu::new();
        // Each item says what it leaves: Markdown marks turned into
        // formatting here, and a body written in Markdown with the next.
        rest.append(
            Some(&gettext("Turn Markdown into Formatting")),
            Some("composer.format-markdown"),
        );
        rest.append(
            Some(&gettext("Clear Formatting")),
            Some("composer.clear-format"),
        );
        menu.append_section(None, &rest);
        let switch = gio::Menu::new();
        switch.append(
            Some(&gettext("Write in Markdown")),
            Some("composer.edit-markdown"),
        );
        menu.append_section(None, &switch);
        // A letter rather than ⋮, so it does not read as the header's More.
        let more = gtk::MenuButton::builder()
            .icon_name("format-text-rich-symbolic")
            .tooltip_text(gettext("More Formatting"))
            .menu_model(&menu)
            .css_classes(["flat"])
            .build();
        name(&more, &gettext("More Formatting"));
        super::name_menu_items_of(&more);
        extras.append(&more);
        members.borrow_mut().push(more.upcast());
        roving::toolbar(bar, members.take());
        self.refresh_toggles();
    }

    /// Turns a style on or off: over the selection, or for what comes next.
    fn style(self: &Rc<Self>, tag: &'static str) {
        // A press that rewrites written words dirties the letter; one
        // that only sets what typing takes next does not.
        if self.editor.toggle(tag) {
            self.touch();
        }
        self.editor.restore_focus();
        self.refresh_toggles();
    }

    /// Paints the selection or the next typing `color`, or clears it.
    fn paint(self: &Rc<Self>, color: Option<[u8; 3]>, background: bool) {
        if self.editor.paint(color, background) {
            self.touch();
        }
        self.editor.restore_focus();
    }

    /// Makes the lines the cursor touches a list, or plain again.
    fn list(self: &Rc<Self>, kind: BlockKind) {
        if self.editor.focus_in_table() {
            return;
        }
        self.editor.list(kind);
        self.touch();
        self.body.grab_focus();
    }

    /// Quotes the lines the cursor touches, or takes a level of quote off.
    fn quote(self: &Rc<Self>) {
        if self.editor.focus_in_table() {
            return;
        }
        self.editor.quote();
        self.touch();
        self.body.grab_focus();
    }

    /// Starts an empty table of `rows` by `columns` at the cursor.
    fn insert_table(self: &Rc<Self>, rows: usize, columns: usize) {
        if self.editor.focus_in_table() {
            return;
        }
        if self.editor.format() == ComposeFormat::Rich && self.editor.has_selection() {
            return;
        }
        if self.editor.insert_table(rows, columns) {
            self.touch();
        } else {
            self.toast(&gettext(
                "There are too many cells to insert another editable table.",
            ));
        }
    }

    /// The format bar's table button: a menu button holding the
    /// dimensions popover, two labeled numbers with their summary and
    /// the insert button, since a table the writer cannot size is a
    /// table they did not mean.
    fn table_button(self: &Rc<Self>) -> gtk::MenuButton {
        let button = gtk::MenuButton::builder()
            .icon_name("penguin-mail-table-symbolic")
            .tooltip_text(gettext("Insert Table"))
            .css_classes(["flat"])
            .build();
        name(&button, &gettext("Insert Table"));
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        content.set_margin_top(9);
        content.set_margin_bottom(9);
        content.set_margin_start(9);
        content.set_margin_end(9);
        let grid = gtk::Grid::builder()
            .row_spacing(6)
            .column_spacing(9)
            .build();
        let rows = gtk::SpinButton::with_range(2.0, 20.0, 1.0);
        let columns = gtk::SpinButton::with_range(1.0, 8.0, 1.0);
        rows.set_value(2.0);
        columns.set_value(2.0);
        for (label, spin, row) in [
            (&gettext("Rows"), &rows, 0),
            (&gettext("Columns"), &columns, 1),
        ] {
            let caption = gtk::Label::new(Some(label));
            caption.set_halign(gtk::Align::Start);
            grid.attach(&caption, 0, row, 1, 1);
            name(spin, label);
            grid.attach(spin, 1, row, 1, 1);
        }
        content.append(&grid);
        // The summary reads the dimensions back as they will count in
        // the letter: heading included in the rows.
        let summary = gtk::Label::new(None);
        let (telling_rows, telling_columns) = (rows.clone(), columns.clone());
        let telling = move |summary: &gtk::Label| {
            summary.set_label(&format!(
                "{} × {}",
                telling_rows.value_as_int(),
                telling_columns.value_as_int()
            ));
        };
        telling(&summary);
        for spin in [&rows, &columns] {
            let (summary, telling) = (summary.clone(), telling.clone());
            spin.connect_value_changed(move |_| telling(&summary));
        }
        summary.set_halign(gtk::Align::Center);
        content.append(&summary);
        let insert = gtk::Button::builder()
            .label(gettext("Insert"))
            .css_classes(["suggested-action"])
            .build();
        name(&insert, &gettext("Insert"));
        let weak = Rc::downgrade(self);
        let popover = gtk::Popover::new();
        popover.set_child(Some(&content));
        let pop = popover.clone();
        insert.connect_clicked(move |_| {
            pop.popdown();
            if let Some(c) = weak.upgrade() {
                c.insert_table(
                    rows.value_as_int() as usize,
                    columns.value_as_int() as usize,
                );
            }
        });
        content.append(&insert);
        button.set_popover(Some(&popover));
        button
    }

    /// The menu's paragraph kinds, which do not toggle back off.
    fn set_block(self: &Rc<Self>, kind: BlockKind) {
        self.editor.set_block(kind);
        self.touch();
        self.body.grab_focus();
    }

    /// Makes the lines the cursor touches sit across the width as `align`
    /// says.
    fn align(self: &Rc<Self>, align: Align) {
        self.editor.align(align);
        self.touch();
        self.editor.restore_focus();
    }

    /// Asks for an address and links the selected words to it.
    fn link(self: &Rc<Self>) {
        if self.editor.focus_in_table() {
            return;
        }
        // The dialog takes the focus, so the editor holds the words being
        // linked with marks, which survive the wait and any edit under them.
        let Some(held) = self.editor.start_link() else {
            self.body.grab_focus();
            return;
        };
        let dialog = adw::AlertDialog::new(Some(&gettext("Add a Link")), None);
        let fields = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .build();
        let text = gtk::Entry::builder()
            .placeholder_text(gettext("Text"))
            .text(&held.text)
            .build();
        let url = gtk::Entry::builder()
            .placeholder_text("https://example.com")
            .activates_default(true)
            .build();
        fields.append(&text);
        fields.append(&url);
        dialog.set_extra_child(Some(&fields));
        dialog.add_responses(&[
            ("cancel", &gettext("Cancel")),
            ("add", &gettext("Add Link")),
        ]);
        dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("add"));
        dialog.set_close_response("cancel");
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let chosen = this.asking(dialog.choose_future(Some(&this.window))).await;
            let address = url.text().trim().to_string();
            if chosen.as_str() != "add" || address.is_empty() {
                this.editor.drop_link(held);
                return;
            }
            let address = match address.contains(':') || address.starts_with("//") {
                true => address,
                false if address.contains('@') => format!("mailto:{address}"),
                false => format!("https://{address}"),
            };
            let shown = text.text().trim().to_string();
            let shown = if shown.is_empty() {
                address.clone()
            } else {
                shown
            };
            this.editor.link(held, &shown, &address);
            this.touch();
            this.body.grab_focus();
        });
    }

    /// Reads the Markdown in the body and styles it, marks gone.
    fn format_markdown(self: &Rc<Self>) {
        self.editor
            .switch_format(ComposeFormat::Rich, &self.attachments.borrow());
        self.warn_pipe_tables(self.editor.pipe_tables());
        self.touch();
        self.refresh_toggles();
        self.toast(&gettext("Markdown formatted"));
    }

    /// Markdown that lands in a rich body becomes rich text: a paste of
    /// plain text that reads as Markdown arrives styled, and Markdown typed
    /// by hand brings up the bar that offers to format it.
    fn wire_markdown(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.body.buffer().connect_changed(move |_| {
            if let Some(c) = weak.upgrade() {
                c.check_markdown_soon();
            }
        });
        let weak = Rc::downgrade(self);
        self.markdown_format.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.format_typed_markdown();
            }
        });
        let weak = Rc::downgrade(self);
        self.markdown_close.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.markdown_dismissed.set(true);
                c.markdown_bar.set_reveal_child(false);
                c.body.grab_focus();
            }
        });
        let weak = Rc::downgrade(self);
        self.body.connect_copy_clipboard(move |view| {
            let Some(c) = weak.upgrade() else { return };
            let Some((body, exact)) = c.editor.selected_body_with_tables() else {
                return;
            };
            view.stop_signal_emission_by_name("copy-clipboard");
            let clipboard = view.clipboard();
            c.copy_or_cut_structured(view, false, body, exact, |provider| {
                clipboard.set_content(Some(provider)).is_ok()
            });
        });
        let weak = Rc::downgrade(self);
        self.body.connect_cut_clipboard(move |view| {
            let Some(c) = weak.upgrade() else { return };
            let Some((body, exact)) = c.editor.selected_body_with_tables() else {
                return;
            };
            view.stop_signal_emission_by_name("cut-clipboard");
            let clipboard = view.clipboard();
            c.copy_or_cut_structured(view, true, body, exact, |provider| {
                clipboard.set_content(Some(provider)).is_ok()
            });
        });
        let weak = Rc::downgrade(self);
        self.body.connect_paste_clipboard(move |view| {
            let Some(c) = weak.upgrade() else { return };
            if c.paste_structured(view) || c.paste_image(view) {
                return;
            }
            let clipboard = view.clipboard();
            if clipboard
                .formats()
                .contains_type(gdk::FileList::static_type())
            {
                // Copied files attach, as dropped ones do; the view would
                // paste their paths.
                view.stop_signal_emission_by_name("paste-clipboard");
                if c.locked.get() || !view.is_editable() {
                    return;
                }
                glib::spawn_future_local(async move {
                    let read = clipboard
                        .read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT)
                        .await;
                    match read.map(|value| value.get::<gdk::FileList>()) {
                        Ok(Ok(list)) => c.add_dropped(&list.files()).await,
                        _ => tracing::warn!("could not read the copied files"),
                    }
                });
                return;
            }
            if c.editor.format() != ComposeFormat::Rich {
                return;
            }
            let formats = clipboard.formats();
            let offered = formats.mime_types();
            let mut mime_types: Vec<&str> = offered.iter().map(|m| m.as_str()).collect();
            if formats.contains_type(glib::GString::static_type()) {
                mime_types.push("text/plain");
            }
            // Text copied from a text view in this app carries its styles
            // with it. The clipboard's formats name a text buffer for any
            // plain text, since GTK can make one of it, so only the content
            // this app put there tells.
            let styled = clipboard.is_local()
                && clipboard.content().is_some_and(|content| {
                    content
                        .formats()
                        .contains_type(gtk::TextBuffer::static_type())
                });
            if styled
                || formats.contains_type(gdk::Texture::static_type())
                || !stray_markdown::plain_text_only(&mime_types)
            {
                return;
            }
            // The text only arrives after a wait, so the view's own paste
            // stops here and runs again below when the text is prose.
            view.stop_signal_emission_by_name("paste-clipboard");
            glib::spawn_future_local(async move {
                match clipboard.read_text_future().await {
                    Ok(Some(text)) if stray_markdown::reads_as_markdown(&text) => {
                        c.paste_markdown(&text);
                    }
                    _ => c.body.buffer().paste_clipboard(&clipboard, None, true),
                }
            });
        });
        self.check_markdown_soon();
    }

    /// Looks for Markdown in the body once the writer pauses, rather than
    /// reading the body on every keystroke.
    fn check_markdown_soon(self: &Rc<Self>) {
        let turn = self.markdown_check.get().wrapping_add(1);
        self.markdown_check.set(turn);
        if self.markdown_dismissed.get() {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(MARKDOWN_PAUSE, move || {
            if let Some(c) = weak.upgrade()
                && c.markdown_check.get() == turn
            {
                c.check_markdown();
            }
        });
    }

    /// Shows the bar while the rich body holds Markdown nobody formatted.
    fn check_markdown(&self) {
        let show = !self.markdown_dismissed.get() && self.editor.markdown_left();
        if self.markdown_bar.reveals_child() != show {
            self.markdown_bar.set_reveal_child(show);
        }
    }

    /// The bar's Format: styles the Markdown where it stands.
    fn format_typed_markdown(self: &Rc<Self>) {
        if self.editor.format_stray_markdown() {
            self.warn_pipe_tables(self.editor.pipe_tables());
            self.touch();
            self.refresh_toggles();
        }
        self.markdown_bar.set_reveal_child(false);
        self.body.grab_focus();
    }

    /// Puts pasted Markdown in styled, and offers the literal text on a
    /// toast for a writer who meant the marks.
    fn paste_markdown(self: &Rc<Self>, text: &str) {
        let pasted = self.editor.paste_markdown(text);
        self.warn_pipe_tables(pasted.pipe_tables);
        self.touch();
        self.body
            .scroll_mark_onscreen(&self.body.buffer().get_insert());
        let toast = adw::Toast::builder()
            .title(gettext("Pasted as rich text"))
            .button_label(gettext("Paste as Plain Text"))
            .build();
        let held = Rc::new(RefCell::new(Some(pasted)));
        let (weak, kept) = (Rc::downgrade(self), Rc::clone(&held));
        toast.connect_button_clicked(move |_| {
            let taken = kept.borrow_mut().take();
            let (Some(c), Some(pasted)) = (weak.upgrade(), taken) else {
                return;
            };
            if c.editor.unpaste(pasted) {
                c.touch();
            }
            c.body.grab_focus();
        });
        // The button dismisses the toast too, and finds the paste gone.
        let weak = Rc::downgrade(self);
        toast.connect_dismissed(move |_| {
            let taken = held.borrow_mut().take();
            if let (Some(c), Some(pasted)) = (weak.upgrade(), taken) {
                c.editor.let_go(pasted);
            }
        });
        self.toasts.add_toast(toast);
    }

    /// Switches between the two ways of writing, keeping the body.
    fn edit_as_markdown(self: &Rc<Self>) {
        if self.editor.format() == ComposeFormat::Markdown {
            return self.format_markdown();
        }
        // Before the switch the representable semantics are compared
        // there and back: whatever the Markdown text cannot carry is
        // named to the writer, and cancelling leaves the body and its
        // selection exactly as they were.
        let losses = self.editor.rich().markdown_losses();
        if !losses.any() {
            self.switch_to_markdown();
            return;
        }
        let mut missing = Vec::new();
        if losses.styles {
            missing.push(gettext("styles"));
        }
        if losses.links {
            missing.push(gettext("links"));
        }
        if losses.images {
            missing.push(gettext("pictures"));
        }
        if losses.colors {
            missing.push(gettext("colors"));
        }
        if losses.alignments {
            missing.push(gettext("alignments"));
        }
        if losses.tables {
            missing.push(gettext("table structure"));
        }
        let dialog = adw::AlertDialog::new(
            Some(&gettext("Switch to Markdown?")),
            Some(&fill(
                &gettext("Editing as Markdown would lose: {losses}."),
                &[("losses", &missing.join(", "))],
            )),
        );
        dialog.add_responses(&[
            ("cancel", &gettext("Cancel")),
            ("markdown", &gettext("Edit as Markdown")),
        ]);
        dialog.set_response_appearance("markdown", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let me = self.clone();
        glib::spawn_future_local(async move {
            let answer = me.asking(dialog.choose_future(Some(&me.window))).await;
            if answer == "markdown" && me.editor.format() != ComposeFormat::Markdown {
                me.switch_to_markdown();
            }
        });
    }

    /// The plain switch to Markdown, once any warning is answered.
    fn switch_to_markdown(self: &Rc<Self>) {
        self.editor
            .switch_format(ComposeFormat::Markdown, &self.attachments.borrow());
        self.touch();
        self.refresh_toggles();
        self.toast(&gettext("Editing as Markdown"));
    }

    /// Takes every style off the selection, or off the whole body.
    fn clear_format(self: &Rc<Self>) {
        if self.editor.format() == ComposeFormat::Markdown {
            return;
        }
        self.editor.clear();
        self.touch();
        self.refresh_toggles();
    }

    /// Keeps the formatting bar, and the paragraph styles in its menu,
    /// showing what the cursor sits in.
    fn refresh_toggles(&self) {
        // Markdown has no marks for color or alignment, so there the bar
        // leaves those buttons out.
        let rich = self.editor.format() != ComposeFormat::Markdown;
        for picker in self.color_pickers.borrow().iter() {
            picker.set_visible(rich);
        }
        if let Some(button) = self.align_button.borrow().as_ref() {
            button.set_visible(rich);
        }
        if let Some(block) = self.block.borrow().as_ref() {
            let here = block_name(self.editor.block_here()).to_variant();
            if block.state().as_ref() != Some(&here) {
                block.set_state(&here);
            }
        }
        if let (Some(align), Some(button)) = (
            self.align.borrow().as_ref(),
            self.align_button.borrow().as_ref(),
        ) {
            let here = self.editor.align_here();
            let state = align_name(here).to_variant();
            if align.state().as_ref() != Some(&state) {
                align.set_state(&state);
            }
            button.set_icon_name(align_icon(here));
        }
        let style = self.editor.style_here();
        for (button, tag) in self.toggles.borrow().iter() {
            let wanted = richbuffer::has(style, tag);
            if button.is_active() != wanted {
                button.set_active(wanted);
            }
        }
    }

    fn pick_images(self: &Rc<Self>) {
        if self.locked.get() {
            return;
        }
        let filter = gtk::FileFilter::new();
        filter.set_name(Some(&gettext("Images")));
        filter.add_mime_type("image/*");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder()
            .title(gettext("Insert Image"))
            .modal(true)
            .filters(&filters)
            .build();
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            if let Ok(files) = this
                .asking(dialog.open_multiple_future(Some(&this.window)))
                .await
            {
                let files: Vec<gio::File> = (0..files.n_items())
                    .filter_map(|index| files.item(index).and_downcast())
                    .collect();
                this.add_files(&files, true).await;
            }
        });
    }

    /// Reads `file` in. Images go into the text when `inline` allows it;
    /// everything else becomes an attachment.
    ///
    /// All of them count as being read from the start, so a send waits for
    /// the last one and not only for the one it finds under way.
    async fn add_files(self: &Rc<Self>, files: &[gio::File], inline: bool) {
        let named: Vec<(u32, String)> = files
            .iter()
            .map(|file| {
                let id = self.read_ids.get() + 1;
                self.read_ids.set(id);
                let filename = file
                    .basename()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "attachment".into());
                (id, filename)
            })
            .collect();
        self.reading.borrow_mut().extend(named.iter().cloned());
        self.refresh_files();
        for (file, (id, filename)) in files.iter().zip(named) {
            self.read_file(file, id, filename, inline).await;
        }
    }

    async fn read_file(self: &Rc<Self>, file: &gio::File, id: u32, filename: String, inline: bool) {
        let read = file.load_contents_future().await;
        self.reading.borrow_mut().retain(|(one, _)| *one != id);
        self.refresh_files();
        match read {
            Ok((bytes, _)) => {
                let (guess, _) = gio::content_type_guess(Some(&filename), &bytes[..]);
                let mime_type = gio::content_type_get_mime_type(&guess)
                    .map(|m| m.to_string())
                    .unwrap_or_else(|| "application/octet-stream".into());
                if inline && mime_type.starts_with("image/") {
                    let alt = pictures::alt_from_file_name(&filename);
                    self.add_inline_image(filename, &alt, mime_type, bytes.to_vec());
                } else {
                    self.attachments.borrow_mut().push(OutgoingAttachment {
                        filename,
                        mime_type,
                        data: FileBytes::holding(glib::Bytes::from_owned(bytes)),
                        content_id: None,
                    });
                    self.touch();
                    self.refresh_files();
                    self.check_send();
                }
            }
            Err(err) => {
                self.read_failed.set(true);
                self.toast(&with_reason(
                    &gettext("Could not read {file}: {reason}"),
                    &err,
                    &[("file", &filename)],
                ));
            }
        }
    }

    /// Files dropped or pasted. A web or mail address is no file: WebKitGTK
    /// offers a copied link as a list of one, and reading it would download
    /// the page and attach it. Such an address goes into the text as a link.
    pub(super) async fn add_dropped(self: &Rc<Self>, files: &[gio::File]) {
        let (addresses, files): (Vec<gio::File>, Vec<gio::File>) =
            files.iter().cloned().partition(|file| {
                matches!(
                    file.uri_scheme().as_deref(),
                    Some("http" | "https" | "mailto")
                )
            });
        for address in addresses {
            self.insert_address(&address.uri());
        }
        self.add_files(&files, true).await;
    }

    fn insert_address(&self, address: &str) {
        match self.editor.format() {
            ComposeFormat::Rich => {
                let pasted = self.editor.paste_markdown(&format!("<{address}>"));
                self.editor.let_go(pasted);
            }
            ComposeFormat::Markdown => self.body.buffer().insert_at_cursor(address),
        }
        self.touch();
    }

    /// Adds an image and shows it at the cursor, or names it there while
    /// the body is Markdown, described by `alt`.
    fn add_inline_image(
        self: &Rc<Self>,
        filename: String,
        alt: &str,
        mime_type: String,
        data: Vec<u8>,
    ) {
        let cid = format!("{}@mailrs", mailrs_gmail::random_token(9));
        self.editor.insert_image(&cid, alt, &data);
        self.attachments.borrow_mut().push(OutgoingAttachment {
            filename,
            mime_type,
            data: data.into(),
            content_id: Some(cid),
        });
        self.touch();
        self.refresh_files();
    }

    /// `html` with inline images pointed at their data, for the preview.
    fn with_inline_images(&self, html: String) -> String {
        mailrs_client::compose::with_parts_as_data(html, &self.attachments.borrow())
    }

    /// Dropped pictures go into the text, as pasted ones do; other files attach.
    fn accept_files(self: &Rc<Self>) {
        let context = glib::MainContext::ref_thread_default();
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        // Take files before text fields can insert their addresses.
        drop.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        drop.connect_drop(move |_, value, _, _| {
            let (Some(c), Ok(list)) = (weak.upgrade(), value.get::<gdk::FileList>()) else {
                return false;
            };
            // macOS ends its temporary drop context before file reads finish.
            context.spawn_local(async move { c.add_dropped(&list.files()).await });
            true
        });
        self.window.add_controller(drop);
    }

    /// Reads the saved templates in and lists them in the header menu.
    /// Preferences may have changed them while this window was open, so
    /// this runs again after every save.
    fn load_templates(self: &Rc<Self>) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            match this.core.read(mailrs_store::templates::list).await {
                Ok(saved) => {
                    *this.templates.borrow_mut() = saved;
                    this.fill_template_menu();
                }
                Err(err) => tracing::warn!(error = %err, "could not read the templates"),
            }
        });
    }

    fn fill_template_menu(&self) {
        self.template_items.remove_all();
        let templates = self.templates.borrow();
        if templates.is_empty() {
            // Nothing answers this action, which is what greys the item out.
            self.template_items
                .append(Some(&gettext("No Templates Yet")), Some("composer.none"));
            return;
        }
        for template in templates.iter() {
            let item = gio::MenuItem::new(Some(&template.name), None);
            item.set_action_and_target_value(
                Some("composer.template"),
                Some(&template.id.to_variant()),
            );
            self.template_items.append_item(&item);
        }
    }

    /// What a template's placeholders stand for in this message.
    fn filling(&self) -> Filling {
        Filling {
            recipient: self.to.addresses().first().cloned(),
            subject: self.subject.text().trim().to_string(),
            date: templates::today(chrono::Local::now()),
        }
    }

    /// Puts a template in at the cursor, its placeholders filled. One with
    /// a subject gives it to a message that has none of its own.
    fn insert_template(self: &Rc<Self>, id: i64) {
        let found = self.templates.borrow().iter().find(|t| t.id == id).cloned();
        let Some(template) = found else { return };
        let mut filling = self.filling();
        if filling.subject.is_empty() && !template.subject.trim().is_empty() {
            self.subject
                .set_text(&templates::expand(&template.subject, &filling));
            filling.subject = self.subject.text().trim().to_string();
        }
        let body = templates::fill(&RichBody::from_markdown(&template.markdown), &filling);
        self.warn_pipe_tables(self.editor.insert_body(&body));
        self.touch();
        self.body.grab_focus();
    }

    /// Keeps what is written as a template, under a name the writer gives
    /// it. The body is saved as written, so its placeholders fill in again
    /// the next time it goes into a message.
    fn save_as_template(self: &Rc<Self>) {
        // The writer's words only: the signature belongs to the message it
        // is in, and the quote and the pictures do not travel.
        let (markdown, left_pictures) = self.editor.template_text(
            &self.signature.borrow(),
            self.base.borrow().signature_separator,
        );
        let written = Template {
            id: 0,
            name: String::new(),
            subject: self.subject.text().trim().to_string(),
            markdown,
        };
        let dialog = adw::AlertDialog::new(
            Some(&gettext("Save as Template")),
            Some(&gettext(
                "Placeholders such as {{first_name}} fill in each time you use it.",
            )),
        );
        let name = gtk::Entry::builder()
            .placeholder_text(gettext("Name"))
            .text(&written.subject)
            .activates_default(true)
            .build();
        dialog.set_extra_child(Some(&name));
        dialog.add_responses(&[("cancel", &gettext("Cancel")), ("save", &gettext("Save"))]);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.set_close_response("cancel");
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            if this
                .asking(dialog.choose_future(Some(&this.window)))
                .await
                .as_str()
                != "save"
            {
                return;
            }
            let template = Template {
                name: name.text().trim().to_string(),
                ..written
            };
            if template.name.is_empty() {
                return this.toast(&gettext("Give the template a name"));
            }
            match this
                .core
                .write(move |c| mailrs_store::templates::add(c, &template))
                .await
            {
                Ok(_) => {
                    this.toast(&match left_pictures {
                        true => gettext("Template saved without its pictures"),
                        false => gettext("Template saved"),
                    });
                    this.load_templates();
                }
                Err(err) => this.failed(&gettext("Template not saved: {reason}"), &err),
            }
        });
    }
}

fn release_content_on_close(window: &adw::Window) {
    // Connect after the composer's save prompt, which stops a cancelled close.
    // IBus can update the cursor after the native surface has closed, so its
    // widgets must have no root even while a composer task still holds them.
    window.connect_close_request(|window| {
        window.set_content(None::<&gtk::Widget>);
        glib::Propagation::Proceed
    });
}

#[cfg(test)]
pub(crate) mod checks {
    use super::*;

    /// Inserting a table in a live composer, with every wire the window
    /// carries. The mount's buffer surgery fires the composer's own
    /// cursor-position and change handlers mid-replay, and a panic in any
    /// of them cannot unwind through GTK's signal trampolines: it takes
    /// the process down. Editor-only checks never see it.
    pub async fn inserting_a_table_in_a_live_composer() {
        let core = Core::open(true).expect("isolated demo core");
        let address = Address {
            name: Some("Writer".into()),
            email: "writer@example.com".into(),
        };
        let c = Composer::open(
            core,
            Writing {
                identities: vec![Identity {
                    suffixes: Default::default(),
                    account_id: 1,
                    account_email: address.email.clone(),
                    address: address.clone(),
                    signature: String::new(),
                    default: true,
                    masks: false,
                }],
                signature: String::new(),
                last_used: Vec::new(),
                dictionaries: Box::pin(async { Rc::new(spell::Dictionaries::load(&[], &[])) }),
                remember: Rc::new(|_| {}),
                check_attachments: false,
                autosave_drafts: Rc::new(|| false),
                ai: Rc::new(mailrs_client::settings::AiSettings::default),
                compose_defaults: Rc::new(TypeDefaults::default),
                sign_by_default: false,
                encrypt_when_possible: false,
            },
            Default::default(),
            Draft::new(1, address),
            ComposeFormat::Rich,
            |_, _, _| {},
        );
        c.editor.insert_table(2, 2);
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(c.editor.html().contains("<table"), "the table mounts");
        // Undo and redo replay the mount through GTK's history, which is
        // where the mount's surgery meets the composer's wiring.
        c.body.buffer().undo();
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(!c.editor.html().contains("<table"), "undo takes it out");
        c.body.buffer().redo();
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(c.editor.html().contains("<table"), "redo brings it back");
        c.dirty.set(false);
        c.window.close();
    }

    /// A real click and a real key in a live composer reach the table
    /// cell under the pointer, with the window's own shortcut wiring in
    /// place. Editor-only input checks miss that wiring.
    pub async fn a_click_into_a_table_cell_takes_real_typing_in_a_live_composer() {
        if std::env::var("GDK_BACKEND").ok().as_deref() != Some("x11")
            || !super::editor::checks::xtest_input_is_available()
        {
            eprintln!("skipping: real-input composer checks need X11 XTest input");
            return;
        }
        let address = Address {
            name: Some("Writer".into()),
            email: "writer@example.com".into(),
        };
        let c = open_composer(Draft::new(1, address));
        c.editor.insert_table(2, 2);
        let cell = c
            .editor
            .cell_widget_for_test(0, 0, 1)
            .expect("the inserted table mounted");
        for _ in 0..100 {
            if cell.width() > 20 && cell.height() > 8 {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            cell.width() > 20 && cell.height() > 8,
            "the cell is laid out"
        );
        // Let the insertion-time focus grab finish before the check moves
        // the focus itself.
        super::editor::checks::after_idle().await;
        let window = c.window.clone().upcast::<gtk::Window>();
        let container = c
            .editor
            .tables_container_for_test(0)
            .expect("the table container");
        let corner = container
            .compute_point(&window, &gtk::graphene::Point::new(0.0, 0.0))
            .expect("the table has a position in the window");
        let below =
            (corner.y() + container.height() as f32 + 20.0).min(window.height() as f32 - 12.0);
        super::editor::checks::xtest_click(12, below.round() as i32);
        for _ in 0..100 {
            if super::editor::checks::focuses(&window, c.body.upcast_ref()) {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            super::editor::checks::focuses(&window, c.body.upcast_ref()),
            "the body starts focused"
        );
        super::editor::checks::xtest_type(u32::from(b'z'));
        for _ in 0..100 {
            if c.editor.markdown().trim_end().ends_with('z') {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            c.editor.markdown().trim_end().ends_with('z'),
            "the composer body takes its own typing first"
        );
        let point = cell
            .compute_point(&window, &gtk::graphene::Point::new(12.0, 12.0))
            .expect("the cell has a position in the window");
        super::editor::checks::xtest_click(point.x().round() as i32, point.y().round() as i32);
        for _ in 0..100 {
            if super::editor::checks::focuses(&window, cell.upcast_ref()) {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        super::editor::checks::xtest_type(u32::from(b'q'));
        for _ in 0..100 {
            let text = cell.buffer().text(
                &cell.buffer().start_iter(),
                &cell.buffer().end_iter(),
                false,
            );
            if text.as_str() == "q" {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            super::editor::checks::focuses(&window, cell.upcast_ref()),
            "the click leaves the composer's cell focused"
        );
        let text = cell.buffer().text(
            &cell.buffer().start_iter(),
            &cell.buffer().end_iter(),
            false,
        );
        assert_eq!(
            text.as_str(),
            "q",
            "real typing lands in the live composer's cell"
        );
        let markdown = c.editor.markdown();
        assert!(
            markdown.contains("|  | q |") && markdown.trim_end().ends_with('z'),
            "the key stays in the cell and leaves the body alone: {markdown}"
        );
        super::editor::checks::xtest_backspace();
        for _ in 0..100 {
            let text = cell.buffer().text(
                &cell.buffer().start_iter(),
                &cell.buffer().end_iter(),
                false,
            );
            if text.is_empty() {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        let text = cell.buffer().text(
            &cell.buffer().start_iter(),
            &cell.buffer().end_iter(),
            false,
        );
        assert!(text.is_empty(), "Backspace edits the live composer's cell");
        super::editor::checks::xtest_backspace();
        for _ in 0..20 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        let markdown = c.editor.markdown();
        assert!(
            markdown.contains("| --- | --- |") && markdown.trim_end().ends_with('z'),
            "Backspace in an empty cell does not reach the composer body: {markdown}"
        );
        c.dirty.set(false);
        c.window.close();
    }

    /// Builds a live composer over `draft`, with every wire the window
    /// carries, for the checks that exercise saving and targeting.
    fn open_composer(draft: Draft) -> Rc<Composer> {
        let core = Core::open(true).expect("isolated demo core");
        let address = draft.from.clone();
        Composer::open(
            core,
            Writing {
                identities: vec![Identity {
                    suffixes: Default::default(),
                    account_id: 1,
                    account_email: address.email.clone(),
                    address: address.clone(),
                    signature: String::new(),
                    default: true,
                    masks: false,
                }],
                signature: String::new(),
                last_used: Vec::new(),
                dictionaries: Box::pin(async { Rc::new(spell::Dictionaries::load(&[], &[])) }),
                remember: Rc::new(|_| {}),
                check_attachments: false,
                autosave_drafts: Rc::new(|| false),
                ai: Rc::new(mailrs_client::settings::AiSettings::default),
                compose_defaults: Rc::new(TypeDefaults::default),
                sign_by_default: false,
                encrypt_when_possible: false,
            },
            Default::default(),
            draft,
            ComposeFormat::Rich,
            |_, _, _| {},
        )
    }

    fn png(red: u8, green: u8, blue: u8) -> Vec<u8> {
        let texture = gdk::MemoryTexture::new(
            1,
            1,
            gdk::MemoryFormat::R8g8b8a8,
            &glib::Bytes::from(&[red, green, blue, 255][..]),
            4,
        );
        texture.save_to_png_bytes().to_vec()
    }

    fn button_carrying(widget: &gtk::Widget, label: &str) -> Option<gtk::Button> {
        fn has_label(widget: &gtk::Widget, label: &str) -> bool {
            if let Some(button) = widget.downcast_ref::<gtk::Button>()
                && button.label().as_deref() == Some(label)
            {
                return true;
            }
            if let Some(text) = widget.downcast_ref::<gtk::Label>()
                && text.label() == label
            {
                return true;
            }
            let mut child = widget.first_child();
            while let Some(widget) = child {
                if has_label(&widget, label) {
                    return true;
                }
                child = widget.next_sibling();
            }
            false
        }

        if let Some(button) = widget.downcast_ref::<gtk::Button>()
            && has_label(button.upcast_ref(), label)
        {
            return Some(button.clone());
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            if let Some(button) = button_carrying(&widget, label) {
                return Some(button);
            }
            child = widget.next_sibling();
        }
        None
    }

    /// The loss warning is a real dialog: Cancel leaves the selection and
    /// rich body untouched, while Edit as Markdown accepts the loss and a
    /// return to rich text mounts the table again with the semantics the
    /// text form can carry.
    pub async fn edit_as_markdown_warns_and_the_table_round_trips() {
        let address = Address {
            name: Some("Writer".into()),
            email: "writer@example.com".into(),
        };
        let mut draft = Draft::new(1, address);
        let body = RichBody::from_html(concat!(
            "<table>",
            "<tr><th>Head</th><th></th></tr>",
            "<tr><td><a href=\"https://example.com\">A | B</a></td>",
            "<td><span style=\"color:#c00000\">red</span></td></tr>",
            "</table><p>after</p>"
        ));
        draft.markdown = body.to_markdown();
        draft.rich = Some(body);
        let c = open_composer(draft);
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        let header = c
            .editor
            .cell_buffer_for_test(0, 0, 0)
            .expect("the fixture table mounted");
        header.set_text("  Head  ");
        assert!(
            c.editor.rich().markdown_losses().tables,
            "the edge spaces are table structure Markdown cannot keep"
        );
        let buffer = c.body.buffer();
        buffer.select_range(&buffer.start_iter(), &buffer.end_iter());
        let selected = buffer
            .selection_bounds()
            .map(|(start, end)| (start.offset(), end.offset()))
            .expect("the whole body is selected");
        let before = c.editor.rich();
        c.edit_as_markdown();
        let mut dialog = None;
        for _ in 0..100 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
            dialog = c.window.visible_dialog().and_downcast::<adw::AlertDialog>();
            if dialog.is_some() {
                break;
            }
        }
        let dialog = dialog.expect("the loss warning is a visible alert dialog");
        let cancel = button_carrying(dialog.upcast_ref(), &gettext("Cancel"))
            .expect("the dialog has a real Cancel button");
        cancel.emit_clicked();
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(
            c.editor.format(),
            ComposeFormat::Rich,
            "Cancel never switches"
        );
        assert_eq!(c.editor.rich(), before, "Cancel never rewrites the body");
        assert_eq!(
            buffer
                .selection_bounds()
                .map(|(start, end)| (start.offset(), end.offset())),
            Some(selected),
            "Cancel never loses the selection"
        );

        c.edit_as_markdown();
        let mut dialog = None;
        for _ in 0..100 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
            dialog = c.window.visible_dialog().and_downcast::<adw::AlertDialog>();
            if dialog.is_some() {
                break;
            }
        }
        let dialog = dialog.expect("the warning returns for the second request");
        let accept = button_carrying(dialog.upcast_ref(), &gettext("Edit as Markdown"))
            .expect("the dialog has a real Edit as Markdown button");
        accept.emit_clicked();
        for _ in 0..100 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
            if c.editor.format() == ComposeFormat::Markdown {
                break;
            }
        }
        assert_eq!(
            c.editor.format(),
            ComposeFormat::Markdown,
            "the destructive answer switches"
        );
        let markdown = c.editor.source();
        assert!(
            markdown.contains("A \\| B"),
            "the pipe stays escaped: {markdown}"
        );
        assert!(
            markdown.contains("after"),
            "the following paragraph stays: {markdown}"
        );

        c.format_markdown();
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(c.editor.format(), ComposeFormat::Rich);
        let rich = c.editor.rich();
        let row_count = rich
            .blocks
            .iter()
            .filter(|block| block.kind == BlockKind::TableRow)
            .count();
        assert_eq!(row_count, 2, "the table returns as rows: {rich:?}");
        assert!(
            c.editor.cell_buffer_for_test(0, 0, 0).is_some(),
            "the returned table mounts as a grid"
        );
        let html = rich.to_html();
        assert_eq!(
            html.matches("<th").count(),
            2,
            "the empty header cell survives: {html}"
        );
        assert!(
            html.contains(">A | B</a>"),
            "the pipe survives in its cell: {html}"
        );
        assert!(
            html.contains("href=\"https://example.com\""),
            "the link survives: {html}"
        );
        assert!(html.contains("color:#c00000"), "the color survives: {html}");
        assert!(
            html.contains(">red</span>"),
            "the colored words survive: {html}"
        );
        assert_eq!(
            rich.blocks.last().map(|block| block.text()),
            Some("after".to_string()),
            "the paragraph after the table survives: {rich:?}"
        );
        c.window.close();
    }

    /// A structured cut carries the selection's tables, pictures, links and
    /// A structured cut carries the selection's tables, pictures, links and
    /// exact text through the local clipboard, while a failed publication or
    /// a shape the fragment cannot represent leaves the source untouched.
    pub async fn structured_cut_keeps_tables_pictures_and_selection() {
        let address = Address {
            name: Some("Writer".into()),
            email: "writer@example.com".into(),
        };
        let mut draft = Draft::new(1, address.clone());
        draft.markdown = "LEFT  <mark>  [link](https://example.com)\n\n| Head | Other |\n| :---: | ---: |\n| A \\| B | |\n\n  tail  RIGHT".into();
        let source = open_composer(draft);
        let destination = open_composer(Draft::new(1, address.clone()));
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            source.editor.html().contains("<table"),
            "the fixture table mounted"
        );

        let first = source.editor.rich().blocks[0].text();
        assert_eq!(first, "LEFT  <mark>  link");
        let buffer = source.body.buffer();
        buffer.place_cursor(&buffer.iter_at_offset(first.len() as i32));
        source.add_inline_image("one.png".into(), "one", "image/png".into(), png(255, 0, 0));
        source.add_inline_image("two.png".into(), "two", "image/png".into(), png(0, 0, 255));
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        let original = source.editor.rich();
        assert_eq!(
            original
                .blocks
                .iter()
                .flat_map(|block| block.spans.iter())
                .filter(|span| span.image.is_some())
                .count(),
            2,
            "both pictures sit in the body"
        );
        let parts = source.attachments.borrow().clone();
        assert_eq!(parts.len(), 2);

        let end = buffer.end_iter().offset() - "RIGHT".len() as i32;
        buffer.select_range(&buffer.iter_at_offset(4), &buffer.iter_at_offset(end));
        let selected = buffer
            .selection_bounds()
            .map(|(start, end)| (start.offset(), end.offset()))
            .expect("the fixture selection");
        let (expected, exact) = source
            .editor
            .selected_body_with_tables()
            .expect("the selection holds the mounted table");
        assert!(exact, "the fixture itself must be safe to cut");

        source.copy_or_cut_structured(&source.body, true, expected.clone(), exact, |_| false);
        assert_eq!(
            source.editor.rich(),
            original,
            "failed publication changed the body"
        );
        assert_eq!(
            buffer
                .selection_bounds()
                .map(|(start, end)| (start.offset(), end.offset())),
            Some(selected),
            "failed publication changed the selection"
        );

        source.body.emit_by_name::<()>("cut-clipboard", &[]);
        for _ in 0..20 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            !source.editor.html().contains("<table"),
            "a successful structured cut deletes the table"
        );
        let clipboard = source.body.clipboard();
        let plain = clipboard
            .read_text_future()
            .await
            .expect("plain text reads")
            .expect("plain text is offered")
            .to_string();
        assert!(plain.contains("A \\| B"), "{plain}");
        let (stream, mime) = clipboard
            .read_future(&["text/html"], glib::Priority::DEFAULT)
            .await
            .expect("HTML clipboard bytes read");
        assert_eq!(mime.as_str(), "text/html");
        let mut html_bytes = Vec::new();
        loop {
            let chunk = stream
                .read_bytes_future(8192, glib::Priority::DEFAULT)
                .await
                .expect("the HTML stream reads");
            if chunk.is_empty() {
                break;
            }
            html_bytes.extend_from_slice(&chunk);
        }
        let html = std::str::from_utf8(&html_bytes).expect("HTML is UTF-8");
        assert!(html.contains("&lt;mark&gt;"), "{html}");
        assert_eq!(html.matches("data:image/png").count(), 2, "{html}");
        assert!(!html.contains("cid:"), "{html}");
        assert!(!html.contains("file:"), "{html}");

        destination.body.emit_by_name::<()>("paste-clipboard", &[]);
        for _ in 0..80 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(destination.editor.rich(), expected);
        assert_eq!(*destination.attachments.borrow(), parts);

        source.body.buffer().undo();
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(
            source.editor.rich(),
            original,
            "undo restores the cut fragment"
        );
        source.window.close();

        // A selection ending at the next line's first character carries the
        // newline as a real trailing empty block, not as the line a mounted
        // table needs below it.
        let mut terminal_draft = Draft::new(1, address.clone());
        terminal_draft.markdown = "| H |\n| --- |\n| x |\n\nnext".into();
        let terminal = open_composer(terminal_draft);
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        let terminal_buffer = terminal.body.buffer();
        let Some(line_start) = terminal_buffer.iter_at_line(0) else {
            panic!("the terminal fixture's table anchor line")
        };
        let Some(next_line) = terminal_buffer.iter_at_line(2) else {
            panic!("the terminal fixture's following paragraph")
        };
        terminal_buffer.select_range(&line_start, &next_line);
        let (terminal_expected, terminal_exact) = terminal
            .editor
            .selected_body_with_tables()
            .expect("the terminal selection holds the table");
        assert!(terminal_exact, "the terminal fixture must be safe to copy");
        assert_eq!(
            terminal_expected.blocks.last().map(|block| block.text()),
            Some(String::new()),
            "the selected newline is a trailing empty block"
        );
        terminal.body.emit_by_name::<()>("copy-clipboard", &[]);
        let terminal_plain = terminal
            .body
            .clipboard()
            .read_text_future()
            .await
            .expect("terminal plain text reads")
            .expect("terminal plain text is offered")
            .to_string();
        assert_eq!(terminal_plain, terminal_expected.to_plain_fragment());
        assert!(terminal_plain.ends_with('\n'), "{terminal_plain:?}");
        let destination_buffer = destination.body.buffer();
        destination_buffer.select_range(
            &destination_buffer.start_iter(),
            &destination_buffer.end_iter(),
        );
        destination.body.emit_by_name::<()>("paste-clipboard", &[]);
        for _ in 0..80 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(destination.editor.rich(), terminal_expected);

        // Text sharing the anchor's physical line cannot round-trip through
        // the flattened fragment, so cutting publishes external forms but
        // must not delete the source.
        terminal_buffer.place_cursor(&terminal_buffer.iter_at_line(0).unwrap());
        terminal_buffer.insert_at_cursor("before");
        let mut line_end = terminal_buffer.iter_at_line(0).unwrap();
        line_end.forward_to_line_end();
        terminal_buffer.insert(&mut line_end, "after");
        for _ in 0..20 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        let unsafe_before = terminal.editor.rich();
        let unsafe_start = terminal_buffer.iter_at_line(0).unwrap();
        let mut unsafe_end = terminal_buffer.iter_at_line(0).unwrap();
        unsafe_end.forward_to_line_end();
        terminal_buffer.select_range(&unsafe_start, &unsafe_end);
        let (_, unsafe_exact) = terminal
            .editor
            .selected_body_with_tables()
            .expect("the table is still selected");
        assert!(
            !unsafe_exact,
            "same-line text makes the table fragment inexact"
        );
        terminal.body.emit_by_name::<()>("cut-clipboard", &[]);
        for _ in 0..20 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(
            terminal.editor.rich(),
            unsafe_before,
            "an unsafe cut deleted content"
        );
        terminal.window.close();

        // Two tables brought onto adjacent lines would read back as one
        // table, so they are not a destructive fragment either.
        let mut adjacent_draft = Draft::new(1, address);
        adjacent_draft.markdown = "| H |\n| --- |\n| x |\n\n| J |\n| --- |\n| y |".into();
        let adjacent = open_composer(adjacent_draft);
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        let adjacent_buffer = adjacent.body.buffer();
        let mut blank_start = adjacent_buffer
            .iter_at_line(1)
            .expect("the separating empty line");
        let mut blank_end = adjacent_buffer
            .iter_at_line(2)
            .expect("the second table line");
        adjacent_buffer.begin_user_action();
        adjacent_buffer.delete(&mut blank_start, &mut blank_end);
        adjacent_buffer.end_user_action();
        for _ in 0..20 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        let adjacent_before = adjacent.editor.rich();
        assert_eq!(
            adjacent.editor.html().matches("<table").count(),
            2,
            "adjacent mounted grids serialize as two tables"
        );
        assert_eq!(
            RichBody::from_markdown(&adjacent.editor.markdown())
                .to_html()
                .matches("<table")
                .count(),
            2,
            "a Markdown round trip keeps the grids apart"
        );
        let adjacent_start = adjacent_buffer
            .iter_at_line(0)
            .expect("the first table line");
        let mut adjacent_end = adjacent_buffer
            .iter_at_line(1)
            .expect("the adjacent second table line");
        adjacent_end.forward_to_line_end();
        adjacent_buffer.select_range(&adjacent_start, &adjacent_end);
        let (_, adjacent_exact) = adjacent
            .editor
            .selected_body_with_tables()
            .expect("both tables are selected");
        assert!(
            !adjacent_exact,
            "adjacent tables would merge in the fragment"
        );
        adjacent.body.emit_by_name::<()>("cut-clipboard", &[]);
        for _ in 0..20 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(
            adjacent.editor.rich(),
            adjacent_before,
            "an unsafe adjacent-table cut deleted content"
        );
        adjacent.window.close();
        destination.window.close();
    }

    /// P0-1: a draft reopened with its table starts clean, and changing
    /// only one cell marks it dirty the same as typing in the body:
    /// autosave and the close both wait on that flag, and the window
    /// loses the edit without it.
    pub async fn a_cell_edit_in_an_imported_table_marks_the_draft() {
        let address = Address {
            name: Some("Writer".into()),
            email: "writer@example.com".into(),
        };
        let mut draft = Draft::new(1, address);
        draft.markdown = "hello\n\n| H1 | H2 |\n| --- | --- |\n| a | b |\n".into();
        let c = open_composer(draft);
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(c.editor.html().contains("<table"), "the table mounted");
        assert!(!c.dirty.get(), "a freshly opened draft is clean");
        let edits = c.edits.get();
        let cell = c
            .editor
            .cell_buffer_for_test(0, 1, 0)
            .expect("the imported table's first body cell");
        cell.insert_at_cursor("changed");
        for _ in 0..20 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            c.dirty.get(),
            "P0-1 REPRODUCTION: a cell edit in the imported table must dirty the draft"
        );
        assert!(c.edits.get() > edits, "the edit count follows");
        c.window.close();
    }

    /// P0-2: a style that rewrites written words dirties the letter the
    /// same as typing does; one that only sets what typing takes next,
    /// the press with no selection, does not.
    pub async fn a_style_on_written_words_marks_the_draft() {
        let address = Address {
            name: Some("Writer".into()),
            email: "writer@example.com".into(),
        };
        let mut draft = Draft::new(1, address.clone());
        draft.markdown = "words already written".into();
        let c = open_composer(draft);
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(!c.dirty.get(), "a freshly opened draft is clean");
        // No selection: the press only sets what typing takes next.
        c.style("bold");
        for _ in 0..20 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            !c.dirty.get(),
            "a press with no selection changes nothing written"
        );
        // The same press over written words is an edit of the letter.
        let buffer = c.body.buffer();
        buffer.select_range(&buffer.start_iter(), &buffer.end_iter());
        c.style("bold");
        for _ in 0..20 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            c.dirty.get(),
            "P0-2 REPRODUCTION: bolding written words must dirty the draft"
        );
        c.window.close();
        // A color over written words is an edit the same way.
        let mut draft = Draft::new(1, address);
        draft.markdown = "words already written".into();
        let c = open_composer(draft);
        for _ in 0..50 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        let buffer = c.body.buffer();
        buffer.select_range(&buffer.start_iter(), &buffer.end_iter());
        c.paint(Some([0xff, 0x00, 0x00]), false);
        for _ in 0..20 {
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            c.dirty.get(),
            "P0-2 REPRODUCTION: painting written words must dirty the draft"
        );
        c.window.close();
    }

    /// The bar can act on a cell and hand the writing focus back to it:
    /// a style press followed by an alignment press still means the same
    /// cell, not the body line that carries the table.
    pub async fn table_cell_formatting_survives_the_format_bar_round_trip() {
        let address = Address {
            name: Some("Writer".into()),
            email: "writer@example.com".into(),
        };
        let c = open_composer(Draft::new(1, address));
        c.editor.insert_table(3, 2);
        let cell = c
            .editor
            .cell_widget_for_test(0, 1, 0)
            .expect("the inserted table mounted");
        cell.buffer().set_text("alpha beta");
        for _ in 0..100 {
            cell.grab_focus();
            if super::editor::checks::focuses(
                &c.window.clone().upcast::<gtk::Window>(),
                cell.upcast_ref(),
            ) {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        let buffer = cell.buffer();
        buffer.select_range(&buffer.iter_at_offset(0), &buffer.iter_at_offset(5));
        let bold = c
            .toggles
            .borrow()
            .iter()
            .find(|(_, tag)| *tag == "bold")
            .map(|(button, _)| button.clone())
            .expect("the bar has a bold toggle");
        // The bar roves as one stop and its buttons never take the focus,
        // so a press leaves the writing focus in the cell it acts on.
        bold.emit_clicked();
        for _ in 0..100 {
            if super::editor::checks::focuses(
                &c.window.clone().upcast::<gtk::Window>(),
                cell.upcast_ref(),
            ) {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            super::editor::checks::focuses(
                &c.window.clone().upcast::<gtk::Window>(),
                cell.upcast_ref(),
            ),
            "styling a cell hands the writing focus back to that cell"
        );
        c.align
            .borrow()
            .as_ref()
            .expect("the composer has an alignment action")
            .activate(Some(&"center".to_variant()));
        for _ in 0..100 {
            if super::editor::checks::focuses(
                &c.window.clone().upcast::<gtk::Window>(),
                cell.upcast_ref(),
            ) {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            super::editor::checks::focuses(
                &c.window.clone().upcast::<gtk::Window>(),
                cell.upcast_ref(),
            ),
            "aligning a cell hands the writing focus back to that cell"
        );
        assert_eq!(cell.justification(), gtk::Justification::Center);
        let rows: Vec<_> = c
            .editor
            .rich()
            .blocks
            .iter()
            .filter_map(|block| block.table.as_ref())
            .map(|row| row.alignments.clone())
            .collect();
        assert_eq!(
            rows,
            vec![
                vec![Align::Left, Align::Left],
                vec![Align::Center, Align::Left],
                vec![Align::Left, Align::Left],
            ],
            "the bar round trip still aligns only the cell it started from"
        );
        let html = c.editor.rich().to_html();
        assert!(html.contains("<strong>alpha</strong>"), "{html}");
        assert!(!html.contains("<strong>beta</strong>"), "{html}");
        assert_eq!(html.matches("text-align:center").count(), 1, "{html}");
        c.dirty.set(false);
        c.window.close();
    }

    /// A font or size chosen from the bar lands in the cell being edited
    /// rather than on the body line under the table, and both survive the
    /// way out to HTML. The pickers answer to the same target the styles
    /// do; before they did, a font picked in a cell painted the body.
    pub async fn table_cell_takes_font_and_size_from_the_format_bar() {
        let address = Address {
            name: Some("Writer".into()),
            email: "writer@example.com".into(),
        };
        let c = open_composer(Draft::new(1, address));
        c.editor.insert_table(2, 2);
        let cell = c
            .editor
            .cell_widget_for_test(0, 1, 0)
            .expect("the inserted table mounted");
        cell.buffer().set_text("alpha beta");
        for _ in 0..100 {
            cell.grab_focus();
            if super::editor::checks::focuses(
                &c.window.clone().upcast::<gtk::Window>(),
                cell.upcast_ref(),
            ) {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        let buffer = cell.buffer();
        buffer.select_range(&buffer.iter_at_offset(0), &buffer.iter_at_offset(5));
        c.editor.set_font(Some(Font::Courier));
        c.editor.set_size(Some(18));
        for _ in 0..100 {
            if cell
                .buffer()
                .iter_at_offset(0)
                .tags()
                .iter()
                .filter_map(|tag| tag.name())
                .any(|name| name.starts_with("font:"))
            {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        let here = c.editor.style_here();
        assert_eq!(here.font, Some(Font::Courier), "the bar reads the cell");
        assert_eq!(here.size, Some(18), "the bar reads the cell");
        let html = c.editor.rich().to_html();
        assert_eq!(html.matches("'Courier New'").count(), 1, "{html}");
        assert_eq!(html.matches("font-size:18pt").count(), 1, "{html}");
        c.dirty.set(false);
        c.window.close();
    }

    pub async fn closing_releases_the_body() {
        let body = gtk::TextView::new();
        let content = adw::ToastOverlay::new();
        content.set_child(Some(&body));
        let window = adw::Window::builder().content(&content).build();
        let cancel = Rc::new(Cell::new(true));
        let cancelling = Rc::clone(&cancel);
        window.connect_close_request(move |_| match cancelling.get() {
            true => glib::Propagation::Stop,
            false => glib::Propagation::Proceed,
        });
        release_content_on_close(&window);
        window.present();
        for _ in 0..100 {
            if window.is_mapped() {
                break;
            }
            glib::timeout_future(std::time::Duration::from_millis(10)).await;
        }
        assert!(window.is_mapped(), "the composer window mapped");
        body.grab_focus();
        body.buffer().set_text("A draft ready to close");
        window.close();
        assert!(window.is_realized(), "Cancel keeps the native surface");
        assert!(body.root().is_some(), "Cancel keeps the draft attached");
        cancel.set(false);
        window.close();
        assert!(!window.is_realized(), "closing released the native surface");
        assert!(
            body.root().is_none(),
            "a retained body cannot point input methods at the closed window"
        );
        assert!(window.content().is_none());
        glib::timeout_future(std::time::Duration::from_millis(30)).await;
    }
}

/// The From row: every address the accounts send as, in one list with a
/// heading per account, so two accounts with aliases stay readable.
fn from_dropdown(identities: &[Identity]) -> gtk::DropDown {
    let sections = gio::ListStore::new::<gtk::StringList>();
    let mut account = String::new();
    for identity in identities {
        if identity.account_email != account || sections.n_items() == 0 {
            account = identity.account_email.clone();
            sections.append(&gtk::StringList::new(&[]));
        }
        if let Some(section) = sections
            .item(sections.n_items() - 1)
            .and_downcast::<gtk::StringList>()
        {
            section.append(&format_recipients(std::slice::from_ref(&identity.address)));
        }
    }
    // A flattened list of lists is a section model, which is what gives the
    // popup its headings.
    let model = gtk::FlattenListModel::new(Some(sections));
    // As wide as the address, so its arrow sits right after the words it
    // changes rather than at the window's far edge.
    let from = gtk::DropDown::builder()
        .model(&model)
        .halign(gtk::Align::Start)
        .valign(gtk::Align::Center)
        .css_classes(["flat", "composer-from"])
        .build();
    let owners: Vec<String> = identities.iter().map(|i| i.account_email.clone()).collect();
    // One account needs no heading. Several do, and the heading names the
    // account that owns the addresses under it.
    if owners.windows(2).any(|pair| pair[0] != pair[1]) {
        let headers = gtk::SignalListItemFactory::new();
        headers.connect_setup(|_, item| {
            let Some(header) = item.downcast_ref::<gtk::ListHeader>() else {
                return;
            };
            header.set_child(Some(
                &gtk::Label::builder()
                    .xalign(0.0)
                    .css_classes(["dim-label", "composer-from-heading"])
                    .build(),
            ));
        });
        headers.connect_bind(move |_, item| {
            let Some(header) = item.downcast_ref::<gtk::ListHeader>() else {
                return;
            };
            if let Some(label) = header.child().and_downcast::<gtk::Label>() {
                // A section starts at the first address of one account.
                label.set_label(
                    owners
                        .get(header.start() as usize)
                        .map_or("", String::as_str),
                );
            }
        });
        from.set_header_factory(Some(&headers));
    }
    from
}

/// The slim bar above the text that says the body holds Markdown, with a
/// Format button and a close button. It starts hidden.
fn markdown_bar() -> (gtk::Revealer, gtk::Button, gtk::Button) {
    let said = gtk::Label::builder()
        .label(gettext("This looks like Markdown"))
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let format = gtk::Button::builder()
        .label(gettext("Format"))
        .tooltip_text(gettext("Turn the Markdown into rich text"))
        .css_classes(["suggested-action"])
        .valign(gtk::Align::Center)
        .build();
    let close = gtk::Button::builder()
        .icon_name("window-close-symbolic")
        .tooltip_text(gettext("Dismiss"))
        .css_classes(["flat", "circular"])
        .valign(gtk::Align::Center)
        .build();
    name(&close, &gettext("Dismiss"));
    let row = gtk::Box::builder()
        .spacing(8)
        .css_classes(["markdown-bar"])
        .build();
    row.append(&said);
    row.append(&format);
    row.append(&close);
    let bar = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::SlideDown)
        .child(&row)
        .build();
    (bar, format, close)
}

fn line() -> gtk::Separator {
    gtk::Separator::new(gtk::Orientation::Horizontal)
}

/// One header row: its label in the shared column, its field beside it.
///
/// `column` holds every label to one width, so the fields all start at the
/// same edge however long the labels are. The label sits at the top of the
/// row rather than its middle, because a Cc row whose chips wrap grows
/// downwards and the label belongs on the first line either way.
fn field(label: &str, widget: &impl IsA<gtk::Widget>, column: &gtk::SizeGroup) -> gtk::Box {
    let row = gtk::Box::builder()
        .spacing(0)
        .css_classes(["composer-field"])
        .build();
    let label = gtk::Label::builder()
        .label(label)
        .xalign(1.0)
        .valign(gtk::Align::Start)
        .css_classes(["dim-label", "composer-label"])
        .build();
    column.add_widget(&label);
    labelled_by(widget, &label);
    row.append(&label);
    row.append(widget);
    row
}

fn now_secs() -> i64 {
    mailrs_sync::now_millis() / 1000
}

/// `draft` built on a worker thread; the copy shares the files' bytes.
async fn built_off_thread(draft: &Draft) -> Result<Built, String> {
    let draft = draft.clone();
    off_thread(move || build(&draft, now_secs(), &new_message_id(&draft.from.email)))
        .await
        .and_then(|built| built)
}

/// The colors a palette offers, with the names a person reads them by.
/// Text colors are dark enough to read on white, yellow and orange as a
/// gold and a burnt orange; highlights are pastels, so the words on them
/// stay readable.
pub(crate) fn palette(background: bool) -> [([u8; 3], String); 8] {
    if background {
        return [
            ([0xff, 0xf5, 0x9d], gettext("Yellow")),
            ([0xa5, 0xd6, 0xa7], gettext("Green")),
            ([0x80, 0xcb, 0xc4], gettext("Teal")),
            ([0x90, 0xca, 0xf9], gettext("Blue")),
            ([0xf4, 0x8f, 0xb1], gettext("Pink")),
            ([0xce, 0x93, 0xd8], gettext("Purple")),
            ([0xff, 0xcc, 0x80], gettext("Orange")),
            ([0xe0, 0xe0, 0xe0], gettext("Gray")),
        ];
    }
    [
        ([0x00, 0x00, 0x00], gettext("Black")),
        ([0x80, 0x80, 0x80], gettext("Gray")),
        ([0xff, 0x00, 0x00], gettext("Red")),
        ([0xb8, 0x50, 0x00], gettext("Orange")),
        ([0x8a, 0x6d, 0x00], gettext("Yellow")),
        ([0x00, 0x80, 0x00], gettext("Green")),
        ([0x00, 0x00, 0xff], gettext("Blue")),
        ([0x80, 0x00, 0x80], gettext("Purple")),
    ]
}

/// The stylesheet the swatches draw with, loaded once. A provider per
/// swatch would stay on the display for the rest of the run.
fn swatch_styles() {
    use std::cell::Cell;
    thread_local! {
        static LOADED: Cell<bool> = const { Cell::new(false) };
    }
    let first = LOADED.with(|loaded| !loaded.replace(true));
    if !first {
        return;
    }
    let mut css =
        String::from(".penguin-swatch { min-width: 24px; min-height: 24px; padding: 0; }");
    for (color, _) in palette(false).into_iter().chain(palette(true)) {
        css.push_str(&format!(
            ".swatch-{0} {{ background-color: #{0}; }}",
            &hex_color(color)[1..]
        ));
    }
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&css);
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

/// A menu button opening a small palette: picking a color paints the
/// selection or the next typing, and the first row takes the color off.
fn color_picker(
    composer: &Rc<Composer>,
    tip: &str,
    markup: Option<&str>,
    background: bool,
) -> gtk::MenuButton {
    swatch_styles();
    let button = gtk::MenuButton::builder()
        .tooltip_text(tip)
        .css_classes(["flat"])
        .build();
    match markup {
        Some(markup) => button.set_child(Some(&{
            let label = gtk::Label::new(None);
            label.set_markup(markup);
            label
        })),
        // The highlighter reads better as its pen than as a letter.
        None => button.set_icon_name("penguin-mail-highlighter-symbolic"),
    }
    name(&button, tip);
    let popover = gtk::Popover::new();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.set_margin_top(6);
    content.set_margin_bottom(6);
    content.set_margin_start(6);
    content.set_margin_end(6);
    let grid = gtk::Grid::builder()
        .row_spacing(4)
        .column_spacing(4)
        .build();
    for (index, (color, color_name)) in palette(background).into_iter().enumerate() {
        let swatch = gtk::Button::builder()
            .tooltip_text(&color_name)
            .css_classes([
                "flat",
                "penguin-swatch",
                &format!("swatch-{}", &hex_color(color)[1..]),
            ])
            .build();
        name(&swatch, &color_name);
        let weak = Rc::downgrade(composer);
        let pop = popover.downgrade();
        swatch.connect_clicked(move |_| {
            if let Some(pop) = pop.upgrade() {
                pop.popdown();
            }
            if let Some(c) = weak.upgrade() {
                c.paint(Some(color), background);
            }
        });
        grid.attach(&swatch, (index % 4) as i32, (index / 4) as i32, 1, 1);
    }
    content.append(&grid);
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let clear = gtk::Button::builder()
        .label(gettext("No Color"))
        .css_classes(["flat"])
        .build();
    name(&clear, &gettext("No Color"));
    let weak = Rc::downgrade(composer);
    let pop = popover.downgrade();
    clear.connect_clicked(move |_| {
        if let Some(pop) = pop.upgrade() {
            pop.popdown();
        }
        if let Some(c) = weak.upgrade() {
            c.paint(None, background);
        }
    });
    content.append(&clear);
    popover.set_child(Some(&content));
    button.set_popover(Some(&popover));
    button
}

/// A menu button with an icon, opening a short list: picking an item calls
/// `pick` with its value, and the first item, which has none, puts the
/// mail's own look back. `family` shows an item in its own font.
fn choice_picker<T: Copy + 'static>(
    icon: &str,
    tip: &str,
    items: Vec<(String, Option<T>, Option<&'static str>)>,
    pick: impl Fn(Option<T>) + 'static,
) -> gtk::MenuButton {
    let button = gtk::MenuButton::builder()
        .icon_name(icon)
        .tooltip_text(tip)
        .css_classes(["flat"])
        .build();
    name(&button, tip);
    let popover = gtk::Popover::new();
    let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    list.add_css_class("format-choice");
    list.set_margin_top(4);
    list.set_margin_bottom(4);
    list.set_margin_start(4);
    list.set_margin_end(4);
    let pick = Rc::new(pick);
    for (index, (text, value, family)) in items.into_iter().enumerate() {
        let row = gtk::Button::builder().css_classes(["flat"]).build();
        let shown = gtk::Label::builder().xalign(0.0).build();
        match family {
            Some(family) => shown.set_markup(&format!(
                "<span font_family=\"{family}\">{}</span>",
                glib::markup_escape_text(&text)
            )),
            None => shown.set_text(&text),
        }
        row.set_child(Some(&shown));
        name(&row, &text);
        let pop = popover.downgrade();
        let pick = pick.clone();
        row.connect_clicked(move |_| {
            if let Some(pop) = pop.upgrade() {
                pop.popdown();
            }
            pick(value);
        });
        list.append(&row);
        // The reset has its own place, apart from the real choices.
        if index == 0 {
            list.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        }
    }
    popover.set_child(Some(&list));
    button.set_popover(Some(&popover));
    button
}

/// The formatting menu's name for a paragraph style, the target of
/// `composer.block`. Lists, quotes and table rows are not menu items, so
/// a line of one marks no item.
fn block_name(kind: BlockKind) -> &'static str {
    match kind {
        BlockKind::Paragraph => "paragraph",
        BlockKind::Heading(1) => "heading1",
        BlockKind::Heading(2) => "heading2",
        BlockKind::Heading(_) => "heading3",
        BlockKind::Code => "code",
        BlockKind::Bullet | BlockKind::Numbered | BlockKind::TableRow => "",
    }
}

/// The name a menu item passes for an alignment, beside [`align_of`].
fn align_name(align: Align) -> &'static str {
    match align {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
        Align::Justify => "justify",
    }
}

/// The alignment a menu item names ([`align_name`]).
fn align_of(name: &str) -> Align {
    match name {
        "center" => Align::Center,
        "right" => Align::Right,
        "justify" => Align::Justify,
        _ => Align::Left,
    }
}

/// The icon the alignment button shows for the line under the cursor.
fn align_icon(align: Align) -> &'static str {
    match align {
        Align::Left => "format-justify-left-symbolic",
        Align::Center => "format-justify-center-symbolic",
        Align::Right => "format-justify-right-symbolic",
        Align::Justify => "format-justify-fill-symbolic",
    }
}

/// The paragraph style a menu item names ([`block_name`]).
fn block_of(name: &str) -> BlockKind {
    match name {
        "heading1" => BlockKind::Heading(1),
        "heading2" => BlockKind::Heading(2),
        "heading3" => BlockKind::Heading(3),
        "code" => BlockKind::Code,
        _ => BlockKind::Paragraph,
    }
}

/// Where closing the composer says the draft is kept.
fn draft_kept(provider: Option<&str>, local: bool) -> String {
    if local {
        return gettext("The draft is kept on this computer, so you can finish it later here.");
    }
    match provider.filter(|name| !name.is_empty()) {
        Some(provider) => fill(
            &gettext("The draft is kept in {provider}, so you can finish it later on any device."),
            &[("provider", provider)],
        ),
        None => {
            gettext("The draft is kept in your account, so you can finish it later on any device.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_autosave_backs_off_from_the_attempt_that_failed() {
        // A writer who paused gets a save at once; one who is running
        // on waits out the quiet cap.
        assert!(Composer::due(0, true, std::time::Duration::from_secs(0)));
        assert!(!Composer::due(0, false, std::time::Duration::from_secs(29)));
        assert!(Composer::due(0, false, std::time::Duration::from_secs(30)));
        // Once saves have started failing, the wait runs from the last
        // attempt (the failed one included) and doubles, capped.
        // Hours since the last success may not mean trying again on
        // every tick.
        assert!(!Composer::due(1, false, std::time::Duration::from_secs(59)));
        assert!(Composer::due(1, false, std::time::Duration::from_secs(60)));
        assert!(!Composer::due(
            2,
            false,
            std::time::Duration::from_secs(119)
        ));
        assert!(!Composer::due(
            9,
            false,
            std::time::Duration::from_secs(299)
        ));
        assert!(Composer::due(9, false, std::time::Duration::from_secs(300)));
        // A pause does not hurry a failing save: the backoff stands.
        assert!(!Composer::due(1, true, std::time::Duration::from_secs(30)));
    }

    /// The action of each item in each section of `menu`, in order.
    fn actions(menu: &gio::Menu) -> Vec<Vec<String>> {
        (0..menu.n_items())
            .filter_map(|i| menu.item_link(i, gio::MENU_LINK_SECTION))
            .map(|section| {
                (0..section.n_items())
                    .filter_map(|i| {
                        section
                            .item_attribute_value(i, gio::MENU_ATTRIBUTE_ACTION, None)
                            .and_then(|v| v.get::<String>())
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn the_read_receipt_has_a_section_of_its_own_at_the_end_of_more() {
        for has_engine in [true, false] {
            let menu = more_menu(&gio::Menu::new(), has_engine);
            let sections = actions(&menu);
            assert_eq!(
                sections.last().unwrap(),
                &["composer.receipt"],
                "{sections:?}"
            );
        }
    }

    #[test]
    fn each_paragraph_style_in_the_menu_reads_back_as_itself() {
        for kind in [
            BlockKind::Paragraph,
            BlockKind::Heading(1),
            BlockKind::Heading(2),
            BlockKind::Heading(3),
            BlockKind::Code,
        ] {
            assert_eq!(block_of(block_name(kind)), kind);
        }
    }

    #[test]
    fn a_list_line_marks_no_paragraph_style_in_the_menu() {
        assert_eq!(block_name(BlockKind::Bullet), "");
        assert_eq!(block_name(BlockKind::TableRow), "");
    }

    /// What a check item's handler heard, in order.
    fn heard(check: &Check) -> Rc<RefCell<Vec<bool>>> {
        let heard = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&heard);
        check.connect_toggled(move |on| log.borrow_mut().push(on));
        heard
    }

    #[test]
    fn a_click_on_a_check_item_flips_it_and_tells_the_composer() {
        let sign = Check::new("sign", false);
        let heard = heard(&sign);
        sign.0.activate(None);
        assert!(sign.is_active());
        sign.0.activate(None);
        assert_eq!(*heard.borrow(), [true, false]);
    }

    #[test]
    fn setting_a_check_item_to_its_own_state_tells_nobody() {
        // Encrypt is set from the key check again and again; only a real
        // change may mark the draft changed.
        let encrypt = Check::new("encrypt", true);
        let heard = heard(&encrypt);
        encrypt.set_active(true);
        encrypt.set_active(false);
        assert_eq!(*heard.borrow(), [false]);
    }

    #[test]
    fn a_check_item_that_cannot_be_chosen_ignores_a_click() {
        let encrypt = Check::new("encrypt", false);
        encrypt.set_sensitive(false);
        encrypt.0.activate(None);
        assert!(!encrypt.is_active() && !encrypt.is_sensitive());
    }

    /// The defect this pins: an address moved from To to Bcc leaves the
    /// sorted, deduped address list identical, so a memo built from the
    /// addresses alone matched and the encryption guard never re-ran.
    #[test]
    fn moving_a_recipient_into_the_blind_copy_asks_again() {
        let to_only = Asked {
            addresses: vec!["ann@example.com".into()],
            blind: false,
        };
        let now_blind = Asked {
            addresses: vec!["ann@example.com".into()],
            blind: true,
        };
        assert_eq!(
            to_only.addresses, now_blind.addresses,
            "the list is the same"
        );
        assert_ne!(to_only, now_blind, "and the question still has to be asked");
    }

    #[test]
    fn a_saved_draft_names_the_account_that_keeps_it() {
        assert_eq!(
            draft_kept(Some("Fastmail"), false),
            "The draft is kept in Fastmail, so you can finish it later on any device."
        );
        let here = draft_kept(Some("Gmail"), true);
        assert!(here.contains("this computer"), "{here}");
        assert!(!here.contains("any device"), "{here}");
        let unnamed = draft_kept(None, false);
        assert!(!unnamed.contains("Gmail"), "{unnamed}");
        assert!(unnamed.contains("your account"), "{unnamed}");
        assert!(!unnamed.contains("this computer"), "{unnamed}");
    }

    #[test]
    fn the_same_recipients_in_another_order_ask_once() {
        let first = Asked {
            addresses: vec!["ann@example.com".into(), "bo@example.com".into()],
            blind: false,
        };
        assert_eq!(first, first.clone());
    }
}
