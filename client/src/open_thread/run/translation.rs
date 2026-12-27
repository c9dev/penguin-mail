//! Offering to translate the message on screen, and translating it, as
//! steps of the thread run.
//!
//! The card goes up only for a message whose words are not the
//! chosen AI language, and nothing is sent until the button is pressed. What
//! the card says before that is where the words would go: a model on this
//! computer keeps the message here, and Anthropic or a Claude subscription
//! does not. A translation is kept beside the message for as long as the
//! thread stays open, so turning back to what arrived and forward again
//! costs no second request.

use mailrs_domain::translate::{fill, gettext};

use std::sync::Arc;

use mailrs_domain::MessageBody;

use super::{ThreadRun, Want};
use crate::open_thread::Translation;
use crate::open_thread::{OpenThread, ToClean};
use crate::translation::{self, Language, Prose, Reading};

/// What the translation card shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Card {
    Hidden,
    /// The message reads as another language: where its words would go,
    /// or why they have nowhere to go.
    Offered {
        from: Option<Language>,
        goes: Result<String, String>,
    },
    /// The model is at work.
    Working,
    /// A translation is here, from `from`, cut short or whole, and shown
    /// or turned back to what arrived.
    Done {
        from: Option<Language>,
        cut: bool,
        shown: bool,
    },
    /// What went wrong the last time.
    Problem(String),
}

/// What the card says about the message on screen, and which one that is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    message_id: Option<String>,
    card: Card,
}

impl ThreadRun {
    /// Puts the card up for the message on screen, unless it is up for
    /// that message already with the same offer.
    pub(super) fn offer_translation(&self, wanted: &Want<'_>) {
        let offer = self.translation_offer();
        let known = self.thread(|open| open.offered.borrow().as_ref() == Some(&offer));
        if known != Some(true) {
            self.put_up(wanted, offer);
        }
    }

    fn put_up(&self, wanted: &Want<'_>, offer: Offer) {
        wanted.on_screen(|effects| {
            self.thread(|open| open.offered.replace(Some(offer.clone())));
            effects.translation_card(offer.card);
        });
    }

    fn translation_offer(&self) -> Offer {
        match self.find(OpenThread::prose) {
            Some((message_id, prose)) => Offer {
                card: self.card_for(&message_id, &prose),
                message_id: Some(message_id),
            },
            None => Offer {
                message_id: None,
                card: Card::Hidden,
            },
        }
    }

    /// What the card should say about a message. A message translated here
    /// keeps its card, whatever a second reading of the words would say
    /// about it.
    fn card_for(&self, message_id: &str, prose: &Prose) -> Card {
        if let Some((from, cut, shown)) = self.find(|open| open.translation_of(message_id)) {
            return Card::Done { from, cut, shown };
        }
        let preferences = self.desk.preferences();
        let Some(into) = preferences.translation_language else {
            return Card::Hidden;
        };
        let Reading::Other(from) = self.read_message(message_id, prose, &into) else {
            return Card::Hidden;
        };
        // A language the app cannot name is never on the list, so its
        // card still comes up.
        if let Some(language) = from
            && preferences
                .never_translate
                .iter()
                .any(|code| code == language.code)
        {
            return Card::Hidden;
        }
        Card::Offered {
            from,
            goes: self.desk.translation_destination(),
        }
    }

    /// Puts the card up again from what the settings say now, after the
    /// person changed which languages they never translate.
    pub fn offer_translation_again(&self) {
        let Some(wanted) = self.on_screen() else {
            return;
        };
        if let Some(into) = self.desk.preferences().translation_language {
            wanted.on_screen(|effects| effects.keep_translations(&into));
        }
        self.put_up(&wanted, self.translation_offer());
    }

    /// The language of the message on screen, with its writer's other
    /// messages in the thread to fall back on.
    fn read_message(&self, message_id: &str, prose: &Prose, into: &str) -> Reading {
        let same_writer = self
            .thread(|open| open.same_writer(message_id))
            .unwrap_or_default();
        translation::read_for(&prose.sample(), &same_writer, into)
    }

    /// The card's button: translate the message on screen, or turn over
    /// the translation it already has.
    pub async fn translate(&self) {
        let Some(wanted) = self.on_screen() else {
            return;
        };
        let Some((message_id, prose)) = self.find(OpenThread::prose) else {
            return;
        };
        let preferences = self.desk.preferences();
        let Some(into) = preferences.translation_language else {
            return;
        };
        let revision = preferences.translation_revision;
        wanted.on_screen(|effects| effects.keep_translations(&into));
        if wanted.on_screen(|effects| effects.turn_translation(&message_id)) == Some(true) {
            return;
        }
        if let Err(problem) = self.desk.translation_destination() {
            wanted.on_screen(|effects| effects.translation_card(Card::Problem(problem.clone())));
            wanted.anyway(|effects| effects.toast(problem));
            return;
        }
        let from = match self.read_message(&message_id, &prose, &into) {
            Reading::Other(from) => from,
            _ => None,
        };
        let pieces = prose.pieces();
        if pieces.is_empty() {
            return;
        }
        let fits = translation::fits(&pieces);
        let cut = fits < pieces.len();
        let asked: Vec<String> = pieces[..fits]
            .iter()
            .map(|piece| piece.to_string())
            .collect();
        // The translation is built on the body as it is now, which is the
        // body the prose came from.
        let Some((arrived, pictures)) = self.find(|open| open.arrived(&message_id)) else {
            return;
        };
        let translated_from = Arc::clone(&arrived);
        wanted.on_screen(|effects| effects.translation_card(Card::Working));
        // A failure is told whatever the reader has opened since; the card
        // only hears about it while it still belongs to this thread.
        let reply = wanted
            .anyway(|effects| effects.translate(into.clone(), asked))
            .await;
        // A settings change can outlive a request, even in the same conversation.
        let now = self.desk.preferences();
        if now.translation_revision != revision
            || now.translation_language.as_deref() != Some(into.as_str())
        {
            return;
        }
        let said = match reply {
            Ok(said) if said.iter().all(Option::is_none) => Err(gettext(
                "The model sent nothing back to put in the message.",
            )),
            Ok(said) => Ok(said),
            Err(err) => Err(fill(
                &gettext("The model could not translate this: {reason}"),
                &[("reason", &err)],
            )),
        };
        let said = match said {
            Ok(said) => said,
            Err(problem) => {
                wanted
                    .on_screen(|effects| effects.translation_card(Card::Problem(problem.clone())));
                wanted.anyway(|effects| effects.toast(problem));
                return;
            }
        };
        let rebuilt = prose.rebuild(&said);
        // Model output is cleaned like any other mail HTML before it
        // reaches the page, and through the same port.
        let (body, clean) = match arrived
            .html
            .as_deref()
            .is_some_and(|h| !h.trim().is_empty())
        {
            true => {
                let html = ToClean::words(message_id.clone(), rebuilt, pictures);
                let Some(mut cleaned) = wanted.wait(|effects| effects.clean(html)).await else {
                    return;
                };
                let Some(clean) = cleaned
                    .remove(&message_id)
                    .filter(|clean| !clean.is_failed())
                else {
                    self.put_up(&wanted, self.translation_offer());
                    return;
                };
                (arrived, Some(clean))
            }
            false => {
                let body = MessageBody {
                    text: Some(rebuilt),
                    ..MessageBody::clone(&arrived)
                };
                (Arc::new(body), None)
            }
        };
        let translation = Translation {
            into,
            from,
            body,
            arrived: translated_from,
            clean,
            cut,
            shown: true,
        };
        wanted.on_screen(|effects| effects.translated(message_id, translation));
        // The message can have a new body by now, or be gone.
        self.put_up(&wanted, self.translation_offer());
    }
}
