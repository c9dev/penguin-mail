//! The list of message actions and the editor of one: which actions the
//! menus show, an action's command as one line, the accounts whose new
//! mail it may get, and reading what the person typed back into an action.

use mailrs_domain::translate::{fill, gettext};

use super::{MessageAction, runs_in};
use crate::assistant::sources::mcp::{join_command_line, split_command_line};
use crate::packaging::BUILT_FOR;

/// Whether the menus list `action`, and this package can start a program
/// at all.
pub fn listed(action: &MessageAction) -> bool {
    action.listed() && runs_in(BUILT_FOR)
}

/// The action the menus list as `name`.
pub fn named(actions: &[MessageAction], name: &str) -> Option<MessageAction> {
    actions
        .iter()
        .find(|action| action.name == name && action.listed())
        .cloned()
}

/// One choice of the editor's Accounts row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountChoice {
    pub label: String,
    /// The addresses it stands for, none for every account.
    pub accounts: Vec<String>,
}

/// The choices of the Accounts row for mail accounts at `addresses`, all of
/// them first and then each one, and the one `watched` names. Several
/// accounts written into the settings file by hand, or one removed since,
/// stay a choice, so saving keeps them.
pub fn account_choices(addresses: &[String], watched: &[String]) -> (Vec<AccountChoice>, usize) {
    let mut choices = vec![AccountChoice {
        label: gettext("All Accounts"),
        accounts: Vec::new(),
    }];
    choices.extend(addresses.iter().map(|address| AccountChoice {
        label: address.clone(),
        accounts: vec![address.clone()],
    }));
    let chosen = match choices.iter().position(|c| c.accounts == watched) {
        Some(at) => at,
        None => {
            choices.push(AccountChoice {
                label: watched.join(", "),
                accounts: watched.to_vec(),
            });
            choices.len() - 1
        }
    };
    (choices, chosen)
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
    /// The Message Menus switch.
    pub in_menus: bool,
    /// The New Mail switch.
    pub on_new_mail: bool,
    /// What the chosen Accounts row stands for.
    pub accounts: Vec<String>,
}

impl Typed {
    /// The editor of `saved`, or of a new action: in the menus, and off
    /// for new mail until the person turns it on.
    pub fn of(saved: Option<&MessageAction>) -> Typed {
        Typed {
            was: saved.map(|action| action.name.clone()),
            name: saved.map(|action| action.name.clone()).unwrap_or_default(),
            command: saved.map(command_line).unwrap_or_default(),
            in_menus: saved.is_none_or(|action| action.in_menus),
            on_new_mail: saved.is_some_and(|action| action.on_new_mail),
            accounts: saved.map(|action| action.accounts.clone()).unwrap_or_default(),
        }
    }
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
    if !typed.in_menus && !typed.on_new_mail {
        return Err(gettext("Turn on Message Menus or New Mail"));
    }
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
        in_menus: typed.in_menus,
        on_new_mail: typed.on_new_mail,
        accounts: typed.accounts.clone(),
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
            ..Typed::of(None)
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

    #[test]
    fn an_action_runs_on_something_and_keeps_its_accounts() {
        let mut quiet = typed(None, "File", "true");
        quiet.in_menus = false;
        assert_eq!(
            read(&quiet, &[]).unwrap_err(),
            "Turn on Message Menus or New Mail"
        );
        quiet.on_new_mail = true;
        quiet.accounts = vec!["work@example.com".into()];
        let read = read(&quiet, &[]).unwrap();
        assert!(!read.listed() && read.takes_new_mail("work@example.com"));
        assert!(named(std::slice::from_ref(&read), "File").is_none(), "out of the menus");
        let again = Typed::of(Some(&read));
        assert_eq!((again.in_menus, again.on_new_mail), (false, true));
        assert_eq!(again.accounts, read.accounts);
        let new = Typed::of(None);
        assert!(new.in_menus && !new.on_new_mail, "new mail waits to be turned on");
    }

    #[test]
    fn the_accounts_row_offers_every_account_and_keeps_a_hand_written_list() {
        let addresses = ["a@example.com".to_string(), "b@example.com".to_string()];
        let (choices, chosen) = account_choices(&addresses, &[]);
        assert_eq!(choices.len(), 3);
        assert_eq!((chosen, choices[0].label.as_str()), (0, "All Accounts"));
        let (_, chosen) = account_choices(&addresses, &["b@example.com".to_string()]);
        assert_eq!(chosen, 2);
        let both = ["a@example.com".to_string(), "gone@example.com".to_string()];
        let (choices, chosen) = account_choices(&addresses, &both);
        assert_eq!(chosen, 3);
        assert_eq!(choices[3].label, "a@example.com, gone@example.com");
        assert_eq!(choices[3].accounts, both);
    }
}
