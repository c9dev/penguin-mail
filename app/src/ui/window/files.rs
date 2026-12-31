//! The All Attachments page in the window: showing and leaving it, what
//! may run while it is up, and what its dialog does.

use std::rc::Rc;

use adw::prelude::*;
use mailrs_client::files::{File, runs_on_page};
use mailrs_client::settings::{Change, Space};
use mailrs_domain::{Attachment, Provider};

use super::MainWindow;
use super::shortcuts::{Route, route};
use crate::ui::files::dialog::{self, Act};

impl MainWindow {
    pub(super) fn files_up(&self) -> bool {
        self.spaces.visible_child_name().as_deref() == Some("files")
    }

    /// [`route`] for this window. The page hides the list and the
    /// conversation, so no action on mail runs while it is up.
    pub(super) fn route(&self, name: &str) -> Route {
        match self.files_up() && !runs_on_page(name) {
            true => Route::Skip,
            false => route(self.space(), name),
        }
    }

    pub(super) fn show_files(self: &Rc<Self>) {
        self.space_restored.set(true);
        self.show_space(Space::Mail);
        self.spaces.set_visible_child_name("files");
        self.sidebar.set_files_up(true);
        self.gate(&self.scene());
        if self.split.is_collapsed() {
            self.split.set_show_sidebar(false);
        }
        self.rearrange();
        // Older mail is looked through only once someone has asked for
        // this page.
        if let Some(app) = self.app.upgrade()
            && !app.settings_with(|s| s.files_opened)
        {
            app.change_settings(Change::FilesOpened);
            mailrs_sync::set_looking(true);
            self.core.poke_all();
        }
        let here = self
            .accounts()
            .iter()
            .filter(|a| matches!(a.provider, Provider::Pop3 | Provider::Local))
            .map(|a| a.id)
            .collect();
        self.files.show(here);
    }

    /// Puts the mail back, for anything that opens some.
    pub(super) fn leave_files(&self) {
        if self.files_up() {
            self.files.forget();
            self.put_mail_back();
        }
    }

    /// The same for Show Message: the page keeps its place, to come back to.
    fn step_out_of_files(&self) {
        if self.files_up() {
            self.put_mail_back();
        }
    }

    fn put_mail_back(&self) {
        self.spaces.set_visible_child_name("mail");
        self.sidebar.set_files_up(false);
        self.sidebar.select(&self.shown());
        self.gate(&self.scene());
        self.rearrange();
    }

    fn rearrange(&self) {
        if let Some(room) = self.split.parent().and_downcast::<super::room::Room>() {
            room.rearrange();
        }
    }

    pub(super) fn open_file_dialog(self: &Rc<Self>, file: File) {
        let weak = Rc::downgrade(self);
        dialog::present(&self.files, &self.window, file, move |act, file| {
            let Some(win) = weak.upgrade() else { return };
            let attachment = Attachment {
                part_id: file.part_id,
                filename: file.filename,
                mime_type: file.mime_type,
                size: file.size,
                attachment_id: Some(file.attachment_id),
                content_id: None,
            };
            match act {
                Act::ShowMessage => {
                    win.step_out_of_files();
                    let thread = file.thread_id.clone();
                    win.conversation
                        .reveal(file.account_id, thread, file.message_id);
                    win.open_invitation_mail(file.account_id, file.thread_id);
                }
                Act::OpenWith => {
                    win.open_fetched_with(file.account_id, file.message_id, attachment)
                }
                Act::Save => win.save_fetched(
                    file.account_id,
                    file.message_id,
                    attachment,
                    win.window.clone().upcast(),
                ),
            }
        });
    }
}
