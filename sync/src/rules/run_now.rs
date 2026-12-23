//! Run Rule Now and Run All Rules Now: the rules an account lists, run over
//! the mail already stored in one folder. Every kind of rule is a `Filter`
//! by the time it gets here, so one matcher and the mail actions the window
//! uses serve Gmail filters, Sieve, Outlook rules and local rules alike.
//! Nothing here asks a server to run a rule: Graph and Gmail have no call
//! for existing mail.
//!
//! [`RulesEngine::plan`] reads the folder and says what each rule would do,
//! and writes nothing. [`RulesEngine::apply`] runs that plan, and
//! [`RulesEngine::undo`] takes it back.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use mailrs_domain::{AccountId, Filter, FilterAction, MailSet, MessageMeta, Target};
use mailrs_store::{bodies, messages};

use super::{RulesEngine, matching};
use crate::{
    Accounts, AnyRules, BackendError, History, MailAction, MovedFrom, Recorded, SyncError,
    TriageAction,
};

/// Messages read, and targets changed, at a time. The undo stack keeps 20
/// actions, so a chunk this size covers 20,000 messages in one Undo.
const CHUNK: usize = 1000;

/// Why a rule cannot run on stored mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// The rule is turned off.
    Off,
    /// The server keeps the rule in a shape Penguin Mail cannot read all
    /// of, or Outlook has it turned off.
    Unreadable,
    /// The rule forwards mail, which Run Now never does to old mail.
    Forwards,
    /// A search word uses an operator the local matcher cannot check.
    Operators,
}

/// Why `rule` cannot run now, or `None` when it can. `gmail` says the rule
/// is Gmail's, which reads several words one by one; the others read them
/// as one phrase, as the local matcher does.
pub fn unavailable(rule: &Filter, gmail: bool) -> Option<Unavailable> {
    if rule.off {
        return Some(Unavailable::Off);
    }
    if rule.read_only {
        return Some(Unavailable::Unreadable);
    }
    if rule.action.forward.is_some() {
        return Some(Unavailable::Forwards);
    }
    let words = [&rule.criteria.query, &rule.criteria.negated_query];
    let negated = rule.criteria.negated_query.as_deref();
    if words.into_iter().flatten().any(|q| !plain_words(q))
        || (gmail && negated.is_some_and(several_words))
    {
        return Some(Unavailable::Operators);
    }
    None
}

/// Whether `query` is only words and quoted phrases. Gmail's `OR`, `-word`,
/// `label:` and the like mean more than the words, and the local matcher
/// would read them as text.
// shortcut: several plain words match as one phrase, a stricter test than
// Gmail's "all of these words"; upgrade when the matcher splits words. For
// words a message must not have the phrase is the looser test, so
// `several_words` keeps those rules from running.
fn plain_words(query: &str) -> bool {
    let mut quoted = false;
    let outside: String = query
        .chars()
        .map(|c| {
            quoted ^= c == '"';
            if quoted || c == '"' { ' ' } else { c }
        })
        .collect();
    outside.split_whitespace().all(|word| {
        !(word.contains(':')
            || word.starts_with(['-', '{', '+'])
            || word.ends_with('}')
            || matches!(word, "OR" | "AND"))
    })
}

/// Whether `query` holds more than one word or quoted phrase.
fn several_words(query: &str) -> bool {
    let terms = query.split('"').enumerate().map(|(part, text)| {
        // Every second part sits between quotes and counts as one.
        match part % 2 {
            0 => text.split_whitespace().count(),
            _ => usize::from(!text.trim().is_empty()),
        }
    });
    terms.sum::<usize>() > 1
}

/// What one run has done so far, which the window reads while the work
/// goes on, and the flag it sets to stop it.
#[derive(Debug, Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub total: AtomicUsize,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// The messages one rule would change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub rule: Filter,
    pub targets: Vec<Target>,
}

/// What running rules over a folder would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunPlan {
    pub account_id: AccountId,
    pub place: MailSet,
    /// The rules that can run, in order, each with the messages it changes.
    pub rules: Vec<Planned>,
    /// Rules asked for that cannot run, such as one that is off.
    pub left_out: usize,
    /// Messages a word rule could not read, because their text is not
    /// stored here.
    pub unchecked: usize,
    pub cancelled: bool,
}

impl RunPlan {
    /// Messages that would change, counted once per rule that changes them.
    pub fn changes(&self) -> usize {
        self.rules.iter().map(|p| p.targets.len()).sum()
    }
}

/// What applying a plan did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunDone {
    pub changed: usize,
    pub failed: usize,
    pub first_error: Option<String>,
    pub cancelled: bool,
    /// The undo entries it made, oldest first.
    pub recorded: Vec<Recorded>,
}

/// What undoing a run did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunUndone {
    pub restored: usize,
    /// Messages that moved again since, so Undo left them where they are.
    pub left_alone: usize,
    /// Entries that fell off the undo stack.
    pub missing: usize,
}

/// Marks a message gains and loses as the rules pass over it, so a second
/// rule that asks for what the first did changes nothing.
#[derive(Default)]
struct Held {
    gained: Vec<MailSet>,
    lost: Vec<MailSet>,
}

impl Held {
    fn has(&self, meta: &MessageMeta, set: &MailSet) -> bool {
        self.gained.contains(set) || (meta.in_set(set) && !self.lost.contains(set))
    }

    fn changes(&self, meta: &MessageMeta, action: &FilterAction) -> bool {
        action.add.iter().any(|s| !self.has(meta, s))
            || action.remove.iter().any(|s| self.has(meta, s))
    }

    fn apply(&mut self, action: &FilterAction) {
        self.lost.retain(|s| !action.add.contains(s));
        self.gained.retain(|s| !action.remove.contains(s));
        self.gained.extend(action.add.iter().cloned());
        self.lost.extend(action.remove.iter().cloned());
    }
}

/// The indexes of the rules that would change `meta`, in order, and
/// whether a word rule had to skip it for lack of text. `rules` pairs each
/// rule with whether its action takes the message out of the folder, after
/// which no later rule sees it. A rule that stops processing ends the pass
/// whether or not it changed anything. `gmail` says the rules are Gmail's.
pub fn route(
    gmail: bool,
    rules: &[(&Filter, bool)],
    meta: &MessageMeta,
    body: Option<&str>,
) -> (Vec<usize>, bool) {
    let matches = match gmail {
        true => matching::matches_gmail,
        false => matching::matches,
    };
    let (mut hits, mut unchecked, mut held) = (Vec::new(), false, Held::default());
    for (index, (rule, leaves)) in rules.iter().enumerate() {
        let words = matching::needs_body(&rule.criteria);
        if words && body.is_none() {
            unchecked = true;
            continue;
        }
        if !matches(&rule.criteria, meta, body) {
            continue;
        }
        if held.changes(meta, &rule.action) {
            hits.push(index);
            held.apply(&rule.action);
            if *leaves {
                break;
            }
        }
        if rule.stop_processing {
            break;
        }
    }
    (hits, unchecked)
}

fn relabel(action: &FilterAction) -> TriageAction {
    TriageAction::Relabel {
        add: action.add.clone(),
        remove: action.remove.clone(),
    }
}

impl<A: Accounts> RulesEngine<A> {
    /// What `rules`, in this order, would do to the mail stored in `place`.
    /// Rules that cannot run are left out and counted. Writes nothing.
    pub async fn plan(
        &self,
        account_id: AccountId,
        rules: &[Filter],
        place: &MailSet,
        progress: &Progress,
    ) -> Result<RunPlan, SyncError> {
        let sync = self
            .accounts
            .account(account_id)
            .ok_or(SyncError::UnknownAccount(account_id))?;
        let gmail = matches!(sync.services().rules, Some(AnyRules::Google(_)));
        let mut kept: Vec<(&Filter, bool)> = Vec::new();
        let mut left_out = 0;
        for rule in rules {
            if unavailable(rule, gmail).is_some() {
                left_out += 1;
                continue;
            }
            match sync.leaves(&relabel(&rule.action), place).await {
                Ok(leaves) => kept.push((rule, leaves)),
                Err(SyncError::Backend(BackendError::Unsupported)) => left_out += 1,
                Err(err) => return Err(err),
            }
        }
        let mut plan = RunPlan {
            account_id,
            place: place.clone(),
            rules: kept
                .iter()
                .map(|(rule, _)| Planned {
                    rule: (*rule).clone(),
                    targets: Vec::new(),
                })
                .collect(),
            left_out,
            unchecked: 0,
            cancelled: false,
        };
        if kept.is_empty() {
            return Ok(plan);
        }
        let words = kept.iter().any(|(r, _)| matching::needs_body(&r.criteria));
        let held_place = place.clone();
        let mut ids: Vec<String> = self
            .db
            .read(move |c| messages::held_by(c, account_id, &held_place))
            .await?
            .into_iter()
            .collect();
        ids.sort();
        progress.total.store(ids.len(), Ordering::Relaxed);
        progress.done.store(0, Ordering::Relaxed);
        for chunk in ids.chunks(CHUNK) {
            if progress.cancelled() {
                plan.cancelled = true;
                break;
            }
            let chunk = chunk.to_vec();
            let (metas, texts) = self
                .db
                .read(move |c| {
                    let metas = messages::by_ids(c, account_id, &chunk)?;
                    let mut texts = Vec::with_capacity(metas.len());
                    for meta in &metas {
                        texts.push(match words {
                            true => {
                                bodies::peek_body(c, account_id, &meta.id)?.and_then(|b| b.text)
                            }
                            false => None,
                        });
                    }
                    Ok((metas, texts))
                })
                .await?;
            for (meta, text) in metas.iter().zip(&texts) {
                // Rules that read no words never need the text, so they
                // see the message with or without it.
                let (hits, unchecked) = route(gmail, &kept, meta, text.as_deref());
                plan.unchecked += usize::from(unchecked);
                for index in hits {
                    plan.rules[index].targets.push(Target {
                        account_id,
                        thread_id: meta.thread_id.clone(),
                        message_id: Some(meta.id.clone()),
                    });
                }
            }
            progress.done.fetch_add(metas.len(), Ordering::Relaxed);
        }
        Ok(plan)
    }

    /// Runs `plan` through the mail actions the window uses, rule by rule,
    /// each on a folder's own mail only. Every batch goes on the undo
    /// stack. A cancel stops between batches and keeps what was done.
    pub async fn apply(&self, plan: &RunPlan, progress: &Progress) -> RunDone {
        let _one = self.running.lock().await;
        let from = MovedFrom::one(plan.account_id, plan.place.clone());
        let mut done = RunDone::default();
        progress.done.store(0, Ordering::Relaxed);
        progress.total.store(plan.changes(), Ordering::Relaxed);
        for planned in &plan.rules {
            for chunk in planned.targets.chunks(CHUNK) {
                if progress.cancelled() {
                    done.cancelled = true;
                    return done;
                }
                let outcome = self
                    .actions
                    .run_from(
                        chunk,
                        MailAction::Triage(relabel(&planned.rule.action)),
                        History::Record,
                        &from,
                    )
                    .await;
                done.changed += outcome.done.len();
                done.failed += outcome.failed.len();
                if done.first_error.is_none() {
                    done.first_error = outcome.first_error().map(str::to_string);
                }
                done.recorded.extend(outcome.recorded);
                progress.done.fetch_add(chunk.len(), Ordering::Relaxed);
            }
        }
        done
    }

    /// Takes back what a run did, newest batch first.
    pub async fn undo(&self, recorded: &[Recorded]) -> RunUndone {
        let mut undone = RunUndone::default();
        for entry in recorded.iter().rev() {
            match self.actions.undo_this(*entry).await {
                Some(back) => {
                    undone.restored += back.outcome.done.len();
                    undone.left_alone += back.outcome.failed.len();
                }
                None => undone.missing += 1,
            }
        }
        undone
    }
}
