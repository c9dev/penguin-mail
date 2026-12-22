//! Preferences → AI: the connections a model can run on, which model each
//! AI feature uses, and whether the assistant asks before acting.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use mailrs_ai::{ApiProvider, CliTool, Model, ModelList, ProviderConfig};

use crate::app::App;
use mailrs_client::assistant::{self, ANTHROPIC_KEY, LOCAL_KEY};
use mailrs_client::settings::{
    AiChange, AiProvider, AiSettings, Change, Choice, Feature, MAX_ROUNDS, MIN_ROUNDS, Use,
};
use mailrs_domain::translate::{fill, fill_plural, gettext};

/// Models a picker shows before it grows a search box.
const SEARCH_FROM: usize = 8;

pub fn page(app: &Rc<App>, dialog: &adw::ToastOverlay) -> adw::PreferencesPage {
    let ai = app.settings().ai;
    // Other code opens this page by the name it had when it was called
    // Assistant, so the name stays.
    let page = adw::PreferencesPage::builder()
        .title(gettext("AI"))
        .name("assistant")
        .icon_name("penguin-mail-sparkle-symbolic")
        .build();

    let safety = adw::PreferencesGroup::builder()
        .title(gettext("Safety"))
        .build();
    let confirm = adw::SwitchRow::builder()
        .title(gettext("Ask Before Acting"))
        .subtitle(gettext(
            "Approve each message the assistant sends and each change to Gmail \
             settings, such as automatic replies and rules",
        ))
        .active(ai.confirm_actions)
        .build();
    let weak = Rc::downgrade(app);
    confirm.add_css_class("preference-explanation");
    confirm.connect_active_notify(move |row| {
        let on = row.is_active();
        if let Some(app) = weak.upgrade() {
            app.change_settings(Change::Ai(AiChange::ConfirmActions(on)));
        }
    });
    safety.add(&confirm);
    let analysis_tools = adw::SwitchRow::builder()
        .title(gettext("Allow Tools in Summaries and Explanations"))
        .subtitle(gettext("Allow these chats to read other mail, take actions, and contact external services. Off by default."))
        .active(ai.analysis_tools)
        .build();
    let weak = Rc::downgrade(app);
    analysis_tools.add_css_class("preference-explanation");
    analysis_tools.connect_active_notify(move |row| {
        if let Some(app) = weak.upgrade() {
            app.change_settings(Change::Ai(AiChange::AnalysisTools(row.is_active())));
        }
    });
    safety.add(&analysis_tools);
    let mut attachment_rows = Vec::new();
    for (title, subtitle, active, change) in [
        (
            gettext("Allow Image Attachments"),
            gettext(
                "Let AI read attached PNG, JPEG, GIF and WebP images. Files go to the selected provider when requested. Off by default.",
            ),
            ai.image_attachments,
            AiChange::ImageAttachments as fn(bool) -> AiChange,
        ),
        (
            gettext("Allow Any Attachment"),
            gettext(
                "Also allow original documents and other files, including images. Up to 5 MB per file; supported formats depend on the provider. Files are never executed. Off by default.",
            ),
            ai.file_attachments,
            AiChange::FileAttachments as fn(bool) -> AiChange,
        ),
    ] {
        let row = adw::SwitchRow::builder()
            .title(title)
            .subtitle(subtitle)
            .active(active)
            .build();
        row.add_css_class("preference-explanation");
        let weak = Rc::downgrade(app);
        row.connect_active_notify(move |row| {
            if let Some(app) = weak.upgrade() {
                app.change_settings(Change::Ai(change(row.is_active())));
            }
        });
        safety.add(&row);
        attachment_rows.push(row);
    }
    let images = attachment_rows[0].clone();
    let files = &attachment_rows[1];
    if files.is_active() {
        images.set_active(true);
        images.set_sensitive(false);
    }
    files.connect_active_notify(move |files| {
        if files.is_active() {
            images.set_active(true);
        }
        images.set_sensitive(!files.is_active());
    });
    page.add(&safety);
    page.add(&always_allowed(app));

    let connections = adw::PreferencesGroup::builder()
        .title(gettext("Connections"))
        .description(format!(
            "{} {}",
            gettext(
                "A local server is LM Studio, Ollama, or any server with OpenAI's API. Local \
                 models keep your mail on this computer. With Anthropic or a Claude \
                 subscription, what a feature reads goes to Anthropic.",
            ),
            gettext(
                "With Grok, Copilot, OpenCode, or an API key, what a feature reads \
                 goes to the provider you choose.",
            ),
        ))
        .build();

    // A local or OpenAI-compatible server.
    let base_url = adw::EntryRow::builder()
        .title(gettext("Server Address"))
        .text(&ai.base_url)
        .show_apply_button(true)
        .build();
    let local_key = adw::PasswordEntryRow::builder()
        .title(gettext("API Key (Optional)"))
        .show_apply_button(true)
        .build();
    // Anthropic.
    let anthropic_key = adw::PasswordEntryRow::builder()
        .title(gettext("Anthropic API Key"))
        .show_apply_button(true)
        .build();
    // A hosted API: which one, and its key.
    let provider_names: Vec<&str> = ApiProvider::ALL.iter().map(|p| p.name()).collect();
    let api_provider = adw::ComboRow::builder()
        .title(gettext("Provider"))
        .model(&gtk::StringList::new(&provider_names))
        .selected(
            ApiProvider::ALL
                .iter()
                .position(|p| *p == ai.api_provider)
                .unwrap_or(0) as u32,
        )
        .build();
    let api_key = adw::PasswordEntryRow::builder()
        .show_apply_button(true)
        .build();
    // Every picker and Test button reads the fields through this, so they
    // ask what the dialog shows rather than what was last saved.
    let typed = Typed {
        base_url: base_url.clone(),
        local_key: local_key.clone(),
        anthropic_key: anthropic_key.clone(),
        api_provider: api_provider.clone(),
        api_key: api_key.clone(),
    };

    let local = connection_row(AiProvider::Local, &ai.base_url);
    local.add_row(&base_url);
    local.add_row(&local_key);
    local.add_row(&test_row(app, dialog, AiProvider::Local, &typed));
    let anthropic = connection_row(AiProvider::Anthropic, "");
    anthropic.add_row(&anthropic_key);
    anthropic.add_row(&test_row(app, dialog, AiProvider::Anthropic, &typed));
    let found = mailrs_ai::find_program("claude");
    let claude = connection_row(
        AiProvider::ClaudeCode,
        &match &found {
            Some(path) => fill(
                &gettext("Uses your Claude subscription through {path}"),
                &[("path", &path.display().to_string())],
            ),
            None => assistant::missing_claude(),
        },
    );
    if cfg!(feature = "packaging-snap") && found.is_none() {
        let guide = adw::ActionRow::builder()
            .title(gettext("Set Up Claude Code in the Snap"))
            .build();
        let link = gtk::LinkButton::builder()
            .uri("https://github.com/c9dev/penguin-mail/blob/main/docs/assistant.md#claude-code-in-the-snap")
            .label(gettext("Open Guide"))
            .valign(gtk::Align::Center)
            .build();
        guide.add_suffix(&link);
        claude.add_row(&guide);
    }
    claude.add_row(&test_row(app, dialog, AiProvider::ClaudeCode, &typed));
    let api = connection_row(AiProvider::Api, "");
    api.add_row(&api_provider);
    api.add_row(&api_key);
    api.add_row(&test_row(app, dialog, AiProvider::Api, &typed));
    for row in [&local, &anthropic, &claude] {
        connections.add(row);
    }
    for tool in CliTool::ALL {
        let connection = AiProvider::of_cli(tool);
        let row = connection_row(connection, &cli_subtitle(tool));
        row.add_row(&test_row(app, dialog, connection, &typed));
        connections.add(&row);
    }
    connections.add(&api);
    page.add(&connections);

    let base_url_shown = local.clone();
    let weak = Rc::downgrade(app);
    base_url.connect_apply(move |row| {
        let url = row.text().trim().trim_end_matches('/').to_string();
        base_url_shown.set_subtitle(&glib::markup_escape_text(&url));
        if let Some(app) = weak.upgrade() {
            app.change_settings(Change::Ai(AiChange::BaseUrl(url)));
        }
    });
    let toasts = dialog.downgrade();
    let save = move |name: &'static str, row: &adw::PasswordEntryRow| {
        let toasts = toasts.clone();
        row.connect_apply(move |row| {
            let Some(toasts) = toasts.upgrade() else {
                return;
            };
            let key = row.text();
            assistant::save_key(name, &key);
            toasts.add_toast(crate::ui::toast(&if key.trim().is_empty() {
                gettext("Removed the key")
            } else {
                gettext("Saved in the keyring")
            }));
            row.set_text("");
        });
    };
    let key_state = |saved: bool| {
        if saved {
            gettext("Key saved in the keyring")
        } else {
            gettext("No key saved")
        }
    };
    let saved = assistant::load_key(ANTHROPIC_KEY).is_some();
    anthropic.set_subtitle(&key_state(saved));
    // Connected before `save`, which empties the field, so this still sees
    // what was typed.
    let anthropic_shown = anthropic.clone();
    anthropic_key.connect_apply(move |row| {
        anthropic_shown.set_subtitle(&key_state(!row.text().trim().is_empty()));
    });
    save(LOCAL_KEY, &local_key);
    save(ANTHROPIC_KEY, &anthropic_key);
    if saved {
        anthropic_key.set_title(&gettext("Anthropic API Key (Saved)"));
    }

    let used_for = adw::PreferencesGroup::builder()
        .title(gettext("Used For"))
        .description(gettext(
            "Each feature sends what it reads to the model chosen for it.",
        ))
        .build();
    let rows: Vec<FeatureRow> = Feature::ALL
        .into_iter()
        .map(|feature| feature_row(app, &ai, feature, &typed))
        .collect();
    for row in &rows {
        used_for.add(&row.expander);
    }

    let used_for_rows = rows.clone();
    let assistant_row = rows
        .into_iter()
        .find(|row| row.feature == Feature::Assistant)
        .expect("Feature::ALL holds the assistant");
    let refresh_api: Rc<dyn Fn()> = {
        let (api, api_provider, api_key) = (api.clone(), api_provider.clone(), api_key.clone());
        Rc::new(move || show_api_key(&api, &api_provider, &api_key))
    };
    refresh_api();
    let rows = used_for_rows.clone();
    let (weak, refresh) = (Rc::downgrade(app), Rc::clone(&refresh_api));
    api_provider.connect_selected_notify(move |row| {
        let Some(app) = weak.upgrade() else { return };
        let Some(provider) = ApiProvider::ALL.get(row.selected() as usize) else {
            return;
        };
        app.change_settings(Change::Ai(AiChange::ApiProvider(*provider)));
        refresh();
        // A feature on this connection shows the new provider's model.
        for feature_row in &rows {
            if matches!(
                app.settings().ai.use_for(feature_row.feature),
                Use::Model {
                    connection: AiProvider::Api,
                    ..
                }
            ) {
                feature_row.choose(&app, AiProvider::Api);
            }
        }
    });
    let (toasts, refresh) = (dialog.downgrade(), Rc::clone(&refresh_api));
    let provider_row = api_provider.clone();
    api_key.connect_apply(move |row| {
        let Some(toasts) = toasts.upgrade() else {
            return;
        };
        let key = row.text();
        if let Some(provider) = ApiProvider::ALL.get(provider_row.selected() as usize) {
            assistant::save_key(&provider.key_name(), &key);
        }
        toasts.add_toast(crate::ui::toast(&if key.trim().is_empty() {
            gettext("Removed the key")
        } else {
            gettext("Saved in the keyring")
        }));
        row.set_text("");
        refresh();
    });
    page.add(&detected_group(
        app,
        assistant_row,
        &base_url,
        &local,
        &api_provider,
        Rc::clone(&refresh_api),
    ));
    page.add(&used_for);
    page.add(&language_group(app, dialog, &ai));

    let reasoning = adw::PreferencesGroup::builder()
        .title(gettext("Reasoning"))
        .description(gettext(
            "Ask supported models to think before answering. Turning this off can make \
             replies faster. With it on, Claude Code thinks as its own settings say. The \
             other coding tools always use their own settings.",
        ))
        .build();
    for (title, on, change) in [
        (
            gettext("Assistant Chats"),
            ai.assistant_reasoning,
            AiChange::AssistantReasoning as fn(bool) -> AiChange,
        ),
        (
            gettext("Email Translations"),
            ai.translation_reasoning,
            AiChange::TranslationReasoning,
        ),
        (
            gettext("Reading Bookings"),
            ai.bookings_reasoning,
            AiChange::BookingsReasoning,
        ),
    ] {
        let row = adw::SwitchRow::builder().title(title).active(on).build();
        let weak = Rc::downgrade(app);
        row.connect_active_notify(move |row| {
            if let Some(app) = weak.upgrade() {
                app.change_settings(Change::Ai(change(row.is_active())));
            }
        });
        reasoning.add(&row);
    }
    page.add(&reasoning);

    let details = adw::PreferencesGroup::builder()
        .title(gettext("Conversation"))
        .build();
    let expanded = adw::SwitchRow::builder()
        .title(gettext("Show Details Expanded"))
        .subtitle(gettext(
            "Open the model's thinking and each tool it runs as they appear",
        ))
        .active(app.settings().assistant_details_expanded)
        .build();
    let weak = Rc::downgrade(app);
    expanded.add_css_class("preference-explanation");
    expanded.connect_active_notify(move |row| {
        if let Some(app) = weak.upgrade() {
            app.change_settings(Change::AssistantDetailsExpanded(row.is_active()));
        }
    });
    details.add(&expanded);
    // One request per tool call, so the number a person wants depends on how
    // wide their jobs are and on how well their model gets to the point.
    let rounds = adw::SpinRow::with_range(MIN_ROUNDS as f64, MAX_ROUNDS as f64, 1.0);
    rounds.set_title(&gettext("Model Requests per Answer"));
    rounds.set_subtitle(&gettext(
        "How many times a turn may ask the model before the assistant gives up. Each tool it runs costs one.",
    ));
    rounds.add_css_class("preference-explanation");
    rounds.set_value(app.settings().ai.max_rounds.clamp(MIN_ROUNDS, MAX_ROUNDS) as f64);
    crate::ui::name(&rounds, &gettext("Model Requests per Answer"));
    let weak = Rc::downgrade(app);
    rounds.connect_value_notify(move |row| {
        if let Some(app) = weak.upgrade() {
            app.change_settings(Change::Ai(AiChange::MaxRounds(row.value() as usize)));
        }
    });
    details.add(&rounds);
    page.add(&details);
    // What the assistant can reach beyond the mail tools, after the
    // settings that choose and restrain the model itself.
    page.add(&crate::ui::assistant_web_prefs::group(app));
    page.add(&crate::ui::assistant_mcp_prefs::group(app, dialog));
    page.add(&crate::ui::assistant_outside_prefs::group(app));
    page.add(&crate::ui::assistant_skills_prefs::group(app));

    page
}

fn language_group(
    app: &Rc<App>,
    dialog: &adw::ToastOverlay,
    ai: &AiSettings,
) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("AI Language"))
        .description(gettext(
            "Language for assistant responses, summaries, and translations. Email replies \
             and drafts follow the language of the correspondence unless you ask otherwise.",
        ))
        .build();
    let languages: Rc<Vec<_>> = Rc::new(mailrs_client::translation::target_languages().collect());
    let mut labels = vec![gettext("Same as Interface")];
    labels.extend(languages.iter().map(|language| language.name()));
    labels.push(gettext("Other…"));
    let other = labels.len() as u32 - 1;
    let selected = if ai.language.is_empty() {
        0
    } else {
        languages
            .iter()
            .position(|language| language.english == ai.language)
            .map_or(other, |at| at as u32 + 1)
    };
    let choices: Vec<&str> = labels.iter().map(String::as_str).collect();
    let pick = adw::ComboRow::builder()
        .title(gettext("AI Language"))
        .model(&gtk::StringList::new(&choices))
        .selected(selected)
        .build();
    let custom = adw::EntryRow::builder()
        .title(gettext("Language Name"))
        .text(&ai.language)
        .show_apply_button(true)
        .visible(selected == other)
        .build();
    let field = custom.clone();
    let weak = Rc::downgrade(app);
    pick.connect_selected_notify(move |row| {
        let selected = row.selected();
        field.set_visible(selected == other);
        if selected == other {
            field.grab_focus();
            return;
        }
        let name = selected
            .checked_sub(1)
            .and_then(|at| languages.get(at as usize))
            .map_or("", |language| language.english);
        if let Some(app) = weak.upgrade() {
            app.change_settings(Change::Ai(AiChange::Language(name.into())));
        }
    });
    custom.connect_changed(|row| row.remove_css_class("error"));
    let weak = Rc::downgrade(app);
    let toasts = dialog.downgrade();
    custom.connect_apply(move |row| {
        let Some(toasts) = toasts.upgrade() else { return };
        let Some(name) = mailrs_client::assistant::language::normalize(&row.text()).filter(|name| !name.is_empty()) else {
            row.add_css_class("error");
            toasts.add_toast(crate::ui::toast(&gettext("Enter a language name of up to 80 characters, using letters, spaces, hyphens, apostrophes, or parentheses.")));
            return;
        };
        row.remove_css_class("error");
        row.set_text(&name);
        if let Some(app) = weak.upgrade() {
            app.change_settings(Change::Ai(AiChange::Language(name)));
        }
    });
    group.add(&pick);
    group.add(&custom);
    group
}

/// The outside tools answered Always Allow, each with a way to go back to
/// being asked. Hidden while there are none.
fn always_allowed(app: &Rc<App>) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Always Allowed"))
        .description(gettext(
            "Tools from outside sources that run without asking. Remove one to be asked \
             again next time.",
        ))
        .build();
    let keys = app.settings().assistant_allowed_tools;
    group.set_visible(!keys.is_empty());
    for key in keys {
        let (source, tool) = key.split_once('/').unwrap_or(("", key.as_str()));
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(tool))
            .subtitle(glib::markup_escape_text(source))
            .build();
        let remove = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .tooltip_text(gettext("Ask Again"))
            .build();
        crate::ui::name(
            &remove,
            &mailrs_domain::translate::fill(&gettext("Ask again before {tool}"), &[("tool", tool)]),
        );
        let weak = Rc::downgrade(app);
        let (row_ref, group_ref) = (row.downgrade(), group.downgrade());
        remove.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                app.change_settings(Change::ForbidTool(key.clone()));
            }
            if let (Some(group), Some(row)) = (group_ref.upgrade(), row_ref.upgrade()) {
                group.remove(&row);
            }
        });
        row.add_suffix(&remove);
        group.add(&row);
    }
    group
}

/// What a coding-agent CLI's row says: where it was found, or how to get it.
fn cli_subtitle(tool: CliTool) -> String {
    let Some(path) = mailrs_ai::find_program(tool.program()) else {
        return fill(
            &gettext("Not found. Install {tool} and sign in by running {command}."),
            &[("tool", tool.name()), ("command", tool.sign_in_hint())],
        );
    };
    fill(
        &gettext("Uses your {tool} login through {path}"),
        &[("tool", tool.name()), ("path", &path.display().to_string())],
    )
}

/// The API connection's row for the provider picked now: what its key
/// field is called, and whether a key is saved or waits in the environment.
fn show_api_key(
    api: &adw::ExpanderRow,
    provider_row: &adw::ComboRow,
    key_row: &adw::PasswordEntryRow,
) {
    let Some(provider) = ApiProvider::ALL.get(provider_row.selected() as usize) else {
        return;
    };
    let saved = assistant::load_key(&provider.key_name()).is_some();
    let state = if saved {
        gettext("Key saved in the keyring")
    } else if provider.env_key().is_some() {
        fill(
            &gettext("Using the key in {variable}"),
            &[("variable", provider.env_var())],
        )
    } else {
        gettext("No key saved")
    };
    api.set_subtitle(&glib::markup_escape_text(&format!(
        "{}: {state}",
        provider.name()
    )));
    let title = fill(
        &gettext("{provider} API Key"),
        &[("provider", provider.name())],
    );
    key_row.set_title(&if saved {
        fill(
            &gettext("{provider} API Key (Saved)"),
            &[("provider", provider.name())],
        )
    } else {
        title
    });
}

/// One connection under Connections, holding the rows that set it up.
fn connection_row(connection: AiProvider, subtitle: &str) -> adw::ExpanderRow {
    crate::ui::disclosure::row(
        adw::ExpanderRow::builder()
            .title(connection.label())
            .subtitle(glib::markup_escape_text(subtitle))
            .build(),
    )
}

/// The Test row inside a connection. It asks the model the assistant would
/// use there, or the first feature that runs on it.
fn test_row(
    app: &Rc<App>,
    dialog: &adw::ToastOverlay,
    connection: AiProvider,
    typed: &Typed,
) -> adw::ActionRow {
    let test = gtk::Button::builder()
        .label(gettext("Test"))
        .valign(gtk::Align::Center)
        .build();
    let row = adw::ActionRow::builder()
        .title(gettext("Test the Connection"))
        .build();
    row.add_suffix(&test);
    let (weak, toasts, typed) = (Rc::downgrade(app), dialog.downgrade(), typed.clone());
    test.connect_clicked(move |button| {
        let (Some(app), Some(toasts)) = (weak.upgrade(), toasts.upgrade()) else {
            return;
        };
        // Test what the dialog shows. Testing the saved address while the
        // person looks at a different one is how a working server gets
        // reported as broken.
        let ai = app.settings().ai;
        let config = match typed.config(ai.clone(), connection, &test_model(&ai, connection)) {
            Ok(config) => config,
            Err(problem) => return toasts.add_toast(crate::ui::toast(&problem)),
        };
        button.set_sensitive(false);
        let (button, toasts) = (button.clone(), toasts.clone());
        glib::spawn_future_local(async move {
            let result = app
                .core
                .call(async move { mailrs_ai::test(&config).await })
                .await;
            button.set_sensitive(true);
            toasts.add_toast(crate::ui::toast(&match result {
                Ok(answer) => answer,
                Err(err) => fill(
                    &gettext("No answer: {reason}"),
                    &[("reason", &err.to_string())],
                ),
            }));
        });
    });
    row
}

/// The model a connection's Test button asks: the one a feature already
/// runs there, else the assistant's model for it.
fn model_to_test(ai: &AiSettings, connection: AiProvider) -> String {
    Feature::ALL
        .into_iter()
        .map(|feature| ai.resolved(feature))
        .find(|(on, model)| *on == connection && !model.trim().is_empty())
        .map(|(_, model)| model)
        .unwrap_or_else(|| ai.model_on(connection).to_string())
}

/// The model name a Test asks with. A connection with none chosen yet is
/// still worth testing, and listing models needs no name.
fn test_model(ai: &AiSettings, connection: AiProvider) -> String {
    Some(model_to_test(ai, connection))
        .filter(|model| !model.trim().is_empty())
        .unwrap_or_else(|| "list".to_string())
}

/// One feature under Used For: where it runs and on which model.
#[derive(Clone)]
struct FeatureRow {
    feature: Feature,
    expander: adw::ExpanderRow,
    connection: adw::ComboRow,
    model: adw::EntryRow,
}

impl FeatureRow {
    /// Moves the feature to a connection, as if picked in its drop-down.
    fn choose(&self, app: &App, connection: AiProvider) {
        let at = self.feature.choices().iter().position(
            |choice| matches!(choice, Use::Model { connection: c, .. } if *c == connection),
        );
        let Some(at) = at else { return };
        if self.connection.selected() == at as u32 {
            // The drop-down does not tell anyone when it is set to what it
            // already shows, and the connection's model may have changed
            // under it.
            if let Use::Model { model, .. } = app.settings().ai.use_for(self.feature) {
                self.model.set_text(&model);
            }
        } else {
            self.connection.set_selected(at as u32);
        }
    }
}

fn feature_row(app: &Rc<App>, ai: &AiSettings, feature: Feature, typed: &Typed) -> FeatureRow {
    let choices = feature.choices();
    let current = ai.use_for(feature);
    let labels: Vec<String> = choices.iter().map(Use::label).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let expander = crate::ui::disclosure::row(
        adw::ExpanderRow::builder()
            .title(feature.label())
            .subtitle(feature.description())
            .expanded(true)
            .build(),
    );
    expander.add_css_class("preference-explanation");
    let connection = adw::ComboRow::builder()
        .title(gettext("Connection"))
        .model(&gtk::StringList::new(&labels))
        .selected(
            choices
                .iter()
                .position(|choice| choice.same_choice(&current))
                .unwrap_or(0) as u32,
        )
        .build();
    let (on, model) = match &current {
        Use::Model { connection, model } => (*connection, model.as_str()),
        Use::SameAsAssistant => (AiProvider::Off, ""),
    };
    let picker = Picker {
        feature,
        connection: Rc::new(Cell::new(on)),
    };
    let model_row = model_row(app, model, picker.clone(), typed.clone());
    model_row.set_visible(on != AiProvider::Off);
    let model_shown = model_row.clone();
    expander.add_row(&connection);
    expander.add_row(&model_row);

    let weak = Rc::downgrade(app);
    connection.connect_selected_notify(move |row| {
        let Some(app) = weak.upgrade() else { return };
        let Some(choice) = choices.get(row.selected() as usize).cloned() else {
            return;
        };
        let ai = app.settings().ai;
        let choice = match choice {
            Use::SameAsAssistant => Use::SameAsAssistant,
            Use::Model { connection, .. } => {
                // Staying on a connection keeps the model already chosen
                // there. Moving to another one starts from the assistant's
                // model on it, which is a model that connection has.
                let model = match ai.use_for(feature) {
                    Use::Model {
                        connection: was,
                        model,
                    } if was == connection => model,
                    _ => ai.model_on(connection).to_string(),
                };
                Use::Model { connection, model }
            }
        };
        let on = match &choice {
            Use::Model { connection, model } => {
                model_row.set_text(model);
                *connection
            }
            Use::SameAsAssistant => AiProvider::Off,
        };
        picker.connection.set(on);
        model_row.set_visible(on != AiProvider::Off);
        app.change_settings(Change::Ai(AiChange::Use { feature, choice }));
    });
    FeatureRow {
        feature,
        expander,
        connection,
        model: model_shown,
    }
}

/// The fields the dialog shows, so the model list and the Test button ask
/// the server the person is looking at rather than the one last saved.
///
/// A Server Address is only saved when the apply button is pressed. Type a
/// new one, open the model list, and it used to ask the old address and
/// report that nothing was there, which is a confusing way to be told to
/// press a button.
#[derive(Clone)]
struct Typed {
    base_url: adw::EntryRow,
    local_key: adw::PasswordEntryRow,
    anthropic_key: adw::PasswordEntryRow,
    api_provider: adw::ComboRow,
    api_key: adw::PasswordEntryRow,
}

impl Typed {
    /// A connection with whatever is on screen written over the saved
    /// settings, ready to talk to `model`. It goes through
    /// `assistant::model_for` like every feature does, as the assistant on
    /// a copy of the settings, so testing a connection builds the same
    /// thing using it would.
    fn config(
        &self,
        mut ai: AiSettings,
        connection: AiProvider,
        model: &str,
    ) -> Result<ProviderConfig, String> {
        // The provider shown, which the model below belongs to.
        let provider = ApiProvider::ALL
            .get(self.api_provider.selected() as usize)
            .copied()
            .unwrap_or(ai.api_provider);
        ai.api_provider = provider;
        ai.set_use(
            Feature::Assistant,
            Use::Model {
                connection,
                model: model.to_string(),
            },
        );
        let address = self.base_url.text().trim().to_string();
        if !address.is_empty() {
            ai.base_url = address;
        }
        // A key typed and not applied is still in its field: one that
        // reached the keyring clears it.
        let typed_key = match connection {
            AiProvider::Local => self.local_key.text().trim().to_string(),
            AiProvider::Anthropic => self.anthropic_key.text().trim().to_string(),
            AiProvider::Api => self.api_key.text().trim().to_string(),
            _ => String::new(),
        };
        if connection == AiProvider::Api && !typed_key.is_empty() {
            return Ok(ProviderConfig::Api {
                provider,
                api_key: typed_key,
                model: model.trim().to_string(),
            });
        }
        if connection == AiProvider::Anthropic && !typed_key.is_empty() {
            // `model_for` refuses for want of a saved key before it could
            // be told about this one, so this answers in its place.
            return Ok(ProviderConfig::Anthropic {
                api_key: typed_key,
                model: model.trim().to_string(),
            });
        }
        let mut config = assistant::model_for(&ai, Feature::Assistant)?;
        if let ProviderConfig::OpenAiCompatible { api_key, .. } = &mut config
            && !typed_key.is_empty()
        {
            *api_key = Some(typed_key);
        }
        Ok(config)
    }

    /// The same, with a model name standing in, for asking a server what
    /// it offers before a model has been chosen.
    fn listing(&self, app: &App, connection: AiProvider) -> Result<ProviderConfig, String> {
        self.config(app.settings().ai, connection, "list")
    }
}

/// Which feature a model picker belongs to, and the connection its
/// drop-down shows now.
#[derive(Clone)]
struct Picker {
    feature: Feature,
    connection: Rc<Cell<AiProvider>>,
}

impl Picker {
    /// The first entry, which empties the field. Claude Code picks its own
    /// model then; the other connections need a name.
    fn default_label(&self) -> Option<String> {
        let connection = self.connection.get();
        match connection {
            AiProvider::ClaudeCode => Some(gettext("Claude Code's own default")),
            // OpenCode's own default is a free tier that runs out.
            AiProvider::Grok | AiProvider::Copilot => Some(fill(
                &gettext("{tool}'s own default"),
                &[("tool", &connection.label())],
            )),
            _ => None,
        }
    }
}

/// The Model row every feature gets: a field you can type into, and a
/// picker listing what the connection can run.
fn model_row(app: &Rc<App>, current: &str, picker: Picker, typed: Typed) -> adw::EntryRow {
    let row = adw::EntryRow::builder()
        .title(gettext("Model"))
        .text(current)
        .show_apply_button(true)
        .build();
    let (weak, saving) = (Rc::downgrade(app), picker.clone());
    row.connect_apply(move |row| {
        let choice = Use::Model {
            connection: saving.connection.get(),
            model: row.text().trim().to_string(),
        };
        if let Some(app) = weak.upgrade() {
            app.change_settings(Change::Ai(AiChange::Use {
                feature: saving.feature,
                choice,
            }));
        }
    });
    let pick = gtk::MenuButton::builder()
        .icon_name("penguin-mail-chevron-down-symbolic")
        .tooltip_text(gettext("Models You Can Use"))
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    crate::ui::name(&pick, &gettext("Models You Can Use"));
    let (weak, entry) = (Rc::downgrade(app), row.clone());
    pick.set_create_popup_func(move |button| {
        let Some(app) = weak.upgrade() else { return };
        let popover = gtk::Popover::builder().build();
        button.set_popover(Some(&popover));
        fill_popover(&app, &popover, &entry, picker.clone(), &typed);
    });
    row.add_suffix(&pick);
    row
}

/// Asks the provider what it offers and shows the answer in the popover.
fn fill_popover(
    app: &Rc<App>,
    popover: &gtk::Popover,
    entry: &adw::EntryRow,
    picker: Picker,
    typed: &Typed,
) {
    let search = gtk::SearchEntry::builder()
        .placeholder_text(gettext("Search models"))
        .visible(false)
        .build();
    // Hidden until it has rows, so a failed list leaves no empty frame.
    let list = gtk::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk::SelectionMode::None)
        .visible(false)
        .build();
    let note = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .max_width_chars(52)
        .css_classes(["dim-label", "caption"])
        .visible(false)
        .build();
    let waiting = gtk::Label::builder()
        .label(gettext("Asking for the model list…"))
        .css_classes(["dim-label"])
        .margin_top(8)
        .margin_bottom(8)
        .build();
    let box_ = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        // The popover sizes itself to this box while the list is still
        // hidden, so the width has to be asked for here. Without it the
        // popover settles around the waiting label and every model name
        // wraps onto two lines for the rest of its life.
        .width_request(440)
        .spacing(8)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(8)
        .margin_end(8)
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .child(&list)
        .propagate_natural_height(true)
        .max_content_height(420)
        // Wide enough for a dated model id on one line, so the common
        // case does not wrap at all.
        .min_content_width(460)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .visible(false)
        .build();
    box_.append(&search);
    box_.append(&waiting);
    box_.append(&scroller);
    box_.append(&note);
    popover.set_child(Some(&box_));

    let query: Rc<RefCell<String>> = Rc::default();
    list.set_filter_func({
        let query = Rc::clone(&query);
        move |row| matches_query(row, &query.borrow())
    });
    search.connect_search_changed({
        let (query, list) = (Rc::clone(&query), list.clone());
        move |search| {
            *query.borrow_mut() = search.text().to_lowercase();
            list.invalidate_filter();
        }
    });

    let config = typed.listing(app, picker.connection.get());
    let (app, entry, popover) = (Rc::clone(app), entry.clone(), popover.clone());
    glib::spawn_future_local(async move {
        let config = match config {
            Ok(config) => config,
            Err(problem) => {
                waiting.set_visible(false);
                note.set_label(&problem);
                note.set_visible(true);
                return;
            }
        };
        let found = app
            .core
            .call(async move { mailrs_ai::list_models(&config).await })
            .await;
        waiting.set_visible(false);
        let listed = match found {
            Ok(listed) => listed,
            Err(err) => {
                note.set_label(&sentence(&err));
                note.set_visible(true);
                return;
            }
        };
        show_models(
            &listed,
            &list,
            &search,
            &note,
            &entry,
            &popover,
            picker.clone(),
        );
        scroller.set_visible(list.first_child().is_some());
    });
}

/// Fills the popover's list with the models, marking the one in use.
fn show_models(
    listed: &ModelList,
    list: &gtk::ListBox,
    search: &gtk::SearchEntry,
    note: &gtk::Label,
    entry: &adw::EntryRow,
    popover: &gtk::Popover,
    picker: Picker,
) {
    let chosen = entry.text().trim().to_string();
    let mut models: Vec<Model> = Vec::new();
    if let Some(label) = picker.default_label() {
        models.push(Model::named(String::new(), label));
    }
    models.extend(listed.models.iter().cloned());
    for model in &models {
        let row = model_item(model, model.id == chosen);
        let (entry, popover, id) = (entry.clone(), popover.clone(), model.id.clone());
        row.connect_activated(move |_| {
            entry.set_text(&id);
            entry.emit_by_name::<()>("apply", &[]);
            popover.popdown();
        });
        list.append(&row);
    }
    list.set_visible(!models.is_empty());
    search.set_visible(models.len() > SEARCH_FROM);
    let mut notes: Vec<String> = Vec::new();
    if listed.models.is_empty() {
        notes.push(gettext(
            "This provider lists no models. Type a name in the field instead.",
        ));
    }
    if let Some(from_provider) = &listed.note {
        notes.push(from_provider.clone());
    }
    if !notes.is_empty() {
        note.set_label(&notes.join(" "));
        note.set_visible(true);
    }
}

/// One model in the picker: its name, its id underneath, and a tick when the
/// field already holds it.
fn model_item(model: &Model, chosen: bool) -> adw::ActionRow {
    let title = if model.name.is_empty() {
        &model.id
    } else {
        &model.name
    };
    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(title))
        .activatable(true)
        // A model id runs long, and the default single line cuts the end
        // off, which is the half that tells two versions of one model
        // apart. Zero lines lets both wrap instead.
        .title_lines(0)
        .subtitle_lines(0)
        .build();
    if !model.id.is_empty() && model.id != *title {
        row.set_subtitle(&glib::markup_escape_text(&model.id));
    }
    if model.alias {
        row.add_suffix(
            &gtk::Label::builder()
                .label(gettext("alias"))
                .css_classes(["dim-label", "caption"])
                .build(),
        );
    }
    if chosen {
        row.add_suffix(&gtk::Image::from_icon_name("object-select-symbolic"));
    }
    row
}

/// True when every word of the search text is in the row's name or id.
fn matches_query(row: &gtk::ListBoxRow, query: &str) -> bool {
    let Some(row) = row.downcast_ref::<adw::ActionRow>() else {
        return true;
    };
    let text = format!("{} {}", row.title(), row.subtitle().unwrap_or_default()).to_lowercase();
    query.split_whitespace().all(|word| text.contains(word))
}

/// An error as a sentence, since the errors start in lower case.
fn sentence(err: &anyhow::Error) -> String {
    let text = err.to_string();
    let mut chars = text.chars();
    let start: String = match chars.next() {
        Some(first) => first.to_uppercase().collect(),
        None => return text,
    };
    format!("{start}{}.", chars.as_str().trim_end_matches('.'))
}

/// Servers, coding-agent CLIs and API keys found on this computer, each with a Use button
/// that sets up the connection and puts the assistant on it.
fn detected_group(
    app: &Rc<App>,
    assistant_row: FeatureRow,
    base_url: &adw::EntryRow,
    local: &adw::ExpanderRow,
    api_provider: &adw::ComboRow,
    refresh_api: Rc<dyn Fn()>,
) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Found on This Computer"))
        .build();
    let looking = adw::ActionRow::builder()
        .title(gettext(
            "Looking for local servers, coding-agent tools, and API keys…",
        ))
        .build();
    group.add(&looking);
    let (app, group_ref) = (Rc::clone(app), group.clone());
    let (base_url, local) = (base_url.clone(), local.clone());
    let api_provider = api_provider.clone();
    glib::spawn_future_local(async move {
        let found = app
            .core
            .call(async { Ok::<_, anyhow::Error>(mailrs_ai::detect().await) })
            .await
            .unwrap_or_default();
        group_ref.remove(&looking);
        if found.is_empty() {
            group_ref.add(
                &adw::ActionRow::builder()
                    .title(gettext("Nothing found"))
                    .subtitle(if cfg!(feature = "packaging-snap") {
                        gettext(
                            "Start a local model server or open Claude Subscription for snap setup.",
                        )
                    } else {
                        gettext(
                            "Start LM Studio's server or Ollama, install Claude Code, \
                             Grok, Copilot, or OpenCode, or set an API key variable such as \
                             OPENAI_API_KEY, then open Preferences again.",
                        )
                    })
                    .build(),
            );
            return;
        }
        for item in found {
            let subtitle = match item.models.len() {
                _ if item.sign_in.is_some() => fill(
                    &gettext(
                        "Not signed in. Run {command} in a terminal, then open Preferences again.",
                    ),
                    &[("command", item.sign_in.unwrap_or_default())],
                ),
                0 => String::new(),
                1 => item.models[0].clone(),
                n => fill_plural(
                    "{model} and {count} more",
                    "{model} and {count} more",
                    n - 1,
                    &[("model", &item.models[0]), ("count", &(n - 1).to_string())],
                ),
            };
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(&item.label)
                .subtitle(&subtitle)
                .build();
            let use_it = gtk::Button::builder()
                .label(gettext("Use"))
                .valign(gtk::Align::Center)
                .build();
            crate::ui::name(
                &use_it,
                &fill(&gettext("Use {provider}"), &[("provider", &item.label)]),
            );
            let (app, assistant_row, base_url, local) = (
                Rc::clone(&app),
                assistant_row.clone(),
                base_url.clone(),
                local.clone(),
            );
            let (api_provider, refresh_api) = (api_provider.clone(), Rc::clone(&refresh_api));
            use_it.connect_clicked(move |_| {
                let config = item.config.clone();
                let first = item.models.first().cloned().unwrap_or_default();
                // The connection is saved first, so moving the assistant
                // onto it picks up the model just found.
                let connection = match config {
                    ProviderConfig::OpenAiCompatible { base_url: url, .. } => {
                        base_url.set_text(&url);
                        local.set_subtitle(&glib::markup_escape_text(&url));
                        app.change_settings(Change::Ai(AiChange::LocalServer {
                            base_url: url,
                            model: first,
                        }));
                        AiProvider::Local
                    }
                    ProviderConfig::Anthropic { api_key, .. } => {
                        assistant::save_key(ANTHROPIC_KEY, &api_key);
                        AiProvider::Anthropic
                    }
                    ProviderConfig::ClaudeCode { command, .. } => {
                        app.change_settings(Change::Ai(AiChange::ClaudeCommand(
                            command.display().to_string(),
                        )));
                        AiProvider::ClaudeCode
                    }
                    ProviderConfig::Cli { tool, .. } => AiProvider::of_cli(tool),
                    ProviderConfig::Api {
                        provider, api_key, ..
                    } => {
                        assistant::save_key(&provider.key_name(), &api_key);
                        app.change_settings(Change::Ai(AiChange::ApiProvider(provider)));
                        if let Some(at) = ApiProvider::ALL.iter().position(|p| *p == provider) {
                            api_provider.set_selected(at as u32);
                        }
                        refresh_api();
                        AiProvider::Api
                    }
                };
                assistant_row.choose(&app, connection);
            });
            if item.sign_in.is_none() {
                row.add_suffix(&use_it);
            }
            group_ref.add(&row);
        }
    });
    group
}
