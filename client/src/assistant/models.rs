//! The model menu of the assistant pane: the list a connection offers,
//! kept for a few minutes, and what the menu shows of it.

use std::time::{Duration, Instant};

use futures::FutureExt;
use futures::future::{LocalBoxFuture, Shared};
use mailrs_ai::{Model, ModelList, ProviderConfig};
use mailrs_domain::translate::{fill, gettext};

use super::words::model_label;
use crate::settings::{AiChange, AiProvider, AiSettings, Change, Choice, Feature, Use};

const MODEL_CACHE_AGE: Duration = Duration::from_secs(5 * 60);

/// A listing under way or finished, shared by every open of the menu.
pub type Request = Shared<LocalBoxFuture<'static, Result<ModelList, String>>>;

/// A bounded model-list cache for the current provider connection.
#[derive(Default)]
pub struct ModelCache {
    current: Option<(ProviderConfig, Instant, Request)>,
}

impl ModelCache {
    /// The listing for `config`: the one already under way or finished and
    /// young enough, else a new one from `load`. A failed listing is tried
    /// again on the next open.
    pub fn request(
        &mut self,
        config: ProviderConfig,
        now: Instant,
        load: impl FnOnce() -> LocalBoxFuture<'static, Result<ModelList, String>>,
    ) -> Request {
        if let Some((cached, since, request)) = &self.current
            && *cached == config
            && now.saturating_duration_since(*since) < MODEL_CACHE_AGE
            && !matches!(request.peek(), Some(Err(_)))
        {
            return request.clone();
        }
        let request = load().shared();
        self.current = Some((config, now, request.clone()));
        request
    }
}

/// Asks the connection for its models.
pub async fn list(config: &ProviderConfig) -> Result<ModelList, mailrs_ai::AiError> {
    mailrs_ai::list_models(config).await
}

/// What the menu says while the list is on its way.
pub fn waiting_note() -> String {
    gettext("Asking for the model list…")
}

/// The search field's name.
pub fn search_name() -> String {
    gettext("Search models")
}

/// The request that lists `provider`'s models: the assistant's settings
/// pointed at that connection with the model "list", which names none.
pub fn list_config(ai: &AiSettings, provider: AiProvider) -> Result<ProviderConfig, String> {
    let mut configured = ai.clone();
    configured.set_use(
        Feature::Assistant,
        Use::Model {
            connection: provider,
            model: "list".into(),
        },
    );
    super::model_for(&configured, Feature::Assistant)
}

/// One model in the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRow {
    /// What goes into the settings. Empty for a connection's own default.
    pub id: String,
    pub caption: String,
    /// Whether it is the assistant's model now.
    pub chosen: bool,
    /// What a search looks in, lower case.
    terms: String,
}

/// A connection's section of the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub heading: String,
    pub rows: Vec<ModelRow>,
    /// A line under the rows: why there are none, or what the list lacks.
    pub note: Option<String>,
}

impl Menu {
    /// The chosen model's id and caption, which the header shows.
    pub fn current(&self) -> Option<(String, String)> {
        self.rows
            .iter()
            .find(|row| row.chosen)
            .map(|row| (row.id.clone(), row.caption.clone()))
    }
}

/// The menu for `provider`'s listing. A model the settings name stays
/// listed and chosen though the provider no longer offers it, and a
/// connection with a default of its own lists that first.
pub fn menu(ai: &AiSettings, provider: AiProvider, found: Result<ModelList, String>) -> Menu {
    let heading = provider.label();
    let mut catalog = match found {
        Ok(catalog) => catalog,
        Err(problem) => {
            return Menu {
                heading,
                rows: Vec::new(),
                note: Some(problem),
            };
        }
    };
    let current = ai.model_on(provider).to_string();
    if !current.is_empty() && !catalog.models.iter().any(|m| m.id == current) {
        catalog.models.insert(0, Model::new(current.clone()));
    }
    if provider == AiProvider::ClaudeCode {
        catalog
            .models
            .insert(0, Model::named("", gettext("Claude Code's own default")));
    } else if matches!(provider, AiProvider::Grok | AiProvider::Copilot) {
        catalog.models.insert(
            0,
            Model::named(
                "",
                fill(&gettext("{tool}'s own default"), &[("tool", &heading)]),
            ),
        );
    }
    let rows: Vec<ModelRow> = catalog
        .models
        .into_iter()
        .map(|model| {
            let caption = if model.name.is_empty() {
                model_label(provider, &model.id)
            } else {
                model.name
            };
            ModelRow {
                chosen: ai.provider == provider && current == model.id,
                terms: format!("{caption} {} {heading}", model.id).to_lowercase(),
                id: model.id,
                caption,
            }
        })
        .collect();
    let note = if rows.is_empty() {
        Some(gettext("No models found."))
    } else {
        catalog.note
    };
    Menu {
        heading,
        rows,
        note,
    }
}

/// Whether a row shows for what the person typed in the search field.
pub fn matches(row: &ModelRow, query: &str) -> bool {
    row.terms.contains(&query.to_lowercase())
}

/// What picking `id` on `provider` changes, or nothing when it would not:
/// a turn runs, the assistant is on another connection, or the model is
/// already the one in use.
pub fn choose(ai: &AiSettings, provider: AiProvider, id: &str, running: bool) -> Option<Change> {
    if running || ai.provider != provider || ai.model_on(provider) == id {
        return None;
    }
    Some(Change::Ai(AiChange::Use {
        feature: Feature::Assistant,
        choice: Use::Model {
            connection: provider,
            model: id.to_string(),
        },
    }))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use futures::FutureExt;
    use mailrs_ai::{Model, ModelList};

    use super::*;
    use crate::settings::{AiChange, Change, Feature, Use};

    fn config(key: &str) -> ProviderConfig {
        ProviderConfig::Anthropic {
            api_key: key.into(),
            model: "list".into(),
        }
    }

    #[test]
    fn repeated_opens_share_a_request_and_credentials_and_age_invalidate_it() {
        futures::executor::block_on(async {
            let mut cache = ModelCache::default();
            let now = Instant::now();
            let loads = Rc::new(Cell::new(0));
            let load = || {
                let loads = Rc::clone(&loads);
                async move {
                    loads.set(loads.get() + 1);
                    Ok(ModelList::new(vec![Model::new("test-model")]))
                }
                .boxed_local()
            };
            let first = cache.request(config("one"), now, load);
            let second = cache.request(config("one"), now, load);
            assert_eq!(first.await.unwrap(), second.await.unwrap());
            assert_eq!(
                loads.get(),
                1,
                "reopening during a request shares the fetch"
            );
            cache.request(config("one"), now, load).await.unwrap();
            assert_eq!(loads.get(), 1, "reopening a completed list uses the cache");
            cache.request(config("two"), now, load).await.unwrap();
            assert_eq!(
                loads.get(),
                2,
                "changed credentials fetch their own catalog"
            );
            cache
                .request(config("two"), now + MODEL_CACHE_AGE, load)
                .await
                .unwrap();
            assert_eq!(loads.get(), 3, "expired lists refresh");
        });
    }

    #[test]
    fn a_failed_listing_can_be_retried_on_the_next_open() {
        futures::executor::block_on(async {
            let mut cache = ModelCache::default();
            let now = Instant::now();
            assert!(
                cache
                    .request(config("one"), now, || async { Err("offline".into()) }
                        .boxed_local())
                    .await
                    .is_err()
            );
            let result = cache
                .request(config("one"), now, || {
                    async { Ok(ModelList::default()) }.boxed_local()
                })
                .await;
            assert!(result.is_ok());
        });
    }

    fn ai(provider: AiProvider, model: &str) -> AiSettings {
        let mut ai = AiSettings {
            provider,
            ..AiSettings::default()
        };
        match provider {
            AiProvider::Local => ai.local_model = model.into(),
            AiProvider::Anthropic => ai.anthropic_model = model.into(),
            AiProvider::ClaudeCode => ai.claude_model = model.into(),
            _ => {}
        }
        ai
    }

    fn list(ids: &[&str]) -> ModelList {
        ModelList::new(ids.iter().map(|id| Model::new(*id)).collect())
    }

    fn captions(menu: &Menu) -> Vec<(&str, bool)> {
        menu.rows
            .iter()
            .map(|row| (row.caption.as_str(), row.chosen))
            .collect()
    }

    #[test]
    fn the_menu_names_the_connection_and_marks_the_current_model() {
        let menu = menu(
            &ai(AiProvider::Anthropic, "claude-haiku-5-5"),
            AiProvider::Anthropic,
            Ok(list(&["claude-opus-5", "claude-haiku-5-5"])),
        );
        assert_eq!(menu.heading, "Anthropic API");
        assert_eq!(
            captions(&menu),
            [("Claude Opus 5", false), ("Claude Haiku 5.5", true)]
        );
        assert_eq!(menu.note, None);
    }

    #[test]
    fn a_name_the_provider_gave_beats_the_id() {
        let found = ModelList::new(vec![Model::named("m1", "The First")]);
        let menu = menu(&ai(AiProvider::Local, "m1"), AiProvider::Local, Ok(found));
        assert_eq!(captions(&menu), [("The First", true)]);
        assert_eq!(
            menu.current(),
            Some(("m1".to_string(), "The First".to_string()))
        );
    }

    #[test]
    fn a_pinned_model_missing_from_the_catalog_is_still_listed_and_chosen() {
        let menu = menu(
            &ai(AiProvider::Local, "my-pinned"),
            AiProvider::Local,
            Ok(list(&["other"])),
        );
        assert_eq!(captions(&menu), [("my-pinned", true), ("other", false)]);
    }

    #[test]
    fn claude_code_lists_its_own_default_first() {
        let menu = menu(
            &ai(AiProvider::ClaudeCode, ""),
            AiProvider::ClaudeCode,
            Ok(list(&["sonnet"])),
        );
        assert_eq!(
            captions(&menu),
            [
                ("Claude Code's own default", true),
                ("Claude Sonnet", false)
            ]
        );
        assert_eq!(menu.rows[0].id, "");
    }

    #[test]
    fn grok_and_copilot_list_their_own_default_first() {
        let mut settings = ai(AiProvider::Grok, "");
        settings.provider = AiProvider::Grok;
        let menu = menu(&settings, AiProvider::Grok, Ok(list(&["grok-4"])));
        assert_eq!(menu.rows[0].caption, "Grok's own default");
        assert_eq!(menu.rows[0].id, "");
    }

    #[test]
    fn an_empty_list_says_no_models_were_found() {
        let menu = menu(
            &ai(AiProvider::Local, ""),
            AiProvider::Local,
            Ok(ModelList::default()),
        );
        assert!(menu.rows.is_empty());
        assert_eq!(menu.note.as_deref(), Some("No models found."));
    }

    #[test]
    fn a_note_from_the_provider_rides_with_the_rows() {
        let found = ModelList::with_note(vec![Model::new("m1")], "Only some models are shown.");
        let menu = menu(&ai(AiProvider::Local, "m1"), AiProvider::Local, Ok(found));
        assert_eq!(menu.rows.len(), 1);
        assert_eq!(menu.note.as_deref(), Some("Only some models are shown."));
    }

    #[test]
    fn a_failure_is_the_note_and_leaves_no_rows() {
        let menu = menu(
            &ai(AiProvider::Local, "m1"),
            AiProvider::Local,
            Err("offline".into()),
        );
        assert!(menu.rows.is_empty());
        assert_eq!(menu.note.as_deref(), Some("offline"));
    }

    #[test]
    fn search_matches_the_caption_the_id_and_the_connection() {
        let menu = menu(
            &ai(AiProvider::Anthropic, ""),
            AiProvider::Anthropic,
            Ok(list(&["claude-haiku-5-5"])),
        );
        let row = &menu.rows[0];
        for query in ["", "haiku", "HAIKU", "5.5", "claude-haiku-5-5", "anthropic"] {
            assert!(matches(row, query), "{query}");
        }
        assert!(!matches(row, "opus"));
    }

    #[test]
    fn the_list_asks_the_connection_for_its_models_by_name() {
        let local = list_config(&ai(AiProvider::Local, "a-model"), AiProvider::Local).unwrap();
        assert!(matches!(
            local,
            ProviderConfig::OpenAiCompatible { ref model, .. } if model == "list"
        ));
        assert!(list_config(&ai(AiProvider::Off, ""), AiProvider::Off).is_err());
    }

    #[test]
    fn choosing_a_model_changes_the_connections_model() {
        let settings = ai(AiProvider::Local, "old");
        let change = choose(&settings, AiProvider::Local, "new", false);
        assert!(matches!(
            change,
            Some(Change::Ai(AiChange::Use {
                feature: Feature::Assistant,
                choice: Use::Model { connection: AiProvider::Local, ref model },
            })) if model == "new"
        ));
    }

    #[test]
    fn choosing_is_ignored_while_a_turn_runs_for_another_connection_or_the_same_model() {
        let settings = ai(AiProvider::Local, "old");
        assert!(choose(&settings, AiProvider::Local, "new", true).is_none());
        assert!(choose(&settings, AiProvider::Anthropic, "new", false).is_none());
        assert!(choose(&settings, AiProvider::Local, "old", false).is_none());
    }
}
