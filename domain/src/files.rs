//! What kind of file an attachment is, for the All Attachments page's
//! chips. The store filters by it and the window draws by it.

/// One of the page's chips beside All.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Pictures,
    Pdfs,
    Documents,
    Other,
}

impl Kind {
    /// The kinds, in the order the chips show them.
    pub const ALL: [Kind; 4] = [Kind::Pictures, Kind::Pdfs, Kind::Documents, Kind::Other];

    /// The kind of a file: its type first, and the extension of its name
    /// when the type says nothing a chip knows.
    pub fn of(mime_type: &str, name: &str) -> Kind {
        let mime = mime_type.to_ascii_lowercase();
        if mime.starts_with("image/") {
            return Kind::Pictures;
        }
        if mime == "application/pdf" {
            return Kind::Pdfs;
        }
        if mime.starts_with("text/") || DOCUMENT_TYPES.iter().any(|t| mime.starts_with(t)) {
            return Kind::Documents;
        }
        let extension = extension(name).to_ascii_lowercase();
        match extension.as_str() {
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "svg" => {
                Kind::Pictures
            }
            "pdf" => Kind::Pdfs,
            "txt" | "rtf" | "csv" | "md" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx"
            | "odt" | "ods" | "odp" | "pages" | "numbers" | "key" => Kind::Documents,
            _ => Kind::Other,
        }
    }
}

/// The starts of the types Documents takes: Word, Excel, PowerPoint,
/// OpenDocument, RTF, CSV and Apple's three.
const DOCUMENT_TYPES: [&str; 10] = [
    "application/msword",
    "application/vnd.ms-word",
    "application/vnd.ms-excel",
    "application/vnd.ms-powerpoint",
    "application/vnd.openxmlformats-officedocument",
    "application/vnd.oasis.opendocument",
    "application/rtf",
    "application/csv",
    "application/vnd.apple.",
    "application/x-iwork-",
];

/// What follows the last dot of a name, empty when it has none or the dot
/// starts the name.
pub fn extension(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => extension,
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_type_wins_and_the_extension_answers_when_it_says_nothing() {
        assert_eq!(Kind::of("IMAGE/JPEG", "a.pdf"), Kind::Pictures);
        assert_eq!(Kind::of("application/pdf", "scan"), Kind::Pdfs);
        assert_eq!(Kind::of("application/octet-stream", "Lake.JPG"), Kind::Pictures);
        assert_eq!(Kind::of("application/octet-stream", "Budget.xlsx"), Kind::Documents);
        assert_eq!(Kind::of("text/markdown", "notes"), Kind::Documents);
        assert_eq!(
            Kind::of("application/vnd.openxmlformats-officedocument.wordprocessingml.document", "x"),
            Kind::Documents
        );
        assert_eq!(Kind::of("application/zip", "Site photos.zip"), Kind::Other);
        assert_eq!(Kind::of("application/octet-stream", ".pdf"), Kind::Other);
    }
}
