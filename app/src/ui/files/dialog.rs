//! The dialog for one file: its picture or a drawn page, who sent it, and
//! what to do with it.

use std::rc::Rc;

use adw::prelude::*;
use chrono::Local;
use gtk::{gdk, glib, pango};
use mailrs_client::files::{self, File, Kind};
use mailrs_client::open_thread::pictures::THUMBNAIL_LIMIT;
use mailrs_domain::translate::gettext;

use super::{FilesPage, thumbs};

/// The preview is this tall.
const PREVIEW_HEIGHT: i32 = 300;

/// The whole dialog's height with its buttons on two lines.
/// shortcut: a fixed height for two lines; a language whose buttons take
/// three scrolls the dialog, so measure the buttons if one does.
const NARROW_HEIGHT: i32 = 524;

/// What a button of the dialog asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    ShowMessage,
    OpenWith,
    Save,
}

pub fn present(
    page: &Rc<FilesPage>,
    parent: &impl IsA<gtk::Widget>,
    file: File,
    act: impl Fn(Act, File) + 'static,
) {
    let title = gtk::Label::builder()
        .label(&file.filename)
        .css_classes(["files-peek-title"])
        .ellipsize(pango::EllipsizeMode::Middle)
        .build();
    let header = adw::HeaderBar::builder().title_widget(&title).build();

    let preview = gtk::Overlay::builder()
        .css_classes(["files-preview"])
        .overflow(gtk::Overflow::Hidden)
        .build();
    preview.set_child(Some(
        &gtk::Box::builder()
            .height_request(PREVIEW_HEIGHT)
            .hexpand(true)
            .build(),
    ));
    let lines = lines(&file);
    preview.add_overlay(&lines);
    if Kind::of(&file.mime_type, &file.filename) == Kind::Pictures {
        show_picture(page, &preview, lines, file.clone());
    }

    let who = files::sender(&file);
    let avatar = adw::Avatar::new(38, Some(&who), true);
    let name = gtk::Label::builder()
        .label(&who)
        .css_classes(["files-who"])
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    let about = gtk::Label::builder()
        .label(files::dialog_line(&file, Local::now()))
        .css_classes(["files-sub"])
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    let words = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .valign(gtk::Align::Center)
        .hexpand(true)
        .build();
    words.append(&name);
    words.append(&about);
    let sender = gtk::Box::builder()
        .spacing(12)
        .css_classes(["files-sender"])
        .build();
    sender.append(&avatar);
    sender.append(&words);

    let dialog = adw::Dialog::builder().content_width(520).build();
    // On a narrow window the buttons wrap to two lines, and the sheet's
    // natural height counts one: ask for the whole of it.
    if parent.as_ref().root().is_some_and(|root| root.width() <= files::NARROW) {
        dialog.set_content_height(NARROW_HEIGHT);
    }
    let act = Rc::new(act);
    let foot = adw::WrapBox::builder()
        .child_spacing(8)
        .line_spacing(8)
        .justify(adw::JustifyMode::Fill)
        .justify_last_line(true)
        .css_classes(["files-foot"])
        .build();
    for (which, words) in [
        (Act::ShowMessage, gettext("Show Message")),
        (Act::OpenWith, gettext("Open With…")),
        (Act::Save, gettext("Save…")),
    ] {
        let content = gtk::Box::builder()
            .spacing(8)
            .halign(gtk::Align::Center)
            .build();
        if which == Act::ShowMessage {
            content.append(&gtk::Image::from_icon_name("penguin-mail-ct-mail-symbolic"));
        }
        content.append(&gtk::Label::new(Some(&words)));
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(["files-pill"])
            .build();
        if which == Act::Save {
            button.add_css_class("suggested-action");
        }
        crate::ui::name(&button, &words);
        let (act, file, dialog) = (Rc::clone(&act), file.clone(), dialog.downgrade());
        button.connect_clicked(move |_| {
            if which == Act::ShowMessage
                && let Some(dialog) = dialog.upgrade()
            {
                dialog.close();
            }
            act(which, file.clone());
        });
        foot.append(&button);
    }

    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&preview);
    body.append(&sender);
    let view = adw::ToolbarView::builder()
        .content(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .child(&body)
                .build(),
        )
        .build();
    view.add_top_bar(&header);
    // A bar of its own, so the buttons stay in sight on a short window and
    // the sheet counts the second line they wrap to.
    view.add_bottom_bar(&foot);
    dialog.set_child(Some(&view));
    dialog.set_title(&file.filename);
    dialog.add_css_class("files-peek");
    dialog.present(Some(parent));
}

/// The white page a file with no picture shows.
fn lines(file: &File) -> gtk::Box {
    let page = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .css_classes(["files-paper"])
        .build();
    for short in [false, false, false, true, false, false, true, false, false] {
        let bar = gtk::Box::builder()
            .css_classes(["files-bar"])
            .build();
        if short {
            bar.set_margin_end(180);
            bar.set_margin_bottom(8);
        }
        page.append(&bar);
    }
    let extension = files::extension(&file.filename).to_uppercase();
    if !extension.is_empty() {
        let badge = gtk::Label::builder()
            .label(extension.chars().take(4).collect::<String>())
            .css_classes(["files-badge"])
            .halign(gtk::Align::Start)
            .valign(gtk::Align::End)
            .vexpand(true)
            .build();
        match Kind::of(&file.mime_type, &file.filename) {
            Kind::Pdfs => badge.add_css_class("pdf"),
            Kind::Documents => badge.add_css_class("doc"),
            Kind::Pictures | Kind::Other => {}
        }
        page.append(&badge);
    }
    page
}

/// Puts the picture over the drawn page: the stored one, or the file
/// itself fetched now, up to the size the app fetches pictures at.
fn show_picture(page: &Rc<FilesPage>, preview: &gtk::Overlay, lines: gtk::Box, file: File) {
    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Contain)
        .can_shrink(true)
        .css_classes(["files-shot"])
        .visible(false)
        .build();
    let spinner = gtk::Spinner::builder()
        .spinning(true)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .width_request(32)
        .height_request(32)
        .visible(false)
        .build();
    preview.add_overlay(&picture);
    preview.add_overlay(&spinner);
    let page = Rc::clone(page);
    glib::spawn_future_local(async move {
        let mut texture: Option<gdk::Texture> = page.texture(&file).await;
        if texture.is_none()
            && file.size <= THUMBNAIL_LIMIT
            && let Some(sync) = page.core.account(file.account_id)
        {
            lines.set_visible(false);
            spinner.set_visible(true);
            let (message_id, attachment_id) =
                (file.message_id.clone(), file.attachment_id.clone());
            let fetched = page
                .core
                .call_for(file.account_id, async move {
                    sync.attachment(&message_id, &attachment_id).await
                })
                .await;
            if let Ok(data) = fetched {
                texture = crate::ui::texture::decode_off_thread(glib::Bytes::from(&data)).await;
                thumbs::keep(
                    &page.core,
                    file.account_id,
                    file.message_id.clone(),
                    file.attachment_id.clone(),
                    data,
                )
                .await;
                page.redraw(&file);
            }
            spinner.set_visible(false);
        }
        match texture {
            Some(texture) => {
                picture.set_paintable(Some(&texture));
                picture.set_visible(true);
                // Bands beside a picture take the window's card colour.
                if let Some(preview) = picture.parent() {
                    preview.add_css_class("pictured");
                }
                lines.set_visible(false);
            }
            None => lines.set_visible(true),
        }
    });
}
