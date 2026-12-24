//! Opening composers. The window, the assistant, the tray and the command
//! line all open them through here; which account a message comes from,
//! the identity it carries and its signature are
//! `mailrs_client::compose::outgoing`'s.

use std::rc::Rc;

use gtk::prelude::*;

use mailrs_domain::AccountId;

use super::App;
use crate::ui::composer::{Composer, Remembered, Writing};
use mailrs_client::compose::Draft;
use mailrs_client::drafts::editing;
use mailrs_client::settings::{AccountUse, Change};

pub use mailrs_client::sending::Signature;

impl App {
    /// The account a new message comes from. `hint` is the account the
    /// window shows, when it shows one.
    pub fn default_account(&self, hint: Option<AccountId>) -> Option<AccountId> {
        self.account_for(AccountUse::NewMessages, hint)
    }

    /// Applies a task default while keeping a live contextual account as fallback.
    pub fn account_for(&self, task: AccountUse, hint: Option<AccountId>) -> Option<AccountId> {
        self.outgoing(|outgoing| outgoing.account_for(task, hint))
    }

    /// A blank message from the account. It starts from the address the account last sent from,
    /// while it is still one of its addresses, else from its default.
    pub fn blank_draft(&self, account_id: AccountId) -> Draft {
        self.outgoing(|outgoing| outgoing.blank(account_id))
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
        let (app, saver) = (Rc::downgrade(self), Rc::downgrade(&composer));
        composer.on_saved(Box::new(move |account, message| {
            if let (Some(app), Some(composer)) = (app.upgrade(), saver.upgrade()) {
                app.editing.follow(&composer, editing::key(account, message));
            }
        }));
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
                app.editing.let_go(&closed);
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

    /// `draft` with the signature of the address it comes from.
    fn signed(&self, draft: Draft) -> Draft {
        self.outgoing(|outgoing| outgoing.signed(draft))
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
