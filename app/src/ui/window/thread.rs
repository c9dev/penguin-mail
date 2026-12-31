//! The window behind the thread run. `mailrs_client::open_thread::run` decides
//! what happens to the thread on screen and when; this file is the adapter
//! that answers its reads from the window, makes its store and Gmail calls
//! through the core, and hands its changes to the conversation view.
//!
//! The same [`Ports`] stand behind the engine run, in `pgp.rs`: both runs
//! read one view and ask the same question of it.

use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use adw::prelude::*;
use gtk::glib;
use mailrs_domain::invitation::Invitation;
use mailrs_domain::{
    AccountId, EpochMillis, FlagColor, MessageBody, MessageMeta, Target, ThreadSummary,
};
use mailrs_store::outbox::Queued;
use mailrs_sync::{History, MailAction, Opened, Spot, TriageAction};

use super::MainWindow;
use super::pictures::Pictures;
use crate::ui::conversation::ConversationView;
use mailrs_client::core::Core;
use mailrs_client::invitation::strip::Strip;
use mailrs_client::invitation::{AddTo, Showing};
use mailrs_client::open_thread::core_thread::CoreThread;
use mailrs_client::open_thread::run::{
    Answer, Card, Desk, Effects, Fetched, InlinePictures, Preferences, ReceiptCard, Stored,
    ThreadRun,
};
use mailrs_client::open_thread::{Cleaned, OpenThread, ToClean, Translation, Unsent};
use mailrs_client::protection::Read;
use mailrs_client::sender_warning::{Judged, Received, Warned};
use mailrs_client::wanted::Screen;

impl MainWindow {
    /// The thread run, with this window and `view` behind both ports.
    pub(super) fn thread_run(self: &Rc<Self>, view: &Rc<ConversationView>) -> ThreadRun {
        let ports = self.ports(view);
        ThreadRun::new(Rc::clone(&ports) as Rc<dyn Desk>, ports as Rc<dyn Effects>)
    }

    /// The window and one of its conversation views, as a run sees them.
    pub(super) fn ports(self: &Rc<Self>, view: &Rc<ConversationView>) -> Rc<Ports> {
        Rc::new(Ports {
            window: Rc::downgrade(self),
            core: Rc::clone(&self.core),
            reads: CoreThread::new(Rc::clone(&self.core)),
            view: Rc::clone(view),
            pictures: Rc::clone(&self.pictures),
        })
    }

    /// Shows the thread `summary` names in `view`, without holding up
    /// whatever the caller does next.
    pub(super) fn load_into(self: &Rc<Self>, view: Rc<ConversationView>, summary: ThreadSummary) {
        let run = self.thread_run(&view);
        view.loading_thread(Target::from_row(&summary));
        let (this, main) = (Rc::clone(self), Rc::ptr_eq(&view, &self.conversation));
        glib::spawn_future_local(async move {
            run.open(summary).await;
            // The strips need the thread to be open, which it is only now:
            // asked sooner, they found nothing to read and never came back.
            if main {
                this.refresh_task_strips();
            }
        });
    }

    /// Picks up label changes and new messages in every conversation on
    /// screen, the ones in windows of their own among them. Each keeps
    /// its own thread, so a flag or a read mark set in one shows in all.
    pub(super) fn refresh_open_thread(self: &Rc<Self>) {
        self.refresh_open_threads(|_, _| true);
    }

    /// Does the same for the conversations whose account and thread
    /// `named` accepts, and leaves the rest alone.
    pub(super) fn refresh_open_threads(self: &Rc<Self>, named: impl Fn(AccountId, &str) -> bool) {
        for view in self.views() {
            if view.read(|open| named(open.account_id, &open.thread_id)) != Some(true) {
                continue;
            }
            let run = self.thread_run(&view);
            glib::spawn_future_local(async move { run.refresh().await });
        }
    }

    /// Sends the read marks `view` kept while the person was elsewhere,
    /// each time it comes back in front of them.
    pub(super) fn watch_seen(self: &Rc<Self>, view: &Rc<ConversationView>, window: &gtk::Window) {
        let (this, weak) = (Rc::downgrade(self), Rc::downgrade(view));
        let look = Rc::new(move || {
            let (Some(this), Some(view)) = (this.upgrade(), weak.upgrade()) else {
                return;
            };
            if view.is_viewed() {
                let run = this.thread_run(&view);
                glib::spawn_future_local(async move { run.seen().await });
            }
        });
        let (mapped, active) = (Rc::clone(&look), Rc::clone(&look));
        view.page.connect_map(move |_| mapped());
        window.connect_is_active_notify(move |_| active());
        // A window that comes back in front with the message's native view
        // holding the keyboard may only lose its backdrop.
        window.connect_state_flags_changed(move |_, before| {
            if before.contains(gtk::StateFlags::BACKDROP) {
                look();
            }
        });
    }

    /// Reads the flag colour of every conversation on screen again, the
    /// ones in windows of their own among them. The store's change events
    /// do not carry the colour, so an undo needs this.
    pub(super) fn refresh_flag_color(self: &Rc<Self>) {
        for view in self.views() {
            let run = self.thread_run(&view);
            glib::spawn_future_local(async move { run.refresh_flag_color().await });
        }
    }

    /// Looks for each open invitation's event on the calendar again,
    /// after the calendar copy stored new events, so a card that offered
    /// Add to Calendar before the copy held the event offers Show in
    /// Calendar.
    pub fn calendar_read_for_threads(self: &Rc<Self>) {
        for view in self.views() {
            let run = self.thread_run(&view);
            glib::spawn_future_local(async move { run.calendar_read().await });
        }
    }

    /// Asks the conversations on `account_id` again whether their receipt
    /// question was answered, now that the account can say.
    pub(super) fn account_ready_for_threads(self: &Rc<Self>, account_id: AccountId) {
        for view in self.views() {
            let run = self.thread_run(&view);
            glib::spawn_future_local(async move { run.account_ready(account_id).await });
        }
    }

    /// Counts again what the thread's pictures did: a folded message
    /// opened, or the reader let them load.
    pub(super) fn count_pictures(self: &Rc<Self>, view: &Rc<ConversationView>) {
        let run = self.thread_run(view);
        glib::spawn_future_local(async move { run.pictures_changed().await });
    }

    /// The translation card's button.
    pub(super) fn translate_message(self: &Rc<Self>, view: &Rc<ConversationView>) {
        let run = self.thread_run(view);
        glib::spawn_future_local(async move { run.translate().await });
    }

    /// I Know This Address on a sender warning, and its Undo.
    pub(super) fn know_sender(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        message_id: String,
        known: bool,
    ) {
        let run = self.thread_run(view);
        glib::spawn_future_local(async move { run.know_sender(message_id, known).await });
    }

    /// The read receipt card's buttons. A card already at work has no
    /// message to answer for, so a second press sends nothing.
    pub(super) fn answer_receipt(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        message_id: String,
        send: bool,
    ) {
        // Only the message the card asks about, and only while it asks.
        if view.find(OpenThread::receipt_asked).as_deref() != Some(message_id.as_str()) {
            return;
        }
        let run = self.thread_run(view);
        glib::spawn_future_local(async move { run.answer_receipt(message_id, send).await });
    }
}

/// The window as a run sees it.
pub(super) struct Ports {
    pub(super) window: Weak<MainWindow>,
    pub(super) core: Rc<Core>,
    /// The store and server calls the window shares with the Mac app.
    pub(super) reads: CoreThread,
    pub(super) view: Rc<ConversationView>,
    pub(super) pictures: Rc<Pictures>,
}

impl Ports {
    fn window(&self) -> Option<Rc<MainWindow>> {
        self.window.upgrade()
    }

    fn sync(
        &self,
        account_id: AccountId,
    ) -> Result<std::sync::Arc<mailrs_client::core::Sync>, String> {
        self.core
            .account(account_id)
            .ok_or_else(|| "the account has stopped syncing".to_string())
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
        self.window()
            .map(|window| window.every_address())
            .unwrap_or_default()
    }

    fn me(&self, account_id: AccountId) -> Vec<String> {
        self.window()
            .map(|window| window.addresses_for(account_id))
            .unwrap_or_default()
    }

    fn several_addresses(&self) -> bool {
        self.window()
            .is_some_and(|window| window.several_addresses())
    }

    fn images_allowed(&self, senders: &[String]) -> bool {
        self.window()
            .is_some_and(|window| window.images_allowed_for(senders))
    }

    fn images_always_allowed(&self) -> bool {
        self.window().is_some_and(|window| {
            window
                .settings_with(|s| s.remote_images == mailrs_client::settings::RemoteImages::Always)
        })
    }

    fn photos(
        &self,
        senders: &[String],
        checked: &HashSet<String>,
    ) -> mailrs_client::render::Photos {
        self.window()
            .and_then(|window| window.app.upgrade())
            .map(|app| app.sender_photos(senders.iter().cloned(), checked))
            .unwrap_or_default()
    }

    fn is_vip(&self, email: &str) -> bool {
        self.window()
            .is_some_and(|window| window.settings_with(|s| s.is_vip(email)))
    }

    fn invitation_off_calendar(&self) -> Option<Invitation> {
        self.view
            .with_invitation(|showing| {
                showing
                    .on_calendar
                    .is_none()
                    .then(|| showing.invitation.clone())
            })
            .flatten()
    }

    fn translation_destination(&self) -> Result<String, String> {
        let window = self
            .window()
            .ok_or_else(|| "the window has closed".to_string())?;
        window.settings_with(CoreThread::translation_destination)
    }

    fn preferences(&self) -> Preferences {
        let Some(window) = self.window() else {
            return Preferences::default();
        };
        window.settings_with(Preferences::of)
    }

    fn viewed(&self) -> bool {
        self.view.is_viewed()
    }
}

impl Effects for Ports {
    fn stored(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<Stored, String>> {
        self.reads.stored(account_id, thread_id)
    }

    fn ensure_thread(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<(), String>> {
        self.reads.ensure_thread(account_id, thread_id)
    }

    fn checked_senders(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, HashSet<String>> {
        Box::pin(async move {
            self.core
                .read(move |c| mailrs_store::bodies::thread_security(c, account_id, &thread_id))
                .await
                .map(crate::logos::checked_senders)
                .unwrap_or_default()
        })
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
        self.reads.bodies(account_id, message_ids)
    }

    fn clean(&self, html: ToClean) -> Answer<'_, HashMap<String, Cleaned>> {
        self.reads.clean(html)
    }

    fn parse_loose(&self, raw: Arc<Vec<u8>>) -> Answer<'_, mailrs_client::open_thread::Parsed> {
        self.reads.parse_loose(raw)
    }

    fn inline_images(
        &self,
        account_id: AccountId,
        bodies: Vec<(String, Arc<MessageBody>)>,
    ) -> Answer<'_, InlinePictures> {
        Box::pin(async move {
            match self.sync(account_id) {
                Ok(sync) => self.pictures.inline(account_id, &sync, &bodies).await,
                // Nothing will come, so the page may stop waiting.
                Err(_) => bodies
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
            let Ok(sync) = self.sync(account_id) else {
                return HashMap::new();
            };
            self.pictures.thumbnails(account_id, &sync, &bodies).await
        })
    }

    fn open_invitation(
        &self,
        account_id: AccountId,
        message_id: String,
        ics: String,
    ) -> Answer<'_, Result<Option<Opened>, String>> {
        Box::pin(async move {
            let opened = self
                .reads
                .open_invitation(account_id, message_id, ics)
                .await;
            // Opening saved the message the invitation came in, which is
            // what gives its "Waiting for your answer" card an "Open mail"
            // door.
            if let (Ok(Some(_)), Some(win)) = (&opened, self.window()) {
                win.calendar.refresh_waiting();
            }
            opened
        })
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
        // An account with no calendar, or one that withheld it, leaves the
        // card handing the file to the desktop.
        let usable = self
            .window()
            .is_some_and(|w| w.offers(account_id).calendar && !w.withheld(account_id).calendar);
        self.reads.add_targets(account_id, usable)
    }

    fn on_calendar(
        &self,
        account_id: AccountId,
        invitation: Invitation,
    ) -> Answer<'_, Result<Option<Spot>, String>> {
        self.reads.on_calendar(account_id, invitation)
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
        let Some(window) = self.window() else {
            return Box::pin(async { Err("the window has closed".to_string()) });
        };
        let settings = window.settings_with(Clone::clone);
        self.reads.translate(&settings, into, pieces)
    }

    fn sleep(&self, seconds: u32) -> Answer<'_, ()> {
        Box::pin(glib::timeout_future_seconds(seconds))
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
        bodies: Vec<(String, std::sync::Arc<mailrs_domain::MessageBody>)>,
    ) -> Answer<'_, Result<mailrs_client::open_thread::run::BookingCards, String>> {
        let reader = self
            .window()
            .and_then(|w| w.settings_with(|s| mailrs_client::booking_reader::off_computer(&s.ai)));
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

    fn queued(&self, id: i64) -> Answer<'_, Result<Option<Queued>, String>> {
        self.reads.queued(id)
    }

    fn show(&self, thread: OpenThread) {
        self.view.show(thread, true);
    }

    fn sender_vip(&self, vip: bool) {
        self.view.set_sender_vip(vip);
    }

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

    fn thumbnails_arrived(&self, found: HashMap<String, String>) {
        self.view.thumbnails_arrived(found);
    }

    fn images_arrived(&self, found: InlinePictures) {
        self.view.images_arrived(found);
    }

    fn render_buttons(&self) {
        self.view.render_buttons();
    }

    fn clear(&self) {
        self.view.clear();
    }

    fn show_invitation(&self, showing: Option<Showing>) {
        self.view.show_invitation(showing);
    }

    fn offer_calendar_access(&self, account_id: AccountId) {
        if let Some(window) = self.window() {
            window.offer_calendar_access(&self.view, account_id);
        }
    }

    fn clashes(&self, uid: String, busy: Vec<String>) {
        self.view.clashes(&uid, &busy);
    }

    fn series_known(&self, uid: String, line: String) {
        self.view.series_known(&uid, line);
    }

    fn add_targets_known(&self, uid: String, targets: Vec<AddTo>) {
        self.view.add_targets_known(&uid, targets);
    }

    fn on_calendar_known(&self, uid: String, spot: Spot) {
        self.view.found_on_calendar(&uid, spot);
    }

    fn strip_known(&self, uid: String, strip: Strip) {
        self.view.strip_arrived(&uid, &strip);
    }

    fn start_engines(&self) {
        if let Some(window) = self.window() {
            window.start_pgp(&self.view);
        }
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

    fn translation_card(&self, card: Card) {
        self.view.translate.show(&card);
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
        if let Some(window) = self.window() {
            tracing::debug!(
                account = target.account_id,
                "visible mail queued to mark read"
            );
            window.perform(
                vec![target],
                MailAction::Triage(TriageAction::MarkRead),
                History::Skip,
                None,
            );
        }
    }

    fn toast(&self, text: String) {
        if let Some(window) = self.window() {
            window.toast(&text);
        }
    }
}
