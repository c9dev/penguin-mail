//! The list of message actions and the editor of one: which actions the
//! menus show, an action's command as one line, and reading what the
//! person typed back into an action.

use mailrs_domain::translate::{fill, gettext};

use super::{MessageAction, runs_in};
use crate::assistant::sources::mcp::{join_command_line, split_command_line};
use crate::packaging::BUILT_FOR;

/// Whether the menus list `action`: it is on, and this package can start a
/// program at all.
pub fn listed(action: &MessageAction) -> bool {
    action.enabled && runs_in(BUILT_FOR)
}

/// The action the menus list as `name`.
pub fn named(actions: &[MessageAction], name: &str) -> Option<MessageAction> {
    actions
        .iter()
        .find(|action| action.name == name && action.enabled)
        .cloned()
}

/// The command of `action` as the person types it.
pub fn command_line(action: &MessageAction) -> String {
    join_command_line(&action.env, &action.command, &action.args)
}

/// What the editor holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typed {
    /// The name the action has in `saved`, or none for a new one.
    pub was: Option<String>,
    pub name: String,
    pub command: String,
}

/// Reads the editor into an action, or says what is missing. An action
/// that was off stays off, and a new one is on.
pub fn read(typed: &Typed, saved: &[MessageAction]) -> Result<MessageAction, String> {
    let name = typed.name.trim();
    if name.is_empty() {
        return Err(gettext("Give the action a name"));
    }
    if typed.was.as_deref() != Some(name) && saved.iter().any(|action| action.name == name) {
        return Err(gettext("Another action has that name"));
    }
    let line = split_command_line(&typed.command).map_err(|problem| {
        fill(
            &gettext("The command line does not read: {problem}"),
            &[("problem", &problem)],
        )
    })?;
    let enabled = saved
        .iter()
        .find(|action| Some(&action.name) == typed.was.as_ref())
        .is_none_or(|action| action.enabled);
    Ok(MessageAction {
        name: name.to_string(),
        command: line.command,
        args: line.args,
        env: line.env,
        enabled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(name: &str, enabled: bool) -> MessageAction {
        MessageAction {
            name: name.into(),
            command: "true".into(),
            enabled,
            ..MessageAction::default()
        }
    }

    fn typed(was: Option<&str>, name: &str, command: &str) -> Typed {
        Typed {
            was: was.map(str::to_string),
            name: name.into(),
            command: command.into(),
        }
    }

    #[test]
    fn a_name_is_asked_for_and_belongs_to_one_action() {
        let saved = [action("File", true), action("Print", true)];
        let problem = |typed: Typed| read(&typed, &saved).unwrap_err();
        assert_eq!(problem(typed(None, "  ", "true")), "Give the action a name");
        assert_eq!(
            problem(typed(None, " File ", "true")),
            "Another action has that name"
        );
        assert_eq!(
            problem(typed(Some("File"), "Print", "true")),
            "Another action has that name"
        );
        assert!(read(&typed(Some("File"), "File", "true"), &saved).is_ok());
    }

    #[test]
    fn a_command_is_split_and_reads_back_as_it_was_typed() {
        let read = read(&typed(None, "File", "KEY=a file-it --to 'a b' %f"), &[]).unwrap();
        assert_eq!(read.command, "file-it");
        assert_eq!(read.args, ["--to", "a b", "%f"]);
        assert_eq!(read.env["KEY"], "a");
        assert!(read.enabled, "a new action is on");
        let line = command_line(&read);
        assert_eq!(split_command_line(&line).unwrap().args, read.args);
    }

    #[test]
    fn an_edit_leaves_an_action_that_is_off_off() {
        let saved = [action("File", false)];
        let edited = read(&typed(Some("File"), "File It", "true"), &saved).unwrap();
        assert!(!edited.enabled);
        assert!(named(&saved, "File").is_none(), "no menu runs it");
    }
}
