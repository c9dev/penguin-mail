//! What answering, proposing and adding an invitation does, and what each
//! says afterwards: the toast, the line under the buttons, and which
//! answer the card shows. `mailrs_sync` decides how an answer goes out;
//! this words where it went, for both windows.
//!
//! The words are worked out from what the sync reported, away from the
//! calls, so a test hands in a `Sent` and reads the lines.

use mailrs_domain::invitation::{Answer, Invitation, Scope, When};
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_domain::{Address, EpochMillis};
use mailrs_sync::calendar::Added;
use mailrs_sync::{Permitted, Sent, Spot, Told};

use super::{AddTo, Showing};
use crate::core::Core;

/// What an answer left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered {
    /// The answer the card shows from now on: the new one, or the one it
    /// had when nobody could be told.
    pub stands: Option<Answer>,
    /// The line under the buttons, once the organizer is told.
    pub went: Option<String>,
    pub toast: String,
    /// The calendar's copy changed, so the window reads it again.
    pub calendar_changed: bool,
    /// The account withholds the calendar permission, which an offer asks for.
    pub needs_permission: bool,
    /// The provider has the calendar switched off: its name, and the page
    /// that turns it on.
    pub api_off: Option<(String, String)>,
}

/// The words for an answer that went (or could not): `before` is what the
/// card showed until now.
pub fn answered(
    sent: &Sent,
    answer: Answer,
    before: Option<Answer>,
    organizer: Option<&str>,
) -> Answered {
    let calendar_changed = sent.told == Told::Calendar;
    let (stands, went, toast) = match sent.told {
        Told::Nobody => (
            before,
            None,
            gettext(
                "This invitation names no organizer, so there is nobody \
                 to reply to",
            ),
        ),
        told => (
            Some(answer),
            Some(went(told, organizer)),
            replied(answer, told),
        ),
    };
    Answered {
        stands,
        went,
        toast,
        calendar_changed,
        needs_permission: sent.needs_permission,
        api_off: sent
            .api_off
            .as_ref()
            .map(|off| (off.service.clone(), off.enable_url.clone())),
    }
}

/// Whether `answer` waits for the person's word: declining a whole series
/// is no small answer.
fn asks_first(answer: Answer, scope: Scope, invitation: &Invitation) -> bool {
    answer == Answer::No && scope == Scope::Series && invitation.occurrence.is_some()
}

/// The question before declining a series with `left` meetings to come, or
/// one that does not end.
fn decline_all_line(left: Option<usize>) -> String {
    match left {
        Some(count) => fill_plural(
            "Decline all {count} meetings of this series?",
            "Decline all {count} meetings of this series?",
            count,
            &[("count", &count.to_string())],
        ),
        None => gettext("Decline every meeting of this series?"),
    }
}

/// The question to put before this answer goes out, naming how many
/// meetings it declines, or none when nothing has to be asked.
pub async fn decline_question(
    core: &Core,
    account_id: mailrs_domain::AccountId,
    invitation: &Invitation,
    answer: Answer,
    scope: Scope,
) -> Option<String> {
    if !asks_first(answer, scope, invitation) {
        return None;
    }
    let (invitations, counted) = (core.invitations(), invitation.clone());
    let now = chrono::Utc::now().timestamp_millis();
    let left = core
        .call(async move { invitations.meetings_left(account_id, &counted, now).await })
        .await
        .ok()
        .flatten();
    Some(decline_all_line(left))
}

/// Sends the answer to the invitation `showing` holds.
pub async fn answer(
    core: &Core,
    account_id: mailrs_domain::AccountId,
    showing: &Showing,
    answer: Answer,
    scope: Scope,
    note: Option<String>,
) -> Result<Answered, String> {
    let Some(me) = showing.answering_as() else {
        return Err(gettext(
            "This invitation names no event, so there is nothing to answer",
        ));
    };
    if showing.invitation.uid.trim().is_empty() {
        return Err(gettext(
            "This invitation names no event, so there is nothing to answer",
        ));
    }
    let organizer = showing
        .invitation
        .organizer
        .as_ref()
        .map(|who| who.display().to_string());
    let (invitation, before) = (showing.invitation.clone(), showing.answer);
    let invitations = core.invitations();
    let sent = core
        .call(async move {
            invitations
                .answer(
                    account_id,
                    &invitation,
                    &me,
                    answer,
                    scope,
                    note,
                    mailrs_sync::now_millis(),
                )
                .await
        })
        .await
        .map_err(|err| err.to_string())?;
    Ok(answered(&sent, answer, before, organizer.as_deref()))
}

/// What a proposal says once it went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposed {
    pub toast: String,
    /// The line under the buttons, none when nobody was asked.
    pub went: Option<String>,
}

/// The words for a proposal's outcome.
pub fn proposed(told: Told, organizer: Option<&str>) -> Proposed {
    match told {
        Told::Nobody => Proposed {
            toast: gettext("This invitation names no organizer, so there is nobody to ask"),
            went: None,
        },
        _ => Proposed {
            toast: gettext("New time proposed. The organizer decides."),
            went: Some(match organizer {
                Some(organizer) => fill(
                    &gettext("Proposed a new time to {organizer}"),
                    &[("organizer", organizer)],
                ),
                None => gettext("Proposed a new time"),
            }),
        },
    }
}

/// Mails the organizer the proposal to move the event to `starts_at`.
pub async fn propose(
    core: &Core,
    account_id: mailrs_domain::AccountId,
    invitation: Invitation,
    me: Address,
    scope: Scope,
    starts_at: EpochMillis,
) -> Result<Proposed, String> {
    let organizer = invitation
        .organizer
        .as_ref()
        .map(|who| who.display().to_string());
    let Some(when) = moved(&invitation, starts_at) else {
        return Err(gettext("This event has no time to move"));
    };
    let invitations = core.invitations();
    let told = core
        .call(async move {
            invitations
                .propose(
                    account_id,
                    &invitation,
                    &me,
                    &when,
                    scope,
                    mailrs_sync::now_millis(),
                )
                .await
        })
        .await
        .map_err(|err| err.to_string())?;
    Ok(proposed(told, organizer.as_deref()))
}

/// What adding a file's events did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Imported {
    /// They went on a calendar: its name and where each sits, and a toast
    /// when some were left out.
    Added {
        calendar: String,
        spots: Vec<Spot>,
        toast: Option<String>,
    },
    /// Nothing in the file has a start time.
    Nothing(String),
    /// The account withholds the calendar permission.
    NeedsPermission,
}

/// The words for what an import did.
pub fn imported(done: Permitted<Added>) -> Imported {
    match done {
        Permitted::Done(added) if added.spots.is_empty() => Imported::Nothing(gettext(
            "Nothing in this file can be added, since its events have no start time",
        )),
        Permitted::Done(added) => Imported::Added {
            calendar: added.calendar,
            spots: added.spots,
            toast: (added.skipped > 0)
                .then(|| gettext("Some events were left out, since they have no start time")),
        },
        Permitted::NeedsPermission => Imported::NeedsPermission,
    }
}

/// Adds `events` to the calendar `target` names.
pub async fn import(
    core: &Core,
    target: AddTo,
    events: Vec<Invitation>,
) -> Result<Imported, String> {
    let calendar = core.calendar();
    let account_id = target.account_id;
    let done = core
        .call(async move {
            calendar
                .import(account_id, Some(&target.calendar), &events)
                .await
        })
        .await
        .map_err(|err| err.to_string())?;
    Ok(imported(done))
}

/// What a failed answer says.
pub fn answer_failed_line(reason: &str) -> String {
    fill(
        &gettext("Could not send your reply: {reason}"),
        &[("reason", reason)],
    )
}

/// What a failed proposal says.
pub fn proposal_failed_line(reason: &str) -> String {
    fill(
        &gettext("Could not send your proposal: {reason}"),
        &[("reason", reason)],
    )
}

/// What a failed add says.
pub fn add_failed_line(reason: &str) -> String {
    fill(
        &gettext("Could not add to your calendar: {reason}"),
        &[("reason", reason)],
    )
}

/// The folder an invitation's `.ics` is written to for the desktop's
/// calendar to open: the demo's own, so a demo leaves nothing behind.
pub fn file_folder(demo: Option<&std::path::Path>) -> std::path::PathBuf {
    match demo {
        Some(demo) => demo.join("invitations"),
        None => crate::folders::cache()
            .join("penguin-mail")
            .join("invitations"),
    }
}

/// The event moved to `starts_at`, keeping the length the organizer gave
/// it. An event with no end of its own is proposed as an hour, which is
/// what the calendar on the other side will draw.
pub fn moved(invitation: &Invitation, starts_at: EpochMillis) -> Option<When> {
    let Some(When::At {
        starts_at: was,
        ends_at,
    }) = invitation.when
    else {
        return None;
    };
    let length = ends_at.map_or(60 * 60 * 1_000, |ends_at| ends_at - was);
    Some(When::At {
        starts_at,
        ends_at: Some(starts_at + length),
    })
}

/// The toast an answer leaves: the answer the user gave, and that the
/// organizer now knows it.
pub fn replied(answer: Answer, told: Told) -> String {
    let said = match answer {
        Answer::Yes => gettext("Replied Yes"),
        Answer::No => gettext("Replied No"),
        Answer::Maybe => gettext("Replied Maybe"),
    };
    let pattern = match told {
        Told::Calendar => gettext("{answer}. The organizer has been told."),
        _ => gettext("{answer}. Your reply is on its way to the organizer."),
    };
    fill(&pattern, &[("answer", &said)])
}

/// The line under the buttons: where the answer went. Google files the
/// answer on the user's own calendar as well, so the two roads leave the
/// user in different places and the card says which.
pub fn went(told: Told, organizer: Option<&str>) -> String {
    match (told, organizer) {
        (Told::Calendar, _) => gettext("Answered on your calendar"),
        (_, Some(organizer)) => fill(
            &gettext("Replied by email to {organizer}"),
            &[("organizer", organizer)],
        ),
        (_, None) => gettext("Replied by email"),
    }
}

/// A file name for the event, so the calendar app shows something better
/// than a random string while it imports.
pub fn file_name(summary: &str) -> String {
    let stem: String = summary
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let stem = stem.trim_matches('-').to_lowercase();
    let stem: String = stem.chars().take(48).collect();
    if stem.is_empty() {
        "invitation.ics".into()
    } else {
        format!("{stem}.ics")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_meeting() -> Invitation {
        mailrs_domain::invitation::read(
            "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:a@x\r\n\
             DTSTART:20261105T083000Z\r\nSUMMARY:Review\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        )
        .expect("an event")
    }

    fn sent(told: Told) -> Sent {
        Sent {
            told,
            needs_permission: false,
            api_off: None,
        }
    }

    #[test]
    fn only_a_no_to_a_whole_series_asks_first() {
        let single = a_meeting();
        let series = mailrs_domain::invitation::read(
            "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:a@x\r\n\
             DTSTART:20261105T083000Z\r\nRECURRENCE-ID:20261105T080000Z\r\n\
             SUMMARY:Review\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        )
        .expect("one meeting of a series");
        assert!(asks_first(Answer::No, Scope::Series, &series));
        assert!(!asks_first(Answer::No, Scope::Occurrence, &series));
        assert!(!asks_first(Answer::Yes, Scope::Series, &series));
        assert!(!asks_first(Answer::No, Scope::Series, &single));
        assert_eq!(
            decline_all_line(Some(6)),
            "Decline all 6 meetings of this series?"
        );
        assert_eq!(
            decline_all_line(None),
            "Decline every meeting of this series?"
        );
    }

    #[test]
    fn an_event_becomes_a_readable_file_name() {
        assert_eq!(file_name("Q4 roadmap review"), "q4-roadmap-review.ics");
        assert_eq!(file_name("  "), "invitation.ics");
        assert_eq!(file_name("Budget review, Q1"), "budget-review--q1.ics");
        assert!(file_name(&"x".repeat(200)).len() <= 52);
    }

    #[test]
    fn accepting_says_accepted_and_updates_the_card() {
        let said = answered(
            &sent(Told::Organizer),
            Answer::Yes,
            None,
            Some("Priya Raman"),
        );
        assert_eq!(said.stands, Some(Answer::Yes));
        assert_eq!(
            said.went.as_deref(),
            Some("Replied by email to Priya Raman")
        );
        assert_eq!(
            said.toast,
            "Replied Yes. Your reply is on its way to the organizer."
        );
        assert!(!said.calendar_changed);
        // On the calendar the organizer is told by the queue, and the copy changed.
        let said = answered(&sent(Told::Calendar), Answer::No, None, None);
        assert_eq!(said.went.as_deref(), Some("Answered on your calendar"));
        assert!(said.calendar_changed);
    }

    #[test]
    fn an_answer_nobody_can_hear_leaves_the_card_where_it_was() {
        let said = answered(&sent(Told::Nobody), Answer::Maybe, Some(Answer::Yes), None);
        assert_eq!(said.stands, Some(Answer::Yes));
        assert!(said.went.is_none());
        assert!(said.toast.contains("nobody to reply to"));
    }

    #[test]
    fn a_permission_the_account_withholds_comes_with_the_answer() {
        let mut held = sent(Told::Organizer);
        held.needs_permission = true;
        assert!(answered(&held, Answer::Yes, None, None).needs_permission);
    }

    #[test]
    fn a_proposal_names_the_new_time() {
        let event = Invitation {
            when: Some(When::At {
                starts_at: 1_000,
                ends_at: Some(1_000 + 30 * 60 * 1_000),
            }),
            ..a_meeting()
        };
        // The meeting moves whole, keeping its length.
        assert_eq!(
            moved(&event, 5_000),
            Some(When::At {
                starts_at: 5_000,
                ends_at: Some(5_000 + 30 * 60 * 1_000)
            })
        );
        let said = proposed(Told::Organizer, Some("Priya Raman"));
        assert_eq!(
            said.went.as_deref(),
            Some("Proposed a new time to Priya Raman")
        );
        assert_eq!(said.toast, "New time proposed. The organizer decides.");
        assert!(proposed(Told::Nobody, None).went.is_none());
        // An event with no time has nothing to move.
        assert!(
            moved(
                &Invitation {
                    when: None,
                    ..a_meeting()
                },
                1
            )
            .is_none()
        );
    }

    #[test]
    fn an_import_says_where_the_events_went() {
        let spot = Spot {
            account_id: 1,
            calendar: "c".into(),
            id: "e".into(),
            start: 1,
        };
        let added = |spots: Vec<Spot>, skipped| {
            Permitted::Done(Added {
                calendar: "Personal".into(),
                uids: vec!["u".into(); spots.len()],
                spots,
                skipped,
            })
        };
        assert_eq!(
            imported(added(vec![spot.clone()], 1)),
            Imported::Added {
                calendar: "Personal".into(),
                spots: vec![spot],
                toast: Some("Some events were left out, since they have no start time".into()),
            }
        );
        assert!(matches!(
            imported(added(Vec::new(), 2)),
            Imported::Nothing(_)
        ));
        assert_eq!(
            imported(Permitted::NeedsPermission),
            Imported::NeedsPermission
        );
    }
}
