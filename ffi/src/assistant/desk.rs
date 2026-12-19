//! The ports the assistant's tools work through, over what the owner
//! holds. `mailrs_client::assistant::run` decides what each tool does;
//! this is the adapter that gives it the Mac window's state and carries
//! out the effects it asks for, on the owner's thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use mailrs_client::assistant::run::{
    Answer, Desk, Effects, OnScreen, OpenConversation, Permission,
};
use mailrs_client::compose::Draft;
use mailrs_client::protection::{Held, Standard};
use mailrs_client::settings::{AccountUse, Change, Settings};
use mailrs_client::unsubscribe::{ListLine, RequestSent, Way};
use mailrs_client::unsubscribe_page::{Adviser, Browser, PageError, PageForm, Plan};
use mailrs_domain::{Account, AccountId, EpochMillis, Label, ThreadSummary};
use mailrs_sync::{MailAction, Outcome, View};

use super::OpenAssistant;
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
fn not_yet() -> String {
    "This is not available in the Mac app yet.".to_string()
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
}

/// A hidden page view the Mac app does not have yet: every page fails to
/// load, which the unsubscribe run reports as a list left open.
struct NoBrowser;

impl Browser for NoBrowser {
    fn load(&self, _url: &str) -> Answer<'_, Result<PageForm, PageError>> {
        Box::pin(async { Err(PageError::Load(not_yet())) })
    }

    fn submit(&self, _plan: &Plan, _address: &str) -> Answer<'_, Result<PageForm, PageError>> {
        Box::pin(async { Err(PageError::Load(not_yet())) })
    }

    fn reread(&self) -> Answer<'_, Result<PageForm, PageError>> {
        Box::pin(async { Err(PageError::Load(not_yet())) })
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
        Box::pin(async move {
            matches!(
                answer.recv().await,
                Ok(mailrs_client::assistant::sources::Verdict::Once)
                    | Ok(mailrs_client::assistant::sources::Verdict::Always)
            )
        })
    }

    fn ask_permission(&self, _account_id: AccountId, _permission: Permission) {}

    fn explain_api_off(&self, _service: &str, _enable_url: &str) {}

    fn send_later(&self, _draft: Draft, _at: EpochMillis) -> Result<(), String> {
        Err(not_yet())
    }

    fn send_request(
        &self,
        _account_id: AccountId,
        _from: String,
        _to: String,
        _subject: String,
        _body: String,
    ) -> Answer<'_, Result<RequestSent, String>> {
        Box::pin(async { Err(not_yet()) })
    }

    fn open_page(&self, _url: &str) {}

    fn left_list(&self, _account_id: AccountId, _thread_id: &str) {}

    fn page_browser(&self) -> Rc<dyn Browser> {
        Rc::new(NoBrowser)
    }

    fn page_adviser(&self) -> Option<Box<dyn Adviser>> {
        None
    }

    fn confirm_unsubscribe_pages(&self, _urls: Vec<String>) -> Answer<'_, bool> {
        Box::pin(async { false })
    }

    fn confirm_unsubscribe(
        &self,
        _lines: Vec<ListLine>,
        _updates: async_channel::Receiver<(usize, Way)>,
    ) -> Answer<'_, Option<Vec<(usize, Way)>>> {
        Box::pin(async { None })
    }

    fn change_settings(&self, change: Change) -> Result<(), String> {
        self.owned()?.change_settings(change);
        Ok(())
    }

    fn new_draft(&self, _account_id: AccountId) -> Result<Draft, String> {
        Err(not_yet())
    }

    fn compose(&self, _draft: Draft) -> Result<(), String> {
        Err(not_yet())
    }

    fn send(&self, _draft: Draft) -> Result<(), String> {
        Err(not_yet())
    }

    fn show_thread(&self, _summary: ThreadSummary) {}

    fn copy(&self, _text: &str) {}

    fn mail_changed(&self, _action: &MailAction, _outcome: &Outcome) {}

    fn relist(&self) {}

    fn categories_moved(&self) {}

    fn reopen_unsent(&self, _draft: Draft) -> Result<(), String> {
        Err(not_yet())
    }

    fn queue_changed(&self) {}

    fn undone(&self, _outcome: &Outcome) {}

    fn image_senders_changed(&self) {}

    fn keys(&self, _addresses: Vec<String>) -> Answer<'_, Held> {
        Box::pin(async {
            Held {
                pgp: None,
                smime: None,
            }
        })
    }

    fn signing_standard(&self, _from: String) -> Answer<'_, Standard> {
        Box::pin(async { Standard::Pgp })
    }

    fn reopen_draft(&self, _raw: Vec<u8>, _draft: Draft) -> Answer<'_, Result<Draft, String>> {
        Box::pin(async { Err(not_yet()) })
    }

    fn save_draft(&self, _draft: Draft) -> Answer<'_, Result<(), String>> {
        Box::pin(async { Err(not_yet()) })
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
