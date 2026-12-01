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
pub fn reader_for(ai: &AiSettings) -> Option<Arc<dyn BookingReader>> {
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
