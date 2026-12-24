//! The words of the translation card: what language a message arrived in,
//! where its words would go, and the buttons. Both frontends draw what
//! this says; neither words a state of its own.
//!
//! Nothing is sent until the button is pressed, so the card says
//! beforehand which model reads the message and whether that model is on
//! this computer.

use mailrs_domain::translate::{fill, gettext};

use super::run::Card;
use crate::translation::{self, Language};

/// What one state of the card says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardWords {
    /// The heading, or none while the card keeps the one it had: the
    /// model at work and a problem say nothing new about the message.
    pub title: Option<String>,
    /// The line under the title. Empty takes its own room back.
    pub line: String,
    /// Whether the line is an error.
    pub problem: bool,
    pub button: String,
    /// Whether the button can be pressed.
    pub enabled: bool,
    /// Never Translate for the language on the card, with its code.
    pub never: Option<Never>,
}

/// Never Translate, and which language it is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Never {
    pub title: String,
    pub language: &'static str,
}

fn never_for(from: Option<Language>) -> Option<Never> {
    from.map(|language| Never {
        title: fill(
            &gettext("Never Translate {language}"),
            &[("language", &language.name())],
        ),
        language: language.code,
    })
}

/// The card for `card`, or none when it is hidden.
pub fn words(card: &Card) -> Option<CardWords> {
    Some(match card {
        Card::Hidden => return None,
        Card::Offered { from, goes } => CardWords {
            title: Some(match from {
                Some(language) => fill(
                    &gettext("This message is in {language}"),
                    &[("language", &language.name())],
                ),
                None => gettext("This message is in another language"),
            }),
            line: match goes {
                Ok(line) | Err(line) => line.clone(),
            },
            problem: goes.is_err(),
            button: gettext("Translate"),
            enabled: true,
            never: never_for(*from),
        },
        Card::Working => CardWords {
            title: None,
            line: gettext("Translating…"),
            problem: false,
            button: gettext("Translate"),
            enabled: false,
            never: None,
        },
        Card::Done { from, cut, shown } => CardWords {
            title: Some(match (shown, from) {
                (false, _) => gettext("Showing the message as it arrived"),
                (true, Some(language)) => fill(
                    &gettext("Translated from {language}"),
                    &[("language", &language.name())],
                ),
                (true, None) => gettext("Translated"),
            }),
            line: match *cut && *shown {
                true => gettext("The message was long, so only the start of it was translated."),
                false => String::new(),
            },
            problem: false,
            button: match shown {
                true => gettext("Show Original"),
                false => gettext("Show Translation"),
            },
            enabled: true,
            never: None,
        },
        Card::Problem(reason) => CardWords {
            title: None,
            line: reason.clone(),
            problem: true,
            button: gettext("Translate"),
            enabled: true,
            never: None,
        },
    })
}

/// What is said once the person stops translating `language`, whose
/// messages no longer offer a translation.
pub fn never_line(language: &str) -> String {
    let name = translation::named(language)
        .map(|language| language.name())
        .unwrap_or_default();
    fill(
        &gettext("Messages in {language} will no longer offer a translation"),
        &[("language", &name)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn portuguese() -> Language {
        translation::named("pt").unwrap()
    }

    #[test]
    fn an_offer_names_the_language_and_where_the_words_go() {
        let card = words(&Card::Offered {
            from: Some(portuguese()),
            goes: Ok("The message goes to this computer.".into()),
        })
        .unwrap();
        assert_eq!(card.title.as_deref(), Some("This message is in Portuguese"));
        assert_eq!(card.line, "The message goes to this computer.");
        assert!(!card.problem && card.enabled);
        let never = card.never.unwrap();
        assert_eq!(never.title, "Never Translate Portuguese");
        assert_eq!(never.language, "pt");
    }

    #[test]
    fn an_offer_with_nowhere_to_send_says_why() {
        let card = words(&Card::Offered {
            from: None,
            goes: Err("Translation has no model.".into()),
        })
        .unwrap();
        assert_eq!(
            card.title.as_deref(),
            Some("This message is in another language")
        );
        assert!(card.problem);
        assert!(card.never.is_none());
    }

    #[test]
    fn a_cut_translation_says_so() {
        let done = |cut, shown| {
            words(&Card::Done {
                from: Some(portuguese()),
                cut,
                shown,
            })
            .unwrap()
        };
        assert_eq!(
            done(true, true).line,
            "The message was long, so only the start of it was translated."
        );
        assert_eq!(
            done(true, true).title.as_deref(),
            Some("Translated from Portuguese")
        );
        assert_eq!(done(true, true).button, "Show Original");
        // The original on screen is whole, so there is nothing to say.
        assert_eq!(done(true, false).line, "");
        assert_eq!(
            done(false, false).title.as_deref(),
            Some("Showing the message as it arrived")
        );
        assert_eq!(done(false, false).button, "Show Translation");
    }

    #[test]
    fn the_card_waits_while_the_model_reads() {
        let card = words(&Card::Working).unwrap();
        assert_eq!(card.line, "Translating…");
        assert!(!card.enabled);
        assert!(card.title.is_none(), "the heading stays as it was");
        assert!(words(&Card::Hidden).is_none());
        let problem = words(&Card::Problem("No luck.".into())).unwrap();
        assert!(problem.problem && problem.enabled);
    }

    #[test]
    fn never_translate_says_which_language_stopped() {
        assert_eq!(
            never_line("pt"),
            "Messages in Portuguese will no longer offer a translation"
        );
    }
}
