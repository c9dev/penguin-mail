//! What one account's Preferences rows say and allow: who it sends from,
//! its signature choices, contacts and calendar rows, and what Grant
//! Access does.

use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{Account, GmailSignIn, MailRoute, Provider, SignInClient};
use mailrs_store::services::{FoundService, Miss, ServiceKind};
use mailrs_sync::{Missing, Offers, Withheld};

use crate::offered::{self, reason};
use crate::settings::{Settings, SignatureMode};

/// Whether the account's addresses can be edited here. A Gmail account
/// that reads its mail over IMAP can: Gmail sends only from the ones the
/// person added in its own settings, which the line under the row says.
pub fn is_editable(provider: Provider, route: Option<MailRoute>) -> bool {
    matches!(provider, Provider::Imap | Provider::Pop3) || is_gmail_over_imap(provider, route)
}

/// Whether `provider`'s account on `route` is a Gmail account that reads
/// its mail over IMAP.
pub fn is_gmail_over_imap(provider: Provider, route: Option<MailRoute>) -> bool {
    provider == Provider::Gmail && route == Some(MailRoute::Imap)
}

/// The line under the addresses of a Gmail account on the IMAP route.
pub fn send_as_line() -> String {
    // Translators: Gmail is a name; use the words Gmail's own settings show in your language for
    // Send mail as.
    gettext("Gmail sends only from addresses you added in Gmail's Send mail as setting.")
}

/// A line with a link to read more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub text: String,
    pub url: &'static str,
    pub label: String,
}

/// One address an account sends from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SenderRow {
    pub email: String,
    /// "Default sender", or the name it sends under.
    pub subtitle: String,
    /// The account's own address: it has no remove and no signature button.
    pub own: bool,
    /// The name of its Signature… button.
    pub signature_name: String,
}

/// Addresses You Send From.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Senders {
    pub editable: bool,
    pub summary: String,
    pub gmail_line: Option<Link>,
    pub rows: Vec<SenderRow>,
}

pub fn senders(settings: &Settings, account: &Account, route: Option<MailRoute>) -> Senders {
    let saved = settings.senders(&account.email);
    Senders {
        editable: is_editable(account.provider, route),
        summary: saved
            .iter()
            .map(|sender| sender.email.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        gmail_line: is_gmail_over_imap(account.provider, route).then(|| Link {
            text: send_as_line(),
            url: crate::gmail_password::SEND_AS_URL,
            label: offered::settings_link_label(),
        }),
        rows: saved
            .into_iter()
            .map(|sender| {
                let own = sender.email.eq_ignore_ascii_case(&account.email);
                SenderRow {
                    subtitle: if sender.default {
                        gettext("Default sender")
                    } else {
                        sender.name.clone().unwrap_or_default()
                    },
                    signature_name: signature_title(&sender.email),
                    email: sender.email,
                    own,
                }
            })
            .collect(),
    }
}

/// "Signature for {account}".
pub fn signature_title(email: &str) -> String {
    fill(&gettext("Signature for {account}"), &[("account", email)])
}

/// A sender's signature choice, as its dialog opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureChoice {
    pub modes: Vec<(SignatureMode, String)>,
    pub selected: usize,
    pub text: String,
    pub title: String,
    pub help: String,
}

pub fn sender_signature(settings: &Settings, account: &str, email: &str) -> SignatureChoice {
    let modes = vec![
        (SignatureMode::Account, gettext("Use Account Signature")),
        (SignatureMode::Custom, gettext("Custom Signature")),
        (SignatureMode::None, gettext("No signature")),
    ];
    let mode = settings.signature_mode(account, email);
    SignatureChoice {
        selected: modes.iter().position(|(m, _)| *m == mode).unwrap_or(0),
        modes,
        text: settings.signature_text(account, email).to_string(),
        title: signature_title(email),
        help: gettext(
            "Markdown or HTML works. <email> becomes the sending address, including its suffix; <domain> becomes its domain.",
        ),
    }
}

/// What one account's contacts control shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContactsControl {
    /// A shared mailbox reads no contacts: the words say so.
    SharedMailbox(String),
    /// The person unticked the contacts scope on Google's consent screen,
    /// or it has never been asked: a Grant Access row.
    Grant,
    /// The server keeps no contacts to read, and the words say why.
    NotOffered(String),
    /// A switch, on as the person set it, with the help under it.
    Switch { on: bool, explain: String },
}

pub fn contacts(
    settings: &Settings,
    account: &Account,
    offers: Offers,
    withheld: Withheld,
    missed: Option<Miss>,
    shared: bool,
) -> ContactsControl {
    if shared {
        return ContactsControl::SharedMailbox(gettext("Shared mailboxes support mail only."));
    }
    if !offers.contacts {
        return ContactsControl::NotOffered(reason(account, Missing::Contacts, missed));
    }
    if withheld.contacts {
        return ContactsControl::Grant;
    }
    ContactsControl::Switch {
        on: settings.reads_contacts(&account.email),
        explain: gettext(
            "Penguin Mail can read an account's contacts: names, email addresses, photos, \
             organizations, and phone numbers. It uses them to suggest recipients, to show \
             faces beside mail, and to fill the card behind a sender's name. What it reads \
             stays on this computer, and turning an account off deletes its contacts.",
        ),
    }
}

/// What one account's calendar row shows on the Calendar page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarRow {
    /// A Gmail account on IMAP whose calendar is not connected: Connect.
    Connect,
    /// The person unticked the calendar scope, or it has never been
    /// asked: a Grant Access row.
    Grant,
    /// The server has no calendar to read, and the words say why.
    NotOffered(String),
    /// The account's calendar is read.
    Reads,
}

pub fn calendar(
    account: &Account,
    offers: Offers,
    withheld: Withheld,
    missed: Option<Miss>,
) -> CalendarRow {
    if offered::calendar_link(account, offers).shows_connect() {
        return CalendarRow::Connect;
    }
    if !offers.calendar {
        return CalendarRow::NotOffered(reason(account, Missing::Calendar, missed));
    }
    if withheld.calendar || withheld.calendar_list {
        return CalendarRow::Grant;
    }
    CalendarRow::Reads
}

/// The words of a Grant Access row's subtitle.
pub fn not_allowed_line() -> String {
    gettext("Not allowed when you signed in")
}

/// One line of a Gmail account's page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GmailLine {
    /// What the account's sign-in gives: every Gmail feature, or mail,
    /// calendar and contacts only.
    Features { every: bool },
    /// An account that reads its mail through this computer's sign-in has
    /// no filters, aliases or automatic reply, and says so.
    Limits { text: String },
    /// The account signs in through the person's own Google project.
    OwnProject,
    /// Something the account does on gmail.com only, with the link.
    Gap {
        text: String,
        link: &'static str,
        label: String,
    },
}

/// The lines under an account's address, from how it signs in.
pub fn gmail_lines(sign_in: &GmailSignIn) -> Vec<GmailLine> {
    let mut lines = Vec::new();
    let on_goa = sign_in.on_online_accounts();
    match sign_in.route() {
        MailRoute::GmailApi => lines.push(GmailLine::Features { every: true }),
        MailRoute::Imap => {
            lines.push(GmailLine::Features { every: false });
            if on_goa {
                lines.push(GmailLine::Limits {
                    text: gettext(
                        "Filters, aliases and the automatic reply need Gmail's own connection, which this computer's Google sign-in doesn't offer.",
                    ),
                });
            } else {
                lines.push(GmailLine::Gap {
                    text: offered::filters_gap(),
                    link: offered::FILTERS_LINK,
                    label: offered::filters_link_label(),
                });
                lines.push(GmailLine::Gap {
                    text: offered::reply_gap(),
                    link: offered::SETTINGS_LINK,
                    label: offered::settings_link_label(),
                });
            }
        }
    }
    if sign_in.client() == SignInClient::Own {
        lines.push(GmailLine::OwnProject);
    }
    lines
}

/// What Grant Access does for an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grant {
    /// A Gmail account on IMAP keeps its mail sign-in: the calendar consent
    /// grants the calendar, contacts and Drive.
    ConnectCalendar,
    /// Any other signs in again, through the browser.
    SignInAgain,
}

pub fn grant(route: Option<MailRoute>) -> Grant {
    if route == Some(MailRoute::Imap) {
        Grant::ConnectCalendar
    } else {
        Grant::SignInAgain
    }
}

/// A server's address and the user name the person typed for it, empty for
/// a login that is the account's own.
pub fn typed_server(found: &[FoundService], kind: ServiceKind) -> (String, String) {
    found
        .iter()
        .find(|f| f.kind == kind)
        .map(|f| {
            let user = if f.source == "typed" {
                f.user_name.clone()
            } else {
                String::new()
            };
            (f.url.clone(), user)
        })
        .unwrap_or_default()
}

/// A server as the Calendar and Contacts Servers form holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedServer {
    pub kind: ServiceKind,
    pub url: String,
    pub user: String,
    pub password: String,
}

/// The servers the form changed: a new address, a new user name, or a
/// password typed again. An address the person emptied comes back empty,
/// which stops using that server; one that was empty all along is left
/// alone. `was` is each kind's address and user name as they stood.
pub fn typed_changes(
    was: &[(ServiceKind, (String, String))],
    typed: Vec<TypedServer>,
) -> Vec<TypedServer> {
    typed
        .into_iter()
        .filter_map(|mut server| {
            server.url = server.url.trim().to_string();
            server.user = server.user.trim().to_string();
            let before = was
                .iter()
                .find(|(kind, _)| *kind == server.kind)
                .map(|(_, typed)| typed.clone())
                .unwrap_or_default();
            if server.url.is_empty() {
                return (!before.0.is_empty()).then_some(server);
            }
            let changed =
                server.url != before.0 || server.user != before.1 || !server.password.is_empty();
            changed.then_some(server)
        })
        .collect()
}

/// What a shared mailbox's row says under its title.
pub fn shared_line(owner: &Account) -> String {
    format!(
        "{}\n{}",
        fill(
            &gettext("Signed in through {account}"),
            &[("account", &owner.email)]
        ),
        gettext("Shared mailboxes support mail only.")
    )
}

/// Show Only Subscribed Folders is for IMAP accounts.
pub fn shows_subscribed(account: &Account) -> bool {
    account.provider == Provider::Imap
}

/// The Teams switch and the shared mailbox row are for Microsoft 365, and
/// a shared mailbox has neither.
pub fn shows_teams(account: &Account, shared: bool) -> bool {
    !shared && crate::add_account::shared::takes_shared_mailboxes(account)
}

/// The Calendar, Contacts and Rules Servers rows are for the accounts that
/// look for them by an address of their own.
pub fn shows_servers(account: &Account) -> bool {
    matches!(
        account.provider,
        Provider::Imap | Provider::Pop3 | Provider::Jmap
    )
}

#[cfg(test)]
mod tests {
    use mailrs_domain::AccountState;

    use super::*;

    fn account(provider: Provider) -> Account {
        Account {
            mail_off: false,
            id: 1,
            email: "me@example.com".into(),
            state: AccountState::Ok,
            provider,
            provider_name: None,
        }
    }

    fn gmail() -> Account {
        Account {
            email: "me@gmail.com".into(),
            ..account(Provider::Gmail)
        }
    }

    fn sign_in(client: SignInClient, route: MailRoute) -> GmailSignIn {
        match route {
            MailRoute::GmailApi => GmailSignIn::BuiltInApi.with_google_token(client),
            MailRoute::Imap => GmailSignIn::AppPassword { google: client },
        }
    }

    #[test]
    fn the_send_as_line_shows_only_on_the_imap_route() {
        assert!(is_gmail_over_imap(Provider::Gmail, Some(MailRoute::Imap)));
        assert!(!is_gmail_over_imap(
            Provider::Gmail,
            Some(MailRoute::GmailApi)
        ));
        assert!(!is_gmail_over_imap(Provider::Imap, Some(MailRoute::Imap)));
        assert!(!is_gmail_over_imap(Provider::Gmail, None));
    }

    #[test]
    fn a_gmail_account_is_editable_on_the_imap_route_alone() {
        assert!(is_editable(Provider::Gmail, Some(MailRoute::Imap)));
        assert!(!is_editable(Provider::Gmail, Some(MailRoute::GmailApi)));
        assert!(is_editable(Provider::Pop3, None));
        assert!(!is_editable(Provider::Microsoft, None));
    }

    #[test]
    fn a_gmail_account_on_imap_points_at_send_mail_as() {
        let settings = Settings::default();
        let found = senders(&settings, &gmail(), Some(MailRoute::Imap));
        assert!(found.editable);
        assert_eq!(
            found.gmail_line.unwrap().url,
            crate::gmail_password::SEND_AS_URL
        );
        assert!(
            senders(&settings, &gmail(), Some(MailRoute::GmailApi))
                .gmail_line
                .is_none()
        );
    }

    #[test]
    fn the_own_address_has_no_signature_button_row_flag() {
        let settings = Settings::default();
        let found = senders(&settings, &account(Provider::Imap), None);
        let own = found.rows.iter().find(|r| r.email == "me@example.com");
        if let Some(own) = own {
            assert!(own.own);
        }
        assert_eq!(signature_title("a@b.c"), "Signature for a@b.c");
    }

    #[test]
    fn a_signature_choice_opens_on_the_saved_mode() {
        let settings = Settings::default();
        let choice = sender_signature(&settings, "me@example.com", "me@example.com");
        assert_eq!(choice.modes.len(), 3);
        assert_eq!(
            choice.modes[choice.selected].0,
            settings.signature_mode("me@example.com", "me@example.com")
        );
        assert!(choice.help.contains("<email>"));
    }

    #[test]
    fn a_granted_account_switches_its_contacts_as_before() {
        let settings = Settings::default();
        assert!(matches!(
            contacts(
                &settings,
                &gmail(),
                Offers::EVERYTHING,
                Withheld::NONE,
                None,
                false
            ),
            ContactsControl::Switch { .. }
        ));
        assert_eq!(
            calendar(&gmail(), Offers::EVERYTHING, Withheld::NONE, None),
            CalendarRow::Reads
        );
    }

    #[test]
    fn an_account_without_contacts_or_a_calendar_says_why() {
        let settings = Settings::default();
        let bare = Offers {
            contacts: false,
            calendar: false,
            ..Offers::EVERYTHING
        };
        assert_eq!(
            contacts(&settings, &gmail(), bare, Withheld::NONE, None, false),
            ContactsControl::NotOffered(reason(&gmail(), Missing::Contacts, None))
        );
        // A Gmail account offers to connect its calendar instead; an IMAP
        // account says why it has none.
        let imap = account(Provider::Imap);
        assert_eq!(
            calendar(&imap, bare, Withheld::NONE, None),
            CalendarRow::NotOffered(reason(&imap, Missing::Calendar, None))
        );
        assert_eq!(
            calendar(&gmail(), bare, Withheld::NONE, None),
            CalendarRow::Connect
        );
    }

    #[test]
    fn a_shared_mailbox_has_no_contacts() {
        let settings = Settings::default();
        assert!(matches!(
            contacts(
                &settings,
                &gmail(),
                Offers::EVERYTHING,
                Withheld::NONE,
                None,
                true
            ),
            ContactsControl::SharedMailbox(_)
        ));
    }

    #[test]
    fn a_withheld_account_gets_a_grant_access_row() {
        let settings = Settings::default();
        let contacts_withheld = Withheld {
            contacts: true,
            ..Withheld::NONE
        };
        assert_eq!(
            contacts(
                &settings,
                &gmail(),
                Offers::EVERYTHING,
                contacts_withheld,
                None,
                false
            ),
            ContactsControl::Grant
        );
        for withheld in [
            Withheld {
                calendar: true,
                ..Withheld::NONE
            },
            Withheld {
                calendar_list: true,
                ..Withheld::NONE
            },
        ] {
            assert_eq!(
                calendar(&gmail(), Offers::EVERYTHING, withheld, None),
                CalendarRow::Grant
            );
        }
    }

    #[test]
    fn an_api_account_has_every_feature() {
        let found = gmail_lines(&sign_in(SignInClient::Own, MailRoute::GmailApi));
        assert_eq!(
            found,
            [GmailLine::Features { every: true }, GmailLine::OwnProject]
        );
    }

    #[test]
    fn only_an_account_on_its_own_project_says_so() {
        let built_in = gmail_lines(&sign_in(SignInClient::BuiltIn, MailRoute::Imap));
        assert!(!built_in.contains(&GmailLine::OwnProject));
    }

    #[test]
    fn a_built_in_api_account_has_every_feature_and_nothing_more_to_say() {
        let found = gmail_lines(&GmailSignIn::BuiltInApi);
        assert_eq!(found, [GmailLine::Features { every: true }]);
    }

    #[test]
    fn an_imap_account_points_filters_and_the_reply_to_gmail() {
        let found = gmail_lines(&sign_in(SignInClient::BuiltIn, MailRoute::Imap));
        assert_eq!(found[0], GmailLine::Features { every: false });
        assert!(found.contains(&GmailLine::Gap {
            text: "Your Gmail filters still run. Change them on gmail.com.".into(),
            link: "https://mail.google.com/mail/#settings/filters",
            label: "Open Gmail Filters".into(),
        }));
        assert!(found.contains(&GmailLine::Gap {
            text: "Set your automatic reply on gmail.com.".into(),
            link: "https://mail.google.com/mail/#settings/general",
            label: "Open Gmail Settings".into(),
        }));
        assert_eq!(found.len(), 3);
    }

    #[test]
    fn a_gmail_account_on_imap_grants_through_the_calendar_consent() {
        assert_eq!(grant(Some(MailRoute::Imap)), Grant::ConnectCalendar);
    }

    #[test]
    fn another_account_signs_in_again_to_grant() {
        assert_eq!(grant(Some(MailRoute::GmailApi)), Grant::SignInAgain);
        assert_eq!(grant(None), Grant::SignInAgain);
    }

    fn server(kind: ServiceKind, url: &str, user: &str, password: &str) -> TypedServer {
        TypedServer {
            kind,
            url: url.into(),
            user: user.into(),
            password: password.into(),
        }
    }

    #[test]
    fn a_changed_user_name_or_a_password_counts_as_a_new_server() {
        let was = [(
            ServiceKind::CalDav,
            ("https://c/".to_string(), "ann".to_string()),
        )];
        let same = server(ServiceKind::CalDav, " https://c/ ", "ann", "");
        assert!(typed_changes(&was, vec![same]).is_empty());
        let user = server(ServiceKind::CalDav, "https://c/", "bob", "");
        assert_eq!(typed_changes(&was, vec![user]).len(), 1);
        let password = server(ServiceKind::CalDav, "https://c/", "ann", "secret");
        assert_eq!(typed_changes(&was, vec![password]).len(), 1);
        let address = server(ServiceKind::CalDav, "https://d/", "ann", "");
        assert_eq!(typed_changes(&was, vec![address]).len(), 1);
    }

    #[test]
    fn an_address_never_typed_is_left_alone() {
        let blank = server(ServiceKind::CardDav, "  ", "ann", "secret");
        assert!(typed_changes(&[], vec![blank]).is_empty());
    }

    #[test]
    fn an_address_the_person_emptied_stops_using_the_server() {
        let was = [(
            ServiceKind::CardDav,
            ("https://b/".to_string(), String::new()),
        )];
        let emptied = server(ServiceKind::CardDav, " ", "", "");
        let changes = typed_changes(&was, vec![emptied]);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].url, "");
    }

    #[test]
    fn a_typed_server_shows_its_user_and_a_found_one_does_not() {
        let found = |source: &str| FoundService {
            kind: ServiceKind::CalDav,
            url: "https://c/".into(),
            user_name: "ann".into(),
            confirmed: true,
            source: source.into(),
        };
        assert_eq!(
            typed_server(&[found("typed")], ServiceKind::CalDav),
            ("https://c/".into(), "ann".into())
        );
        assert_eq!(
            typed_server(&[found("found")], ServiceKind::CalDav),
            ("https://c/".into(), String::new())
        );
        assert_eq!(
            typed_server(&[], ServiceKind::CalDav),
            (String::new(), String::new())
        );
    }

    #[test]
    fn the_account_rows_a_provider_shows() {
        assert!(shows_subscribed(&account(Provider::Imap)));
        assert!(!shows_subscribed(&account(Provider::Pop3)));
        assert!(shows_servers(&account(Provider::Jmap)));
        assert!(!shows_servers(&gmail()));
        assert!(!shows_teams(&account(Provider::Imap), false));
        assert!(shared_line(&gmail()).starts_with("Signed in through me@gmail.com"));
    }
}
