//! The senders of the thread on screen, judged: what to ask the store and
//! what each message's warning says. The rules are `sender_doubt`'s.

use std::collections::HashMap;

use mailrs_domain::alike::Domain;
use mailrs_domain::{AccountId, EpochMillis};
use mailrs_store::sender_facts::{self, Asked, recent_address};
use rusqlite::Connection;

use crate::sender_doubt::{Doubt, Known, Sender, judge};

/// What the rules need of one received message on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Received {
    pub message_id: String,
    pub name: Option<String>,
    /// As the message writes it.
    pub email: String,
    pub date: EpochMillis,
    pub list: bool,
    pub forwarded: bool,
    /// Whether the list and forwarding headers were read at all. A body
    /// kept from before they were cannot say its check failed for no
    /// harmless reason.
    pub headers_read: bool,
}

/// One message's warning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warned {
    /// The sender's address as the message writes it.
    pub address: String,
    /// The sender's name, or the address when there is none.
    pub name: String,
    pub doubt: Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    /// Reads like `domain`, where the person writes to `known`.
    Lookalike {
        domain: String,
        known: String,
    },
    /// Reads like the domain of one of the person's own addresses.
    OwnDomain {
        domain: String,
    },
    Unconfirmed,
    KnownName {
        known: String,
        first_message: Option<bool>,
    },
}

/// What the store says of the messages on screen.
#[derive(Debug, Default)]
pub struct Judged {
    /// The warnings, by message id.
    pub warnings: HashMap<String, Warned>,
    /// The senders are being counted, so a warning may be missing.
    pub counting: bool,
}

/// The warnings for `received`, by message id. `own` is every address of
/// every account and every address they send as.
pub fn of_thread(
    conn: &Connection,
    account_id: AccountId,
    own: &[String],
    received: &[Received],
) -> mailrs_store::Result<HashMap<String, Warned>> {
    let emails: Vec<String> = received
        .iter()
        .map(|one| one.email.trim().to_string())
        .collect();
    let asked: Vec<Asked<'_>> = received
        .iter()
        .zip(&emails)
        .map(|(one, email)| Asked {
            message_id: &one.message_id,
            email,
            name: one.name.as_deref(),
            date: one.date,
        })
        .collect();
    let facts = sender_facts::of_thread(conn, account_id, &asked)?;
    let own_domains: Vec<Domain> = own.iter().filter_map(|a| Domain::of(a)).collect();
    let mut warnings = HashMap::new();
    for ((one, email), facts) in received.iter().zip(&emails).zip(&facts) {
        let imitable: Vec<Domain> = facts
            .imitable
            .iter()
            .filter_map(|d| Domain::of(d))
            .collect();
        let namesakes: Vec<&str> = facts.namesakes.iter().map(String::as_str).collect();
        let sender = Sender {
            email,
            name: one.name.as_deref().unwrap_or_default(),
            date: one.date,
            trusted: facts.trusted || own.iter().any(|a| a.eq_ignore_ascii_case(email)),
            dmarc: facts
                .security
                .and_then(|security| security.dmarc)
                .filter(|_| one.headers_read),
            list: one.list,
            forwarded: one.forwarded,
            first_seen: facts.first_seen,
        };
        let known = Known {
            own: &own_domains,
            imitable: &imitable,
            domain_known: facts.domain_known,
            domain_written: facts.domain_written,
            namesakes: &namesakes,
            whole_history: facts.whole_history,
        };
        let doubt = match judge(&sender, &known) {
            None => continue,
            Some(Doubt::Lookalike { known, own: true }) => Warning::OwnDomain { domain: known },
            Some(Doubt::Lookalike { known, own: false }) => Warning::Lookalike {
                known: recent_address(conn, &known)?.unwrap_or_else(|| known.clone()),
                domain: known,
            },
            Some(Doubt::Unconfirmed) => Warning::Unconfirmed,
            Some(Doubt::KnownName {
                known,
                first_message,
            }) => Warning::KnownName {
                known,
                first_message,
            },
        };
        warnings.insert(
            one.message_id.clone(),
            Warned {
                address: one.email.clone(),
                name: one
                    .name
                    .clone()
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| one.email.clone()),
                doubt,
            },
        );
    }
    Ok(warnings)
}

#[cfg(test)]
mod tests {
    use mailrs_domain::security::Security;
    use mailrs_domain::{Address, MessageMeta};
    use mailrs_gmail::labels::{self as gmail, set_label_ids};
    use mailrs_store::{accounts, bodies, contacts, messages, open_in_memory};

    use super::*;

    fn put(conn: &Connection, id: &str, from: &str, to: &[&str], label: &str) {
        let address = |email: &str| Address {
            name: None,
            email: email.into(),
        };
        let mut meta = MessageMeta {
            account_id: 1,
            id: id.into(),
            thread_id: id.into(),
            rfc822_msgid: None,
            from: Some(address(from)),
            to: to.iter().map(|a| address(a)).collect(),
            cc: Vec::new(),
            subject: "Hello".into(),
            date: 10,
            snippet: String::new(),
            size: 10,
            has_attachments: false,
            held: Default::default(),
            roles: vec![],
            list_unsubscribe: None,
            one_click: false,
        };
        set_label_ids(&mut meta, &[label.into()]);
        let upsert = messages::Change::Upsert {
            meta: Box::new(meta),
            generation: 1,
        };
        messages::apply(conn, 1, &[upsert]).unwrap();
    }

    fn received(id: &str, email: &str) -> Received {
        Received {
            message_id: id.into(),
            name: Some("Alder Bank".into()),
            email: email.into(),
            date: 100,
            list: false,
            forwarded: false,
            headers_read: true,
        }
    }

    fn store() -> Connection {
        let conn = open_in_memory().unwrap();
        accounts::insert_account(&conn, "dana@own.example", 0).unwrap();
        let sent = mailrs_domain::RemoteMailbox {
            id: gmail::SENT.into(),
            name: "Sent".into(),
            kind: mailrs_domain::MailboxKind::System,
            role: Some(mailrs_domain::Role::Sent),
            color: None,
            hidden: false,
        };
        mailrs_store::mailboxes::upsert(&conn, 1, &sent).unwrap();
        conn
    }

    #[test]
    fn a_thread_is_judged_from_what_the_store_holds() {
        let conn = store();
        put(&conn, "in", "Orders@HarborBooks.example", &[], gmail::INBOX);
        put(
            &conn,
            "out",
            "dana@own.example",
            &["orders@harborbooks.example"],
            gmail::SENT,
        );
        put(
            &conn,
            "fake",
            "orders@harb0rbooks.example",
            &[],
            gmail::INBOX,
        );
        put(
            &conn,
            "bank",
            "security@alderbank.example",
            &[],
            gmail::INBOX,
        );
        contacts::catch_up(&conn).unwrap();
        bodies::set_security(
            &conn,
            1,
            "bank",
            Security {
                dmarc: Some(false),
                ..Security::default()
            },
        )
        .unwrap();
        let own = ["dana@own.example".to_string()];
        let warnings = of_thread(
            &conn,
            1,
            &own,
            &[
                received("in", "Orders@HarborBooks.example"),
                received("fake", "orders@harb0rbooks.example"),
                received("bank", "security@alderbank.example"),
            ],
        )
        .unwrap();
        assert!(!warnings.contains_key("in"));
        assert_eq!(
            warnings["fake"].doubt,
            Warning::Lookalike {
                domain: "harborbooks.example".into(),
                known: "Orders@HarborBooks.example".into(),
            }
        );
        assert_eq!(warnings["bank"].doubt, Warning::Unconfirmed);

        // Saying one address is known leaves the rest of its domain warned.
        mailrs_store::known_senders::add(&conn, "orders@harb0rbooks.example", 1).unwrap();
        let both = of_thread(
            &conn,
            1,
            &own,
            &[
                received("fake", "orders@harb0rbooks.example"),
                received("other", "billing@harb0rbooks.example"),
            ],
        )
        .unwrap();
        assert!(!both.contains_key("fake"));
        assert!(matches!(both["other"].doubt, Warning::Lookalike { .. }));

        // A body kept from before the headers were read says nothing.
        let old = Received {
            headers_read: false,
            ..received("bank", "security@alderbank.example")
        };
        assert!(of_thread(&conn, 1, &own, &[old]).unwrap().is_empty());
    }

    /// From the store to what the page draws, for the two rules that read
    /// more of it than one address.
    #[test]
    fn a_known_name_and_an_own_domain_reach_the_drawn_note() {
        let conn = store();
        put(&conn, "old", "rita@example.org", &[], gmail::INBOX);
        put(
            &conn,
            "out",
            "dana@own.example",
            &["rita@example.org"],
            gmail::SENT,
        );
        conn.execute(
            "UPDATE messages SET from_name = 'Rita Alves' WHERE id = 'old'",
            [],
        )
        .unwrap();
        contacts::catch_up(&conn).unwrap();
        let own = ["dana@own.example".to_string()];
        let rita = Received {
            name: Some("Rita Alves".into()),
            date: 2_000_000_000_000,
            ..received("new", "rita.office@mailbox.org")
        };
        let ceo = received("ceo", "boss@0wn.example");
        let warnings = of_thread(&conn, 1, &own, &[rita, ceo]).unwrap();
        let drawn = |id: &str| {
            let mut html = String::new();
            let note = crate::render::sender::Note {
                warned: &warnings[id],
                known: false,
                bare: false,
            };
            crate::render::sender::note(&mut html, id, note, false);
            html
        };
        // The account keeps a window, so nothing is said of a first message.
        assert!(drawn("new").contains("This may not be the <bdi>Rita Alves</bdi> you know"));
        assert!(drawn("new").contains("This came from "));
        assert!(drawn("new").contains("rita@example.org"));
        assert!(drawn("ceo").contains("Your own address ends in @"));
        // Cyrillic capital Ve, which lower-cases into a letter nobody mistakes.
        put(&conn, "bin", "x@bank.example", &[], gmail::INBOX);
        put(
            &conn,
            "tobank",
            "dana@own.example",
            &["x@bank.example"],
            gmail::SENT,
        );
        contacts::catch_up(&conn).unwrap();
        let capital = received("cap", "x@\u{0412}ank.example");
        let warnings = of_thread(&conn, 1, &own, &[capital]).unwrap();
        assert!(matches!(warnings["cap"].doubt, Warning::Lookalike { .. }));
    }
}
