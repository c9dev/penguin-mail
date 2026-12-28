//! Add Account as Swift draws it: the pages' words, the lookup, and the
//! sign-in with its certificate question. The decisions are `client`'s
//! (`add_account::{pages, run}`); this module holds the state of one open
//! sheet, as the GTK dialog holds it in its fields, and hands Swift plain
//! records.
//!
//! Only the sheet's words go when its handle drops. An account that
//! signed in is kept and started either way, and the listener hears
//! `AccountsChanged`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use mailrs_client::add_account::pages::{self, Advice};
use mailrs_client::add_account::post::{self, Stamp};
use mailrs_client::add_account::run::{self, Asker, Ended};
use mailrs_client::add_account::run::{CalendarEnded, ExchangeEnded};
use mailrs_client::add_account::{
    self, Address, Asking, Continue, Failure, FailureKind, JmapProposal, Kept, Link, Next,
    Proposal, Protocol, Removal, Role, Typed,
};
use mailrs_client::certificate;
use mailrs_discover::Security;
use mailrs_domain::Account;
use mailrs_tls::CertIssue;

use crate::PenguinMail;
use crate::error::FfiError;
use crate::events::EngineEvent;
use crate::owner::{Owned, OwnerSettings};

/// A provider's mark.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct StampData {
    pub letter: String,
    /// `#rrggbb`.
    pub colour: String,
    /// The file stem under the logos folder, when the mark is artwork.
    pub logo: Option<String>,
}

impl From<Stamp> for StampData {
    fn from(stamp: Stamp) -> StampData {
        StampData {
            letter: stamp.letter.to_string(),
            colour: stamp.colour.to_string(),
            logo: stamp.logo.map(str::to_string),
        }
    }
}

/// The providers with a tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TileKind {
    Google,
    Microsoft,
    Icloud,
    Fastmail,
    Yahoo,
    Other,
}

impl From<post::Tile> for TileKind {
    fn from(tile: post::Tile) -> TileKind {
        match tile {
            post::Tile::Google => TileKind::Google,
            post::Tile::Microsoft => TileKind::Microsoft,
            post::Tile::Icloud => TileKind::Icloud,
            post::Tile::Fastmail => TileKind::Fastmail,
            post::Tile::Yahoo => TileKind::Yahoo,
            post::Tile::Other => TileKind::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TileData {
    pub kind: TileKind,
    pub title: String,
    pub subtitle: String,
    /// What a screen reader says for the tile.
    pub described: String,
    pub in_browser: bool,
    pub stamp: StampData,
}

/// What a by-hand row opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ByHandKind {
    Servers,
    Exchange,
    Calendar,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ByHandData {
    pub kind: ByHandKind,
    pub title: String,
    pub subtitle: String,
}

/// The page that picks a provider, and the first-run window's body.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PickPage {
    pub title: String,
    pub lede: String,
    pub tiles: Vec<TileData>,
    pub legend: String,
    pub by_hand: Vec<ByHandData>,
}

impl From<pages::Pick> for PickPage {
    fn from(pick: pages::Pick) -> PickPage {
        PickPage {
            title: pick.title,
            lede: pick.lede,
            tiles: pick
                .tiles
                .into_iter()
                .map(|tile| TileData {
                    kind: tile.tile.into(),
                    title: tile.title,
                    subtitle: tile.subtitle,
                    described: tile.described,
                    in_browser: tile.in_browser,
                    stamp: tile.stamp.into(),
                })
                .collect(),
            legend: pick.legend,
            by_hand: pick
                .by_hand
                .into_iter()
                .map(|row| ByHandData {
                    kind: match row.kind {
                        pages::ByHand::Servers => ByHandKind::Servers,
                        pages::ByHand::Exchange => ByHandKind::Exchange,
                        pages::ByHand::Calendar => ByHandKind::Calendar,
                    },
                    title: row.title,
                    subtitle: row.subtitle,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LinkData {
    pub label: String,
    pub url: String,
}

impl From<Link> for LinkData {
    fn from(link: Link) -> LinkData {
        LinkData {
            label: link.label,
            url: link.url,
        }
    }
}

/// A card of advice under the password field.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AdviceData {
    pub title: String,
    pub body: String,
    pub link: Option<LinkData>,
}

impl From<Advice> for AdviceData {
    fn from(advice: Advice) -> AdviceData {
        AdviceData {
            title: advice.title,
            body: advice.body,
            link: advice.link.map(Into::into),
        }
    }
}

/// The yes the person gives to servers Penguin Mail guessed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AgreeData {
    pub title: String,
    pub line: String,
}

/// The password page, for IMAP, POP3 or JMAP servers.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PasswordPageData {
    /// The page's id, which the form typed on it hands back, so a secret
    /// goes only to the servers this page shows.
    pub page: u64,
    pub title: String,
    pub lede: String,
    /// What the secret field is called: Password, App Password, API Token.
    pub field_title: String,
    pub hint: Option<AdviceData>,
    pub agree: Option<AgreeData>,
    /// The incoming and outgoing servers, one row each. A JMAP page has
    /// one row, the session's host.
    pub servers: Vec<ServerRow>,
    pub summary: String,
    pub pop3_line: Option<String>,
    pub asks_name: bool,
    /// A JMAP page may take a token in place of a password.
    pub offers_token: bool,
    /// Whether the field takes a token, which the sign-in hands back.
    pub token: bool,
    pub asks_dav_password: bool,
    /// The IMAP servers discovery found beside a JMAP session, one step
    /// away: the row's title and line.
    pub imap_instead: Option<ServerRow>,
    pub stamp: StampData,
    pub provider: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerRow {
    pub title: String,
    pub line: String,
}

/// What looking up an address came to.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum LookedUp {
    /// The address looks like a slip; offer `better`, under `line`.
    Suggest { better: String, line: String },
    /// Stay on the address page and say this.
    Say { line: String },
    /// Sign in to servers.
    Password { page: PasswordPageData },
    /// Servers nothing could find: Server Settings, under a line.
    Manual {
        page: PasswordPageData,
        line: String,
    },
    /// The provider lets no other mail app in.
    Closed {
        title: String,
        body: String,
        stamp: StampData,
        link: Option<LinkData>,
    },
    /// The address signs in through a provider's own browser page.
    Browser { tile: TileKind },
    /// An Exchange account signs in again: its address, server and user
    /// name are kept and not to be changed.
    Exchange {
        email: String,
        server: String,
        user: String,
    },
    /// A calendar account signs in again: its server and user name.
    Calendar { server: String, user: String },
    /// A Gmail account on IMAP signs in again with a new app password.
    AppPassword { email: String },
}

/// A card that says why a sign-in failed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FailureCard {
    pub line: String,
    pub title: String,
    pub body: String,
    pub said: Option<String>,
    pub links: Vec<LinkData>,
    pub copy: Option<String>,
    /// The server that did not answer, when one did not.
    pub unreachable_host: Option<String>,
    /// Whether the password reached the second server first.
    pub password_sent: bool,
    /// What replaces the page's heading, and the line under it, when a
    /// server did not answer: "Could not reach {host}", and that the
    /// password was not sent when it was not.
    pub page_title: Option<String>,
    pub page_lede: Option<String>,
}

impl From<Failure> for FailureCard {
    fn from(failure: Failure) -> FailureCard {
        let (unreachable_host, password_sent) = match &failure.kind {
            FailureKind::Unreachable {
                host,
                password_sent,
                ..
            } => (Some(host.clone()), *password_sent),
            FailureKind::Refused => (None, false),
        };
        let (page_title, page_lede) = match failure.unreachable_page() {
            Some((title, lede)) => (Some(title), lede),
            None => (None, None),
        };
        FailureCard {
            line: failure.line,
            title: failure.title,
            body: failure.body,
            said: failure.said,
            links: failure.links.into_iter().map(Into::into).collect(),
            copy: failure.copy,
            unreachable_host,
            password_sent,
            page_title,
            page_lede,
        }
    }
}

/// What the person typed on the password page.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SignInForm {
    /// The id of the page it was typed on, from its `PasswordPageData`.
    pub page: u64,
    /// The password, app password or token. Rust clears nothing; Swift
    /// clears its copy once this is handed over.
    pub secret: String,
    /// The outgoing server's own password, when it takes one.
    pub smtp_secret: String,
    /// The calendar and contacts password a JMAP token sign-in may ask for.
    pub dav_secret: String,
    /// What to call the account.
    pub name: String,
    /// Whether the secret is a token.
    pub token: bool,
    /// Whether the person said yes to servers Penguin Mail guessed.
    pub confirmed: bool,
}

/// What a sign-in came to.
// One is made per sign-in and handed to Swift at once, and uniffi's enums
// hold no boxes, so the larger variant costs nothing worth a seam.
#[expect(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum SignedIn {
    /// The account exists and syncs. `again` says it was signing in again.
    Added { account: i64, again: bool },
    /// The servers turned the sign-in down, or did not answer.
    Failed { card: FailureCard },
    /// The servers failed and the next ones need a yes first.
    Confirm {
        card: FailureCard,
        page: PasswordPageData,
    },
    /// Nothing to sign in to: the form is not ready, or the sheet moved on.
    Nothing,
}

/// A certificate the system refused, as the review sheet reads it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CertificateReview {
    /// The server and its certificate's SHA-256 fingerprint, which an
    /// answer to this review names, so a different certificate or server
    /// is never accepted in its place.
    pub pin: String,
    pub heading: String,
    pub body: String,
    /// Label, value and whether the value is a fingerprint.
    pub rows: Vec<CertificateRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CertificateRow {
    pub label: String,
    pub value: String,
    pub fingerprint: bool,
}

/// What a sheet asks Swift, which answers through `answer_certificate`.
#[uniffi::export(with_foreign)]
pub trait SetupSink: Send + Sync {
    /// Swift opens this page in the browser. It is a sign-in page, for a
    /// run started by `sign_in_browser`.
    fn open_url(&self, url: String);

    /// The sign-in needs the person to decide on `review`. Answer with
    /// `ask`. A sheet that closes first counts as Cancel.
    fn certificate(&self, ask: u64, review: CertificateReview);
}

/// Lets this crate's tests make a lookup's answer arrive late: what
/// `looked_up` gives back is awaited after the core answered and before
/// the sheet hears the answer.
#[cfg(feature = "fake")]
pub trait SetupHold: Send + Sync {
    fn looked_up(&self) -> Option<futures::future::BoxFuture<'static, ()>>;

    /// What the browser run's end waits for before the sheet hears it.
    fn browser_ended(&self) -> Option<futures::future::BoxFuture<'static, ()>> {
        None
    }
}

#[cfg(feature = "fake")]
type Holding = Arc<dyn SetupHold>;
#[cfg(not(feature = "fake"))]
type Holding = std::convert::Infallible;

mod browser;
pub use browser::*;

static NEXT_SETUP: AtomicU64 = AtomicU64::new(0);

/// An Add Account sheet Swift has open. Dropping it closes the sheet.
#[derive(uniffi::Object)]
pub struct SetupHandle {
    pub(crate) mail: Weak<PenguinMail>,
    pub(crate) key: u64,
}

/// The state of one open sheet, on the owner's thread.
pub(crate) struct OpenSetup {
    sink: Arc<dyn SetupSink>,
    asking: Asking,
    microsoft: bool,
    #[cfg_attr(not(feature = "fake"), allow(dead_code))]
    hold: Option<Holding>,
    again: RefCell<Option<Account>>,
    /// What the JMAP account signing in again kept from before.
    again_jmap: Cell<pages::JmapAgain>,
    typed: RefCell<Option<Address>>,
    declined: RefCell<Option<Address>>,
    proposal: RefCell<Option<Proposal>>,
    jmap: RefCell<Option<JmapProposal>>,
    /// Every password page shown, by its id, so Back can hold one again
    /// and a sign-in goes only to the servers of the page on show.
    shown: RefCell<HashMap<u64, Shown>>,
    /// The id of the page whose servers are held.
    held: Cell<u64>,
    asked: Cell<u64>,
    /// Ends the wait for the browser.
    cancel: RefCell<Option<async_channel::Sender<()>>>,
    /// The page the browser was sent to last.
    url: RefCell<Option<String>>,
    /// The Google project the person chose in the setup.
    chosen: RefCell<Option<mailrs_sync::sign_in::own_client::OwnClient>>,
    /// What Google's page left unticked for the account just added.
    withheld: RefCell<Vec<mailrs_client::permission::Permission>>,
    certificates: RefCell<HashMap<u64, oneshot::Sender<bool>>>,
}

impl OpenSetup {
    fn new(microsoft: bool, sink: Arc<dyn SetupSink>, hold: Option<Holding>) -> Rc<OpenSetup> {
        Rc::new(OpenSetup {
            sink,
            asking: Asking::default(),
            microsoft,
            hold,
            again: RefCell::default(),
            again_jmap: Cell::default(),
            typed: RefCell::default(),
            declined: RefCell::default(),
            proposal: RefCell::default(),
            jmap: RefCell::default(),
            shown: RefCell::default(),
            held: Cell::new(0),
            asked: Cell::new(0),
            cancel: RefCell::default(),
            url: RefCell::default(),
            chosen: RefCell::default(),
            withheld: RefCell::default(),
            certificates: RefCell::default(),
        })
    }

    /// The sheet closed: no answer is wanted, and every certificate
    /// question left open is a Cancel.
    fn close(&self) {
        self.asking.close();
        self.certificates.borrow_mut().clear();
        self.cancel_browser();
    }

    /// The sheet signs in another address than the account it signed in
    /// again: that is a new account, with no name kept and no sign-in
    /// again to record. `address` is what the sheet goes on with.
    pub(crate) fn leave_again_unless(&self, address: Option<&str>) {
        let same = match (self.again.borrow().as_ref(), address) {
            (Some(account), Some(address)) => account.email.eq_ignore_ascii_case(address.trim()),
            _ => false,
        };
        if !same {
            self.again.replace(None);
            self.again_jmap.take();
        }
    }

    /// Ends the wait for the browser, when there is one.
    fn cancel_browser(&self) {
        if let Some(stop) = self.cancel.borrow_mut().take() {
            let _ = stop.try_send(());
        }
    }
}

pub(crate) fn review_of(review: certificate::Review, issue: &CertIssue) -> CertificateReview {
    CertificateReview {
        pin: mailrs_sync::certificate::name(issue),
        heading: review.heading,
        body: review.body,
        rows: review
            .rows
            .into_iter()
            .map(|(label, value, fingerprint)| CertificateRow {
                label,
                value,
                fingerprint,
            })
            .collect(),
    }
}

/// The certificate question of a sign-in run, and the page it started
/// on, whose servers alone it may record.
struct Asks(Rc<OpenSetup>, u64);

impl Asker for Asks {
    async fn accept(&self, issue: Arc<CertIssue>) -> bool {
        let ask = self.0.asked.get() + 1;
        self.0.asked.set(ask);
        let (answer, answered) = oneshot::channel();
        self.0.certificates.borrow_mut().insert(ask, answer);
        let review = review_of(certificate::review(&issue, civil), &issue);
        self.0.sink.certificate(ask, review);
        // A sheet that closes drops the sender: that is a Cancel.
        answered.await.unwrap_or(false)
    }

    fn trying(&self, next: &Proposal) {
        // Sign In again on the same page goes on from the servers tried. A
        // page Back moved to keeps its own.
        if let Some(shown) = self.0.shown.borrow_mut().get_mut(&self.1) {
            shown.servers = Held::Servers(next.clone());
        }
        if self.0.held.get() == self.1 {
            self.0.proposal.replace(Some(next.clone()));
        }
    }
}

/// `epoch` seconds as a date, `2026-12-17`.
pub(crate) fn civil(epoch: i64) -> String {
    let days = epoch.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_part = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_part + 2) / 5 + 1;
    let month = if month_part < 10 {
        month_part + 3
    } else {
        month_part - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn password_page(page: pages::PasswordPage) -> PasswordPageData {
    PasswordPageData {
        page: 0,
        title: page.title,
        lede: page.lede,
        field_title: page.field_title,
        hint: page.hint.map(Into::into),
        agree: page.agree.map(|(title, line)| AgreeData { title, line }),
        servers: vec![
            ServerRow {
                title: page.incoming_title,
                line: page.incoming_line,
            },
            ServerRow {
                title: mailrs_domain::translate::gettext("Outgoing"),
                line: page.outgoing_line,
            },
        ],
        summary: page.summary,
        pop3_line: page.pop3_line,
        asks_name: page.asks_name,
        offers_token: false,
        token: false,
        asks_dav_password: false,
        imap_instead: None,
        stamp: page.stamp.into(),
        provider: page.provider,
    }
}

fn jmap_page(page: pages::JmapPage, token: bool) -> PasswordPageData {
    PasswordPageData {
        page: 0,
        title: page.title,
        lede: page.lede,
        field_title: page.field_title,
        hint: page.hint.map(Into::into),
        agree: page.agree.map(|(title, line)| AgreeData { title, line }),
        servers: vec![ServerRow {
            title: mailrs_domain::translate::gettext("Session"),
            line: page.session,
        }],
        summary: String::new(),
        pop3_line: None,
        asks_name: page.asks_name,
        offers_token: page.offers_token_switch,
        token,
        asks_dav_password: page.asks_dav_password,
        imap_instead: page
            .imap_instead
            .map(|(title, line)| ServerRow { title, line }),
        stamp: page.stamp.into(),
        provider: page.provider,
    }
}

/// The servers a password page signs in to.
#[derive(Clone)]
enum Held {
    Servers(Proposal),
    Session(JmapProposal),
}

/// A password page shown: its servers, and the address it was for.
#[derive(Clone)]
struct Shown {
    servers: Held,
    typed: Option<Address>,
}

impl OpenSetup {
    /// Keeps `servers` as the page about to show and holds them, giving
    /// the page its id.
    fn keep(&self, servers: Held) -> u64 {
        let id = self.shown.borrow().len() as u64 + 1;
        let typed = self.typed.borrow().clone();
        self.shown.borrow_mut().insert(
            id,
            Shown {
                servers: servers.clone(),
                typed,
            },
        );
        self.keep_held(id, servers);
        id
    }

    /// Holds the servers of page `id` again, as Back shows it. False for a
    /// page this sheet never showed.
    fn hold(&self, id: u64) -> bool {
        let Some(shown) = self.shown.borrow().get(&id).cloned() else {
            return false;
        };
        // A sign-in still running for the page left stops trying more
        // servers, and its answer goes unsaid.
        self.asking.forget();
        self.typed.replace(shown.typed);
        self.keep_held(id, shown.servers);
        true
    }

    fn keep_held(&self, id: u64, servers: Held) {
        self.held.set(id);
        match servers {
            Held::Servers(proposal) => {
                self.jmap.replace(None);
                self.proposal.replace(Some(proposal));
            }
            Held::Session(proposal) => {
                self.proposal.replace(None);
                self.jmap.replace(Some(proposal));
            }
        }
    }

    /// Whether `form` was typed on the page whose servers are held: a
    /// secret typed on one page never goes to another page's servers.
    fn on_held(&self, form: &SignInForm) -> bool {
        form.page == self.held.get()
    }

    /// The password page for `proposal`, held for the sign-in.
    fn show_password(&self, proposal: Proposal) -> PasswordPageData {
        let typed = self.typed.borrow().clone();
        let again = self.again.borrow().clone();
        let mut page = password_page(pages::password(&proposal, typed.as_ref(), again.as_ref()));
        page.page = self.keep(Held::Servers(proposal));
        page
    }

    fn show_jmap(&self, proposal: JmapProposal, token: bool) -> PasswordPageData {
        let typed = self.typed.borrow().clone();
        let again = self.again.borrow().clone();
        // A server that takes nothing but a token shows no switch, so its
        // field is a token whatever the switch said.
        let token = token || proposal.token || add_account::token_only(&proposal);
        let page = jmap_page(
            pages::jmap(
                &proposal,
                typed.as_ref(),
                token,
                again.as_ref(),
                self.again_jmap.get(),
            ),
            token,
        );
        PasswordPageData {
            page: self.keep(Held::Session(proposal)),
            ..page
        }
    }
}

#[uniffi::export]
impl PenguinMail {
    /// The first-run page: the tiles and rows that start Add Account.
    pub async fn welcome(&self) -> Result<PickPage, FfiError> {
        self.run(|owned| -> LocalBoxFuture<'static, PickPage> {
            let microsoft = add_account::browser::shows_microsoft(&owned.core);
            Box::pin(async move { pages::welcome(microsoft).into() })
        })
        .await
    }

    /// The page that picks a provider, for Add Account from a menu.
    pub async fn pick_provider(&self) -> Result<PickPage, FfiError> {
        self.run(|owned| -> LocalBoxFuture<'static, PickPage> {
            let microsoft = add_account::browser::shows_microsoft(&owned.core);
            Box::pin(async move { pages::pick(microsoft).into() })
        })
        .await
    }

    /// Whether the window shows the welcome in place of the mail: the
    /// person has no account of any kind. The demo shows it only when
    /// `MAILRS_DEMO_FIRST_RUN` is set.
    pub async fn shows_welcome(&self) -> Result<bool, FfiError> {
        self.run(|owned| -> LocalBoxFuture<'static, Result<bool, FfiError>> {
            Box::pin(async move {
                if owned.core.demo {
                    return Ok(std::env::var_os("MAILRS_DEMO_FIRST_RUN").is_some());
                }
                owned
                    .core
                    .read(|c| Ok(mailrs_store::accounts::list_accounts(c)?.is_empty()))
                    .await
                    .map_err(FfiError::failed)
            })
        })
        .await?
    }

    /// Opens an Add Account sheet. `sink` hears the questions a sign-in
    /// asks. Dropping the handle closes the sheet.
    pub fn open_setup(self: Arc<Self>, sink: Arc<dyn SetupSink>) -> Arc<SetupHandle> {
        self.open_setup_with(sink, None)
    }
}

impl PenguinMail {
    /// [`PenguinMail::open_setup`], with `hold` deciding when a lookup's
    /// answer reaches the sheet, for this crate's tests.
    #[cfg(feature = "fake")]
    pub fn open_setup_holding(
        self: Arc<Self>,
        sink: Arc<dyn SetupSink>,
        hold: Arc<dyn SetupHold>,
    ) -> Arc<SetupHandle> {
        self.open_setup_with(sink, Some(hold))
    }

    fn open_setup_with(
        self: Arc<Self>,
        sink: Arc<dyn SetupSink>,
        hold: Option<Holding>,
    ) -> Arc<SetupHandle> {
        let key = NEXT_SETUP.fetch_add(1, Ordering::Relaxed);
        self.post(move |owned| {
            let microsoft = add_account::browser::shows_microsoft(&owned.core);
            let setup = OpenSetup::new(microsoft, sink, hold);
            owned.setups.borrow_mut().insert(key, setup);
        });
        Arc::new(SetupHandle {
            mail: Arc::downgrade(&self),
            key,
        })
    }
}

impl SetupHandle {
    pub(crate) fn mail(&self) -> Result<Arc<PenguinMail>, FfiError> {
        self.mail.upgrade().ok_or(FfiError::Closed)
    }
}

#[uniffi::export]
impl SetupHandle {
    /// Looks the address up and says what to show next.
    pub async fn look(&self, typed: String) -> Result<LookedUp, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, LookedUp> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return LookedUp::Say {
                            line: String::new(),
                        };
                    };
                    look(&owned, &setup, &typed).await
                })
            })
            .await
    }

    /// The lookup page's heading for the address typed, or None when it is
    /// not one.
    pub async fn lookup_title(&self, typed: String) -> Result<Option<String>, FfiError> {
        self.mail()?
            .run(move |_| -> LocalBoxFuture<'static, Option<String>> {
                Box::pin(async move {
                    Address::parse(&typed).map(|address| pages::lookup_title(&address))
                })
            })
            .await
    }

    /// The account the sheet signs in again, if it does.
    pub async fn signing_again(&self) -> Result<Option<i64>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, Option<i64>> {
                Box::pin(async move {
                    let setup = owned.setups.borrow().get(&key).cloned()?;
                    setup.again.borrow().as_ref().map(|account| account.id)
                })
            })
            .await
    }

    /// Marks the sheet as signing `account` in again through a browser
    /// page, so the run that follows keeps the account's name and says it
    /// signed in again rather than adding it.
    pub async fn sign_in_again_in_browser(&self, account: i64) -> Result<(), FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, ()> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return;
                    };
                    let found = owned
                        .core
                        .read(move |c| mailrs_store::accounts::account(c, account))
                        .await
                        .ok()
                        .flatten();
                    if let Some(found) = found {
                        setup.typed.replace(Address::parse(&found.email));
                        setup.again.replace(Some(found));
                    }
                })
            })
            .await
    }

    /// Opens the sheet on the page for an account that signs in again.
    pub async fn again(&self, account: i64) -> Result<Option<LookedUp>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, Option<LookedUp>> {
                Box::pin(async move {
                    let setup = owned.setups.borrow().get(&key).cloned()?;
                    again(&owned, &setup, account).await
                })
            })
            .await
    }

    /// Signs in to the servers the sheet shows.
    pub async fn sign_in(&self, form: SignInForm) -> Result<SignedIn, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, SignedIn> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return SignedIn::Nothing;
                    };
                    sign_in(&owned, &setup, form).await
                })
            })
            .await
    }

    /// Whether Sign In can go: there is a secret, the person said yes to
    /// servers Penguin Mail guessed, and nothing else is running.
    pub async fn ready(&self, form: SignInForm) -> Result<bool, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return false;
                    };
                    if !setup.on_held(&form) {
                        return false;
                    }
                    let proposal = setup.proposal.borrow().clone();
                    let jmap = setup.jmap.borrow().clone();
                    match (proposal, jmap) {
                        // A token is for a JMAP session, never an IMAP login.
                        (Some(_), _) if form.token => false,
                        (Some(proposal), _) => {
                            add_account::can_sign_in(&form.secret, &proposal, form.confirmed, false)
                        }
                        (None, Some(jmap)) => add_account::can_sign_in_jmap(
                            &form.secret,
                            &jmap,
                            form.confirmed,
                            false,
                        ),
                        (None, None) => false,
                    }
                })
            })
            .await
    }

    /// The page again, with the secret field as `token` says, for a JMAP
    /// server that takes either.
    pub async fn jmap_page(&self, token: bool) -> Result<Option<PasswordPageData>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(
                move |owned| -> LocalBoxFuture<'static, Option<PasswordPageData>> {
                    Box::pin(async move {
                        let setup = owned.setups.borrow().get(&key).cloned()?;
                        let proposal = setup.jmap.borrow().clone()?;
                        Some(setup.show_jmap(proposal, token))
                    })
                },
            )
            .await
    }

    /// Use IMAP Instead: the password page for the IMAP servers discovery
    /// found beside the JMAP session. None when it found none.
    pub async fn use_imap_instead(&self) -> Result<Option<PasswordPageData>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(
                move |owned| -> LocalBoxFuture<'static, Option<PasswordPageData>> {
                    Box::pin(async move {
                        let setup = owned.setups.borrow().get(&key).cloned()?;
                        let imap = setup.jmap.borrow().as_ref()?.imap.clone()?;
                        Some(setup.show_password(*imap))
                    })
                },
            )
            .await
    }

    /// Holds the servers of password page `page` again, as Back shows it,
    /// so what is typed there goes to them. False for a page this sheet
    /// never showed.
    pub async fn hold_page(&self, page: u64) -> Result<bool, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    match owned.setups.borrow().get(&key).cloned() {
                        Some(setup) => setup.hold(page),
                        None => false,
                    }
                })
            })
            .await
    }

    /// Server Settings with POP3 picked, for the POP3 server the password
    /// page offers. None when it offers none.
    pub async fn pop3_settings(&self) -> Result<Option<ServerForm>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(
                move |owned| -> LocalBoxFuture<'static, Option<ServerForm>> {
                    Box::pin(async move {
                        let setup = owned.setups.borrow().get(&key).cloned()?;
                        setup.pop3_form()
                    })
                },
            )
            .await
    }

    /// Whether the JMAP session on show takes a sign-in on its own page:
    /// the line under Sign In With Browser when it does. None when it does
    /// not, or the page moved on while the server answered.
    pub async fn jmap_browser_offer(&self) -> Result<Option<String>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, Option<String>> {
                Box::pin(async move {
                    let setup = owned.setups.borrow().get(&key).cloned()?;
                    let proposal = setup.jmap.borrow().clone()?;
                    let ready = owned
                        .core
                        .jmap_browser_ready(add_account::jmap_browser(&proposal))
                        .await;
                    let showing = setup
                        .jmap
                        .borrow()
                        .as_ref()
                        .is_some_and(|held| held.session_url == proposal.session_url);
                    (ready && showing).then(|| add_account::browser_line(&proposal))
                })
            })
            .await
    }

    /// Whether Sign In With Browser can go: the person said yes to a
    /// session outside their domain, and nothing else is running.
    pub async fn jmap_browser_ready(&self, confirmed: bool) -> Result<bool, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return false;
                    };
                    let jmap = setup.jmap.borrow().clone();
                    jmap.is_some_and(|jmap| {
                        add_account::can_sign_in_jmap_browser(&jmap, confirmed, false)
                    })
                })
            })
            .await
    }

    /// The person's answer to a certificate question.
    pub fn answer_certificate(&self, ask: u64, accept: bool) {
        let key = self.key;
        if let Some(mail) = self.mail.upgrade() {
            mail.post_setup(key, move |setup| {
                if let Some(answer) = setup.certificates.borrow_mut().remove(&ask) {
                    let _ = answer.send(accept);
                }
            });
        }
    }
}

impl Drop for SetupHandle {
    fn drop(&mut self) {
        let key = self.key;
        if let Some(mail) = self.mail.upgrade() {
            mail.post(move |owned| {
                if let Some(setup) = owned.setups.borrow_mut().remove(&key) {
                    setup.close();
                }
            });
        }
    }
}

impl PenguinMail {
    pub(crate) fn post_setup(&self, key: u64, job: impl FnOnce(&Rc<OpenSetup>) + Send + 'static) {
        self.post(move |owned| {
            let setup = owned.setups.borrow().get(&key).cloned();
            if let Some(setup) = setup {
                job(&setup);
            }
        });
    }
}

async fn look(owned: &Rc<Owned>, setup: &Rc<OpenSetup>, typed: &str) -> LookedUp {
    let declined = setup.declined.borrow().clone();
    let address = match add_account::on_continue(typed, declined.as_ref()) {
        Continue::Look(address) => address,
        Continue::Suggest(better) => {
            setup.declined.replace(Some(better.clone()));
            return LookedUp::Suggest {
                line: add_account::did_you_mean(&better),
                better: better.full(),
            };
        }
        Continue::Say(line) => return LookedUp::Say { line },
    };
    let ticket = setup.asking.ask();
    setup.leave_again_unless(Some(&address.full()));
    setup.jmap.replace(None);
    setup.typed.replace(Some(address.clone()));
    let (heard, _hearing) = async_channel::unbounded();
    let found = owned.core.discover(address.full(), heard).await;
    #[cfg(feature = "fake")]
    if let Some(held) = setup.hold.as_ref().and_then(|hold| hold.looked_up()) {
        held.await;
    }
    // The sheet closed or the address changed while this ran.
    if !setup.asking.wants(ticket) {
        return LookedUp::Say {
            line: String::new(),
        };
    }
    setup.asking.forget();
    let next = match found {
        Ok((found, jmap)) => add_account::after_discovery(found, jmap, &address, setup.microsoft),
        Err(err) => Next::Say(err.to_string()),
    };
    match next {
        Next::Password(proposal) => LookedUp::Password {
            page: setup.show_password(proposal),
        },
        Next::Jmap(proposal) => LookedUp::Password {
            page: setup.show_jmap(proposal, false),
        },
        Next::Say(line) => LookedUp::Say { line },
        Next::Closed(_) => match post::advice(&address.domain, setup.microsoft) {
            Some(advice) => LookedUp::Closed {
                title: advice.title,
                body: advice.body,
                stamp: advice.stamp.into(),
                link: advice.link.map(Into::into),
            },
            None => LookedUp::Say {
                line: String::new(),
            },
        },
        Next::Google => LookedUp::Browser {
            tile: TileKind::Google,
        },
        Next::Microsoft => LookedUp::Browser {
            tile: TileKind::Microsoft,
        },
        Next::Manual { proposal, line } => LookedUp::Manual {
            page: setup.show_password(proposal),
            line,
        },
    }
}

async fn again(owned: &Rc<Owned>, setup: &Rc<OpenSetup>, id: i64) -> Option<LookedUp> {
    let account = owned
        .core
        .read(move |c| mailrs_store::accounts::account(c, id))
        .await
        .ok()??;
    setup.typed.replace(Address::parse(&account.email));
    setup.again.replace(Some(account.clone()));
    let account_id = account.id;
    // Each kind of account signs in again on its own page.
    match account.provider {
        mailrs_domain::Provider::Ews => {
            let saved = owned
                .core
                .read(move |c| mailrs_store::ews::load(c, account_id))
                .await
                .ok()
                .flatten();
            let (server, user) = saved.map(|s| (s.url, s.user_name)).unwrap_or_default();
            return Some(LookedUp::Exchange {
                email: account.email,
                server,
                user,
            });
        }
        mailrs_domain::Provider::CalDav => {
            let kept = owned
                .core
                .read(move |c| mailrs_store::services::load(c, account_id))
                .await
                .ok()
                .unwrap_or_default();
            let found = kept
                .into_iter()
                .find(|s| s.kind == mailrs_store::services::ServiceKind::CalDav);
            let (server, user) = found.map(|s| (s.url, s.user_name)).unwrap_or_default();
            return Some(LookedUp::Calendar { server, user });
        }
        mailrs_domain::Provider::Gmail => {
            return Some(LookedUp::AppPassword {
                email: account.email,
            });
        }
        _ => {}
    }
    let saved = owned
        .core
        .read(move |c| {
            if let Some(saved) = pages::saved_jmap(c, account_id)? {
                return Ok(Err(saved));
            }
            if let Some(servers) = mailrs_store::servers::load(c, account_id)? {
                return Ok(Ok(Some(Kept::Imap(servers))));
            }
            let Some(servers) = mailrs_store::servers::load_pop3(c, account_id)? else {
                return Ok(Ok(None));
            };
            let remove = mailrs_store::accounts::pop3_remove(c, account_id)?;
            Ok(Ok(Some(Kept::Pop3(servers, remove))))
        })
        .await
        .ok()?;
    Some(match saved {
        Err((saved, kept)) => {
            setup.again_jmap.set(kept);
            LookedUp::Password {
                page: setup.show_jmap(add_account::saved_jmap(&account, &saved), false),
            }
        }
        Ok(Some(kept)) => {
            let outgoing = owned
                .core
                .outgoing_password(account_id)
                .await
                .unwrap_or_default();
            let proposal = add_account::with_smtp_password(
                add_account::saved_proposal(&account, &kept),
                &outgoing,
            );
            LookedUp::Password {
                page: setup.show_password(proposal),
            }
        }
        Ok(None) => {
            let address = Address::parse(&account.email)?;
            let guess = add_account::guess(&address);
            LookedUp::Manual {
                page: setup.show_password(guess),
                line: String::new(),
            }
        }
    })
}

async fn sign_in(owned: &Rc<Owned>, setup: &Rc<OpenSetup>, form: SignInForm) -> SignedIn {
    let Some(address) = setup.typed.borrow().clone() else {
        return SignedIn::Nothing;
    };
    if !setup.on_held(&form) {
        return SignedIn::Nothing;
    }
    let ticket = setup.asking.ask();
    let again = setup.again.borrow().is_some();
    let proposal = setup.proposal.borrow().clone();
    let jmap = setup.jmap.borrow().clone();
    let still = || setup.asking.wants(ticket);
    let ended = match (proposal, jmap) {
        // A page that took a token shows a JMAP session; servers held in its
        // place would get the token as a password.
        (Some(_), _) if form.token => return SignedIn::Nothing,
        (Some(proposal), _) => {
            if !add_account::can_sign_in(&form.secret, &proposal, form.confirmed, false) {
                return SignedIn::Nothing;
            }
            run::servers(
                &*owned.core,
                &Asks(Rc::clone(setup), form.page),
                &address,
                proposal,
                (&form.secret, &form.smtp_secret),
                still,
            )
            .await
        }
        (None, Some(jmap)) => {
            if !add_account::can_sign_in_jmap(&form.secret, &jmap, form.confirmed, false) {
                return SignedIn::Nothing;
            }
            run::jmap(
                &*owned.core,
                &address,
                &jmap,
                (&form.secret, &form.dav_secret),
                form.token,
                still,
            )
            .await
        }
        (None, None) => return SignedIn::Nothing,
    };
    match ended {
        // The account is kept whether or not the sheet is still open, so
        // the window hears of it either way.
        Ended::Signed(account) => {
            added(owned, &account, Some(&form.name), again);
            SignedIn::Added {
                account: account.id,
                again,
            }
        }
        Ended::Failed(failure) => SignedIn::Failed {
            card: failure.into(),
        },
        Ended::Confirm { failure, next } => SignedIn::Confirm {
            card: failure.into(),
            page: setup.show_password(*next),
        },
        Ended::Left => SignedIn::Nothing,
    }
}

/// What follows an account that signed in: a new account keeps the name
/// typed for it as its send-as name, and one signing in again says so.
fn kept(owned: &Rc<Owned>, account: &Account, name: Option<&str>, again: bool) {
    let settings = OwnerSettings(&**owned);
    if again {
        add_account::added::signed_in(&settings, account);
        // An alias added meanwhile should not wait for the daily check.
        owned.refresh_send_as(vec![account.clone()]);
        return;
    }
    let name = name.map(str::trim).filter(|name| !name.is_empty());
    add_account::added::keep_name(&settings, account, name.map(str::to_string));
}

/// Searches for the new account's calendar, contacts and rules servers once
/// it runs, so adding it waits on no DNS.
fn look_for_servers(owned: &Rc<Owned>, account: &Account) {
    let (owned, account) = (Rc::clone(owned), account.clone());
    let spawner = owned.tasks.spawner();
    spawner.spawn(Box::pin(async move {
        let settings = OwnerSettings(Rc::clone(&owned));
        if add_account::added::look_for_servers(&owned.core, &settings, &account).await {
            owned.accounts_changed();
            owned.listener.changed(EngineEvent::AccountsChanged);
        }
    }));
}

/// The account was added or signed in again, or the sign-in says why not.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AddedElsewhere {
    Added {
        account: i64,
        again: bool,
    },
    Problem {
        line: String,
    },
    /// The form was not ready, or the sheet moved on.
    Nothing,
}

/// What Enter Server Settings came to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EnteredServers {
    Form {
        form: ServerForm,
    },
    /// Stay on the address page and say this.
    Say {
        line: String,
    },
}

/// What Protocol row picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ProtocolKind {
    Imap,
    Pop3,
    Jmap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SecurityKind {
    Tls,
    StartTls,
}

impl From<Security> for SecurityKind {
    fn from(security: Security) -> SecurityKind {
        match security {
            Security::Tls => SecurityKind::Tls,
            Security::StartTls => SecurityKind::StartTls,
        }
    }
}

impl From<SecurityKind> for Security {
    fn from(kind: SecurityKind) -> Security {
        match kind {
            SecurityKind::Tls => Security::Tls,
            SecurityKind::StartTls => Security::StartTls,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RemovalKind {
    Leave,
    AfterDownloading,
    AfterDays,
}

/// One server's rows in Server Settings.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerFields {
    /// The server's name, or a JMAP session URL.
    pub host: String,
    pub port: u16,
    pub security: SecurityKind,
    pub user: String,
}

impl ServerFields {
    fn typed(&self) -> Typed {
        Typed {
            host: self.host.clone(),
            port: self.port,
            security: self.security.into(),
            user: self.user.clone(),
        }
    }

    fn of(server: &mailrs_discover::Server, user: Option<&str>) -> ServerFields {
        ServerFields {
            host: server.host.clone(),
            port: server.port,
            security: server.security.into(),
            user: user.unwrap_or_default().to_string(),
        }
    }
}

/// Server Settings as Swift shows and sends it back.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerForm {
    pub protocol: ProtocolKind,
    pub incoming: ServerFields,
    pub outgoing: ServerFields,
    /// A password the outgoing server asks for apart from the incoming one.
    pub smtp_secret: String,
    pub removal: RemovalKind,
    pub days: u32,
}

/// What the person changed in Server Settings that moves other rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ServerChange {
    Protocol { now: ProtocolKind },
    Security { outgoing: bool, now: SecurityKind },
}

fn removal_row(removal: Removal) -> RemovalKind {
    match removal {
        Removal::Leave => RemovalKind::Leave,
        Removal::AfterDownloading => RemovalKind::AfterDownloading,
        Removal::AfterDays => RemovalKind::AfterDays,
    }
}

fn removal_from(kind: RemovalKind) -> Removal {
    match kind {
        RemovalKind::Leave => Removal::Leave,
        RemovalKind::AfterDownloading => Removal::AfterDownloading,
        RemovalKind::AfterDays => Removal::AfterDays,
    }
}

fn protocol_of(kind: ProtocolKind) -> Protocol {
    match kind {
        ProtocolKind::Pop3 => Protocol::Pop3,
        ProtocolKind::Imap | ProtocolKind::Jmap => Protocol::Imap,
    }
}

impl OpenSetup {
    /// Server Settings for what the sheet holds: the JMAP session, the
    /// servers on the password page, or a guess for the address typed.
    fn server_form(&self, smtp_secret: &str) -> Option<ServerForm> {
        let address = self.typed.borrow().clone()?;
        let proposal = self.proposal.borrow().clone();
        if let Some(jmap) = self.jmap.borrow().as_ref() {
            let blank = mailrs_discover::Server {
                host: jmap.session_url.clone(),
                port: 443,
                security: Security::Tls,
                user_name: mailrs_discover::UserName::Address,
            };
            let guess = add_account::guess(&address);
            return Some(ServerForm {
                protocol: ProtocolKind::Jmap,
                incoming: ServerFields::of(&blank, jmap.user.as_deref()),
                outgoing: ServerFields::of(&guess.smtp, None),
                smtp_secret: String::new(),
                removal: RemovalKind::Leave,
                days: add_account::DEFAULT_DAYS,
            });
        }
        let proposal = proposal.unwrap_or_else(|| add_account::guess(&address));
        Some(Self::proposal_form(&proposal, smtp_secret))
    }

    /// Server Settings for `proposal`, with the outgoing password typed
    /// when the server takes one of its own.
    fn proposal_form(proposal: &Proposal, smtp_secret: &str) -> ServerForm {
        let smtp_user = proposal
            .smtp_user
            .as_deref()
            .filter(|user| Some(*user) != proposal.incoming_user.as_deref());
        let (removal, days) = add_account::removal_of(proposal.pop3_remove.unwrap_or_default());
        ServerForm {
            protocol: match proposal.protocol {
                Protocol::Imap => ProtocolKind::Imap,
                Protocol::Pop3 => ProtocolKind::Pop3,
            },
            incoming: ServerFields::of(&proposal.incoming, proposal.incoming_user.as_deref()),
            outgoing: ServerFields::of(&proposal.smtp, smtp_user),
            smtp_secret: match proposal.own_smtp_password {
                true => smtp_secret.to_string(),
                false => String::new(),
            },
            removal: removal_row(removal),
            days,
        }
    }

    /// Server Settings with POP3 picked, for the POP3 server discovery
    /// found beside the IMAP one on the password page.
    fn pop3_form(&self) -> Option<ServerForm> {
        let proposal = self
            .proposal
            .borrow()
            .as_ref()
            .and_then(add_account::as_pop3)?;
        Some(Self::proposal_form(&proposal, ""))
    }

    /// `form` after `change`, as the GTK rows move: ports follow the
    /// protocol and the security unless the person typed one, and the
    /// incoming server follows the protocol to the one discovery found.
    fn server_changed(&self, mut form: ServerForm, change: ServerChange) -> ServerForm {
        match change {
            ServerChange::Security { outgoing, now } => {
                let (fields, role) = match outgoing {
                    true => (&mut form.outgoing, Role::Outgoing),
                    false => (&mut form.incoming, Role::Incoming),
                };
                let protocol = match outgoing {
                    true => Protocol::Imap,
                    false => protocol_of(form.protocol),
                };
                fields.port =
                    add_account::port_after_switch(role, protocol, fields.port, now.into());
                fields.security = now;
            }
            ServerChange::Protocol {
                now: ProtocolKind::Jmap,
            } => {
                // An IMAP host means nothing to JMAP: the session found,
                // or else the address's domain, whose well-known URL
                // comes first.
                form.incoming.host =
                    match (self.jmap.borrow().as_ref(), self.typed.borrow().as_ref()) {
                        (Some(jmap), _) => jmap.session_url.clone(),
                        (None, Some(address)) => address.domain.clone(),
                        (None, None) => String::new(),
                    };
                form.protocol = ProtocolKind::Jmap;
            }
            ServerChange::Protocol { now } => {
                let was_jmap = form.protocol == ProtocolKind::Jmap;
                let protocol = protocol_of(now);
                // A session URL means nothing to IMAP or POP3: the
                // servers found beside it take its place, or the row
                // starts empty.
                if was_jmap || form.incoming.host.contains("://") {
                    let imap = self
                        .proposal
                        .borrow()
                        .as_ref()
                        .map(|proposal| proposal.incoming.clone())
                        .or_else(|| {
                            self.jmap
                                .borrow()
                                .as_ref()
                                .and_then(|jmap| jmap.imap.as_ref().map(|i| i.incoming.clone()))
                        });
                    form.incoming = match imap {
                        Some(imap) => ServerFields::of(&imap, Some(&form.incoming.user)),
                        None => ServerFields {
                            host: String::new(),
                            ..form.incoming.clone()
                        },
                    };
                } else {
                    form.incoming.port = add_account::port_after_protocol(
                        form.incoming.port,
                        form.incoming.security.into(),
                        protocol,
                    );
                }
                let found = self.proposal.borrow().as_ref().and_then(|proposal| {
                    add_account::server_after_protocol(proposal, &form.incoming.host, protocol)
                });
                if let Some(server) = found {
                    form.incoming = ServerFields::of(&server, Some(&form.incoming.user));
                }
                form.protocol = now;
            }
        }
        form
    }
}

#[uniffi::export]
impl SetupHandle {
    /// Closes the sheet: no answer is wanted, and every certificate
    /// question left open is a Cancel. Dropping the handle does the same.
    pub fn close(&self) {
        let key = self.key;
        if let Some(mail) = self.mail.upgrade() {
            mail.post(move |owned| {
                if let Some(setup) = owned.setups.borrow_mut().remove(&key) {
                    setup.close();
                }
            });
        }
    }

    /// The titles of the three ways a POP3 account treats mail on the
    /// server, the third naming `days`.
    pub async fn removal_titles(&self, days: u32) -> Result<Vec<String>, FfiError> {
        self.mail()?
            .run(move |_| -> LocalBoxFuture<'static, Vec<String>> {
                Box::pin(async move {
                    add_account::REMOVALS
                        .iter()
                        .map(|removal| add_account::removal_title(*removal, days))
                        .collect()
                })
            })
            .await
    }

    /// Enter Server Settings on the address page: the servers guessed for
    /// the address typed, or the line saying it is not one.
    pub async fn enter_server_settings(&self, typed: String) -> Result<EnteredServers, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, EnteredServers> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return EnteredServers::Say {
                            line: String::new(),
                        };
                    };
                    let Some(address) = Address::parse(&typed) else {
                        return EnteredServers::Say {
                            line: add_account::not_an_address(),
                        };
                    };
                    setup.leave_again_unless(Some(&address.full()));
                    // Servers found for another address mean nothing here.
                    let held = setup.typed.borrow().clone();
                    if held.as_ref() != Some(&address) {
                        setup.proposal.replace(None);
                        setup.jmap.replace(None);
                    }
                    setup.typed.replace(Some(address));
                    match setup.server_form("") {
                        Some(form) => EnteredServers::Form { form },
                        None => EnteredServers::Say {
                            line: String::new(),
                        },
                    }
                })
            })
            .await
    }

    /// Server Settings, from the servers the sheet holds or a guess for
    /// the address typed. None before an address was typed.
    pub async fn server_settings(&self) -> Result<Option<ServerForm>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(
                move |owned| -> LocalBoxFuture<'static, Option<ServerForm>> {
                    Box::pin(async move {
                        let setup = owned.setups.borrow().get(&key).cloned()?;
                        setup.server_form("")
                    })
                },
            )
            .await
    }

    /// `form` with the rows `change` moves.
    pub async fn server_changed(
        &self,
        form: ServerForm,
        change: ServerChange,
    ) -> Result<ServerForm, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, ServerForm> {
                Box::pin(async move {
                    match owned.setups.borrow().get(&key).cloned() {
                        Some(setup) => setup.server_changed(form, change),
                        None => form,
                    }
                })
            })
            .await
    }

    /// Uses the servers typed in Server Settings: the password page for
    /// them, or the line saying what to fix.
    pub async fn use_servers(&self, form: ServerForm) -> Result<LookedUp, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, LookedUp> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return LookedUp::Say {
                            line: String::new(),
                        };
                    };
                    use_servers(&owned, &setup, form).await
                })
            })
            .await
    }

    /// Where an Exchange server for `email` usually is.
    pub async fn exchange_server_for(&self, email: String) -> Result<Option<String>, FfiError> {
        self.mail()?
            .run(move |_| -> LocalBoxFuture<'static, Option<String>> {
                Box::pin(async move { add_account::ews_server_for(&email) })
            })
            .await
    }

    /// Whether the Exchange page has what a sign-in needs.
    pub async fn exchange_ready(
        &self,
        email: String,
        server: String,
        password: String,
    ) -> Result<bool, FfiError> {
        self.mail()?
            .run(move |_| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move { add_account::ews_ready(&email, &server, &password) })
            })
            .await
    }

    /// Whether the calendar page has what a sign-in needs.
    pub async fn calendar_ready(
        &self,
        server: String,
        user: String,
        password: String,
    ) -> Result<bool, FfiError> {
        self.mail()?
            .run(move |_| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move { add_account::calendar_ready(&server, &user, &password) })
            })
            .await
    }

    /// Signs in to an Exchange server.
    pub async fn add_exchange(
        &self,
        email: String,
        server: String,
        user: String,
        password: String,
    ) -> Result<AddedElsewhere, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, AddedElsewhere> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return AddedElsewhere::Nothing;
                    };
                    if !add_account::ews_ready(&email, &server, &password) {
                        return AddedElsewhere::Nothing;
                    }
                    let ticket = setup.asking.ask();
                    let ended = add_account::run::exchange(
                        &*owned.core,
                        // Exchange has no password page, so it records no servers.
                        &Asks(Rc::clone(&setup), 0),
                        (email.trim(), &server, user.trim(), &password),
                        || setup.asking.wants(ticket),
                    )
                    .await;
                    match ended {
                        ExchangeEnded::Signed(account) => {
                            let again = setup.again.borrow().is_some();
                            added(&owned, &account, None, again)
                        }
                        ExchangeEnded::Problem(line) => AddedElsewhere::Problem { line },
                        ExchangeEnded::Left => AddedElsewhere::Nothing,
                    }
                })
            })
            .await
    }

    /// Adds a calendar with no mail behind it, or signs `again` in to its
    /// calendar.
    pub async fn add_calendar(
        &self,
        server: String,
        user: String,
        password: String,
    ) -> Result<AddedElsewhere, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, AddedElsewhere> {
                Box::pin(async move {
                    let Some(setup) = owned.setups.borrow().get(&key).cloned() else {
                        return AddedElsewhere::Nothing;
                    };
                    if !add_account::calendar_ready(&server, &user, &password) {
                        return AddedElsewhere::Nothing;
                    }
                    let ticket = setup.asking.ask();
                    let again = setup.again.borrow().clone();
                    let ended = add_account::run::calendar(
                        &*owned.core,
                        // A calendar has no password page, so it records no servers.
                        &Asks(Rc::clone(&setup), 0),
                        again.as_ref(),
                        (server.trim(), user.trim(), &password),
                        || setup.asking.wants(ticket),
                    )
                    .await;
                    match ended {
                        CalendarEnded::Again(account) => added(&owned, &account, None, true),
                        CalendarEnded::Added(account) => added(&owned, &account, None, false),
                        CalendarEnded::Problem(line) => AddedElsewhere::Problem { line },
                        CalendarEnded::Left => AddedElsewhere::Nothing,
                    }
                })
            })
            .await
    }
}

/// An account was kept: the window and every open list hear of it.
pub(crate) fn added(
    owned: &Rc<Owned>,
    account: &Account,
    name: Option<&str>,
    again: bool,
) -> AddedElsewhere {
    owned.accounts_changed();
    owned.listener.changed(EngineEvent::AccountsChanged);
    kept(owned, account, name, again);
    // An Exchange account has no CalDAV or CardDAV server to look for.
    if !again && account.provider != mailrs_domain::Provider::Ews {
        look_for_servers(owned, account);
    }
    AddedElsewhere::Added {
        account: account.id,
        again,
    }
}

async fn use_servers(owned: &Rc<Owned>, setup: &Rc<OpenSetup>, form: ServerForm) -> LookedUp {
    let Some(address) = setup.typed.borrow().clone() else {
        return LookedUp::Say {
            line: String::new(),
        };
    };
    if form.protocol == ProtocolKind::Jmap {
        let before = setup.jmap.borrow().clone();
        let typed = add_account::typed_jmap(
            &form.incoming.host,
            &form.incoming.user,
            &address,
            before.as_ref(),
        );
        let proposal = match typed {
            Ok(proposal) => proposal,
            Err(line) => return LookedUp::Say { line },
        };
        // A bare host's session can live on another host: follow its
        // well-known URL first, without credentials.
        let proposal = if form.incoming.host.contains("://") {
            proposal
        } else {
            let ticket = setup.asking.ask();
            let target = owned.core.locate_jmap(proposal.session_url.clone()).await;
            if !setup.asking.wants(ticket) {
                return LookedUp::Say {
                    line: String::new(),
                };
            }
            setup.asking.forget();
            add_account::located_jmap(proposal, target, &address)
        };
        return LookedUp::Password {
            page: setup.show_jmap(proposal, false),
        };
    }
    let before = setup
        .proposal
        .borrow()
        .clone()
        .or_else(|| {
            setup
                .jmap
                .borrow()
                .as_ref()
                .and_then(|jmap| jmap.imap.as_ref().map(|imap| (**imap).clone()))
        })
        .unwrap_or_else(|| add_account::guess(&address));
    let remove = add_account::removal_setting(removal_from(form.removal), form.days);
    let typed = add_account::typed_servers(
        &form.incoming.typed(),
        &form.outgoing.typed(),
        &before,
        &address,
    )
    .map(|proposal| add_account::with_protocol(proposal, protocol_of(form.protocol), remove));
    match typed {
        Ok(proposal) => LookedUp::Password {
            page: setup.show_password(add_account::with_smtp_password(proposal, &form.smtp_secret)),
        },
        Err(line) => LookedUp::Say { line },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use futures::executor::LocalPool;
    use futures::task::LocalSpawnExt;
    use mailrs_tls::Reason;

    use super::*;

    fn unreachable(password_sent: bool) -> Failure {
        Failure {
            line: "Could not reach imap.example.org: timed out".into(),
            title: "No answer on port 993".into(),
            body: "The server did not answer.".into(),
            said: None,
            links: Vec::new(),
            copy: None,
            kind: FailureKind::Unreachable {
                host: "imap.example.org".into(),
                port: 993,
                password_sent,
            },
        }
    }

    #[test]
    fn a_server_out_of_reach_names_itself_over_the_page() {
        let card = FailureCard::from(unreachable(false));
        assert_eq!(
            card.page_title.as_deref(),
            Some("Could not reach imap.example.org")
        );
        assert_eq!(
            card.page_lede.as_deref(),
            Some("Your password was not sent.")
        );
        let after = FailureCard::from(unreachable(true));
        assert_eq!(
            after.page_title.as_deref(),
            Some("Could not reach imap.example.org")
        );
        assert_eq!(
            after.page_lede, None,
            "the password went to the first server"
        );
        let refused = Failure {
            kind: FailureKind::Refused,
            ..unreachable(false)
        };
        let card = FailureCard::from(refused);
        assert_eq!((card.page_title, card.page_lede), (None, None));
    }

    /// Remembers the certificate questions it was asked.
    #[derive(Default)]
    struct Heard(Mutex<Vec<u64>>);

    impl SetupSink for Heard {
        fn certificate(&self, ask: u64, _: CertificateReview) {
            self.0.lock().unwrap().push(ask);
        }

        fn open_url(&self, _: String) {}
    }

    fn issue() -> Arc<CertIssue> {
        Arc::new(CertIssue {
            host: "imap.fastmail.com".into(),
            port: 993,
            der: vec![1, 2, 3],
            reason: Reason::UnknownIssuer,
            pinned: None,
        })
    }

    #[test]
    fn a_certificate_question_left_open_when_the_sheet_closes_is_a_cancel() {
        let heard = Arc::new(Heard::default());
        let setup = OpenSetup::new(false, heard.clone(), None);
        let mut pool = LocalPool::new();
        let answer = Rc::new(Cell::new(None));
        let asked = Rc::clone(&answer);
        let asking = Asks(Rc::clone(&setup), 0);
        pool.spawner()
            .spawn_local(async move {
                asked.set(Some(asking.accept(issue()).await));
            })
            .unwrap();
        pool.run_until_stalled();
        assert_eq!(*heard.0.lock().unwrap(), vec![1], "the question went out");
        assert_eq!(answer.get(), None, "and waits for the person");
        setup.close();
        pool.run_until_stalled();
        assert_eq!(answer.get(), Some(false), "closing the sheet cancels it");
    }

    #[test]
    fn an_answer_to_the_question_is_the_persons_choice() {
        let heard = Arc::new(Heard::default());
        let setup = OpenSetup::new(false, heard, None);
        let mut pool = LocalPool::new();
        let answer = Rc::new(Cell::new(None));
        let asked = Rc::clone(&answer);
        let asking = Asks(Rc::clone(&setup), 0);
        pool.spawner()
            .spawn_local(async move {
                asked.set(Some(asking.accept(issue()).await));
            })
            .unwrap();
        pool.run_until_stalled();
        let waiting = setup.certificates.borrow_mut().remove(&1).unwrap();
        waiting.send(true).unwrap();
        pool.run_until_stalled();
        assert_eq!(answer.get(), Some(true));
    }
}
