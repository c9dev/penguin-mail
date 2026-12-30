//! The model that reads booking mail for the assistant. It answers the
//! questions `mailrs_sync` builds, one at a time, and holds nothing
//! between them. The Reading Bookings feature picks the model, which
//! follows the assistant's unless the person chose another.

use std::sync::Arc;
use std::time::Duration;

use mailrs_ai::{AgentEvent, Conversation, NoTools};
use mailrs_sync::{Ask, Asking, BookingReader};

use crate::assistant;
use crate::settings::{AiProvider, AiSettings, Feature};
use crate::translation::{host_of, is_this_computer};

/// How long a read may take before it counts as failed.
const PATIENCE: Duration = Duration::from_secs(90);

pub struct ModelReader {
    ai: AiSettings,
}

/// Whether Reading Bookings has a model, as far as the settings say: a
/// connection other than Off, and for a local server a model named. The
/// keyring is not read, so asking costs nothing; a missing key shows when a
/// read fails.
pub fn offers(ai: &AiSettings) -> bool {
    match ai.resolved(Feature::Bookings) {
        (AiProvider::Off, _) => false,
        (AiProvider::Local | AiProvider::Api | AiProvider::OpenCode, model) => {
            !model.trim().is_empty()
        }
        _ => true,
    }
}

/// The reader the settings call for, or `None` while Reading Bookings has
/// no model, so a feature that is off never asks one. The demo gets a
/// reader that answers without one.
pub fn reader_for(ai: &AiSettings, demo: bool) -> Option<Arc<dyn BookingReader>> {
    if demo {
        return Some(Arc::new(DemoReader));
    }
    offers(ai).then(|| Arc::new(ModelReader { ai: ai.clone() }) as Arc<dyn BookingReader>)
}

/// Hands the booking preferences to the sync engine. The start calls it
/// as well as the window, so a start in the tray reads bookings too.
pub fn apply(settings: &crate::settings::Settings, demo: bool) {
    // Not a booking preference, but every start and every change of the
    // settings goes through here.
    mailrs_sync::set_looking(settings.files_opened);
    mailrs_sync::set_reading(settings.show_booking_cards);
    mailrs_sync::set_file_away(settings.file_away_alerts);
    mailrs_sync::set_reader(
        settings
            .read_bookings_with_assistant
            .then(|| reader_for(&settings.ai, demo))
            .flatten(),
    );
}

/// Who gets the mail, named, when the model runs anywhere but this
/// computer: what the card's footer says read it.
pub fn off_computer(ai: &AiSettings) -> Option<String> {
    let (connection, model) = ai.resolved(Feature::Bookings);
    match connection {
        AiProvider::Off => None,
        AiProvider::Api => Some(ai.api_provider.name().to_string()),
        AiProvider::Grok | AiProvider::Copilot | AiProvider::OpenCode => {
            connection.cli().map(|tool| tool.destination(Some(&model)))
        }
        AiProvider::Anthropic | AiProvider::ClaudeCode => Some("Claude".to_string()),
        AiProvider::Local => host_of(&ai.base_url).filter(|host| !is_this_computer(host)),
    }
}

impl BookingReader for ModelReader {
    fn ask(&self, ask: Ask) -> Asking<'_> {
        Box::pin(async move {
            let config = assistant::model_for(&self.ai, Feature::Bookings)?;
            let mut chat =
                Conversation::new(config, ask.system.to_string()).with_format(ask.schema);
            chat.set_thinking(self.ai.bookings_reasoning);
            // Nobody watches a read go by.
            let (events, watching) = async_channel::unbounded::<AgentEvent>();
            drop(watching);
            match tokio::time::timeout(PATIENCE, chat.send(ask.prompt, Arc::new(NoTools), events))
                .await
            {
                Ok(Ok(reply)) => Ok(reply),
                Ok(Err(err)) => Err(err.to_string()),
                Err(_) => Err("the model took too long".to_string()),
            }
        })
    }
}

/// The demo's reader: it answers the one sample mail the way a model
/// would and finds nothing in any other, so the demo never asks a model.
pub struct DemoReader;

impl BookingReader for DemoReader {
    fn ask(&self, ask: Ask) -> Asking<'_> {
        let reply = match ask.prompt.contains("U2 7613") {
            true => serde_json::json!({"bookings": [{
                "kind": "flight", "status": "confirmed", "reference": "K4M9TQX",
                "name": "easyJet", "address": "",
                "start": "{day}T06:10:00+00:00", "end": "{day}T10:05:00+01:00",
                "from": "LIS", "to": "AMS", "code": "U2", "number": "7613",
                "passenger": "Dana Reyes", "seat": "", "baggage": "1 cabin bag",
                "amount": "", "currency": "",
                "manage_link": "https://easyjet.example/manage/K4M9TQX",
                "check_in_link": "", "track_link": "", "pay_link": "",
            }]}),
            false => serde_json::json!({"bookings": []}),
        };
        let day = ask
            .prompt
            .split("on ")
            .filter_map(|rest| rest.get(..10))
            .find(|day| chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok())
            .unwrap_or("2026-12-13")
            .to_string();
        Box::pin(async move { Ok(reply.to_string().replace("{day}", &day)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Use;

    fn ai(provider: AiProvider, base_url: &str, model: &str) -> AiSettings {
        AiSettings {
            provider,
            base_url: base_url.into(),
            local_model: model.into(),
            ..AiSettings::default()
        }
    }

    #[test]
    fn reading_bookings_needs_a_model_and_follows_the_assistant() {
        assert!(!offers(&AiSettings::default()));
        assert!(!offers(&ai(
            AiProvider::Local,
            "http://127.0.0.1:1/v1",
            " "
        )));
        assert!(offers(&ai(
            AiProvider::Local,
            "http://127.0.0.1:1/v1",
            "qwen"
        )));
        assert!(offers(&ai(AiProvider::ClaudeCode, "", "")));
        let mut own = ai(AiProvider::Local, "http://127.0.0.1:1/v1", "qwen");
        own.set_use(
            Feature::Bookings,
            Use::Model {
                connection: AiProvider::Off,
                model: String::new(),
            },
        );
        assert!(!offers(&own), "its own choice of Off turns it off");
        assert!(reader_for(&own, false).is_none());
        assert!(
            reader_for(&own, true).is_some(),
            "the demo reads without a model"
        );
    }

    #[test]
    fn the_card_names_the_connection_only_when_mail_leaves_the_computer() {
        let local = ai(AiProvider::Local, "http://localhost:1234/v1", "qwen");
        assert_eq!(off_computer(&local), None);
        let remote = ai(AiProvider::Local, "https://models.example.com/v1", "qwen");
        assert_eq!(off_computer(&remote).as_deref(), Some("models.example.com"));
        assert_eq!(
            off_computer(&ai(AiProvider::Anthropic, "", "haiku")).as_deref(),
            Some("Claude")
        );
        assert_eq!(off_computer(&AiSettings::default()), None);
    }

    #[tokio::test]
    async fn the_demo_reader_fills_in_its_one_mail_and_finds_nothing_in_others() {
        let ask = |prompt: &str| Ask {
            system: "",
            schema: serde_json::Value::Null,
            prompt: prompt.into(),
        };
        let found = DemoReader
            .ask(ask("Subject: U2 7613\n\non 2026-12-13."))
            .await
            .unwrap();
        let found: serde_json::Value = serde_json::from_str(&found).unwrap();
        assert_eq!(found["bookings"][0]["start"], "2026-12-13T06:10:00+00:00");
        let none = DemoReader.ask(ask("Subject: hello")).await.unwrap();
        assert_eq!(none, "{\"bookings\":[]}");
    }
}
