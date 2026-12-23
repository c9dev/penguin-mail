//! The Rules window's work for every frontend: the list in plain words,
//! the form's setup and its check, and the calls that load, add, replace
//! and delete a rule, each answered in the words a window shows.

use std::sync::Arc;

use mailrs_domain::translate::{fill, gettext, with_reason};
use mailrs_domain::{Account, Filter, Label, LabelKind, MailRoute, Provider};
use mailrs_sync::{BackendError, Permitted, Replaced, RuleList, SyncError};

use super::{
    RuleForm, Unshown, describe_action, describe_criteria, empty_line, offers_never_spam,
    place_line, waiting_line,
};
use crate::core::Core;
use crate::offered::Filing;

/// One rule in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleRow {
    pub id: Option<String>,
    pub criteria: String,
    pub action: String,
    /// What else is true of it: made elsewhere, kept on this computer, off.
    pub note: Option<String>,
    /// The server holds it in a shape the form cannot say: it neither opens
    /// nor deletes.
    pub read_only: bool,
    pub off: bool,
    pub edit_name: String,
    pub delete_name: String,
    /// Why Run Rule Now cannot run it, or none when it can.
    pub run_blocked: Option<String>,
    /// What a screen reader calls the rule's menu.
    pub options_name: String,
}

/// A line with a link to read more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    pub line: String,
    pub link: &'static str,
    pub label: String,
}

/// The window's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesPage {
    pub title: String,
    pub banner: Option<Banner>,
    /// Said above the list: where the rules run.
    pub description: Option<String>,
    /// The server is not answering: changes wait here.
    pub waiting: Option<String>,
    pub rows: Vec<RuleRow>,
    pub elsewhere_title: String,
    pub elsewhere_help: String,
    /// The first line of each block written elsewhere.
    pub elsewhere: Vec<String>,
    /// Said instead of a list when there is nothing to list.
    pub empty: Option<String>,
    /// "Run All Rules Now", while there are rules to run.
    pub run_all: Option<String>,
    /// The folders a run can look in, by name, in the order
    /// [`super::now::places`] gives them.
    pub places: Vec<String>,
}

/// The labels a rule can apply, the person's own, by name.
pub fn user_labels(labels: Vec<Label>) -> Vec<Label> {
    let mut labels: Vec<Label> = labels
        .into_iter()
        .filter(|l| l.kind == LabelKind::User)
        .collect();
    labels.sort_by_key(|l| l.name.to_lowercase());
    labels
}

fn label_name(labels: &[Label], id: &str) -> Option<String> {
    labels
        .iter()
        .find(|l| l.id == id)
        .map(|l| l.name.replace('/', " \u{203a} "))
}

/// The list for `list`. `labels` are the account's user labels, and
/// `shown_here` makes every rule read as kept on this computer, for the
/// demo's screenshot.
pub fn page(
    account: &Account,
    route: Option<MailRoute>,
    list: &RuleList,
    labels: &[Label],
    shown_here: bool,
) -> RulesPage {
    let provider = mailrs_discover::resolved_provider_name(account.provider_name());
    let banner = (account.provider == Provider::Gmail && route == Some(MailRoute::Imap)).then(|| {
        Banner {
            line: crate::offered::reason_on(
                account,
                MailRoute::Imap,
                mailrs_sync::Missing::Rules,
                None,
            ),
            link: crate::offered::FILTERS_LINK,
            label: crate::offered::filters_link_label(),
        }
    });
    let none = list.rules.is_empty() && !list.waiting && list.elsewhere.is_empty();
    let rows = list
        .rules
        .iter()
        .map(|filter| {
            let criteria = describe_criteria(&filter.criteria);
            let action = describe_action(&filter.action, |id| label_name(labels, id));
            let note = if filter.read_only {
                Some(gettext("Made elsewhere. Change it where you made it."))
            } else if filter.off {
                Some(gettext("Off: its folder is not on this server"))
            } else if shown_here
                || list.here.iter().any(|here| filter.id.as_ref() == Some(here))
            {
                Some(gettext("On this computer, while Penguin Mail is open"))
            } else {
                None
            };
            RuleRow {
                id: filter.id.clone(),
                run_blocked: super::why_not_run(filter, list.gmail),
                options_name: fill(&gettext("Options for the rule for {mail}"), &[("mail", &criteria)]),
                edit_name: fill(&gettext("Edit the rule for {mail}"), &[("mail", &criteria)]),
                delete_name: fill(&gettext("Delete the rule for {mail}"), &[("mail", &criteria)]),
                criteria,
                action,
                note,
                read_only: filter.read_only,
                off: filter.off,
            }
        })
        .collect();
    RulesPage {
        title: fill(&gettext("Rules for {account}"), &[("account", &account.email)]),
        banner,
        description: (!none).then(|| place_line(list.place, &provider)),
        waiting: list.waiting.then(|| waiting_line(&provider)),
        rows,
        elsewhere_title: gettext("Rules Written Elsewhere"),
        elsewhere_help: gettext(
            "Penguin Mail keeps these as they are. Change them where they were written.",
        ),
        elsewhere: list
            .elsewhere
            .iter()
            .map(|block| {
                block
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty() && !l.starts_with('#'))
                    .unwrap_or(block.as_str())
                    .to_string()
            })
            .collect(),
        empty: none.then(|| empty_line(list.place, &provider)),
        run_all: (!list.rules.is_empty()).then(|| super::now::run_title(true)),
        places: super::now::places(labels).into_iter().map(|(name, _)| name).collect(),
    }
}

/// What the form offers and says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormSetup {
    pub title: String,
    pub verb: String,
    pub sender_modes: Vec<String>,
    pub label_title: String,
    pub no_label: String,
    /// The labels or folders to apply, as (id, name).
    pub labels: Vec<(String, String)>,
    pub never_spam: bool,
    pub unshown_note: Option<String>,
}

/// Whether the account can match a sender by domain.
pub fn domain_supported(account: &Account, route: Option<MailRoute>) -> bool {
    account.provider != Provider::Microsoft
        && (account.provider != Provider::Gmail || route == Some(MailRoute::Imap))
}

/// The form for a new rule, or for `editing`, with what it cannot show.
pub fn form(
    account: &Account,
    route: Option<MailRoute>,
    filing: Filing,
    labels: &[Label],
    editing: Option<&Filter>,
) -> (FormSetup, RuleForm, Unshown) {
    let mut sender_modes = vec![gettext("Any Sender"), gettext("Sender Contains")];
    if domain_supported(account, route) {
        sender_modes.push(gettext("Sender Domain"));
    }
    let (label_title, no_label) = match filing {
        Filing::Labels => (gettext("Apply Label"), gettext("Don't Apply a Label")),
        Filing::Folders => (gettext("Move to Folder"), gettext("Don't Move")),
    };
    let (form, unshown) = match editing {
        Some(rule) => RuleForm::read(rule, |id| labels.iter().any(|l| l.id == id)),
        None => (RuleForm::default(), Unshown::default()),
    };
    let setup = FormSetup {
        title: if editing.is_some() {
            gettext("Edit Rule")
        } else {
            gettext("New Rule")
        },
        verb: if editing.is_some() {
            gettext("Save")
        } else {
            gettext("Create")
        },
        sender_modes,
        label_title,
        no_label,
        labels: labels
            .iter()
            .map(|l| (l.id.clone(), l.name.replace('/', " \u{203a} ")))
            .collect(),
        never_spam: offers_never_spam(filing),
        unshown_note: (!unshown.is_empty()).then(|| {
            gettext("This rule also does things this form can't show. Saving keeps them.")
        }),
    };
    (setup, form, unshown)
}

/// The filter a form describes with `unshown` put back, or the words that
/// say what is missing.
pub fn check(form: &RuleForm, unshown: &Unshown) -> Result<Filter, String> {
    if form.sender_domain.as_ref().is_some_and(|d| {
        mailrs_domain::SenderDomain::parse(&d.domain, d.include_subdomains).is_none()
    }) {
        return Err(gettext(
            "Enter a domain such as example.com, without @ or wildcards",
        ));
    }
    // The form answers in English, which the assistant hands to the model;
    // sync's Sieve code puts both lines in the catalogue.
    form.filter_keeping(unshown).map_err(gettext)
}

/// What asking for the list came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Loaded {
    List(RuleList),
    NeedsPermission { heading: String, body: String },
    Problem { heading: String, line: String },
    NotSyncing(String),
}

pub async fn load(core: &Core, account: &Account) -> Loaded {
    if core.account(account.id).is_none() {
        return Loaded::NotSyncing(gettext("This account is not syncing yet."));
    }
    let (settings, id) = (core.gmail_settings(), account.id);
    match core.call(async move { settings.rule_list(id).await }).await {
        Ok(Permitted::Done(list)) => Loaded::List(list),
        Ok(Permitted::NeedsPermission) => needs_permission(account),
        Err(err) => Loaded::Problem {
            heading: gettext("Could Not Load the Rules"),
            line: err.to_string(),
        },
    }
}

fn needs_permission(account: &Account) -> Loaded {
    Loaded::NeedsPermission {
        heading: gettext("Allow Rules"),
        body: crate::permission::settings_needed(account.provider),
    }
}

/// How a save or a delete ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    Added(String),
    Saved(String),
    BothRun(String),
    NeedsPermission { heading: String, body: String },
    /// The server runs one script and would drop `script`: ask first.
    WouldReplace {
        script: String,
        heading: String,
        body: String,
    },
    Failed(String),
}

/// The name of the script a refused write would replace.
fn would_replace(err: &anyhow::Error) -> Option<String> {
    match err.downcast_ref::<SyncError>() {
        Some(SyncError::Backend(BackendError::WouldReplace { script })) => Some(script.clone()),
        _ => None,
    }
}

/// The question before Penguin Mail's rules take the place of `script`.
pub fn replace_question(account: &Account, script: &str) -> (String, String) {
    let provider = mailrs_discover::resolved_provider_name(account.provider_name());
    (
        fill(&gettext("Replace \u{201c}{script}\u{201d}?"), &[("script", script)]),
        fill(
            &gettext("{provider} runs one set of rules at a time, and it runs \u{201c}{script}\u{201d} now. Penguin Mail's rules would take its place; \u{201c}{script}\u{201d} stays on the server, switched off."),
            &[("provider", &provider), ("script", script)],
        ),
    )
}

fn refused(account: &Account, err: &anyhow::Error, said: &str) -> Saved {
    match would_replace(err) {
        Some(script) => {
            let (heading, body) = replace_question(account, &script);
            Saved::WouldReplace {
                script,
                heading,
                body,
            }
        }
        None => Saved::Failed(with_reason(said, err, &[])),
    }
}

/// Adds `filter`, or saves it over `editing`.
pub async fn save(core: &Core, account: &Account, editing: Option<Filter>, filter: Filter) -> Saved {
    let (settings, id) = (core.gmail_settings(), account.id);
    match editing {
        None => {
            let added = core
                .call(async move { settings.add_rule(id, filter).await })
                .await;
            match added {
                Ok(Permitted::Done(_)) => Saved::Added(gettext("Rule added")),
                Ok(Permitted::NeedsPermission) => denied(account),
                Err(err) => refused(account, &err, &gettext("Could not add the rule: {reason}")),
            }
        }
        Some(old) => {
            let replaced = core
                .call(async move { settings.replace_rule(id, &old, filter).await })
                .await;
            match replaced {
                Ok(Permitted::Done(Replaced::Swapped(_))) => Saved::Saved(gettext("Rule saved")),
                Ok(Permitted::Done(Replaced::BothRun { error, .. })) => Saved::BothRun(with_reason(
                    &gettext("Saved, but Gmail kept the old rule too, so both run now: {reason}"),
                    &error,
                    &[],
                )),
                Ok(Permitted::NeedsPermission) => denied(account),
                Err(err) => refused(account, &err, &gettext("Could not save the rule: {reason}")),
            }
        }
    }
}

fn denied(account: &Account) -> Saved {
    match needs_permission(account) {
        Loaded::NeedsPermission { heading, body } => Saved::NeedsPermission { heading, body },
        _ => Saved::Failed(String::new()),
    }
}

/// Deletes the rule `id`.
pub async fn delete(core: &Core, account: &Account, id: String) -> Saved {
    let (settings, account_id) = (core.gmail_settings(), account.id);
    match core
        .call(async move { settings.delete_rule(account_id, &id).await })
        .await
    {
        Ok(Permitted::Done(())) => Saved::Saved(gettext("Rule deleted")),
        Ok(Permitted::NeedsPermission) => denied(account),
        Err(err) => Saved::Failed(with_reason(
            &gettext("Could not delete the rule: {reason}"),
            &err,
            &[],
        )),
    }
}

/// Lets Penguin Mail's rules take the place of the script the person runs.
pub async fn take_over(core: &Core, account: &Account) -> Result<(), String> {
    let (settings, id): (Arc<_>, _) = (core.gmail_settings(), account.id);
    core.call(async move { settings.take_over_rules(id).await })
        .await
        .map_err(|err| {
            with_reason(&gettext("Could not add the rule: {reason}"), &err, &[])
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::{FilterAction, FilterCriteria};
    use mailrs_sync::RulesPlace;

    fn account() -> Account {
        Account {
            mail_off: false,
            id: 1,
            email: "dana@example.com".into(),
            state: mailrs_domain::AccountState::Ok,
            provider: Provider::Imap,
            provider_name: None,
        }
    }

    fn rule(id: &str) -> Filter {
        Filter {
            id: Some(id.into()),
            criteria: FilterCriteria {
                from: Some("ann@example.com".into()),
                ..FilterCriteria::default()
            },
            action: FilterAction::default(),
            ..Filter::default()
        }
    }

    fn list(rules: Vec<Filter>) -> RuleList {
        RuleList {
            rules,
            elsewhere: vec![],
            place: RulesPlace::ThisComputer,
            gmail: false,
            here: vec![],
            waiting: false,
        }
    }

    #[test]
    fn no_rules_say_what_a_rule_is() {
        let p = page(&account(), None, &list(vec![]), &[], false);
        assert!(p.empty.unwrap().starts_with("A rule moves, labels or marks mail"));
        assert!(p.description.is_none());
    }

    #[test]
    fn a_rule_made_elsewhere_neither_opens_nor_deletes() {
        let mut r = rule("a");
        r.read_only = true;
        let p = page(&account(), None, &list(vec![r]), &[], false);
        assert!(p.rows[0].read_only);
        assert_eq!(
            p.rows[0].note.as_deref(),
            Some("Made elsewhere. Change it where you made it.")
        );
    }

    #[test]
    fn a_rule_turned_off_says_its_folder_is_gone() {
        let mut r = rule("a");
        r.off = true;
        let p = page(&account(), None, &list(vec![r]), &[], false);
        assert!(p.rows[0].off);
        assert_eq!(p.rows[0].note.as_deref(), Some("Off: its folder is not on this server"));
    }

    #[test]
    fn a_rule_kept_here_says_so() {
        let mut l = list(vec![rule("a"), rule("b")]);
        l.here = vec!["b".into()];
        let p = page(&account(), None, &l, &[], false);
        assert!(p.rows[0].note.is_none());
        assert_eq!(
            p.rows[1].note.as_deref(),
            Some("On this computer, while Penguin Mail is open")
        );
        let shown = page(&account(), None, &l, &[], true);
        assert!(shown.rows[0].note.is_some(), "the demo's screenshot stage");
    }

    #[test]
    fn rules_written_elsewhere_show_their_first_line() {
        let mut l = list(vec![]);
        l.elsewhere = vec!["# comment\n\nrequire [\"fileinto\"];\nif true {}".into()];
        let p = page(&account(), None, &l, &[], false);
        assert_eq!(p.elsewhere, ["require [\"fileinto\"];"]);
        assert!(p.empty.is_none(), "something is written elsewhere");
    }

    #[test]
    fn a_gmail_account_on_imap_points_at_gmail_filters() {
        let mut gmail = account();
        gmail.provider = Provider::Gmail;
        let p = page(&gmail, Some(MailRoute::Imap), &list(vec![]), &[], false);
        assert!(p.banner.is_some());
        let p = page(&gmail, Some(MailRoute::GmailApi), &list(vec![]), &[], false);
        assert!(p.banner.is_none());
    }

    #[test]
    fn labels_sort_by_name_and_nest_with_an_arrow() {
        let label = |id: &str, name: &str, kind| Label {
            id: id.into(),
            name: name.into(),
            kind,
            role: None,
            account_id: 1,
            color: None,
        };
        let labels = user_labels(vec![
            label("2", "work/b", LabelKind::User),
            label("x", "INBOX", LabelKind::System),
            label("1", "Alpha", LabelKind::User),
        ]);
        assert_eq!(labels.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        let (setup, _, _) = form(&account(), None, Filing::Labels, &labels, None);
        assert_eq!(setup.labels[1].1, "work \u{203a} b");
        assert_eq!(setup.title, "New Rule");
    }

    #[test]
    fn a_domain_with_an_at_sign_is_refused() {
        let form = RuleForm {
            sender_domain: Some(mailrs_domain::SenderDomain {
                domain: "@example.com".into(),
                include_subdomains: false,
            }),
            ..RuleForm::default()
        };
        assert_eq!(
            check(&form, &Unshown::default()).unwrap_err(),
            "Enter a domain such as example.com, without @ or wildcards"
        );
        assert_eq!(
            check(&RuleForm::default(), &Unshown::default()).unwrap_err(),
            "Say which mail the rule is for"
        );
    }

    #[test]
    fn editing_keeps_what_the_form_cannot_show() {
        let mut r = rule("a");
        r.criteria.size = Some(1000);
        r.action.add.push(mailrs_domain::MailSet::flagged());
        let (setup, form, unshown) = form(&account(), None, Filing::Labels, &[], Some(&r));
        assert_eq!(setup.verb, "Save");
        assert!(setup.unshown_note.is_some());
        assert!(check(&form, &unshown).unwrap().criteria.size == Some(1000));
    }

    #[test]
    fn a_write_that_would_replace_a_script_asks_first() {
        let err = anyhow::Error::new(SyncError::Backend(BackendError::WouldReplace {
            script: "mine".into(),
        }));
        let saved = refused(&account(), &err, "x {reason}");
        let Saved::WouldReplace { script, heading, .. } = saved else {
            panic!("{saved:?}");
        };
        assert_eq!(script, "mine");
        assert_eq!(heading, "Replace \u{201c}mine\u{201d}?");
    }
}
