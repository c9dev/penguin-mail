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
}

#[uniffi::export]
impl PenguinMail {
    /// The chips typed text makes: one for each address in it.
    pub fn commit_recipients(&self, text: String) -> Vec<ChipData> {
        chips::chips(&text).into_iter().map(ChipData::from).collect()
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

    /// The people `query` names, the contacts of the account the message
    /// goes out from first, leaving out the addresses in `entered`.
    pub async fn suggest_recipients(
        &self,
        query: String,
        entered: Vec<String>,
        from: Option<i64>,
    ) -> Result<Vec<RecipientSuggestion>, FfiError> {
        self.run(move |owned| -> crate::compose::Answer<Vec<RecipientSuggestion>> {
            Box::pin(async move { suggestions(&owned, &query, &entered, from).await })
        })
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
    let names: Vec<(i64, String, Option<String>)> = listed
        .iter()
        .map(|a| (a.id, a.email.clone(), settings.account_names.get(&a.email).cloned()))
        .collect();
    let named: Vec<(i64, &str, Option<&str>)> = names
        .iter()
        .map(|(id, email, name)| (*id, email.as_str(), name.as_deref()))
        .collect();
    let labels = account_labels(&named);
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
