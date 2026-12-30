//! The window behind the assistant's tools. `mailrs_client::assistant::run` decides
//! what each tool does; this file is the adapter that gives it the window's
//! state and carries out the effects it asks for, on the GTK thread.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use mailrs_ai::ToolOutcome;
use mailrs_domain::translate::gettext;
use mailrs_domain::{Account, AccountId, EpochMillis, Label, ThreadSummary};
use mailrs_sync::{MailAction, Outcome, SavedDraft, View};
use serde_json::Value;

use super::MainWindow;
use crate::app::Signature;
use crate::ui::unsubscribe;
use mailrs_client::assistant::run::{
    Answer, Background, Desk, Effects, OnScreen, OpenConversation, Permission, Tools,
};
use mailrs_client::compose::{Draft, SendWhen};
use mailrs_client::core::RunningEngine;
use mailrs_client::permission::Occasion;
use mailrs_client::press::aftermath::Cause;
use mailrs_client::protection::{Held, Standard};
use mailrs_client::settings::{Change, Settings};
use mailrs_client::unsubscribe::{ListLine, RequestSent, Way};
use mailrs_client::unsubscribe_page::{Adviser, Browser, model_adviser};

impl MainWindow {
    /// Runs one tool call from the assistant.
    pub(crate) async fn run_tool(
        self: &Rc<Self>,
        name: &str,
        input: Value,
        picked_files: std::sync::Arc<[PathBuf]>,
        external: bool,
        reply: Option<&async_channel::Sender<ToolOutcome>>,
    ) -> ToolOutcome {
        let mut tools = self.tools().with_picked_files(picked_files);
        if let Some(reply) = reply {
            tools = tools.with_caller(reply.clone());
        }
        match external {
            true => tools.external().run(name, input).await,
            false => tools.run(name, input).await,
        }
    }

    /// The tools, with this window behind both ports.
    fn tools(self: &Rc<Self>) -> Tools<RunningEngine> {
        let ports = Rc::new(Ports(Rc::clone(self)));
        Tools::new(
            self.core.modules(),
            Rc::clone(&self.core) as Rc<dyn Background>,
            Rc::clone(&ports) as Rc<dyn Desk>,
            ports as Rc<dyn Effects>,
        )
    }
}

/// The window as the tools see it.
struct Ports(Rc<MainWindow>);

impl Desk for Ports {
    fn settings(&self) -> Settings {
        self.0.settings()
    }

    fn accounts(&self) -> Vec<Account> {
        mailrs_domain::signed_in_accounts(&self.0.accounts())
    }

    fn labels(&self) -> HashMap<AccountId, Vec<Label>> {
        self.0.labels()
    }

    fn view(&self) -> View {
        self.0.view()
    }

    fn on_screen(&self) -> OnScreen {
        OnScreen {
            mailbox: self.0.shown().title(),
            open: self.0.conversation.read(|o| OpenConversation {
                account_id: o.account_id,
                thread_id: o.thread_id.clone(),
                message_id: o.only_message.clone(),
                subject: o.subject.clone(),
            }),
            selected: self
                .0
                .list
                .selected_rows()
                .iter()
                .map(|row| ThreadSummary::clone(row))
                .collect(),
        }
    }

    fn default_account(&self) -> Option<AccountId> {
        let app = self.0.app.upgrade()?;
        app.account_for(
            mailrs_client::settings::AccountUse::Assistant,
            self.0.account_in_view(),
        )
    }

    fn downloads(&self) -> PathBuf {
        gtk::glib::user_special_dir(gtk::glib::UserDirectory::Downloads)
            .unwrap_or_else(gtk::glib::home_dir)
    }

    fn file_type(&self, filename: &str, data: &[u8]) -> String {
        let (guess, _) = gtk::gio::content_type_guess(Some(filename), data);
        gtk::gio::content_type_get_mime_type(&guess)
            .map(|m| m.to_string())
            .unwrap_or_else(|| "application/octet-stream".into())
    }
}

/// What a tool call says when the window has already gone.
fn closing() -> String {
    gettext("The app is closing.")
}

impl Effects for Ports {
    fn confirm(&self, question: String) -> Answer<'_, bool> {
        Box::pin(async move { self.0.assistant.confirm(&question).await })
    }

    fn ask_permission(&self, account_id: AccountId, permission: Permission) {
        self.0
            .ask_permission(account_id, permission, Occasion::Needed);
    }

    fn explain_api_off(&self, service: &str, enable_url: &str) {
        self.0.explain_api_off(service, enable_url);
    }

    fn send_later(&self, draft: Draft, at: EpochMillis) -> Result<(), String> {
        let app = self.0.app.upgrade().ok_or_else(closing)?;
        let signature = match draft.draft_id {
            Some(_) => Signature::AsWritten,
            None => Signature::Add,
        };
        app.send(draft, SendWhen::At(at), signature);
        Ok(())
    }

    fn send_request(
        &self,
        account_id: AccountId,
        from: String,
        to: String,
        subject: String,
        body: String,
    ) -> Answer<'_, Result<RequestSent, String>> {
        Box::pin(async move {
            let app = self.0.app.upgrade().ok_or_else(closing)?;
            app.send_request(account_id, &from, &to, subject, body)
                .await
        })
    }

    fn open_page(&self, url: &str) {
        self.0.open_page(url);
    }

    fn left_list(&self, account_id: AccountId, thread_id: &str) {
        self.0.left_list(account_id, thread_id);
    }

    fn page_browser(&self) -> Rc<dyn Browser> {
        Rc::new(crate::unsubscribe_page::page_browser())
    }

    fn page_adviser(&self) -> Option<Box<dyn Adviser>> {
        let ai = self.0.settings_with(|s| s.ai.clone());
        model_adviser(&ai, self.0.core.runtime()).map(|a| Box::new(a) as Box<dyn Adviser>)
    }

    fn confirm_unsubscribe_pages(&self, urls: Vec<String>) -> Answer<'_, bool> {
        Box::pin(unsubscribe::confirm_pages(&self.0.window, urls))
    }

    fn confirm_unsubscribe(
        &self,
        lines: Vec<ListLine>,
        updates: async_channel::Receiver<(usize, Way)>,
    ) -> Answer<'_, Option<Vec<(usize, Way)>>> {
        Box::pin(unsubscribe::confirm(&self.0.window, lines, updates))
    }

    fn change_settings(&self, change: Change) -> Result<(), String> {
        let app = self.0.app.upgrade().ok_or_else(closing)?;
        app.change_settings(change);
        Ok(())
    }

    fn new_draft(&self, account_id: AccountId) -> Result<Draft, String> {
        let app = self.0.app.upgrade().ok_or_else(closing)?;
        Ok(app.blank_draft(account_id))
    }

    fn compose(&self, draft: Draft) -> Result<(), String> {
        let app = self.0.app.upgrade().ok_or_else(closing)?;
        app.open_composer(draft, Signature::Add);
        Ok(())
    }

    fn send(&self, draft: Draft) -> Result<(), String> {
        let app = self.0.app.upgrade().ok_or_else(closing)?;
        app.send(draft, SendWhen::Now, Signature::Add);
        Ok(())
    }

    fn show_thread(&self, summary: ThreadSummary) {
        self.0.show_mail();
        self.0.open_thread(summary);
    }

    fn copy(&self, text: &str) {
        gtk::prelude::WidgetExt::clipboard(&self.0.window).set_text(text);
    }

    fn mail_changed(&self, action: &MailAction, outcome: &Outcome) {
        self.0.mail_changed(action, outcome);
    }

    fn relist(&self) {
        self.0.refresh_counts();
        self.0.listing.reload();
    }

    fn categories_moved(&self) {
        self.0.core.forget_remote();
        self.0.listing.reload_remote();
        self.0.refresh_counts();
    }

    fn reopen_unsent(&self, draft: Draft) -> Result<(), String> {
        match self.0.open_unsent(draft) {
            true => Ok(()),
            false => Err(closing()),
        }
    }

    fn queue_changed(&self) {
        self.0.scheduled_changed();
    }

    fn stopped(&self) -> bool {
        self.0.assistant.stopped()
    }

    fn undone(&self, outcome: &Outcome) {
        self.0.in_flight.forget_newest();
        self.0.after_mail(Cause::Undid, outcome, None);
    }

    fn tasks_changed(&self, words: String, undo: Vec<mailrs_client::tasks::Undo>) {
        self.0.offer_task_undo(&words, undo);
    }

    fn image_senders_changed(&self) {
        self.0.reload_image_senders();
    }

    fn keys(&self, addresses: Vec<String>) -> Answer<'_, Held> {
        Box::pin(async move { mailrs_client::protection::held(&self.0.core, &addresses).await })
    }

    fn signing_standard(&self, from: String) -> Answer<'_, Standard> {
        Box::pin(async move { mailrs_client::protection::signing_for(&self.0.core, &from).await })
    }

    fn reopen_draft(&self, raw: Vec<u8>, draft: Draft) -> Answer<'_, Result<Draft, String>> {
        Box::pin(async move {
            let mut draft = draft;
            mailrs_client::protection::saving::reopened(&self.0.core, raw, &mut draft).await?;
            Ok(draft)
        })
    }

    fn save_draft(&self, draft: Draft, apart: bool) -> Answer<'_, Result<SavedDraft, String>> {
        Box::pin(async move {
            let draft = match draft.draft_id {
                Some(_) => draft,
                None => {
                    let app = self.0.app.upgrade().ok_or_else(closing)?;
                    app.signed_when(draft, Signature::Add)
                }
            };
            use mailrs_client::protection::saving;
            let (core, secret, standard) = (&self.0.core, draft.encrypt, draft.standard);
            match apart {
                true => saving::save_apart(core, &draft, secret, standard).await,
                false => saving::save(core, &draft, secret, standard)
                    .await
                    .map(|saved| saved.draft),
            }
        })
    }
}
