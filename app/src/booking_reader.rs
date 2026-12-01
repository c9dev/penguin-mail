//! The model that reads booking mail for the assistant. It answers the
//! questions `mailrs_sync` builds, one at a time, and holds nothing
//! between them. The Reading Bookings feature picks the model, which
//! follows the assistant's unless the person chose another.

use std::sync::Arc;
use std::time::Duration;

use mailrs_ai::{AgentEvent, Conversation, NoTools, ProviderConfig};
use mailrs_sync::{Ask, Asking, BookingReader};

use crate::assistant;
use crate::settings::{AiSettings, Feature};
use crate::translation::{host_of, is_this_computer};

/// How long a read may take before it counts as failed.
const PATIENCE: Duration = Duration::from_secs(90);

pub struct ModelReader {
    ai: AiSettings,
}

/// The reader the settings call for, or `None` while Reading Bookings has
/// no model, so a feature that is off never asks one.
pub fn reader_for(ai: &AiSettings, demo: bool) -> Option<Arc<dyn BookingReader>> {
    if demo {
        return Some(Arc::new(DemoReader));
    }
    assistant::model_for(ai, Feature::Bookings).ok()?;
    Some(Arc::new(ModelReader { ai: ai.clone() }))
}

/// Who gets the mail, named, when the model runs anywhere but this
/// computer: what the card's footer says read it.
pub fn off_computer(ai: &AiSettings) -> Option<String> {
    match assistant::model_for(ai, Feature::Bookings).ok()? {
        ProviderConfig::Anthropic { .. } | ProviderConfig::ClaudeCode { .. } => {
            Some("Claude".to_string())
        }
        ProviderConfig::OpenAiCompatible { base_url, .. } => {
            host_of(&base_url).filter(|host| !is_this_computer(host))
        }
    }
}

impl BookingReader for ModelReader {
    fn ask(&self, ask: Ask) -> Asking<'_> {
        Box::pin(async move {
            let config = assistant::model_for(&self.ai, Feature::Bookings)?;
            let mut chat =
                Conversation::new(config, ask.system.to_string()).with_format(ask.schema);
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
                "name": "easyJet", "address": null,
                "start": "{day}T06:10:00+00:00", "end": "{day}T10:05:00+01:00",
                "from": "LIS", "to": "AMS", "code": "U2", "number": "7613",
                "passenger": "Dana Reyes", "seat": null, "baggage": "1 cabin bag",
                "amount": null, "currency": null,
                "manage_link": "https://easyjet.example/manage/K4M9TQX",
                "check_in_link": null, "track_link": null, "pay_link": null,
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
