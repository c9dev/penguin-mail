//! The words each Add Account page shows, composed once for both windows.
//! The pieces are the functions of `add_account` and `post`; what this
//! module adds is which of them a page holds and how they are put
//! together, so a window draws a page and decides none of its words.

use mailrs_domain::Account;
use mailrs_domain::translate::{fill, gettext};
use mailrs_sync::sign_in::ClientSource;

use super::post::{self, Browser, BrowserWords, Stamp, Tile};
use super::{
    Address, JmapProposal, Link, Proposal, again_browser_line, again_line, asks_dav_password,
    found_line, imap_instead_line, incoming_title, jmap_agree, jmap_found_line, jmap_hint,
    jmap_secret_title, jmap_title, password_hint, password_title, pop3_line, server_row_line,
    servers_summary, session_line, token_only,
};

/// A card of advice under a password field: a heading, what to do, and
/// the page that helps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advice {
    pub title: String,
    pub body: String,
    pub link: Option<Link>,
}

/// One provider tile.
#[derive(Debug, Clone, PartialEq)]
pub struct TileWords {
    pub tile: Tile,
    pub title: String,
    pub subtitle: String,
    /// What a screen reader says for the tile.
    pub described: String,
    pub in_browser: bool,
    pub stamp: Stamp,
}

/// What a by-hand row opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByHand {
    Servers,
    Exchange,
    Calendar,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByHandRow {
    pub kind: ByHand,
    pub title: String,
    pub subtitle: String,
}

/// The page that picks a provider, and the first-run window's body.
#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub title: String,
    pub lede: String,
    pub tiles: Vec<TileWords>,
    /// The line under the tiles that explains the globe.
    pub legend: String,
    pub by_hand: Vec<ByHandRow>,
}

fn pick_with(title: String, lede: String, microsoft: bool) -> Pick {
    Pick {
        title,
        lede,
        tiles: post::tiles(microsoft)
            .into_iter()
            .map(|tile| TileWords {
                tile,
                title: tile.title(),
                subtitle: tile.subtitle(),
                described: tile.described(),
                in_browser: tile.in_browser(),
                stamp: tile.stamp(),
            })
            .collect(),
        legend: gettext("Signs in through your browser"),
        by_hand: vec![
            ByHandRow {
                kind: ByHand::Servers,
                title: gettext("Enter server settings by hand"),
                subtitle: String::new(),
            },
            ByHandRow {
                kind: ByHand::Exchange,
                title: gettext("Exchange Server"),
                subtitle: gettext("Company Exchange with a server address"),
            },
            ByHandRow {
                kind: ByHand::Calendar,
                title: gettext("Add a calendar without mail"),
                subtitle: String::new(),
            },
        ],
    }
}

/// The dialog's first page. `microsoft` is whether the build can sign in
/// to Microsoft, whose tile shows only then.
pub fn pick(microsoft: bool) -> Pick {
    pick_with(
        gettext("Add an account"),
        gettext("Choose where your mail lives."),
        microsoft,
    )
}

/// The first-run window: the same tiles and rows under its own words.
pub fn welcome(microsoft: bool) -> Pick {
    pick_with(
        gettext("Add your first account"),
        gettext("Choose where your mail lives. You can add more later from the main menu."),
        microsoft,
    )
}

/// The title of the page that waits for discovery.
pub fn lookup_title(address: &Address) -> String {
    fill(
        &gettext("Looking up {domain}"),
        &[("domain", &address.domain)],
    )
}

/// The password page for IMAP or POP3 servers.
#[derive(Debug, Clone, PartialEq)]
pub struct PasswordPage {
    pub title: String,
    pub lede: String,
    /// What the password field is called.
    pub field_title: String,
    pub hint: Option<Advice>,
    /// The yes the person gives to servers Penguin Mail guessed: its
    /// title and what it says. `None` when the servers need no yes.
    pub agree: Option<(String, String)>,
    pub incoming_title: String,
    pub incoming_line: String,
    pub outgoing_line: String,
    pub summary: String,
    /// The offer of POP3 beside the IMAP picked. Not offered when signing
    /// in again, which keeps the account's protocol.
    pub pop3_line: Option<String>,
    /// Whether the page asks what to call the account.
    pub asks_name: bool,
    pub stamp: Stamp,
    /// The provider as a person knows it, for the stamp's caption.
    pub provider: String,
}

/// The page for `proposal`, for the address `typed` or, signing in
/// again, for `again`.
pub fn password(
    proposal: &Proposal,
    typed: Option<&Address>,
    again: Option<&Account>,
) -> PasswordPage {
    let provider = post::short_name(&proposal.provider_name);
    let (title, lede) = match again {
        Some(account) => (account.email.clone(), again_line(account)),
        None => {
            let domain = typed.map(|a| a.domain.clone()).unwrap_or_default();
            let title = if provider == domain {
                fill(&gettext("Sign in to {domain}"), &[("domain", &domain)])
            } else {
                fill(
                    &gettext("{domain} uses {provider}"),
                    &[("domain", &domain), ("provider", &provider)],
                )
            };
            (title, found_line(proposal))
        }
    };
    let hint = password_hint(proposal).map(|_| {
        let info = proposal.info.as_ref();
        let name = info.map(|i| post::short_name(&i.name)).unwrap_or_default();
        let named = [("provider", name.as_str())];
        Advice {
            title: fill(&gettext("{provider} needs an app password"), &named),
            body: fill(
                &gettext(
                    "Not your {provider} website password. Make one with mail access in {provider}'s settings and paste it here.",
                ),
                &named,
            ),
            link: info
                .and_then(|i| i.app_password_url.clone())
                .map(|url| Link {
                    label: fill(&gettext("Open {provider}'s Settings"), &named),
                    url,
                }),
        }
    });
    let stamp = match proposal.info {
        Some(_) => post::stamp_for(&proposal.provider_name),
        None => post::ANY_SERVER,
    };
    PasswordPage {
        title,
        lede,
        field_title: password_title(proposal),
        hint,
        agree: proposal.confirm.then(|| {
            (
                gettext("Use these servers"),
                gettext(
                    "Penguin Mail guessed these servers. Your password goes to them only after you check the box.",
                ),
            )
        }),
        incoming_title: incoming_title(proposal),
        incoming_line: server_row_line(&proposal.incoming),
        outgoing_line: server_row_line(&proposal.smtp),
        summary: servers_summary(proposal),
        pop3_line: pop3_line(proposal).filter(|_| again.is_none()),
        asks_name: again.is_none(),
        stamp,
        provider,
    }
}

/// The password page for a JMAP server, which takes a password or a token.
#[derive(Debug, Clone, PartialEq)]
pub struct JmapPage {
    pub title: String,
    pub lede: String,
    /// The session's host, in place of the two servers.
    pub session: String,
    /// The offer of IMAP, one step away, when discovery found it too.
    pub imap_instead: Option<(String, String)>,
    /// Whether the person may choose between a password and a token.
    pub offers_token_switch: bool,
    pub field_title: String,
    pub hint: Option<Advice>,
    pub agree: Option<(String, String)>,
    /// Whether the page asks for the calendar and contacts password too.
    pub asks_dav_password: bool,
    pub asks_name: bool,
    pub stamp: Stamp,
    pub provider: String,
}

/// The page for `proposal` with the field as `token` says. `again` is the
/// account signing in again and `again_browser` whether it signed in
/// through the browser.
pub fn jmap(
    proposal: &JmapProposal,
    typed: Option<&Address>,
    token: bool,
    again: Option<&Account>,
    again_browser: bool,
) -> JmapPage {
    let (title, lede) = match (again, typed) {
        (Some(account), _) => (
            account.email.clone(),
            match again_browser {
                true => again_browser_line(account),
                false => again_line(account),
            },
        ),
        (None, Some(typed)) => (
            jmap_title(proposal, typed),
            jmap_found_line(proposal, typed),
        ),
        (None, None) => (String::new(), String::new()),
    };
    let stamp = match proposal.provider.is_some() {
        true => post::stamp_for(&proposal.provider_name),
        false => post::ANY_SERVER,
    };
    JmapPage {
        title,
        lede,
        session: session_line(proposal),
        imap_instead: proposal
            .imap
            .as_ref()
            .filter(|_| again.is_none())
            .map(|_| (gettext("Use IMAP Instead"), imap_instead_line(proposal))),
        offers_token_switch: !token_only(proposal),
        field_title: jmap_secret_title(token),
        hint: jmap_hint(proposal, token).map(|(title, body, link)| Advice { title, body, link }),
        agree: match (proposal.confirm, typed) {
            (true, Some(typed)) => Some(jmap_agree(proposal, typed, token)),
            _ => None,
        },
        asks_dav_password: asks_dav_password(proposal, token),
        asks_name: again.is_none(),
        stamp,
        provider: post::short_name(&proposal.provider_name),
    }
}

/// The page that waits for a browser sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserPage {
    pub title: String,
    pub lede: String,
    pub steps: Vec<String>,
    pub note: String,
}

/// The waiting page for `browser`. `source` is the own client Google is
/// about to see, when the environment names one.
pub fn browser(browser: Browser, source: Option<ClientSource>) -> BrowserPage {
    let provider = browser.name();
    let lede = match (browser, source) {
        (Browser::Google, Some(ClientSource::Environment)) => gettext(
            "Signing in with your own Google client. Google's sign-in page is open in your browser. When you finish there, this window moves on.",
        ),
        _ => fill(
            &gettext(
                "{provider}'s sign-in page is open in your browser. When you finish there, this window moves on.",
            ),
            &[("provider", provider)],
        ),
    };
    BrowserPage {
        title: fill(
            &gettext("Sign in with {provider} in your browser"),
            &[("provider", provider)],
        ),
        lede,
        steps: browser.steps(),
        note: gettext("Penguin Mail stops waiting after five minutes."),
    }
}

#[cfg(test)]
mod tests {
    use mailrs_domain::{Account, AccountState, Provider};

    use super::*;
    use crate::add_account::{Next, after_discovery};

    fn address(typed: &str) -> Address {
        Address::parse(typed).expect("an address")
    }

    /// The proposal the provider table gives for `typed`.
    fn proposal_for(typed: &str) -> Proposal {
        let address = address(typed);
        let found = mailrs_discover::table_only(&address.domain);
        match after_discovery(found, None, &address, true) {
            Next::Password(proposal) => proposal,
            _ => panic!("the table gives {typed} servers"),
        }
    }

    fn account(email: &str) -> Account {
        Account {
            mail_off: false,
            id: 1,
            email: email.into(),
            state: AccountState::NeedsReauth,
            provider: Provider::Imap,
            provider_name: None,
        }
    }

    #[test]
    fn a_found_provider_titles_the_password_page_with_its_domain() {
        let dana = address("dana@fastmail.com");
        let page = password(&proposal_for("dana@fastmail.com"), Some(&dana), None);
        assert_eq!(page.title, "fastmail.com uses Fastmail");
        assert_eq!(page.field_title, "App Password");
        assert!(page.asks_name);
    }

    #[test]
    fn a_server_the_list_does_not_know_titles_the_page_with_its_domain() {
        let dana = address("dana@reyes-home.example");
        let page = password(&crate::add_account::guess(&dana), Some(&dana), None);
        assert_eq!(page.title, "Sign in to reyes-home.example");
        assert_eq!(page.stamp, post::ANY_SERVER);
    }

    #[test]
    fn a_domain_on_another_provider_says_which() {
        // A custom domain whose mail Fastmail runs.
        let dana = address("dana@reyes-home.example");
        let page = password(&proposal_for("dana@fastmail.com"), Some(&dana), None);
        assert_eq!(page.title, "reyes-home.example uses Fastmail");
    }

    #[test]
    fn signing_in_again_titles_the_page_with_the_account() {
        let me = account("dana@fastmail.com");
        let page = password(&proposal_for("dana@fastmail.com"), None, Some(&me));
        assert_eq!(page.title, "dana@fastmail.com");
        assert_eq!(
            page.lede,
            "Penguin Mail needs the password for dana@fastmail.com again."
        );
        assert!(!page.asks_name);
        assert_eq!(page.pop3_line, None, "an account keeps its protocol");
    }

    #[test]
    fn a_provider_that_wants_an_app_password_says_so_with_its_link() {
        let dana = address("dana@fastmail.com");
        let page = password(&proposal_for("dana@fastmail.com"), Some(&dana), None);
        let hint = page.hint.expect("Fastmail needs an app password");
        assert_eq!(hint.title, "Fastmail needs an app password");
        assert!(
            hint.link
                .is_some_and(|link| link.url.starts_with("https://"))
        );
    }

    #[test]
    fn guessed_servers_ask_for_a_yes() {
        let dana = address("dana@fastmail.com");
        let mut proposal = proposal_for("dana@fastmail.com");
        assert_eq!(password(&proposal, Some(&dana), None).agree, None);
        proposal.confirm = true;
        let (title, _) = password(&proposal, Some(&dana), None)
            .agree
            .expect("guessed servers wait for a yes");
        assert_eq!(title, "Use these servers");
    }

    #[test]
    fn the_welcome_and_the_pick_page_share_tiles_and_rows() {
        let (first, add) = (welcome(true), pick(true));
        assert_eq!(first.title, "Add your first account");
        assert!(
            first
                .lede
                .starts_with("Choose where your mail lives. You can add more")
        );
        assert_eq!(add.title, "Add an account");
        assert_eq!(first.tiles, add.tiles);
        assert_eq!(first.by_hand, add.by_hand);
        let kinds: Vec<_> = add.by_hand.iter().map(|row| row.kind).collect();
        assert_eq!(kinds, [ByHand::Servers, ByHand::Exchange, ByHand::Calendar]);
    }

    #[test]
    fn a_build_without_microsoft_has_no_microsoft_tile() {
        assert!(pick(true).tiles.iter().any(|t| t.tile == Tile::Microsoft));
        assert!(!pick(false).tiles.iter().any(|t| t.tile == Tile::Microsoft));
        assert!(
            !welcome(false)
                .tiles
                .iter()
                .any(|t| t.tile == Tile::Microsoft)
        );
    }

    #[test]
    fn an_environment_client_changes_the_browser_lede() {
        let built_in = browser(Browser::Google, Some(ClientSource::BuiltIn));
        let own = browser(Browser::Google, Some(ClientSource::Environment));
        assert_eq!(built_in.title, "Sign in with Google in your browser");
        assert!(
            own.lede
                .starts_with("Signing in with your own Google client.")
        );
        assert_ne!(built_in.lede, own.lede);
        assert_eq!(built_in.steps.len(), 3);
        assert_eq!(browser(Browser::Microsoft, None).steps.len(), 2);
    }

    #[test]
    fn the_lookup_page_names_the_domain() {
        assert_eq!(
            lookup_title(&address("dana@fastmail.com")),
            "Looking up fastmail.com"
        );
    }
}
