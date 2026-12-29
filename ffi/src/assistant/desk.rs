//! The ports the assistant's tools work through, over what the owner
//! holds. `mailrs_client::assistant::run` decides what each tool does;
//! this is the adapter that gives it the Mac window's state and carries
//! out the effects it asks for, on the owner's thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use futures::future::{Either, select};
use mailrs_client::assistant::pane::{Line, Request};
use mailrs_client::assistant::run::{
    Answer, Desk, Effects, OnScreen, OpenConversation, Permission,
};
use mailrs_client::assistant::sources::Verdict;
use mailrs_client::compose::outgoing::Outgoing;
use mailrs_client::compose::{Draft, SendWhen};
use mailrs_client::press::aftermath::Cause;
use mailrs_client::protection::{Held, Standard};
use mailrs_client::sending::{SendNotices, Signature};
use mailrs_client::settings::{AccountUse, Change, Settings};
use mailrs_client::unsubscribe::{self, ListLine, RequestSent, Way};
use mailrs_client::unsubscribe_page::{Adviser, Browser, PageError, PageForm, Plan};
use mailrs_domain::{Account, AccountId, EpochMillis, Label, ThreadSummary};
use mailrs_sync::{History, MailAction, Outcome, SavedDraft, View};

use super::OpenAssistant;
use crate::events::EngineEvent;
use crate::listing::ThreadKey;
use crate::owner::Owned;

/// What the tools ask the window of without waiting for a read: the
/// accounts and their labels, and what is on screen. The assistant reads
/// them again before each tool call.
#[derive(Default)]
pub(super) struct Known {
    pub(super) accounts: Vec<Account>,
    pub(super) labels: HashMap<AccountId, Vec<Label>>,
    pub(super) on_screen: OnScreen,
    /// The account of the mailbox in view, which decides where a new
    /// message comes from when no setting does.
    pub(super) account_in_view: Option<AccountId>,
}

/// The window as the tools read it.
pub(super) struct AssistantDesk {
    pub(super) owned: Weak<Owned>,
    pub(super) known: Rc<RefCell<Known>>,
}

impl Desk for AssistantDesk {
    fn settings(&self) -> Settings {
        self.owned
            .upgrade()
            .map(|owned| owned.settings.settings())
            .unwrap_or_default()
    }

    fn accounts(&self) -> Vec<Account> {
        self.known.borrow().accounts.clone()
    }

    fn labels(&self) -> HashMap<AccountId, Vec<Label>> {
        self.known.borrow().labels.clone()
    }

    fn view(&self) -> View {
        crate::accounts::view(&self.settings(), None)
    }

    fn on_screen(&self) -> OnScreen {
        self.known.borrow().on_screen.clone()
    }

    fn default_account(&self) -> Option<AccountId> {
        let owned = self.owned.upgrade()?;
        let known = self.known.borrow();
        let settings = owned.settings.settings();
        crate::compose::with_outgoing(
            &owned.core,
            &*owned.settings,
            &settings,
            &known.accounts,
            |outgoing| outgoing.account_for(AccountUse::Assistant, known.account_in_view),
        )
    }

    fn downloads(&self) -> PathBuf {
        mailrs_client::folders::downloads()
    }

    fn file_type(&self, filename: &str, _data: &[u8]) -> String {
        crate::compose::guessed_mime(filename).to_string()
    }
}

/// What a tool call says when the app has already gone.
fn closing() -> String {
    "The app is closing.".to_string()
}

/// The answer of an effect no Mac window carries out yet.
/// One list as the card shows it: ticked once its way is known.
fn card_line(name: &str, way: &Way) -> Line {
    let ready = !matches!(way, Way::Reading);
    Line {
        name: name.to_string(),
        text: unsubscribe::line_text(way),
        request: unsubscribe::request_text(way).map(|r| Request {
            to: r.to,
            subject: r.subject,
            body: r.body,
        }),
        ticked: ready,
        ready,
    }
}

fn no_pages() -> String {
    "The Mac app does not read pages out of sight.".to_string()
}

/// What the tools ask the window to do.
pub(super) struct AssistantEffects {
    pub(super) owned: Weak<Owned>,
    pub(super) open: Weak<OpenAssistant>,
}

impl AssistantEffects {
    fn owned(&self) -> Result<Rc<Owned>, String> {
        self.owned.upgrade().ok_or_else(closing)
    }

    fn open(&self) -> Result<Rc<OpenAssistant>, String> {
        self.open.upgrade().ok_or_else(closing)
    }

    /// What outgoing mail starts from, for a message no composer holds.
    fn outgoing<T>(&self, read: impl FnOnce(&Outgoing) -> T) -> Result<T, String> {
        let owned = self.owned()?;
        let open = self.open()?;
        let known = open.known.borrow();
        let settings = owned.settings.settings();
        Ok(crate::compose::with_outgoing(
            &owned.core,
            &*owned.settings,
            &settings,
            &known.accounts,
            read,
        ))
    }
}

/// The Mac app reads no page out of sight, as its conversation's
/// Unsubscribe button does not: every page fails to load, which the
/// unsubscribe run reports as a list the person finishes in their own
/// browser.
struct NoBrowser;

impl Browser for NoBrowser {
    fn load(&self, _url: &str) -> Answer<'_, Result<PageForm, PageError>> {
        Box::pin(async { Err(PageError::Load(no_pages())) })
    }

    fn submit(&self, _plan: &Plan, _address: &str) -> Answer<'_, Result<PageForm, PageError>> {
        Box::pin(async { Err(PageError::Load(no_pages())) })
    }

    fn reread(&self) -> Answer<'_, Result<PageForm, PageError>> {
        Box::pin(async { Err(PageError::Load(no_pages())) })
    }

    fn at(&self) -> String {
        String::new()
    }
}

impl Effects for AssistantEffects {
    fn confirm(&self, question: String) -> Answer<'_, bool> {
        let Some(open) = self.open.upgrade() else {
            return Box::pin(async { false });
        };
        let answer = open.pane.borrow_mut().confirm(question);
        Box::pin(
            async move { matches!(answer.recv().await, Ok(Verdict::Once) | Ok(Verdict::Always)) },
        )
    }

    fn ask_permission(&self, account_id: AccountId, permission: Permission) {
        let (Ok(owned), Ok(open)) = (self.owned(), self.open()) else {
            return;
        };
        let spawner = owned.tasks.spawner();
        spawner.spawn(Box::pin(async move {
            if let Some(ask) =
                crate::thread::permission_ask_for(&owned, account_id, permission).await
            {
                open.sink.permission(ask);
            }
        }));
    }

    fn explain_api_off(&self, service: &str, enable_url: &str) {
        if let Ok(open) = self.open() {
            open.sink
                .api_off(service.to_string(), enable_url.to_string());
        }
    }

    fn send_later(&self, draft: Draft, at: EpochMillis) -> Result<(), String> {
        let owned = self.owned()?;
        let signature = match draft.draft_id {
            Some(_) => Signature::AsWritten,
            None => Signature::Add,
        };
        let window: Rc<dyn SendNotices> = owned.composing.clone();
        owned
            .sending
            .send_for(draft, SendWhen::At(at), signature, window);
        Ok(())
    }

    fn send_request(
        &self,
        account_id: AccountId,
        from: String,
        to: String,
        subject: String,
        body: String,
    ) -> Answer<'_, Result<RequestSent, String>> {
        Box::pin(async move {
            let owned = self.owned()?;
            let draft = crate::compose::request_draft(&owned, account_id, &from)
                .await
                .map_err(|err| err.to_string())?;
            owned.sending.send_request(draft, &to, subject, body).await
        })
    }

    fn open_page(&self, url: &str) {
        if let Ok(open) = self.open() {
            open.sink.open_url(url.to_string());
        }
    }

    fn left_list(&self, account_id: AccountId, thread_id: &str) {
        if let Ok(owned) = self.owned() {
            for thread in owned.open_threads() {
                thread.left_list_of(account_id, thread_id);
            }
        }
    }

    fn page_browser(&self) -> Rc<dyn Browser> {
        Rc::new(NoBrowser)
    }

    fn page_adviser(&self) -> Option<Box<dyn Adviser>> {
        None
    }

    /// Nothing loads on a Mac, so there is no page to ask about: a page
    /// list opens in the person's own browser once they tick it.
    fn confirm_unsubscribe_pages(&self, _urls: Vec<String>) -> Answer<'_, bool> {
        Box::pin(async { true })
    }

    fn confirm_unsubscribe(
        &self,
        lines: Vec<ListLine>,
        updates: async_channel::Receiver<(usize, Way)>,
    ) -> Answer<'_, Option<Vec<(usize, Way)>>> {
        let Some(open) = self.open.upgrade() else {
            return Box::pin(async { None });
        };
        let question = match unsubscribe::body(&lines) {
            Some(body) => format!("{}\n\n{body}", unsubscribe::heading(&lines)),
            None => unsubscribe::heading(&lines),
        };
        let shown = lines
            .iter()
            .map(|line| card_line(&line.name, &line.way))
            .collect();
        let (card, answer) = open.pane.borrow_mut().confirm_lines(question, shown);
        let mut ways: Vec<Option<Way>> = lines.into_iter().map(|line| Some(line.way)).collect();
        Box::pin(async move {
            let mut hearing = true;
            let verdict = loop {
                if !hearing {
                    break answer.recv().await;
                }
                match select(Box::pin(answer.recv()), Box::pin(updates.recv())).await {
                    Either::Left((verdict, _)) => break verdict,
                    Either::Right((Ok((at, way)), _)) => {
                        let line = card_line("", &way);
                        open.pane
                            .borrow_mut()
                            .set_line(card, at, line.text, line.request);
                        if let Some(slot) = ways.get_mut(at) {
                            *slot = Some(way);
                        }
                    }
                    Either::Right((Err(_), _)) => hearing = false,
                }
            };
            match verdict {
                Ok(Verdict::Once | Verdict::Always) => {
                    let ticked = open.pane.borrow_mut().take_ticked(card);
                    Some(
                        ticked
                            .into_iter()
                            .filter_map(|at| ways.get_mut(at)?.take().map(|way| (at, way)))
                            .collect(),
                    )
                }
                _ => None,
            }
        })
    }

    fn change_settings(&self, change: Change) -> Result<(), String> {
        self.owned()?.change_settings(change);
        Ok(())
    }

    fn new_draft(&self, account_id: AccountId) -> Result<Draft, String> {
        self.outgoing(|outgoing| outgoing.blank(account_id))
    }

    fn compose(&self, draft: Draft) -> Result<(), String> {
        let owned = self.owned()?;
        let open = self.open()?;
        let accounts = open.known.borrow().accounts.clone();
        owned.open_for_assistant(&accounts, draft)
    }

    fn send(&self, draft: Draft) -> Result<(), String> {
        let owned = self.owned()?;
        let window: Rc<dyn SendNotices> = owned.composing.clone();
        owned
            .sending
            .send_for(draft, SendWhen::Now, Signature::Add, window);
        Ok(())
    }

    fn show_thread(&self, summary: ThreadSummary) {
        if let Ok(open) = self.open() {
            open.sink.show_thread(ThreadKey {
                account: summary.account_id,
                thread_id: summary.id,
                message_id: summary.message_id,
            });
        }
    }

    fn copy(&self, text: &str) {
        if let Ok(open) = self.open() {
            open.sink.copy(text.to_string());
        }
    }

    fn mail_changed(&self, action: &MailAction, outcome: &Outcome) {
        if let Ok(owned) = self.owned() {
            // The keyboard's Undo reaches this change first.
            owned.undos.passed_by(outcome);
            let listener = Arc::clone(&owned.listener);
            crate::actions::after_mail(
                &owned,
                &listener,
                Cause::Did(action, History::Record),
                outcome,
            );
        }
    }

    fn relist(&self) {
        let Ok(owned) = self.owned() else { return };
        for list in owned.open_lists() {
            list.reload();
        }
        owned.listener.changed(EngineEvent::CountsStale);
    }

    fn categories_moved(&self) {
        let Ok(owned) = self.owned() else { return };
        owned.core.forget_remote();
        for list in owned.open_lists() {
            list.reload_remote();
        }
        owned.listener.changed(EngineEvent::CountsStale);
    }

    fn reopen_unsent(&self, draft: Draft) -> Result<(), String> {
        let owned = self.owned()?;
        let Some(listener) = owned.composing.listener() else {
            return Err(closing());
        };
        // The only copy Penguin Mail holds, so its composer opens unsaved,
        // as it does for a message Undo Send called back.
        listener.undone(owned.composing.open(draft, None));
        Ok(())
    }

    fn queue_changed(&self) {
        if let Ok(owned) = self.owned() {
            crate::queued::changed(&owned);
        }
    }

    fn stopped(&self) -> bool {
        self.open.upgrade().is_some_and(|open| open.pane.borrow().stopped())
    }

    fn undone(&self, outcome: &Outcome) {
        if let Ok(owned) = self.owned() {
            owned.undos.newest.set(None);
            let listener = Arc::clone(&owned.listener);
            crate::actions::after_mail(&owned, &listener, Cause::Undid, outcome);
        }
    }

    fn tasks_changed(&self, words: String, undo: Vec<mailrs_client::tasks::Undo>) {
        if let Ok(owned) = self.owned() {
            owned.offer_task_undo(mailrs_client::tasks::change::Said { words, undo });
        }
    }

    /// Each conversation reads the senders whose pictures load from the
    /// store when it shows a thread, so there is no copy to bring in line.
    fn image_senders_changed(&self) {}

    fn keys(&self, addresses: Vec<String>) -> Answer<'_, Held> {
        Box::pin(async move {
            match self.owned() {
                Ok(owned) => mailrs_client::protection::held(&owned.core, &addresses).await,
                Err(_) => Held {
                    pgp: None,
                    smime: None,
                },
            }
        })
    }

    fn signing_standard(&self, from: String) -> Answer<'_, Standard> {
        Box::pin(async move {
            match self.owned() {
                Ok(owned) => mailrs_client::protection::signing_for(&owned.core, &from).await,
                Err(_) => Standard::Pgp,
            }
        })
    }

    fn reopen_draft(&self, raw: Vec<u8>, draft: Draft) -> Answer<'_, Result<Draft, String>> {
        Box::pin(async move {
            let owned = self.owned()?;
            let mut draft = draft;
            mailrs_client::protection::saving::reopened(&owned.core, raw, &mut draft).await?;
            Ok(draft)
        })
    }

    fn save_draft(&self, draft: Draft, apart: bool) -> Answer<'_, Result<SavedDraft, String>> {
        Box::pin(async move {
            let owned = self.owned()?;
            let draft = match draft.draft_id {
                Some(_) => draft,
                None => self.outgoing(|outgoing| outgoing.signed(draft))?,
            };
            use mailrs_client::protection::saving;
            let (core, secret, standard) = (&owned.core, draft.encrypt, draft.standard);
            match apart {
                true => saving::save_apart(core, &draft, secret, standard).await,
                false => saving::save(core, &draft, secret, standard)
                    .await
                    .map(|saved| saved.draft),
            }
        })
    }
}

/// An open conversation as the tools name it.
pub(super) fn open_conversation(
    account: AccountId,
    thread_id: String,
    message_id: Option<String>,
    subject: String,
) -> OpenConversation {
    OpenConversation {
        account_id: account,
        thread_id,
        message_id,
        subject,
    }
}
