//! The cards above a message that ask something of the person: translate
//! it, or answer its sender's request for a read receipt. And the find
//! bar's words.
//!
//! `client` words every state of a card (`translation_card::words`, the
//! receipt's lines in the page) and runs the steps; this keeps what
//! Swift was last told and carries its presses to the thread run. The
//! receipt card is part of the page, so its buttons are links the page
//! sends back as [`ThreadHandle::answer_receipt`].

use mailrs_client::find::{Place, case_sensitive};
use mailrs_client::open_thread::run::Card;
use mailrs_client::open_thread::translation_card::{self, CardWords};
use mailrs_client::open_thread::{OpenThread, Translation};
use mailrs_client::settings::Change;

use super::{OpenConversation, ThreadHandle, View};
use crate::{FfiError, PenguinMail};

/// The translation card, as Swift draws it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TranslationCardData {
    pub title: String,
    /// The line under the title. Empty draws nothing.
    pub line: String,
    /// Whether the line says what went wrong.
    pub problem: bool,
    pub button: String,
    /// Whether the button can be pressed.
    pub enabled: bool,
    /// Never Translate, with the language it is for.
    pub never: Option<NeverTranslateData>,
}

/// Never Translate for one language.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NeverTranslateData {
    pub title: String,
    /// The language's code, which [`ThreadHandle::never_translate`] takes.
    pub language: String,
}

/// What Never Translate said and which language it stopped, for the Undo.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NeverTranslated {
    pub line: String,
    pub language: String,
}

/// What the find bar says beside its entry.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FindWordsData {
    /// "3 of 12 matches", "No matches", or nothing for no query.
    pub label: String,
    /// Whether the query asks for the capitals it carries.
    pub case_sensitive: bool,
}

impl View {
    /// The card Swift sees for `card`, with the heading kept from the last
    /// one when the state has none of its own.
    fn card_data(&self, words: CardWords) -> TranslationCardData {
        if let Some(title) = &words.title {
            self.translation_title.replace(title.clone());
        }
        TranslationCardData {
            title: self.translation_title.borrow().clone(),
            line: words.line,
            problem: words.problem,
            button: words.button,
            enabled: words.enabled,
            never: words.never.map(|never| NeverTranslateData {
                title: never.title,
                language: never.language.to_string(),
            }),
        }
    }

    pub(crate) fn translation_card(&self, card: &Card) {
        let data = translation_card::words(card).map(|words| self.card_data(words));
        if data.is_none() {
            self.translation_title.replace(String::new());
        }
        self.sink.translation(data);
    }

    /// Puts a translation in the message and says the card is done.
    pub(crate) fn translated(&self, message_id: String, translation: Translation) {
        let (from, cut) = (translation.from, translation.cut);
        let kept = self.change(|open| open.take_translation(message_id, translation));
        if kept != Some(true) {
            return;
        }
        self.translation_card(&Card::Done {
            from,
            cut,
            shown: true,
        });
        self.render();
    }

    /// Shows the original wherever a kept translation used another language.
    pub(crate) fn keep_translations(&self, into: &str) {
        if self.change(|open| open.keep_translations(into)) == Some(true) {
            self.render();
        }
    }

    /// Turns the message over: the translation, or what arrived. False when
    /// the message has no translation to turn.
    pub(crate) fn turn_translation(&self, message_id: &str) -> bool {
        let turned = self
            .change(|open| open.turn_translation(message_id))
            .flatten();
        let Some((from, cut, shown)) = turned else {
            return false;
        };
        self.translation_card(&Card::Done { from, cut, shown });
        self.render();
        true
    }

    /// Puts the read receipt card up, marks it at work, or takes it down,
    /// and patches the article it sits in.
    pub(crate) fn receipt_card(&self, card: mailrs_client::open_thread::run::ReceiptCard) {
        if self.change(|open| open.take_receipt_card(card)).is_some() {
            self.render();
        }
    }

    /// Puts the sender warnings above their messages.
    pub(crate) fn warnings_known(
        &self,
        warnings: std::collections::HashMap<String, mailrs_client::sender_warning::Warned>,
    ) {
        if self.change(|open| open.take_warnings(warnings)) == Some(true) {
            self.render();
        }
    }

    /// Says on a warning that its address is known, or brings it back.
    pub(crate) fn sender_known(&self, message_id: &str, known: bool) {
        if self
            .change(|open| open.take_sender_known(message_id, known))
            .is_some()
        {
            self.render();
        }
    }

    /// Notes that a receipt was answered, and draws the line that says so.
    pub(crate) fn report_checked(&self, message_id: String, sent: bool) {
        if self
            .change(|open| open.report_checked(message_id, sent))
            .is_some()
            && sent
        {
            self.render();
        }
    }
}

#[uniffi::export]
impl ThreadHandle {
    /// The translation card's button: translates the message, or turns the
    /// translation over once there is one.
    pub fn translate(&self) {
        self.on_thread(|open| {
            let run = open.run();
            open.ports
                .spawn(Box::pin(async move { run.translate().await }));
        });
    }

    /// Stops offering to translate messages in `language`, by its code.
    pub async fn never_translate(&self, language: String) -> Result<NeverTranslated, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        mail.run(move |owned| {
            Box::pin(async move {
                let line = translation_card::never_line(&language);
                owned.change_settings(Change::NeverTranslate {
                    language: language.clone(),
                    never: true,
                });
                NeverTranslated { line, language }
            })
        })
        .await
    }

    /// Takes Never Translate back, for the Undo that follows it.
    pub async fn undo_never_translate(&self, language: String) -> Result<(), FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        mail.run(move |owned| {
            Box::pin(async move {
                owned.change_settings(Change::NeverTranslate {
                    language,
                    never: false,
                });
            })
        })
        .await
    }

    /// Answers the read receipt the card asks about: sends it, or declines
    /// to. Only the message the card names, and only while it asks, so a
    /// second press sends nothing.
    pub fn answer_receipt(&self, message_id: String, send: bool) {
        self.on_thread(move |open| {
            if open.view.find(OpenThread::receipt_asked).as_deref() != Some(message_id.as_str()) {
                return;
            }
            let run = open.run();
            open.ports.spawn(Box::pin(async move {
                run.answer_receipt(message_id, send).await
            }));
        });
    }
}

impl OpenConversation {
    /// Offers the card again, once the language the person reads changed.
    pub(crate) fn offer_translation_again(&self) {
        let run = self.run();
        self.ports
            .spawn(Box::pin(async move { run.offer_translation_again() }));
    }
}

#[uniffi::export]
impl PenguinMail {
    /// What the find bar says for `query`, when the page holds `total`
    /// matches and the engine is at `position` (1 to `total`, 0 before it
    /// has found anything). `missed` says the engine found nothing at all.
    pub fn find_words(
        &self,
        query: String,
        position: u32,
        total: u32,
        missed: bool,
    ) -> FindWordsData {
        let mut place = Place::default();
        place.start(&query);
        if !missed {
            place.found();
            place.counted(total as usize);
            place.at = (position as usize).min(place.matches);
        }
        FindWordsData {
            label: place.label(),
            case_sensitive: case_sensitive(&query),
        }
    }

    /// The match the next press of Next (or Previous) goes to, wrapping at
    /// both ends. 0 with nothing to find.
    pub fn find_step(&self, position: u32, total: u32, forward: bool) -> u32 {
        let mut place = Place {
            query: String::new(),
            matches: total as usize,
            at: position as usize,
        };
        place.step(forward);
        place.at as u32
    }
}
