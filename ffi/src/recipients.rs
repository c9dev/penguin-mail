//! Recipients as Swift asks for them: what typed text makes of itself, the
//! people to suggest while it is typed, and where a chip may be moved.
//!
//! The rules are `client`'s (`chips`, `contacts`); this holds the list of
//! people the suggestions come from and keeps it fresh. The list is read
//! once and again after a message goes out, since the person just wrote
//! to someone, as the GTK app's `contacts_stale` does.

use std::rc::Rc;

use mailrs_client::chips::{self, Field};
use mailrs_client::contacts::{SHOWN, cue, suggest};
use mailrs_client::format::account_labels;
use mailrs_store::contacts::Suggestion;

use crate::compose::accounts;
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// One of a message's address fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RecipientField {
    To,
    Cc,
    Bcc,
}

impl From<RecipientField> for Field {
    fn from(field: RecipientField) -> Field {
        match field {
            RecipientField::To => Field::To,
            RecipientField::Cc => Field::Cc,
            RecipientField::Bcc => Field::Bcc,
        }
    }
}

impl From<Field> for RecipientField {
    fn from(field: Field) -> RecipientField {
        match field {
            Field::To => RecipientField::To,
            Field::Cc => RecipientField::Cc,
            Field::Bcc => RecipientField::Bcc,
        }
    }
}

/// One recipient as a field draws it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChipData {
    /// The recipient as the draft keeps it: `Name <address>` or the
    /// address alone.
    pub text: String,
    pub shown: String,
    pub email: String,
    /// False for an address the message cannot go to: drawn in red.
    pub valid: bool,
    pub spoken: String,
}

impl From<chips::Chip> for ChipData {
    fn from(chip: chips::Chip) -> ChipData {
        ChipData {
            text: chip.text,
            shown: chip.shown,
            email: chip.email,
            valid: chip.valid,
            spoken: chip.spoken,
        }
    }
}

/// Where a chip may be moved, with the words of the menu item.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MoveData {
    pub field: RecipientField,
    pub title: String,
}

/// A person the field offers while it is typed in.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RecipientSuggestion {
    /// What picking it puts in the field: `Name <address>`.
    pub text: String,
    pub name: Option<String>,
    pub email: String,
    /// Which accounts hold the person, in words, or that only mail did.
    pub cue: String,
    /// The cue as a screen reader adds it to the name and address.
    pub spoken: String,
    /// The accounts to draw a color dot for.
    pub accounts: Vec<i64>,
}

/// The offer to save the people a message went to, whom the sending
/// account's address book lacks.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SaveOfferData {
    pub account: i64,
    /// The question: "Save Nina New to contacts in Fastmail?"
    pub title: String,
    /// The people, one `Name <address>` each.
    pub people: Vec<String>,
}

/// How an offer went away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum OfferEndData {
    /// The person pressed Save.
    Saved,
    /// The person closed it: those people are not offered again.
    Closed,
    /// Nobody answered in time: they are asked again next time.
    TimedOut,
}

/// What pressing Save did.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SavedData {
    /// What to say: who was saved, who could not be, or what permission
    /// is missing.
    pub line: String,
    /// Whether anyone was saved.
    pub saved: bool,
}

/// How long an offer stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct OfferTimes {
    pub stay: u32,
    /// How much longer after the pointer or the focus leaves it.
    pub after_reading: u32,
}

/// What each account is called, short and full.
pub(crate) fn labels(
    accounts: &[mailrs_domain::Account],
    settings: &mailrs_client::settings::Settings,
) -> std::collections::HashMap<i64, mailrs_client::format::AccountName> {
    let named: Vec<(i64, &str, Option<&str>)> = accounts
        .iter()
        .map(|a| {
            let name = settings.account_names.get(&a.email).map(String::as_str);
            (a.id, a.email.as_str(), name)
        })
        .collect();
    account_labels(&named)
}

/// The people suggestions come from, read when first wanted and again
/// once a message has gone out.
#[derive(Default)]
pub(crate) struct People {
    found: std::cell::RefCell<Option<Rc<Vec<Suggestion>>>>,
}

impl People {
    /// The next call reads the list again.
    pub(crate) fn stale(&self) {
        self.found.replace(None);
    }

    /// Stands in for a list that was read.
    #[cfg(test)]
    pub(crate) fn found_for_test(&self) {
        self.found.replace(Some(Rc::new(Vec::new())));
    }

    /// Whether the list is waiting to be read.
    #[cfg(test)]
    pub(crate) fn is_stale(&self) -> bool {
        self.found.borrow().is_none()
    }

    /// New mail brings new people, as the GTK app counts it.
    pub(crate) fn heard(&self, event: &mailrs_domain::ChangeEvent) {
        if matches!(event, mailrs_domain::ChangeEvent::NewMail { .. }) {
            self.stale();
        }
    }

    /// A list read before the composer opened may be old, so each window
    /// starts from the store.
    pub(crate) fn window_opened(&self) {
        self.stale();
    }
}

#[uniffi::export]
impl PenguinMail {
    /// The chips typed text makes: one for each address in it.
    pub fn commit_recipients(&self, text: String) -> Vec<ChipData> {
        chips::chips(&text)
            .into_iter()
            .map(ChipData::from)
            .collect()
    }

    /// Which of the people `offered` for the `typed` word Return and Tab
    /// take; none when the word is a whole address of its own.
    pub fn preselected_recipient(
        &self,
        typed: String,
        offered: Vec<RecipientSuggestion>,
    ) -> Option<u32> {
        let emails = offered.iter().map(|person| person.email.as_str());
        mailrs_client::contacts::preselected(&typed, emails).and_then(|at| u32::try_from(at).ok())
    }

    /// The fields a chip in `here` may be moved to.
    pub fn recipient_moves(&self, here: RecipientField) -> Vec<MoveData> {
        chips::moves_from(here.into())
            .into_iter()
            .map(|(field, title)| MoveData {
                field: field.into(),
                title,
            })
            .collect()
    }

    /// Which chip takes the focus once chip `index` of `count` is gone;
    /// none means the entry.
    pub fn chip_after_removal(&self, index: u32, count: u32, backspace: bool) -> Option<u32> {
        chips::after_removal(index as usize, count as usize, backspace)
            .and_then(|at| u32::try_from(at).ok())
    }

    /// How long an offer to save recipients stays.
    pub fn offer_times(&self) -> OfferTimes {
        OfferTimes {
            stay: mailrs_client::contacts::OFFER_SECONDS,
            after_reading: mailrs_client::contacts::AFTER_READING_SECONDS,
        }
    }

    /// Whether an offer past its time keeps waiting: someone is reading it.
    pub fn offer_waits(&self, hovered: bool, focused: bool) -> bool {
        mailrs_client::contacts::offer_timer(hovered, focused)
            == mailrs_client::contacts::OfferTimer::Wait
    }

    /// Makes contacts of the people an offer names.
    pub async fn save_offered(&self, offer: SaveOfferData) -> Result<SavedData, FfiError> {
        self.run(move |owned| -> crate::compose::Answer<SavedData> {
            Box::pin(async move { save_offered(&owned, offer).await })
        })
        .await?
    }

    /// Records how an offer went away, so that people the person turned
    /// down are not offered again.
    pub async fn end_offer(&self, offer: SaveOfferData, end: OfferEndData) -> Result<(), FfiError> {
        self.run(move |owned| -> crate::compose::Answer<()> {
            Box::pin(async move {
                let end = match end {
                    OfferEndData::Saved => mailrs_client::contacts::OfferEnd::Saved,
                    OfferEndData::Closed => mailrs_client::contacts::OfferEnd::Closed,
                    OfferEndData::TimedOut => mailrs_client::contacts::OfferEnd::TimedOut,
                };
                if !mailrs_client::contacts::declines(end) {
                    return Ok(());
                }
                let emails: Vec<String> = people_of(&offer).into_iter().map(|p| p.email).collect();
                let (book, account) = (owned.core.contacts(), offer.account);
                let declined = owned
                    .core
                    .call(async move { book.decline_recipients(account, &emails).await })
                    .await;
                if let Err(err) = declined {
                    tracing::warn!(error = %err, "could not remember a declined offer");
                }
                Ok(())
            })
        })
        .await?
    }

    /// The people `query` names, the contacts of the account the message
    /// goes out from first, leaving out the addresses in `entered`.
    pub async fn suggest_recipients(
        &self,
        query: String,
        entered: Vec<String>,
        from: Option<i64>,
    ) -> Result<Vec<RecipientSuggestion>, FfiError> {
        self.run(
            move |owned| -> crate::compose::Answer<Vec<RecipientSuggestion>> {
                Box::pin(async move { suggestions(&owned, &query, &entered, from).await })
            },
        )
        .await?
    }
}

async fn suggestions(
    owned: &Owned,
    query: &str,
    entered: &[String],
    from: Option<i64>,
) -> Result<Vec<RecipientSuggestion>, FfiError> {
    let cached = owned.composing.people.found.borrow().clone();
    let people = match cached {
        Some(people) => people,
        None => {
            let read = owned
                .core
                .read(mailrs_store::contacts::suggestions)
                .await
                .map_err(FfiError::failed)?;
            let read = Rc::new(read);
            owned.composing.people.found.replace(Some(Rc::clone(&read)));
            read
        }
    };
    let found = suggest(&people, query, entered, SHOWN, from);
    if found.is_empty() {
        return Ok(Vec::new());
    }
    let settings = owned.settings.settings();
    let listed = accounts(owned, &settings).await?;
    let labels = labels(&listed, &settings);
    let label = |id| labels.get(&id).cloned().unwrap_or_default();
    Ok(found
        .into_iter()
        .map(|person| {
            let cue = cue(&person.accounts, from, label);
            RecipientSuggestion {
                text: mailrs_client::compose::format_recipients(&[person.address()]),
                name: person.name.clone(),
                email: person.email.clone(),
                cue: cue.text,
                spoken: cue.spoken,
                accounts: person.accounts.clone(),
            }
        })
        .collect())
}

fn people_of(offer: &SaveOfferData) -> Vec<mailrs_domain::Address> {
    offer
        .people
        .iter()
        .flat_map(|text| mailrs_client::compose::parse_recipients(text))
        .collect()
}

async fn save_offered(owned: &Owned, offer: SaveOfferData) -> Result<SavedData, FfiError> {
    use mailrs_client::contacts::{failed_title, saved_title};
    use mailrs_client::permission::{Occasion, Permission};
    let people = people_of(&offer);
    let (book, asked, account) = (owned.core.contacts(), people.clone(), offer.account);
    let saved = owned
        .core
        .call(async move { book.save_recipients(account, &asked).await })
        .await;
    let settings = owned.settings.settings();
    let listed = accounts(owned, &settings).await?;
    let label = labels(&listed, &settings)
        .get(&account)
        .cloned()
        .unwrap_or_default()
        .short;
    Ok(match saved {
        Ok(mailrs_sync::Permitted::Done(done)) => {
            if !done.saved.is_empty() {
                owned.composing.people.stale();
            }
            match done.failed.is_empty() {
                true => SavedData {
                    line: saved_title(&people, &label),
                    saved: true,
                },
                false => SavedData {
                    line: failed_title(&done.failed, &label),
                    saved: !done.saved.is_empty(),
                },
            }
        }
        Ok(mailrs_sync::Permitted::NeedsPermission) => {
            let found = listed.iter().find(|a| a.id == account);
            let words = Permission::ChangeContacts.wording(
                Occasion::Needed,
                found.map_or("", |a| a.email.as_str()),
                found.map(|a| a.provider).unwrap_or_default(),
            );
            SavedData {
                line: words.body,
                saved: false,
            }
        }
        Err(err) => {
            tracing::warn!(error = %err, "could not save the recipients to contacts");
            SavedData {
                line: failed_title(&people, &label),
                saved: false,
            }
        }
    })
}
