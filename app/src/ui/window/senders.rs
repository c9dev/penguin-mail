//! Leaving mailing lists and blocking senders.

use std::rc::Rc;

use gtk::{gio, glib};
use mailrs_sync::{History, MailAction, TriageAction};

use super::MainWindow;
use crate::ui::confirm::{Tone, confirm};
use crate::ui::conversation::ConversationView;
use crate::ui::unsubscribe;
use mailrs_client::permission::{Occasion, Permission};
use mailrs_client::unsubscribe::run::{self, Blocked, Left, Mailer};
use mailrs_client::unsubscribe::{RequestSent, Way};
use mailrs_client::unsubscribe_page::{Adviser, finish, model_adviser, prepare};
use mailrs_domain::translate::gettext;
use mailrs_sync::unsubscribe::Unsubscribe;

/// Sends the request mail through the app's sending.
struct AppMailer {
    window: Rc<MainWindow>,
    account_id: mailrs_domain::AccountId,
}

impl Mailer for AppMailer {
    async fn send(
        &self,
        from: &str,
        to: &str,
        subject: String,
        body: String,
    ) -> Result<RequestSent, String> {
        let Some(app) = self.window.app.upgrade() else {
            return Err(gettext("The app is closing."));
        };
        app.send_request(self.account_id, from, to, subject, body)
            .await
    }
}

impl MainWindow {
    /// Unsubscribes from the mailing list of the thread `view` shows,
    /// after asking.
    ///
    /// After permission to load it, a page is read out of sight while
    /// the final dialog is on screen, so the question names the
    /// button and the address rather than sending the reader off to do
    /// it themselves. A page nobody could read still opens in their
    /// browser, as it always did.
    pub(super) fn unsubscribe(self: &Rc<Self>, view: Rc<ConversationView>) {
        let Some(offer) = view.find(run::offer) else {
            return self.toast(&run::no_link_line());
        };
        let asked_on = offer.target.clone();
        let account = self
            .account(asked_on.account_id)
            .map(|account| account.email)
            .unwrap_or_default();
        // The address the newsletter came to, which a page is typed and a
        // request mail goes from.
        let senders = self.settings_with(|s| s.senders(&account));
        let mine: Vec<String> = senders.into_iter().map(|a| a.email).collect();
        let route = run::route(&offer, &mine, &account);
        let (sender, email, method) = (offer.sender, offer.email, offer.method);
        let (page, how, address) = (route.page, route.how, route.address);
        let lines = vec![run::line(&sender, route.way)];
        let one_click_page = run::one_click_page(&method);

        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            if let Some(url) = &page {
                if !unsubscribe::confirm_pages(&this.parent_of(&view), vec![url.clone()]).await {
                    return;
                }
                if !view.is_showing(&asked_on) {
                    return;
                }
            }
            // One hidden view for the run, held by both halves: the read that
            // fills the dialog in, and the submission after the yes.
            let browser = page.as_ref().map(|_| Rc::new(crate::unsubscribe_page::page_browser()));
            let (tell, hear) = async_channel::bounded(1);
            match (page, browser.clone()) {
                (Some(url), Some(browser)) => {
                    let ai = this.settings_with(|s| s.ai.clone());
                    let adviser = model_adviser(&ai, this.core.runtime());
                    let address = address.clone();
                    glib::spawn_future_local(async move {
                        let adviser = adviser.as_ref().map(|a| a as &dyn Adviser);
                        let prepared = prepare(&*browser, adviser, &url, &address).await;
                        let _ = tell.send((0, Way::Page(prepared))).await;
                    });
                }
                // Nothing will arrive, and the dialog waits for a line to
                // settle until the last sender is gone.
                _ => drop(tell),
            }

            let Some(ticked) = unsubscribe::confirm(&this.parent_of(&view), lines, hear).await
            else {
                return;
            };
            let Some((_, way)) = ticked.into_iter().next() else {
                return;
            };
            let outcome = match way {
                Way::Page(prepared) => match &browser {
                    Some(browser) => finish(&**browser, &prepared).await,
                    None => return,
                },
                // Unsubscribe is insensitive while a line still reads, so
                // nothing unread reaches here.
                Way::Reading => return,
                Way::OneClick | Way::Mail { .. } => {
                    match this.leave_list(asked_on.account_id, method, &address).await {
                        Left::Ended(outcome) => outcome,
                        // The list hears nothing until the mail leaves,
                        // so this is not "Unsubscribed" yet.
                        Left::Waiting => return this.toast(&run::waiting_line(&sender)),
                    }
                }
            };
            let closing = run::closing(&sender, &outcome, one_click_page.as_deref());
            // The person said yes to this page, so opening it is the rest
            // of what they asked for, not something to offer in a toast.
            if let Some(url) = &closing.open {
                return this.open_page(url);
            }
            if closing.left {
                this.left_list(asked_on.account_id, &asked_on.thread_id);
                run::keep_left(&this.core, asked_on.account_id, email, how).await;
            }
            match &closing.opening {
                // The form went in and the page said nothing either way.
                // Whoever wants to know can look at what it did say,
                // which is the page the press left, not the form.
                Some(url) => this.toast_opening(&closing.said, url),
                None => this.toast(&closing.said),
            }
        });
    }

    /// Takes the Unsubscribe banner off every view still showing the
    /// thread whose list let go. The request can take a while, and the
    /// reader may have moved on or opened the thread in a window of its
    /// own, so each view is checked now rather than when it was asked.
    /// The Unsubscribe button and the assistant both end here.
    pub(super) fn left_list(&self, account_id: mailrs_domain::AccountId, thread_id: &str) {
        for view in self.views() {
            let showing = view
                .read(|open| open.account_id == account_id && open.thread_id == thread_id)
                .unwrap_or(false);
            if showing {
                view.mark_unsubscribed();
            }
        }
    }

    /// Toasts `said` with a button that opens `url` in the person's own
    /// browser.
    fn toast_opening(self: &Rc<Self>, said: &str, url: &str) {
        let toast = adw::Toast::builder()
            .title(glib::markup_escape_text(said))
            .button_label(gettext("Open Page"))
            .timeout(8)
            .build();
        let this = Rc::downgrade(self);
        let url = url.to_string();
        toast.connect_button_clicked(move |_| {
            if let Some(window) = this.upgrade() {
                window.open_page(&url);
            }
        });
        self.toasts.add_toast(toast);
    }

    /// Opens `url` in the person's own browser.
    pub(super) fn open_page(&self, url: &str) {
        gtk::UriLauncher::new(url).launch(Some(&self.window), gio::Cancellable::NONE, |_| {});
    }

    /// Leaves a mailing list the way `how` says, sending a request mail
    /// through the app's sending.
    async fn leave_list(
        self: &Rc<Self>,
        account_id: mailrs_domain::AccountId,
        how: Unsubscribe,
        from: &str,
    ) -> Left {
        let mailer = AppMailer {
            window: Rc::clone(self),
            account_id,
        };
        run::leave_list(&self.core, account_id, how, from, &mailer).await
    }

    /// Sends future mail from the sender of the thread `view` shows to the
    /// Trash with a Gmail filter, and moves this thread there too.
    pub(super) fn block_sender(self: &Rc<Self>, view: Rc<ConversationView>) {
        let Some((sender, target)) = view.find(run::block_offer) else {
            return self.toast(&run::no_one_to_block_line());
        };
        let (account_id, email) = (target.account_id, sender.email.clone());
        // Read now: the list on screen may change while the question is up.
        let from = self.mailbox_of(&view).moved_from();
        let words = run::block_question(&sender);
        let question = confirm(&words.heading, &words.body, &words.verb, Tone::Destructive);
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            if !question.ask(&this.parent_of(&view)).await {
                return;
            }
            match run::block(&this.core, account_id, &email).await {
                Blocked::Done => {
                    if view.is_showing(&target) {
                        view.clear();
                    }
                    this.perform_from(
                        vec![target],
                        MailAction::Triage(TriageAction::Trash),
                        History::Record,
                        Some(run::blocked_line(&email)),
                        from,
                    );
                }
                Blocked::NeedsPermission => {
                    this.ask_permission(account_id, Permission::Settings, Occasion::Needed)
                }
                Blocked::Offline => this.toast(&run::offline_line()),
                Blocked::Failed(line) => this.toast(&line),
            }
        });
    }
}
