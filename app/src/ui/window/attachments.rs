//! What an attachment row does: show the file, save it, or save every file
//! on a message at once.
//!
//! Quick Look opens a window on the bytes themselves, so reading a photo
//! someone sent costs no trip through the Downloads folder. Anything the
//! window cannot draw goes to a scratch file and opens in whatever program
//! the desktop keeps for it. Either way the file exists on disk by then,
//! which is what lets it be dragged out into a folder.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use mailrs_domain::files::Kind;
use mailrs_domain::{AccountId, Attachment};

use super::MainWindow;
use crate::ui::conversation::ConversationView;
use mailrs_client::attachments::{
    all_held, attachment_name, is_message, save_all_of, save_under_free_name, saved_line,
    saving_line, unique_path,
};
use mailrs_domain::translate::{fill, gettext, with_reason};

impl MainWindow {
    /// Opens one attachment. A picture appears in a window; everything
    /// else opens in the program the desktop keeps for its type.
    pub(super) fn preview_attachment_from(
        self: &Rc<Self>,
        view: &ConversationView,
        message_id: String,
        index: usize,
    ) {
        let Some((account_id, attachment)) = self.attachment_at(view, &message_id, index) else {
            return;
        };
        // A file out of an encrypted message is already here. Gmail holds
        // the ciphertext, so there is nothing to fetch and nothing to wait
        // for.
        let subject = view.read(|open| open.subject.clone()).unwrap_or_default();
        // A message nested in a loose one acts as the account the loose one
        // was opened with, which a file opened with no account lacks.
        let has_account = view
            .read(mailrs_client::open_thread::loose::account_of)
            .is_none_or(|(_, has)| has);
        if let Some(data) = opened_file(view, &message_id, index) {
            match is_message(&attachment) {
                true => self.open_loose(mailrs_client::open_thread::loose::attached(
                    data,
                    account_id,
                    has_account,
                    subject,
                )),
                false => self.show_attachment(attachment, data, true),
            }
            return;
        }
        let (Some(sync), Some(attachment_id)) = (
            self.core.account(account_id),
            attachment.attachment_id.clone(),
        ) else {
            return;
        };
        // A picture opened here is one the Attachments page need not fetch.
        // A loose message's files are in no account's store.
        let keeps = view
            .read(mailrs_client::open_thread::loose::account_of)
            .is_none()
            && Kind::of(&attachment.mime_type, &attachment.filename) == Kind::Pictures;
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let name = attachment.filename.clone();
            let kept = keeps.then(|| (message_id.clone(), attachment_id.clone()));
            let fetched = this
                .core
                .call_for(account_id, async move {
                    sync.attachment(&message_id, &attachment_id).await
                })
                .await;
            match fetched {
                Ok(data) if is_message(&attachment) => this.open_loose(mailrs_client::open_thread::loose::attached(
                    data,
                    account_id,
                    has_account,
                    subject,
                )),
                Ok(data) => {
                    if let Some((message_id, attachment_id)) = kept {
                        let (this, data) = (Rc::clone(&this), data.clone());
                        glib::spawn_future_local(async move {
                            crate::ui::files::thumbs::keep(
                                &this.core,
                                account_id,
                                message_id,
                                attachment_id,
                                data,
                            )
                            .await;
                        });
                    }
                    this.show_attachment(attachment, data, false)
                }
                Err(err) => this.toast(&with_reason(
                    &gettext("Could not open {file}: {reason}"),
                    &err,
                    &[("file", &name)],
                )),
            }
        });
    }

    /// Writes every attachment on one message into a folder the user
    /// picks. Inline pictures stay out of it, the way the rows do.
    pub(super) fn save_all_attachments_from(
        self: &Rc<Self>,
        view: &ConversationView,
        message_id: String,
    ) {
        let Some(mailrs_client::attachments::SaveAll {
            account_id,
            files,
            held,
        }) = view.find(|open| save_all_of(open, &message_id))
        else {
            return;
        };
        // Files the window holds need no account; the rest are fetched.
        let sync = self.core.account(account_id);
        if !all_held(&files, &held) && sync.is_none() {
            return;
        }
        let dialog = gtk::FileDialog::builder()
            .title(gettext("Save Attachments"))
            .modal(true)
            .build();
        // The dialog belongs over the window it was asked from, which for
        // a conversation in a window of its own is not the main one.
        let parent = view
            .window()
            .unwrap_or_else(|| self.window.clone().upcast());
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let Ok(folder) = dialog.select_folder_future(Some(&parent)).await else {
                return;
            };
            let Some(folder) = folder.path() else { return };
            let count = files.len();
            this.toast(&saving_line(count));
            let mut saved = 0usize;
            let mut failed: Vec<String> = Vec::new();
            // The index is the one the message's own attachment list
            // gives, which is what `held` is keyed by. Filtering the rows
            // above would otherwise have shifted it.
            for (index, attachment) in files {
                if let Some(data) = held.get(index).cloned() {
                    let (folder, name) = (folder.clone(), attachment.filename.clone());
                    let written = gio::spawn_blocking(move || {
                        save_under_free_name(&folder, &name, |path| std::fs::write(path, data))
                    })
                    .await;
                    match written {
                        Ok(Ok(_)) => saved += 1,
                        _ => failed.push(attachment.filename),
                    }
                    continue;
                }
                let (Some(sync), Some(attachment_id)) =
                    (sync.as_ref(), attachment.attachment_id.clone())
                else {
                    continue;
                };
                let (s, m, folder) = (sync.clone(), message_id.clone(), folder.clone());
                let name = attachment.filename.clone();
                let written = this
                    .core
                    .call_for(account_id, async move {
                        let data = s.attachment(&m, &attachment_id).await?;
                        let path = unique_path(&folder, &name);
                        tokio::task::spawn_blocking(move || {
                            std::fs::write(&path, data)?;
                            super::previews::mark_from_internet(&path);
                            Ok::<(), std::io::Error>(())
                        })
                        .await??;
                        Ok::<(), anyhow::Error>(())
                    })
                    .await;
                match written {
                    Ok(()) => saved += 1,
                    Err(_) => failed.push(attachment.filename),
                }
            }
            this.toast(&saved_line(saved, &failed, &folder));
        });
    }

    /// Saves one attachment through the desktop's file chooser. The chosen
    /// file also carries the portal grant in a sandboxed build.
    pub(super) fn save_attachment_from(
        self: &Rc<Self>,
        view: &ConversationView,
        message_id: String,
        index: usize,
    ) {
        let Some((account_id, attachment)) = self.attachment_at(view, &message_id, index) else {
            return;
        };
        let parent = view
            .window()
            .unwrap_or_else(|| self.window.clone().upcast());
        if let Some(data) = opened_file(view, &message_id, index) {
            self.save_file(parent, attachment.filename, move |file| {
                file.replace_contents(
                    &data,
                    None,
                    false,
                    gio::FileCreateFlags::NONE,
                    gio::Cancellable::NONE,
                )
                .map(drop)
            });
            return;
        }
        self.save_fetched(account_id, message_id, attachment, parent);
    }

    /// Fetches a file from its account and saves it where the person says.
    pub(super) fn save_fetched(
        self: &Rc<Self>,
        account_id: AccountId,
        message_id: String,
        attachment: Attachment,
        parent: gtk::Window,
    ) {
        let (Some(sync), Some(attachment_id)) =
            (self.core.account(account_id), attachment.attachment_id)
        else {
            return;
        };
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            this.toast(&fill(
                &gettext("Downloading {file}…"),
                &[("file", &attachment.filename)],
            ));
            match this
                .core
                .call_for(account_id, async move {
                    sync.attachment(&message_id, &attachment_id).await
                })
                .await
            {
                Ok(data) if parent.is_visible() => {
                    this.save_file(parent, attachment.filename, move |file| {
                        file.replace_contents(
                            &data,
                            None,
                            false,
                            gio::FileCreateFlags::NONE,
                            gio::Cancellable::NONE,
                        )
                        .map(drop)
                    })
                }
                Ok(_) => {}
                Err(err) => this.toast(&with_reason(
                    &gettext("Could not save {file}: {reason}"),
                    &err,
                    &[("file", &attachment.filename)],
                )),
            }
        });
    }

    /// Fetches a file from its account and hands a scratch copy of it to
    /// the program the person picks.
    pub(super) fn open_fetched_with(
        self: &Rc<Self>,
        account_id: AccountId,
        message_id: String,
        attachment: Attachment,
    ) {
        let (Some(sync), Some(attachment_id)) =
            (self.core.account(account_id), attachment.attachment_id)
        else {
            return;
        };
        let (this, name) = (Rc::clone(self), attachment.filename);
        glib::spawn_future_local(async move {
            let fetched = this
                .core
                .call_for(account_id, async move {
                    sync.attachment(&message_id, &attachment_id).await
                })
                .await;
            let data = match fetched {
                Ok(data) => data,
                Err(err) => {
                    return this.toast(&with_reason(
                        &gettext("Could not open {file}: {reason}"),
                        &err,
                        &[("file", &name)],
                    ));
                }
            };
            let wanted = name.clone();
            let made = gio::spawn_blocking(move || {
                super::previews::write(&super::previews::folder(), &wanted, &data)
            })
            .await;
            let Ok(Ok(path)) = made else {
                return this.toast(&fill(&gettext("Could not open {file}"), &[("file", &name)]));
            };
            this.previews.kept(path.clone(), false);
            this.open_file(
                &this.window.clone().upcast(),
                &gio::File::for_path(&path),
                true,
            );
        });
    }

    fn save_file(
        self: &Rc<Self>,
        parent: gtk::Window,
        name: String,
        write: impl FnOnce(&gio::File) -> Result<(), glib::Error> + Send + 'static,
    ) {
        let dialog = gtk::FileDialog::builder()
            .title(gettext("Save As…"))
            .modal(true)
            .initial_name(attachment_name(&name))
            .build();
        if let Some(downloads) = glib::user_special_dir(glib::UserDirectory::Downloads) {
            dialog.set_initial_folder(Some(&gio::File::for_path(downloads)));
        }
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let file = match dialog.save_future(Some(&parent)).await {
                Ok(file) => file,
                Err(err) if dismissed(&err) => return,
                Err(err) => {
                    return this.toast(&with_reason(
                        &gettext("Could not save {file}: {reason}"),
                        &err,
                        &[("file", &name)],
                    ));
                }
            };
            let target = file.clone();
            let saved = gio::spawn_blocking(move || {
                write(&target)?;
                if let Some(path) = target.path() {
                    super::previews::mark_from_internet(&path);
                }
                Ok::<(), glib::Error>(())
            })
            .await
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            match saved {
                Ok(()) => {
                    let shown = file
                        .basename()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or(name);
                    let toast = adw::Toast::builder()
                        .title(super::toast_title(&fill(
                            &gettext("Saved {file}"),
                            &[("file", &shown)],
                        )))
                        .button_label(gettext("Open"))
                        .timeout(6)
                        .build();
                    let weak = Rc::downgrade(&this);
                    toast.connect_button_clicked(move |_| {
                        if let Some(this) = weak.upgrade() {
                            this.open_file(&parent, &file, false);
                        }
                    });
                    this.toast_overlay().add_toast(toast);
                }
                Err(err) => this.toast(&with_reason(
                    &gettext("Could not save {file}: {reason}"),
                    &err,
                    &[("file", &name)],
                )),
            }
        });
    }

    /// Delegates to the desktop, reporting failures instead of discarding
    /// them. The explicit alternate-program action opens its app chooser.
    fn open_file(self: &Rc<Self>, parent: &gtk::Window, file: &gio::File, choose: bool) {
        let launcher = gtk::FileLauncher::new(Some(file));
        launcher.set_always_ask(choose);
        let name = file
            .basename()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let weak = Rc::downgrade(self);
        launcher.launch(Some(parent), gio::Cancellable::NONE, move |result| {
            if let Err(err) = result
                && !dismissed(&err)
                && let Some(this) = weak.upgrade()
            {
                this.toast(&with_reason(
                    &gettext("Could not open {file}: {reason}"),
                    &err,
                    &[("file", &name)],
                ));
            }
        });
    }

    /// The attachment a row stands for, with the account it belongs to.
    fn attachment_at(
        &self,
        view: &ConversationView,
        message_id: &str,
        index: usize,
    ) -> Option<(AccountId, Attachment)> {
        view.find(|open| {
            let body = open.bodies.get(message_id)?.as_ref().ok()?;
            Some((open.account_id, body.attachments.get(index)?.clone()))
        })
    }

    /// Shows an attachment the app can draw, and hands the rest to the
    /// desktop. Either way the bytes go to a scratch copy first, so the
    /// desktop and a drag out of the window both have a real file to work
    /// with. Writing the copy and decoding a photo can take a good part of
    /// a second, so both happen off the GTK thread. `decrypted` marks a
    /// file out of an encrypted message, whose copy goes when the window
    /// closes.
    fn show_attachment(self: &Rc<Self>, attachment: Attachment, data: Vec<u8>, decrypted: bool) {
        let (name, picture) = (
            attachment.filename.clone(),
            attachment.mime_type.starts_with("image/"),
        );
        let this = Rc::clone(self);
        let bytes = glib::Bytes::from_owned(data);
        glib::spawn_future_local(async move {
            let written = bytes.clone();
            let made = gio::spawn_blocking(move || {
                super::previews::write(&super::previews::folder(), &name, &written)
            })
            .await;
            let Ok(Ok(path)) = made else {
                return this.toast(&fill(
                    &gettext("Could not open {file}"),
                    &[("file", &attachment.filename)],
                ));
            };
            // A thread of its own with a time limit, not GIO's pool: a
            // format handed to glycin can wait there for good. One that is
            // too large, or never decodes, goes to the desktop instead.
            let texture = if picture {
                crate::ui::texture::off_thread(crate::ui::texture::WAIT, move || {
                    crate::ui::texture::load(&bytes)
                })
                .await
                .flatten()
            } else {
                None
            };
            this.previews.kept(path.clone(), decrypted);
            match texture {
                Some(texture) => this.quick_look(&attachment, texture, path),
                None => this.open_file(
                    &this.window.clone().upcast(),
                    &gio::File::for_path(&path),
                    false,
                ),
            }
        });
    }

    /// A window on one picture: Save chooses a destination, Open chooses
    /// a desktop application, and dragging the picture
    /// out drops the file wherever it lands.
    fn quick_look(self: &Rc<Self>, attachment: &Attachment, texture: gdk::Texture, path: PathBuf) {
        let picture = gtk::Picture::for_paintable(&texture);
        picture.set_content_fit(gtk::ContentFit::ScaleDown);
        picture.set_can_shrink(true);
        picture.set_vexpand(true);

        let drag = gtk::DragSource::new();
        drag.set_actions(gdk::DragAction::COPY);
        let dragged = gio::File::for_path(&path);
        drag.connect_prepare(move |_, _, _| {
            Some(gdk::ContentProvider::for_value(&dragged.to_value()))
        });
        let dragged = texture.clone();
        drag.connect_drag_begin(move |source, _| {
            source.set_icon(Some(&dragged), 0, 0);
        });
        picture.add_controller(drag);

        let header = adw::HeaderBar::new();
        let save = gtk::Button::builder()
            .icon_name("document-save-symbolic")
            .tooltip_text(gettext("Save As…"))
            .build();
        let open = gtk::Button::builder()
            .icon_name("document-open-symbolic")
            .tooltip_text(gettext("Open in Another Program"))
            .build();
        crate::ui::name(&save, &gettext("Save As…"));
        crate::ui::name(&open, &gettext("Open in Another Program"));
        crate::ui::name(
            &picture,
            &fill(
                &gettext("{file}, preview"),
                &[("file", &attachment.filename)],
            ),
        );
        header.pack_end(&open);
        header.pack_end(&save);
        header.set_title_widget(Some(&adw::WindowTitle::new(
            &attachment.filename,
            &mailrs_client::format::human_size(attachment.size),
        )));

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&picture));
        let (width, height) = fit(texture.width(), texture.height());
        let window = adw::Window::builder()
            .transient_for(&self.window)
            .default_width(width)
            .default_height(height)
            .title(&attachment.filename)
            .content(&toolbar)
            .build();
        super::track_dark_class(&window);

        let source = path.clone();
        let this = Rc::clone(self);
        let parent = window.clone().upcast();
        save.connect_clicked(move |_| this.save_preview(&parent, &source));
        let source = gio::File::for_path(&path);
        let parent = window.clone().upcast();
        let this = Rc::clone(self);
        open.connect_clicked(move |_| this.open_file(&parent, &source, true));

        // The copy goes with the window. Saving made a separate copy.
        let (gone, weak) = (path.clone(), Rc::downgrade(self));
        window.connect_destroy(move |_| {
            if let Some(win) = weak.upgrade() {
                win.previews.forget(&gone);
            }
        });

        // Escape closes it, the way every other quick view does.
        let keys = gtk::EventControllerKey::new();
        let closing = window.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                closing.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        window.add_controller(keys);
        window.present();
    }

    /// Saves a separate copy; closing the preview removes only its cache.
    fn save_preview(self: &Rc<Self>, parent: &gtk::Window, source: &Path) {
        let name = source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "attachment".into());
        let source = gio::File::for_path(source);
        self.save_file(parent.clone(), name, move |target| {
            source
                .copy(
                    target,
                    gio::FileCopyFlags::OVERWRITE,
                    gio::Cancellable::NONE,
                    None,
                )
                .map(drop)
        });
    }
}

fn dismissed(error: &glib::Error) -> bool {
    error.matches(gtk::DialogError::Dismissed) || error.matches(gtk::DialogError::Cancelled)
}

/// The bytes of one file that came out of an encrypted message, or of a
/// loose message's own, when the open thread holds them.
fn opened_file(view: &ConversationView, message_id: &str, index: usize) -> Option<Vec<u8>> {
    view.find(|open| open.opened_files.get(message_id)?.get(index).cloned())
}

/// A window size that holds the picture without covering the screen.
fn fit(width: i32, height: i32) -> (i32, i32) {
    const MAX: i32 = 1100;
    const MIN: i32 = 360;
    if width <= 0 || height <= 0 {
        return (720, 540);
    }
    let scale = (MAX as f64 / width as f64)
        .min(MAX as f64 / height as f64)
        .min(1.0);
    (
        ((width as f64 * scale) as i32).max(MIN),
        ((height as f64 * scale) as i32).max(MIN) + 46,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_window_holds_the_picture_without_covering_the_screen() {
        // A large photo scales down and keeps its shape.
        let (w, h) = fit(4000, 3000);
        assert!(w <= 1100 && h <= 1100 + 46, "{w}x{h}");
        assert_eq!(w * 3 / 4, h - 46, "three by four, plus the header");
        // A small one opens at its own size, above a floor worth looking at.
        assert_eq!(fit(400, 300), (400, 360 + 46));
        assert_eq!(fit(800, 600), (800, 600 + 46));
        // A picture one pixel tall still opens a usable window.
        let (w, h) = fit(2000, 1);
        assert!(w >= 360 && h >= 360, "{w}x{h}");
        assert_eq!(fit(0, 0), (720, 540));
    }
}
