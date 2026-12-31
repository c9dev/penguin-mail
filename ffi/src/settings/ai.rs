//! The AI page's safety, reasoning, conversation, language and Always
//! Allowed groups, as `mailrs_client::preferences::ai` describes them.

use mailrs_client::preferences::ai::connections::{self as conn, Entered};
use mailrs_client::preferences::ai::mcp as servers;
use mailrs_client::preferences::ai::skills as skill_group;
use mailrs_client::preferences::ai::{self, Value, web as websearch};
use mailrs_client::settings::{AiProvider, AiSettings};
use mailrs_domain::translate::{fill, gettext};

use super::SettingsHandle;
use super::panes::{PaneGroup, groups};
use crate::error::FfiError;

/// What a control on the AI page hands back.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AiValue {
    On { on: bool },
    Count { count: u32 },
    Index { index: u32 },
    Text { text: String },
}

impl From<AiValue> for Value {
    fn from(value: AiValue) -> Value {
        match value {
            AiValue::On { on } => Value::On(on),
            AiValue::Count { count } => Value::Count(count as usize),
            AiValue::Index { index } => Value::Index(index as usize),
            AiValue::Text { text } => Value::Text(text),
        }
    }
}

/// One tool answered Always Allow.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AllowedToolData {
    /// What to hand back under the `ask-again` key.
    pub key: String,
    pub tool: String,
    pub source: String,
    pub ask_again: String,
    /// What the Ask Again button is called for a screen reader.
    pub ask_again_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AllowedData {
    pub title: String,
    pub description: String,
    /// Empty hides the group.
    pub tools: Vec<AllowedToolData>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AiLanguageData {
    pub title: String,
    pub description: String,
    pub labels: Vec<String>,
    pub selected: u32,
    /// The index of Other, which shows the name field.
    pub other: u32,
    pub name_title: String,
    pub name: String,
    pub shows_name: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoundsData {
    pub key: String,
    pub title: String,
    pub line: String,
    pub value: u32,
    pub min: u32,
    pub max: u32,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AiConversationData {
    pub title: String,
    pub details: PaneGroup,
    pub rounds: RoundsData,
}

/// The groups of the AI page this module owns, top to bottom as the GTK
/// page shows them.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AiPageData {
    pub safety: PaneGroup,
    pub allowed: AllowedData,
    pub language: AiLanguageData,
    pub reasoning: PaneGroup,
    pub conversation: AiConversationData,
}

fn one(group: mailrs_client::preferences::pane::Group) -> PaneGroup {
    groups(vec![group]).remove(0)
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

impl From<ai::Page> for AiPageData {
    fn from(page: ai::Page) -> AiPageData {
        AiPageData {
            safety: one(page.safety),
            allowed: AllowedData {
                title: page.allowed.title,
                description: page.allowed.description,
                tools: page
                    .allowed
                    .tools
                    .into_iter()
                    .map(|t| AllowedToolData {
                        key: t.key,
                        tool: t.tool,
                        source: t.source,
                        ask_again: t.ask_again,
                        ask_again_name: t.ask_again_name,
                    })
                    .collect(),
            },
            language: AiLanguageData {
                title: page.language.title,
                description: page.language.description,
                labels: page.language.labels,
                selected: count(page.language.selected),
                other: count(page.language.other),
                name_title: page.language.name_title,
                name: page.language.name,
                shows_name: page.language.shows_name,
            },
            reasoning: one(page.reasoning),
            conversation: AiConversationData {
                title: page.conversation.title,
                details: one(page.conversation.details),
                rounds: RoundsData {
                    key: page.conversation.rounds.key,
                    title: page.conversation.rounds.title,
                    line: page.conversation.rounds.line,
                    value: count(page.conversation.rounds.value),
                    min: count(page.conversation.rounds.min),
                    max: count(page.conversation.rounds.max),
                },
            },
        }
    }
}

#[uniffi::export]
impl SettingsHandle {
    /// The AI page's safety, reasoning, conversation, language and Always
    /// Allowed groups.
    pub async fn ai_page(&self) -> Result<AiPageData, FfiError> {
        self.ask(|owned, _| Box::pin(async move { ai::page(&owned.settings.settings()).into() }))
            .await
    }

    /// Makes the change the control `key` stands for, and answers the page
    /// as it reads afterward. A language name that fails its check, and a
    /// key or value the page does not offer, answer Failed with words for
    /// the person and change nothing; Other changes nothing yet.
    pub async fn ai_change(&self, key: String, value: AiValue) -> Result<AiPageData, FfiError> {
        let made = self
            .ask(move |owned, _| {
                Box::pin(async move {
                    if let Some(change) = ai::change(&key, value.into())? {
                        owned.change_settings(change);
                    }
                    Ok::<AiPageData, String>(ai::page(&owned.settings.settings()).into())
                })
            })
            .await?;
        made.map_err(FfiError::failed)
    }
}

/// What the sheet shows in its fields, which Test and the model list use
/// over what was saved.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct EnteredData {
    pub base_url: String,
    pub local_key: String,
    pub anthropic_key: String,
    /// The hosted API shown, by its place in the list the connection offers.
    pub api_provider: Option<u32>,
    pub api_key: String,
}

impl From<EnteredData> for Entered {
    fn from(e: EnteredData) -> Entered {
        Entered {
            base_url: e.base_url,
            local_key: e.local_key,
            anthropic_key: e.anthropic_key,
            api_provider: e.api_provider.map(|at| at as usize),
            api_key: e.api_key,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AddressFieldData {
    pub title: String,
    pub value: String,
}

/// A key field: whether a key is saved, never the key.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct KeyFieldData {
    pub title: String,
    pub saved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProviderFieldData {
    pub title: String,
    pub labels: Vec<String>,
    pub selected: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConnectionRowData {
    pub key: String,
    pub label: String,
    pub subtitle: String,
    pub address: Option<AddressFieldData>,
    pub key_field: Option<KeyFieldData>,
    pub provider: Option<ProviderFieldData>,
    pub test_title: String,
    pub test_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConnectionsData {
    pub title: String,
    pub description: String,
    /// The Found group's title and its looking line, given with the
    /// connections so the group has its words before the look finishes.
    pub found_title: String,
    pub found_looking: String,
    pub rows: Vec<ConnectionRowData>,
}

impl From<conn::Connections> for ConnectionsData {
    fn from(c: conn::Connections) -> ConnectionsData {
        let found = conn::found_group(&[]);
        ConnectionsData {
            title: c.title,
            description: c.description,
            found_title: found.title,
            found_looking: found.looking,
            rows: c
                .rows
                .into_iter()
                .map(|r| ConnectionRowData {
                    key: r.key,
                    label: r.label,
                    subtitle: r.subtitle,
                    address: r.address.map(|a| AddressFieldData {
                        title: a.title,
                        value: a.value,
                    }),
                    key_field: r.key_field.map(|k| KeyFieldData {
                        title: k.title,
                        saved: k.saved,
                    }),
                    provider: r.provider.map(|p| ProviderFieldData {
                        title: p.title,
                        labels: p.labels,
                        selected: count(p.selected),
                    }),
                    test_title: r.test_title,
                    test_label: r.test_label,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UseRowData {
    pub key: String,
    pub title: String,
    pub description: String,
    pub connection_title: String,
    pub connections: Vec<String>,
    pub selected: u32,
    pub model_title: String,
    pub model: String,
    pub shows_model: bool,
    pub picker_title: String,
    pub search_title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UsedForData {
    pub title: String,
    pub description: String,
    pub rows: Vec<UseRowData>,
}

impl From<conn::UsedFor> for UsedForData {
    fn from(u: conn::UsedFor) -> UsedForData {
        UsedForData {
            title: u.title,
            description: u.description,
            rows: u
                .rows
                .into_iter()
                .map(|r| UseRowData {
                    key: r.key,
                    title: r.title,
                    description: r.description,
                    connection_title: r.connection_title,
                    connections: r.connections,
                    selected: count(r.selected),
                    model_title: r.model_title,
                    model: r.model,
                    shows_model: r.shows_model,
                    picker_title: r.picker_title,
                    search_title: r.search_title,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PickRowData {
    pub id: String,
    pub name: String,
    pub alias: bool,
    pub chosen: bool,
    pub subtitle: Option<String>,
}

/// What a feature's model picker offers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ModelPickerData {
    pub rows: Vec<PickRowData>,
    pub note: Option<String>,
    pub searchable: bool,
}

impl From<conn::Picker> for ModelPickerData {
    fn from(p: conn::Picker) -> ModelPickerData {
        ModelPickerData {
            rows: p
                .rows
                .into_iter()
                .map(|r| PickRowData {
                    id: r.id,
                    name: r.name,
                    alias: r.alias,
                    chosen: r.chosen,
                    subtitle: r.subtitle,
                })
                .collect(),
            note: p.note,
            searchable: p.searchable,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FoundRowData {
    pub label: String,
    pub subtitle: String,
    pub usable: bool,
    pub use_label: String,
    pub use_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FoundData {
    pub title: String,
    pub looking: String,
    pub nothing_title: String,
    pub nothing_line: String,
    pub rows: Vec<FoundRowData>,
}

impl From<conn::FoundGroup> for FoundData {
    fn from(g: conn::FoundGroup) -> FoundData {
        FoundData {
            title: g.title,
            looking: g.looking,
            nothing_title: g.nothing_title,
            nothing_line: g.nothing_line,
            rows: g
                .rows
                .into_iter()
                .map(|r| FoundRowData {
                    label: r.label,
                    subtitle: r.subtitle,
                    usable: r.usable,
                    use_label: r.use_label,
                    use_name: r.use_name,
                })
                .collect(),
        }
    }
}

fn not_a_connection(key: &str) -> FfiError {
    FfiError::failed(format!("There is no connection called {key:?}."))
}

#[uniffi::export]
impl SettingsHandle {
    /// The Connections group, with where each program was found and which
    /// keys are saved. A key itself is never in it.
    pub async fn ai_connections(&self) -> Result<ConnectionsData, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move {
                conn::connections(&owned.settings.settings().ai, &conn::Where::look()).into()
            })
        })
        .await
    }

    /// The Used For group.
    pub async fn ai_used_for(&self) -> Result<UsedForData, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move { conn::used_for(&owned.settings.settings().ai).into() })
        })
        .await
    }

    /// Tests `connection` with what the sheet shows in `entered`, over what
    /// was saved, and answers the words for the toast. A handle closed
    /// before the answer ends the call Closed, and nothing is said.
    pub async fn ai_test(
        &self,
        connection: String,
        entered: EnteredData,
    ) -> Result<String, FfiError> {
        let Some(which) = conn::connection_of(&connection) else {
            return Err(not_a_connection(&connection));
        };
        self.ask(move |owned, _| {
            Box::pin(async move {
                let ai = owned.settings.settings().ai;
                let entered = Entered::from(entered);
                let config = match conn::test_config(&ai, &entered, which) {
                    Ok(config) => config,
                    Err(problem) => return problem,
                };
                let tested = owned
                    .core
                    .call(async move { conn::test(&config).await })
                    .await;
                match tested {
                    Ok(answer) => keep_answered(&owned, &ai, &entered, which)
                        .await
                        .err()
                        .unwrap_or_else(|| conn::test_words(Ok(answer))),
                    Err(err) => conn::test_words(Err(
                        mailrs_client::preferences::ai::connections::AiError::Other(
                            err.to_string(),
                        ),
                    )),
                }
            })
        })
        .await
    }

    /// Saves the key typed for `connection`, or removes it when the text is
    /// empty, and answers the words for the toast. `provider` is the hosted
    /// API shown, for the API Key connection. A connection with no key
    /// answers Failed.
    pub async fn ai_save_key(
        &self,
        connection: String,
        provider: Option<u32>,
        text: String,
    ) -> Result<String, FfiError> {
        let Some(which) = conn::connection_of(&connection) else {
            return Err(not_a_connection(&connection));
        };
        self.ask(move |owned, _| {
            Box::pin(async move {
                let ai = owned.settings.settings().ai;
                let name = conn::key_name(&ai, which, provider.map(|at| at as usize))
                    .ok_or_else(|| not_a_connection(&connection))?;
                Ok::<_, FfiError>(kept_words(&owned, name, text).await)
            })
        })
        .await?
    }

    /// What `feature` can run on at `connection` as the sheet shows it:
    /// the provider's own list, or why there is none.
    pub async fn ai_models(
        &self,
        feature: String,
        entered: EnteredData,
    ) -> Result<ModelPickerData, FfiError> {
        let Some(which) = conn::feature_of(&feature) else {
            return Err(FfiError::failed(format!(
                "There is no feature called {feature:?}."
            )));
        };
        self.ask(move |owned, _| {
            Box::pin(async move {
                let ai = owned.settings.settings().ai;
                let (connection, chosen) = ai.resolved(which);
                let entered = Entered::from(entered);
                let listed = match conn::listing_config(&ai, &entered, connection) {
                    Err(problem) => Err(problem),
                    Ok(config) => owned
                        .core
                        .call(async move { mailrs_client::assistant::models::list(&config).await })
                        .await
                        .map_err(|err| conn::sentence(&err)),
                };
                let kept = match &listed {
                    Ok(_) => keep_answered(&owned, &ai, &entered, connection).await,
                    Err(_) => Ok(()),
                };
                let mut picker = conn::picker(connection, &chosen, listed);
                if let Err(problem) = kept {
                    picker.note = Some(problem);
                }
                picker.into()
            })
        })
        .await
    }

    /// Moves `feature` to its `index`th connection.
    pub async fn ai_choose_use(
        &self,
        feature: String,
        index: u32,
    ) -> Result<UsedForData, FfiError> {
        let Some(which) = conn::feature_of(&feature) else {
            return Err(FfiError::failed(format!(
                "There is no feature called {feature:?}."
            )));
        };
        self.ask(move |owned, _| {
            Box::pin(async move {
                let ai = owned.settings.settings().ai;
                if let Some(change) = conn::choose_use(&ai, which, index as usize) {
                    owned.change_settings(change);
                }
                conn::used_for(&owned.settings.settings().ai).into()
            })
        })
        .await
    }

    /// Sets the model `feature` runs on, as typed or picked.
    pub async fn ai_choose_model(
        &self,
        feature: String,
        model: String,
    ) -> Result<UsedForData, FfiError> {
        let Some(which) = conn::feature_of(&feature) else {
            return Err(FfiError::failed(format!(
                "There is no feature called {feature:?}."
            )));
        };
        self.ask(move |owned, _| {
            Box::pin(async move {
                let ai = owned.settings.settings().ai;
                if let Some(change) = conn::choose_model(&ai, which, &model) {
                    owned.change_settings(change);
                }
                conn::used_for(&owned.settings.settings().ai).into()
            })
        })
        .await
    }

    /// Looks for local servers, coding-agent tools and API keys on this
    /// computer. Use picks from what this found.
    pub async fn ai_found(&self) -> Result<FoundData, FfiError> {
        self.ask(|owned, open| {
            Box::pin(async move {
                let found = owned
                    .core
                    .call(async {
                        Ok::<_, anyhow::Error>(
                            mailrs_client::preferences::ai::connections::detect().await,
                        )
                    })
                    .await
                    .unwrap_or_default();
                let data = conn::found_group(&found).into();
                *open.found.borrow_mut() = found;
                data
            })
        })
        .await
    }

    /// Sets up the `index`th thing [`SettingsHandle::ai_found`] found and
    /// puts the assistant on it. Failed for one that is not there or is not
    /// signed in.
    pub async fn ai_use_found(&self, index: u32) -> Result<(), FfiError> {
        self.ask(move |owned, open| {
            Box::pin(async move {
                let item = open.found.borrow().get(index as usize).cloned();
                let Some(item) = item.filter(|item| item.sign_in.is_none()) else {
                    return Err(FfiError::failed("That is not something to use."));
                };
                let used = conn::use_found(&item);
                // The connection is saved first, so moving the assistant
                // onto it picks up the model just found.
                for (name, key) in &used.keys {
                    mailrs_client::assistant::save_key(name, key);
                }
                for change in used.changes {
                    owned.change_settings(change);
                }
                if let Some(change) =
                    conn::move_assistant(&owned.settings.settings().ai, used.connection)
                {
                    owned.change_settings(change);
                }
                Ok(())
            })
        })
        .await?
    }
}

#[cfg(feature = "fake")]
impl SettingsHandle {
    /// Makes the look for servers find one local server, for this crate's
    /// tests: `detect` probes real ports.
    pub async fn fake_found(&self, label: String, base_url: String, models: Vec<String>) {
        let _ = self
            .ask(move |_, open| {
                Box::pin(async move {
                    *open.found.borrow_mut() = vec![conn::fake_server(label, base_url, models)];
                })
            })
            .await;
    }
}

/// A key field of Web Search: whether a key is saved, never the key.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WebKeyData {
    /// What `ai_save_web_key` takes.
    pub key: String,
    pub title: String,
    pub saved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WebShowsData {
    pub brave: bool,
    pub searxng: bool,
    pub keenable: bool,
    pub test: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WebData {
    pub title: String,
    pub description: String,
    pub engine_title: String,
    pub engines: Vec<String>,
    pub selected: u32,
    pub brave: WebKeyData,
    pub searxng: AddressFieldData,
    pub keenable: WebKeyData,
    pub test_title: String,
    pub test_line: String,
    pub test_label: String,
    pub searching: String,
    pub shows: WebShowsData,
}

impl From<websearch::Web> for WebData {
    fn from(w: websearch::Web) -> WebData {
        let key = |k: websearch::KeyRow| WebKeyData {
            key: k.key,
            title: k.title,
            saved: k.saved,
        };
        WebData {
            title: w.title,
            description: w.description,
            engine_title: w.engine_title,
            engines: w.engines,
            selected: count(w.selected),
            brave: key(w.brave),
            searxng: AddressFieldData {
                title: w.searxng.title,
                value: w.searxng.value,
            },
            keenable: key(w.keenable),
            test_title: w.test.title,
            test_line: w.test.line,
            test_label: w.test.label,
            searching: w.test.searching,
            shows: WebShowsData {
                brave: w.shows.brave,
                searxng: w.shows.searxng,
                keenable: w.shows.keenable,
                test: w.shows.test,
            },
        }
    }
}

fn web_page(owned: &crate::owner::Owned) -> WebData {
    let found = conn::Where::look();
    websearch::web(&owned.settings.settings().ai, |name| found.has_key(name)).into()
}

#[uniffi::export]
impl SettingsHandle {
    /// The Web Search group.
    pub async fn ai_web(&self) -> Result<WebData, FfiError> {
        self.ask(|owned, _| Box::pin(async move { web_page(&owned) }))
            .await
    }

    /// Chooses what a local model searches with, by its place in
    /// `engines`, and answers the group again.
    pub async fn ai_choose_engine(&self, index: u32) -> Result<WebData, FfiError> {
        self.ai_web_change(ai::key::WEB_ENGINE, Value::Index(index as usize))
            .await
    }

    /// Sets the SearXNG server's address and answers the group again.
    pub async fn ai_set_searxng(&self, address: String) -> Result<WebData, FfiError> {
        self.ai_web_change(ai::key::SEARXNG_URL, Value::Text(address))
            .await
    }

    /// Saves the key typed in a Web Search key field, or removes it when
    /// empty, and answers the words for the toast.
    pub async fn ai_save_web_key(&self, key: String, text: String) -> Result<String, FfiError> {
        let Some(name) = websearch::save_key_name(&key) else {
            return Err(FfiError::failed(format!("There is no key field {key:?}.")));
        };
        self.ask(move |owned, _| {
            Box::pin(async move { kept_words(&owned, name.to_string(), text).await })
        })
        .await
    }

    /// Runs one search with the engine chosen and `address` as the SearXNG
    /// address the sheet shows, applied or not, and answers the words for
    /// the row under it. A handle closed before the search answers ends
    /// the call Closed, and nothing is said.
    pub async fn ai_test_search(&self, address: String) -> Result<String, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let engine =
                    match websearch::engine_for_test(&owned.settings.settings().ai, &address) {
                        Ok(engine) => engine,
                        Err(problem) => return problem,
                    };
                let result = owned
                    .core
                    .call(async move {
                        websearch::test_search(engine)
                            .await
                            .map_err(anyhow::Error::msg)
                    })
                    .await
                    .map_err(|err| err.to_string());
                websearch::test_words(result)
            })
        })
        .await
    }
}

impl SettingsHandle {
    async fn ai_web_change(&self, key: &'static str, value: Value) -> Result<WebData, FfiError> {
        let made = self
            .ask(move |owned, _| {
                Box::pin(async move {
                    if let Some(change) = ai::change(key, value)? {
                        owned.change_settings(change);
                    }
                    Ok::<WebData, String>(web_page(&owned))
                })
            })
            .await?;
        made.map_err(FfiError::failed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpRowData {
    pub name: String,
    pub summary: String,
    pub status: String,
    pub enabled: bool,
    pub use_name: String,
    pub edit_label: String,
    pub edit_name: String,
    pub remove_label: String,
    pub remove_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpData {
    pub title: String,
    pub count_line: String,
    pub about_title: String,
    pub about_line: String,
    pub add_label: String,
    pub rows: Vec<McpRowData>,
}

impl From<servers::Mcp> for McpData {
    fn from(m: servers::Mcp) -> McpData {
        McpData {
            title: m.title,
            count_line: m.count_line,
            about_title: m.about_title,
            about_line: m.about_line,
            add_label: m.add_label,
            rows: m
                .rows
                .into_iter()
                .map(|r| McpRowData {
                    name: r.name,
                    summary: r.summary,
                    status: r.status,
                    enabled: r.enabled,
                    use_name: r.use_name,
                    edit_label: r.edit_label,
                    edit_name: r.edit_name,
                    remove_label: r.remove_label,
                    remove_name: r.remove_name,
                })
                .collect(),
        }
    }
}

/// How a server connects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum McpKindData {
    Command,
    Url,
}

impl From<McpKindData> for servers::Kind {
    fn from(kind: McpKindData) -> servers::Kind {
        match kind {
            McpKindData::Command => servers::Kind::Command,
            McpKindData::Url => servers::Kind::Url,
        }
    }
}

impl From<servers::Kind> for McpKindData {
    fn from(kind: servers::Kind) -> McpKindData {
        match kind {
            servers::Kind::Command => McpKindData::Command,
            servers::Kind::Url => McpKindData::Url,
        }
    }
}

/// What the token field says: untouched, or typed (empty removes it).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum McpTokenData {
    Keep,
    Set { text: String },
}

/// What the editor's fields hold.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpInputData {
    pub name: String,
    pub kind: McpKindData,
    pub command_line: String,
    pub url: String,
    pub token: McpTokenData,
}

impl From<McpInputData> for servers::Input {
    fn from(i: McpInputData) -> servers::Input {
        servers::Input {
            name: i.name,
            kind: i.kind.into(),
            command_line: i.command_line,
            url: i.url,
            token: match i.token {
                McpTokenData::Keep => servers::Token::Keep,
                McpTokenData::Set { text } => servers::Token::Set(text),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpValuesData {
    pub name: String,
    pub kind: McpKindData,
    pub command_line: String,
    pub url: String,
    pub token_saved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpEditorData {
    pub title: String,
    pub save_label: String,
    pub cancel_label: String,
    pub description: String,
    pub name_title: String,
    pub kind_title: String,
    pub kinds: Vec<String>,
    pub command_title: String,
    pub url_title: String,
    pub token_title: String,
    pub test_title: String,
    pub test_label: String,
    pub connecting: String,
    pub values: McpValuesData,
}

impl From<servers::Editor> for McpEditorData {
    fn from(e: servers::Editor) -> McpEditorData {
        McpEditorData {
            title: e.title,
            save_label: e.save_label,
            cancel_label: e.cancel_label,
            description: e.description,
            name_title: e.name_title,
            kind_title: e.kind_title,
            kinds: e.kinds,
            command_title: e.command_title,
            url_title: e.url_title,
            token_title: e.token_title,
            test_title: e.test_title,
            test_label: e.test_label,
            connecting: e.connecting,
            values: McpValuesData {
                name: e.values.name,
                kind: e.values.kind.into(),
                command_line: e.values.command_line,
                url: e.values.url,
                token_saved: e.values.token_saved,
            },
        }
    }
}

fn mcp_page(owned: &crate::owner::Owned) -> McpData {
    servers::mcp(&owned.settings.settings(), |name| {
        mailrs_client::assistant::sources::mcp::registry().status(name)
    })
    .into()
}

/// Runs a keyring job where it may wait, off the thread that owns the app.
async fn keyring<T: Send + 'static>(
    owned: &crate::owner::Owned,
    job: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    owned
        .core
        .call(async move {
            tokio::task::spawn_blocking(job)
                .await
                .map_err(anyhow::Error::from)
        })
        .await
        .ok()
}

/// Keeps `text` under `name` in the keychain, waiting for it, and answers
/// the line for the field: saved, removed, or why the keychain refused.
async fn kept_words(owned: &crate::owner::Owned, name: String, text: String) -> String {
    let words = conn::saved_words(&text);
    keep_key(owned, name, text).await.err().unwrap_or(words)
}

/// Saves a key, or answers why the keychain did not keep it.
async fn keep_key(owned: &crate::owner::Owned, name: String, text: String) -> Result<(), String> {
    let kept = keyring(owned, move || {
        mailrs_client::assistant::store_key(&name, &text)
    })
    .await;
    match kept {
        Some(Ok(())) => Ok(()),
        Some(Err(reason)) => Err(conn::not_kept_words(&reason)),
        None => Err(conn::not_kept_words("the keychain did not answer")),
    }
}

/// Keeps the address and key a local server just answered with, or answers
/// why the keychain did not keep the key. `ai` is the settings the server
/// was asked under: an address saved since then stays.
async fn keep_answered(
    owned: &crate::owner::Owned,
    ai: &AiSettings,
    entered: &Entered,
    connection: AiProvider,
) -> Result<(), String> {
    if connection != AiProvider::Local || owned.settings.settings().ai.base_url != ai.base_url {
        return Ok(());
    }
    if let Some(change) = conn::keep_address(ai, entered) {
        owned.change_settings(change);
    }
    let key = entered.local_key.trim();
    if key.is_empty() {
        return Ok(());
    }
    let name = mailrs_client::assistant::LOCAL_KEY.to_string();
    keep_key(owned, name, key.to_string()).await
}

fn saved_server(
    owned: &crate::owner::Owned,
    name: &str,
) -> Option<mailrs_client::assistant::sources::mcp::McpServer> {
    owned
        .settings
        .settings()
        .mcp_servers
        .into_iter()
        .find(|server| server.name == name)
}

#[uniffi::export]
impl SettingsHandle {
    /// The MCP Servers group. A status is how the server stands now, so
    /// ask again every few seconds while the pane shows.
    pub async fn ai_mcp(&self) -> Result<McpData, FfiError> {
        self.ask(|owned, _| Box::pin(async move { mcp_page(&owned) }))
            .await
    }

    /// The Add Server dialog for `name` not yet saved, or the Edit one for
    /// the saved server of that name.
    pub async fn ai_mcp_editor(&self, name: Option<String>) -> Result<McpEditorData, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let saved = name.as_deref().and_then(|name| saved_server(&owned, name));
                let key = saved.as_ref().map(|server| server.token_key());
                let token_saved = match key {
                    Some(key) => keyring(&owned, move || mailrs_client::assistant::read_key(&key))
                        .await
                        .flatten()
                        .is_some(),
                    None => false,
                };
                servers::editor(saved.as_ref(), token_saved).into()
            })
        })
        .await
    }

    /// Saves the server the editor describes over `was`, with the token
    /// and the registry as the GTK page leaves them, and answers the
    /// group. A name or command line that does not read answers Failed
    /// with words for the person and saves nothing.
    pub async fn ai_mcp_save(
        &self,
        was: Option<String>,
        input: McpInputData,
    ) -> Result<McpData, FfiError> {
        let made = self
            .ask(move |owned, _| {
                Box::pin(async move {
                    let before = was.as_deref().and_then(|name| saved_server(&owned, name));
                    let input: servers::Input = input.into();
                    let server =
                        servers::read(&owned.settings.settings(), before.as_ref(), &input)?;
                    let ops = servers::plan_save(before.as_ref(), &server, &input.token);
                    // A token the keychain would not keep stops the save: the
                    // server would otherwise be listed without the token it
                    // was given, and a rename would lose the old one.
                    match keyring(&owned, move || servers::apply_keys_checked(&ops)).await {
                        Some(Ok(())) => {}
                        Some(Err(reason)) => return Err(conn::not_kept_words(&reason)),
                        None => {
                            return Err(conn::not_kept_words("the keychain did not answer"));
                        }
                    }
                    let name = server.name.clone();
                    owned.change_settings(servers::save_change(before.as_ref(), server));
                    let registry = mailrs_client::assistant::sources::mcp::registry();
                    registry.reconcile(&owned.settings.settings().mcp_servers);
                    // The token may be new even where the settings are not,
                    // so the next turn starts the server afresh either way.
                    registry.restart(&name);
                    Ok::<McpData, String>(mcp_page(&owned))
                })
            })
            .await?;
        made.map_err(FfiError::failed)
    }

    /// Removes a server and its token. A token the keychain would not give
    /// up keeps the server in the list, so the person can try again: with
    /// the server gone, nothing would lead back to the token.
    pub async fn ai_mcp_remove(&self, name: String) -> Result<McpData, FfiError> {
        let gone = self
            .ask(move |owned, _| {
                Box::pin(async move {
                    let Some(server) = saved_server(&owned, &name) else {
                        return Ok(mcp_page(&owned));
                    };
                    let (ops, change) = servers::plan_remove(&server);
                    let refused =
                        match keyring(&owned, move || servers::apply_keys_checked(&ops)).await {
                            Some(Ok(())) => None,
                            Some(Err(reason)) => Some(reason),
                            None => Some("the keychain did not answer".to_string()),
                        };
                    if let Some(reason) = refused {
                        return Err(fill(
                            &gettext("Could not remove {account}: {reason}"),
                            &[("account", &name), ("reason", &reason)],
                        ));
                    }
                    owned.change_settings(change);
                    mailrs_client::assistant::sources::mcp::registry()
                        .reconcile(&owned.settings.settings().mcp_servers);
                    Ok(mcp_page(&owned))
                })
            })
            .await?;
        gone.map_err(FfiError::failed)
    }

    /// Turns a server on or off; off stops it.
    pub async fn ai_mcp_enable(&self, name: String, on: bool) -> Result<McpData, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                owned.change_settings(servers::enable_change(&name, on));
                mailrs_client::assistant::sources::mcp::registry()
                    .reconcile(&owned.settings.settings().mcp_servers);
                mcp_page(&owned)
            })
        })
        .await
    }

    /// Connects to the server as the editor describes it and answers how
    /// many tools it has or what went wrong. A handle closed before the
    /// answer ends the call Closed, and nothing is said.
    pub async fn ai_mcp_test(
        &self,
        was: Option<String>,
        input: McpInputData,
    ) -> Result<String, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let before = was.as_deref().and_then(|name| saved_server(&owned, name));
                let input: servers::Input = input.into();
                let server =
                    match servers::read(&owned.settings.settings(), before.as_ref(), &input) {
                        Ok(server) => server,
                        Err(problem) => return problem,
                    };
                let (was_server, token) = (before, input.token);
                let token = keyring(&owned, move || {
                    servers::test_token(was_server.as_ref(), &token)
                })
                .await
                .flatten();
                owned
                    .core
                    .call(async move {
                        Ok::<_, anyhow::Error>(servers::test_server(server, token).await)
                    })
                    .await
                    .unwrap_or_else(|err| {
                        servers::status_text(
                            &mailrs_client::assistant::sources::mcp::Status::Failed(
                                err.to_string(),
                            ),
                        )
                    })
            })
        })
        .await
    }
}

/// A titled line.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AiNoteData {
    pub title: String,
    pub line: String,
}

impl From<skill_group::Note> for AiNoteData {
    fn from(n: skill_group::Note) -> AiNoteData {
        AiNoteData {
            title: n.title,
            line: n.line,
        }
    }
}

/// A skill's Allow Network switch.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SkillNetworkData {
    pub title: String,
    pub line: String,
    pub allowed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SkillRowData {
    pub id: String,
    pub name: String,
    pub line: String,
    pub enabled: bool,
    pub use_name: String,
    /// Present only for a skill with scripts that can run here.
    pub network: Option<SkillNetworkData>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SkillsData {
    pub title: String,
    pub count_line: String,
    pub about_title: String,
    pub about_line: String,
    pub open_label: String,
    pub open_tooltip: String,
    pub off: Option<AiNoteData>,
    pub warning: Option<AiNoteData>,
    pub empty: Option<AiNoteData>,
    pub rows: Vec<SkillRowData>,
}

impl From<skill_group::Skills> for SkillsData {
    fn from(s: skill_group::Skills) -> SkillsData {
        SkillsData {
            title: s.title,
            count_line: s.count_line,
            about_title: s.about_title,
            about_line: s.about_line,
            open_label: s.open_label,
            open_tooltip: s.open_tooltip,
            off: s.off.map(Into::into),
            warning: s.warning.map(Into::into),
            empty: s.empty.map(Into::into),
            rows: s
                .rows
                .into_iter()
                .map(|r| SkillRowData {
                    id: r.id,
                    name: r.name,
                    line: r.line,
                    enabled: r.enabled,
                    use_name: r.use_name,
                    network: r.network.map(|n| SkillNetworkData {
                        title: n.title,
                        line: n.line,
                        allowed: n.allowed,
                    }),
                })
                .collect(),
        }
    }
}

async fn skills_page(owned: &crate::owner::Owned) -> SkillsData {
    // Looking reads folders, and the sandbox check may start a program.
    let look = keyring(owned, skill_group::Look::here).await;
    match look {
        Some(look) => skill_group::skills_group(&owned.settings.settings(), &look).into(),
        None => skill_group::skills_group(
            &owned.settings.settings(),
            &skill_group::Look {
                found: Vec::new(),
                packaged_in: None,
                scripts_blocked: None,
            },
        )
        .into(),
    }
}

#[uniffi::export]
impl SettingsHandle {
    /// The Skills group.
    pub async fn ai_skills(&self) -> Result<SkillsData, FfiError> {
        self.ask(|owned, _| Box::pin(async move { skills_page(&owned).await }))
            .await
    }

    /// Turns a skill on or off and answers the group.
    pub async fn ai_skill_enable(&self, id: String, on: bool) -> Result<SkillsData, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                owned.change_settings(skill_group::enable_change(&id, on));
                skills_page(&owned).await
            })
        })
        .await
    }

    /// Lets a skill's scripts reach the network, or not, and answers the
    /// group.
    pub async fn ai_skill_network(&self, id: String, on: bool) -> Result<SkillsData, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                owned.change_settings(skill_group::network_change(&id, on));
                skills_page(&owned).await
            })
        })
        .await
    }

    /// Makes Penguin Mail's skills folder when it is missing and answers
    /// its path, for the window to show in Finder.
    pub async fn ai_open_skills_folder(&self) -> Result<String, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move {
                keyring(&owned, skill_group::open_folder)
                    .await
                    .unwrap_or_else(|| Err("The skills folder could not be made.".into()))
                    .map(|path| path.display().to_string())
            })
        })
        .await?
        .map_err(FfiError::failed)
    }
}

/// The Other AI Apps group.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OutsideData {
    pub title: String,
    pub description: String,
    pub switch_title: String,
    pub switch_line: String,
    /// Whether the switch can be turned on on this computer.
    pub available: bool,
    pub on: bool,
    pub settings_title: String,
    /// What the other app's configuration holds to start this one; empty
    /// where the switch is not available.
    pub settings_json: String,
    pub copy_label: String,
    pub copied_line: String,
}

impl From<mailrs_client::assistant::relay::Outside> for OutsideData {
    fn from(o: mailrs_client::assistant::relay::Outside) -> OutsideData {
        OutsideData {
            title: o.title,
            description: o.description,
            switch_title: o.switch_title,
            switch_line: o.switch_line,
            available: o.available,
            on: o.on,
            settings_title: o.settings_title,
            settings_json: o.settings_json,
            copy_label: o.copy_label,
            copied_line: o.copied_line,
        }
    }
}

#[uniffi::export]
impl SettingsHandle {
    /// The Other AI Apps group.
    pub async fn ai_outside(&self) -> Result<OutsideData, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move {
                mailrs_client::assistant::relay::outside_here(&owned.settings.settings()).into()
            })
        })
        .await
    }

    /// Lets other AI apps use the mail tools or not, which opens or closes
    /// the socket they reach them on, and answers the group.
    pub async fn ai_outside_set(&self, on: bool) -> Result<OutsideData, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                owned.change_settings(mailrs_client::settings::Change::McpServer(on));
                mailrs_client::assistant::relay::outside_here(&owned.settings.settings()).into()
            })
        })
        .await
    }
}
