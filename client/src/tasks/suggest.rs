//! What a message suggests as a task: its name, a date when the message
//! holds one, and whether a reply should finish it.

use chrono::NaiveDate;
use mailrs_domain::booking::{Booking, Kind};
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{Address, MessageMeta};

use crate::booking_words::money_text;
use crate::calendar_words::full_date_words;

/// The fields of the New Task popover, filled from a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggested {
    pub title: String,
    pub due: Option<NaiveDate>,
    /// Where the date came from, said under the date.
    pub why: Option<String>,
    /// Tick the task when a reply goes out. Off for a bill and other
    /// automatic mail, which nobody answers.
    pub done_on_reply: bool,
}

/// The message's subject without the "Re:" and "Fwd:" mail clients add.
pub fn plain_subject(subject: &str) -> String {
    let mut rest = subject.trim();
    loop {
        let lower = rest.to_lowercase();
        let cut = ["re:", "fwd:", "fw:", "aw:", "wg:", "res:", "enc:", "sv:"]
            .iter()
            .find(|prefix| lower.starts_with(**prefix))
            .map(|prefix| prefix.len());
        match cut {
            Some(len) => rest = rest[len..].trim_start(),
            None => break,
        }
    }
    rest.to_string()
}

/// Mail a program wrote, which no person is waiting for an answer to.
fn automatic(message: &MessageMeta) -> bool {
    let Some(from) = &message.from else {
        return false;
    };
    message.list_unsubscribe.is_some() || automatic_address(from)
}

fn automatic_address(from: &Address) -> bool {
    let local = from
        .email
        .split('@')
        .next()
        .unwrap_or_default()
        .to_lowercase();
    [
        "noreply",
        "no-reply",
        "donotreply",
        "do-not-reply",
        "notification",
        "mailer-daemon",
        "newsletter",
    ]
    .iter()
    .any(|word| local.contains(word))
}

/// The task a message suggests. A bill is "Pay {sender}, {amount}", due on
/// the bill's date; a deadline is its own words and date; any other mail is
/// its subject, with no date.
pub fn from_message(message: &MessageMeta, booking: Option<&Booking>) -> Suggested {
    let dated = |zoned: &mailrs_domain::booking::Zoned| zoned.day().and_then(|d| d.date());
    match booking.map(|b| &b.kind) {
        Some(Kind::Bill(bill)) if !bill.paid => {
            let due = bill.due.as_ref().and_then(dated);
            let title = match &bill.amount {
                Some(amount) => fill(
                    &gettext("Pay {sender}, {amount}"),
                    &[("sender", &bill.biller), ("amount", &money_text(amount))],
                ),
                None => fill(&gettext("Pay {sender}"), &[("sender", &bill.biller)]),
            };
            return Suggested {
                title,
                due,
                why: due.map(|d| {
                    fill(
                        &gettext("{date} is the date on the bill."),
                        &[("date", &full_date_words(d))],
                    )
                }),
                done_on_reply: false,
            };
        }
        Some(Kind::Deadline(deadline)) => {
            let due = dated(&deadline.due);
            return Suggested {
                title: deadline.what.clone(),
                due,
                why: due.map(|d| {
                    fill(
                        &gettext("{date} is the deadline in the message."),
                        &[("date", &full_date_words(d))],
                    )
                }),
                done_on_reply: false,
            };
        }
        _ => {}
    }
    let subject = plain_subject(&message.subject);
    Suggested {
        title: if subject.is_empty() {
            gettext("(no subject)")
        } else {
            subject
        },
        due: None,
        why: None,
        done_on_reply: booking.is_none() && !automatic(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::booking::{
        Bill, Deadline, Key, Links, Money, Source, State, Tag, Written, Zoned,
    };

    fn message(subject: &str, from: &str) -> MessageMeta {
        MessageMeta {
            account_id: 1,
            id: "m1".into(),
            thread_id: "t1".into(),
            rfc822_msgid: None,
            from: Some(Address {
                name: None,
                email: from.into(),
            }),
            to: Vec::new(),
            cc: Vec::new(),
            subject: subject.into(),
            date: 0,
            snippet: String::new(),
            size: 0,
            has_attachments: false,
            held: Default::default(),
            roles: Vec::new(),
            list_unsubscribe: None,
            one_click: false,
        }
    }

    fn zoned(text: &str) -> Zoned {
        let written: Written = mailrs_domain::booking::time::parse(text).expect("an ISO time");
        Zoned::new(written, None)
    }

    fn booking(kind: Kind) -> Booking {
        Booking {
            key: Key {
                tag: Tag::Bill,
                sender: "example.org".into(),
                reference: "R".into(),
            },
            kind,
            state: State::Confirmed,
            source: Source::Markup,
            verified: false,
            version_at: 0,
            links: Links::default(),
            before: Vec::new(),
        }
    }

    #[test]
    fn a_bill_is_pay_the_sender_with_the_amount_due_on_the_bills_date() {
        let bill = booking(Kind::Bill(Bill {
            biller: "Northwind Energy".into(),
            amount: Money::parse("84.20", "EUR"),
            due: Some(zoned("2026-12-11")),
            paid: false,
        }));
        let found = from_message(
            &message("Your November bill", "billing@northwind.example"),
            Some(&bill),
        );
        assert_eq!(found.title, "Pay Northwind Energy, €84.20");
        assert_eq!(found.due, NaiveDate::from_ymd_opt(2026, 12, 11));
        assert!(found.why.unwrap().ends_with("is the date on the bill."));
        assert!(!found.done_on_reply);
    }

    #[test]
    fn a_bill_already_paid_asks_for_no_payment() {
        let bill = booking(Kind::Bill(Bill {
            biller: "Northwind Energy".into(),
            amount: Money::parse("84.20", "EUR"),
            due: Some(zoned("2026-12-11")),
            paid: true,
        }));
        let found = from_message(
            &message("Payment received", "billing@northwind.example"),
            Some(&bill),
        );
        assert_eq!(
            (found.title.as_str(), found.due),
            ("Payment received", None)
        );
    }

    #[test]
    fn a_deadline_keeps_its_own_words_and_date() {
        let deadline = booking(Kind::Deadline(Deadline {
            sender: "Harbor Lane".into(),
            what: "Return the signed lease".into(),
            due: zoned("2026-12-04"),
        }));
        let found = from_message(&message("Lease", "a@harborlane.example"), Some(&deadline));
        assert_eq!(found.title, "Return the signed lease");
        assert_eq!(found.due, NaiveDate::from_ymd_opt(2026, 12, 4));
    }

    #[test]
    fn other_mail_is_its_subject_with_no_date_and_a_reply_finishes_it() {
        let found = from_message(
            &message("Re: Fwd: Budget for the offsite", "rita@example.org"),
            None,
        );
        assert_eq!(found.title, "Budget for the offsite");
        assert_eq!((found.due, found.why), (None, None));
        assert!(found.done_on_reply);
    }

    #[test]
    fn automatic_mail_does_not_finish_on_a_reply() {
        assert!(!from_message(&message("Receipt", "no-reply@shop.example"), None).done_on_reply);
        let mut list = message("Weekly news", "news@example.org");
        list.list_unsubscribe = Some("<mailto:x@example.org>".into());
        assert!(!from_message(&list, None).done_on_reply);
    }

    #[test]
    fn an_empty_subject_still_gives_a_name() {
        assert_eq!(
            from_message(&message("Re:", "a@example.org"), None).title,
            "(no subject)"
        );
    }
}
