//! What a program's reply asks the window for, as presses of the window's
//! own buttons, so Undo takes them back like any other.

use mailrs_domain::{AccountId, EpochMillis, Label, LabelKind, Target};
use mailrs_sync::{Mailbox, Offers, TriageAction};

use super::{Destination, Reply};
use crate::filing::picker::{move_choice, shown_name};
use crate::offered::Filing;
use crate::press::reach::Reach;
use crate::press::{Button, Press};

/// The message a reply is about, and what its account does with mail.
pub struct About<'a> {
    pub account_id: AccountId,
    /// The message is in Junk now.
    pub in_junk: bool,
    /// The labels and folders of its account.
    pub labels: &'a [Label],
    pub offers: Offers,
}

/// What a reply comes to.
#[derive(Debug, Default)]
pub struct FollowUp {
    /// In the order to make them: one that takes the message out of the
    /// list comes last, since it can move the reader on.
    pub presses: Vec<Press>,
    /// The names the account has no label or folder for.
    pub missing: Vec<String>,
}

/// The presses `reply` asks for on the message `about` names. A label or
/// folder the account has not got is left out and named in `missing`.
/// `when` words the hour of a reminder.
pub fn follow_up(
    reply: &Reply,
    about: &About<'_>,
    when: impl Fn(EpochMillis) -> String,
) -> FollowUp {
    let mut out = FollowUp::default();
    let named = |name: &str| {
        about
            .labels
            .iter()
            .find(|label| label.kind == LabelKind::User && label.name.eq_ignore_ascii_case(name))
    };
    for (name, add) in [(&reply.label, true), (&reply.remove_label, false)] {
        let Some(name) = name else { continue };
        match named(name).filter(|_| about.offers.labels) {
            Some(label) => out.presses.push(Press::Label(match add {
                true => TriageAction::AddLabel(label.id.clone()),
                false => TriageAction::RemoveLabel(label.id.clone()),
            })),
            None => out.missing.push(name.clone()),
        }
    }
    if let Some(color) = reply.flag {
        out.presses.push(Press::Flag(color));
    }
    match reply.mark_read {
        Some(true) => out.presses.push(Press::Button(Button::MarkRead)),
        Some(false) => out.presses.push(Press::Button(Button::MarkUnread)),
        None => {}
    }
    match reply.destination() {
        // The Junk button switches between the two, so what the message is
        // now decides whether there is anything to do. Not junk would
        // bring archived mail back to the inbox.
        Some(Destination::Junk) if !about.in_junk => {
            out.presses.push(Press::Label(TriageAction::Junk));
        }
        Some(Destination::NotJunk) if about.in_junk => {
            out.presses.push(Press::Label(TriageAction::NotJunk));
        }
        Some(Destination::Junk | Destination::NotJunk) | None => {}
        Some(Destination::Named(name)) => match named(name) {
            Some(label) => out.presses.push(move_choice(
                Filing::of([about.offers]),
                about.account_id,
                &label.id,
                &shown_name(&label.name),
                false,
            )),
            None => out.missing.push(name.to_string()),
        },
        Some(Destination::Later(at)) => out.presses.push(Press::Remind { at, when: when(at) }),
        Some(Destination::Archive) => out.presses.push(Press::Button(Button::Archive)),
    }
    out
}

/// The target `press` changes when the program was handed `target`: that
/// message or conversation, and for a reminder, which is kept for the
/// conversation, all of it.
pub fn target_of(press: &Press, target: &Target) -> Target {
    match press {
        Press::Remind { .. } => Target {
            message_id: None,
            ..target.clone()
        },
        _ => target.clone(),
    }
}

/// What `press` reaches: `target` alone, picked from `mailbox`.
pub fn reach(press: &Press, target: &Target, mailbox: &Mailbox) -> Reach {
    Reach {
        targets: vec![target_of(press, target)],
        marks: Default::default(),
        muted: false,
        mailbox: mailbox.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(id: &str, name: &str, kind: LabelKind) -> Label {
        Label {
            id: id.into(),
            name: name.into(),
            kind,
            role: None,
            account_id: 1,
            color: None,
        }
    }

    fn presses(reply: &Reply, in_junk: bool, offers: Offers) -> FollowUp {
        let labels = [
            label("Label_1", "Support", LabelKind::User),
            label("INBOX", "Inbox", LabelKind::System),
        ];
        let about = About {
            account_id: 1,
            in_junk,
            labels: &labels,
            offers,
        };
        follow_up(reply, &about, |_| "tomorrow".to_string())
    }

    #[test]
    fn a_label_goes_by_its_name_in_any_case_and_leaving_the_list_comes_last() {
        let reply = Reply {
            label: Some("support".into()),
            mark_read: Some(true),
            archive: true,
            ..Reply::default()
        };
        assert_eq!(
            presses(&reply, false, Offers::EVERYTHING).presses,
            [
                Press::Label(TriageAction::AddLabel("Label_1".into())),
                Press::Button(Button::MarkRead),
                Press::Button(Button::Archive),
            ]
        );
    }

    #[test]
    fn a_name_the_account_has_not_got_is_said_and_a_system_one_is_no_label() {
        let reply = Reply {
            label: Some("Inbox".into()),
            move_to: Some("Cases".into()),
            ..Reply::default()
        };
        let out = presses(&reply, false, Offers::EVERYTHING);
        assert!(out.presses.is_empty());
        assert_eq!(out.missing, ["Inbox", "Cases"]);
    }

    #[test]
    fn an_account_with_folders_takes_no_label() {
        let reply = Reply {
            label: Some("Support".into()),
            ..Reply::default()
        };
        let offers = Offers {
            labels: false,
            ..Offers::EVERYTHING
        };
        assert_eq!(presses(&reply, false, offers).missing, ["Support"]);
    }

    #[test]
    fn junk_is_pressed_only_where_it_changes_something() {
        let reply = |junk| Reply {
            junk: Some(junk),
            ..Reply::default()
        };
        let pressed = |junk, in_junk| presses(&reply(junk), in_junk, Offers::EVERYTHING).presses;
        assert_eq!(
            pressed(true, false),
            [Press::Label(TriageAction::Junk)]
        );
        assert!(pressed(true, true).is_empty());
        assert!(pressed(false, false).is_empty());
        assert_eq!(
            pressed(false, true),
            [Press::Label(TriageAction::NotJunk)]
        );
    }

    #[test]
    fn a_reminder_takes_the_whole_conversation() {
        let target = Target {
            message_id: Some("m1".into()),
            ..Target::thread(1, "t1")
        };
        let remind = Press::Remind {
            at: 5,
            when: "tomorrow".into(),
        };
        assert_eq!(target_of(&remind, &target), Target::thread(1, "t1"));
        assert_eq!(target_of(&Press::Flag(None), &target), target);
    }
}
