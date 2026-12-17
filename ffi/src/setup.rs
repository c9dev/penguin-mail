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
use mailrs_client::add_account::{
    self, Address, Asking, Continue, Failure, FailureKind, JmapProposal, Kept, Link, Next, Proposal,
};
use mailrs_client::certificate;
use mailrs_domain::Account;
use mailrs_tls::CertIssue;

use crate::PenguinMail;
use crate::error::FfiError;
use crate::events::EngineEvent;
use crate::owner::Owned;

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
    pub asks_dav_password: bool,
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
    /// The address looks like a slip; offer `better`.
    Suggest { better: String },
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
        FailureCard {
            line: failure.line,
            title: failure.title,
            body: failure.body,
            said: failure.said,
            links: failure.links.into_iter().map(Into::into).collect(),
            copy: failure.copy,
            unreachable_host,
            password_sent,
        }
    }
}

/// What the person typed on the password page.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SignInForm {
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
    /// The sign-in needs the person to decide on `review`. Answer with
    /// `ask`. A sheet that closes first counts as Cancel.
    fn certificate(&self, ask: u64, review: CertificateReview);
}

static NEXT_SETUP: AtomicU64 = AtomicU64::new(0);

/// An Add Account sheet Swift has open. Dropping it closes the sheet.
#[derive(uniffi::Object)]
pub struct SetupHandle {
    mail: Weak<PenguinMail>,
    key: u64,
}

/// The state of one open sheet, on the owner's thread.
pub(crate) struct OpenSetup {
    sink: Arc<dyn SetupSink>,
    asking: Asking,
    microsoft: bool,
    again: RefCell<Option<Account>>,
    typed: RefCell<Option<Address>>,
    declined: RefCell<Option<Address>>,
    proposal: RefCell<Option<Proposal>>,
    jmap: RefCell<Option<JmapProposal>>,
    asked: Cell<u64>,
    certificates: RefCell<HashMap<u64, oneshot::Sender<bool>>>,
}

impl OpenSetup {
    fn new(owned: &Owned, sink: Arc<dyn SetupSink>) -> Rc<OpenSetup> {
        Rc::new(OpenSetup {
            sink,
            asking: Asking::default(),
            microsoft: add_account::browser::shows_microsoft(&owned.core),
            again: RefCell::default(),
            typed: RefCell::default(),
            declined: RefCell::default(),
            proposal: RefCell::default(),
            jmap: RefCell::default(),
            asked: Cell::new(0),
            certificates: RefCell::default(),
        })
    }

    /// The sheet closed: no answer is wanted, and every certificate
    /// question left open is a Cancel.
    fn close(&self) {
        self.asking.close();
        self.certificates.borrow_mut().clear();
    }
}

/// The certificate question of a sign-in run.
struct Asks(Rc<OpenSetup>);

impl Asker for Asks {
    async fn accept(&self, issue: Arc<CertIssue>) -> bool {
        let ask = self.0.asked.get() + 1;
        self.0.asked.set(ask);
        let (answer, answered) = oneshot::channel();
        self.0.certificates.borrow_mut().insert(ask, answer);
        let review = certificate::review(&issue, civil);
        self.0.sink.certificate(
            ask,
            CertificateReview {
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
            },
        );
        // A sheet that closes drops the sender: that is a Cancel.
        answered.await.unwrap_or(false)
    }

    fn trying(&self, next: &Proposal) {
        self.0.proposal.replace(Some(next.clone()));
    }
}

/// `epoch` seconds as a date, `2026-12-17`.
fn civil(epoch: i64) -> String {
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
        asks_dav_password: false,
        stamp: page.stamp.into(),
        provider: page.provider,
    }
}

fn jmap_page(page: pages::JmapPage) -> PasswordPageData {
    PasswordPageData {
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
        asks_dav_password: page.asks_dav_password,
        stamp: page.stamp.into(),
        provider: page.provider,
    }
}

impl OpenSetup {
    /// The password page for `proposal`, held for the sign-in.
    fn show_password(&self, proposal: Proposal) -> PasswordPageData {
        let typed = self.typed.borrow().clone();
        let again = self.again.borrow().clone();
        let page = password_page(pages::password(&proposal, typed.as_ref(), again.as_ref()));
        self.jmap.replace(None);
        self.proposal.replace(Some(proposal));
        page
    }

    fn show_jmap(&self, proposal: JmapProposal, token: bool) -> PasswordPageData {
        let typed = self.typed.borrow().clone();
        let again = self.again.borrow().clone();
        let page = jmap_page(pages::jmap(
            &proposal,
            typed.as_ref(),
            token || proposal.token,
            again.as_ref(),
            false,
        ));
        self.proposal.replace(None);
        self.jmap.replace(Some(proposal));
        page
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
        let key = NEXT_SETUP.fetch_add(1, Ordering::Relaxed);
        self.post(move |owned| {
            let setup = OpenSetup::new(owned, sink);
            owned.setups.borrow_mut().insert(key, setup);
        });
        Arc::new(SetupHandle {
            mail: Arc::downgrade(&self),
            key,
        })
    }
}

impl SetupHandle {
    fn mail(&self) -> Result<Arc<PenguinMail>, FfiError> {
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
                    let proposal = setup.proposal.borrow().clone();
                    let jmap = setup.jmap.borrow().clone();
                    match (proposal, jmap) {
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
    fn post_setup(&self, key: u64, job: impl FnOnce(&Rc<OpenSetup>) + Send + 'static) {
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
                better: better.full(),
            };
        }
        Continue::Say(line) => return LookedUp::Say { line },
    };
    let ticket = setup.asking.ask();
    setup.jmap.replace(None);
    setup.typed.replace(Some(address.clone()));
    let (heard, _hearing) = async_channel::unbounded();
    let found = owned.core.discover(address.full(), heard).await;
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
    let saved = owned
        .core
        .read(move |c| {
            if let Some(saved) = mailrs_store::jmap::load(c, account_id)? {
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
        Err(saved) => LookedUp::Password {
            page: setup.show_jmap(add_account::saved_jmap(&account, &saved), false),
        },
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
    let ticket = setup.asking.ask();
    let again = setup.again.borrow().is_some();
    let proposal = setup.proposal.borrow().clone();
    let jmap = setup.jmap.borrow().clone();
    let still = || setup.asking.wants(ticket);
    let ended = match (proposal, jmap) {
        (Some(proposal), _) => {
            if !add_account::can_sign_in(&form.secret, &proposal, form.confirmed, false) {
                return SignedIn::Nothing;
            }
            run::servers(
                &*owned.core,
                &Asks(Rc::clone(setup)),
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
            owned.accounts_changed();
            owned.listener.changed(EngineEvent::AccountsChanged);
            keep_name(owned, &account, &form, again);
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

/// The name typed for a new account becomes its send-as name.
fn keep_name(_owned: &Rc<Owned>, _account: &Account, _form: &SignInForm, _again: bool) {
    // Settings writes enter ffi with Task B8's settings seam; until the
    // name is kept the account sends under its address.
}
