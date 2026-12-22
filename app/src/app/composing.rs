//! Starting a message: which account it comes from, the identity it
//! carries, and whether it gets a signature. The window, the assistant,
//! the tray and the command line all open composers through here, so the
//! rules live in one place.

use std::rc::Rc;

use gtk::prelude::*;

use mailrs_domain::{Account, AccountId};

use super::App;
use crate::ui::composer::{Composer, Remembered, Writing};
use mailrs_client::compose::Draft;
use mailrs_client::settings::{AccountUse, Change};

/// Whether a message gets the signature of the address it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signature {
    /// A message Penguin Mail starts: a new one, a reply, a forward.
    Add,
    /// A message a composer opened before, which added the signature
    /// then: a saved draft, an undone send, one back from the outbox. And
    /// one the person never wrote, such as an unsubscribe request.
    AsWritten,
}

/// The account a new message comes from: the one set in Preferences,
/// else `hint`, the account on screen, else the first. Only an account
/// with mail counts, so a calendar account never writes.
fn choose_account(
    accounts: &[Account],
    preferred: Option<&str>,
    hint: Option<AccountId>,
) -> Option<AccountId> {
    let writers = mailrs_domain::mail_accounts(accounts);
    preferred
        .and_then(|email| writers.iter().find(|a| a.email.eq_ignore_ascii_case(email)))
        .or_else(|| hint.and_then(|id| writers.iter().find(|a| a.id == id)))
        .or(writers.first())
        .map(|a| a.id)
}

impl App {
    /// The account a new message comes from. `hint` is the account the
    /// window shows, when it shows one.
    pub fn default_account(&self, hint: Option<AccountId>) -> Option<AccountId> {
        self.account_for(AccountUse::NewMessages, hint)
    }

    /// Applies a task default while keeping a live contextual account as fallback.
    pub fn account_for(&self, task: AccountUse, hint: Option<AccountId>) -> Option<AccountId> {
        let settings = self.settings.borrow();
        let accounts = self.accounts();
        let emails: Vec<_> = accounts
            .iter()
            .map(|account| account.email.as_str())
            .collect();
        let preferred = settings.preferred_live_account(task, &emails);
        choose_account(&accounts, preferred, hint)
    }

    /// A blank message from the account. It starts from the address the account last sent from,
    /// while it is still one of its addresses, else from its default.
    pub fn blank_draft(&self, account_id: AccountId) -> Draft {
        let last = self
            .settings
            .borrow()
            .last_sender
            .get(&self.account_email(account_id).to_lowercase())
            .cloned();
        let from = last.and_then(|email| {
            self.identities()
                .into_iter()
                .find(|i| {
                    i.account_id == account_id && i.address.email.eq_ignore_ascii_case(&email)
                })
                .map(|i| i.address)
        });
        Draft::new(
            account_id,
            from.unwrap_or_else(|| self.identity(account_id)),
        )
    }

    /// Opens a composer on a new, signed message to `to`, which may be
    /// empty, from the default account. False when there is no account.
    pub fn new_message(self: &Rc<Self>, hint: Option<AccountId>, to: &str) -> bool {
        let mailto = mailrs_client::compose::Mailto {
            to: to.to_string(),
            ..Default::default()
        };
        self.new_mailto(hint, mailto)
    }

    /// As [`App::new_message`], with what a `mailto:` link fills in.
    pub fn new_mailto(
        self: &Rc<Self>,
        hint: Option<AccountId>,
        mailto: mailrs_client::compose::Mailto,
    ) -> bool {
        let Some(account_id) = self.default_account(hint) else {
            return false;
        };
        let mut draft = self.blank_draft(account_id);
        draft.to = mailrs_client::compose::parse_recipients(&mailto.to);
        draft.cc = mailrs_client::compose::parse_recipients(&mailto.cc);
        draft.bcc = mailrs_client::compose::parse_recipients(&mailto.bcc);
        draft.subject = mailto.subject;
        draft.markdown = mailto.body;
        self.open_composer(draft, Signature::Add);
        true
    }

    /// Opens a composer on `draft`.
    pub fn open_composer(
        self: &Rc<Self>,
        draft: Draft,
        signature: Signature,
    ) -> Option<Rc<Composer>> {
        let draft = self.signed_when(draft, signature);
        crate::ensure_gtk();
        self.apply_style();
        let identities = self.identities();
        if identities.is_empty() {
            return None;
        }
        self.reload_contacts();
        let writing = {
            let settings = self.settings.borrow();
            Writing {
                ai: {
                    let app = Rc::downgrade(self);
                    Rc::new(move || {
                        app.upgrade()
                            .map(|app| app.settings.borrow().ai.clone())
                            .unwrap_or_default()
                    })
                },
                identities,
                signature: mailrs_client::compose::expand_signature(
                    settings
                        .signature_for(&self.account_email(draft.account_id), &draft.from.email),
                    &draft.from.email,
                ),
                last_used: settings
                    .last_sender
                    .iter()
                    .map(|(account, email)| (account.clone(), email.clone()))
                    .collect(),
                dictionaries: self.dictionaries(draft.account_id),
                remember: {
                    let app = Rc::downgrade(self);
                    Rc::new(move |learned| {
                        let Some(app) = app.upgrade() else { return };
                        app.change_settings(match learned {
                            Remembered::SentFrom { account, email } => {
                                Change::LastSender { account, email }
                            }
                            Remembered::Word(word) => Change::KeepWord(word),
                        });
                    })
                },
                check_attachments: settings.check_attachments,
                autosave_drafts: {
                    let app = Rc::downgrade(self);
                    Rc::new(move || {
                        app.upgrade()
                            .is_some_and(|app| app.settings.borrow().autosave_drafts)
                    })
                },
                compose_defaults: {
                    let app = Rc::downgrade(self);
                    Rc::new(move || {
                        app.upgrade()
                            .map(|app| app.settings.borrow().compose_defaults)
                            .unwrap_or_default()
                    })
                },
                sign_by_default: settings.sign_by_default,
                encrypt_when_possible: settings.encrypt_when_possible,
            }
        };
        let this = Rc::downgrade(self);
        let format = self.settings.borrow().compose_format;
        let composer = Composer::open(
            Rc::clone(&self.core),
            writing,
            Rc::clone(&self.contacts),
            draft,
            format,
            move |draft, built, when| {
                // The composer opened on a signed draft, and what the
                // person kept of that signature is theirs to keep, so the
                // bytes it built are the ones that go.
                if let Some(app) = this.upgrade() {
                    app.send_built(draft, built, when);
                }
            },
        );
        self.window_opened();
        self.composers.borrow_mut().push(Rc::clone(&composer));
        // Closing the window unrealizes it and drops GTK's own reference,
        // which leaves the composer's. A destroy handler holding the
        // composer would keep both forever, and the window's `destroy`
        // never comes while something holds it. So the composer is let go
        // once the unrealize has returned, and the window with it.
        let app = Rc::downgrade(self);
        let closed = Rc::downgrade(&composer);
        composer.window().connect_unrealize(move |_| {
            let app = app.clone();
            let closed = closed.clone();
            gtk::glib::idle_add_local_once(move || {
                let Some(app) = app.upgrade() else { return };
                let Some(closed) = closed.upgrade() else {
                    return;
                };
                app.composers
                    .borrow_mut()
                    .retain(|open| !Rc::ptr_eq(open, &closed));
                drop(closed);
                app.window_closed();
            });
        });
        Some(composer)
    }

    /// `draft`, with the signature when `signature` asks for it.
    pub(super) fn signed_when(&self, draft: Draft, signature: Signature) -> Draft {
        match signature {
            Signature::Add => self.signed(draft),
            Signature::AsWritten => draft,
        }
    }

    /// `draft` with the signature of the address it comes from. Gmail keeps
    /// one per send-as address, so a reply from an alias is signed as that
    /// alias.
    fn signed(&self, mut draft: Draft) -> Draft {
        let account = self.account_email(draft.account_id);
        let settings = self.settings.borrow();
        let template = settings.signature_for(&account, &draft.from.email);
        draft.signature_separator = settings.signature_separator;
        draft.markdown = mailrs_client::compose::with_signature(
            &draft.markdown,
            &mailrs_client::compose::expand_signature(template, &draft.from.email),
            draft.signature_separator,
        );
        draft.html_signature =
            mailrs_client::compose::expand_html_signature(template, &draft.from.email);
        draft
    }

    /// Opens a composer on the new message that `rest`, what follows
    /// `mailto:`, describes, or the window when there is no account to
    /// write from yet.
    pub(super) fn compose_to(self: &Rc<Self>, rest: &str) {
        if !self.new_mailto(None, mailrs_client::compose::parse_mailto(rest)) {
            self.show_window();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::AccountState;

    fn accounts() -> Vec<Account> {
        ["ana@example.com", "rui@example.com"]
            .iter()
            .zip(1..)
            .map(|(email, id)| Account {
                mail_off: false,
                id,
                email: email.to_string(),
                state: AccountState::Ok,
                provider: mailrs_domain::Provider::Gmail,
                provider_name: None,
            })
            .collect()
    }

    #[test]
    fn the_preferred_account_wins_over_the_one_on_screen() {
        assert_eq!(
            choose_account(&accounts(), Some("RUI@example.com"), Some(1)),
            Some(2)
        );
    }

    #[test]
    fn with_no_preference_the_account_on_screen_writes() {
        assert_eq!(choose_account(&accounts(), None, Some(2)), Some(2));
    }

    #[test]
    fn a_preference_for_a_removed_account_falls_back_to_the_hint_then_the_first() {
        let gone = Some("old@example.com");
        assert_eq!(choose_account(&accounts(), gone, Some(2)), Some(2));
        assert_eq!(choose_account(&accounts(), gone, None), Some(1));
    }

    #[test]
    fn a_calendar_account_never_writes() {
        let mut all = accounts();
        all.insert(
            0,
            Account {
                mail_off: false,
                id: 9,
                email: "robin@cloud.example.org".into(),
                state: AccountState::Ok,
                provider: mailrs_domain::Provider::CalDav,
                provider_name: None,
            },
        );
        assert_eq!(
            choose_account(&all, None, None),
            Some(1),
            "the first account with mail"
        );
        assert_eq!(
            choose_account(&all, Some("robin@cloud.example.org"), None),
            Some(1)
        );
        assert_eq!(
            choose_account(&all, None, Some(9)),
            Some(1),
            "nor as the account on screen"
        );
        assert_eq!(
            choose_account(&all[..1], None, None),
            None,
            "alone, it leaves nobody to write"
        );
    }

    #[test]
    fn no_account_writes_nothing() {
        assert_eq!(choose_account(&[], None, None), None);
    }
}
