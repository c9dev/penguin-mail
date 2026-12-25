//! The words and small rules of the assistant pane that no widget owns:
//! the starting suggestions, the set-up page, the notes, what a send does
//! with the question box, how a model is named, and what attaching a file
//! tells the model. Both the GTK pane and the Mac pane read them here.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use mailrs_domain::translate::{fill, gettext};

use super::sources::Verdict;
use crate::settings::{AiProvider, Choice};

/// What picking a starting suggestion does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Starter {
    /// Asks the words as a question.
    Ask,
    /// Starts a Summarize analysis of the open conversation.
    Summarize,
    /// Starts an Explain analysis of the open conversation.
    Explain,
}

/// The heading a suggestion sits under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionGroup {
    ThisConversation,
    YourMail,
}

pub fn group_heading(group: SuggestionGroup) -> String {
    match group {
        SuggestionGroup::ThisConversation => gettext("This conversation"),
        SuggestionGroup::YourMail => gettext("Your mail"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub text: String,
    pub group: SuggestionGroup,
    pub starter: Starter,
}

/// Starting points shown in an empty chat, in the order they are drawn.
/// The reader types over them, so they come out in the reader's language
/// and not the model's.
pub fn suggestions() -> [Suggestion; 6] {
    let one = |text: String, group, starter| Suggestion {
        text,
        group,
        starter,
    };
    use Starter::{Ask, Explain, Summarize};
    use SuggestionGroup::{ThisConversation, YourMail};
    [
        one(
            gettext("Summarize this conversation"),
            ThisConversation,
            Summarize,
        ),
        one(
            gettext("Explain this conversation"),
            ThisConversation,
            Explain,
        ),
        one(
            gettext("Draft a reply to the open conversation"),
            ThisConversation,
            Ask,
        ),
        one(gettext("What needs a reply today?"), YourMail, Ask),
        one(
            gettext("Archive newsletters older than a week"),
            YourMail,
            Ask,
        ),
        one(
            gettext("Set an out-of-office reply for next week"),
            YourMail,
            Ask,
        ),
    ]
}

/// The line above the suggestions in an empty chat.
pub fn intro() -> String {
    gettext(
        "Ask about your mail, or tell me what to tidy. I can search, summarize, \
         sort, draft, and change settings.",
    )
}

/// The question box's placeholder.
pub fn placeholder() -> String {
    gettext("Ask Penguin Mail…")
}

pub fn setup_title() -> String {
    gettext("Set Up the Assistant")
}

pub fn setup_body() -> String {
    gettext(
        "Use a local model from LM Studio, Ollama, or any server with OpenAI's \
         API. You can also use an Anthropic API key or your Claude subscription.",
    )
}

pub fn setup_button() -> String {
    gettext("Choose a Model")
}

/// Said when an analysis left out text that did not fit.
pub fn truncated_note() -> String {
    gettext(
        "Some conversation text was left out because it is too long. This answer covers only the included text.",
    )
}

/// Said when an analysis chat has no tools.
pub fn tools_off_note() -> String {
    gettext(
        "Tools are off for this conversation and its follow-up questions. Choose New Chat to use tools again.",
    )
}

/// What an approval card says after the person answered it.
pub fn approval_answer(verdict: Verdict) -> String {
    match verdict {
        Verdict::Once => gettext("Allowed"),
        Verdict::Always => gettext("Always allowed"),
        Verdict::Deny => gettext("Not allowed"),
    }
}

/// One switch of the Tools popover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSwitch {
    pub title: String,
    pub description: String,
}

/// The two switches of the Tools popover: MCP servers, then skills.
pub fn tool_switches() -> [ToolSwitch; 2] {
    [
        ToolSwitch {
            title: gettext("MCP Servers"),
            description: gettext("Servers you added. The assistant asks before each call."),
        },
        ToolSwitch {
            title: gettext("Skills"),
            description: gettext("Instruction folders. Each stays off until you turn it on."),
        },
    ]
}

/// The line under the two switches.
pub fn tools_footer() -> String {
    gettext("Changes apply to your next question.")
}

/// What a send asks: the box's text, trimmed, unless it is blank or a turn
/// is still running, when the text stays in the box.
pub fn question_to_send(text: &str, running: bool) -> Option<String> {
    let question = text.trim();
    (!running && !question.is_empty()).then(|| question.to_string())
}

/// How a connection's model is named in the pane: Claude's ids read as a
/// name and a version, any other model keeps its own id.
pub fn model_label(provider: AiProvider, model: &str) -> String {
    if provider == AiProvider::ClaudeCode && model.is_empty() {
        return "Claude".to_string();
    }
    if model.is_empty() && provider != AiProvider::Off {
        return provider.label();
    }
    let slug = model
        .strip_prefix("claude-")
        .or_else(|| (provider == AiProvider::ClaudeCode).then_some(model));
    let Some(slug) = slug else {
        return model.to_string();
    };
    let parts: Vec<_> = slug.split('-').collect();
    let mut label = String::from("Claude");
    let mut previous_number = false;
    for (index, part) in parts.iter().enumerate() {
        if index == parts.len() - 1
            && part.len() == 8
            && part.starts_with("20")
            && part.chars().all(|c| c.is_ascii_digit())
        {
            break;
        }
        let number = !part.is_empty() && part.chars().all(|c| c.is_ascii_digit());
        label.push(if number && previous_number { '.' } else { ' ' });
        let mut letters = part.chars();
        if let Some(first) = letters.next() {
            label.extend(first.to_uppercase());
        }
        label.extend(letters);
        previous_number = number;
    }
    label
}

/// A question with the files the person attached.
#[derive(Debug, Clone)]
pub struct Attached {
    /// What the model reads: the question and the paths, as JSON.
    pub sent: String,
    /// What the transcript shows: the question and the file names.
    pub shown: String,
    /// The files the tools may read for this request.
    pub grants: Arc<[PathBuf]>,
}

/// Names the picked files to the model by path, never by content. JSON
/// escapes quotes and newlines in names, so a file name cannot alter the
/// structure of the list.
pub fn attach(question: &str, paths: &[PathBuf]) -> Attached {
    if paths.is_empty() {
        return Attached {
            sent: question.to_string(),
            shown: question.to_string(),
            grants: Arc::default(),
        };
    }
    let names: Vec<_> = paths
        .iter()
        .map(|p| p.file_name().unwrap_or(p.as_os_str()).to_string_lossy())
        .collect();
    let shown = format!(
        "{question}\n\n{}",
        fill(
            &gettext("Attached: {files}"),
            &[("files", &names.join(", "))]
        )
    );
    let listed: Vec<_> = paths.iter().map(|p| p.to_string_lossy()).collect();
    let sent = format!(
        "{question}\n\nFiles selected by the user for this request (local paths, not file contents):\n{}",
        serde_json::json!(listed)
    );
    // Resolve only the files the picker returned. This grants no access
    // to siblings, and metadata does not read their contents.
    let grants = paths
        .iter()
        .filter_map(|p: &PathBuf| std::fs::canonicalize(Path::new(p)).ok())
        .collect();
    Attached {
        sent,
        shown,
        grants,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::sources::Verdict;
    use crate::settings::AiProvider;
    use std::path::PathBuf;

    #[test]
    fn model_captions_show_names_and_versions_instead_of_api_slugs() {
        assert_eq!(
            model_label(AiProvider::Anthropic, "claude-haiku-5-5"),
            "Claude Haiku 5.5"
        );
        assert_eq!(
            model_label(AiProvider::Anthropic, "claude-sonnet-4-5-20250929"),
            "Claude Sonnet 4.5"
        );
        assert_eq!(
            model_label(AiProvider::ClaudeCode, "sonnet"),
            "Claude Sonnet"
        );
        assert_eq!(
            model_label(AiProvider::Local, "my-custom-model"),
            "my-custom-model"
        );
        assert_eq!(model_label(AiProvider::ClaudeCode, ""), "Claude");
        assert_eq!(model_label(AiProvider::Local, ""), "Local Server");
    }

    #[test]
    fn enter_during_a_run_keeps_the_question_in_the_box() {
        assert_eq!(question_to_send("Archive them, (all) please", true), None);
        assert_eq!(
            question_to_send("  Archive them, (all) please\n", false).as_deref(),
            Some("Archive them, (all) please")
        );
        assert_eq!(question_to_send(" \n ", false), None);
    }

    #[test]
    fn selected_paths_are_escaped_without_reading_files() {
        let path = PathBuf::from("/missing/lease\"\n.pdf");
        let question = attach("Send the lease", std::slice::from_ref(&path)).sent;
        let paths: Vec<String> = serde_json::from_str(question.lines().last().unwrap()).unwrap();
        assert_eq!(paths, [path.to_string_lossy()]);
        assert!(question.starts_with("Send the lease\n\n"));
    }

    #[test]
    fn attaching_nothing_sends_the_question_unchanged() {
        let none = attach("Plain question", &[]);
        assert_eq!(none.sent, "Plain question");
        assert_eq!(none.shown, "Plain question");
        assert!(none.grants.is_empty());
    }

    #[test]
    fn two_attachments_with_one_name_both_show() {
        let both = attach(
            "Compare",
            &[PathBuf::from("/a/lease.pdf"), PathBuf::from("/b/lease.pdf")],
        );
        assert_eq!(both.shown, "Compare\n\nAttached: lease.pdf, lease.pdf");
    }

    #[test]
    fn an_attached_path_that_is_gone_is_not_granted() {
        let here = std::env::current_dir().unwrap();
        let both = attach("Look", &[PathBuf::from("/missing/gone.pdf"), here.clone()]);
        assert_eq!(
            both.grants.to_vec(),
            [std::fs::canonicalize(&here).unwrap()]
        );
        assert!(both.sent.contains("/missing/gone.pdf"));
    }

    #[test]
    fn six_suggestions_two_groups_in_the_order_gtk_shows_them() {
        let all = suggestions();
        let texts: Vec<_> = all.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Summarize this conversation",
                "Explain this conversation",
                "Draft a reply to the open conversation",
                "What needs a reply today?",
                "Archive newsletters older than a week",
                "Set an out-of-office reply for next week",
            ]
        );
        let groups: Vec<_> = all.iter().map(|s| s.group).collect();
        assert_eq!(groups[..3], [SuggestionGroup::ThisConversation; 3]);
        assert_eq!(groups[3..], [SuggestionGroup::YourMail; 3]);
        assert_eq!(
            group_heading(SuggestionGroup::ThisConversation),
            "This conversation"
        );
        assert_eq!(group_heading(SuggestionGroup::YourMail), "Your mail");
    }

    #[test]
    fn a_summarize_suggestion_starts_an_analysis_not_a_question() {
        let all = suggestions();
        assert_eq!(all[0].starter, Starter::Summarize);
        assert_eq!(all[1].starter, Starter::Explain);
        assert!(all[2..].iter().all(|s| s.starter == Starter::Ask));
    }

    #[test]
    fn each_verdict_has_its_word() {
        assert_eq!(approval_answer(Verdict::Once), "Allowed");
        assert_eq!(approval_answer(Verdict::Always), "Always allowed");
        assert_eq!(approval_answer(Verdict::Deny), "Not allowed");
    }

    #[test]
    fn the_tools_popover_names_both_switches() {
        let [mcp, skills] = tool_switches();
        assert_eq!(mcp.title, "MCP Servers");
        assert_eq!(skills.title, "Skills");
        assert!(!mcp.description.is_empty() && !skills.description.is_empty());
    }
}
