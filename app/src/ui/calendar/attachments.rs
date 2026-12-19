//! The files attached to an event, as the event popover and the editor
//! list them: an icon for the file's type, its title, and a click that
//! opens it in the browser. The icon comes from the icon theme by mime
//! type; Google's own `iconLink` is never loaded, since a remote image
//! tells its server who looked and when.

use adw::prelude::*;
use gtk::gio;
use mailrs_domain::calendar::Attachment;
use mailrs_domain::translate::gettext;

use crate::ui;
pub use mailrs_client::calendar::files::*;

/// The theme icon for a file of type `mime`. Google's own types and the
/// office formats share the office icons; anything else falls back on its
/// top-level type, and an unknown type on the paper clip.
pub fn icon_name(mime: &str) -> &'static str {
    let mime = mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let (top, sub) = mime.split_once('/').unwrap_or((mime.as_str(), ""));
    let has = |words: &[&str]| words.iter().any(|w| sub.contains(w));
    if top == "application" && has(&["google-apps.folder"]) {
        "inode-directory-symbolic"
    } else if top == "application" && has(&["google-apps.drawing"]) {
        "x-office-drawing-symbolic"
    } else if has(&["spreadsheet", "ms-excel"]) || mime == "text/csv" {
        "x-office-spreadsheet-symbolic"
    } else if has(&["presentation", "ms-powerpoint"]) {
        "x-office-presentation-symbolic"
    } else if top == "application"
        && (has(&[
            "google-apps.document",
            "wordprocessing",
            "opendocument.text",
            "msword",
        ]) || sub == "pdf")
    {
        "x-office-document-symbolic"
    } else if top == "application"
        && has(&["zip", "gzip", "x-tar", "x-7z", "x-rar", "x-bzip", "x-xz"])
    {
        "package-x-generic-symbolic"
    } else {
        match top {
            "image" => "image-x-generic-symbolic",
            "audio" => "audio-x-generic-symbolic",
            "video" => "video-x-generic-symbolic",
            "text" => "text-x-generic-symbolic",
            _ => "mail-attachment-symbolic",
        }
    }
}

/// Opens `file` in the browser when its link is `https`. Anything else,
/// such as a file still waiting to upload, opens nothing. `opened` runs
/// once the desktop has taken the link.
pub fn open(file: &Attachment, from: &impl IsA<gtk::Widget>, opened: impl FnOnce() + 'static) {
    let Some(link) = file.link() else { return };
    let window = from.as_ref().root().and_downcast::<gtk::Window>();
    gtk::UriLauncher::new(link).launch(window.as_ref(), gio::Cancellable::NONE, move |done| {
        if done.is_ok() {
            opened();
        }
    });
}

/// A row for `file`: its icon, its title, what happens to it if it still
/// waits to upload, and a click that opens it when it has a link.
pub fn row(file: &Attachment) -> adw::ActionRow {
    let row = ui::plain_row().title_lines(1).build();
    row.set_title(&title(file));
    if let Some(note) = note(file) {
        row.set_subtitle(&note);
    }
    let icon = gtk::Image::from_icon_name(icon_name(&file.mime_type));
    icon.add_css_class("dim-label");
    row.add_prefix(&icon);
    if file.link().is_some() {
        row.set_activatable(true);
        row.set_tooltip_text(Some(&gettext("Open in Browser")));
        ui::describe(&row, &title(file), &open_words(file));
        let opened = file.clone();
        row.connect_activated(move |row| open(&opened, row, || {}));
    }
    row
}

/// Widget checks, run from the one GTK test (`composer::richbuffer`).
#[cfg(test)]
pub(crate) mod checks {
    use super::*;

    pub fn run() {
        a_file_name_with_markup_characters_shows_as_written();
    }

    /// A row reads its title as Pango markup unless told otherwise, and a
    /// Drive file called "Q&A.pdf" failed to parse and showed no title.
    fn a_file_name_with_markup_characters_shows_as_written() {
        let file = Attachment {
            title: "Q&A <draft>.pdf".into(),
            ..Attachment::default()
        };
        let row = row(&file);
        assert!(
            !row.uses_markup(),
            "a file's name is shown as text, not markup"
        );
        assert_eq!(row.title(), "Q&A <draft>.pdf");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_files_take_the_office_icon_of_their_kind() {
        assert_eq!(
            icon_name("application/vnd.google-apps.document"),
            "x-office-document-symbolic"
        );
        assert_eq!(
            icon_name("application/vnd.google-apps.spreadsheet"),
            "x-office-spreadsheet-symbolic"
        );
        assert_eq!(
            icon_name("application/vnd.google-apps.presentation"),
            "x-office-presentation-symbolic"
        );
        assert_eq!(
            icon_name("application/vnd.google-apps.drawing"),
            "x-office-drawing-symbolic"
        );
        assert_eq!(
            icon_name("application/vnd.google-apps.folder"),
            "inode-directory-symbolic"
        );
    }

    #[test]
    fn office_files_take_the_same_icons_as_googles() {
        assert_eq!(icon_name("application/pdf"), "x-office-document-symbolic");
        assert_eq!(
            icon_name("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
            "x-office-document-symbolic"
        );
        assert_eq!(
            icon_name("application/vnd.oasis.opendocument.text"),
            "x-office-document-symbolic"
        );
        assert_eq!(
            icon_name("application/msword"),
            "x-office-document-symbolic"
        );
        assert_eq!(
            icon_name("application/vnd.ms-excel"),
            "x-office-spreadsheet-symbolic"
        );
        assert_eq!(
            icon_name("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
            "x-office-spreadsheet-symbolic"
        );
        assert_eq!(icon_name("text/csv"), "x-office-spreadsheet-symbolic");
        assert_eq!(
            icon_name("application/vnd.openxmlformats-officedocument.presentationml.presentation"),
            "x-office-presentation-symbolic"
        );
        assert_eq!(
            icon_name("application/vnd.oasis.opendocument.presentation"),
            "x-office-presentation-symbolic"
        );
    }

    #[test]
    fn media_takes_the_icon_of_its_top_level_type() {
        assert_eq!(icon_name("image/png"), "image-x-generic-symbolic");
        assert_eq!(icon_name("audio/ogg"), "audio-x-generic-symbolic");
        assert_eq!(icon_name("video/mp4"), "video-x-generic-symbolic");
        assert_eq!(icon_name("text/plain"), "text-x-generic-symbolic");
    }

    #[test]
    fn archives_take_the_package_icon() {
        for mime in [
            "application/zip",
            "application/gzip",
            "application/x-tar",
            "application/x-7z-compressed",
        ] {
            assert_eq!(icon_name(mime), "package-x-generic-symbolic", "{mime}");
        }
    }

    #[test]
    fn a_type_read_in_any_case_or_with_parameters_finds_its_icon() {
        assert_eq!(icon_name("Image/JPEG"), "image-x-generic-symbolic");
        assert_eq!(
            icon_name("text/plain; charset=utf-8"),
            "text-x-generic-symbolic"
        );
    }

    #[test]
    fn an_unknown_or_missing_type_takes_the_paper_clip() {
        assert_eq!(
            icon_name("application/octet-stream"),
            "mail-attachment-symbolic"
        );
        assert_eq!(icon_name(""), "mail-attachment-symbolic");
    }
}
