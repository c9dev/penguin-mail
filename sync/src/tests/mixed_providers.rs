//! An IMAP account and a Google account that share one address, the second
//! added for its calendar alone: where an accepted invitation goes, how
//! the address rule reads, and what the lookups by address answer.

use std::collections::HashMap;
use std::sync::Arc;

use mailrs_domain::calendar::{Access, Calendar as Cal, Event};
use mailrs_domain::invitation::{Answer, Invitation, Scope};
use mailrs_domain::{AccountId, Address, RemoveSetting};
use mailrs_graph::GraphError;
use mailrs_store::accounts;

use super::{Connected, ImapHarness, imap_harness};
use crate::calendar_copy::CalendarCopy;
use crate::fake::{Area, FakeGmail, FakeGraph};
use crate::invitations::{Invitations, Target, Told};
use crate::{AccountServices, AccountSync, CalendarService};

const NOW: i64 = 1_773_133_200_000;
const ADDRESS: &str = "me@example.com";

fn cal(id: &str, name: &str, access: Access) -> Cal {
    Cal {
        id: id.into(),
        name: name.into(),
        color: "#3584e4".into(),
        access,
        zone: "UTC".into(),
        primary: id == "primary",
        shown: true,
        hidden: false,
        reminders: Vec::new(),
        all_day_reminders: None,
        ..Default::default()
    }
}

fn me() -> Address {
    Address {
        name: Some("Me".into()),
        email: ADDRESS.into(),
    }
}

fn invite() -> Invitation {
    mailrs_domain::invitation::read(&super::invitations::invite(0, "20260310T090000Z"))
        .expect("an invitation")
}

/// The IMAP account of `ADDRESS` (id 1, no calendar of its own), and a
/// Google account added for its calendar at the same address (id 2) whose
/// calendars are `calendars`. The copy has read the Google calendars.
struct World {
    imap: ImapHarness,
    google: Arc<FakeGmail>,
    twin: AccountId,
    connected: Arc<Connected>,
    invitations: Invitations<Connected>,
    _events: async_channel::Receiver<mailrs_domain::ChangeEvent>,
}

async fn world(calendars: Vec<Cal>) -> World {
    let imap = imap_harness().await;
    let twin = imap
        .db
        .write(|c| {
            // The harness files its account as a Gmail one; it is the IMAP account.
            c.execute("UPDATE accounts SET provider = 'imap' WHERE id = 1", [])?;
            accounts::insert_mail_off_account(c, ADDRESS, 0)
        })
        .await
        .unwrap()
        .expect("the address is held by a mail account of another provider");
    let google = Arc::new(FakeGmail::new());
    google.with(|s| s.calendars = calendars);
    let (sender, events) = async_channel::unbounded();
    let sync = Arc::new(AccountSync::new(
        twin,
        AccountServices::google(Arc::clone(&google)),
        imap.db.clone(),
        sender,
    ));
    let connected = Arc::new(Connected(HashMap::from([
        (imap.account_id, Arc::clone(&imap.sync)),
        (twin, sync),
    ])));
    let copy = Arc::new(CalendarCopy::new(Arc::clone(&connected), imap.db.clone()));
    copy.refresh(twin, NOW).await.unwrap();
    World {
        invitations: Invitations::new(Arc::clone(&connected), imap.db.clone(), copy),
        connected,
        imap,
        google,
        twin,
        _events: events,
    }
}

impl World {
    async fn choose(&self, calendar: &str) {
        let (mail, twin, calendar) = (self.imap.account_id, self.twin, calendar.to_string());
        self.imap
            .db
            .write(move |c| accounts::set_invitation_calendar(c, mail, Some((twin, &calendar))))
            .await
            .unwrap();
    }

    async fn answer(&self, answer: Answer) -> Told {
        self.invitations
            .answer(
                self.imap.account_id,
                &invite(),
                &me(),
                answer,
                Scope::Series,
                None,
                NOW,
            )
            .await
            .unwrap()
            .told
    }

    /// The calendars the Google fake holds the invitation's event on.
    fn saved_on(&self) -> Vec<String> {
        self.google.with(|s| {
            s.calendar_events
                .iter()
                .filter(|e: &&Event| e.uid == super::invitations::UID)
                .map(|e| e.calendar.clone())
                .collect()
        })
    }
}

fn two_calendars() -> Vec<Cal> {
    vec![
        cal("primary", "Personal", Access::Owner),
        cal("team", "Team", Access::Writer),
    ]
}

#[tokio::test]
async fn accepting_over_imap_saves_to_the_chosen_google_calendar_and_replies_over_smtp() {
    let w = world(two_calendars()).await;
    w.choose("team").await;

    let told = w.answer(Answer::Yes).await;

    assert_eq!(told, Told::Organizer);
    assert_eq!(w.saved_on(), ["team"]);
    let sent = w.imap.smtp.sent();
    assert_eq!(sent.len(), 1, "one reply went out over the account's SMTP");
    assert_eq!(sent[0].to, ["priya@example.com"]);
}

#[tokio::test]
async fn a_tentative_answer_saves_the_event_too() {
    let w = world(two_calendars()).await;
    w.choose("team").await;

    w.answer(Answer::Maybe).await;

    assert_eq!(w.saved_on(), ["team"]);
    assert_eq!(w.imap.smtp.sent().len(), 1);
}

#[tokio::test]
async fn declining_replies_and_saves_nothing() {
    let w = world(two_calendars()).await;
    w.choose("team").await;

    w.answer(Answer::No).await;

    assert!(w.saved_on().is_empty());
    assert_eq!(w.imap.smtp.sent().len(), 1);
}

#[tokio::test]
async fn with_nothing_chosen_an_account_with_no_calendar_uses_the_apps_default() {
    let w = world(two_calendars()).await;

    w.answer(Answer::Yes).await;

    assert_eq!(w.saved_on(), ["primary"], "the primary calendar of the app");
    assert_eq!(w.imap.smtp.sent().len(), 1);
}

#[tokio::test]
async fn a_chosen_calendar_that_went_away_falls_back_to_the_default() {
    let w = world(two_calendars()).await;
    w.choose("deleted-long-ago").await;

    let target = w.invitations.target(w.imap.account_id).await.unwrap();

    assert_eq!(
        target,
        Some(Target {
            account_id: w.twin,
            calendar: "primary".into()
        })
    );
}

/// Outlook keeps its own calendar even when the organization blocks the app
/// from it, so mail to that account must not go on another one's.
#[tokio::test]
async fn a_calendar_the_organization_blocks_is_no_target_for_another_account() {
    let w = world(two_calendars()).await;
    let mail = w.imap.account_id;
    let work = w
        .imap
        .db
        .write(move |c| {
            let work = accounts::insert_account(c, "me@work.example", 0)?;
            let held = [cal("cal-1", "Work", Access::Owner)];
            mailrs_store::calendar::save_calendars(c, work, &held)?;
            accounts::set_invitation_calendar(c, mail, Some((work, "cal-1")))?;
            Ok(work)
        })
        .await
        .unwrap();
    let graph = Arc::new(FakeGraph::new());
    let (sender, _events) = async_channel::unbounded();
    let outlook = Arc::new(AccountSync::new(
        work,
        AccountServices::fake_microsoft(Arc::clone(&graph)),
        w.imap.db.clone(),
        sender,
    ));
    let mut accounts = w.connected.0.clone();
    accounts.insert(work, Arc::clone(&outlook));
    let connected = Arc::new(Connected(accounts));
    let copy = Arc::new(CalendarCopy::new(Arc::clone(&connected), w.imap.db.clone()));
    let invitations = Invitations::new(connected, w.imap.db.clone(), copy);
    let at = |account_id, calendar: &str| {
        Some(Target {
            account_id,
            calendar: calendar.into(),
        })
    };
    assert_eq!(invitations.target(mail).await.unwrap(), at(work, "cal-1"));

    graph.refuse(
        Area::Calendar,
        GraphError::AccessDenied {
            code: "ErrorAccessDenied".into(),
        },
    );
    let calendar = outlook.services().calendar.clone().unwrap();
    calendar.calendars().await.unwrap_err();

    assert_eq!(
        invitations.target(mail).await.unwrap(),
        at(w.twin, "primary")
    );
    assert_eq!(invitations.target(work).await.unwrap(), at(work, "cal-1"));
}

#[tokio::test]
async fn a_calendar_the_account_only_reads_is_not_a_target() {
    let w = world(vec![
        cal("primary", "Personal", Access::Reader),
        cal("team", "Team", Access::Writer),
    ])
    .await;
    w.choose("primary").await;

    let target = w.invitations.target(w.imap.account_id).await.unwrap();

    assert_eq!(target.map(|t| t.calendar), Some("team".to_string()));
}

#[tokio::test]
async fn an_event_the_chosen_calendar_holds_already_is_not_saved_twice() {
    let w = world(two_calendars()).await;
    w.choose("team").await;

    w.answer(Answer::Yes).await;
    w.answer(Answer::Yes).await;

    assert_eq!(w.saved_on(), ["team"]);
}

#[tokio::test]
async fn the_lookups_by_address_answer_the_mail_account() {
    let w = world(two_calendars()).await;
    let (mail, twin) = (w.imap.account_id, w.twin);

    let (by_address, mail_only, both) = w
        .imap
        .db
        .read(|c| {
            Ok((
                accounts::account_by_email(c, ADDRESS)?,
                accounts::mail_account_by_email(c, ADDRESS)?,
                accounts::accounts_at(c, ADDRESS)?,
            ))
        })
        .await
        .unwrap();

    assert_eq!(by_address.unwrap().id, mail);
    assert_eq!(mail_only.unwrap().id, mail);
    assert_eq!(both.iter().map(|a| a.id).collect::<Vec<_>>(), [mail, twin]);
    // Every mail path reads the accounts with mail: the twin is not one.
    let all = w.imap.db.read(accounts::list_accounts).await.unwrap();
    assert_eq!(
        mailrs_domain::mail_accounts(&all)
            .iter()
            .map(|a| a.id)
            .collect::<Vec<_>>(),
        [mail]
    );
}

#[tokio::test]
async fn an_address_with_mail_cannot_be_added_again_with_mail() {
    let w = world(two_calendars()).await;

    let (imap_again, pop3, twin_again) = w
        .imap
        .db
        .write(|c| {
            Ok((
                accounts::insert_imap_account(c, ADDRESS, "Work", 0)?,
                accounts::insert_pop3_account(c, ADDRESS, "Work", RemoveSetting::Never, 0)?,
                accounts::insert_mail_off_account(c, ADDRESS, 0)?,
            ))
        })
        .await
        .unwrap();

    assert_eq!(imap_again, Some(w.imap.account_id), "the same IMAP account");
    assert_eq!(pop3, None, "another provider is told the address is taken");
    assert_eq!(twin_again, None, "one calendar-only Google account each");
}
