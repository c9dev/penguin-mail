//! `ffi`'s adapter of the thread run's two ports, beside the GTK
//! window's in `app/src/ui/window/thread.rs`.
//!
//! The store and server calls are `client`'s [`CoreThread`], which the
//! window shares. The settings are the person's, through [`Preferences`].
//! What the first native window leaves out answers "none": invitation
//! cards, translation, read receipts, booking cards, the engine for
//! signed and encrypted mail, sender photos and logos, and the pictures
//! on the attachment rows. The pictures a body names by `cid:` come
//! through `client`'s inline cache, which the GTK window shares.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use mailrs_client::core::Core;
use mailrs_client::invitation::strip::Strip;
use mailrs_client::invitation::{AddTo, Showing};
use mailrs_client::open_thread::core_thread::CoreThread;
use mailrs_client::open_thread::pictures::Inline;
use mailrs_client::open_thread::run::{
    self, Answer, BookingCards, Card, Desk, Effects, Fetched, InlinePictures, ReceiptCard, Stored,
};
use mailrs_client::open_thread::{Cleaned, OpenThread, Parsed, ToClean, Translation, Unsent};
use mailrs_client::picture_size::small_enough;
use mailrs_client::press::aftermath::Cause;
use mailrs_client::press::triage::Cancel;
use mailrs_client::press::{self, PressEffects, Question};
use mailrs_client::protection::Read;
use mailrs_client::sender_warning::{Judged, Received, Warned};
use mailrs_client::sending::Clock;
use mailrs_client::settings::RemoteImages;
use mailrs_client::wanted::Screen;
use mailrs_domain::invitation::Invitation;
use mailrs_domain::{
    Account, AccountId, Attachment, EpochMillis, FlagColor, MessageBody, MessageMeta, Target,
};
use mailrs_store::image_senders::ImageSender;
use mailrs_store::outbox::Queued;
use mailrs_sync::{History, MailAction, MovedFrom, Opened, Spot};

use super::{Holding, ThreadSink, View};
use crate::actions::after_mail;
use crate::listing::OwnerClock;
use crate::owner::{Owned, Preferences};

/// What the desk answers from without waiting: the accounts' addresses
/// and the senders whose pictures may load, read with each thread's
/// stored copy.
#[derive(Default)]
struct Known {
    accounts: Vec<Account>,
    image_senders: Vec<ImageSender>,
}

/// One conversation's ports, as its runs see them.
pub(super) struct Ports {
    pub(super) core: Rc<Core>,
    /// What the owner keeps, which a read mark brings in line as an
    /// action does. Weak, since the owner keeps the conversation.
    owned: Weak<Owned>,
    reads: CoreThread,
    settings: Rc<dyn Preferences>,
    view: Rc<View>,
    /// Itself, for the runs that start others over the same ports.
    me: RefCell<Weak<Ports>>,
    clock: OwnerClock,
    /// Whether the person is looking at the conversation, as Swift last
    /// said.
    pub(super) viewed: Cell<bool>,
    pictures: Rc<Inline>,
    known: RefCell<Known>,
    #[cfg_attr(not(feature = "fake"), allow(dead_code))]
    pub(super) hold: Option<Holding>,
    /// The scratch copies this conversation's previews wrote.
    pub(super) scratch: mailrs_client::attachments::scratch::Scratch,
    /// Where they go.
    pub(super) previews: std::path::PathBuf,
    /// The picture shrinker and the row pictures kept, which the owner
    /// shares across conversations.
    owned_pictures: Weak<Owned>,
}

impl Ports {
    /// Another window hid the band for a sender: this one reads the
    /// hidden senders again and draws what it shows.
    pub(crate) fn hidden_lists_changed(&self) {
        self.view
            .know_hidden_lists(self.settings.settings().hidden_list_notices);
        self.view.render();
    }

    /// Tells Swift the calendar copy changed under whatever reads it, and
    /// sends the changes waiting to go, as the GTK window's reload and push
    /// do.
    pub(crate) fn calendar_changed(&self) {
        if let Some(owned) = self.owned.upgrade() {
            owned.calendar_changed();
            owned.calendars_now();
        }
    }

    /// Shows the calendar on the event `spot` names. False when the owner is
    /// gone.
    pub(crate) async fn show_event(&self, spot: &crate::calendar::EventSpotData) -> bool {
        match self.owned.upgrade() {
            Some(owned) => owned.show_calendar_on(spot).await,
            None => false,
        }
    }

    /// What Grant Access asks for the calendar of `account_id`: none when
    /// the account has no calendar to read or has allowed it.
    pub(crate) async fn calendar_access(
        &self,
        account_id: AccountId,
    ) -> Option<crate::PermissionAskData> {
        let owned = self.owned.upgrade()?;
        let running = owned.core.account(account_id);
        let offers =
            mailrs_client::offered::offers_for(running.as_ref().map(|sync| sync.services()));
        let withheld =
            mailrs_client::offered::withheld_for(running.as_ref().map(|sync| sync.services()));
        if !mailrs_client::permission::card_offers_calendar_access(offers, withheld) {
            return None;
        }
        super::permission_ask_for(
            &owned,
            account_id,
            mailrs_client::permission::Permission::Calendar,
        )
        .await
    }

    pub(super) fn new(owned: &Rc<Owned>, view: Rc<View>, hold: Option<Holding>) -> Ports {
        Ports {
            core: Rc::clone(&owned.core),
            owned: Rc::downgrade(owned),
            reads: CoreThread::new(Rc::clone(&owned.core)),
            settings: Rc::clone(&owned.settings),
            view,
            me: RefCell::default(),
            clock: OwnerClock {
                core: Rc::clone(&owned.core),
                tasks: owned.tasks.spawner(),
            },
            viewed: Cell::new(false),
            pictures: Rc::clone(&owned.pictures),
            known: RefCell::default(),
            hold,
            scratch: Default::default(),
            previews: owned.previews.clone(),
            owned_pictures: Rc::downgrade(owned),
        }
    }

    /// Starts `work` among the owner's tasks.
    pub(super) fn spawn(&self, work: LocalBoxFuture<'static, ()>) {
        self.clock.spawn(work);
    }

    /// Remembers which `Rc` holds these ports.
    pub(super) fn know_self(self: &Rc<Self>) {
        *self.me.borrow_mut() = Rc::downgrade(self);
    }

    pub(super) fn me(&self) -> Option<Rc<Ports>> {
        self.me.borrow().upgrade()
    }

    /// The owner, while it lives.
    pub(super) fn owner(&self) -> Option<Rc<Owned>> {
        self.owned.upgrade()
    }

    /// The account's own address and every address it sends as.
    pub(super) fn sender_addresses(&self, account_id: AccountId) -> (String, Vec<String>) {
        let account = self
            .known
            .borrow()
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .map(|a| a.email.clone())
            .unwrap_or_default();
        let mine = self
            .settings
            .settings()
            .senders(&account)
            .into_iter()
            .map(|a| a.email)
            .collect();
        (account, mine)
    }

    /// Keeps that the list band stays hidden for `email`.
    /// Hides the band for `email`, through the owner so every other
    /// conversation hears of it. Without one, as when the app is closing,
    /// the setting is still kept.
    pub(super) fn hide_list_notice(&self, email: String) {
        let change = mailrs_client::settings::Change::HideListNotice { email };
        match self.owner() {
            Some(owned) => {
                owned.change_settings(change);
            }
            None => {
                self.settings.change(change);
            }
        }
    }

    pub(super) fn reads(&self) -> &CoreThread {
        &self.reads
    }

    pub(super) fn view(&self) -> &Rc<View> {
        &self.view
    }

    fn sink(&self) -> &Arc<dyn ThreadSink> {
        &self.view.sink
    }

    /// Fetches `attachment` of `message_id` and writes it to `to`.
    pub(super) async fn save_attachment(
        &self,
        account_id: AccountId,
        message_id: String,
        attachment: &Attachment,
        source: mailrs_client::attachments::Source,
        to: String,
    ) -> anyhow::Result<()> {
        let data = self
            .bytes(account_id, message_id, attachment, source)
            .await?;
        self.core
            .call(
                async move { tokio::task::spawn_blocking(move || std::fs::write(to, data)).await? },
            )
            .await
    }
}

impl Ports {
    /// The senders whose pictures may load, as last read.
    pub(super) fn image_senders(&self) -> Vec<ImageSender> {
        self.known.borrow().image_senders.clone()
    }

    pub(super) fn set_image_senders(&self, list: Vec<ImageSender>) {
        self.known.borrow_mut().image_senders = list;
    }
}

impl Screen for Ports {
    fn is_showing(&self, target: &Target) -> bool {
        self.view.is_showing(target)
    }
}

impl Desk for Ports {
    fn open_thread(&self, read: &mut dyn FnMut(&OpenThread)) {
        self.view.read(read);
    }

    fn start_loading(&self) -> u64 {
        self.view.start_loading()
    }

    fn still_loading(&self, ticket: u64) -> bool {
        self.view.still_loading(ticket)
    }

    fn own_addresses(&self) -> Vec<String> {
        let ids: Vec<AccountId> = self
            .known
            .borrow()
            .accounts
            .iter()
            .map(|account| account.id)
            .collect();
        ids.into_iter()
            // The account's own address is among those it sends as.
            .flat_map(|id| self.sender_addresses(id).1)
            .collect()
    }

    fn me(&self, account_id: AccountId) -> Vec<String> {
        self.known
            .borrow()
            .accounts
            .iter()
            .find(|account| account.id == account_id)
            .map(|account| vec![account.email.clone()])
            .unwrap_or_default()
    }

    fn several_addresses(&self) -> bool {
        let known = self.known.borrow();
        let addresses: Vec<String> = known
            .accounts
            .iter()
            .filter(|account| !account.mail_off)
            .flat_map(|account| self.sender_addresses(account.id).1)
            .collect();
        mailrs_client::render::several_addresses(addresses.iter().map(String::as_str))
    }

    fn images_allowed(&self, senders: &[String]) -> bool {
        let remote = self.settings.settings().remote_images;
        mailrs_client::images::allowed_for(remote, &self.known.borrow().image_senders, senders)
    }

    fn images_always_allowed(&self) -> bool {
        self.settings.settings().remote_images == RemoteImages::Always
    }

    fn photos(
        &self,
        _senders: &[String],
        _checked: &HashSet<String>,
    ) -> mailrs_client::render::Photos {
        mailrs_client::render::Photos::default()
    }

    fn is_vip(&self, email: &str) -> bool {
        self.settings.settings().is_vip(email)
    }

    fn invitation_off_calendar(&self) -> Option<Invitation> {
        self.view.invitation_off_calendar()
    }

    fn translation_destination(&self) -> Result<String, String> {
        CoreThread::translation_destination(&self.settings.settings())
    }

    fn preferences(&self) -> run::Preferences {
        run::Preferences::of(&self.settings.settings())
    }

    fn viewed(&self) -> bool {
        self.viewed.get()
    }
}

impl Effects for Ports {
    fn stored(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<Stored, String>> {
        Box::pin(async move {
            // The desk answers `me` and `images_allowed` from these as soon
            // as the stored copy is in, as the GTK window does from what
            // the app holds.
            let known = self
                .core
                .read(|c| {
                    Ok(Known {
                        accounts: mailrs_store::accounts::list_accounts(c)?,
                        image_senders: mailrs_store::image_senders::list(c)?,
                    })
                })
                .await;
            match known {
                Ok(known) => *self.known.borrow_mut() = known,
                Err(err) => {
                    tracing::warn!(error = %err, "could not read the accounts for a thread")
                }
            }
            self.reads.stored(account_id, thread_id).await
        })
    }

    fn ensure_thread(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<(), String>> {
        self.reads.ensure_thread(account_id, thread_id)
    }

    fn thread_messages(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<Vec<MessageMeta>, String>> {
        self.reads.thread_messages(account_id, thread_id)
    }

    fn bodies(
        &self,
        account_id: AccountId,
        message_ids: Vec<String>,
    ) -> Answer<'_, Vec<(String, Result<MessageBody, String>)>> {
        #[cfg(feature = "fake")]
        if let Some(hold) = self
            .hold
            .as_ref()
            .and_then(|h| h.bodies(message_ids.clone()))
        {
            let answer = self.reads.bodies(account_id, message_ids);
            return Box::pin(async move {
                let answer = answer.await;
                hold.await;
                answer
            });
        }
        self.reads.bodies(account_id, message_ids)
    }

    fn checked_senders(
        &self,
        _account_id: AccountId,
        _thread_id: String,
    ) -> Answer<'_, HashSet<String>> {
        // Only the senders' logos read it, and no photo is drawn here.
        Box::pin(async { HashSet::new() })
    }

    fn clean(&self, html: ToClean) -> Answer<'_, HashMap<String, Cleaned>> {
        self.reads.clean(html)
    }

    fn parse_loose(&self, raw: Arc<Vec<u8>>) -> Answer<'_, Parsed> {
        self.reads.parse_loose(raw)
    }

    fn inline_images(
        &self,
        account_id: AccountId,
        bodies: Vec<(String, Arc<MessageBody>)>,
    ) -> Answer<'_, InlinePictures> {
        Box::pin(async move {
            match self.core.account(account_id) {
                Some(sync) => self.pictures.fetch(account_id, &sync, &bodies).await,
                // Nothing will come, so the page may stop waiting.
                None => bodies
                    .into_iter()
                    .map(|(id, _)| (id, HashMap::new()))
                    .collect(),
            }
        })
    }

    fn thumbnails(
        &self,
        account_id: AccountId,
        bodies: Vec<(String, Arc<MessageBody>)>,
    ) -> Answer<'_, HashMap<String, String>> {
        Box::pin(async move {
            let Some(owned) = self.owned_pictures.upgrade() else {
                return HashMap::new();
            };
            // Until Swift hands over its shrinker the rows keep their
            // paperclips.
            let Some(scaler) = owned.scaler.borrow().clone() else {
                return HashMap::new();
            };
            let Some(sync) = self.core.account(account_id) else {
                return HashMap::new();
            };
            let shrink: mailrs_client::attachments::Shrink = Arc::new(move |bytes| {
                if !small_enough(&bytes) {
                    return None;
                }
                let png = scaler.shrink(bytes, mailrs_client::attachments::THUMBNAIL_EDGE)?;
                Some(mailrs_client::attachments::Shrunk {
                    row: mailrs_client::attachments::data_uri("image/png", &png),
                    // The Mac app has no All Attachments page.
                    tile: None,
                })
            });
            mailrs_client::attachments::thumbnails(
                &self.core,
                &owned.thumbnails,
                account_id,
                &sync,
                &bodies,
                shrink,
            )
            .await
        })
    }

    fn open_invitation(
        &self,
        account_id: AccountId,
        message_id: String,
        ics: String,
    ) -> Answer<'_, Result<Option<Opened>, String>> {
        self.reads.open_invitation(account_id, message_id, ics)
    }

    fn busy(
        &self,
        account_id: AccountId,
        invitation: Invitation,
    ) -> Answer<'_, Result<Vec<String>, String>> {
        self.reads.busy(account_id, invitation)
    }

    fn series(
        &self,
        account_id: AccountId,
        invitation: Invitation,
    ) -> Answer<'_, Result<Option<String>, String>> {
        self.reads.series(account_id, invitation)
    }

    fn add_targets(&self, account_id: AccountId) -> Answer<'_, Result<Vec<AddTo>, String>> {
        // The native window asks the account for its calendars; a mailbox
        // with none answers an empty list and the card hands the file on.
        let running = self.core.account(account_id);
        let services = running.as_ref().map(|sync| sync.services());
        let usable = mailrs_client::offered::offers_for(services).calendar
            && !mailrs_client::offered::withheld_for(services).calendar;
        self.reads.add_targets(account_id, usable)
    }

    fn on_calendar(
        &self,
        account_id: AccountId,
        invitation: Invitation,
    ) -> Answer<'_, Result<Option<Spot>, String>> {
        let read = self.reads.on_calendar(account_id, invitation);
        Box::pin(async move {
            let found = read.await;
            // A test holds the answer here to close the conversation under it.
            self.acted("calendar_read").await;
            found
        })
    }

    fn strip(
        &self,
        account_id: AccountId,
        invitation: Invitation,
        at: Option<EpochMillis>,
    ) -> Answer<'_, Result<Option<Strip>, String>> {
        self.reads.strip(account_id, invitation, at)
    }

    fn flag_color(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<Option<FlagColor>, String>> {
        self.reads.flag_color(account_id, thread_id)
    }

    fn translate(
        &self,
        into: String,
        pieces: Vec<String>,
    ) -> Answer<'_, Result<Vec<Option<String>>, String>> {
        Box::pin(async move {
            let answer = self
                .reads
                .translate(&self.settings.settings(), into, pieces)
                .await;
            self.acted("translate").await;
            answer
        })
    }

    fn sleep(&self, seconds: u32) -> Answer<'_, ()> {
        #[cfg(feature = "fake")]
        if let Some(hold) = self.hold.as_ref().and_then(|h| h.sleep(seconds)) {
            return hold;
        }
        self.clock.sleep(Duration::from_secs(u64::from(seconds)))
    }

    fn queued(&self, id: i64) -> Answer<'_, Result<Option<Queued>, String>> {
        self.reads.queued(id)
    }

    fn receipt_answered(
        &self,
        account_id: AccountId,
        message_id: String,
    ) -> Answer<'_, Result<bool, String>> {
        self.reads.receipt_answered(account_id, message_id)
    }

    fn pictures_seen(
        &self,
        account_id: AccountId,
        held: Vec<String>,
        loaded: Vec<String>,
    ) -> Answer<'_, ()> {
        self.reads.pictures_seen(account_id, held, loaded)
    }

    fn receipt_kept(&self, account_id: AccountId, message_id: String) -> Answer<'_, ()> {
        self.reads.receipt_kept(account_id, message_id)
    }

    fn bookings(
        &self,
        account_id: AccountId,
        thread_id: String,
        bodies: Vec<(String, Arc<MessageBody>)>,
    ) -> Answer<'_, Result<BookingCards, String>> {
        let reader = mailrs_client::booking_reader::off_computer(&self.settings.settings().ai);
        self.reads.bookings(account_id, thread_id, bodies, reader)
    }

    fn warnings(
        &self,
        account_id: AccountId,
        own: Vec<String>,
        received: Vec<Received>,
    ) -> Answer<'_, Result<Judged, String>> {
        self.reads.warnings(account_id, own, received)
    }

    fn know_sender(&self, address: String, known: bool) -> Answer<'_, Result<(), String>> {
        self.reads.know_sender(address, known)
    }

    fn answer_receipt(
        &self,
        account_id: AccountId,
        message_id: String,
        send: bool,
    ) -> Answer<'_, Result<(), String>> {
        self.reads.answer_receipt(account_id, message_id, send)
    }

    fn sent_recipients(
        &self,
        account_id: AccountId,
        rfc822_msgid: String,
    ) -> Answer<'_, Result<Vec<String>, String>> {
        self.reads.sent_recipients(account_id, rfc822_msgid)
    }

    fn show(&self, thread: OpenThread) {
        self.view
            .know_hidden_lists(self.settings.settings().hidden_list_notices);
        self.view.show(thread);
    }

    fn sender_vip(&self, _vip: bool) {}

    fn messages_arrived(&self, fresh: Vec<MessageMeta>) -> Vec<String> {
        self.view.messages_arrived(&fresh)
    }

    fn replace_messages(&self, fresh: Vec<MessageMeta>) -> bool {
        self.view.replace_messages(fresh)
    }

    fn bodies_arrived(&self, fetched: Fetched) {
        self.view.bodies_arrived(fetched);
    }

    fn cleaned(&self, cleaned: HashMap<String, Cleaned>) {
        self.view.cleaned(cleaned);
    }

    fn images_arrived(&self, found: InlinePictures) {
        self.view.images_arrived(found);
    }

    fn thumbnails_arrived(&self, found: HashMap<String, String>) {
        self.view.thumbnails_arrived(found);
    }

    fn render_buttons(&self) {
        // The header buttons are Swift's own, from the list's row.
    }

    fn clear(&self) {
        self.view.clear();
    }

    fn show_invitation(&self, showing: Option<Showing>) {
        self.view.show_invitation(showing);
    }

    fn offer_calendar_access(&self, _account_id: AccountId) {
        self.view.offer_calendar_access();
    }

    fn clashes(&self, uid: String, busy: Vec<String>) {
        self.view
            .change_invitation(|held| held.set_busy(&uid, busy));
    }

    fn series_known(&self, uid: String, line: String) {
        self.view
            .change_invitation(|held| held.set_series(&uid, line));
    }

    fn add_targets_known(&self, uid: String, targets: Vec<AddTo>) {
        self.view
            .change_invitation(|held| held.set_targets(&uid, targets));
    }

    fn on_calendar_known(&self, uid: String, spot: Spot) {
        self.view.invitation_spot(&uid, spot);
    }

    fn strip_known(&self, uid: String, strip: Strip) {
        self.view
            .change_invitation(|held| held.set_strip(&uid, strip));
    }

    fn start_engines(&self) {
        self.start_engines_now();
    }

    fn translation_card(&self, card: Card) {
        self.view.translation_card(&card);
    }

    fn receipt_card(&self, card: ReceiptCard) {
        self.view.receipt_card(card);
    }

    fn warnings_known(&self, warnings: HashMap<String, Warned>) {
        self.view.warnings_known(warnings);
    }

    fn sender_known(&self, message_id: String, known: bool) {
        self.view.sender_known(&message_id, known);
    }

    fn bookings_known(&self, message_id: String, cards: Vec<mailrs_client::render::cards::Card>) {
        self.view.bookings_known(message_id, cards);
    }

    fn report_checked(&self, message_id: String, sent: bool) {
        self.view.report_checked(message_id, sent);
    }

    fn translated(&self, message_id: String, translation: Translation) {
        self.view.translated(message_id, translation);
    }

    fn keep_translations(&self, into: &str) {
        self.view.keep_translations(into);
    }

    fn turn_translation(&self, message_id: &str) -> bool {
        self.view.turn_translation(message_id)
    }

    fn engine_answered(&self, message_id: String, read: Read) -> bool {
        self.view.engine_answered(message_id, read)
    }

    fn set_flag_color(&self, color: Option<FlagColor>) {
        self.view.set_flag_color(color);
    }

    fn unsent_changed(&self, unsent: Unsent) {
        self.view.unsent_changed(unsent);
    }

    fn mark_read(&self, target: Target) {
        let marking = Marking {
            owned: self.owned.clone(),
            sink: Arc::clone(self.sink()),
            clock: self.clock.clone(),
        };
        self.spawn(Box::pin(async move {
            press::carry_out(press::read_on_opening(target), &marking).await;
        }));
    }

    fn toast(&self, text: String) {
        self.sink().toast(text);
    }
}

/// The conversation as the read mark's plan changes it. That plan only
/// acts, so the steps a press of a button can take besides answer as
/// nothing.
struct Marking {
    owned: Weak<Owned>,
    sink: Arc<dyn ThreadSink>,
    clock: OwnerClock,
}

impl PressEffects for Marking {
    fn prepare_trash(
        &self,
        _targets: Vec<Target>,
        from: MovedFrom,
    ) -> Answer<'_, Option<MovedFrom>> {
        Box::pin(async move { Some(from) })
    }

    fn move_on(&self) {}

    fn confirm(&self, _question: Question) -> Answer<'_, bool> {
        Box::pin(async { false })
    }

    fn act(
        &self,
        targets: Vec<Target>,
        action: MailAction,
        history: History,
        _words: Option<String>,
        from: MovedFrom,
    ) {
        let Some(owned) = self.owned.upgrade() else {
            return;
        };
        let sink = Arc::clone(&self.sink);
        self.clock.spawn(Box::pin(async move {
            let outcome = owned.core.act(targets, action.clone(), history, from).await;
            // What the store's events leave stale, as after the GTK
            // window's own read mark: a list its server lists reads again.
            after_mail(
                &owned,
                &owned.listener,
                Cause::Did(&action, history),
                &outcome,
            );
            if let Some(error) = outcome.first_error() {
                sink.toast(error.to_string());
            }
        }));
    }

    fn erase(&self, _targets: Vec<Target>) {}

    fn cancel(&self, _cancel: Cancel, _targets: Vec<Target>) {}

    fn toast(&self, text: String) {
        self.sink.toast(text);
    }
}
