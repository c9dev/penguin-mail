//! The pages that decide something: merging two contacts of one account,
//! linking the same person in two accounts, and saving someone the
//! mailbox has seen. Their words, and what each action says when done.
//! No widgets here.

use chrono::NaiveDate;
use mailrs_domain::AccountId;
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_store::address_book::{Contact, Link, MailWith};
use mailrs_store::contacts::Correspondent;

use super::book::Data;
use super::page::{Face, Icon, Line};
use super::ops;
use super::people::{self, Merge, Pair};
use crate::format::account_label;

fn short(account: AccountId) -> String {
    account_label(account).short
}

fn face_of(name: &str, contact: Option<&Contact>) -> Face {
    Face {
        file: contact.and_then(|c| c.photo_file.clone()),
        initials: people::initials(name),
        hue: people::hue(name),
    }
}

fn line(icon: Icon, text: &str, sub: &str) -> Line {
    Line {
        icon,
        text: text.to_string(),
        sub: sub.to_string(),
        tip: None,
        link: None,
    }
}

/// One of the two contacts a radio button picks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// The contact's index in the book, for a merge; 0 or 1 for a link
    /// (`true` for the first contact's name).
    pub index: usize,
    pub name: String,
    pub sub: String,
    pub on: bool,
}

/// What the contact that stays says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub title: String,
    pub name: String,
    pub sub: Option<String>,
    pub accounts: Vec<AccountId>,
    pub face: Face,
    pub lines: Vec<Line>,
}

/// Some of what one contact of a merge holds: a title, and the value and
/// the label of each thing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub title: String,
    pub lines: Vec<(String, String)>,
}

impl Moved {
    /// `None` when there is nothing to say.
    fn of(title: &str, name: &str, found: Vec<(String, String)>) -> Option<Moved> {
        (!found.is_empty()).then(|| Moved {
            title: fill(title, &[("name", name)]),
            lines: found.into_iter().map(|(label, value)| (value, label)).collect(),
        })
    }
}

/// The page that merges two contacts of one account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergePage {
    pub heading: String,
    pub intro: String,
    pub which_title: String,
    pub which: Vec<Choice>,
    /// The button that deletes the other contact.
    pub delete: String,
    pub keeps: Card,
    /// What the kept contact takes from the other, said before the button.
    pub added: Option<Moved>,
    /// What the other holds and the kept one does not take.
    pub left_out: Option<Moved>,
    /// The contacts as the page holds them: the one kept and the one
    /// deleted, as indices into the book.
    pub keep: usize,
    pub drop: usize,
}

/// The merge page. `keep` is the contact the person picked to stay, when
/// they picked one.
pub fn merge_page(data: &Data, merge: &Merge, keep: Option<usize>) -> MergePage {
    let contacts = &data.contacts;
    let (keep_i, drop_i) = match keep {
        Some(k) if k == merge.drop => (merge.drop, merge.keep),
        _ => (merge.keep, merge.drop),
    };
    let (kept, dropped) = (&contacts[keep_i], &contacts[drop_i]);
    let account = short(merge.account);
    let shared = kept
        .emails
        .iter()
        .find(|e| dropped.emails.iter().any(|d| d.eq_ignore_ascii_case(e)))
        .cloned()
        .unwrap_or_default();
    let mut lines: Vec<Line> = kept
        .emails
        .iter()
        .map(|e| line(Icon::Mail, e, &gettext("Email")))
        .collect();
    if let Some(o) = kept.organization.as_deref().filter(|o| !o.is_empty()) {
        lines.push(line(Icon::Building, o, &gettext("Organization")));
    }
    if let Some(p) = people::phone_of(kept) {
        lines.push(line(Icon::Phone, &p, &gettext("Phone")));
    }
    let merged = ops::merge_into(kept, dropped);
    MergePage {
        added: Moved::of(
            &gettext("Added from {name}"),
            dropped.display(),
            merged.added,
        ),
        left_out: Moved::of(
            &gettext("Not kept from {name}"),
            dropped.display(),
            merged.left_out,
        ),
        heading: fill(&gettext("Merge in {account}"), &[("account", &account)]),
        intro: fill(
            &gettext(
                "Both contacts use {email}. {account} keeps one contact and deletes the other. Other accounts are not changed.",
            ),
            &[("email", &shared), ("account", &account)],
        ),
        which_title: gettext("Which contact"),
        which: [merge.keep, merge.drop]
            .iter()
            .map(|&index| Choice {
                index,
                name: contacts[index].display().to_string(),
                sub: people::sub_of(&contacts[index]),
                on: index == keep_i,
            })
            .collect(),
        delete: fill(
            &gettext("Delete {name} from {account}"),
            &[("name", dropped.display()), ("account", &account)],
        ),
        keeps: Card {
            title: fill(&gettext("{account} keeps"), &[("account", &account)]),
            name: kept.display().to_string(),
            sub: None,
            accounts: vec![kept.account_id],
            face: face_of(kept.display(), Some(kept)),
            lines,
        },
        keep: keep_i,
        drop: drop_i,
    }
}

/// What a merge says when done, which contact stayed.
pub fn merged_words(keep: &Contact, drop: &Contact) -> String {
    fill(
        &gettext("Deleted {name} from {account}. {kept} is the contact {account} keeps."),
        &[
            ("name", drop.display()),
            ("account", &short(drop.account_id)),
            ("kept", keep.display()),
        ],
    )
}

/// The page that links the same person in two accounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkPage {
    pub heading: String,
    pub intro: String,
    pub two_title: String,
    pub two: Vec<Choice>,
    pub name_title: String,
    /// Whose name All contacts shows: `index` 0 is the first contact.
    pub names: Vec<Choice>,
    pub shows: Card,
    pub link: String,
}

pub fn link_page(data: &Data, pair: &Pair, shown_a: bool) -> LinkPage {
    let contacts = &data.contacts;
    let (a, b) = (&contacts[pair.a], &contacts[pair.b]);
    let shown = if shown_a { a } else { b };
    let sub = |c: &Contact| format!("{}, {}", short(c.account_id), c.email().unwrap_or_default());
    let mut lines = Vec::new();
    for c in [a, b] {
        for e in &c.emails {
            lines.push(line(Icon::Mail, e, &short(c.account_id)));
        }
    }
    LinkPage {
        heading: gettext("Same person"),
        intro: fill(
            &gettext(
                "{a} is in {account_a}. {b} is in {account_b}. The names differ, and the addresses differ. Linking keeps both contacts. All contacts shows one row.",
            ),
            &[
                ("a", a.display()),
                ("account_a", &short(a.account_id)),
                ("b", b.display()),
                ("account_b", &short(b.account_id)),
            ],
        ),
        two_title: gettext("The two contacts"),
        two: [a, b]
            .iter()
            .enumerate()
            .map(|(index, c)| Choice {
                index,
                name: c.display().to_string(),
                sub: sub(c),
                on: false,
            })
            .collect(),
        name_title: gettext("Name in All contacts"),
        names: [(a, true), (b, false)]
            .iter()
            .enumerate()
            .map(|(index, (c, is_a))| Choice {
                index,
                name: c.display().to_string(),
                sub: sub(c),
                on: *is_a == shown_a,
            })
            .collect(),
        shows: Card {
            title: gettext("All contacts will show"),
            name: shown.display().to_string(),
            sub: Some(gettext("One row, two accounts")),
            accounts: vec![a.account_id, b.account_id],
            face: face_of(shown.display(), Some(shown)),
            lines,
        },
        link: gettext("Link"),
    }
}

/// The link between two contacts, with the name All contacts shows.
pub fn link_for(a: &Contact, b: &Contact, shown_a: bool) -> Link {
    Link {
        a: (a.account_id, a.resource.clone()),
        b: (b.account_id, b.resource.clone()),
        shown_a,
    }
}

/// What a link says when done.
pub fn linked_words(a: &Contact, b: &Contact, shown_a: bool) -> String {
    let name = if shown_a { a.display() } else { b.display() };
    fill(
        &gettext("All contacts now shows one row for {name}. Nothing was deleted."),
        &[("name", name)],
    )
}

/// The page for someone the mailbox has seen who is not a contact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FromPage {
    pub name: String,
    pub sub: String,
    pub face: Face,
    pub all_mail: Vec<String>,
    pub save: String,
    /// The accounts a contact can be saved to, with their short names.
    pub targets: Vec<(AccountId, String)>,
    pub save_to: String,
    /// What the Save to row says when there is no account to save to.
    pub no_targets: Option<String>,
    pub hint: String,
    /// The newest message from them, once the mail was read.
    pub latest: Option<(String, Line)>,
    pub mail_pending: bool,
    pub address_title: String,
    pub address: Line,
    /// The id the mail read is kept under.
    pub mail_id: String,
}

/// The page of `correspondent`. `targets` are the accounts that keep
/// contacts here; `seen` how many messages they sent.
pub fn from_page(
    correspondent: &Correspondent,
    seen: i64,
    targets: &[AccountId],
    found: Option<&MailWith>,
    today: NaiveDate,
) -> FromPage {
    let name = correspondent
        .name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| correspondent.email.clone());
    let latest = found.and_then(|found| {
        let (account, thread, subject, date) = found.last.clone()?;
        Some((
            gettext("Latest message"),
            Line {
                link: Some(super::page::Link::Thread { account, thread }),
                ..line(
                    Icon::Mail,
                    &subject,
                    &crate::format::local(date)
                        .map(|d| crate::format::short_date(d.date_naive(), today))
                        .unwrap_or_default(),
                )
            },
        ))
    });
    FromPage {
        face: face_of(&name, None),
        sub: gettext("Not a contact"),
        all_mail: vec![correspondent.email.clone()],
        save: gettext("Save to Contacts"),
        targets: targets.iter().map(|&id| (id, short(id))).collect(),
        save_to: gettext("Save to"),
        no_targets: targets
            .is_empty()
            .then(|| gettext("Turn contacts on for an account first.")),
        hint: fill_plural(
            "From mail lists people the mailbox has seen who are not saved as contacts. Seen in {count} message. Saving writes a contact into the account you pick.",
            "From mail lists people the mailbox has seen who are not saved as contacts. Seen in {count} messages. Saving writes a contact into the account you pick.",
            seen as usize,
            &[("count", &seen.to_string())],
        ),
        latest,
        mail_pending: found.is_none(),
        address_title: gettext("Address"),
        address: line(
            Icon::Mail,
            &correspondent.email,
            &gettext("From the messages"),
        ),
        mail_id: format!("c:{}", correspondent.email.to_lowercase()),
        name,
    }
}

/// What saving someone from mail says.
pub fn saved_words(name: &str, account: AccountId) -> String {
    fill(
        &gettext("Saved {name} to {account}."),
        &[("name", name), ("account", &short(account))],
    )
}

/// "Deleted Harbor Lane Lettings from Work and Mara Okafor from Fernwood."
pub fn deleted_words(contacts: &[Contact]) -> String {
    let parts: Vec<String> = contacts
        .iter()
        .map(|c| {
            fill(
                &gettext("{name} from {account}"),
                &[("name", c.display()), ("account", &short(c.account_id))],
            )
        })
        .collect();
    fill(
        &gettext("Deleted {list}."),
        &[(
            "list",
            &crate::protection::joined(&parts.iter().map(String::as_str).collect::<Vec<_>>()),
        )],
    )
}

/// What deleting one contact says; `still` is another account that still
/// has the person.
pub fn deleted_one_words(contact: &Contact, still: Option<&str>) -> String {
    let base = fill(
        &gettext("Deleted {name} from {account}."),
        &[
            ("name", contact.display()),
            ("account", &short(contact.account_id)),
        ],
    );
    match still {
        Some(other) => fill(
            &gettext("{base} {other} still has this person."),
            &[("base", &base), ("other", other)],
        ),
        None => base,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use mailrs_domain::{Account, AccountState};

    use super::*;
    use crate::contacts::book::{Stored, Switches, build};
    use crate::format::{AccountName, set_account_labels};
    use crate::settings::Settings;

    fn contact(account: AccountId, resource: &str, name: &str, emails: &[&str]) -> Contact {
        Contact {
            account_id: account,
            resource: resource.into(),
            name: Some(name.into()),
            emails: emails.iter().map(|e| e.to_string()).collect(),
            ..Contact::default()
        }
    }

    fn name_accounts() {
        set_account_labels(HashMap::from([
            (
                1,
                AccountName {
                    short: "Work".into(),
                    full: "a".into(),
                },
            ),
            (
                2,
                AccountName {
                    short: "Fernwood".into(),
                    full: "b".into(),
                },
            ),
        ]));
    }

    fn data_of(contacts: Vec<Contact>) -> Data {
        name_accounts();
        let accounts: Vec<Account> = [(1, "a@x.example"), (2, "b@x.example")]
            .iter()
            .map(|(id, email)| Account {
                mail_off: false,
                id: *id,
                email: email.to_string(),
                state: AccountState::Ok,
                provider: Default::default(),
                provider_name: None,
            })
            .collect();
        let settings = Settings {
            contact_accounts: vec!["a@x.example".into(), "b@x.example".into()],
            ..Settings::default()
        };
        build(
            Stored {
                contacts,
                links: Vec::new(),
                correspondents: Vec::new(),
                images: Vec::new(),
                seen: HashMap::new(),
            },
            &accounts,
            false,
            &settings,
            &Switches::default(),
            |_| false,
        )
        .data
    }

    fn jonas() -> Data {
        let mut full = contact(1, "a", "Jonas Weber", &["jonas@x.example"]);
        full.organization = Some("Fernwood".into());
        data_of(vec![
            full,
            contact(1, "b", "J. Weber", &["JONAS@x.example"]),
        ])
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 19).unwrap()
    }

    #[test]
    fn the_merge_page_names_the_contact_that_goes_and_the_one_kept() {
        let data = jonas();
        let page = merge_page(&data, &data.merges[0], None);
        assert_eq!(page.heading, "Merge in Work");
        assert_eq!(page.delete, "Delete J. Weber from Work");
        assert_eq!(page.keeps.title, "Work keeps");
        assert_eq!(page.keeps.name, "Jonas Weber");
        assert!(page.intro.starts_with("Both contacts use jonas@x.example."));
        assert_eq!(page.which.len(), 2);
        assert!(page.which[0].on && !page.which[1].on);
        assert_eq!(page.which[0].sub, "Organization Fernwood");
        assert_eq!(page.which[1].sub, "No organization, no phone");
    }

    #[test]
    fn choosing_the_other_contact_swaps_keep_and_delete() {
        let data = jonas();
        let merge = &data.merges[0];
        let page = merge_page(&data, merge, Some(merge.drop));
        assert_eq!(page.keeps.name, "J. Weber");
        assert_eq!(page.delete, "Delete Jonas Weber from Work");
        assert_eq!((page.keep, page.drop), (merge.drop, merge.keep));
        assert!(!page.which[0].on && page.which[1].on);
    }

    #[test]
    fn merging_says_other_accounts_are_not_changed() {
        let data = jonas();
        let page = merge_page(&data, &data.merges[0], None);
        assert!(page.intro.ends_with("Other accounts are not changed."));
        let (keep, drop) = (&data.contacts[page.keep], &data.contacts[page.drop]);
        assert_eq!(
            merged_words(keep, drop),
            "Deleted J. Weber from Work. Jonas Weber is the contact Work keeps."
        );
    }

    fn owen() -> Data {
        data_of(vec![
            contact(1, "a", "Owen Mercer", &["owen.mercer@x.example"]),
            contact(2, "b", "Owen M.", &["owen@m.example"]),
        ])
    }

    #[test]
    fn the_link_page_says_both_contacts_stay() {
        let data = owen();
        let page = link_page(&data, &data.pairs[0], true);
        assert_eq!(page.heading, "Same person");
        assert!(page.intro.contains("Linking keeps both contacts."));
        assert_eq!(page.two.len(), 2);
        assert_eq!(page.two[1].sub, "Fernwood, owen@m.example");
        assert_eq!(page.link, "Link");
        assert_eq!(page.shows.sub.as_deref(), Some("One row, two accounts"));
        assert_eq!(page.shows.accounts, [1, 2]);
    }

    #[test]
    fn the_link_names_the_shown_name() {
        let data = owen();
        let first = link_page(&data, &data.pairs[0], true);
        assert_eq!(first.shows.name, "Owen Mercer");
        assert!(first.names[0].on && !first.names[1].on);
        let second = link_page(&data, &data.pairs[0], false);
        assert_eq!(second.shows.name, "Owen M.");
        assert!(!second.names[0].on && second.names[1].on);
        assert_eq!(second.shows.lines.len(), 2);
    }

    #[test]
    fn linked_words_name_both_accounts() {
        let data = owen();
        let (a, b) = (&data.contacts[0], &data.contacts[1]);
        assert_eq!(
            linked_words(a, b, false),
            "All contacts now shows one row for Owen M.. Nothing was deleted."
        );
        let link = link_for(a, b, true);
        assert_eq!((link.a.0, link.b.0, link.shown_a), (1, 2, true));
    }

    fn nina() -> Correspondent {
        Correspondent {
            name: Some("Nina New".into()),
            email: "Nina@New.example".into(),
            score: 1,
            last_seen: 0,
        }
    }

    #[test]
    fn from_mail_offers_every_account_that_reads_contacts() {
        name_accounts();
        let page = from_page(&nina(), 2, &[1, 2], None, today());
        assert_eq!(page.name, "Nina New");
        assert_eq!(page.sub, "Not a contact");
        assert_eq!(
            page.targets,
            [(1, "Work".to_string()), (2, "Fernwood".to_string())]
        );
        assert_eq!(page.no_targets, None);
        assert!(page.hint.contains("Seen in 2 messages."));
        assert_eq!(page.mail_id, "c:nina@new.example");
        assert!(page.mail_pending && page.latest.is_none());
    }

    #[test]
    fn from_mail_with_one_account_offers_no_choice() {
        let page = from_page(&nina(), 1, &[], None, today());
        assert!(page.targets.is_empty());
        assert_eq!(
            page.no_targets.as_deref(),
            Some("Turn contacts on for an account first.")
        );
        assert!(page.hint.contains("Seen in 1 message."));
        let found = MailWith {
            last: Some((1, "t".into(), "Hello".into(), 0)),
            ..MailWith::default()
        };
        let page = from_page(&nina(), 1, &[1], Some(&found), today());
        let (title, line) = page.latest.unwrap();
        assert_eq!(
            (title.as_str(), line.text.as_str()),
            ("Latest message", "Hello")
        );
        assert!(!page.mail_pending);
    }

    #[test]
    fn saved_words_name_the_account() {
        let data = owen();
        assert_eq!(saved_words("Nina New", 2), "Saved Nina New to Fernwood.");
        assert_eq!(
            deleted_one_words(&data.contacts[0], None),
            "Deleted Owen Mercer from Work."
        );
    }

    #[test]
    fn several_deleted_contacts_are_listed_with_their_accounts() {
        let data = owen();
        assert_eq!(
            deleted_words(&data.contacts),
            "Deleted Owen Mercer from Work and Owen M. from Fernwood."
        );
    }

    #[test]
    fn deleting_says_who_else_still_has_the_person() {
        let data = owen();
        assert_eq!(
            deleted_one_words(&data.contacts[0], Some("Fernwood")),
            "Deleted Owen Mercer from Work. Fernwood still has this person."
        );
    }
}
