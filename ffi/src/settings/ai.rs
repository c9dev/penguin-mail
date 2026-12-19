//! The AI page's safety, reasoning, conversation, language and Always
//! Allowed groups, as `mailrs_client::preferences::ai` describes them.

use mailrs_client::preferences::ai::connections::{self as conn, Entered};
use mailrs_client::preferences::ai::{self, Value, web as websearch};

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
    pub rows: Vec<ConnectionRowData>,
}

impl From<conn::Connections> for ConnectionsData {
    fn from(c: conn::Connections) -> ConnectionsData {
        ConnectionsData {
            title: c.title,
            description: c.description,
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
                let config = match conn::test_config(&ai, &entered.into(), which) {
                    Ok(config) => config,
                    Err(problem) => return problem,
                };
                let tested = owned
                    .core
                    .call(async move { conn::test(&config).await })
                    .await;
                match tested {
                    Ok(answer) => conn::test_words(Ok(answer)),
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
                mailrs_client::assistant::save_key(&name, &text);
                Ok::<_, FfiError>(conn::saved_words(&text))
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
                let listed = match conn::listing_config(&ai, &entered.into(), connection) {
                    Err(problem) => Err(problem),
                    Ok(config) => owned
                        .core
                        .call(async move { mailrs_client::assistant::models::list(&config).await })
                        .await
                        .map_err(|err| conn::sentence(&err)),
                };
                conn::picker(connection, &chosen, listed).into()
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
        self.ask(move |_, _| {
            Box::pin(async move {
                mailrs_client::assistant::save_key(name, &text);
                conn::saved_words(&text)
            })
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
