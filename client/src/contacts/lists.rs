//! The lists Contacts offers and what each shows: the rows with their
//! second lines, the heading and its count, the words of an empty list, and
//! the sidebar's lists, groups and accounts. No widgets here.

use std::collections::HashSet;

use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_domain::{Account, AccountId};

use super::book::{self, Data};
use super::people::{self, Person};
use crate::format::account_label;

/// A list the sidebar offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum List {
    All,
    Vips,
    FromMail,
    SameAddress,
    SamePerson,
    Group(String),
    Account(AccountId),
}

impl List {
    /// The list as a string a host can hand back, such as `group:Family`.
    pub fn id(&self) -> String {
        match self {
            List::All => "all".into(),
            List::Vips => "vips".into(),
            List::FromMail => "mail".into(),
            List::SameAddress => "same-address".into(),
            List::SamePerson => "same-person".into(),
            List::Group(name) => format!("group:{name}"),
            List::Account(id) => format!("account:{id}"),
        }
    }

    pub fn from_id(id: &str) -> Option<List> {
        Some(match id {
            "all" => List::All,
            "vips" => List::Vips,
            "mail" => List::FromMail,
            "same-address" => List::SameAddress,
            "same-person" => List::SamePerson,
            other => match other.split_once(':')? {
                ("group", name) => List::Group(name.to_string()),
                ("account", id) => List::Account(id.parse().ok()?),
                _ => return None,
            },
        })
    }

    /// Whether the list shows people one can pick and delete.
    pub fn picks(&self) -> bool {
        matches!(
            self,
            List::All | List::Vips | List::Group(_) | List::Account(_)
        )
    }
}

/// A row of the list, ready to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub sub: String,
    pub accounts: Vec<AccountId>,
    pub kind: RowKind,
    pub checked: bool,
    /// The person's photo file, for the face a row draws.
    pub photo: Option<String>,
}

/// What a row stands for, by index into the people, merges, pairs or
/// correspondents the list was built from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Person(usize),
    Merge(usize),
    Pair(usize),
    Mail(usize),
}

/// The rows of a list, and the people they stand for.
pub struct Built {
    pub rows: Vec<Row>,
    /// Grouped people for All, VIPs and groups; one account's for an
    /// account list; none for the lists of merges, pairs and mail.
    pub people: Vec<Person>,
}

/// The rows of `list` for the search `query`. `vip` says whether an
/// address is a VIP.
pub fn rows(data: &Data, list: &List, query: &str, vip: &dyn Fn(&str) -> bool) -> Built {
    let contacts = &data.contacts;
    let mut rows: Vec<Row> = Vec::new();
    let mut people_for_rows: Vec<Person> = Vec::new();
    let describe = |p: &Person, accounts: bool, idx: usize| Row {
        id: format!(
            "p:{}/{}",
            contacts[p.members[0]].account_id, contacts[p.members[0]].resource
        ),
        name: p.name.clone(),
        sub: p.email.clone(),
        accounts: if accounts {
            p.accounts.clone()
        } else {
            Vec::new()
        },
        kind: RowKind::Person(idx),
        checked: false,
        photo: contacts[p.shown].photo_file.clone(),
    };
    let asked = query.to_lowercase();
    match list {
        List::All | List::Vips | List::Group(_) => {
            for p in &data.grouped {
                let keep = match list {
                    List::Vips => p.emails(contacts).iter().any(|e| vip(e)),
                    List::Group(g) => p
                        .members
                        .iter()
                        .any(|&i| contacts[i].details.groups.contains(g)),
                    _ => true,
                };
                if keep && (query.is_empty() || people::matches(p, contacts, query)) {
                    people_for_rows.push(p.clone());
                }
            }
            for (idx, p) in people_for_rows.iter().enumerate() {
                rows.push(describe(p, true, idx));
            }
        }
        List::Account(id) => {
            for p in people::of_account(contacts, *id) {
                if query.is_empty() || people::matches(&p, contacts, query) {
                    people_for_rows.push(p);
                }
            }
            for (idx, p) in people_for_rows.iter().enumerate() {
                rows.push(describe(p, false, idx));
            }
        }
        List::SameAddress => {
            for (idx, m) in data.merges.iter().enumerate() {
                let (keep, drop) = (&contacts[m.keep], &contacts[m.drop]);
                let name = keep.display().to_string();
                if !query.is_empty() && !name.to_lowercase().contains(&asked) {
                    continue;
                }
                rows.push(Row {
                    id: format!("m:{}/{}|{}", keep.account_id, keep.resource, drop.resource),
                    name,
                    sub: fill(
                        &gettext("Deletes {name} in {account}"),
                        &[
                            ("name", drop.display()),
                            ("account", &account_label(m.account).short),
                        ],
                    ),
                    accounts: Vec::new(),
                    kind: RowKind::Merge(idx),
                    checked: false,
                    photo: None,
                });
            }
        }
        List::SamePerson => {
            for (idx, pr) in data.pairs.iter().enumerate() {
                let a = &contacts[pr.a];
                let name = a.display().to_string();
                if !query.is_empty() && !name.to_lowercase().contains(&asked) {
                    continue;
                }
                rows.push(Row {
                    id: format!(
                        "s:{}/{}|{}",
                        a.account_id, a.resource, contacts[pr.b].resource
                    ),
                    name,
                    sub: gettext("Keeps both contacts. Nothing is deleted."),
                    accounts: Vec::new(),
                    kind: RowKind::Pair(idx),
                    checked: false,
                    photo: None,
                });
            }
        }
        List::FromMail => {
            for c in book::from_mail(data) {
                let correspondent = &data.correspondents[c];
                let name = correspondent
                    .name
                    .clone()
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or_else(|| correspondent.email.clone());
                let seen = data
                    .seen
                    .get(&correspondent.email.to_lowercase())
                    .copied()
                    .unwrap_or(1);
                if !query.is_empty()
                    && !format!("{name} {}", correspondent.email)
                        .to_lowercase()
                        .contains(&asked)
                {
                    continue;
                }
                rows.push(Row {
                    id: format!("c:{}", correspondent.email.to_lowercase()),
                    name,
                    sub: fill_plural(
                        "Seen in {count} message",
                        "Seen in {count} messages",
                        seen as usize,
                        &[("count", &seen.to_string())],
                    ),
                    accounts: Vec::new(),
                    kind: RowKind::Mail(c),
                    checked: false,
                    photo: None,
                });
            }
        }
    }
    let people = match list {
        List::SameAddress | List::SamePerson | List::FromMail => Vec::new(),
        _ => people_for_rows,
    };
    Built { rows, people }
}

/// The row to select after the list was built: the one that was, or else
/// the first.
pub fn keep_selection(rows: &[Row], selected: Option<&str>) -> Option<String> {
    selected
        .filter(|id| rows.iter().any(|r| r.id == *id))
        .map(str::to_string)
        .or_else(|| rows.first().map(|r| r.id.clone()))
}

/// The ids of `picked` that are still rows.
pub fn still_rows(rows: &[Row], picked: &HashSet<String>) -> HashSet<String> {
    let ids: HashSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    picked
        .iter()
        .filter(|id| ids.contains(id.as_str()))
        .cloned()
        .collect()
}

/// The list's title and the line under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub title: String,
    pub sub: String,
}

/// The title of `list` and its count, for `count` rows and the search
/// `query`. `reads` says whether Contacts shows an account.
pub fn heading(
    data: &Data,
    list: &List,
    count: usize,
    query: &str,
    reads: &dyn Fn(&Account) -> bool,
) -> Heading {
    let people = |n: usize| {
        fill_plural(
            "{count} person",
            "{count} people",
            n,
            &[("count", &n.to_string())],
        )
    };
    let sub_for = |n: usize, of: usize| {
        if query.is_empty() {
            people(n)
        } else {
            fill(
                &gettext("{count} of {total}"),
                &[("count", &n.to_string()), ("total", &of.to_string())],
            )
        }
    };
    let pairs = |count: usize| {
        if count == 0 {
            gettext("None")
        } else {
            fill_plural(
                "{count} pair",
                "{count} pairs",
                count,
                &[("count", &count.to_string())],
            )
        }
    };
    let (title, sub) = match list {
        List::All => (gettext("All contacts"), sub_for(count, data.grouped.len())),
        List::Vips => (gettext("VIPs"), people(count)),
        List::FromMail => (gettext("From mail"), gettext("Not contacts yet")),
        List::SameAddress => (gettext("Same address"), pairs(count)),
        List::SamePerson => (gettext("Same person"), pairs(count)),
        List::Group(name) => (name.clone(), people(count)),
        List::Account(id) => {
            let name = account_label(*id);
            let off = data
                .accounts
                .iter()
                .find(|a| a.id == *id)
                .is_some_and(|a| !reads(a));
            let sub = if off || query.is_empty() {
                if off || count == 0 {
                    name.full.clone()
                } else {
                    people(count)
                }
            } else {
                sub_for(count, count)
            };
            (name.short, sub)
        }
    };
    Heading { title, sub }
}

/// What an empty or switched-off list says in place of rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub title: String,
    pub text: String,
    /// The account a Turn On button turns contacts on for.
    pub turn_on: Option<AccountId>,
}

/// What the list area shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// Words in place of rows, or none when rows show.
    pub status: Option<Status>,
    /// Whether the search field shows.
    pub search_visible: bool,
}

/// The words in place of the rows of `list`, when it has none or its
/// account is off. `empty` says no row is left, `reads` whether Contacts
/// shows an account, and `none_on` that no account has contacts on.
pub fn shown(
    data: &Data,
    list: &List,
    empty: bool,
    query: &str,
    reads: &dyn Fn(&Account) -> bool,
    none_on: bool,
) -> Shown {
    let account = match list {
        List::Account(id) => data.accounts.iter().find(|a| a.id == *id),
        _ => None,
    };
    let off = account.is_some_and(|a| !reads(a));
    let status = if off {
        let name = account
            .map(|a| account_label(a.id).short)
            .unwrap_or_default();
        let local = account.is_some_and(|a| data.local.contains(&a.id));
        Some(Status {
            title: gettext("Contacts are off"),
            text: fill(
                &if local {
                    gettext(
                        "{account} keeps its address book on this computer. Turn contacts on to show it here.",
                    )
                } else {
                    gettext(
                        "{account} can keep an address book. That book is on the server, not on this computer. Turn contacts on to copy it here. Turning contacts off later deletes that copy.",
                    )
                },
                &[("account", &name)],
            ),
            turn_on: account.map(|a| a.id),
        })
    } else if !empty {
        return Shown {
            status: None,
            search_visible: true,
        };
    } else if !query.is_empty() {
        Some(plain(
            gettext("No matching contacts"),
            gettext("Nothing matches that search."),
        ))
    } else {
        Some(match list {
            List::SameAddress => plain(
                gettext("No shared addresses"),
                gettext(
                    "No two contacts in one account share an address. Nothing is waiting to be deleted.",
                ),
            ),
            List::SamePerson => plain(
                gettext("No close names"),
                gettext("No two accounts hold a close name that is not linked yet."),
            ),
            List::FromMail => plain(
                gettext("Everyone is a contact"),
                gettext("Everyone the mailbox has seen is saved as a contact already."),
            ),
            List::Vips => plain(
                gettext("No VIPs yet"),
                gettext(
                    "Add a person to VIPs from their page, so you can open them from this list.",
                ),
            ),
            List::All if none_on => plain(
                gettext("Contacts are off"),
                gettext("Turn contacts on for an account first."),
            ),
            _ => plain(
                gettext("No contacts yet"),
                gettext(
                    "Contacts are on for this account. Nothing has been copied onto this computer.",
                ),
            ),
        })
    };
    let search_visible =
        !off && !matches!(list, List::Account(_)) || !off && !empty || !query.is_empty();
    Shown {
        status,
        search_visible,
    }
}

fn plain(title: String, text: String) -> Status {
    Status {
        title,
        text,
        turn_on: None,
    }
}

/// The search field's placeholder.
pub fn placeholder(list: &List) -> String {
    match list {
        List::SameAddress => gettext("Search same address"),
        List::SamePerson => gettext("Search same person"),
        List::FromMail => gettext("Search correspondents"),
        _ => gettext("Search contacts"),
    }
}

/// One of the sidebar's five lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListLine {
    pub list: List,
    pub title: String,
    pub count: usize,
    pub tip: String,
}

/// A group of contacts, with its people counted once each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupLine {
    pub list: List,
    pub title: String,
    pub count: usize,
}

/// How an account's contacts stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountState {
    /// Contacts are off for the account.
    Off,
    /// On, and nothing has been copied yet.
    Empty,
    /// On, and the account holds contacts.
    Holding,
}

/// An account's row in the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountLine {
    pub list: List,
    pub id: AccountId,
    pub short: String,
    pub email: String,
    pub state: AccountState,
    /// "Off", "On" or none: what the row says beside the name.
    pub word: Option<String>,
    /// What a screen reader says, with the state.
    pub spoken: String,
    /// Whether the row's menu offers Turn Off Contacts.
    pub can_turn_off: bool,
}

/// The sidebar: the lists, the groups, the accounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sidebar {
    pub lists: Vec<ListLine>,
    pub groups: Vec<GroupLine>,
    pub accounts: Vec<AccountLine>,
}

/// The sidebar for what was read. `vip` says whether an address is a VIP
/// and `reads` whether Contacts shows an account.
pub fn sidebar(
    data: &Data,
    vip: &dyn Fn(&str) -> bool,
    reads: &dyn Fn(&Account) -> bool,
) -> Sidebar {
    let vips = data
        .grouped
        .iter()
        .filter(|p| p.emails(&data.contacts).iter().any(|e| vip(e)))
        .count();
    let mut groups: Vec<(String, usize)> = Vec::new();
    for p in &data.grouped {
        let mut names: Vec<&String> = p
            .members
            .iter()
            .flat_map(|&i| data.contacts[i].details.groups.iter())
            .collect();
        names.sort();
        names.dedup();
        for name in names {
            match groups.iter_mut().find(|(g, _)| g == name) {
                Some((_, n)) => *n += 1,
                None => groups.push((name.clone(), 1)),
            }
        }
    }
    groups.sort_by_key(|(g, _)| g.to_lowercase());
    let lists = vec![
        ListLine {
            list: List::All,
            title: gettext("All contacts"),
            count: data.grouped.len(),
            tip: String::new(),
        },
        ListLine {
            list: List::Vips,
            title: gettext("VIPs"),
            count: vips,
            tip: gettext("People you mark, so you can open them from here"),
        },
        ListLine {
            list: List::FromMail,
            title: gettext("From mail"),
            count: book::from_mail(data).len(),
            tip: gettext("People found in mail. They are not contacts yet."),
        },
        ListLine {
            list: List::SameAddress,
            title: gettext("Same address"),
            count: data.merges.len(),
            tip: gettext("Two contacts in one account share an address. Merging deletes one."),
        },
        ListLine {
            list: List::SamePerson,
            title: gettext("Same person"),
            count: data.pairs.len(),
            tip: gettext("A close name in two accounts. Linking deletes nothing."),
        },
    ];
    let accounts = data
        .accounts
        .iter()
        .map(|account| {
            let on = reads(account);
            let held = data
                .contacts
                .iter()
                .filter(|c| c.account_id == account.id)
                .count();
            let label = account_label(account.id);
            let (state, word) = if !on {
                (AccountState::Off, Some(gettext("Off")))
            } else if held == 0 {
                (AccountState::Empty, Some(gettext("On")))
            } else {
                (AccountState::Holding, None)
            };
            // A screen reader hears the state the row shows.
            let mut spoken = format!("{}, {}", label.short, account.email);
            if let Some(word) = &word {
                spoken = format!("{spoken}, {word}");
            }
            AccountLine {
                list: List::Account(account.id),
                id: account.id,
                short: label.short,
                email: account.email.clone(),
                state,
                word,
                spoken,
                can_turn_off: on,
            }
        })
        .collect();
    Sidebar {
        lists,
        groups: groups
            .into_iter()
            .map(|(name, count)| GroupLine {
                list: List::Group(name.clone()),
                title: name,
                count,
            })
            .collect(),
        accounts,
    }
}

/// Said when contacts are turned on for an account: the book is empty
/// until the first read, unless it is kept on this computer.
pub fn turn_on_words(account: &str, local: bool) -> String {
    let words = match local {
        true => gettext("Contacts are on for {account}."),
        false => gettext("Contacts are on for {account}. The book on this computer is empty."),
    };
    fill(&words, &[("account", account)])
}

/// Said when contacts are turned off for an account.
pub fn turned_off_words(account: &str) -> String {
    fill(
        &gettext("Contacts are off for {account}."),
        &[("account", account)],
    )
}

/// What the page column says while several rows are selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManyWords {
    pub title: String,
    pub delete: String,
}

/// The words for `count` selected rows.
pub fn many_words(count: usize) -> ManyWords {
    let n = count.to_string();
    ManyWords {
        title: fill_plural(
            "{count} contact selected",
            "{count} contacts selected",
            count,
            &[("count", &n)],
        ),
        delete: fill(&gettext("Delete {count}"), &[("count", &n)]),
    }
}

/// A question with two answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asking {
    pub heading: String,
    pub body: String,
    pub cancel: String,
    pub ok: String,
}

/// The question before contacts are turned off for an account.
pub fn turn_off_question(account: &str, local: bool) -> Asking {
    Asking {
        heading: gettext("Turn Off Contacts?"),
        body: fill(
            &if local {
                gettext(
                    "Turn off contacts for {account}? Its contacts stay saved on this computer and come back when you turn them on.",
                )
            } else {
                gettext(
                    "Turn off contacts for {account}? Its contacts are removed from this computer; the server keeps them.",
                )
            },
            &[("account", account)],
        ),
        cancel: gettext("Cancel"),
        ok: gettext("Turn Off"),
    }
}

/// What the People API banner says and its two buttons: the first opens the
/// page that turns the API on, the second, once it was pressed, asks again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BannerWords {
    pub title: String,
    pub open: String,
    pub again: String,
}

pub fn banner_words() -> BannerWords {
    BannerWords {
        title: gettext("Turn on Contacts for your Google project"),
        open: gettext("Open Google Cloud"),
        again: gettext("Try Again"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn several_selected_rows_are_counted_and_can_all_be_deleted() {
        let words = many_words(3);
        assert_eq!(words.title, "3 contacts selected");
        assert_eq!(words.delete, "Delete 3");
        assert_eq!(many_words(1).title, "1 contact selected");
    }

    use std::collections::HashMap;

    use mailrs_domain::AccountState as MailState;
    use mailrs_store::address_book::{Contact, Link};
    use mailrs_store::contacts::Correspondent;

    use super::*;
    use crate::contacts::book::{Stored, Switches, build};
    use crate::format::{AccountName, set_account_labels};
    use crate::settings::Settings;

    fn account(id: AccountId, email: &str) -> Account {
        Account {
            mail_off: false,
            id,
            email: email.into(),
            state: MailState::Ok,
            provider: Default::default(),
            provider_name: None,
        }
    }

    fn contact(account: AccountId, resource: &str, name: &str, emails: &[&str]) -> Contact {
        Contact {
            account_id: account,
            resource: resource.into(),
            name: Some(name.into()),
            emails: emails.iter().map(|e| e.to_string()).collect(),
            ..Contact::default()
        }
    }

    fn label_accounts() {
        set_account_labels(HashMap::from([
            (
                1,
                AccountName {
                    short: "Work".into(),
                    full: "mara@work.example".into(),
                },
            ),
            (
                2,
                AccountName {
                    short: "Fernwood".into(),
                    full: "mara@fernwood.example".into(),
                },
            ),
        ]));
    }

    fn data_of(stored: Stored, on: &[&str]) -> Data {
        label_accounts();
        let settings = Settings {
            contact_accounts: on.iter().map(|e| e.to_string()).collect(),
            ..Settings::default()
        };
        build(
            stored,
            &[
                account(1, "mara@work.example"),
                account(2, "mara@fernwood.example"),
            ],
            false,
            &settings,
            &Switches::default(),
            |_| false,
        )
        .data
    }

    fn stored(contacts: Vec<Contact>) -> Stored {
        Stored {
            contacts,
            links: Vec::<Link>::new(),
            correspondents: Vec::new(),
            images: Vec::new(),
            seen: HashMap::new(),
        }
    }

    const BOTH: [&str; 2] = ["mara@work.example", "mara@fernwood.example"];

    fn no_vip(_: &str) -> bool {
        false
    }

    fn everyone(_: &Account) -> bool {
        true
    }

    fn book() -> Data {
        let mut owen = contact(2, "d", "Owen M.", &["owen@m.example"]);
        owen.details.groups = vec!["Family".into()];
        data_of(
            stored(vec![
                contact(1, "a", "Priya Raman", &["priya@x.example"]),
                contact(2, "b", "Priya Raman", &["priya@x.example"]),
                contact(1, "c", "Owen Mercer", &["owen.mercer@x.example"]),
                owen,
                contact(1, "e", "Jonas Weber", &["jonas@x.example"]),
                contact(1, "f", "J. Weber", &["jonas@x.example"]),
            ]),
            &BOTH,
        )
    }

    fn names(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn a_list_goes_to_a_string_and_back() {
        for list in [
            List::All,
            List::Vips,
            List::FromMail,
            List::SameAddress,
            List::SamePerson,
            List::Group("Close: family".into()),
            List::Account(7),
        ] {
            assert_eq!(List::from_id(&list.id()), Some(list));
        }
        assert_eq!(List::from_id("account:x"), None);
        assert_eq!(List::from_id("elsewhere"), None);
    }

    #[test]
    fn all_contacts_lists_each_person_once_with_their_accounts() {
        let data = book();
        let built = rows(&data, &List::All, "", &no_vip);
        // Jonas and J. Weber share an address, so they are one person.
        assert_eq!(
            names(&built.rows),
            ["Jonas Weber", "Owen M.", "Owen Mercer", "Priya Raman"]
        );
        let priya = built.rows.iter().find(|r| r.name == "Priya Raman").unwrap();
        assert_eq!(priya.accounts, [1, 2]);
        assert_eq!(priya.id, "p:1/a");
        assert_eq!(built.people.len(), built.rows.len());
    }

    #[test]
    fn vips_lists_people_marked() {
        let data = book();
        let vip = |e: &str| e == "priya@x.example";
        let built = rows(&data, &List::Vips, "", &vip);
        assert_eq!(names(&built.rows), ["Priya Raman"]);
    }

    #[test]
    fn a_group_lists_its_members() {
        let data = book();
        let built = rows(&data, &List::Group("Family".into()), "", &no_vip);
        assert_eq!(names(&built.rows), ["Owen M."]);
    }

    #[test]
    fn an_account_list_shows_that_accounts_contacts_without_chips() {
        let data = book();
        let built = rows(&data, &List::Account(2), "", &no_vip);
        assert_eq!(names(&built.rows), ["Owen M.", "Priya Raman"]);
        assert!(built.rows.iter().all(|r| r.accounts.is_empty()));
    }

    #[test]
    fn same_address_names_the_contact_that_goes() {
        let data = book();
        let built = rows(&data, &List::SameAddress, "", &no_vip);
        assert_eq!(built.rows.len(), 1);
        assert_eq!(built.rows[0].name, "Jonas Weber");
        assert_eq!(built.rows[0].sub, "Deletes J. Weber in Work");
        assert!(built.people.is_empty());
    }

    #[test]
    fn same_person_says_nothing_is_deleted() {
        let data = book();
        let built = rows(&data, &List::SamePerson, "", &no_vip);
        assert_eq!(names(&built.rows), ["Owen Mercer"]);
        assert_eq!(
            built.rows[0].sub,
            "Keeps both contacts. Nothing is deleted."
        );
    }

    #[test]
    fn from_mail_counts_the_messages() {
        let mut s = stored(vec![contact(1, "a", "Mara", &["mara@x.example"])]);
        s.correspondents = vec![Correspondent {
            name: None,
            email: "Nina@new.example".into(),
            score: 1,
            last_seen: 0,
        }];
        s.seen.insert("nina@new.example".into(), 3);
        let data = data_of(s, &BOTH);
        let built = rows(&data, &List::FromMail, "", &no_vip);
        assert_eq!(built.rows.len(), 1);
        assert_eq!(built.rows[0].name, "Nina@new.example");
        assert_eq!(built.rows[0].sub, "Seen in 3 messages");
        assert_eq!(built.rows[0].id, "c:nina@new.example");
    }

    #[test]
    fn a_search_keeps_matching_rows_only() {
        let data = book();
        let built = rows(&data, &List::All, "owen merc", &no_vip);
        assert_eq!(built.rows.len(), 1);
        assert_eq!(built.rows[0].name, "Owen Mercer");
    }

    #[test]
    fn a_selection_that_vanished_falls_to_the_first_row() {
        let data = book();
        let built = rows(&data, &List::All, "", &no_vip);
        let first = built.rows[0].id.clone();
        assert_eq!(
            keep_selection(&built.rows, Some("p:9/zz")),
            Some(first.clone())
        );
        assert_eq!(keep_selection(&built.rows, None), Some(first));
        let second = built.rows[1].id.clone();
        assert_eq!(keep_selection(&built.rows, Some(&second)), Some(second));
        assert_eq!(keep_selection(&[], Some("p:1/a")), None);
    }

    #[test]
    fn the_heading_counts_people_or_pairs() {
        let data = book();
        let h = heading(&data, &List::All, 5, "", &everyone);
        assert_eq!(
            (h.title.as_str(), h.sub.as_str()),
            ("All contacts", "5 people")
        );
        let h = heading(&data, &List::SameAddress, 1, "", &everyone);
        assert_eq!(h.sub, "1 pair");
        let h = heading(&data, &List::SamePerson, 0, "", &everyone);
        assert_eq!(h.sub, "None");
        let h = heading(&data, &List::Group("Family".into()), 1, "", &everyone);
        assert_eq!((h.title.as_str(), h.sub.as_str()), ("Family", "1 person"));
    }

    #[test]
    fn a_search_says_n_of_total() {
        let data = book();
        let h = heading(&data, &List::All, 1, "owen", &everyone);
        assert_eq!(h.sub, format!("1 of {}", data.grouped.len()));
    }

    #[test]
    fn an_account_that_is_off_says_so_and_offers_turn_on() {
        let data = book();
        let off = |a: &Account| a.id != 2;
        let s = shown(&data, &List::Account(2), false, "", &off, false);
        let status = s.status.expect("words in place of rows");
        assert_eq!(status.title, "Contacts are off");
        assert!(
            status
                .text
                .starts_with("Fernwood can keep an address book.")
        );
        assert_eq!(status.turn_on, Some(2));
        assert!(!s.search_visible);
        let h = heading(&data, &List::Account(2), 0, "", &off);
        assert_eq!(h.sub, "mara@fernwood.example");
    }

    #[test]
    fn an_account_kept_here_says_so() {
        let mut data = book();
        data.local.insert(2);
        let off = |a: &Account| a.id != 2;
        let status = shown(&data, &List::Account(2), true, "", &off, false)
            .status
            .unwrap();
        assert!(
            status
                .text
                .starts_with("Fernwood keeps its address book on this computer.")
        );
    }

    #[test]
    fn no_vips_has_its_own_empty_state() {
        let data = book();
        let s = shown(&data, &List::Vips, true, "", &everyone, false);
        assert_eq!(s.status.unwrap().title, "No VIPs yet");
        assert!(s.search_visible);
        let s = shown(&data, &List::All, true, "", &everyone, true);
        assert_eq!(
            s.status.unwrap().text,
            "Turn contacts on for an account first."
        );
        let s = shown(&data, &List::All, true, "zz", &everyone, false);
        let status = s.status.unwrap();
        assert_eq!(status.title, "No matching contacts");
        assert!(s.search_visible);
    }

    #[test]
    fn rows_leave_no_status() {
        let data = book();
        let s = shown(&data, &List::All, false, "", &everyone, false);
        assert_eq!(
            s,
            Shown {
                status: None,
                search_visible: true
            }
        );
    }

    #[test]
    fn the_sidebar_counts_groups_over_people_not_contacts() {
        let mut data = book();
        let mut priya = (*data.contacts).to_vec();
        for c in priya
            .iter_mut()
            .filter(|c| c.name.as_deref() == Some("Priya Raman"))
        {
            c.details.groups = vec!["Team".into()];
        }
        data = data_of(stored(priya), &BOTH);
        let side = sidebar(&data, &no_vip, &everyone);
        // Priya is two contacts and one person, so Team counts her once.
        let groups: Vec<(&str, usize)> = side
            .groups
            .iter()
            .map(|g| (g.title.as_str(), g.count))
            .collect();
        assert_eq!(groups, [("Family", 1), ("Team", 1)]);
        let counts: Vec<usize> = side.lists.iter().map(|l| l.count).collect();
        assert_eq!(counts, [4, 0, 0, 1, 1]);
        assert_eq!(side.lists[2].title, "From mail");
    }

    #[test]
    fn an_account_row_says_off_or_on_or_nothing() {
        let data = book();
        let side = sidebar(&data, &no_vip, &|a: &Account| a.id == 1);
        let work = &side.accounts[0];
        assert_eq!(
            (work.state, work.word.as_deref()),
            (AccountState::Holding, None)
        );
        assert_eq!(work.spoken, "Work, mara@work.example");
        assert!(work.can_turn_off);
        let fern = &side.accounts[1];
        assert_eq!(fern.state, AccountState::Off);
        assert_eq!(fern.spoken, "Fernwood, mara@fernwood.example, Off");
        assert!(!fern.can_turn_off);
        let bare = data_of(stored(Vec::new()), &BOTH);
        let side = sidebar(&bare, &no_vip, &everyone);
        assert_eq!(side.accounts[0].state, AccountState::Empty);
        assert_eq!(side.accounts[0].word.as_deref(), Some("On"));
    }

    #[test]
    fn the_turn_off_question_names_what_is_removed() {
        let q = turn_off_question("Work", false);
        assert_eq!(q.heading, "Turn Off Contacts?");
        assert!(q.body.contains("removed from this computer"));
        assert!(
            turn_off_question("Work", true)
                .body
                .contains("stay saved on this computer")
        );
        assert_eq!(q.ok, "Turn Off");
        assert_eq!(turn_on_words("Work", true), "Contacts are on for Work.");
        assert!(turn_on_words("Work", false).ends_with("is empty."));
        assert_eq!(turned_off_words("Work"), "Contacts are off for Work.");
    }

    #[test]
    fn the_placeholder_names_what_is_searched() {
        assert_eq!(placeholder(&List::All), "Search contacts");
        assert_eq!(placeholder(&List::FromMail), "Search correspondents");
    }
}
