//! Encrypted drafts: how a message meant to go out encrypted waits in
//! Gmail's Drafts, and how the composer gets it back.
//!
//! Gmail keeps drafts on its servers, so a draft saved as written would
//! sit there readable until it went out. Instead the body goes in
//! encrypted to the writer's own key or certificate and nobody else's,
//! with the headers left readable, as they are on the message that is
//! finally sent. The recipients' keys play no part: the writer may change
//! the recipients before sending, and the send encrypts to them anyway.
//! One more header, [`HEADER`], tells the composer that reopens the draft
//! to switch Encrypt, and Sign when it was on, back on.
//!
//! Encrypting to one's own key needs no passphrase, so saving never puts
//! a pinentry on the screen. Opening the draft again does, the way opening
//! any encrypted message does.
//!
//! A readable draft comes back through the same headers and the same
//! attachment list, read from the message Gmail holds, so [`reopen`] and
//! [`reopen_plain`] fill a draft the same way.

use mail_parser::MessageParser;
use mailrs_domain::{Address, MessageBody};
use mailrs_pgp::{Pgp, PgpError, Readers};
use mailrs_smime::{Smime, SmimeError};

use super::{Read, Standard, find, param, unfolded};
use crate::compose::{self, Draft, OutgoingAttachment};

/// The header that marks a draft Penguin Mail saved encrypted.
pub const HEADER: &str = "X-Penguin-Mail-Draft";

/// What [`HEADER`] says: that the message goes out encrypted, and signed
/// as well when the writer asked for it.
const ENCRYPT: &str = "encrypt";
const ENCRYPT_AND_SIGN: &str = "encrypt; sign";

/// `part` encrypted to `from` and nobody else. `None` when gpg holds no
/// key for that address.
pub fn for_writer_pgp(pgp: &Pgp, part: &[u8], from: &str) -> Result<Option<Vec<u8>>, PgpError> {
    let own = pgp
        .keys_for(&[from.to_string()])?
        .iter()
        .any(|held| held.key.is_some());
    if !own {
        return Ok(None);
    }
    pgp.encrypt(part, &Readers::named([from]), None).map(Some)
}

/// `part` enveloped for `from` and nobody else. `None` when gpgsm holds no
/// certificate for that address.
pub fn for_writer_smime(
    smime: &Smime,
    part: &[u8],
    from: &str,
) -> Result<Option<Vec<u8>>, SmimeError> {
    let own = smime
        .certificates_for(&[from.to_string()])?
        .iter()
        .any(|held| held.certificate.is_some());
    if !own {
        return Ok(None);
    }
    smime.encrypt(part, &[from.to_string()], None).map(Some)
}

/// The draft for Gmail to keep: the message `draft` describes, `entity`
/// as its body, and [`HEADER`] on top.
pub fn build(
    draft: &Draft,
    date_secs: i64,
    message_id: &str,
    entity: Vec<u8>,
) -> Result<Vec<u8>, String> {
    let mark = match draft.sign {
        true => ENCRYPT_AND_SIGN,
        false => ENCRYPT,
    };
    compose::build_protected_draft(draft, date_secs, message_id, entity, (HEADER, mark))
}

/// Which engine opens `raw`, going by the wrapper around its body.
pub fn standard_of(raw: &[u8]) -> Option<Standard> {
    let blank = find(raw, b"\r\n\r\n")?;
    let content_type = unfolded(&raw[..blank], "content-type")?;
    let media = content_type.split(';').next()?.trim().to_ascii_lowercase();
    match media.as_str() {
        "multipart/encrypted" => Some(Standard::Pgp),
        "application/pkcs7-mime" | "application/x-pkcs7-mime" => param(&content_type, "smime-type")
            .filter(|kind| kind.eq_ignore_ascii_case("enveloped-data"))
            .map(|_| Standard::Smime),
        _ => None,
    }
}

/// Fills `draft` from the encrypted draft `raw` and what `standard`'s
/// engine found inside it: the people and subject from the headers, which
/// were never encrypted, and the words and files from inside.
///
/// A draft without [`HEADER`] still reopens encrypted, such as a Send Later
/// message whose Gmail draft holds the bytes that go out. Nothing says
/// whether that one was signed, so Sign is left to the composer's default.
pub fn reopen(raw: &[u8], standard: Standard, read: Read, draft: &mut Draft) -> Result<(), String> {
    let Some(body) = read.body else {
        return Err(read.mark.title);
    };
    take_saved(raw, &body, read.files, draft);
    draft.encrypt = true;
    draft.standard = standard;
    draft.sign = unfolded(headers_of(raw), HEADER)
        .is_some_and(|mark| mark.split(';').any(|word| word.trim() == "sign"));
    Ok(())
}

/// Fills `draft` from the readable draft `raw`. The message as Gmail holds
/// it is the only place the Bcc, the reply headers and the bytes of the
/// files survive; the metadata the list keeps has none of them.
pub fn reopen_plain(raw: &[u8], draft: &mut Draft) {
    let (body, files) = super::opened_body(raw);
    take_saved(raw, &body, files, draft);
}

/// What both kinds of draft share: the people, subject and reply headers
/// from the top of `raw`, and the words and files from `body` and `files`,
/// which list the attachments in the same order.
fn take_saved(raw: &[u8], body: &MessageBody, files: Vec<Vec<u8>>, draft: &mut Draft) {
    let headers = headers_of(raw);
    if let Some(parsed) = MessageParser::default().parse_headers(raw) {
        draft.to = addresses(parsed.to());
        draft.cc = addresses(parsed.cc());
        draft.bcc = addresses(parsed.bcc());
        draft.subject = parsed.subject().unwrap_or_default().to_string();
        // The composer asks for a receipt to the address the message comes
        // from. A header naming anyone else came from another program, and
        // ticking the box would send the receipts to the sender instead.
        let sender = addresses(parsed.from()).into_iter().next();
        draft.receipt = sender.is_some_and(|sender| {
            unfolded(headers, "disposition-notification-to").is_some_and(|asked| {
                let asked = compose::parse_recipients(&asked);
                matches!(asked.as_slice(), [only] if only.email.eq_ignore_ascii_case(&sender.email))
            })
        });
    }
    draft.in_reply_to = unfolded(headers, "in-reply-to");
    draft.references = unfolded(headers, "references")
        .map(|ids| ids.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default();
    draft.take_body(body);
    let carried = body.files_to_carry();
    draft.attachments = body
        .attachments
        .iter()
        .zip(files)
        .enumerate()
        .filter(|(i, _)| carried.contains(i))
        .map(|(_, (found, data))| OutgoingAttachment {
            filename: found.filename.clone(),
            mime_type: found.mime_type.clone(),
            data: data.into(),
            content_id: found.content_id.clone(),
        })
        .collect();
}

fn headers_of(raw: &[u8]) -> &[u8] {
    let blank = find(raw, b"\r\n\r\n").unwrap_or(raw.len());
    &raw[..blank]
}

fn addresses(list: Option<mail_parser::AddressList<'_>>) -> Vec<Address> {
    list.map(|list| {
        list.mailboxes()
            .filter_map(|found| {
                Some(Address {
                    name: found.name().map(str::to_string),
                    email: found.address()?.to_string(),
                })
            })
            .collect()
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(name: Option<&str>, email: &str) -> Address {
        Address {
            name: name.map(str::to_string),
            email: email.to_string(),
        }
    }

    #[test]
    fn a_plain_draft_reopens_with_its_blind_copy_its_thread_and_its_files() {
        let mut written = Draft::new(1, address(Some("Ann"), "ann@example.test"));
        written.to = vec![address(Some("Bo Peep"), "bo@example.test")];
        written.cc = vec![address(None, "cy@example.test")];
        written.bcc = vec![address(None, "di@example.test")];
        written.subject = "Six".into();
        written.markdown = "Meet at six.".into();
        written.in_reply_to = Some("<parent@example.test>".into());
        written.references = vec!["<root@example.test>".into(), "<parent@example.test>".into()];
        written.attachments = vec![OutgoingAttachment {
            filename: "plan.txt".into(),
            mime_type: "text/plain".into(),
            data: b"Under the mat.".to_vec().into(),
            content_id: None,
        }];
        let raw =
            compose::build_mime(&written, 1_757_000_000, "<id@example.test>").expect("a draft");
        assert_eq!(standard_of(&raw), None, "Gmail holds it readable");

        let mut reopened = Draft::new(1, written.from.clone());
        reopen_plain(&raw, &mut reopened);

        assert_eq!(reopened.to, written.to);
        assert_eq!(reopened.cc, written.cc);
        assert_eq!(reopened.bcc, written.bcc);
        assert_eq!(reopened.subject, "Six");
        assert_eq!(reopened.markdown.trim(), "Meet at six.");
        assert_eq!(reopened.in_reply_to, written.in_reply_to);
        assert_eq!(reopened.references, written.references);
        assert_eq!(reopened.attachments, written.attachments);
        assert!(!reopened.encrypt);
    }

    /// An `.eml` that holds a PDF, attached to a draft.
    #[test]
    fn an_attached_message_reopens_as_one_file_without_its_own_files_beside_it() {
        let raw = "From: Ann <ann@example.test>\r\nTo: bo@example.test\r\nSubject: Report\r\n\
            MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n\
            --b\r\nContent-Type: text/plain\r\n\r\nSee attached.\r\n\
            --b\r\nContent-Type: message/rfc822\r\nContent-Disposition: attachment; filename=report.eml\r\n\r\n\
            Subject: inner\r\nContent-Type: multipart/mixed; boundary=g\r\n\r\n\
            --g\r\nContent-Type: text/plain\r\n\r\nInner.\r\n\
            --g\r\nContent-Type: application/pdf; name=a.pdf\r\nContent-Disposition: attachment; filename=a.pdf\r\n\
            Content-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjcK\r\n--g--\r\n--b--\r\n";
        let mut reopened = Draft::new(1, address(Some("Ann"), "ann@example.test"));

        reopen_plain(raw.as_bytes(), &mut reopened);

        let names: Vec<&str> = reopened
            .attachments
            .iter()
            .map(|a| a.filename.as_str())
            .collect();
        assert_eq!(names, ["report.eml"]);
    }

    fn saved_with_receipt() -> Vec<u8> {
        let mut written = Draft::new(1, address(Some("Ann"), "ann@example.test"));
        written.to = vec![address(None, "bo@example.test")];
        written.subject = "Six".into();
        written.receipt = true;
        compose::build_mime(&written, 1_757_000_000, "<id@example.test>").expect("a draft")
    }

    #[test]
    fn a_draft_that_asked_for_a_receipt_reopens_still_asking() {
        let mut reopened = Draft::new(1, address(Some("Ann"), "ann@example.test"));
        reopen_plain(&saved_with_receipt(), &mut reopened);
        assert!(reopened.receipt);
    }

    #[test]
    fn a_receipt_header_naming_someone_else_leaves_the_tick_off() {
        let raw = String::from_utf8(saved_with_receipt()).unwrap().replace(
            "Disposition-Notification-To: \"Ann\" <ann@example.test>",
            "Disposition-Notification-To: <tracker@elsewhere.test>",
        );
        assert!(raw.contains("tracker@elsewhere.test"), "{raw}");
        let mut reopened = Draft::new(1, address(Some("Ann"), "ann@example.test"));
        reopen_plain(raw.as_bytes(), &mut reopened);
        assert!(!reopened.receipt);
    }
}
