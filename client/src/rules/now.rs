//! Run Rule Now and Run All Rules Now, for every frontend: the folders a
//! run can look in, what the check found in words, and what a run and its
//! Undo say. The work is `mailrs_sync::rules::run_now`'s.

use mailrs_domain::translate::{fill_plural, gettext, with_reason};
use mailrs_domain::{Label, MailSet, Role};
use mailrs_sync::rules::run_now::{RunDone, RunPlan, RunUndone};

use super::{describe_action, describe_criteria};

/// The title of the page that runs one rule, or every rule.
pub fn run_title(all: bool) -> String {
    match all {
        true => gettext("Run All Rules Now"),
        false => gettext("Run Rule Now"),
    }
}

/// The folders a run can look in: the Inbox, then the account's own labels
/// or folders, with a nested name's parts set apart by " › ".
pub fn places(labels: &[Label]) -> Vec<(String, MailSet)> {
    let mut places = vec![(gettext("Inbox"), MailSet::Role(Role::Inbox))];
    places.extend(
        labels
            .iter()
            .map(|l| (l.name.replace('/', " › "), MailSet::Mailbox(l.id.clone()))),
    );
    places
}

/// One rule that would change mail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRow {
    pub criteria: String,
    pub action: String,
    /// "3 messages".
    pub count: String,
}

/// What a check found, as the page shows it under What Would Change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanView {
    pub rows: Vec<PlanRow>,
    /// The lines under the rows: that nothing matches, and what was left out.
    pub notes: Vec<String>,
    /// Run does something.
    pub can_run: bool,
}

/// The heading over the check's rows.
pub fn plan_title() -> String {
    gettext("What Would Change")
}

/// What `plan` would do, in words. `label_name` names a label by its id.
pub fn plan_view(plan: &RunPlan, label_name: impl Fn(&str) -> Option<String>) -> PlanView {
    let rows = plan
        .rules
        .iter()
        .filter(|p| !p.targets.is_empty())
        .map(|planned| {
            let count = planned.targets.len();
            PlanRow {
                criteria: describe_criteria(&planned.rule.criteria),
                action: describe_action(&planned.rule.action, &label_name),
                count: fill_plural(
                    "{count} message",
                    "{count} messages",
                    count,
                    &[("count", &count.to_string())],
                ),
            }
        })
        .collect();
    let mut notes = Vec::new();
    if plan.changes() == 0 {
        notes.push(gettext("Nothing in this folder matches."));
    }
    if plan.left_out > 0 {
        notes.push(fill_plural(
            "{count} rule cannot run on stored mail and was left out.",
            "{count} rules cannot run on stored mail and were left out.",
            plan.left_out,
            &[("count", &plan.left_out.to_string())],
        ));
    }
    if plan.unchecked > 0 {
        notes.push(fill_plural(
            "{count} message has no stored text, so rules that read words skipped it.",
            "{count} messages have no stored text, so rules that read words skipped them.",
            plan.unchecked,
            &[("count", &plan.unchecked.to_string())],
        ));
    }
    PlanView {
        rows,
        notes,
        can_run: plan.changes() > 0,
    }
}

/// Why the check could not run.
pub fn check_failed(err: &impl std::fmt::Display) -> String {
    with_reason(&gettext("Could not check the mail: {reason}"), err, &[])
}

/// Why the run could not run, or part of it.
pub fn run_failed(err: &impl std::fmt::Display) -> String {
    with_reason(&gettext("Could not run the rules: {reason}"), err, &[])
}

/// What a finished run says: why part of it failed, and how many messages
/// changed, which offers Undo while there is something to take back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub failed: Option<String>,
    pub changed: Option<String>,
}

pub fn ran(done: &RunDone) -> Ran {
    Ran {
        failed: (done.failed > 0)
            .then(|| run_failed(&done.first_error.as_deref().unwrap_or_default())),
        changed: (!done.recorded.is_empty()).then(|| {
            fill_plural(
                "{count} message changed",
                "{count} messages changed",
                done.changed,
                &[("count", &done.changed.to_string())],
            )
        }),
    }
}

/// What Undo after a run says.
pub fn undone(undone: &RunUndone) -> String {
    match undone.missing > 0 {
        true => gettext("Part of this run is too old to undo."),
        false => fill_plural(
            "{count} message restored",
            "{count} messages restored",
            undone.restored,
            &[("count", &undone.restored.to_string())],
        ),
    }
}

#[cfg(test)]
mod tests {
    use mailrs_domain::{Filter, FilterAction, FilterCriteria};
    use mailrs_sync::rules::run_now::Planned;

    use super::*;

    fn plan(targets: usize, left_out: usize, unchecked: usize) -> RunPlan {
        let rule = Filter {
            criteria: FilterCriteria {
                from: Some("news@example.com".into()),
                ..FilterCriteria::default()
            },
            action: FilterAction {
                remove: vec![MailSet::Role(Role::Inbox)],
                ..FilterAction::default()
            },
            ..Filter::default()
        };
        RunPlan {
            account_id: 1,
            place: MailSet::Role(Role::Inbox),
            rules: vec![Planned {
                rule,
                targets: (0..targets)
                    .map(|n| mailrs_domain::Target {
                        account_id: 1,
                        thread_id: n.to_string(),
                        message_id: None,
                    })
                    .collect(),
            }],
            left_out,
            unchecked,
            cancelled: false,
        }
    }

    #[test]
    fn a_check_lists_each_rule_that_changes_mail_and_what_it_left_out() {
        let view = plan_view(&plan(3, 1, 2), |_| None);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].count, "3 messages");
        assert!(view.rows[0].criteria.contains("news@example.com"));
        assert!(view.can_run);
        assert_eq!(
            view.notes,
            [
                "1 rule cannot run on stored mail and was left out.",
                "2 messages have no stored text, so rules that read words skipped them."
            ]
        );
        let none = plan_view(&plan(0, 0, 0), |_| None);
        assert!(none.rows.is_empty() && !none.can_run);
        assert_eq!(none.notes, ["Nothing in this folder matches."]);
    }

    #[test]
    fn a_run_says_what_changed_and_undo_what_came_back() {
        let done = RunDone {
            changed: 2,
            failed: 1,
            first_error: Some("the server said no".into()),
            recorded: vec![mailrs_sync::Recorded::for_tests(1)],
            ..RunDone::default()
        };
        let said = ran(&done);
        assert_eq!(said.changed.as_deref(), Some("2 messages changed"));
        assert_eq!(
            said.failed.as_deref(),
            Some("Could not run the rules: the server said no")
        );
        assert_eq!(
            ran(&RunDone::default()),
            Ran {
                failed: None,
                changed: None
            }
        );
        let back = RunUndone {
            restored: 2,
            ..RunUndone::default()
        };
        assert_eq!(undone(&back), "2 messages restored");
        assert_eq!(places(&[])[0].0, "Inbox");
    }
}
