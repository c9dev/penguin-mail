//! The part of translating a message that needs the app: the translated
//! copy the open thread keeps, and which model Preferences chose to read
//! the words. Reading a message's language, cutting its words out and
//! asking the model are in [`mailrs_client::translation`].

use std::sync::Arc;

use mailrs_ai::ProviderConfig;
use mailrs_client::translation::{Language, goes_to};
use mailrs_domain::MessageBody;

use crate::assistant;
use crate::settings::{AiSettings, Feature};

/// One message in the reader's language, kept for as long as the thread
/// stays open. It never reaches the store: it is text the model derived,
/// and tomorrow's model would write it differently.
pub struct Translation {
    /// The language requested when these words were translated.
    pub into: String,
    /// The language it arrived in, when the words said which.
    pub from: Option<Language>,
    /// The body with its prose translated, beside the one that arrived
    /// rather than in place of it.
    pub body: Arc<MessageBody>,
    /// The translated HTML after cleaning, which is what the page draws.
    /// `None` for a message with no HTML part.
    pub clean: Option<crate::open_thread::Cleaned>,
    /// Set when the message was too long and only its start was
    /// translated.
    pub cut: bool,
    /// Whether the page shows this rather than what arrived. The window
    /// turns it over when the reader asks for the original back.
    pub shown: bool,
}

/// Where a message's words go to be translated, and the model that reads
/// them. `Err` says why there is nowhere to send them, in the words
/// Preferences uses.
pub fn destination(ai: &AiSettings) -> Result<(ProviderConfig, String), String> {
    let config = assistant::model_for(ai, Feature::Translation)?;
    let said = goes_to(&config);
    Ok((config, said))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::AiProvider;

    #[test]
    fn with_no_model_the_action_says_so_rather_than_failing() {
        let off = AiSettings::default();
        assert!(matches!(off.provider, AiProvider::Off));
        let problem = destination(&off).expect_err("a provider that is off has nowhere to send");
        assert!(problem.contains("Preferences"), "{problem}");
    }

    #[test]
    fn where_the_words_go_is_said_in_the_words_preferences_uses() {
        let local = AiSettings {
            provider: AiProvider::Local,
            base_url: "http://127.0.0.1:1234/v1".to_string(),
            local_model: "gemma-3".to_string(),
            ..AiSettings::default()
        };
        let (_, said) = destination(&local).expect("a local server is somewhere to send");
        assert_eq!(
            said,
            "The message goes to gemma-3 on this computer and no further."
        );
        let remote = AiSettings {
            base_url: "https://api.openai.com/v1".to_string(),
            ..local
        };
        let (_, said) = destination(&remote).expect("a remote server is somewhere to send");
        assert_eq!(
            said,
            "The message goes to api.openai.com, for gemma-3 to read."
        );
    }
}
