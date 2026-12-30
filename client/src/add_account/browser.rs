//! The browser sign-ins behind Add Account, and the way back in for an
//! account that must sign in again, with no window in them. A window
//! shows the page that waits, opens the address the run hands it, and
//! draws how the run ended.
//!
//! An account that signed in is kept even when `still` says the window
//! moved on. Only the words are dropped.

use mailrs_domain::translate::gettext;
use mailrs_domain::{Account, GmailSignIn, MailRoute, Provider};
use mailrs_sync::sign_in::own_client::OwnClient;
use mailrs_sync::sign_in::{BrowserSignInError, ClientSource, Wanted};

use super::post::Browser;
use super::{
    Address, Failure, FailureKind, JmapProposal, Link, jmap_browser, jmap_browser_failure,
    keyring_unplugged,
};
use crate::core::Core;
use crate::own_project::{self, Step};
use crate::permission::{self, Permission};

/// Whether Add Account offers Microsoft: in a build with its client, and
/// in the demo, which signs in nowhere and shows every tile.
pub fn shows_microsoft(core: &Core) -> bool {
    core.demo || core.built_with_sign_in(Browser::Microsoft, false)
}

/// A failure that says only `said`, as the waiting page shows it.
pub fn plain_failure(said: &str) -> Failure {
    Failure {
        line: said.to_string(),
        title: gettext("Could not sign in"),
        body: said.to_string(),
        said: None,
        links: Vec::new(),
        copy: None,
        kind: FailureKind::Refused,
    }
}

/// What the browser page can say before any page opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preflight {
    /// The run may start. `lede` replaces the page's line when the
    /// environment names the Google client the page is about to show.
    Go { lede: Option<String> },
    /// Nothing would come of opening the browser.
    Refuse(Failure),
}

/// Whether a sign-in through `browser` can start. Without the build's
/// client the browser would open for nothing, so the page says why at
/// once. The demo goes on to its own message. A Google sign-in may still
/// go through the person's own project, which only the run knows.
pub fn preflight(core: &Core, browser: Browser, chosen: Option<&OwnClient>) -> Preflight {
    if core.demo {
        return Preflight::Go { lede: None };
    }
    if browser == Browser::Microsoft && !core.built_with_sign_in(browser, false) {
        return Preflight::Refuse(plain_failure(&gettext(
            "This copy of Penguin Mail was built without Microsoft sign-in. Get a release from github.com/c9dev/penguin-mail/releases.",
        )));
    }
    if browser == Browser::Google {
        match core.google_sign_in_client(chosen) {
            Err(BrowserSignInError::NoClient(_)) => {}
            Err(err) => return Preflight::Refuse(plain_failure(&err.to_string())),
            Ok(ClientSource::BuiltIn | ClientSource::Setup | ClientSource::Kept) => {}
            Ok(source @ ClientSource::Environment) => {
                return Preflight::Go {
                    lede: Some(super::pages::browser(browser, Some(source)).lede),
                };
            }
        }
    }
    Preflight::Go { lede: None }
}

/// Which address the provider's page may come back as. Google's page
/// takes no address, so the typed one must be the one that comes back.
/// Microsoft's fills its field with it and takes another one.
pub fn wanted(browser: Browser, expected: Option<String>) -> Wanted {
    match (browser, expected) {
        (_, None) => Wanted::Anyone,
        (Browser::Google, Some(address)) => Wanted::Only(address),
        (Browser::Microsoft, Some(address)) => Wanted::Suggested(address),
    }
}

/// What a browser run does.
pub enum Flow {
    /// Adds an account, or signs `again` one in again. `expected` is the
    /// address typed, when there was one.
    SignIn {
        expected: Option<String>,
        again: bool,
    },
    /// Connects the calendar of an account already signed in, through the
    /// project chosen for it when there is one.
    Consent(Account),
}

/// Where the button that goes back into the own Google project setup
/// leads.
// No `Debug`: the project's client secret stays out of logs.
#[derive(Clone)]
pub enum BackTo {
    /// The last page, with the project kept from an earlier setup.
    Saved(OwnClient),
    Step(Step),
}

/// The button that goes back into the setup, with its words.
#[derive(Clone)]
pub struct OwnBack {
    pub label: String,
    pub to: BackTo,
}

/// The button's words for a step of the setup.
pub fn go_to_step(step: Step) -> String {
    let number = step.number().map(|n| n.to_string()).unwrap_or_default();
    // Translators: the button that goes back to a step of the Google project setup.
    mailrs_domain::translate::fill(&gettext("Go to Step {number}"), &[("number", &number)])
}

/// How a browser run ended.
pub enum BrowserEnded {
    /// An account signed in and is kept.
    Added {
        account: Account,
        /// The name the provider gave, for the send-as address.
        name: Option<String>,
        /// What Google's page left unticked.
        withheld: Vec<Permission>,
    },
    /// The account that was asked to sign in again did.
    Again(Account),
    /// A calendar was connected.
    Connected(Account),
    /// The person's own Google project explains why it failed.
    OwnProblem {
        words: String,
        links: Vec<Link>,
        back: Option<OwnBack>,
    },
    Failed(Failure),
    /// The window moved on, and the failure goes unsaid.
    Left,
}

/// Runs a browser sign-in. `urls` hears the page to open, `cancel` ends
/// the wait, and `still` says whether the window still wants the words.
pub async fn run(
    core: &Core,
    browser: Browser,
    flow: Flow,
    chosen: Option<OwnClient>,
    urls: async_channel::Sender<String>,
    cancel: async_channel::Receiver<()>,
    still: impl Fn() -> bool,
) -> BrowserEnded {
    let (expected, again) = match &flow {
        Flow::SignIn { expected, again } => (expected.clone(), *again),
        Flow::Consent(account) => (Some(account.email.clone()), false),
    };
    let signed = match flow {
        Flow::Consent(account) => {
            return match core
                .connect_calendar(account, chosen.clone(), urls, cancel)
                .await
            {
                Ok(account) => BrowserEnded::Connected(account),
                Err(_) if !still() => BrowserEnded::Left,
                Err(err) => failed(&err, browser, chosen, expected, core, &still).await,
            };
        }
        Flow::SignIn { .. } => {
            core.sign_in_in_browser(
                browser,
                urls,
                wanted(browser, expected.clone()),
                cancel,
                chosen.clone(),
            )
            .await
        }
    };
    match signed {
        Ok((account, _)) if again => BrowserEnded::Again(account),
        Ok((account, name)) => {
            // Microsoft's consent is all or nothing, so only Google's page
            // can leave a feature off.
            let withheld = match browser {
                Browser::Google => permission::withheld_permissions(crate::offered::withheld_for(
                    core.account(account.id).as_ref().map(|s| s.services()),
                )),
                Browser::Microsoft => Vec::new(),
            };
            BrowserEnded::Added {
                account,
                name,
                withheld,
            }
        }
        Err(_) if !still() => BrowserEnded::Left,
        Err(err) => failed(&err, browser, chosen, expected, core, &still).await,
    }
}

/// Why a run failed, in the own project's words when they explain it.
async fn failed(
    err: &anyhow::Error,
    browser: Browser,
    chosen: Option<OwnClient>,
    expected: Option<String>,
    core: &Core,
    still: &impl Fn() -> bool,
) -> BrowserEnded {
    if browser == Browser::Google {
        let problem = own_failure(core, err, chosen, expected).await;
        // The dialog may have moved on while it looked.
        if !still() {
            return BrowserEnded::Left;
        }
        if let Some(problem) = problem {
            return problem;
        }
    }
    BrowserEnded::Failed(
        keyring_unplugged(err, crate::keyring_plug::current())
            .unwrap_or_else(|| plain_failure(&err.to_string())),
    )
}

/// The words for a Google sign-in through the person's own project that
/// failed, and the way back into the setup, or `None` when the error is
/// no problem of the project's.
async fn own_failure(
    core: &Core,
    err: &anyhow::Error,
    chosen: Option<OwnClient>,
    address: Option<String>,
) -> Option<BrowserEnded> {
    if let Some(BrowserSignInError::OwnClientMissing) = err.downcast_ref::<BrowserSignInError>() {
        let back = match core.saved_project().await {
            Some(own) => OwnBack {
                // Translators: Google is a name; keep it as it is.
                label: gettext("Use your Google project again"),
                to: BackTo::Saved(own),
            },
            None => OwnBack {
                label: go_to_step(Step::File),
                to: BackTo::Step(Step::File),
            },
        };
        return Some(BrowserEnded::OwnProblem {
            words: err.to_string(),
            links: Vec::new(),
            back: Some(back),
        });
    }
    let source = core.google_sign_in_source(chosen.as_ref(), address).await;
    let problem = own_project::problem(err, source)?;
    let links = problem
        .open
        .map(|url| {
            vec![Link {
                label: gettext("Open Google Cloud"),
                url,
            }]
        })
        .unwrap_or_default();
    let back = problem.back_to.map(|step| OwnBack {
        label: go_to_step(step),
        to: BackTo::Step(step),
    });
    Some(BrowserEnded::OwnProblem {
        words: problem.words,
        links,
        back,
    })
}

/// How a JMAP server's own sign-in page ended.
pub enum JmapEnded {
    Signed(Account),
    Failed(Failure),
    /// The person canceled, or the window moved on.
    Left,
}

/// Signs in through a JMAP server's own page. `canceling` says whether
/// the person asked to stop, which is no failure.
pub async fn jmap(
    core: &Core,
    address: &Address,
    proposal: &JmapProposal,
    dav_password: Option<String>,
    urls: async_channel::Sender<String>,
    cancel: async_channel::Receiver<()>,
    (canceling, still): (impl Fn() -> bool, impl Fn() -> bool),
) -> JmapEnded {
    let signed = core
        .sign_in_jmap_browser(
            jmap_browser(proposal),
            address.full(),
            dav_password,
            urls,
            cancel,
        )
        .await;
    match signed {
        Ok(account) => JmapEnded::Signed(account),
        Err(_) if canceling() || !still() => JmapEnded::Left,
        Err(err) => JmapEnded::Failed(
            keyring_unplugged(&err, crate::keyring_plug::current())
                .unwrap_or_else(|| jmap_browser_failure(&err, proposal)),
        ),
    }
}

/// What a sign-in through `browser` for `address` needs first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// The browser may open.
    Go,
    /// The address signs in through a project of the person's own, which
    /// the setup makes.
    OwnProject { address: String },
    /// This build has no Google client, and no address to set one up for.
    NoGoogle,
    /// This build has no Microsoft client.
    NoMicrosoft,
}

/// Where a browser sign-in goes. Without the build's client the browser
/// would open for nothing, so say why at once. An own account signs in
/// again through its own client. The built-in client carries no mail
/// scope, so an account on it signs in again through a project of the
/// person's own, unless the environment names one. The demo goes on to
/// its own message.
pub fn route(
    core: &Core,
    browser: Browser,
    address: Option<&str>,
    held: Option<&GmailSignIn>,
) -> Route {
    let environment = matches!(
        core.google_sign_in_client(None),
        Ok(ClientSource::Environment)
    );
    route_with(browser, address, held, (core.demo, environment), |own| {
        core.built_with_sign_in(browser, own)
    })
}

fn route_with(
    browser: Browser,
    address: Option<&str>,
    held: Option<&GmailSignIn>,
    (demo, environment): (bool, bool),
    built: impl Fn(bool) -> bool,
) -> Route {
    let held = held.filter(|_| browser == Browser::Google);
    let own_account =
        held.is_some_and(|sign_in| sign_in.client() == mailrs_domain::SignInClient::Own);
    let built_in_account = held == Some(&GmailSignIn::BuiltInApi) && !environment;
    if demo || (!built_in_account && built(own_account)) {
        return Route::Go;
    }
    match (browser, address) {
        (Browser::Google, Some(address)) => Route::OwnProject {
            address: address.to_string(),
        },
        (Browser::Google, None) => Route::NoGoogle,
        (Browser::Microsoft, _) => Route::NoMicrosoft,
    }
}

/// How an account that must sign in again does it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Again {
    /// On the desktop's Online Accounts, which says what it needs.
    OnlineAccounts,
    /// On the Add Account form for the account's own servers, or a Gmail
    /// app password.
    Form,
    /// In the browser, which `route` has already cleared.
    Browser(Browser),
    /// Through the person's own Google project, which the account kept or
    /// needs.
    OwnProject { address: String },
    /// The browser cannot open for this account in this build.
    Refused(Browser),
}

/// How `account` signs in again, given how Google reads its mail.
pub fn again(account: &Account, sign_in: Option<&GmailSignIn>, core: &Core) -> Again {
    again_with(account, sign_in, |browser| {
        route(core, browser, Some(&account.email), sign_in)
    })
}

fn again_with(
    account: &Account,
    sign_in: Option<&GmailSignIn>,
    route: impl Fn(Browser) -> Route,
) -> Again {
    // A Google account added for its calendar has only the built-in
    // client's token to renew: no app password, and Online Accounts holds
    // nothing of it.
    if account.mail_off {
        return Again::Browser(Browser::Google);
    }
    // A Gmail account that reads its mail over IMAP signs in again with a
    // new app password, and one on Online Accounts signs in again there.
    if account.provider == Provider::Gmail && sign_in.is_some_and(GmailSignIn::on_online_accounts) {
        return Again::OnlineAccounts;
    }
    if account.provider == Provider::Gmail
        && sign_in.is_some_and(|sign_in| sign_in.route() == MailRoute::Imap)
    {
        return Again::Form;
    }
    let Some(browser) = Browser::of(account.provider) else {
        return Again::Form;
    };
    match route(browser) {
        Route::Go => Again::Browser(browser),
        Route::OwnProject { address } => Again::OwnProject { address },
        Route::NoGoogle | Route::NoMicrosoft => Again::Refused(browser),
    }
}

#[cfg(test)]
mod tests {
    use mailrs_domain::{AccountState, SignInClient};

    use super::*;

    fn account(provider: Provider) -> Account {
        Account {
            mail_off: false,
            id: 1,
            email: "dana@example.org".into(),
            state: AccountState::NeedsReauth,
            provider,
            provider_name: None,
        }
    }

    #[test]
    fn a_google_address_comes_back_only_as_itself() {
        assert_eq!(
            wanted(Browser::Google, Some("me@gmail.com".into())),
            Wanted::Only("me@gmail.com".into())
        );
        assert_eq!(wanted(Browser::Google, None), Wanted::Anyone);
    }

    #[test]
    fn a_microsoft_address_is_only_suggested() {
        assert_eq!(
            wanted(Browser::Microsoft, Some("me@outlook.com".into())),
            Wanted::Suggested("me@outlook.com".into())
        );
    }

    fn go(_: Browser) -> Route {
        Route::Go
    }

    #[test]
    fn a_gmail_account_on_the_imap_route_signs_in_again_with_an_app_password() {
        let sign_in = GmailSignIn::AppPassword {
            google: SignInClient::BuiltIn,
        };
        assert_eq!(
            again_with(&account(Provider::Gmail), Some(&sign_in), go),
            Again::Form
        );
    }

    #[test]
    fn an_account_on_online_accounts_signs_in_again_there() {
        let sign_in = GmailSignIn::OnlineAccounts {
            goa_id: "account_1".into(),
        };
        assert_eq!(
            again_with(&account(Provider::Gmail), Some(&sign_in), go),
            Again::OnlineAccounts
        );
    }

    #[test]
    fn an_account_on_the_built_in_client_signs_in_again_through_its_own_project() {
        // The built-in client carries no mail scope.
        let route = route_with(
            Browser::Google,
            Some("dana@example.org"),
            Some(&GmailSignIn::BuiltInApi),
            (false, false),
            |_| true,
        );
        assert_eq!(
            route,
            Route::OwnProject {
                address: "dana@example.org".into()
            }
        );
        // Unless the environment names a client, which wins.
        let route = route_with(
            Browser::Google,
            Some("dana@example.org"),
            Some(&GmailSignIn::BuiltInApi),
            (false, true),
            |_| true,
        );
        assert_eq!(route, Route::Go);
    }

    #[test]
    fn an_account_on_its_own_project_signs_in_again_in_the_browser() {
        assert_eq!(
            route_with(
                Browser::Google,
                Some("dana@example.org"),
                Some(&GmailSignIn::OwnProject),
                (false, false),
                |own| own
            ),
            Route::Go,
            "an own account needs no build client"
        );
    }

    #[test]
    fn an_imap_account_signs_in_again_on_its_form() {
        assert_eq!(again_with(&account(Provider::Imap), None, go), Again::Form);
    }

    #[test]
    fn a_build_without_microsoft_refuses_before_any_page_opens() {
        assert_eq!(
            route_with(Browser::Microsoft, None, None, (false, false), |_| false),
            Route::NoMicrosoft
        );
        assert_eq!(
            route_with(Browser::Google, None, None, (false, false), |_| false),
            Route::NoGoogle
        );
        assert_eq!(
            route_with(Browser::Microsoft, None, None, (true, false), |_| false),
            Route::Go,
            "the demo goes on to its own message"
        );
        let refused = again_with(&account(Provider::Microsoft), None, |_| Route::NoMicrosoft);
        assert_eq!(refused, Again::Refused(Browser::Microsoft));
    }

    #[test]
    fn the_demo_refuses_a_browser_sign_in_in_its_own_words() {
        // The demo goes on to the core's own message rather than refusing
        // ahead of the page.
        let core = crate::core::Core::open(true).expect("the demo opens");
        assert_eq!(
            preflight(&core, Browser::Microsoft, None),
            Preflight::Go { lede: None }
        );
        let (urls, _heard) = async_channel::unbounded();
        let (_cancel, canceled) = async_channel::bounded(1);
        let ended = futures::executor::block_on(run(
            &core,
            Browser::Google,
            Flow::SignIn {
                expected: None,
                again: false,
            },
            None,
            urls,
            canceled,
            || true,
        ));
        let BrowserEnded::Failed(failure) = ended else {
            panic!("the demo adds no account");
        };
        assert!(failure.body.contains("Demo mode cannot add real accounts"));
    }
}
