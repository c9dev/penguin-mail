//! What an action taken from one conversation view reaches, read off the
//! window. The rule itself is `mailrs_client::press::reach`.

use mailrs_domain::AccountId;

use super::MainWindow;
use super::gates::{self, Scene};
use crate::ui::conversation::ConversationView;
use mailrs_client::offered::Filing;
use mailrs_client::press::reach::{Open, Reach};

impl MainWindow {
    /// What an action on `view` reaches. A conversation in a window of its
    /// own ignores the main window's selection.
    pub(super) fn reach(&self, view: &ConversationView) -> Reach {
        let selected = match view.detached() {
            true => Vec::new(),
            false => self.list.selected_rows(),
        };
        Reach::new(
            &selected,
            view.read(Open::of),
            view.loading_target(),
            self.mailbox_of(view),
        )
    }

    /// Words the Labels button of `view` the way the picker it opens words
    /// itself: for `accounts`, the ones an action on it reaches, or with
    /// none, for the accounts of the mailbox `view` was opened from.
    pub(super) fn word_filing(
        &self,
        view: &ConversationView,
        accounts: impl IntoIterator<Item = AccountId>,
    ) {
        let reached: Vec<AccountId> = accounts.into_iter().collect();
        let shown = self.accounts_of(&self.mailbox_of(view));
        view.set_filing(Filing::picker(&reached, &shown, |id| self.offers(id)));
        let tags = mailrs_client::offered::tags_on(
            if reached.is_empty() { &shown } else { &reached },
            |id| self.offers(id),
        );
        view.set_tags_on(tags);
    }

    /// What the gate table reads for the main window now: the accounts
    /// the selection reaches, or with none the accounts of the mailbox.
    pub(super) fn scene(&self) -> Scene {
        let mailbox = self.shown();
        let mut ids: Vec<AccountId> = self
            .reach(&self.conversation)
            .targets
            .iter()
            .map(|t| t.account_id)
            .collect();
        if ids.is_empty() {
            ids = self.accounts_of(&mailbox);
        }
        Scene {
            space: self.space(),
            tasks_enabled: self.settings_with(|s| s.tasks_enabled),
            mailbox,
            detached: false,
            open: self
                .conversation
                .read(|o| o.account_id)
                .map(|id| self.offers(id)),
            reached: ids.into_iter().map(|id| (id, self.offers(id))).collect(),
            all: self
                .mail_accounts()
                .iter()
                .map(|a| self.offers(a.id))
                .collect(),
        }
    }

    /// Sets the main window's gated actions from `scene`, and tells the
    /// conversation whether Categorize Sender shows.
    pub(super) fn gate(&self, scene: &Scene) {
        let mut table = gates::table(scene);
        // Menus and buttons too: the mail they would act on is hidden.
        if self.files_up() {
            for (name, on) in &mut table {
                *on = *on && mailrs_client::files::runs_on_page(name);
            }
        }
        gates::apply(&self.actions, &table);
        if scene.open.is_some() {
            self.conversation
                .offer_categorize_sender(gates::allows(&table, "categorize-sender"));
        }
    }

    /// Sets again what each conversation on screen offers, from what its
    /// accounts offer now. An account offers everything until it starts,
    /// so a gate set while it was starting may be out of date once it
    /// runs.
    pub(super) fn follow_gates(&self) {
        if let Some(account_id) = self.conversation.read(|o| o.account_id) {
            self.conversation
                .set_categorize_choices(&mailrs_client::offered::categorize_choices(
                    self.offers(account_id),
                ));
        }
        let shown = self.shown();
        let accounts: Vec<AccountId> = self
            .reach(&self.conversation)
            .targets
            .iter()
            .map(|t| t.account_id)
            .collect();
        let reached = match accounts.is_empty() {
            true => self.accounts_of(&shown),
            false => accounts.clone(),
        };
        self.word_buttons(&self.conversation, &shown, reached);
        self.word_filing(&self.conversation, accounts);
        self.gate(&self.scene());
        // Collected first, so word_filing (which borrows `detached`
        // through mailbox_of) does not run while this loop holds it. A
        // window that closed between gates drops out of `detached` here,
        // the same way `views` prunes it, so the list holds one entry per
        // window opened rather than growing with every one closed.
        let mut windows = Vec::new();
        self.detached
            .borrow_mut()
            .retain(|held| match held.view.upgrade() {
                Some(view) => {
                    windows.push((
                        view,
                        held.mailbox.clone(),
                        held.account_id,
                        held.actions.clone(),
                    ));
                    true
                }
                None => false,
            });
        for (view, mailbox, account_id, actions) in windows {
            self.word_buttons(&view, &mailbox, [account_id]);
            self.word_filing(&view, [account_id]);
            self.gate_window(&actions, &view, &mailbox, account_id);
        }
    }
}
