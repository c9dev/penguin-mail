//! Paged text shared by the assistant's mail readers.
use super::run::mail::{Kind, kind_of, pdf_text};
use serde_json::{Value, json};
pub const FILE_BYTES: usize = 25 * 1024 * 1024;
const PAGE_CHARS: usize = 8_000;

pub fn offset(input: &Value) -> Result<usize, String> {
    match input.get("offset") {
        None => Ok(0),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("offset must be a nonnegative integer.".into()),
    }
}

pub fn page(text: &str, offset: usize) -> Value {
    let total = text.chars().count();
    let text: String = text.chars().skip(offset).take(PAGE_CHARS).collect();
    let next = offset.saturating_add(text.chars().count());
    json!({"text": text, "offset": offset, "total_characters": total,
        "next_offset": (next < total).then_some(next)})
}

pub async fn attachment_text(mime: &str, name: &str, bytes: Vec<u8>) -> Result<String, String> {
    if bytes.len() > FILE_BYTES {
        return Err("This attachment is larger than 25 MB.".into());
    }
    match kind_of(mime, name) {
        Kind::Text => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Kind::Html => Ok(mailrs_mime::html::html_to_text(&String::from_utf8_lossy(
            &bytes,
        ))),
        Kind::Pdf => pdf_text(bytes)
            .await?
            .ok_or_else(|| if cfg!(windows) {
                "This copy of Penguin Mail has no pdftotext, so the PDF cannot be read.".into()
            } else {
                "This computer has no pdftotext, so the PDF cannot be read. Installing poppler-utils adds it.".into()
            }),
        Kind::Other => Err(format!(
            "Penguin Mail cannot read {mime} as text. No content from this file was read."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pages_keep_unicode_and_the_end_of_long_messages() {
        let text = "ž🦀".repeat(10_001);
        let mut at = 0;
        let mut whole = String::new();
        loop {
            let part = page(&text, at);
            whole.push_str(part["text"].as_str().unwrap());
            match part["next_offset"].as_u64() {
                Some(n) => at = n as usize,
                None => break,
            }
        }
        assert_eq!(whole, text);
        assert!(offset(&json!({"offset": -1})).is_err());
        assert_eq!(page(&text, usize::MAX)["next_offset"], Value::Null);
    }
}
