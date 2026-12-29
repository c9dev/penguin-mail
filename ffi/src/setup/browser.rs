//! Add Account's browser sign-ins, the Gmail routes, the own Google
//! project's pages and the page that follows a sign-in. The decisions are
//! `client`'s (`add_account::browser`, `route_choice`, `own_project`);
//! this module holds the state of one open sheet between the calls.

use std::rc::Rc;

use futures::future::LocalBoxFuture;
use mailrs_client::add_account::browser::{self, BackTo, BrowserEnded, Flow, Preflight};
use mailrs_client::add_account::post::{self, Browser, BrowserWords};
use mailrs_client::add_account::{self, JmapProposal};
use mailrs_client::own_project::{self, Step};
use mailrs_client::permission::Permission;
use mailrs_client::route_choice::{self, Platform, Ready, Route};
use mailrs_client::{certificate, gmail_password};
use mailrs_domain::Account;
use mailrs_sync::sign_in::own_client::{self, OwnClient};
use mailrs_sync::sign_in::{CalendarClient, ClientSource};

use super::{
    AddedElsewhere, CertificateReview, FailureCard, LinkData, OpenSetup, SetupHandle, SignInForm,
    StampData, added, review_of,
};
use crate::PenguinMail;
use crate::error::FfiError;
use crate::events::EngineEvent;
use crate::owner::Owned;

/// The provider whose own page signs the person in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum BrowserKind {
    Google,
    Microsoft,
}

impl From<BrowserKind> for Browser {
    fn from(kind: BrowserKind) -> Browser {
        match kind {
            BrowserKind::Google => Browser::Google,
            BrowserKind::Microsoft => Browser::Microsoft,
        }
    }
}

impl From<Browser> for BrowserKind {
    fn from(browser: Browser) -> BrowserKind {
        match browser {
            Browser::Google => BrowserKind::Google,
            Browser::Microsoft => BrowserKind::Microsoft,
        }
    }
}

/// The page that waits for the person to finish in the browser.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BrowserPageData {
    pub title: String,
    pub lede: String,
    pub steps: Vec<String>,
    pub note: String,
    pub provider: String,
    pub stamp: StampData,
    /// How long the sign-in waits for the person, which `note` says.
    pub wait_seconds: u32,
}

/// What a browser sign-in needs before the page opens.
// The answer crosses to Swift once per sign-in, so the size of its largest
// case costs nothing worth a box uniffi would have to see through.
#[expect(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum BrowserRoute {
    /// The waiting page may show and `sign_in_browser` start.
    Go { page: BrowserPageData },
    /// The address signs in through a Google project of the person's own.
    OwnProject { address: String },
    /// Nothing would come of opening the browser: the page that says why.
    Refused {
        page: BrowserPageData,
        card: FailureCard,
    },
}

/// A feature Google's page left off.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GrantFeature {
    pub title: String,
    pub covers: String,
    pub icon: String,
}

/// Where the button back into the own project's setup leads.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OwnBackData {
    pub label: String,
    /// The step to open, or None for the setup's last page with the
    /// project kept from before.
    pub step: Option<OwnStepKind>,
}

/// How a browser sign-in ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum BrowserResult {
    /// An account signed in and is kept.
    Added {
        account: i64,
        again: bool,
        /// What Google's page left unticked.
        withheld: Vec<GrantFeature>,
    },
    /// A calendar was connected.
    Connected {
        account: i64,
    },
    /// The person's own project explains why it failed.
    OwnProblem {
        words: String,
        links: Vec<LinkData>,
        back: Option<OwnBackData>,
    },
    Failed {
        card: FailureCard,
    },
    /// The person canceled, or the sheet moved on.
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RouteKind {
    OnlineAccounts,
    AppPassword,
    OwnProject,
    SavedProject,
    /// Google's own page at once, on the calendar page.
    Google,
}

impl From<Route> for RouteKind {
    fn from(route: Route) -> RouteKind {
        match route {
            Route::Goa => RouteKind::OnlineAccounts,
            Route::AppPassword => RouteKind::AppPassword,
            Route::OwnProject => RouteKind::OwnProject,
            Route::SavedProject => RouteKind::SavedProject,
            Route::Google => RouteKind::Google,
        }
    }
}

impl From<RouteKind> for Route {
    fn from(kind: RouteKind) -> Route {
        match kind {
            RouteKind::OnlineAccounts => Route::Goa,
            RouteKind::AppPassword => Route::AppPassword,
            RouteKind::OwnProject => Route::OwnProject,
            RouteKind::SavedProject => Route::SavedProject,
            RouteKind::Google => Route::Google,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RouteRowData {
    pub route: RouteKind,
    pub title: String,
    pub subtitle: String,
    pub recommended: bool,
}

impl From<route_choice::RouteRow> for RouteRowData {
    fn from(row: route_choice::RouteRow) -> RouteRowData {
        RouteRowData {
            route: row.route.into(),
            title: row.title,
            subtitle: row.subtitle,
            recommended: row.recommended,
        }
    }
}

/// The page that offers a Gmail account its calendar and contacts.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CalendarChoicePage {
    pub lede: String,
    pub rows: Vec<RouteRowData>,
    pub note: Option<String>,
}

/// The page that offers the ways to sign in to Gmail.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutesPage {
    pub title: String,
    pub rows: Vec<RouteRowData>,
    pub footer: String,
}

/// What choosing a route does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RouteNextKind {
    /// Opens the own Google project setup where the person left it.
    Setup,
    /// Opens the setup's last page with the project kept from before.
    SavedProject,
    /// Signs in through the browser at once.
    Browser,
    AppPassword,
    OnlineAccounts,
}

/// How an account that must sign in again does it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AgainRoute {
    OnlineAccounts,
    /// On the Add Account form for the account's own servers, or a Gmail
    /// app password.
    Form,
    Browser {
        browser: BrowserKind,
    },
    OwnProject {
        address: String,
    },
    /// The browser cannot open for this account in this build.
    Refused {
        browser: BrowserKind,
    },
}

/// A button an app password failure offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AppPasswordAction {
    OpenAppPasswords,
    SignInAnotherWay,
    Back,
    OpenGmailLabels,
    TryAgain,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AppPasswordButton {
    pub action: AppPasswordAction,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AppPasswordResult {
    Added {
        account: i64,
        again: bool,
    },
    Failed {
        words: String,
        actions: Vec<AppPasswordButton>,
    },
    Nothing,
}

/// A step of the own Google project's setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum OwnStepKind {
    Intro,
    Project,
    Apis,
    Screen,
    Publish,
    Key,
    File,
    Warning,
}

impl From<Step> for OwnStepKind {
    fn from(step: Step) -> OwnStepKind {
        match step {
            Step::Intro => OwnStepKind::Intro,
            Step::Project => OwnStepKind::Project,
            Step::Apis => OwnStepKind::Apis,
            Step::Screen => OwnStepKind::Screen,
            Step::Publish => OwnStepKind::Publish,
            Step::Key => OwnStepKind::Key,
            Step::File => OwnStepKind::File,
            Step::Warning => OwnStepKind::Warning,
        }
    }
}

impl From<OwnStepKind> for Step {
    fn from(kind: OwnStepKind) -> Step {
        match kind {
            OwnStepKind::Intro => Step::Intro,
            OwnStepKind::Project => Step::Project,
            OwnStepKind::Apis => Step::Apis,
            OwnStepKind::Screen => Step::Screen,
            OwnStepKind::Publish => Step::Publish,
            OwnStepKind::Key => Step::Key,
            OwnStepKind::File => Step::File,
            OwnStepKind::Warning => Step::Warning,
        }
    }
}

/// How a run of text is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RunStyle {
    Plain,
    /// Google's own labels.
    Bold,
    /// What to type.
    Mono,
}

/// A run of text in one style.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TextRun {
    pub text: String,
    pub style: RunStyle,
}

/// The page of one step of the setup.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OwnStepPage {
    pub step: OwnStepKind,
    pub number: Option<u8>,
    /// "Step N of 6".
    pub caption: Option<String>,
    pub heading: String,
    pub lede: Option<String>,
    /// What to do, in order.
    pub checklist: Vec<Vec<TextRun>>,
    pub notes: Vec<String>,
    /// Google's page for the step, when it has one.
    pub console_url: Option<String>,
    pub help_url: String,
    /// The pages of Google's API library the Apis step lists, as label
    /// and address.
    pub api_links: Vec<LinkData>,
}

/// What a key file or a pasted pair made.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum OwnKeyResult {
    /// The key is held for the sign-in.
    Ready,
    Problem {
        line: String,
    },
}

/// The last page: the account is added and its first download runs.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AddedPageData {
    pub title: String,
    pub lede: String,
    pub note: String,
    pub done: bool,
    pub folders: Vec<FolderRow>,
    /// What Google's page left off, with the words that offer Grant Access.
    pub withheld: Vec<GrantFeature>,
    pub provider: String,
    pub stamp: StampData,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FolderRow {
    pub title: String,
    pub line: String,
    /// How full the bar is, once the download ended; None while it runs.
    pub fraction: Option<f32>,
}

/// Pango markup as runs: `<b>` bold, `<tt>` monospace, the entities
/// `&amp;` `&lt;` `&gt;` `&quot;` `&apos;` as themselves.
pub(crate) fn runs(markup: &str) -> Vec<TextRun> {
    let mut found = Vec::new();
    let mut style = RunStyle::Plain;
    let mut text = String::new();
    let mut rest = markup;
    let mut flush = |text: &mut String, style: RunStyle| {
        if !text.is_empty() {
            found.push(TextRun {
                text: std::mem::take(text),
                style,
            });
        }
    };
    while let Some(at) = rest.find(['<', '&']) {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        let tags = [
            ("<b>", Some(RunStyle::Bold)),
            ("<tt>", Some(RunStyle::Mono)),
            ("</b>", None),
            ("</tt>", None),
        ];
        if let Some((tag, next)) = tags.iter().find(|(tag, _)| rest.starts_with(tag)) {
            flush(&mut text, style);
            style = next.unwrap_or(RunStyle::Plain);
            rest = &rest[tag.len()..];
            continue;
        }
        let entities = [
            ("&amp;", '&'),
            ("&lt;", '<'),
            ("&gt;", '>'),
            ("&quot;", '"'),
            ("&apos;", '\''),
        ];
        if let Some((entity, plain)) = entities.iter().find(|(entity, _)| rest.starts_with(entity))
        {
            text.push(*plain);
            rest = &rest[entity.len()..];
            continue;
        }
        // Not markup after all: a bare `<` or `&` is itself.
        text.push_str(&rest[..1]);
        rest = &rest[1..];
    }
    text.push_str(rest);
    flush(&mut text, style);
    found
}

fn grant_features(withheld: &[Permission], provider: mailrs_domain::Provider) -> Vec<GrantFeature> {
    withheld
        .iter()
        .map(|permission| {
            let (title, covers) = permission.feature(provider);
            GrantFeature {
                title,
                covers,
                icon: permission.feature_icon().to_string(),
            }
        })
        .collect()
}

fn own_back(back: browser::OwnBack) -> OwnBackData {
    OwnBackData {
        label: back.label,
        step: match back.to {
            BackTo::Step(step) => Some(step.into()),
            BackTo::Saved(_) => None,
        },
    }
}

impl OpenSetup {
    /// The page for `browser` for a sheet that is gone.
    fn blank_page(browser: Browser) -> BrowserPageData {
        let page = add_account::pages::browser(browser, None);
        BrowserPageData {
            title: page.title,
            lede: String::new(),
            steps: Vec::new(),
            note: String::new(),
            provider: browser.name().to_string(),
            stamp: post::stamp_for(browser.name()).into(),
            wait_seconds: 0,
        }
    }

    /// The page for `browser`, from what the environment names.
    fn browser_page(&self, browser: Browser, lede: Option<String>) -> BrowserPageData {
        let mut page = add_account::pages::browser(browser, None);
        if let Some(lede) = lede {
            page.lede = lede;
        }
        BrowserPageData {
            title: page.title,
            lede: page.lede,
            steps: page.steps,
            note: page.note,
            provider: browser.name().to_string(),
            stamp: post::stamp_for(browser.name()).into(),
            wait_seconds: page.wait.as_secs() as u32,
        }
    }

    /// The page that waits for a JMAP server's own sign-in page.
    fn jmap_browser_page(proposal: &JmapProposal) -> BrowserPageData {
        let page = add_account::pages::jmap_browser(proposal);
        BrowserPageData {
            title: page.title,
            lede: page.lede,
            steps: page.steps,
            note: page.note,
            provider: post::short_name(&proposal.provider_name),
            stamp: add_account::pages::jmap_stamp(proposal).into(),
            wait_seconds: page.wait.as_secs() as u32,
        }
    }
}

#[uniffi::export]
impl SetupHandle {
    /// What a sign-in through `browser` needs before its page opens.
    pub async fn browser_route(
        &self,
        browser: BrowserKind,
        address: Option<String>,
    ) -> Result<BrowserRoute, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, BrowserRoute> {
                Box::pin(async move {
                    let browser = Browser::from(browser);
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return BrowserRoute::Refused {
                            page: OpenSetup::blank_page(browser),
                            card: browser::plain_failure("").into(),
                        };
                    };
                    setup.leave_again_unless(address.as_deref());
                    let chosen = setup.chosen.borrow().clone();
                    // A key the person already chose takes the place of the
                    // setup; without one, the address signs in through a
                    // project of its own.
                    if let browser::Route::OwnProject { address } =
                        browser::route(&owned.core, browser, address.as_deref(), None)
                        && chosen.is_none()
                    {
                        return BrowserRoute::OwnProject { address };
                    }
                    match browser::preflight(&owned.core, browser, chosen.as_ref()) {
                        Preflight::Go { lede } => BrowserRoute::Go {
                            page: setup.browser_page(browser, lede),
                        },
                        Preflight::Refuse(failure) => BrowserRoute::Refused {
                            page: setup.browser_page(browser, None),
                            card: failure.into(),
                        },
                    }
                })
            })
            .await
    }

    /// Signs in in the browser. The sheet's sink hears the page to open;
    /// this answers when the sign-in ends. `expected` is the address typed,
    /// when there was one.
    pub async fn sign_in_browser(
        &self,
        browser: BrowserKind,
        expected: Option<String>,
    ) -> Result<BrowserResult, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, BrowserResult> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return BrowserResult::Nothing;
                    };
                    let again = setup.again.borrow().is_some();
                    let flow = Flow::SignIn { expected, again };
                    let chosen = setup.chosen.borrow().clone();
                    run_browser(&owned, &setup, browser.into(), flow, chosen).await
                })
            })
            .await
    }

    /// Connects the calendar of `account`, which signed in already. With
    /// `own_project` it goes through the key the setup was given.
    pub async fn consent_browser(
        &self,
        account: i64,
        own_project: bool,
    ) -> Result<BrowserResult, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, BrowserResult> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return BrowserResult::Nothing;
                    };
                    let Some(account) = find(&owned, account).await else {
                        return BrowserResult::Nothing;
                    };
                    let browser = Browser::of(account.provider).unwrap_or(Browser::Google);
                    let chosen = setup.chosen.borrow().clone().filter(|_| own_project);
                    run_browser(&owned, &setup, browser, Flow::Consent(account), chosen).await
                })
            })
            .await
    }

    /// The page that offers `account` its calendar and contacts.
    pub async fn calendar_choice(&self, account: i64) -> Result<CalendarChoicePage, FfiError> {
        self.mail()?
            .run(
                move |owned| -> LocalBoxFuture<'static, CalendarChoicePage> {
                    Box::pin(async move {
                        let client = match find(&owned, account).await {
                            Some(account) => owned.core.calendar_client(account).await,
                            None => CalendarClient::New,
                        };
                        let saved = owned.core.saved_project().await.is_some();
                        let choice = route_choice::calendar(client, saved);
                        CalendarChoicePage {
                            lede: choice.lede,
                            rows: choice.rows.into_iter().map(Into::into).collect(),
                            note: choice.note,
                        }
                    })
                },
            )
            .await
    }

    /// The page that waits for Sign In With Browser on the JMAP session
    /// the password page shows. None when it shows none.
    pub async fn jmap_browser_page(&self) -> Result<Option<BrowserPageData>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(
                move |owned| -> LocalBoxFuture<'static, Option<BrowserPageData>> {
                    Box::pin(async move {
                        let setup = owned.setups.borrow().get(&key).cloned()?;
                        let proposal = setup.jmap.borrow().clone()?;
                        Some(OpenSetup::jmap_browser_page(&proposal))
                    })
                },
            )
            .await
    }

    /// Sign In With Browser on a JMAP server: the sheet's sink hears the
    /// server's page to open, and this answers when the sign-in ends. The
    /// form's name and calendar password go with it; its secret is unused.
    pub async fn sign_in_jmap_browser(&self, form: SignInForm) -> Result<BrowserResult, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, BrowserResult> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return BrowserResult::Nothing;
                    };
                    run_jmap_browser(&owned, &setup, form).await
                })
            })
            .await
    }

    /// Stops waiting for the browser. The run ends without a failure.
    pub fn cancel_browser(&self) {
        let key = self.key;
        if let Some(mail) = self.mail.upgrade() {
            mail.post_setup(key, |setup| setup.cancel_browser());
        }
    }

    /// The page the browser was sent to, for Open Page Again and Copy Link.
    pub async fn page_url(&self) -> Result<Option<String>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, Option<String>> {
                Box::pin(async move {
                    let setup = owned.setups.borrow().get(&key).cloned()?;
                    setup.url.borrow().clone()
                })
            })
            .await
    }

    /// The ways to sign in to Gmail on this computer, for `address`.
    pub async fn routes(&self, address: Option<String>) -> Result<RoutesPage, FfiError> {
        let _ = address;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, RoutesPage> {
                Box::pin(async move {
                    let saved_project = owned.core.saved_project().await.is_some();
                    let ready = Ready {
                        goa: route_choice::Goa::Absent,
                        saved_project,
                    };
                    RoutesPage {
                        title: route_choice::title(),
                        rows: route_choice::rows(Platform::this(), ready)
                            .into_iter()
                            .map(Into::into)
                            .collect(),
                        footer: route_choice::footer(),
                    }
                })
            })
            .await
    }

    /// Where choosing `route` leads. On the calendar page the project is
    /// that account's choice, whatever client the environment names.
    pub async fn choose_route(
        &self,
        route: RouteKind,
        calendar: bool,
    ) -> Result<RouteNextKind, FfiError> {
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, RouteNextKind> {
                Box::pin(async move {
                    let environment = !calendar
                        && matches!(
                            owned.core.google_sign_in_client(None),
                            Ok(ClientSource::Environment)
                        );
                    match route_choice::after(route.into(), environment) {
                        route_choice::RouteNext::Setup => RouteNextKind::Setup,
                        route_choice::RouteNext::SavedProject => RouteNextKind::SavedProject,
                        route_choice::RouteNext::Browser => RouteNextKind::Browser,
                        route_choice::RouteNext::AppPassword => RouteNextKind::AppPassword,
                        route_choice::RouteNext::OnlineAccounts => RouteNextKind::OnlineAccounts,
                    }
                })
            })
            .await
    }

    /// The line under the app password entry, when the paste is not
    /// sixteen letters.
    pub async fn app_password_note(&self, pasted: String) -> Result<Option<String>, FfiError> {
        self.mail()?
            .run(move |_| -> LocalBoxFuture<'static, Option<String>> {
                Box::pin(async move { gmail_password::note(&pasted) })
            })
            .await
    }

    /// Whether Sign In can run for the app password.
    pub async fn app_password_ready(
        &self,
        address: String,
        pasted: String,
    ) -> Result<bool, FfiError> {
        self.mail()?
            .run(move |_| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move { gmail_password::can_sign_in(&address, &pasted, false) })
            })
            .await
    }

    /// Signs in to Gmail with an app password.
    pub async fn sign_in_app_password(
        &self,
        address: String,
        pasted: String,
    ) -> Result<AppPasswordResult, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, AppPasswordResult> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return AppPasswordResult::Nothing;
                    };
                    if !gmail_password::can_sign_in(&address, &pasted, false) {
                        return AppPasswordResult::Nothing;
                    }
                    setup.leave_again_unless(Some(&address));
                    let ticket = setup.asking.ask();
                    let ended = add_account::run::gmail_app_password(
                        &*owned.core,
                        address.trim(),
                        &pasted,
                        || setup.asking.wants(ticket),
                    )
                    .await;
                    match ended {
                        add_account::run::GmailEnded::Signed(account) => {
                            let again = setup.again.borrow().is_some();
                            match added(&owned, &account, None, again) {
                                AddedElsewhere::Added { account, again } => {
                                    AppPasswordResult::Added { account, again }
                                }
                                _ => AppPasswordResult::Nothing,
                            }
                        }
                        add_account::run::GmailEnded::Failed(failure) => {
                            AppPasswordResult::Failed {
                                words: failure.words(),
                                actions: failure
                                    .actions()
                                    .into_iter()
                                    .map(|action| AppPasswordButton {
                                        action: match action {
                                            gmail_password::Action::OpenAppPasswords => {
                                                AppPasswordAction::OpenAppPasswords
                                            }
                                            gmail_password::Action::SignInAnotherWay => {
                                                AppPasswordAction::SignInAnotherWay
                                            }
                                            gmail_password::Action::Back => AppPasswordAction::Back,
                                            gmail_password::Action::OpenGmailLabels => {
                                                AppPasswordAction::OpenGmailLabels
                                            }
                                            gmail_password::Action::TryAgain => {
                                                AppPasswordAction::TryAgain
                                            }
                                        },
                                        label: action.label(),
                                    })
                                    .collect(),
                            }
                        }
                        add_account::run::GmailEnded::Left => AppPasswordResult::Nothing,
                    }
                })
            })
            .await
    }

    /// The step the own Google project setup was left at.
    pub async fn own_resume(&self) -> Result<OwnStepKind, FfiError> {
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, OwnStepKind> {
                Box::pin(
                    async move { own_project::resume_at(owned.core.google_setup_step()).into() },
                )
            })
            .await
    }

    /// Remembers that the person reached `step`, or that the setup ended.
    pub async fn own_reached(&self, step: Option<OwnStepKind>) -> Result<(), FfiError> {
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, ()> {
                Box::pin(async move {
                    let number = step.and_then(|step| Step::from(step).number());
                    if let Err(err) = owned.core.set_google_setup_step(number) {
                        tracing::warn!(%err, "could not remember the Google setup step");
                    }
                })
            })
            .await
    }

    /// The words and links of one step of the own Google project setup.
    /// `calendar` says the project is only for an account's calendar and
    /// contacts.
    pub async fn own_page(
        &self,
        step: OwnStepKind,
        calendar: bool,
    ) -> Result<OwnStepPage, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, OwnStepPage> {
                Box::pin(async move {
                    let step = Step::from(step);
                    let mut words = own_project::words(step);
                    if calendar && step == Step::Intro {
                        words.checklist[0] = own_project::calendar_intro();
                    }
                    // Google's page for the project the key file named, once
                    // one is held.
                    let _ = owned.setups.borrow().get(&key);
                    OwnStepPage {
                        step: step.into(),
                        number: step.number(),
                        caption: own_project::caption(step),
                        heading: words.heading,
                        lede: words.lede,
                        checklist: words.checklist.iter().map(|item| runs(item)).collect(),
                        notes: words.notes,
                        console_url: own_project::console_url(step).map(str::to_string),
                        help_url: own_project::help_url(step),
                        api_links: match step {
                            Step::Apis => own_project::API_LIBRARY
                                .iter()
                                .map(|(label, url)| LinkData {
                                    label: (*label).to_string(),
                                    url: (*url).to_string(),
                                })
                                .collect(),
                            _ => Vec::new(),
                        },
                    }
                })
            })
            .await
    }

    /// Reads the key in the file at `path`.
    pub async fn own_file(&self, path: String) -> Result<OwnKeyResult, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, OwnKeyResult> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return OwnKeyResult::Ready;
                    };
                    let read = read_key_file(&path).await;
                    keep_key(&setup, read)
                })
            })
            .await
    }

    /// The Client ID and Client secret pasted in two fields.
    pub async fn own_key(&self, id: String, secret: String) -> Result<OwnKeyResult, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, OwnKeyResult> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return OwnKeyResult::Ready;
                    };
                    keep_key(&setup, own_client::from_pasted(&id, &secret))
                })
            })
            .await
    }

    /// Forgets a key a file or the pasted pair made.
    pub fn own_forget_key(&self) {
        let key = self.key;
        if let Some(mail) = self.mail.upgrade() {
            mail.post_setup(key, |setup| {
                setup.chosen.replace(None);
            });
        }
    }

    /// Uses the Google project kept from an earlier setup. False when none
    /// is kept.
    pub async fn own_use_saved(&self) -> Result<bool, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return false;
                    };
                    match owned.core.saved_project().await {
                        Some(own) => {
                            setup.chosen.replace(Some(own));
                            true
                        }
                        None => false,
                    }
                })
            })
            .await
    }

    /// The last page for `account`, with its first download's progress.
    pub async fn added_page(&self, account: i64) -> Result<Option<AddedPageData>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(
                move |owned| -> LocalBoxFuture<'static, Option<AddedPageData>> {
                    Box::pin(async move {
                        let setup = owned.setups.borrow().get(&key).cloned()?;
                        let account = find(&owned, account).await?;
                        let progress =
                            add_account::added::progress(&owned.core, account.id, account.provider)
                                .await
                                .ok()?;
                        let withheld = setup.withheld.borrow().clone();
                        let grant = grant_features(&withheld, account.provider);
                        let (title, lede) = match grant.is_empty() {
                            true => (
                                mailrs_domain::translate::fill(
                                    &mailrs_domain::translate::gettext("{account} is ready"),
                                    &[("account", &account.email)],
                                ),
                                progress.lede.clone(),
                            ),
                            false => (
                                mailrs_domain::translate::fill(
                                    &mailrs_domain::translate::gettext("{account} is added"),
                                    &[("account", &account.email)],
                                ),
                                add_account::grant_lede(
                                    account.provider,
                                    grant.len(),
                                    progress.done,
                                ),
                            ),
                        };
                        Some(AddedPageData {
                            title,
                            lede,
                            note: progress.note.clone(),
                            done: progress.done,
                            folders: progress
                                .folders
                                .iter()
                                .map(|folder| FolderRow {
                                    title: folder.title.clone(),
                                    line: folder.line.clone(),
                                    fraction: folder.fraction,
                                })
                                .collect(),
                            withheld: grant,
                            provider: account.provider_name().to_string(),
                            stamp: post::stamp_for(account.provider_name()).into(),
                        })
                    })
                },
            )
            .await
    }
}

#[uniffi::export]
impl PenguinMail {
    /// What Grant Access does for `account`, for a page that holds no
    /// settings of it. `None` when the account went.
    pub async fn grant_access_route(
        &self,
        account: i64,
    ) -> Result<Option<crate::GrantData>, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Option<crate::GrantData>> {
                Box::pin(async move { crate::settings::grant_for(&owned, account).await })
            },
        )
        .await
    }

    /// How `account` signs in again.
    pub async fn sign_in_again_route(&self, account: i64) -> Result<AgainRoute, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, AgainRoute> {
            Box::pin(async move {
                let Some(account) = find(&owned, account).await else {
                    return AgainRoute::Form;
                };
                let sign_in = owned
                    .core
                    .read(mailrs_store::accounts::google_sign_ins)
                    .await
                    .ok()
                    .and_then(|all| all.get(&account.id).cloned());
                match browser::again(&account, sign_in.as_ref(), &owned.core) {
                    browser::Again::OnlineAccounts => AgainRoute::OnlineAccounts,
                    browser::Again::Form => AgainRoute::Form,
                    browser::Again::Browser(browser) => AgainRoute::Browser {
                        browser: browser.into(),
                    },
                    browser::Again::OwnProject { address } => AgainRoute::OwnProject { address },
                    browser::Again::Refused(browser) => AgainRoute::Refused {
                        browser: browser.into(),
                    },
                }
            })
        })
        .await
    }

    /// The certificate `account` waits on, for the review sheet. None
    /// when none is noted: the account connects again and, if the
    /// server still shows one, the banner comes back.
    pub async fn certificate_review(
        &self,
        account: i64,
    ) -> Result<Option<CertificateReview>, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Option<CertificateReview>> {
                Box::pin(async move {
                    let Some(issue) = mailrs_sync::certificate::pending(account) else {
                        // The app started with the account waiting; connecting
                        // again finds the certificate.
                        owned.core.poke(account);
                        return None;
                    };
                    Some(review_of(certificate::review(&issue, super::civil), &issue))
                })
            },
        )
        .await
    }

    /// Keeps the certificate `account` waits on, and connects it again, but
    /// only when it is the one `pin` names, the one the person reviewed. A
    /// server that showed another certificate in the meantime gets none of
    /// the person's answer.
    pub async fn accept_certificate(&self, account: i64, pin: String) -> Result<(), FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<(), FfiError>> {
                Box::pin(async move {
                    let Some(issue) = mailrs_sync::certificate::named(account, &pin) else {
                        // Nothing waits any more, or the server shows another.
                        return match mailrs_sync::certificate::pending(account) {
                            None => Ok(()),
                            Some(_) => Err(FfiError::failed(
                                "the server's certificate changed since it was reviewed",
                            )),
                        };
                    };
                    owned
                        .core
                        .accept_certificate(account, &issue)
                        .await
                        .map_err(FfiError::failed)?;
                    // The address books wait up to an hour unless asked.
                    // Nothing here waits for that read.
                    let reading = Rc::clone(&owned);
                    owned.tasks.spawner().spawn(Box::pin(async move {
                        reading.read_contacts(false).await;
                    }));
                    Ok(())
                })
            },
        )
        .await?
    }
}

async fn find(owned: &Rc<Owned>, id: i64) -> Option<Account> {
    owned
        .core
        .read(move |c| mailrs_store::accounts::account(c, id))
        .await
        .ok()
        .flatten()
}

fn keep_key(setup: &OpenSetup, read: Result<OwnClient, own_client::FileProblem>) -> OwnKeyResult {
    match read {
        Ok(own) => {
            setup.chosen.replace(Some(own));
            OwnKeyResult::Ready
        }
        Err(problem) => {
            setup.chosen.replace(None);
            OwnKeyResult::Problem {
                line: problem.to_string(),
            }
        }
    }
}

/// Reads at most the key file's limit from `path`.
async fn read_key_file(path: &str) -> Result<OwnClient, own_client::FileProblem> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|_| own_client::FileProblem::Unreadable)?;
    let mut bytes = Vec::new();
    file.take(own_client::FILE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| own_client::FileProblem::Unreadable)?;
    own_client::read_file(&bytes)
}

/// Runs one browser flow: the sheet's sink hears the pages to open, and
/// the person's cancel or the sheet's close ends the wait.
async fn run_browser(
    owned: &Rc<Owned>,
    setup: &Rc<OpenSetup>,
    browser: Browser,
    flow: Flow,
    chosen: Option<own_client::OwnClient>,
) -> BrowserResult {
    let ticket = setup.asking.ask();
    let (urls, hearing) = async_channel::unbounded();
    let (stop, cancel) = async_channel::bounded(1);
    setup.cancel.replace(Some(stop));
    setup.url.replace(None);
    let consent = matches!(flow, Flow::Consent(_));
    let again = setup.again.borrow().is_some();
    let running = browser::run(&owned.core, browser, flow, chosen, urls, cancel, || {
        setup.asking.wants(ticket)
    });
    let forwarding = async {
        while let Ok(url) = hearing.recv().await {
            setup.url.replace(Some(url.clone()));
            setup.sink.open_url(url);
        }
    };
    let (ended, ()) = futures::join!(running, forwarding);
    setup.cancel.replace(None);
    #[cfg(feature = "fake")]
    if let Some(held) = setup.hold.as_ref().and_then(|hold| hold.browser_ended()) {
        held.await;
    }
    // An account that signed in is kept even when the sheet moved on;
    // only the words are dropped.
    let wanted = setup.asking.wants(ticket);
    match ended {
        BrowserEnded::Added {
            account,
            name,
            withheld,
        } => {
            let provider = account.provider;
            let features = grant_features(&withheld, provider);
            setup.withheld.replace(withheld);
            let id = account.id;
            let _ = added(owned, &account, name.as_deref(), false);
            match wanted {
                true => BrowserResult::Added {
                    account: id,
                    again: false,
                    withheld: features,
                },
                false => BrowserResult::Nothing,
            }
        }
        BrowserEnded::Again(account) => {
            let id = account.id;
            let _ = added(owned, &account, None, true);
            match wanted {
                true => BrowserResult::Added {
                    account: id,
                    again,
                    withheld: Vec::new(),
                },
                false => BrowserResult::Nothing,
            }
        }
        BrowserEnded::Connected(account) => {
            owned.accounts_changed();
            owned.listener.changed(EngineEvent::AccountsChanged);
            match wanted {
                true => BrowserResult::Connected {
                    account: account.id,
                },
                false => BrowserResult::Nothing,
            }
        }
        _ if !wanted => BrowserResult::Nothing,
        BrowserEnded::OwnProblem { words, links, back } => BrowserResult::OwnProblem {
            words,
            links: links.into_iter().map(Into::into).collect(),
            back: back.map(own_back),
        },
        BrowserEnded::Failed(failure) => {
            let _ = consent;
            BrowserResult::Failed {
                card: failure.into(),
            }
        }
        BrowserEnded::Left => BrowserResult::Nothing,
    }
}

/// Runs Sign In With Browser for the JMAP session the sheet holds. A
/// cancel that comes once the browser came back waits for the account to
/// be kept, so the run answers only when it is.
async fn run_jmap_browser(
    owned: &Rc<Owned>,
    setup: &Rc<OpenSetup>,
    form: SignInForm,
) -> BrowserResult {
    let proposal = setup.jmap.borrow().clone();
    let address = setup.typed.borrow().clone();
    let (Some(proposal), Some(address)) = (proposal, address) else {
        return BrowserResult::Nothing;
    };
    if !setup.on_held(&form) {
        return BrowserResult::Nothing;
    }
    if !add_account::can_sign_in_jmap_browser(&proposal, form.confirmed, false)
        || setup.cancel.borrow().is_some()
    {
        return BrowserResult::Nothing;
    }
    let ticket = setup.asking.ask();
    let (urls, hearing) = async_channel::unbounded();
    let (stop, cancel) = async_channel::bounded(1);
    setup.cancel.replace(Some(stop));
    setup.url.replace(None);
    let again = setup.again.borrow().is_some();
    let dav_password = Some(form.dav_secret).filter(|secret| !secret.is_empty());
    // Cancel takes the sender, so a run that ends without it was stopped
    // by the person and failed at nothing.
    let canceling = || setup.cancel.borrow().is_none();
    let still = || setup.asking.wants(ticket);
    let running = browser::jmap(
        &owned.core,
        &address,
        &proposal,
        dav_password,
        urls,
        cancel,
        (canceling, still),
    );
    let forwarding = async {
        while let Ok(url) = hearing.recv().await {
            setup.url.replace(Some(url.clone()));
            setup.sink.open_url(url);
        }
    };
    let (ended, ()) = futures::join!(running, forwarding);
    setup.cancel.replace(None);
    #[cfg(feature = "fake")]
    if let Some(held) = setup.hold.as_ref().and_then(|hold| hold.browser_ended()) {
        held.await;
    }
    let wanted = setup.asking.wants(ticket);
    match ended {
        // The account is kept whether or not the sheet is still open.
        browser::JmapEnded::Signed(account) => {
            let _ = added(owned, &account, Some(&form.name), again);
            match wanted {
                true => BrowserResult::Added {
                    account: account.id,
                    again,
                    withheld: Vec::new(),
                },
                false => BrowserResult::Nothing,
            }
        }
        browser::JmapEnded::Failed(failure) if wanted => BrowserResult::Failed {
            card: failure.into(),
        },
        browser::JmapEnded::Failed(_) | browser::JmapEnded::Left => BrowserResult::Nothing,
    }
}

/// The pages of Google's own settings the app password page points to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AppPasswordLinks {
    pub two_step: String,
    pub app_passwords: String,
    pub labels: String,
}

/// Where the app password page's links lead.
#[uniffi::export]
pub fn app_password_links() -> AppPasswordLinks {
    AppPasswordLinks {
        two_step: gmail_password::TWO_STEP_URL.to_string(),
        app_passwords: gmail_password::APP_PASSWORDS_URL.to_string(),
        labels: gmail_password::LABELS_URL.to_string(),
    }
}

/// How long a browser sign-in waits for the person, in seconds.
#[uniffi::export]
pub fn browser_wait_seconds() -> u32 {
    mailrs_client::core::BROWSER_WAIT.as_secs() as u32
}

/// How long the browser has left, as the waiting page says it: "4:59 left".
#[uniffi::export]
pub fn time_left(seconds: u32) -> String {
    add_account::time_left(std::time::Duration::from_secs(u64::from(seconds)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_password_page_points_at_googles_own_pages() {
        let links = app_password_links();
        assert!(
            links
                .app_passwords
                .starts_with("https://myaccount.google.com/")
        );
        assert!(links.labels.contains("mail.google.com"));
    }

    #[test]
    fn the_wait_is_five_minutes_and_reads_as_a_clock() {
        assert_eq!(browser_wait_seconds(), 300);
        assert_eq!(time_left(300), "5:00 left");
        assert_eq!(time_left(59), "0:59 left");
    }

    #[test]
    fn markup_becomes_styled_runs() {
        assert_eq!(
            runs("Click <b>Create</b>, type <tt>my-app</tt> &amp; go"),
            vec![
                TextRun {
                    text: "Click ".into(),
                    style: RunStyle::Plain
                },
                TextRun {
                    text: "Create".into(),
                    style: RunStyle::Bold
                },
                TextRun {
                    text: ", type ".into(),
                    style: RunStyle::Plain
                },
                TextRun {
                    text: "my-app".into(),
                    style: RunStyle::Mono
                },
                TextRun {
                    text: " & go".into(),
                    style: RunStyle::Plain
                },
            ]
        );
    }

    #[test]
    fn a_bare_angle_bracket_is_itself() {
        assert_eq!(
            runs("a < b"),
            vec![TextRun {
                text: "a < b".into(),
                style: RunStyle::Plain
            }]
        );
    }

    #[test]
    fn every_step_of_the_setup_has_words_that_parse_to_the_same_text() {
        let mut step = Some(Step::Intro);
        while let Some(at) = step {
            let words = own_project::words(at);
            for item in &words.checklist {
                let plain: String = runs(item).iter().map(|run| run.text.as_str()).collect();
                assert!(
                    !plain.contains('<') || item.contains("&lt;"),
                    "{at:?}: {item}"
                );
            }
            step = at.next();
        }
    }
}
