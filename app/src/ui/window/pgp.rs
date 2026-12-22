//! The window behind the engine run. `mailrs_client::protection::run` decides what
//! happens to a protected message; this file is the adapter that gives it
//! the thread on screen and makes the calls it asks for, on the GTK thread.
//! The [`Ports`] are the thread run's, from `thread.rs`.

use std::rc::Rc;
use std::sync::Arc;

use gtk::glib;
use mailrs_domain::{AccountId, MessageBody, Target};

use super::MainWindow;
use super::thread::Ports;
use crate::ui::conversation::ConversationView;
use mailrs_client::protection::run::{Answer, Claimed, Desk, Effects, Engines, Installed};
use mailrs_client::protection::{Engine, Read};
use mailrs_client::{pgp, smime};

impl MainWindow {
    /// Starts the engine on the message `view` shows, without holding up
    /// whatever the caller does next. gpg can sit on a pinentry for as long
    /// as the person takes to type, and the rest of opening a thread has no
    /// reason to wait for that.
    pub(super) fn start_pgp(self: &Rc<Self>, view: &Rc<ConversationView>) {
        let engines = self.engines(view);
        glib::spawn_future_local(async move { engines.run().await });
    }

    /// The engines, with this window behind both ports.
    fn engines(self: &Rc<Self>, view: &Rc<ConversationView>) -> Engines {
        let ports = self.ports(view);
        Engines::new(Rc::clone(&ports) as Rc<dyn Desk>, ports as Rc<dyn Effects>)
    }
}

impl Desk for Ports {
    fn installed(&self) -> Installed {
        Installed {
            pgp: self.core.has_gpg(),
            smime: self.core.has_gpgsm(),
        }
    }

    fn claim(&self, installed: Installed) -> Vec<Claimed> {
        self.view.take_protected(installed)
    }
}

impl Effects for Ports {
    fn raw_message(
        &self,
        account_id: AccountId,
        message_id: String,
    ) -> Answer<'_, Result<Arc<Vec<u8>>, String>> {
        // A loose message is its own bytes; nothing else holds them.
        if let Some(raw) = self.view.find(|open| open.raw_of(&message_id)) {
            return Box::pin(async move { Ok(raw) });
        }
        Box::pin(async move {
            let sync = self
                .core
                .account(account_id)
                .ok_or_else(|| "the account has stopped syncing".to_string())?;
            self.core
                .call_for(
                    account_id,
                    async move { sync.raw_message(&message_id).await },
                )
                .await
                .map_err(|err| err.to_string())
        })
    }

    fn ask(
        &self,
        opening: Engine,
        raw: Arc<Vec<u8>>,
        body: MessageBody,
    ) -> Answer<'_, Result<Read, String>> {
        Box::pin(async move {
            match opening {
                Engine::Pgp(opening) => {
                    self.core
                        .gpg(move |pgp| Ok(pgp::read(pgp, opening, &raw, &body)))
                        .await
                }
                Engine::Smime(opening) => {
                    self.core
                        .gpgsm(move |smime| Ok(smime::read(smime, opening, &raw, &body)))
                        .await
                }
            }
            .map_err(|err| err.to_string())
        })
    }

    fn remembered(&self, opening: Engine, account_id: AccountId, message_id: &str) -> Option<Read> {
        let keyring = self.core.keyring_stamp(opening);
        self.core
            .verdicts
            .borrow()
            .get(account_id, message_id, keyring)
    }

    fn remember(&self, opening: Engine, account_id: AccountId, message_id: String, read: &Read) {
        // A loose message goes when its window does, and what was inside
        // its encryption goes with it rather than staying in the cache.
        if self.view.find(|open| open.raw_of(&message_id)).is_some() {
            return;
        }
        let keyring = self.core.keyring_stamp(opening);
        self.core
            .verdicts
            .borrow_mut()
            .keep(account_id, message_id, keyring, read);
    }

    /// Hands what the engine said to the thread run, which decides what
    /// else an opened body leaves stale.
    fn answered(&self, target: Target, message_id: String, read: Read) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let run = window.thread_run(&self.view);
        glib::spawn_future_local(
            async move { run.engine_answered(target, message_id, read).await },
        );
    }
}
