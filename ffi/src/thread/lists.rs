//! Leaving the mailing list a conversation came from, and blocking its
//! sender. `mailrs_client::unsubscribe::run` decides what is offered, asks
//! the questions and does the leaving; this keeps the question between
//! the two calls Swift makes and holds each answer to the conversation
//! that asked.
//!
//! A list whose way out is a page is read out of sight when Swift gave a
//! web view for it (`unsubscribe_page`): the person agrees to load the
//! page, the page is read and decided on, and a second question names the
//! button that will be pressed. With no view, the page goes to the
//! person's own browser.

use std::rc::Rc;
use std::sync::Arc;

use mailrs_client::sending::Sending;
use mailrs_client::unsubscribe::run::{self, Blocked, Left, Mailer, Offer};
use mailrs_client::unsubscribe::{
    RequestSent, Way, anyone_reading, body, heading, line_text, request_text,
};
use mailrs_client::unsubscribe_page::prepare as read_page;
use mailrs_client::unsubscribe_page::{Adviser, Outcome, Prepared, Step, finish, model_adviser};
use mailrs_domain::translate::gettext;
use mailrs_domain::{AccountId, Target};
use mailrs_store::unsubscribes::How;
use mailrs_sync::unsubscribe::Unsubscribe;
use mailrs_sync::{MailAction, TriageAction};

use super::{OpenConversation, ThreadHandle, View};
use crate::FfiError;
use crate::accounts::MailboxKey;
use crate::actions::{ActOutcome, QuestionData, acting, prepare};
use crate::owner::Owned;

/// The mail a request line sends, word for word, as the question shows it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RequestData {
    pub to: String,
    pub subject: String,
    pub body: String,
}

/// One list on the question, and what leaving it will do.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UnsubscribeLineData {
    pub name: String,
    pub text: String,
    pub request: Option<RequestData>,
}

/// Where leaving a list stands, after each call Swift makes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum UnsubscribeStep {
    /// Ask first: `confirm_unsubscribe` takes the answer.
    Confirm {
        heading: String,
        body: Option<String>,
        lines: Vec<UnsubscribeLineData>,
        /// The button that says yes.
        verb: String,
    },
    /// Ask before any page is contacted: `confirm_unsubscribe` takes the
    /// answer, reads the page and asks again, naming what it would press.
    LoadPage {
        heading: String,
        body: String,
        /// The address, as plain text.
        url: String,
        /// The button that says yes.
        verb: String,
    },
    /// The list's page is for the person's own browser.
    OpenPage { url: String },
    /// Say `line`: the list was left, could not be, or needs a word more.
    /// Empty when the person said no, or the conversation left meanwhile.
    Said { line: String },
    /// Say `line` with Open Page for `url`: the form went in and its page
    /// said nothing either way, or the list's server turned the one-click
    /// request down and its page is where to finish by hand.
    SaidOpening { line: String, url: String },
}

/// What blocking a sender came to.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct BlockOutcome {
    /// What to tell the person when no action says it.
    pub line: Option<String>,
    /// The conversation moved to the Trash, with its Undo.
    pub act: Option<ActOutcome>,
    /// The account withholds the Gmail settings permission: what Grant
    /// Access asks, and where.
    pub permission: Option<PermissionAskData>,
}

/// The question Grant Access puts when an account has not allowed what a
/// step needs.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PermissionAskData {
    pub account: i64,
    pub heading: String,
    pub body: String,
    pub browser: crate::setup::BrowserKind,
}

/// A question put to the person and not answered yet.
pub(super) struct Leaving {
    offer: Offer,
    how: How,
    address: String,
    /// Where a page stands, for a list whose way out is one that is read
    /// out of sight.
    stage: Stage,
}

/// How far a page has come.
enum Stage {
    /// Nothing but a request or a page for the browser: one question.
    Plain,
    /// The person has not yet agreed to load the page at this address.
    Consent(String),
    /// The page was read and decided on, and the person was asked.
    Ready(Prepared, u64),
}

/// The sender a question about blocking named, held with the thread it
/// was asked on.
pub(super) struct Blocking {
    email: String,
    target: Target,
}

impl OpenConversation {
    /// The senders whose band is hidden changed, as another window hid one.
    pub(crate) fn hidden_lists_changed(&self) {
        self.ports.hidden_lists_changed();
    }
}

impl View {
    /// What the list band shows: whether this thread offers to leave a
    /// list and the person has not hidden it for this sender.
    pub(crate) fn list_band(&self) -> bool {
        let hidden = self.hidden_lists.borrow();
        self.read(|open| {
            !open.is_loose()
                && !open.unsubscribed
                && open.list_unsubscribe().is_some()
                && !open
                    .list_sender()
                    .is_some_and(|sender| hidden.contains(&sender))
        })
        .unwrap_or(false)
    }

    /// Takes the senders whose band the person hid, before a thread shows.
    pub(crate) fn know_hidden_lists(&self, hidden: std::collections::BTreeSet<String>) {
        self.hidden_lists.replace(hidden);
    }

    /// Hides the band for `email` from now on.
    pub(crate) fn hide_list(&self, email: String) {
        self.hidden_lists.borrow_mut().insert(email);
        self.render();
    }

    /// The list let go: the band goes with it.
    pub(crate) fn left_list(&self) {
        if self.change(|open| open.unsubscribed = true).is_some() {
            self.render();
        }
    }
}

/// The question about leaving one list by `way`, and the way back.
fn question(offer: &Offer, way: Way) -> (UnsubscribeStep, Way) {
    let mut lines = vec![run::line(&offer.sender, way)];
    let step = UnsubscribeStep::Confirm {
        heading: heading(&lines),
        body: body(&lines),
        lines: lines
            .iter()
            .map(|line| UnsubscribeLineData {
                name: line.name.clone(),
                text: line_text(&line.way),
                request: request_text(&line.way).map(|r| RequestData {
                    to: r.to,
                    subject: r.subject,
                    body: r.body,
                }),
            })
            .collect(),
        verb: gettext("Unsubscribe"),
    };
    let way = lines.pop().expect("the one line").way;
    (step, way)
}

struct OwnMailer {
    owned: Rc<Owned>,
    account_id: AccountId,
}

impl Mailer for OwnMailer {
    async fn send(
        &self,
        from: &str,
        to: &str,
        subject: String,
        body: String,
    ) -> Result<RequestSent, String> {
        let draft = crate::compose::request_draft(&self.owned, self.account_id, from)
            .await
            .map_err(|err| err.to_string())?;
        let sending: Rc<Sending> = Rc::clone(&self.owned.sending);
        sending.send_request(draft, to, subject, body).await
    }
}

#[uniffi::export]
impl ThreadHandle {
    /// Asks what leaving the list of the conversation on screen would do.
    /// The answer is a question, which `confirm_unsubscribe` takes up, or
    /// the words for a conversation with no list to leave.
    pub async fn unsubscribe(&self) -> Result<UnsubscribeStep, FfiError> {
        self.on_conversation(|open| Box::pin(async move { Ok(open.ask_to_leave()) }))
            .await
    }

    /// Answers the question `unsubscribe` put. A yes leaves the list, a no
    /// drops it. The list is left whatever became of the conversation; the
    /// words only go with one still on screen.
    pub async fn confirm_unsubscribe(&self, yes: bool) -> Result<UnsubscribeStep, FfiError> {
        self.on_conversation(move |open| Box::pin(async move { Ok(open.leave(yes).await) }))
            .await
    }

    /// Hides the list band for the sender of the conversation on screen.
    pub async fn hide_list_notice(&self) -> Result<(), FfiError> {
        self.on_conversation(|open| {
            Box::pin(async move {
                open.hide_list();
                Ok(())
            })
        })
        .await
    }

    /// The question before a sender is blocked, or None with no one to
    /// block on screen. `block_sender` goes on with it.
    pub async fn block_question(&self) -> Result<Option<QuestionData>, FfiError> {
        self.on_conversation(|open| Box::pin(async move { Ok(open.ask_to_block()) }))
            .await
    }

    /// Blocks the sender the question named: a Gmail filter sends their
    /// future mail to the Trash, and this conversation goes there now,
    /// from the mailbox `from` it was picked in.
    pub async fn block_sender(&self, from: MailboxKey) -> Result<BlockOutcome, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        let listener = Arc::clone(&mail.listener);
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move {
                match open {
                    Some(open) => open.block(owned, listener, from).await,
                    None => Err(FfiError::Closed),
                }
            })
        })
        .await?
    }
}

impl OpenConversation {
    fn ask_to_leave(&self) -> UnsubscribeStep {
        let Some(offer) = self.view.find(run::offer) else {
            return UnsubscribeStep::Said {
                line: run::no_link_line(),
            };
        };
        let (account, senders) = self.ports.sender_addresses(offer.target.account_id);
        let route = run::route(&offer, &senders, &account);
        // With a web view to read it, a page waits for the person's word
        // before it is loaded.
        let page = match &offer.method {
            Unsubscribe::Page(url) | Unsubscribe::BodyLink(url) => Some(url.clone()),
            _ => None,
        };
        if let Some(url) = page
            && self
                .ports
                .owner()
                .is_some_and(|o| o.hidden_page().is_some())
        {
            let (heading, body) = run::pages_question();
            let step = UnsubscribeStep::LoadPage {
                heading,
                body,
                url: url.clone(),
                verb: gettext("Load Pages"),
            };
            self.leaving.replace(Some(Leaving {
                offer,
                how: route.how,
                address: route.address,
                stage: Stage::Consent(url.clone()),
            }));
            return step;
        }
        // Otherwise a page is the person's to read and finish: the line
        // says so.
        let way = match &offer.method {
            Unsubscribe::Page(url) | Unsubscribe::BodyLink(url) => Way::Page(Prepared {
                url: url.clone(),
                address: route.address.clone(),
                button: String::new(),
                step: Step::Browser(url.clone()),
            }),
            _ => route.way,
        };
        debug_assert!(!anyone_reading(std::slice::from_ref(&way)));
        let (step, _) = question(&offer, way);
        self.leaving.replace(Some(Leaving {
            offer,
            how: route.how,
            address: route.address,
            stage: Stage::Plain,
        }));
        step
    }

    /// Drops the question a conversation that closes leaves unanswered,
    /// and the page read for it.
    pub(super) fn let_page_go(&self) {
        if let Some(leaving) = self.leaving.take() {
            self.release(leaving.stage);
        }
    }

    /// A page that was read and is not going to be pressed goes with the
    /// run.
    fn release(&self, stage: Stage) {
        if let Stage::Ready(_, lease) = stage
            && let Some(owned) = self.ports.owner()
        {
            owned.release_page(lease);
        }
    }

    async fn leave(&self, yes: bool) -> UnsubscribeStep {
        let Some(leaving) = self.leaving.take() else {
            return UnsubscribeStep::Said {
                line: String::new(),
            };
        };
        if !yes {
            self.release(leaving.stage);
            return UnsubscribeStep::Said {
                line: String::new(),
            };
        }
        let Leaving {
            offer,
            how,
            address,
            stage,
        } = leaving;
        let account_id = offer.target.account_id;
        let outcome = match (&offer.method, stage) {
            // The person agreed to load the page: read it, and ask again
            // with what would be pressed.
            (_, Stage::Consent(url)) => {
                let Some(hidden) = self.ports.owner().and_then(|o| o.hidden_page()) else {
                    return UnsubscribeStep::Said {
                        line: String::new(),
                    };
                };
                let ai = self
                    .ports
                    .owner()
                    .map(|o| o.settings.settings().ai)
                    .unwrap_or_default();
                let adviser = model_adviser(&ai, self.ports.core.runtime());
                let Some(owned) = self.ports.owner() else {
                    return UnsubscribeStep::Said {
                        line: String::new(),
                    };
                };
                // Every run starts on a view that kept nothing of the last.
                // While another run is awaiting it, this one leaves the page
                // to the browser rather than spoil that run's.
                let Some(lease) = owned.claim_page() else {
                    return self.open_page(&offer.target, url);
                };
                owned.set_page_busy(true);
                let prepared = read_page(
                    &*hidden,
                    adviser.as_ref().map(|a| a as &dyn Adviser),
                    &url,
                    &address,
                )
                .await;
                owned.set_page_busy(false);
                if self.closed.get() || !self.view.is_showing(&offer.target) {
                    owned.release_page(lease);
                    return UnsubscribeStep::Said {
                        line: String::new(),
                    };
                }
                let (step, way) = question(&offer, Way::Page(prepared));
                let Way::Page(prepared) = way else {
                    unreachable!("the way was made a page")
                };
                self.leaving.replace(Some(Leaving {
                    offer,
                    how,
                    address,
                    stage: Stage::Ready(prepared, lease),
                }));
                return step;
            }
            (_, Stage::Ready(prepared, lease)) => {
                let Some(hidden) = self.ports.owner().and_then(|o| o.hidden_page()) else {
                    return UnsubscribeStep::Said {
                        line: String::new(),
                    };
                };
                let Some(owned) = self.ports.owner() else {
                    return UnsubscribeStep::Said {
                        line: String::new(),
                    };
                };
                // Another run has the view now: its page is not the one
                // this run read, so this one's is the person's to finish.
                if owned.holds_page(lease) {
                    owned.set_page_busy(true);
                    let outcome = finish(&*hidden, &prepared).await;
                    owned.set_page_busy(false);
                    // Whatever the page set goes with the run.
                    owned.release_page(lease);
                    outcome
                } else {
                    Outcome::OpenInBrowser(prepared.url)
                }
            }
            (Unsubscribe::Page(url) | Unsubscribe::BodyLink(url), Stage::Plain) => {
                Outcome::OpenInBrowser(url.clone())
            }
            (method, Stage::Plain) => {
                let Some(owned) = self.ports.owner() else {
                    return UnsubscribeStep::Said {
                        line: String::new(),
                    };
                };
                let mailer = OwnMailer { owned, account_id };
                match run::leave_list(
                    &self.ports.core,
                    account_id,
                    method.clone(),
                    &address,
                    &mailer,
                )
                .await
                {
                    Left::Ended(outcome) => outcome,
                    Left::Waiting => {
                        self.ports.acted("unsubscribe").await;
                        return self.words(&offer.target, run::waiting_line(&offer.sender));
                    }
                }
            }
        };
        let one_click_page = run::one_click_page(&offer.method);
        let closing = run::closing(&offer.sender, &outcome, one_click_page.as_deref());
        if closing.left {
            // The list let go, so it is kept as left whatever became of
            // the conversation that asked.
            run::keep_left(&self.ports.core, account_id, offer.email.clone(), how).await;
        }
        self.ports.acted("unsubscribe").await;
        if let Some(url) = closing.open {
            return match self.view.is_showing(&offer.target) {
                true => UnsubscribeStep::OpenPage { url },
                false => UnsubscribeStep::Said {
                    line: String::new(),
                },
            };
        }
        if closing.left && self.view.is_showing(&offer.target) {
            self.view.left_list();
        }
        match closing.opening {
            Some(url) if self.view.is_showing(&offer.target) => UnsubscribeStep::SaidOpening {
                line: closing.said,
                url,
            },
            _ => self.words(&offer.target, closing.said),
        }
    }

    /// The page for the person's own browser, if the conversation that
    /// asked is still there.
    fn open_page(&self, target: &Target, url: String) -> UnsubscribeStep {
        match self.view.is_showing(target) {
            true => UnsubscribeStep::OpenPage { url },
            false => UnsubscribeStep::Said {
                line: String::new(),
            },
        }
    }

    /// `line`, for the conversation that asked, and nothing for one that
    /// left.
    fn words(&self, target: &Target, line: String) -> UnsubscribeStep {
        match self.view.is_showing(target) {
            true => UnsubscribeStep::Said { line },
            false => UnsubscribeStep::Said {
                line: String::new(),
            },
        }
    }

    fn hide_list(&self) {
        let Some(email) = self.view.read(|open| open.list_sender()).flatten() else {
            return;
        };
        self.ports.hide_list_notice(email.clone());
        self.view.hide_list(email);
    }

    fn ask_to_block(&self) -> Option<QuestionData> {
        let (sender, target) = self.view.find(run::block_offer)?;
        let words = run::block_question(&sender);
        self.blocking.replace(Some(Blocking {
            email: sender.email,
            target,
        }));
        Some(QuestionData {
            heading: words.heading,
            body: words.body,
            verb: words.verb,
            destructive: true,
            token: 0,
            remember: None,
        })
    }

    async fn block(
        &self,
        owned: Rc<Owned>,
        listener: Arc<dyn crate::events::EngineListener>,
        from: MailboxKey,
    ) -> Result<BlockOutcome, FfiError> {
        let Some(Blocking { email, target }) = self.blocking.take() else {
            return Ok(BlockOutcome::default());
        };
        let account_id = target.account_id;
        let blocked = run::block(&self.ports.core, account_id, &email).await;
        self.ports.acted("block").await;
        match blocked {
            Blocked::Done => {
                if self.view.is_showing(&target) {
                    self.view.clear();
                }
                // The filter is in place; the thread goes to the Trash
                // whether or not it is still on screen.
                let keys = vec![crate::ThreadKey {
                    account: account_id,
                    thread_id: target.thread_id.clone(),
                    message_id: None,
                }];
                let prepared = prepare(&owned, keys.clone(), &from).await?;
                let moved = prepared.mailbox.moved_from();
                let act = acting(&owned, listener, &prepared, keys).run_saying(
                    vec![target],
                    MailAction::Triage(TriageAction::Trash),
                    moved,
                    Some(run::blocked_line(&email)),
                );
                Ok(BlockOutcome {
                    line: None,
                    act: Some(act),
                    permission: None,
                })
            }
            Blocked::NeedsPermission => {
                let permission = permission_ask(&owned, account_id).await;
                Ok(BlockOutcome {
                    line: permission
                        .is_none()
                        .then(|| run::blocked_failure("permission")),
                    permission,
                    ..BlockOutcome::default()
                })
            }
            Blocked::Offline => self.said(&target, run::offline_line()),
            Blocked::Failed(line) => self.said(&target, line),
        }
    }

    fn said(&self, target: &Target, line: String) -> Result<BlockOutcome, FfiError> {
        Ok(BlockOutcome {
            line: self.view.is_showing(target).then_some(line),
            ..BlockOutcome::default()
        })
    }
}

/// What Grant Access asks for `account_id`, when the account is known.
async fn permission_ask(owned: &Rc<Owned>, account_id: AccountId) -> Option<PermissionAskData> {
    permission_ask_for(
        owned,
        account_id,
        mailrs_client::permission::Permission::Settings,
    )
    .await
}

/// What Grant Access asks for `account_id` to allow `permission`.
pub(crate) async fn permission_ask_for(
    owned: &Rc<Owned>,
    account_id: AccountId,
    permission: mailrs_client::permission::Permission,
) -> Option<PermissionAskData> {
    use mailrs_client::add_account::post::Browser;
    use mailrs_client::permission::Occasion;
    let account = crate::categories::permission_account(owned, account_id).await?;
    let wording = permission.wording(Occasion::Needed, &account.email, account.provider);
    Some(PermissionAskData {
        account: account.id,
        heading: wording.heading,
        body: wording.body,
        browser: Browser::of(account.provider)
            .map(|b| match b {
                Browser::Microsoft => crate::setup::BrowserKind::Microsoft,
                _ => crate::setup::BrowserKind::Google,
            })
            .unwrap_or(crate::setup::BrowserKind::Google),
    })
}
