//! Automatic Reply: what an account's server answers new mail with, and the
//! days it runs between. The window asks `load`, shows the form, and hands
//! what the person typed back to `save`; the words, the defaults and the
//! rules for the dates are here, so every window says the same things.

use std::sync::Arc;

use chrono::{Local, NaiveDate, TimeZone};
use mailrs_domain::translate::{fill, gettext, with_reason};
use mailrs_domain::{Account, MailRoute, Provider};
use mailrs_sync::{AutomaticReply, Missing, Offers, Permitted};

use crate::core::Core;

/// What a window shows once it asked for the reply.
#[derive(Debug, Clone, PartialEq)]
pub enum Loaded {
    /// Gmail keeps the reply of an account read over IMAP on gmail.com.
    Elsewhere {
        line: String,
        link: &'static str,
        label: String,
    },
    /// The account is not syncing yet.
    NotSyncing(String),
    /// The server says Penguin Mail may not change its settings.
    NeedsPermission { heading: String, body: String },
    /// The server could not say, in the server's words.
    Problem { heading: String, line: String },
    Form(Box<ReplyForm>),
}

/// The form as it opens.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplyForm {
    /// The reply as the server keeps it, which a save starts from.
    pub base: AutomaticReply,
    pub enabled: bool,
    pub away_line: String,
    pub dated: bool,
    /// "YYYY-MM-DD", today and a week from today when none is set.
    pub first: String,
    pub last: String,
    pub subject: String,
    pub body: String,
    pub contacts_only: bool,
    /// Outlook keeps a reply's text but not its subject.
    pub shows_subject: bool,
    pub shows_contacts_only: bool,
    pub message_note: Option<String>,
    pub placeholder: String,
}

/// What the person typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typed {
    pub enabled: bool,
    pub dated: bool,
    pub first: String,
    pub last: String,
    pub subject: String,
    pub body: String,
    pub contacts_only: bool,
}

/// How a save ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    Done(String),
    NeedsPermission(String),
    Failed(String),
}

/// Who answers while the person is away. An IMAP account with no provider
/// name has only "IMAP" to call its server, which reads badly as a subject.
pub fn away_subtitle(provider_name: &str) -> String {
    let who = if provider_name == Provider::Imap.name() {
        gettext("Your mail server")
    } else {
        provider_name.to_string()
    };
    fill(
        &gettext("{provider} answers new mail while you are away, even when this computer is off"),
        &[("provider", &who)],
    )
}

/// The subject a save sends: what was typed when the row shows, and what
/// the reply already held when it does not, so a hidden row never blanks it.
pub fn subject_to_save(shown: bool, typed: &str, kept: &str) -> String {
    if shown { typed.to_string() } else { kept.to_string() }
}

fn day_text(day: NaiveDate) -> String {
    day.format("%Y-%m-%d").to_string()
}

fn local_day(millis: i64) -> Option<NaiveDate> {
    Local.timestamp_millis_opt(millis).single().map(|t| t.date_naive())
}

/// Local midnight at the start of `day`, in epoch milliseconds.
fn midnight(day: NaiveDate) -> i64 {
    day.and_hms_opt(0, 0, 0)
        .and_then(|t| Local.from_local_datetime(&t).earliest())
        .map(|t| t.timestamp_millis())
        .unwrap_or_default()
}

/// The form for `reply`, with today's date for the days it has none for.
pub fn form(reply: &AutomaticReply, offers: Offers, provider_name: &str, today: NaiveDate) -> ReplyForm {
    let first = reply.first_day.and_then(local_day).unwrap_or(today);
    let last = reply
        .last_day
        .and_then(local_day)
        .unwrap_or_else(|| today + chrono::Days::new(6));
    ReplyForm {
        base: reply.clone(),
        enabled: reply.enabled,
        away_line: away_subtitle(provider_name),
        dated: reply.first_day.is_some() || reply.last_day.is_some(),
        first: day_text(first),
        last: day_text(last),
        subject: reply.subject.clone(),
        body: reply.body.clone(),
        contacts_only: reply.contacts_only,
        shows_subject: offers.auto_reply_subject,
        shows_contacts_only: offers.auto_reply_contacts_only,
        message_note: (!offers.auto_reply_subject)
            .then(|| gettext("The same reply goes to people inside and outside your organization.")),
        placeholder: gettext("The reply people get while you are away"),
    }
}

/// `form.base` with what was typed. Keeps the settings the form does not
/// show, and never ends before it starts.
pub fn reply(form: &ReplyForm, typed: &Typed) -> AutomaticReply {
    let parse = |text: &str, fallback: NaiveDate| {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap_or(fallback)
    };
    let today = Local::now().date_naive();
    let first = midnight(parse(&typed.first, today));
    let last = midnight(parse(&typed.last, today)).max(first);
    AutomaticReply {
        enabled: typed.enabled,
        subject: subject_to_save(form.shows_subject, typed.subject.trim(), &form.base.subject),
        body: typed.body.trim_end().to_string(),
        contacts_only: if form.shows_contacts_only {
            typed.contacts_only
        } else {
            form.base.contacts_only
        },
        first_day: typed.dated.then_some(first),
        last_day: typed.dated.then_some(last),
        ..form.base.clone()
    }
}

/// Asks the account's server for its reply.
pub async fn load(core: &Core, account: &Account, route: Option<MailRoute>) -> Loaded {
    if account.provider == Provider::Gmail && route == Some(MailRoute::Imap) {
        return Loaded::Elsewhere {
            line: crate::offered::reason_on(account, MailRoute::Imap, Missing::AutoReply, None),
            link: crate::offered::SETTINGS_LINK,
            label: crate::offered::settings_link_label(),
        };
    }
    let Some(running) = core.account(account.id) else {
        return Loaded::NotSyncing(gettext("This account is not syncing yet."));
    };
    let offers = crate::offered::offers_for(Some(running.services()));
    let settings = core.gmail_settings();
    let id = account.id;
    let loaded = core
        .call({
            let settings = Arc::clone(&settings);
            async move { settings.automatic_reply(id).await }
        })
        .await;
    match loaded {
        Ok(Permitted::Done(reply)) => Loaded::Form(Box::new(form(
            &reply,
            offers,
            account.provider_name(),
            Local::now().date_naive(),
        ))),
        Ok(Permitted::NeedsPermission) => Loaded::NeedsPermission {
            heading: gettext("Allow Automatic Replies"),
            body: crate::permission::settings_needed(account.provider),
        },
        Err(err) => Loaded::Problem {
            heading: gettext("Could Not Load the Automatic Reply"),
            line: err.to_string(),
        },
    }
}

/// Stores `wanted` on the account's server.
pub async fn save(core: &Core, account: &Account, wanted: AutomaticReply) -> Saved {
    let (settings, id, enabled) = (core.gmail_settings(), account.id, wanted.enabled);
    let stored = core
        .call(async move { settings.set_automatic_reply(id, &wanted).await })
        .await;
    match stored {
        Ok(Permitted::Done(())) => Saved::Done(if enabled {
            gettext("Automatic reply is on")
        } else {
            gettext("Automatic reply is off")
        }),
        Ok(Permitted::NeedsPermission) => {
            Saved::NeedsPermission(crate::permission::settings_needed(account.provider))
        }
        Err(err) => Saved::Failed(with_reason(&gettext("Could not save: {reason}"), &err, &[])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn typed() -> Typed {
        Typed {
            enabled: true,
            dated: true,
            first: "2026-03-10".into(),
            last: "2026-03-12".into(),
            subject: "  Away  ".into(),
            body: "Back soon.\n\n".into(),
            contacts_only: true,
            }
    }

    #[test]
    fn the_subtitle_names_the_provider_that_answers() {
        assert!(away_subtitle("Gmail").starts_with("Gmail answers new mail"));
    }

    #[test]
    fn an_imap_account_with_no_provider_name_says_its_mail_server_answers() {
        assert!(away_subtitle(Provider::Imap.name()).starts_with("Your mail server answers"));
    }

    #[test]
    fn a_hidden_subject_row_leaves_the_subject_as_it_was() {
        assert_eq!(subject_to_save(false, "typed", "kept"), "kept");
        assert_eq!(subject_to_save(true, "typed", "kept"), "typed");
    }

    #[test]
    fn the_dates_default_to_today_and_six_days_on() {
        let f = form(&AutomaticReply::default(), Offers::EVERYTHING, "Gmail", day(2026, 3, 10));
        assert!(!f.dated);
        assert_eq!((f.first.as_str(), f.last.as_str()), ("2026-03-10", "2026-03-16"));
    }

    #[test]
    fn a_last_day_before_the_first_moves_to_it() {
        let f = form(&AutomaticReply::default(), Offers::EVERYTHING, "Gmail", day(2026, 3, 10));
        let mut t = typed();
        t.first = "2026-03-12".into();
        t.last = "2026-03-10".into();
        let saved = reply(&f, &t);
        assert_eq!(saved.first_day, saved.last_day);
        assert!(saved.first_day.is_some());
    }

    #[test]
    fn undated_leaves_no_days_and_text_is_trimmed() {
        let f = form(&AutomaticReply::default(), Offers::EVERYTHING, "Gmail", day(2026, 3, 10));
        let mut t = typed();
        t.dated = false;
        let saved = reply(&f, &t);
        assert_eq!((saved.first_day, saved.last_day), (None, None));
        assert_eq!(saved.subject, "Away");
        assert_eq!(saved.body, "Back soon.");
    }

    #[test]
    fn outlook_keeps_no_subject_and_says_so() {
        let offers = Offers {
            auto_reply_subject: false,
            auto_reply_contacts_only: false,
            ..Offers::EVERYTHING
        };
        let base = AutomaticReply {
            subject: "Kept".into(),
            contacts_only: false,
            ..AutomaticReply::default()
        };
        let f = form(&base, offers, "Outlook", day(2026, 3, 10));
        assert!(!f.shows_subject && f.message_note.is_some());
        let saved = reply(&f, &typed());
        assert_eq!(saved.subject, "Kept", "a hidden row never blanks the subject");
        assert!(!saved.contacts_only, "a hidden row leaves the setting as read");
    }

    #[test]
    fn a_stored_day_comes_back_as_the_same_local_day() {
        let f = form(&AutomaticReply::default(), Offers::EVERYTHING, "Gmail", day(2026, 3, 10));
        let saved = reply(&f, &typed());
        let again = form(&saved, Offers::EVERYTHING, "Gmail", day(2030, 1, 1));
        assert!(again.dated);
        assert_eq!((again.first.as_str(), again.last.as_str()), ("2026-03-10", "2026-03-12"));
    }
}
