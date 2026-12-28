//! The sign-in runs behind Add Account, with no window in them. A run
//! tries the servers, asks about a certificate the system refused, and
//! says how it ended. The window that started it draws that ending, and
//! keeps its own half: whether it still wants the words.
//!
//! An account that signed in is kept even when `still` says the window
//! moved on. Only the words are dropped.

use std::sync::Arc;

use anyhow::Result;
use mailrs_domain::Account;
use mailrs_tls::CertIssue;

use super::{
    Address, Attempt, Failure, JmapAttempt, JmapProposal, Outcome, Proposal, Protocol,
    after_failure, attempt, calendar_problem, ews_problem, failure, jmap_attempt, jmap_failure,
    refused_certificate, refused_dav_certificate, refused_ews_certificate, signed_in_again,
};
use crate::gmail_password::{self, GmailFailure};

/// What a sign-in asks of the core: one call for each kind of account.
/// `Core` is one adapter; the tests' script is another.
// Both windows run these on their own thread, so no future needs `Send`.
#[allow(async_fn_in_trait)]
pub trait Signer {
    async fn imap(&self, attempt: Attempt) -> Result<Account>;
    async fn pop3(&self, attempt: Attempt) -> Result<Account>;
    async fn jmap(&self, attempt: JmapAttempt) -> Result<Account>;
    async fn exchange(
        &self,
        address: String,
        url: String,
        user: String,
        password: String,
    ) -> Result<Account>;
    async fn calendar(
        &self,
        again: Option<&Account>,
        url: String,
        user: String,
        password: String,
    ) -> Result<Account>;
    async fn gmail_password(&self, address: String, pasted: String) -> Result<Account>;
    async fn keep_certificates(&self, account: &Account, pins: Vec<mailrs_tls::Pin>);
}

/// What a run asks the person.
#[allow(async_fn_in_trait)]
pub trait Asker {
    /// Whether the person accepts a certificate the system refused.
    async fn accept(&self, issue: Arc<CertIssue>) -> bool;
    /// The run goes on to `next`, which needs no new yes.
    fn trying(&self, next: &Proposal);
}

impl Signer for crate::core::Core {
    async fn imap(&self, attempt: Attempt) -> Result<Account> {
        self.sign_in_imap(attempt).await
    }
    async fn pop3(&self, attempt: Attempt) -> Result<Account> {
        self.sign_in_pop3(attempt).await
    }
    async fn jmap(&self, attempt: JmapAttempt) -> Result<Account> {
        self.sign_in_jmap(attempt).await
    }
    async fn exchange(
        &self,
        address: String,
        url: String,
        user: String,
        password: String,
    ) -> Result<Account> {
        self.sign_in_exchange(address, url, user, password).await
    }
    async fn calendar(
        &self,
        again: Option<&Account>,
        url: String,
        user: String,
        password: String,
    ) -> Result<Account> {
        match again {
            Some(account) => {
                self.sign_in_calendar_again(account.id, url, user, password)
                    .await
            }
            None => self.sign_in_calendar(url, user, password).await,
        }
    }
    async fn gmail_password(&self, address: String, pasted: String) -> Result<Account> {
        self.sign_in_with_app_password(address, pasted).await
    }
    async fn keep_certificates(&self, account: &Account, pins: Vec<mailrs_tls::Pin>) {
        if let Err(err) = self.keep_certificates(account.id, pins).await {
            tracing::warn!(error = %err, "could not keep the accepted certificates");
        }
    }
}

/// How a sign-in to IMAP, POP3 or JMAP servers ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// The account exists. The caller keeps it whether or not it still
    /// shows the words.
    Signed(Account),
    Failed(Failure),
    /// The servers failed and the next ones need the person's yes first.
    /// `failure` says why the first ones failed.
    Confirm {
        failure: Failure,
        // Boxed: a proposal is several times the size of the other endings.
        next: Box<Proposal>,
    },
    /// The window moved on, and the failure goes unsaid.
    Left,
}

async fn kept<S: Signer>(signer: &S, account: &Account, accepted: Vec<mailrs_tls::Pin>) {
    if !accepted.is_empty() {
        signer.keep_certificates(account, accepted).await;
    }
}

/// Signs in to `proposal`, then to discovery's other candidates while the
/// failure says nothing about the password. A certificate the system
/// refused is put to `asker`, and the sign-in runs again with it.
pub async fn servers<S: Signer, A: Asker>(
    signer: &S,
    asker: &A,
    address: &Address,
    mut proposal: Proposal,
    (password, smtp_password): (&str, &str),
    still: impl Fn() -> bool,
) -> Ended {
    // The certificates the person accepted during this run. They are kept
    // with the account once it exists.
    let mut accepted: Vec<mailrs_tls::Pin> = Vec::new();
    loop {
        let tried = attempt(address, &proposal, password, smtp_password);
        let signed = match tried.protocol {
            Protocol::Imap => signer.imap(tried).await,
            Protocol::Pop3 => signer.pop3(tried).await,
        };
        let err = match signed {
            Ok(account) => {
                kept(signer, &account, accepted).await;
                return Ended::Signed(account);
            }
            Err(err) => err,
        };
        if !still() {
            return Ended::Left;
        }
        if let Some(issue) = refused_certificate(&err)
            && asker.accept(Arc::clone(&issue)).await
        {
            mailrs_tls::add_pin(issue.pin());
            accepted.push(issue.pin());
            continue;
        }
        match after_failure(&err, &proposal, address) {
            Outcome::TryNext(next) if !next.confirm => {
                asker.trying(&next);
                proposal = *next;
            }
            Outcome::TryNext(next) => {
                return Ended::Confirm {
                    failure: failure(&err, &proposal),
                    next,
                };
            }
            Outcome::Failed(failed) => return Ended::Failed(failed),
        }
    }
}

/// Signs in to a JMAP server.
pub async fn jmap<S: Signer>(
    signer: &S,
    address: &Address,
    proposal: &JmapProposal,
    (secret, dav_password): (&str, &str),
    token: bool,
    still: impl Fn() -> bool,
) -> Ended {
    let tried = jmap_attempt(address, proposal, secret, dav_password, token);
    match signer.jmap(tried).await {
        Ok(account) => Ended::Signed(account),
        Err(_) if !still() => Ended::Left,
        Err(err) => Ended::Failed(jmap_failure(&err, proposal, token)),
    }
}

/// How an Exchange sign-in ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExchangeEnded {
    Signed(Account),
    Problem(String),
    Left,
}

/// Signs in to an Exchange server, asking about a certificate the system
/// refused.
pub async fn exchange<S: Signer, A: Asker>(
    signer: &S,
    asker: &A,
    (email, server, user, password): (&str, &str, &str, &str),
    still: impl Fn() -> bool,
) -> ExchangeEnded {
    let mut accepted: Vec<mailrs_tls::Pin> = Vec::new();
    loop {
        let signed = signer
            .exchange(email.into(), server.into(), user.into(), password.into())
            .await;
        let err = match signed {
            Ok(account) => {
                kept(signer, &account, accepted).await;
                return ExchangeEnded::Signed(account);
            }
            Err(err) => err,
        };
        if !still() {
            return ExchangeEnded::Left;
        }
        if let Some(issue) = refused_ews_certificate(&err)
            && asker.accept(Arc::clone(&issue)).await
        {
            mailrs_tls::add_pin(issue.pin());
            accepted.push(issue.pin());
            continue;
        }
        return ExchangeEnded::Problem(ews_problem(&err));
    }
}

/// How adding a calendar ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarEnded {
    /// The account that was asked to sign in again did.
    Again(Account),
    Added(Account),
    Problem(String),
    Left,
}

/// Adds a calendar account, or signs `again` in to its calendar, asking
/// about a certificate the system refused.
pub async fn calendar<S: Signer, A: Asker>(
    signer: &S,
    asker: &A,
    again: Option<&Account>,
    (url, user, password): (&str, &str, &str),
    still: impl Fn() -> bool,
) -> CalendarEnded {
    let mut accepted: Vec<mailrs_tls::Pin> = Vec::new();
    loop {
        let signed = signer
            .calendar(again, url.into(), user.into(), password.into())
            .await;
        let err = match signed {
            Ok(account) => {
                kept(signer, &account, accepted).await;
                return match signed_in_again(again, &account) {
                    true => CalendarEnded::Again(account),
                    false => CalendarEnded::Added(account),
                };
            }
            Err(err) => err,
        };
        if !still() {
            return CalendarEnded::Left;
        }
        if let Some(issue) = refused_dav_certificate(&err)
            && asker.accept(Arc::clone(&issue)).await
        {
            mailrs_tls::add_pin(issue.pin());
            accepted.push(issue.pin());
            continue;
        }
        return CalendarEnded::Problem(calendar_problem(&err, again));
    }
}

/// How a Gmail sign-in with an app password ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GmailEnded {
    Signed(Account),
    Failed(GmailFailure),
    Left,
}

/// Checks the app password with Gmail, then keeps the account.
pub async fn gmail_app_password<S: Signer>(
    signer: &S,
    address: &str,
    pasted: &str,
    still: impl Fn() -> bool,
) -> GmailEnded {
    match signer.gmail_password(address.into(), pasted.into()).await {
        Ok(account) => GmailEnded::Signed(account),
        Err(_) if !still() => GmailEnded::Left,
        Err(err) => GmailEnded::Failed(gmail_password::failure(&err)),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    use mailrs_domain::{AccountState, Provider};
    use mailrs_imap::{CheckError, ImapError};
    use mailrs_sync::sign_in::CalDavSignInError;
    use mailrs_sync::{BackendError, SyncError};
    use mailrs_tls::Reason;

    use super::*;
    use crate::add_account::guess;

    /// A signer that answers each call from a script and remembers the
    /// calls it got.
    #[derive(Default)]
    struct Script {
        answers: RefCell<VecDeque<Result<Account>>>,
        hosts: RefCell<Vec<String>>,
        kept: RefCell<Vec<(i64, usize)>>,
    }

    impl Script {
        fn then(self, answer: Result<Account>) -> Self {
            self.answers.borrow_mut().push_back(answer);
            self
        }
        fn next(&self) -> Result<Account> {
            self.answers
                .borrow_mut()
                .pop_front()
                .expect("a scripted answer")
        }
    }

    impl Signer for Script {
        async fn imap(&self, attempt: Attempt) -> Result<Account> {
            self.hosts.borrow_mut().push(attempt.incoming.host.clone());
            self.next()
        }
        async fn pop3(&self, attempt: Attempt) -> Result<Account> {
            self.hosts.borrow_mut().push(attempt.incoming.host.clone());
            self.next()
        }
        async fn jmap(&self, _: JmapAttempt) -> Result<Account> {
            self.next()
        }
        async fn exchange(&self, _: String, _: String, _: String, _: String) -> Result<Account> {
            self.next()
        }
        async fn calendar(
            &self,
            _: Option<&Account>,
            _: String,
            _: String,
            _: String,
        ) -> Result<Account> {
            self.next()
        }
        async fn gmail_password(&self, _: String, _: String) -> Result<Account> {
            self.next()
        }
        async fn keep_certificates(&self, account: &Account, pins: Vec<mailrs_tls::Pin>) {
            self.kept.borrow_mut().push((account.id, pins.len()));
        }
    }

    /// An asker that answers every certificate question the same way and
    /// remembers what it was asked.
    struct Asks {
        yes: bool,
        asked: Cell<usize>,
        tried: RefCell<Vec<String>>,
    }

    fn asks(yes: bool) -> Asks {
        Asks {
            yes,
            asked: Cell::new(0),
            tried: RefCell::default(),
        }
    }

    impl Asker for Asks {
        async fn accept(&self, _: Arc<CertIssue>) -> bool {
            self.asked.set(self.asked.get() + 1);
            self.yes
        }
        fn trying(&self, next: &Proposal) {
            self.tried.borrow_mut().push(next.incoming.host.clone());
        }
    }

    fn dana() -> Account {
        Account {
            mail_off: false,
            id: 7,
            email: "dana@fastmail.com".into(),
            state: AccountState::Ok,
            provider: Provider::Imap,
            provider_name: None,
        }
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

    fn certificate_error() -> anyhow::Error {
        CheckError::Imap(ImapError::Certificate(issue())).into()
    }

    fn refused() -> anyhow::Error {
        CheckError::Imap(ImapError::Auth { text: "no".into() }).into()
    }

    fn unreachable() -> anyhow::Error {
        CheckError::Imap(ImapError::Network("down".into())).into()
    }

    fn address() -> Address {
        Address::parse("dana@fastmail.com").unwrap()
    }

    /// Fastmail's servers, with a second candidate behind them.
    fn two_candidates() -> Proposal {
        let address = address();
        let mut candidates = mailrs_discover::table_only(&address.domain).candidates;
        let first = candidates.remove(0);
        let mut second = first.clone();
        second.imap.as_mut().expect("IMAP").host = "imap2.fastmail.com".into();
        crate::add_account::proposal_from(first, vec![second], &address)
    }

    fn run<T>(future: impl std::future::Future<Output = T>) -> T {
        futures::executor::block_on(future)
    }

    #[test]
    fn a_connection_failure_moves_to_the_next_candidate() {
        let proposal = two_candidates();
        let script = Script::default().then(Err(unreachable())).then(Ok(dana()));
        let ask = asks(false);
        let ended = run(servers(
            &script,
            &ask,
            &address(),
            proposal,
            ("pw", ""),
            || true,
        ));
        assert_eq!(ended, Ended::Signed(dana()));
        assert_eq!(script.hosts.borrow().len(), 2, "both candidates were tried");
        assert_eq!(
            ask.tried.borrow().len(),
            1,
            "the person is told of the second"
        );
    }

    #[test]
    fn a_refused_password_stops_at_the_first_candidate() {
        let script = Script::default().then(Err(refused()));
        let ended = run(servers(
            &script,
            &asks(false),
            &address(),
            two_candidates(),
            ("pw", ""),
            || true,
        ));
        assert!(matches!(ended, Ended::Failed(_)), "{ended:?}");
        assert_eq!(script.hosts.borrow().len(), 1);
    }

    #[test]
    fn guessed_servers_wait_for_a_yes_after_the_found_ones_fail() {
        let mut proposal = two_candidates();
        proposal.remaining[0].confirm = true;
        let script = Script::default().then(Err(unreachable()));
        let ended = run(servers(
            &script,
            &asks(false),
            &address(),
            proposal,
            ("pw", ""),
            || true,
        ));
        let Ended::Confirm { next, .. } = ended else {
            panic!("a guess waits for a yes: {ended:?}");
        };
        assert!(next.confirm);
        assert_eq!(script.hosts.borrow().len(), 1, "the guess got no password");
    }

    #[test]
    fn an_accepted_certificate_signs_in_again_and_is_kept_with_the_account() {
        let script = Script::default()
            .then(Err(certificate_error()))
            .then(Ok(dana()));
        let ask = asks(true);
        let ended = run(servers(
            &script,
            &ask,
            &address(),
            guess(&address()),
            ("pw", ""),
            || true,
        ));
        assert_eq!(ended, Ended::Signed(dana()));
        assert_eq!(ask.asked.get(), 1);
        assert_eq!(*script.kept.borrow(), vec![(7, 1)]);
    }

    #[test]
    fn a_declined_certificate_fails_as_tls_does() {
        let script = Script::default().then(Err(certificate_error()));
        let ask = asks(false);
        let ended = run(servers(
            &script,
            &ask,
            &address(),
            guess(&address()),
            ("pw", ""),
            || true,
        ));
        assert!(
            matches!(ended, Ended::Failed(_) | Ended::Confirm { .. }),
            "{ended:?}"
        );
        assert_eq!(ask.asked.get(), 1);
        assert!(script.kept.borrow().is_empty());
    }

    #[test]
    fn an_answer_after_the_dialog_moved_on_keeps_the_account_and_drops_the_words() {
        // The account signed in: kept, even though nobody is looking.
        let signed = Script::default().then(Ok(dana()));
        let ended = run(servers(
            &signed,
            &asks(false),
            &address(),
            guess(&address()),
            ("pw", ""),
            || false,
        ));
        assert_eq!(ended, Ended::Signed(dana()));
        // A failure nobody is waiting for says nothing and asks nothing.
        let failed = Script::default().then(Err(certificate_error()));
        let ask = asks(true);
        let ended = run(servers(
            &failed,
            &ask,
            &address(),
            guess(&address()),
            ("pw", ""),
            || false,
        ));
        assert_eq!(ended, Ended::Left);
        assert_eq!(ask.asked.get(), 0, "no question goes to a closed window");
    }

    #[test]
    fn an_exchange_certificate_is_asked_then_kept() {
        let refused: anyhow::Error = mailrs_sync::sign_in::EwsError::Certificate(issue()).into();
        let script = Script::default().then(Err(refused)).then(Ok(dana()));
        let ask = asks(true);
        let ended = run(exchange(
            &script,
            &ask,
            (
                "dana@corp.example",
                "https://mail.corp.example/EWS",
                "dana",
                "pw",
            ),
            || true,
        ));
        assert_eq!(ended, ExchangeEnded::Signed(dana()));
        assert_eq!(ask.asked.get(), 1);
        assert_eq!(*script.kept.borrow(), vec![(7, 1)]);
    }

    #[test]
    fn a_calendar_certificate_is_asked_then_kept() {
        let refused = || -> anyhow::Error {
            CalDavSignInError::Server(SyncError::Backend(BackendError::Certificate(issue()))).into()
        };
        let login = ("https://cloud.example.org", "dana", "pw");
        let script = Script::default().then(Err(refused())).then(Ok(dana()));
        let ask = asks(true);
        let ended = run(calendar(&script, &ask, None, login, || true));
        assert_eq!(ended, CalendarEnded::Added(dana()));
        assert_eq!(ask.asked.get(), 1);
        assert_eq!(*script.kept.borrow(), vec![(7, 1)]);

        let script = Script::default().then(Err(refused()));
        let ended = run(calendar(&script, &asks(false), None, login, || true));
        let said = "The certificate of imap.fastmail.com is not trusted.";
        assert_eq!(ended, CalendarEnded::Problem(said.into()));
        assert!(script.kept.borrow().is_empty());
    }

    #[test]
    fn a_calendar_signing_in_again_ends_as_signed_in_again() {
        let me = dana();
        let again = Script::default().then(Ok(dana()));
        let ended = run(calendar(
            &again,
            &asks(false),
            Some(&me),
            ("https://c.example", "d", "pw"),
            || true,
        ));
        assert_eq!(ended, CalendarEnded::Again(dana()));
        let added = Script::default().then(Ok(dana()));
        let ended = run(calendar(
            &added,
            &asks(false),
            None,
            ("https://c.example", "d", "pw"),
            || true,
        ));
        assert_eq!(ended, CalendarEnded::Added(dana()));
    }

    #[test]
    fn a_gmail_app_password_failure_carries_its_actions() {
        let script = Script::default().then(Err(anyhow::anyhow!("something odd")));
        let ended = run(gmail_app_password(&script, "me@gmail.com", "nope", || true));
        assert!(
            matches!(ended, GmailEnded::Failed(GmailFailure::Other(_))),
            "{ended:?}"
        );
        let gone = Script::default().then(Err(anyhow::anyhow!("something odd")));
        assert_eq!(
            run(gmail_app_password(&gone, "me@gmail.com", "nope", || false)),
            GmailEnded::Left
        );
    }
}
