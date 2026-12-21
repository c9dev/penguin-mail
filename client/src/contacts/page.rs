//! What a person's page says: the header, the actions, the lines under
//! Reach, Details, Notes and Mail, and the key and the remote images
//! switch. The person's own contacts are read once; the mail and key lines
//! arrive later and draw the page again. No widgets here.

use chrono::NaiveDate;
use mailrs_domain::AccountId;
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_store::address_book::{Contact, MailWith};

use super::book::Data;
use super::lists::List;
use super::people::{self, Person};
use crate::format::account_label;

/// The picture beside a name: a photo file when there is one, else the
/// initials on a color the name picks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Face {
    /// The photo's file name under the photo folder.
    pub file: Option<String>,
    pub initials: String,
    pub hue: usize,
}

impl Face {
    /// The face of `name`: the photo file when there is one, else the
    /// initials on a color the name picks.
    pub fn of(name: &str, file: Option<String>) -> Face {
        Face {
            file,
            initials: people::initials(name),
            hue: people::hue(name),
        }
    }
}

/// The icon a line wears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Building,
    Mail,
    Phone,
    Globe,
    Pin,
    Cake,
    Star,
    Note,
    Tag,
    Chat,
    Key,
    Image,
}

/// Where a line goes when pressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// Opens a web address in the browser.
    Web(String),
    /// Starts a message to this address.
    Write(String),
    /// Opens a conversation in the Mail space.
    Thread { account: AccountId, thread: String },
    /// Searches mail for these addresses.
    Search(Vec<String>),
}

/// One line of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub icon: Icon,
    pub text: String,
    pub sub: String,
    /// What a hover says, when it says more than the line.
    pub tip: Option<String>,
    pub link: Option<Link>,
}

/// A titled group of lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub title: String,
    pub lines: Vec<Line>,
}

/// The VIP button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VipAction {
    pub on: bool,
    pub title: String,
    pub tip: String,
}

/// A contact's place in the account that holds it.
pub type ContactKey = (AccountId, String);

/// What the buttons under the name do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actions {
    pub vip: VipAction,
    /// The contact Edit changes, none when the person is read only.
    pub edit: Option<ContactKey>,
    /// New Message: the account to write from, and to whom.
    pub new_message: (AccountId, String),
    /// All Their Mail: the addresses to search for.
    pub all_mail: Vec<String>,
}

/// The remote images switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switch {
    pub icon: Icon,
    pub title: String,
    pub sub: String,
    /// What a screen reader says of the switch.
    pub spoken: String,
    pub on: bool,
}

/// What the page says about this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Local {
    pub title: String,
    pub key: Line,
    pub images: Switch,
}

/// A person's page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonPage {
    pub name: String,
    pub email: String,
    pub accounts: Vec<AccountId>,
    pub face: Face,
    pub actions: Actions,
    pub hint: Option<String>,
    /// Reach, then Details, Notes and Mail, each only when it has lines.
    pub sections: Vec<Section>,
    /// The Mail lines have not arrived: ask for them.
    pub mail_pending: bool,
    /// Whether a key was looked for yet: ask when not.
    pub key_pending: bool,
    pub local: Local,
}

fn short(account: AccountId) -> String {
    account_label(account).short
}

/// A date as a list row writes it.
fn date_of(ts: i64, today: NaiveDate) -> String {
    crate::format::local(ts)
        .map(|d| crate::format::short_date(d.date_naive(), today))
        .unwrap_or_default()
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

/// The page of `person`, in `list`. `vip` says whether any of their
/// addresses is a VIP; `found` is what the mailbox holds about them and
/// `key` whether every address has an OpenPGP key here, once looked up.
pub fn person_page(
    data: &Data,
    person: &Person,
    list: &List,
    vip: bool,
    today: NaiveDate,
    found: Option<&MailWith>,
    key: Option<bool>,
) -> PersonPage {
    let contacts = &data.contacts;
    let shown = &contacts[person.shown];
    let emails = person.emails(contacts);
    let linked = people::person_link(person, contacts, &data.links).is_some();
    let read_only = person
        .members
        .iter()
        .all(|&i| contacts[i].details.read_only);
    let edit = (!read_only)
        .then(|| people::editable_members(person, contacts, &data.links))
        .and_then(|members| members.first().copied())
        .map(|i| (contacts[i].account_id, contacts[i].resource.clone()));
    let actions = Actions {
        vip: VipAction {
            on: vip,
            title: if vip {
                gettext("Remove from VIPs")
            } else {
                gettext("Add to VIPs")
            },
            tip: fill(
                &if vip {
                    gettext("{name} is in VIPs. Remove them from that list.")
                } else {
                    gettext("Add {name} to VIPs")
                },
                &[("name", &person.name)],
            ),
        },
        edit,
        new_message: (shown.account_id, person.email.clone()),
        all_mail: emails.clone(),
    };
    let mut sections = vec![reach(data, person, linked)];
    sections.retain(|s| !s.lines.is_empty());
    sections.extend(details(data, person, today));
    sections.extend(notes(data, person));
    let mail_section = found.and_then(|found| mail(found, &emails, today));
    sections.extend(mail_section);
    PersonPage {
        name: person.name.clone(),
        email: person.email.clone(),
        accounts: person.accounts.clone(),
        face: Face {
            file: shown.photo_file.clone(),
            initials: people::initials(&person.name),
            hue: people::hue(&person.name),
        },
        actions,
        hint: hint(person, contacts, list, linked),
        sections,
        mail_pending: found.is_none(),
        key_pending: key.is_none(),
        local: local(data, &emails, key.unwrap_or(false)),
    }
}

/// Organization, addresses, phones, websites and places.
fn reach(data: &Data, person: &Person, by_account: bool) -> Section {
    let contacts = &data.contacts;
    let mut lines: Vec<Line> = Vec::new();
    let mut orgs: Vec<String> = Vec::new();
    for &i in &person.members {
        if let Some(o) = contacts[i]
            .organization
            .as_deref()
            .filter(|o| !o.is_empty())
            && !orgs.iter().any(|x| x == o)
        {
            orgs.push(o.to_string());
        }
    }
    for org in orgs {
        lines.push(line(Icon::Building, &org, &gettext("Organization")));
    }
    let mut seen: Vec<String> = Vec::new();
    let mut first_email = true;
    for &i in &person.members {
        for (n, email) in contacts[i].emails.iter().enumerate() {
            let sub = if by_account {
                short(contacts[i].account_id)
            } else if first_email && n == 0 {
                gettext("Email")
            } else {
                gettext("Other email")
            };
            if seen.contains(&email.to_lowercase()) {
                continue;
            }
            seen.push(email.to_lowercase());
            lines.push(Line {
                link: Some(Link::Write(email.clone())),
                ..line(Icon::Mail, email, &sub)
            });
            first_email = false;
        }
    }
    let mut phones: Vec<String> = Vec::new();
    for &i in &person.members {
        let c = &contacts[i];
        let list: Vec<String> = if c.details.phones.is_empty() {
            c.phone.iter().cloned().collect()
        } else {
            c.details.phones.clone()
        };
        for p in list {
            if !phones.contains(&p) {
                phones.push(p);
            }
        }
    }
    for phone in phones {
        lines.push(line(Icon::Phone, &phone, &gettext("Phone")));
    }
    let mut sites: Vec<String> = Vec::new();
    let mut places: Vec<String> = Vec::new();
    for &i in &person.members {
        for u in &contacts[i].details.urls {
            if !sites.contains(u) {
                sites.push(u.clone());
            }
        }
        for a in &contacts[i].details.addresses {
            let text = a
                .iter()
                .filter(|p| !p.is_empty())
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("\n");
            if !text.is_empty() && !places.contains(&text) {
                places.push(text);
            }
        }
    }
    for site in sites {
        lines.push(Line {
            link: people::website_uri(&site).map(Link::Web),
            ..line(Icon::Globe, &site, &gettext("Website"))
        });
    }
    for place in places {
        lines.push(line(Icon::Pin, &place, &gettext("Address")));
    }
    Section {
        title: gettext("Reach"),
        lines,
    }
}

/// Birthdays, dates, custom fields and groups.
fn details(data: &Data, person: &Person, today: NaiveDate) -> Option<Section> {
    let contacts = &data.contacts;
    let mut lines: Vec<Line> = Vec::new();
    for &i in &person.members {
        let d = &contacts[i].details;
        if !d.birthday.is_empty() {
            let words = mailrs_domain::contact::birthday_label(&d.birthday, today);
            lines.push(line(Icon::Cake, &words, &gettext("Birthday")));
        }
        for f in &d.dates {
            lines.push(Line {
                tip: Some(f.label.clone()),
                ..line(
                    Icon::Star,
                    &mailrs_domain::contact::date_label(&f.value),
                    &people::humane(&f.label),
                )
            });
        }
        for f in &d.custom {
            lines.push(Line {
                tip: Some(f.label.clone()),
                ..line(Icon::Note, &f.value, &people::humane(&f.label))
            });
        }
    }
    let mut groups: Vec<String> = Vec::new();
    for &i in &person.members {
        for g in &contacts[i].details.groups {
            if !groups.contains(g) {
                groups.push(g.clone());
            }
        }
    }
    if !groups.is_empty() {
        lines.push(line(Icon::Tag, &groups.join(", "), &gettext("Groups")));
    }
    (!lines.is_empty()).then(|| Section {
        title: gettext("Details"),
        lines,
    })
}

/// The notes of every contact of the person, one after another.
fn notes(data: &Data, person: &Person) -> Option<Section> {
    let notes: Vec<&str> = person
        .members
        .iter()
        .map(|&i| data.contacts[i].details.notes.as_str())
        .filter(|n| !n.is_empty())
        .collect();
    (!notes.is_empty()).then(|| Section {
        title: gettext("Notes"),
        lines: vec![line(Icon::Note, &notes.join("\n\n"), "")],
    })
}

/// The last message and the count of conversations with the person.
fn mail(found: &MailWith, emails: &[String], today: NaiveDate) -> Option<Section> {
    let mut lines: Vec<Line> = Vec::new();
    if let Some((account, thread, subject, date)) = found.last.clone() {
        let sub = if found.last_mine {
            fill(
                &gettext("You wrote {date}. Waiting on a reply."),
                &[("date", &date_of(date, today))],
            )
        } else {
            fill(
                &gettext("Last message, {date}"),
                &[("date", &date_of(date, today))],
            )
        };
        lines.push(Line {
            link: Some(Link::Thread { account, thread }),
            ..line(Icon::Mail, &subject, &sub)
        });
    }
    if found.conversations > 1 {
        let sub = match found.last_wrote {
            Some(at) => fill(
                &gettext("You last wrote {date}"),
                &[("date", &date_of(at, today))],
            ),
            None => gettext("You have not written to them."),
        };
        lines.push(Line {
            link: Some(Link::Search(emails.to_vec())),
            ..line(
                Icon::Chat,
                &fill_plural(
                    "{count} conversation",
                    "{count} conversations",
                    found.conversations as usize,
                    &[("count", &found.conversations.to_string())],
                ),
                &sub,
            )
        });
    }
    (!lines.is_empty()).then(|| Section {
        title: gettext("Mail"),
        lines,
    })
}

/// The OpenPGP key line and the remote images switch.
fn local(data: &Data, emails: &[String], has_key: bool) -> Local {
    let about = if emails.len() == 1 {
        emails[0].clone()
    } else {
        String::new()
    };
    let sub = key_line(has_key, emails.len() == 1, &about);
    let allowed = !emails.is_empty()
        && emails
            .iter()
            .all(|e| crate::images::allowed(&data.images, Some(e)));
    Local {
        title: gettext("On this computer"),
        key: line(Icon::Key, &gettext("OpenPGP key"), &sub),
        images: images_switch(allowed),
    }
}

/// What the key line says: whether a key is here, for one address or
/// several.
pub fn key_line(known: bool, one: bool, email: &str) -> String {
    match (known, one) {
        (true, true) => fill(
            &gettext("A key for {email} is on this computer."),
            &[("email", email)],
        ),
        (true, false) => gettext("A key for these addresses is on this computer."),
        (false, true) => fill(
            &gettext("No key for {email} is on this computer."),
            &[("email", email)],
        ),
        (false, false) => gettext("No key for these addresses is on this computer."),
    }
}

/// The remote images switch, on or off.
pub fn images_switch(allowed: bool) -> Switch {
    Switch {
        icon: Icon::Image,
        title: gettext("Remote images"),
        sub: if allowed {
            gettext("Allowed for this sender.")
        } else {
            gettext("Blocked until you allow them.")
        },
        spoken: if allowed {
            gettext("Remote images, allowed for this sender")
        } else {
            gettext("Remote images, blocked until you allow them")
        },
        on: allowed,
    }
}

/// The addresses the VIP button changes, each with the name to keep it
/// under: every address that is a VIP when any is (the button removes
/// them), else the person's own address (the button adds it).
pub fn vip_toggles(
    person: &Person,
    contacts: &[Contact],
    is_vip: &dyn Fn(&str) -> bool,
) -> Vec<(String, String)> {
    let emails = person.emails(contacts);
    if emails.iter().any(|e| is_vip(e)) {
        emails
            .into_iter()
            .filter(|e| is_vip(e))
            .map(|e| (e, person.name.clone()))
            .collect()
    } else {
        vec![(person.email.clone(), person.name.clone())]
    }
}

/// The search that finds every message to or from `emails`, in the words
/// the mail search takes: All Their Mail, and a Mail line's "other
/// conversations", both run it.
pub fn mail_query(emails: &[String]) -> String {
    emails
        .iter()
        .map(|a| {
            let a = a.replace('\\', "\\\\").replace('"', "\\\"");
            format!("from:\"{a}\" OR to:\"{a}\"")
        })
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// The words above the page, naming the other accounts that hold the
/// person.
pub fn hint(person: &Person, contacts: &[Contact], list: &List, linked: bool) -> Option<String> {
    let names = |ids: &[AccountId]| {
        let words: Vec<String> = ids.iter().map(|a| short(*a)).collect();
        let refs: Vec<&str> = words.iter().map(String::as_str).collect();
        crate::protection::joined(&refs)
    };
    if linked {
        // The shown contact keeps the name; the other one keeps its own.
        let a = &contacts[person.shown];
        let b = person
            .members
            .iter()
            .find(|&&i| i != person.shown)
            .map(|&i| &contacts[i])?;
        return Some(fill(
            &gettext(
                "All contacts uses the name {name}. {account_a} still has its contact, and {account_b} still has {other}.",
            ),
            &[
                ("name", &person.name),
                ("account_a", &short(a.account_id)),
                ("account_b", &short(b.account_id)),
                ("other", b.display()),
            ],
        ));
    }
    let many = person.accounts.len() > 1;
    match list {
        List::Account(id) => {
            let others: Vec<AccountId> = contacts
                .iter()
                .filter(|c| {
                    c.account_id != *id
                        && c.emails.iter().any(|e| {
                            person
                                .emails(contacts)
                                .iter()
                                .any(|p| p.eq_ignore_ascii_case(e))
                        })
                })
                .map(|c| c.account_id)
                .collect();
            if others.is_empty() {
                None
            } else {
                Some(fill(
                    &gettext(
                        "The chip is the account. {others} has its own contact for this person, and editing here changes {account}.",
                    ),
                    &[("others", &names(&others)), ("account", &short(*id))],
                ))
            }
        }
        List::Vips if many => Some(fill(
            &gettext(
                "VIPs are people you mark, so you can open them from this list. {name} is also stored in {accounts}.",
            ),
            &[
                ("name", &person.name),
                ("accounts", &names(&person.accounts)),
            ],
        )),
        List::Vips => Some(gettext(
            "VIPs are people you mark, so you can open them from this list.",
        )),
        _ if many => Some(fill(
            &gettext("One person, stored in {accounts}. Each account keeps its own contact."),
            &[("accounts", &names(&person.accounts))],
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use mailrs_domain::contact::Field;
    use mailrs_domain::{Account, AccountState};
    use mailrs_store::address_book::Link as Joined;
    use mailrs_store::image_senders::ImageSender;

    use super::*;
    use crate::contacts::book::{Stored, Switches, build};
    use crate::format::{AccountName, set_account_labels};
    use crate::settings::Settings;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 19).unwrap()
    }

    #[test]
    fn all_their_mail_searches_every_address_both_ways() {
        let query = mail_query(&["a@x.example".into(), "b@y.example".into()]);
        assert_eq!(
            query,
            r#"from:"a@x.example" OR to:"a@x.example" OR from:"b@y.example" OR to:"b@y.example""#
        );
        assert_eq!(mail_query(&[]), "");
    }

    #[test]
    fn a_quote_or_backslash_in_an_address_cannot_end_the_term() {
        let query = mail_query(&[r#"a"b\c@x.example"#.into()]);
        assert_eq!(
            query,
            r#"from:"a\"b\\c@x.example" OR to:"a\"b\\c@x.example""#
        );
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

    fn data_of(contacts: Vec<Contact>, links: Vec<Joined>, images: Vec<ImageSender>) -> Data {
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
                links,
                correspondents: Vec::new(),
                images,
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

    fn page(data: &Data, i: usize, list: &List) -> PersonPage {
        person_page(data, &data.grouped[i], list, false, today(), None, None)
    }

    fn texts(section: &Section) -> Vec<(&str, &str)> {
        section
            .lines
            .iter()
            .map(|l| (l.text.as_str(), l.sub.as_str()))
            .collect()
    }

    fn priya() -> Vec<Contact> {
        let mut a = contact(
            1,
            "a",
            "Priya Raman",
            &["priya@fern.example", "p@home.example"],
        );
        a.organization = Some("Fernwood".into());
        a.phone = Some("+1 555 0100".into());
        a.details.urls = vec!["fern.example".into(), "not a site".into()];
        a.details.addresses = vec![[
            "1 Main St".into(),
            String::new(),
            "Springfield".into(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ]];
        let mut b = contact(2, "b", "Priya Raman", &["PRIYA@fern.example"]);
        b.organization = Some("Fernwood".into());
        b.details.phones = vec!["+1 555 0100".into(), "+1 555 0101".into()];
        vec![a, b]
    }

    #[test]
    fn reach_lists_the_organization_each_address_once_then_phones_websites_and_places() {
        let data = data_of(priya(), Vec::new(), Vec::new());
        let page = page(&data, 0, &List::All);
        let reach = &page.sections[0];
        assert_eq!(reach.title, "Reach");
        assert_eq!(
            texts(reach),
            [
                ("Fernwood", "Organization"),
                ("priya@fern.example", "Email"),
                ("p@home.example", "Other email"),
                ("+1 555 0100", "Phone"),
                ("+1 555 0101", "Phone"),
                ("fern.example", "Website"),
                ("not a site", "Website"),
                ("1 Main St\nSpringfield", "Address"),
            ]
        );
    }

    #[test]
    fn a_website_line_links_only_a_web_address() {
        let data = data_of(priya(), Vec::new(), Vec::new());
        let page = page(&data, 0, &List::All);
        let sites: Vec<&Line> = page.sections[0]
            .lines
            .iter()
            .filter(|l| l.icon == Icon::Globe)
            .collect();
        assert_eq!(
            sites[0].link,
            Some(Link::Web("https://fern.example/".into()))
        );
        assert_eq!(sites[1].link, None);
        let mail = page.sections[0]
            .lines
            .iter()
            .find(|l| l.icon == Icon::Mail)
            .unwrap();
        assert_eq!(mail.link, Some(Link::Write("priya@fern.example".into())));
    }

    #[test]
    fn a_linked_person_labels_addresses_by_account() {
        let data = data_of(
            vec![
                contact(1, "a", "Owen Mercer", &["owen.mercer@x.example"]),
                contact(2, "b", "Owen M.", &["owen@m.example"]),
            ],
            vec![Joined {
                a: (1, "a".into()),
                b: (2, "b".into()),
                shown_a: true,
            }],
            Vec::new(),
        );
        let page = page(&data, 0, &List::All);
        assert_eq!(
            texts(&page.sections[0]),
            [
                ("owen.mercer@x.example", "Work"),
                ("owen@m.example", "Fernwood")
            ]
        );
        assert_eq!(
            page.hint.as_deref(),
            Some(
                "All contacts uses the name Owen Mercer. Work still has its contact, and Fernwood still has Owen M.."
            )
        );
    }

    #[test]
    fn details_carry_the_birthday_with_an_age_and_the_custom_fields_in_humane_words() {
        let mut c = contact(1, "a", "Mara", &["mara@x.example"]);
        c.details.birthday = "1990-12-20".into();
        c.details.dates = vec![Field {
            label: "Anniversary".into(),
            value: "2015-06-01".into(),
        }];
        c.details.custom = vec![Field {
            label: "X-CUSTOMER-ID".into(),
            value: "42".into(),
        }];
        c.details.groups = vec!["Family".into(), "Team".into()];
        let data = data_of(vec![c], Vec::new(), Vec::new());
        let page = page(&data, 0, &List::All);
        let details = page.sections.iter().find(|s| s.title == "Details").unwrap();
        assert_eq!(details.lines[0].sub, "Birthday");
        assert!(
            details.lines[0].text.contains("35 years old"),
            "{}",
            details.lines[0].text
        );
        assert_eq!(details.lines[1].sub, "Anniversary");
        assert_eq!(details.lines[2].sub, "Customer ID");
        assert_eq!(details.lines[2].tip.as_deref(), Some("X-CUSTOMER-ID"));
        assert_eq!(
            (
                details.lines[3].text.as_str(),
                details.lines[3].sub.as_str()
            ),
            ("Family, Team", "Groups")
        );
    }

    #[test]
    fn notes_of_every_contact_join_with_a_blank_line() {
        let mut a = contact(1, "a", "Mara", &["mara@x.example"]);
        a.details.notes = "First.".into();
        let mut b = contact(2, "b", "Mara", &["mara@x.example"]);
        b.details.notes = "Second.".into();
        let data = data_of(vec![a, b], Vec::new(), Vec::new());
        let page = page(&data, 0, &List::All);
        let notes = page.sections.iter().find(|s| s.title == "Notes").unwrap();
        assert_eq!(notes.lines[0].text, "First.\n\nSecond.");
    }

    #[test]
    fn a_page_with_nothing_to_say_has_only_what_it_holds() {
        let data = data_of(
            vec![contact(1, "a", "Mara", &["mara@x.example"])],
            Vec::new(),
            Vec::new(),
        );
        let page = page(&data, 0, &List::All);
        let titles: Vec<&str> = page.sections.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Reach"]);
        assert!(page.mail_pending && page.key_pending);
    }

    #[test]
    fn the_last_message_says_waiting_on_a_reply_when_the_owner_wrote_last() {
        let data = data_of(
            vec![contact(1, "a", "Mara", &["mara@x.example"])],
            Vec::new(),
            Vec::new(),
        );
        let at = chrono::NaiveDate::from_ymd_opt(2026, 12, 18)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_local_timezone(chrono::Local)
            .unwrap()
            .timestamp_millis();
        let found = MailWith {
            last: Some((1, "t1".into(), "Lunch?".into(), at)),
            last_mine: true,
            conversations: 1,
            last_wrote: Some(at),
        };
        let page = person_page(
            &data,
            &data.grouped[0],
            &List::All,
            false,
            today(),
            Some(&found),
            Some(false),
        );
        let mail = page.sections.iter().find(|s| s.title == "Mail").unwrap();
        assert_eq!(mail.lines.len(), 1);
        assert!(
            mail.lines[0].sub.starts_with("You wrote "),
            "{}",
            mail.lines[0].sub
        );
        assert!(mail.lines[0].sub.ends_with(". Waiting on a reply."));
        assert_eq!(
            mail.lines[0].link,
            Some(Link::Thread {
                account: 1,
                thread: "t1".into()
            })
        );
        assert!(!page.mail_pending && !page.key_pending);
    }

    #[test]
    fn a_second_conversation_offers_the_count_and_the_search() {
        let data = data_of(
            vec![contact(1, "a", "Mara", &["mara@x.example"])],
            Vec::new(),
            Vec::new(),
        );
        let found = MailWith {
            last: None,
            last_mine: false,
            conversations: 3,
            last_wrote: None,
        };
        let page = person_page(
            &data,
            &data.grouped[0],
            &List::All,
            false,
            today(),
            Some(&found),
            None,
        );
        let mail = page.sections.iter().find(|s| s.title == "Mail").unwrap();
        assert_eq!(mail.lines[0].text, "3 conversations");
        assert_eq!(mail.lines[0].sub, "You have not written to them.");
        assert_eq!(
            mail.lines[0].link,
            Some(Link::Search(vec!["mara@x.example".into()]))
        );
    }

    #[test]
    fn the_vip_button_removes_every_vip_address_of_the_person() {
        let data = data_of(priya(), Vec::new(), Vec::new());
        let person = &data.grouped[0];
        let both = |e: &str| e == "p@home.example" || e == "priya@fern.example";
        assert_eq!(
            vip_toggles(person, &data.contacts, &both),
            [
                ("priya@fern.example".to_string(), "Priya Raman".to_string()),
                ("p@home.example".to_string(), "Priya Raman".to_string())
            ]
        );
    }

    #[test]
    fn the_vip_button_adds_the_shown_address() {
        let data = data_of(priya(), Vec::new(), Vec::new());
        let person = &data.grouped[0];
        assert_eq!(
            vip_toggles(person, &data.contacts, &|_| false),
            [("priya@fern.example".to_string(), "Priya Raman".to_string())]
        );
        let page = person_page(&data, person, &List::All, true, today(), None, None);
        assert_eq!(page.actions.vip.title, "Remove from VIPs");
        assert_eq!(
            page.actions.vip.tip,
            "Priya Raman is in VIPs. Remove them from that list."
        );
    }

    #[test]
    fn the_hint_names_the_other_accounts() {
        let data = data_of(priya(), Vec::new(), Vec::new());
        let all = page(&data, 0, &List::All);
        assert_eq!(
            all.hint.as_deref(),
            Some("One person, stored in Work and Fernwood. Each account keeps its own contact.")
        );
        let account = page(&data, 0, &List::Account(1));
        assert!(
            account
                .hint
                .unwrap()
                .starts_with("The chip is the account. Fernwood has its own contact")
        );
        let vips = page(&data, 0, &List::Vips);
        assert!(vips.hint.unwrap().starts_with("VIPs are people you mark"));
    }

    #[test]
    fn the_key_line_says_which_address() {
        assert_eq!(
            key_line(true, true, "a@x.example"),
            "A key for a@x.example is on this computer."
        );
        assert_eq!(
            key_line(false, false, ""),
            "No key for these addresses is on this computer."
        );
    }

    #[test]
    fn the_images_line_says_allowed_or_blocked() {
        let allowed = vec![ImageSender {
            sender: "priya@fern.example".into(),
            whole_domain: false,
            allowed_at: 0,
        }];
        let data = data_of(priya(), Vec::new(), allowed);
        let page = page(&data, 0, &List::All);
        // One of the person's two addresses is not allowed.
        assert!(!page.local.images.on);
        assert_eq!(page.local.images.sub, "Blocked until you allow them.");
        assert_eq!(page.local.title, "On this computer");
        assert_eq!(
            images_switch(true).spoken,
            "Remote images, allowed for this sender"
        );
    }

    #[test]
    fn a_read_only_person_offers_no_edit() {
        let mut c = contact(1, "a", "Holiday", &["h@x.example"]);
        c.details.read_only = true;
        let data = data_of(vec![c], Vec::new(), Vec::new());
        assert_eq!(page(&data, 0, &List::All).actions.edit, None);
        let data = data_of(priya(), Vec::new(), Vec::new());
        assert_eq!(
            page(&data, 0, &List::All).actions.edit,
            Some((1, "a".to_string()))
        );
    }
}
