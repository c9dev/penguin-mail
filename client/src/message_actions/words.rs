//! What a run of a message action says: how it went, what a test came to,
//! and the words around the list in Preferences.

use mailrs_domain::translate::{fill, gettext, with_reason};

use super::{Destination, Outcome, Reply};
use crate::packaging::Packaging;

/// The toast while the action named `name` runs.
pub fn running(name: &str) -> String {
    fill(&gettext("Running {action}…"), &[("action", name)])
}

/// The toast for a run that changed nothing and said nothing.
pub fn done(name: &str) -> String {
    fill(&gettext("{action} is done"), &[("action", name)])
}

/// The toast for a run that could not begin, such as for a message that
/// is gone.
pub fn could_not_run(name: &str, reason: &impl std::fmt::Display) -> String {
    with_reason(
        &gettext("Could not run {action}: {reason}"),
        reason,
        &[("action", name)],
    )
}

/// The toast for a reply that names a label or folder the account has not
/// got.
pub fn missing(action: &str, name: &str) -> String {
    fill(
        &gettext("{action} found no label or folder named “{name}”"),
        &[("action", action), ("name", name)],
    )
}

/// What a program that new mail ran asked to tell the person.
pub fn said(name: &str, said: &str) -> String {
    fill(
        &gettext("{action}: {said}"),
        &[("action", name), ("said", said)],
    )
}

/// The line for new mail that came in such numbers that some of it was
/// left out.
pub fn flood() -> String {
    gettext("A lot of new mail came at once, so message actions left some of it out")
}

/// The line for a change a program asked for on new mail that failed.
pub fn could_not_change(name: &str, reason: &impl std::fmt::Display) -> String {
    with_reason(
        &gettext("{action} could not change the message: {reason}"),
        reason,
        &[("action", name)],
    )
}

/// What went wrong in a run of the action named `name`, for a toast, or
/// `None` when it worked.
pub fn trouble(name: &str, outcome: &Outcome) -> Option<String> {
    let action = [("action", name)];
    Some(match outcome {
        Outcome::Done(_) | Outcome::Stopped => return None,
        Outcome::Failed {
            code: Some(code),
            said,
        } => {
            let code = code.to_string();
            let values = [("action", name), ("code", code.as_str())];
            match said {
                Some(said) => with_reason(
                    &gettext("{action} failed with status {code}: {reason}"),
                    said,
                    &values,
                ),
                None => fill(&gettext("{action} failed with status {code}"), &values),
            }
        }
        Outcome::Failed { code: None, said } => match said {
            Some(said) => with_reason(&gettext("{action} failed: {reason}"), said, &action),
            None => fill(&gettext("{action} was stopped"), &action),
        },
        Outcome::TimedOut => fill(&gettext("{action} took too long and was stopped"), &action),
        Outcome::NotStarted(reason) => with_reason(
            &gettext("Could not start {action}: {reason}"),
            reason,
            &action,
        ),
    })
}

/// What the test shows while it runs.
pub fn testing(name: &str) -> String {
    fill(&gettext("Testing {action}…"), &[("action", name)])
}

/// What the test says with no conversation open to take a message from.
pub fn nothing_to_test() -> String {
    gettext("Open a conversation in the window first, to test with its newest message")
}

/// What a test run came to. A test changes nothing, so this says what the
/// reply would have done.
pub fn tested(name: &str, outcome: &Outcome) -> String {
    let Outcome::Done(reply) = outcome else {
        return trouble(name, outcome).unwrap_or_default();
    };
    let asked = asked_for(reply);
    match (&reply.toast, asked.is_empty()) {
        (None, true) => gettext("It worked and asked for nothing"),
        (Some(said), true) => fill(&gettext("It worked and said: {said}"), &[("said", said)]),
        (None, false) => fill(
            &gettext("It worked and asked for: {changes}"),
            &[("changes", &asked.join(", "))],
        ),
        (Some(said), false) => fill(
            &gettext("It worked and said: {said}. It asked for: {changes}"),
            &[("said", said), ("changes", &asked.join(", "))],
        ),
    }
}

/// The follow-ups `reply` asks for, each in a few words.
fn asked_for(reply: &Reply) -> Vec<String> {
    let mut asked = Vec::new();
    if let Some(label) = &reply.label {
        asked.push(fill(&gettext("label {label}"), &[("label", label)]));
    }
    if let Some(label) = &reply.remove_label {
        asked.push(fill(
            &gettext("take off label {label}"),
            &[("label", label)],
        ));
    }
    match reply.flag {
        Some(Some(color)) => {
            asked.push(fill(&gettext("{color} flag"), &[("color", &color.name())]));
        }
        Some(None) => asked.push(gettext("take off the flag")),
        None => {}
    }
    match reply.mark_read {
        Some(true) => asked.push(gettext("mark read")),
        Some(false) => asked.push(gettext("mark unread")),
        None => {}
    }
    if reply.draft_reply.is_some() {
        asked.push(gettext("draft a reply"));
    }
    match reply.destination() {
        Some(Destination::Junk) => asked.push(gettext("mark as junk")),
        Some(Destination::NotJunk) => asked.push(gettext("mark as not junk")),
        Some(Destination::Named(name)) => {
            asked.push(fill(&gettext("move to {folder}"), &[("folder", name)]))
        }
        Some(Destination::Later(at)) => asked.push(fill(
            &gettext("remind you {when}"),
            &[("when", &crate::format::future_date(at, chrono::Local::now()))],
        )),
        Some(Destination::Archive) => asked.push(gettext("archive")),
        None => {}
    }
    asked
}

/// The line under the Message Actions heading: what the actions do, or
/// why a build for `packaging` cannot run any.
pub fn about(packaging: Packaging) -> String {
    match packaging.sandbox_name() {
        Some(sandbox) => fill(
            &gettext(
                "Off in this package: {sandbox} keeps Penguin Mail from starting programs on \
                 your computer. Install Penguin Mail another way to use message actions.",
            ),
            &[("sandbox", sandbox)],
        ),
        None => gettext(
            "Programs a message can be handed to from its menu. The program gets the \
             message as an .eml file in place of %f, a JSON payload on its input, and its \
             headers in variables that start with PENGUIN_MAIL_. An encrypted message is \
             handed over as it arrived, still encrypted.",
        ),
    }
}

/// The line in the editor about the command.
pub fn about_command() -> String {
    gettext(
        "The command runs on this computer with no shell, as in \
         file-message --to support %f. Put NAME=value in front for the environment. \
         Exit status 0 means it worked.",
    )
}

/// The line in the editor about the test.
pub fn about_test() -> String {
    gettext(
        "Hands the newest message of the open conversation to the program with the event \
         test, and shows what it answered. Nothing it asks for is done.",
    )
}

/// Which new mail runs `action`, for its row in the list, or `None` when
/// none does: what runs with nobody pressing anything is said there.
pub fn new_mail_in_words(action: &super::MessageAction) -> Option<String> {
    action
        .on_new_mail
        .then(|| match action.accounts.is_empty() {
            true => gettext("Runs on new mail in every account"),
            false => fill(
                &gettext("Runs on new mail in {accounts}"),
                &[("accounts", &action.accounts.join(", "))],
            ),
        })
}

/// The words of the editor's Runs On group, which lists what hands the
/// program a message, as a webhook's form lists the events it is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunsOn {
    pub title: String,
    pub menus: String,
    pub menus_detail: String,
    pub new_mail: String,
    pub new_mail_detail: String,
    pub accounts: String,
    /// Under the group while New Mail is on.
    pub caution: String,
}

pub fn runs_on() -> RunsOn {
    RunsOn {
        title: gettext("Runs On"),
        menus: gettext("Message Menus"),
        menus_detail: gettext("List it in a message's menu and the More menu"),
        new_mail: gettext("New Mail"),
        new_mail_detail: gettext("Hand it each new message in the inbox while Penguin Mail runs"),
        accounts: gettext("Accounts"),
        caution: gettext(
            "Anyone can send mail that reaches this program. If it is an AI agent, what a \
             message says can steer it, so give it only the tools the job needs.",
        ),
    }
}

/// The accessible name of the switch beside the action named `name`.
pub fn switch_name(name: &str) -> String {
    fill(&gettext("Turn {action} On or Off"), &[("action", name)])
}

/// The accessible name of its Edit button.
pub fn edit_name(name: &str) -> String {
    fill(&gettext("Edit {action}"), &[("action", name)])
}

/// The accessible name of its Remove button.
pub fn remove_name(name: &str) -> String {
    fill(&gettext("Remove {action}"), &[("action", name)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::FlagColor;

    fn reply() -> Reply {
        Reply {
            toast: Some("Case 12".into()),
            label: Some("Support".into()),
            flag: Some(Some(FlagColor::Red)),
            draft_reply: Some("Thanks".into()),
            archive: true,
            ..Reply::default()
        }
    }

    #[test]
    fn a_test_says_what_the_reply_would_have_done() {
        assert_eq!(
            tested("File", &Outcome::Done(Reply::default())),
            "It worked and asked for nothing"
        );
        assert_eq!(
            tested("File", &Outcome::Done(reply())),
            "It worked and said: Case 12. It asked for: label Support, Red flag, \
             draft a reply, archive"
        );
    }

    #[test]
    fn a_failure_carries_the_programs_last_line_and_status() {
        let failed = |code, said: Option<&str>| Outcome::Failed {
            code,
            said: said.map(str::to_string),
        };
        let said = |outcome: &Outcome| trouble("File", outcome).unwrap();
        assert_eq!(said(&failed(Some(3), None)), "File failed with status 3");
        assert_eq!(
            said(&failed(Some(3), Some("no server"))),
            "File failed with status 3: no server"
        );
        assert_eq!(said(&failed(None, None)), "File was stopped");
        assert!(trouble("File", &Outcome::Done(reply())).is_none());
        assert!(trouble("File", &Outcome::Stopped).is_none());
    }
}
