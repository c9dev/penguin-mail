//! The hosted model APIs the app can reach with a key, and what each one
//! needs that the others do not.

use serde::{Deserialize, Serialize};

/// A hosted API chosen under "API Key". OpenAI goes through the Responses
/// API; the others speak OpenAI's chat completions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApiProvider {
    #[serde(rename = "openai")]
    OpenAi,
    Xai,
    Gemini,
    Mistral,
    #[serde(rename = "openrouter")]
    OpenRouter,
    Groq,
    #[serde(rename = "deepseek")]
    DeepSeek,
    Together,
    Fireworks,
    Cerebras,
    #[serde(rename = "aiapi-network")]
    AiApi,
}

impl ApiProvider {
    pub const ALL: [ApiProvider; 11] = [
        ApiProvider::OpenAi,
        ApiProvider::Xai,
        ApiProvider::Gemini,
        ApiProvider::Mistral,
        ApiProvider::OpenRouter,
        ApiProvider::Groq,
        ApiProvider::DeepSeek,
        ApiProvider::Together,
        ApiProvider::Fireworks,
        ApiProvider::Cerebras,
        ApiProvider::AiApi,
    ];

    /// The provider's name, as it writes it. Brand names are not translated.
    pub fn name(self) -> &'static str {
        match self {
            ApiProvider::OpenAi => "OpenAI",
            ApiProvider::Xai => "xAI",
            ApiProvider::Gemini => "Google Gemini",
            ApiProvider::Mistral => "Mistral",
            ApiProvider::OpenRouter => "OpenRouter",
            ApiProvider::Groq => "Groq",
            ApiProvider::DeepSeek => "DeepSeek",
            ApiProvider::Together => "Together",
            ApiProvider::Fireworks => "Fireworks",
            ApiProvider::Cerebras => "Cerebras",
            ApiProvider::AiApi => "AI API (aiapi.network)",
        }
    }

    pub fn base_url(self) -> &'static str {
        match self {
            ApiProvider::OpenAi => "https://api.openai.com/v1",
            ApiProvider::Xai => "https://api.x.ai/v1",
            ApiProvider::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai",
            ApiProvider::Mistral => "https://api.mistral.ai/v1",
            ApiProvider::OpenRouter => "https://openrouter.ai/api/v1",
            ApiProvider::Groq => "https://api.groq.com/openai/v1",
            ApiProvider::DeepSeek => "https://api.deepseek.com",
            ApiProvider::Together => "https://api.together.ai/v1",
            ApiProvider::Fireworks => "https://api.fireworks.ai/inference/v1",
            ApiProvider::Cerebras => "https://api.cerebras.ai/v1",
            ApiProvider::AiApi => "https://api.aiapi.network/v1",
        }
    }

    /// The variable the provider's own tools read the key from.
    pub fn env_var(self) -> &'static str {
        match self {
            ApiProvider::OpenAi => "OPENAI_API_KEY",
            ApiProvider::Xai => "XAI_API_KEY",
            ApiProvider::Gemini => "GEMINI_API_KEY",
            ApiProvider::Mistral => "MISTRAL_API_KEY",
            ApiProvider::OpenRouter => "OPENROUTER_API_KEY",
            ApiProvider::Groq => "GROQ_API_KEY",
            ApiProvider::DeepSeek => "DEEPSEEK_API_KEY",
            ApiProvider::Together => "TOGETHER_API_KEY",
            ApiProvider::Fireworks => "FIREWORKS_API_KEY",
            ApiProvider::Cerebras => "CEREBRAS_API_KEY",
            ApiProvider::AiApi => "AIAPI_NETWORK_API_KEY",
        }
    }

    /// The key from the environment, when it holds one.
    pub fn env_key(self) -> Option<String> {
        std::env::var(self.env_var())
            .ok()
            .map(|key| key.trim().to_string())
            .filter(|key| !key.is_empty())
    }

    /// The keyring entry that holds this provider's key.
    pub fn key_name(self) -> String {
        format!("api-{}", self.slug())
    }

    fn slug(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default()
    }

    /// Whether a request may carry `reasoning_effort: "none"` for `model`.
    /// Each provider takes it on a few models and answers 400 on the rest,
    /// so the field goes only where the provider's documentation says it
    /// works. The chat client still drops it once if a server refuses it.
    pub(crate) fn takes_no_reasoning(self, model: &str) -> bool {
        match self {
            ApiProvider::Xai => model.starts_with("grok-4.3"),
            ApiProvider::Gemini => model.contains("2.5"),
            ApiProvider::Mistral | ApiProvider::OpenRouter => true,
            ApiProvider::Groq => model.contains("qwen3.8-27b"),
            ApiProvider::Cerebras => model.contains("qwen-3.8-27b"),
            ApiProvider::AiApi => matches!(model, "glm-5.3-flash" | "gpt-6.1-terra"),
            ApiProvider::OpenAi
            | ApiProvider::DeepSeek
            | ApiProvider::Together
            | ApiProvider::Fireworks => false,
        }
    }

    /// Whether `id` from the provider's model list is a chat model. OpenAI
    /// and AI API list embeddings, speech and image models in the same answer.
    pub(crate) fn lists(self, id: &str) -> bool {
        const NOT_CHAT: [&str; 9] = [
            "embedding",
            "tts",
            "whisper",
            "dall-e",
            "image",
            "audio",
            "realtime",
            "transcribe",
            "moderation",
        ];
        !matches!(self, ApiProvider::OpenAi | ApiProvider::AiApi)
            || !NOT_CHAT.iter().any(|word| id.contains(word))
    }
}
