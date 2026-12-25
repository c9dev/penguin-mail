//! Leaving a mailing list and blocking a sender, worked out without a
//! window: what a thread offers, the way out of it, the questions in
//! front of the person, the leaving itself and the words after it.
//!
//! The GTK window and `ffi` both call this. Each keeps the dialogs and
//! the toast, and reads a page its own way: the GTK window with a hidden
//! WebKit view, the Mac app by handing the page to the person's browser.

use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{AccountId, Address, Target};
use mailrs_store::unsubscribes::How;
use mailrs_sync::unsubscribe::{Unsubscribe, choose_with_body};
use mailrs_sync::{Leave, Permitted};

use super::{ListLine, RequestSent, Way, sent_to, summary};
use crate::core::Core;
use crate::open_thread::OpenThread;
use crate::unsubscribe_page::Outcome;

/// What the thread on screen offers to leave: the newest message's list
/// and the way the sender gave for it.
pub struct Offer {
    /// The thread the person asked on, which the answers are held to.
    pub target: Target,
    /// The sender as a person reads it, "Trail Notes".
    pub sender: String,
    /// The sender's address, which the left list is kept under.
    pub email: String,
    pub method: Unsubscribe,
    /// Where the message was sent, To and Cc.
    pub sent_to: Vec<String>,
}

/// The offer of the thread `open` shows, or nothing when its newest
/// message gives no way out Penguin Mail can use.
pub fn offer(open: &OpenThread) -> Option<Offer> {
    let (meta, body) = open.list_unsubscribe()?;
    let sender = meta
        .from
        .as_ref()
        .map(|a| a.display().to_string())
        .unwrap_or_else(|| gettext("this list"));
    let email = meta
        .from
        .as_ref()
        .map(|a| a.email.clone())
        .unwrap_or_default();
    let sent_to = meta
        .to
        .iter()
        .chain(meta.cc.iter())
        .map(|a| a.email.clone())
        .collect();
    // `list_unsubscribe` answers only a message this finds a way out of,
    // so a link Penguin Mail cannot use never gets here.
    let method = choose_with_body(
        body.list_unsubscribe.as_deref(),
        body.one_click_unsubscribe,
        body.html.as_deref(),
    )?;
    Some(Offer {
        target: open.target(),
        sender,
        email,
        method,
        sent_to,
    })
}

/// What the toast says for a thread with nothing to leave.
pub fn no_link_line() -> String {
    gettext("This message has no unsubscribe link")
}

/// How the offer is carried out.
pub struct Route {
    /// What the question says the press will do.
    pub way: Way,
    /// The page to read, for a way that goes through one.
    pub page: Option<String>,
    /// How the left list is kept.
    pub how: How,
    /// The address the newsletter came to, which a page is typed and a
    /// request mail goes from.
    pub address: String,
}

/// The way out of `offer`, for an account whose own addresses are `mine`.
pub fn route(offer: &Offer, mine: &[String], account: &str) -> Route {
    let address = sent_to(&offer.sent_to, mine, account);
    let (way, page) = match &offer.method {
        Unsubscribe::OneClick(_) => (Way::OneClick, None),
        Unsubscribe::Email { to, subject, body } => (
            Way::Mail {
                from: address.clone(),
                to: to.clone(),
                subject: subject.clone(),
                body: body.clone(),
            },
            None,
        ),
        Unsubscribe::Page(url) | Unsubscribe::BodyLink(url) => (Way::Reading, Some(url.clone())),
    };
    let how = match &offer.method {
        Unsubscribe::OneClick(_) => How::OneClick,
        Unsubscribe::Email { .. } => How::Email,
        Unsubscribe::Page(_) | Unsubscribe::BodyLink(_) => How::Page,
    };
    Route {
        way,
        page,
        how,
        address,
    }
}

/// The line the question holds for `sender`.
pub fn line(sender: &str, way: Way) -> ListLine {
    ListLine {
        name: sender.to_string(),
        way,
    }
}

/// The question before any sender page is contacted: its heading and what
/// loading one tells the sender.
pub fn pages_question() -> (String, String) {
    (
        gettext("Load Unsubscribe Pages?"),
        gettext(
            "Loading these pages contacts their servers and runs their scripts. The sender may learn that you opened the link, and opening it may unsubscribe you. You will be asked again before a form is submitted.",
        ),
    )
}

/// How leaving a list without a page ended.
pub enum Left {
    Ended(Outcome),
    /// The request mail waits in the Outbox, so the list has not heard
    /// yet.
    Waiting,
}

/// What a caller does for the request mail: sends it from `from` to `to`
/// with the subject and body, and says whether it left.
pub trait Mailer {
    fn send(
        &self,
        from: &str,
        to: &str,
        subject: String,
        body: String,
    ) -> impl Future<Output = Result<RequestSent, String>>;
}

/// Leaves a mailing list the way `how` says and does what `mailrs_sync`
/// leaves to the app: sending the request from `from`, the address the
/// list writes to, and waiting for the outbox to send it. A page comes
/// back for the caller to open.
pub async fn leave_list(
    core: &Core,
    account_id: AccountId,
    how: Unsubscribe,
    from: &str,
    mailer: &impl Mailer,
) -> Left {
    let actions = core.actions();
    let leave = core
        .call(async move { actions.unsubscribe(account_id, how).await })
        .await;
    match leave {
        Ok(Leave::Done) => Left::Ended(Outcome::Done),
        Ok(Leave::Send { to, subject, body }) => {
            match mailer.send(from, &to, subject, body).await {
                Ok(RequestSent::Sent) => Left::Ended(Outcome::Done),
                Ok(RequestSent::Waiting) => Left::Waiting,
                Err(why) => Left::Ended(Outcome::Failed(why)),
            }
        }
        Ok(Leave::Open(url)) => Left::Ended(Outcome::OpenInBrowser(url)),
        Err(err) => Left::Ended(Outcome::Failed(err.to_string())),
    }
}

/// The toast for a request the Outbox still holds.
pub fn waiting_line(sender: &str) -> String {
    fill(
        &gettext(
            "The request to leave {sender} waits in the Outbox. It goes out as soon as it can.",
        ),
        &[("sender", sender)],
    )
}

/// What follows an outcome, in the order the window does it.
#[derive(Debug, PartialEq, Eq)]
pub struct Closing {
    /// A page to open in the person's browser: they said yes to leaving
    /// by it, so opening it is the rest of what they asked for.
    pub open: Option<String>,
    /// The list let go: the band goes, and the list is kept as left.
    pub left: bool,
    /// What the toast says.
    pub said: String,
    /// A page the toast offers to open: the one the form left, when the
    /// form went in and the page said nothing either way, or the
    /// one-click link's page, when the list's server turned the request
    /// down or never answered it.
    pub opening: Option<String>,
}

/// The link a one-click way out sends its request to. A list's server can
/// turn the request down or never answer it, and the link still leads to
/// the sender's page, where the person can finish by hand.
pub fn one_click_page(method: &Unsubscribe) -> Option<String> {
    match method {
        Unsubscribe::OneClick(url) => Some(url.clone()),
        _ => None,
    }
}

/// What `outcome` means for the window, for the list `sender` names, left
/// by a way whose [`one_click_page`] is `one_click_page`.
pub fn closing(sender: &str, outcome: &Outcome, one_click_page: Option<&str>) -> Closing {
    let open = match outcome {
        Outcome::OpenInBrowser(url) => Some(url.clone()),
        _ => None,
    };
    let opening = match outcome {
        // The form went in and the page said nothing either way. Whoever
        // wants to know can look at what it did say, which is the page
        // the press left, not the form.
        Outcome::Unclear(url) => Some(url.clone()),
        Outcome::Failed(_) => one_click_page.map(str::to_owned),
        _ => None,
    };
    Closing {
        open,
        left: *outcome == Outcome::Done,
        said: summary(sender, outcome),
        opening,
    }
}

/// Keeps that the person left the list `sender` writes from, so its
/// conversations stop offering Unsubscribe. The list let go either way,
/// so a store that would not take the note goes to the log.
pub async fn keep_left(core: &Core, account_id: AccountId, sender: String, how: How) {
    if sender.is_empty() {
        return;
    }
    let actions = core.actions();
    let kept = core
        .call(async move { actions.left(account_id, &sender, how).await })
        .await;
    if let Err(err) = kept {
        tracing::warn!(error = %err, "could not keep the list the person left");
    }
}

/// The sender to block and the thread they wrote in, from the thread on
/// screen: the newest message not from the person.
pub fn block_offer(open: &OpenThread) -> Option<(Address, Target)> {
    Some((open.other_sender()?.clone(), open.target()))
}

/// What the toast says with no one to block.
pub fn no_one_to_block_line() -> String {
    gettext("Open a message from the sender to block")
}

/// The question before a sender is blocked.
pub struct BlockQuestion {
    pub heading: String,
    pub body: String,
    pub verb: String,
}

pub fn block_question(sender: &Address) -> BlockQuestion {
    BlockQuestion {
        heading: fill(&gettext("Block {sender}?"), &[("sender", sender.display())]),
        body: fill(
            &gettext(
                "New mail from {email} goes straight to the Trash. This conversation \
                 moves there now. Remove the rule under Rules to unblock.",
            ),
            &[("email", &sender.email)],
        ),
        verb: gettext("Block"),
    }
}

/// How blocking a sender ended.
pub enum Blocked {
    /// The filter is in place. Moving the thread to the Trash is next.
    Done,
    /// The account has not granted what a filter needs.
    NeedsPermission,
    /// The account is not connected.
    Offline,
    Failed(String),
}

/// Sends future mail from `email` to the Trash with a Gmail filter.
pub async fn block(core: &Core, account_id: AccountId, email: &str) -> Blocked {
    if core.account(account_id).is_none() {
        return Blocked::Offline;
    }
    let settings = core.gmail_settings();
    let email = email.to_string();
    match core
        .call(async move { settings.block_sender(account_id, &email).await })
        .await
    {
        Ok(Permitted::Done(_)) => Blocked::Done,
        Ok(Permitted::NeedsPermission) => Blocked::NeedsPermission,
        Err(err) => Blocked::Failed(blocked_failure(&err.to_string())),
    }
}

/// "Could not block the sender: {reason}".
pub fn blocked_failure(reason: &str) -> String {
    fill(
        &gettext("Could not block the sender: {reason}"),
        &[("reason", reason)],
    )
}

pub fn offline_line() -> String {
    gettext("That account is not connected")
}

/// The toast once the sender is blocked and the thread is in the Trash.
pub fn blocked_line(email: &str) -> String {
    fill(&gettext("Blocked {sender}"), &[("sender", email)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::MessageBody;

    fn address(name: Option<&str>, email: &str) -> Address {
        Address {
            name: name.map(str::to_string),
            email: email.to_string(),
        }
    }

    fn offered(method: Unsubscribe) -> Offer {
        Offer {
            target: Target {
                account_id: 1,
                thread_id: "t".into(),
                message_id: None,
            },
            sender: "Trail Notes".into(),
            email: "hello@trailnotes.example".into(),
            method,
            sent_to: vec!["news@me.example".into(), "other@me.example".into()],
        }
    }

    #[test]
    fn one_click_unsubscribes_without_a_page() {
        let offer = offered(Unsubscribe::OneClick("https://list.example/u/1".into()));
        let route = route(&offer, &["other@me.example".into()], "me@me.example");
        assert!(matches!(route.way, Way::OneClick));
        assert_eq!(route.page, None);
        assert_eq!(route.how, How::OneClick);
        // The address the list wrote to, among the ones the person owns.
        assert_eq!(route.address, "other@me.example");
    }

    #[test]
    fn a_mail_request_goes_from_the_address_the_list_wrote_to() {
        let offer = offered(Unsubscribe::Email {
            to: "leave@list.example".into(),
            subject: "unsubscribe".into(),
            body: String::new(),
        });
        let route = route(&offer, &["news@me.example".into()], "me@me.example");
        let Way::Mail { from, to, .. } = &route.way else {
            panic!("a request mail");
        };
        assert_eq!(
            (from.as_str(), to.as_str()),
            ("news@me.example", "leave@list.example")
        );
        assert_eq!(route.how, How::Email);
    }

    #[test]
    fn a_page_is_read_before_it_is_pressed() {
        let offer = offered(Unsubscribe::Page("https://list.example/leave".into()));
        let route = route(&offer, &[], "me@me.example");
        assert!(matches!(route.way, Way::Reading));
        assert_eq!(route.page.as_deref(), Some("https://list.example/leave"));
        assert_eq!(route.how, How::Page);
        // With no address of the person's among those it named, the
        // account's own is the one a page is typed.
        assert_eq!(route.address, "me@me.example");
    }

    #[test]
    fn a_page_that_says_nothing_clear_offers_to_open_it() {
        let said = closing(
            "Trail Notes",
            &Outcome::Unclear("https://list.example/after".into()),
            None,
        );
        assert_eq!(said.opening.as_deref(), Some("https://list.example/after"));
        assert!(!said.left && said.open.is_none());
        assert_eq!(said.said, "Sent, but the page did not say it worked");
    }

    #[test]
    fn a_page_the_person_must_finish_opens_at_once() {
        let said = closing(
            "Trail Notes",
            &Outcome::OpenInBrowser("https://list.example/finish".into()),
            None,
        );
        assert_eq!(said.open.as_deref(), Some("https://list.example/finish"));
        assert!(!said.left && said.opening.is_none());
    }

    #[test]
    fn leaving_says_so_and_keeps_the_list() {
        let said = closing("Trail Notes", &Outcome::Done, None);
        assert!(said.left);
        assert_eq!(said.said, "Unsubscribed from Trail Notes");
        let said = closing("Trail Notes", &Outcome::Failed("no route".into()), None);
        assert!(!said.left);
        assert_eq!(
            said.said,
            "Could not unsubscribe from Trail Notes: no route"
        );
        assert!(said.opening.is_none());
    }

    #[test]
    fn a_refused_one_click_request_offers_the_lists_page() {
        let link = "https://list.example/one-click";
        let page = one_click_page(&Unsubscribe::OneClick(link.into()));
        assert_eq!(page.as_deref(), Some(link));
        let said = closing(
            "Trail Notes",
            &Outcome::Failed("the server said 500".into()),
            page.as_deref(),
        );
        assert!(!said.left);
        assert_eq!(said.opening.as_deref(), Some(link));
        assert!(one_click_page(&Unsubscribe::Page("https://list.example/leave".into())).is_none());
    }

    #[test]
    fn blocking_a_sender_asks_in_the_senders_name() {
        let question = block_question(&address(Some("Spam Co"), "ads@spam.example"));
        assert_eq!(question.heading, "Block Spam Co?");
        assert!(question.body.contains("ads@spam.example"));
        assert_eq!(question.verb, "Block");
        assert_eq!(blocked_line("ads@spam.example"), "Blocked ads@spam.example");
    }

    #[test]
    fn a_thread_without_a_link_offers_nothing() {
        let body = MessageBody::default();
        assert!(
            choose_with_body(
                body.list_unsubscribe.as_deref(),
                body.one_click_unsubscribe,
                body.html.as_deref()
            )
            .is_none()
        );
    }
}
