//! The pictures a conversation shows out of its attachments: the inline
//! images an HTML body names with `cid:`, which this fetches and keeps for
//! every frontend, and the choice of pictures for the attachment rows,
//! which each frontend shrinks its own way.
//!
//! Gmail charges 20 units for each attachment and a conversation is often
//! opened again, so [`Inline`] keeps what it fetched, the most recently
//! used first, up to a number of bytes rather than a number of pictures:
//! one inline photo can be 25 MB and a row's picture a few kilobytes. An
//! inline picture is kept as the bytes Gmail sent, shared with the open
//! thread that serves them to the page. [`gather`] fetches what a cache
//! lacks a few at a time.
//!
//! The thread run's ports call it; nothing here draws.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use futures::StreamExt;
use futures::future::LocalBoxFuture;
use mailrs_domain::{AccountId, MessageBody};

use crate::core::{Core, Sync};
use crate::inline::InlineImage;
use crate::open_thread::run::InlinePictures as Found;
use crate::recent::Weighed;

/// How large a picture may be before the row shows a paperclip instead.
/// Past this the thumbnail costs more to fetch than it earns.
pub const THUMBNAIL_LIMIT: i64 = 8 * 1024 * 1024;

/// Pictures fetched at once. Each is a 20 unit Gmail call, and the bodies
/// of the same thread may be arriving beside them.
pub const FETCHES: usize = 6;

/// Bytes of inline images kept: a few full-size photos, or hundreds
/// of the logos most mail carries.
const INLINE_BYTES: usize = 48 * 1024 * 1024;

/// A picture by account, message and Gmail's attachment id.
pub type Key = (AccountId, String, String);

/// Pictures by [`Key`], kept up to a number of bytes.
pub type Recent<V = String> = crate::recent::Recent<Key, V>;

/// One attachment to show as a picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub message_id: String,
    pub attachment_id: String,
    pub mime_type: String,
    /// The `Content-ID` an HTML body names it by, for an inline image.
    pub cid: Option<String>,
}

/// The inline images the HTML bodies name, small enough to show.
pub fn inline_wanted(bodies: &[(String, Arc<MessageBody>)]) -> Vec<Picture> {
    let mut wanted = Vec::new();
    for (message_id, body) in bodies {
        if !body
            .html
            .as_deref()
            .is_some_and(mailrs_mime::html::names_a_cid)
        {
            continue;
        }
        let shown = crate::render::shown_images(body);
        for (attachment, _) in body.attachments.iter().zip(shown).filter(|(_, s)| *s) {
            let Some(attachment_id) = &attachment.attachment_id else {
                continue;
            };
            wanted.push(Picture {
                message_id: message_id.clone(),
                attachment_id: attachment_id.clone(),
                mime_type: attachment.mime_type.clone(),
                cid: attachment.content_id.clone(),
            });
        }
    }
    wanted
}

/// The pictures the attachment rows show: every image attachment under
/// the limit that the body does not already draw, once each.
pub fn thumbnails_wanted(bodies: &[(String, Arc<MessageBody>)]) -> Vec<Picture> {
    let mut wanted: Vec<Picture> = Vec::new();
    for (message_id, body) in bodies {
        let shown = crate::render::shown_images(body);
        for (index, attachment) in body.attachments.iter().enumerate() {
            let Some(attachment_id) = &attachment.attachment_id else {
                continue;
            };
            if !attachment.mime_type.starts_with("image/")
                || attachment.size > THUMBNAIL_LIMIT
                || shown[index]
                || wanted.iter().any(|w| &w.attachment_id == attachment_id)
            {
                continue;
            }
            wanted.push(Picture {
                message_id: message_id.clone(),
                attachment_id: attachment_id.clone(),
                mime_type: attachment.mime_type.clone(),
                cid: None,
            });
        }
    }
    wanted
}

/// Answers each picture from `recent`, and the rest from `fetch`, a few at
/// a time. What `fetch` makes is kept for next time; a picture it could
/// not make is left out.
pub async fn gather<'a, V: Weighed>(
    recent: &RefCell<Recent<V>>,
    account_id: AccountId,
    wanted: Vec<Picture>,
    fetch: impl Fn(Picture) -> LocalBoxFuture<'a, Option<V>>,
) -> Vec<(Picture, V)> {
    let key = |p: &Picture| (account_id, p.message_id.clone(), p.attachment_id.clone());
    let mut found = Vec::new();
    let mut missing: Vec<Picture> = Vec::new();
    for picture in wanted {
        let held = recent.borrow_mut().get(&key(&picture));
        match held {
            Some(value) => found.push((picture, value)),
            None if missing.iter().any(|m| key(m) == key(&picture)) => {}
            None => missing.push(picture),
        }
    }
    let fetched: Vec<(Picture, Option<V>)> = futures::stream::iter(missing)
        .map(|picture| {
            let made = fetch(picture.clone());
            async move { (picture, made.await) }
        })
        .buffer_unordered(FETCHES)
        .collect()
        .await;
    for (picture, made) in fetched {
        if let Some(value) = made {
            recent.borrow_mut().put(key(&picture), value.clone());
            found.push((picture, value));
        }
    }
    found
}

/// The inline pictures a frontend fetched, kept for the next opening.
pub struct Inline {
    core: Rc<Core>,
    kept: RefCell<Recent<InlineImage>>,
}

impl Inline {
    pub fn new(core: Rc<Core>) -> Inline {
        Inline {
            core,
            kept: RefCell::new(Recent::new(INLINE_BYTES)),
        }
    }

    /// The `cid:` images the bodies name, by message and then by content
    /// id. Every body asked about is in the answer, with nothing for one
    /// whose pictures would not come, so the page stops waiting for them.
    pub async fn fetch(
        &self,
        account_id: AccountId,
        sync: &Arc<Sync>,
        bodies: &[(String, Arc<MessageBody>)],
    ) -> Found {
        let mut out: Found = bodies
            .iter()
            .map(|(id, _)| (id.clone(), HashMap::new()))
            .collect();
        let fetch = |picture: Picture| -> LocalBoxFuture<'static, Option<InlineImage>> {
            let (core, sync) = (Rc::clone(&self.core), Arc::clone(sync));
            Box::pin(async move {
                let mime = picture.mime_type.clone();
                let message = picture.message_id.clone();
                let bytes = core
                    .call(async move {
                        sync.attachment(&picture.message_id, &picture.attachment_id)
                            .await
                    })
                    .await
                    .inspect_err(|err| tracing::warn!(message, %err, "no inline picture"))
                    .ok()?;
                Some(InlineImage {
                    mime,
                    bytes: bytes.into(),
                })
            })
        };
        let found = gather(&self.kept, account_id, inline_wanted(bodies), fetch).await;
        for (picture, image) in found {
            if let Some(cid) = picture.cid {
                out.entry(picture.message_id)
                    .or_default()
                    .insert(cid, image);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use mailrs_domain::Attachment;

    use super::*;

    fn key(n: u8) -> Key {
        (1, format!("m{n}"), format!("a{n}"))
    }

    #[test]
    fn many_large_images_stay_under_the_byte_limit() {
        let mut recent = Recent::new(INLINE_BYTES);
        let large = InlineImage {
            mime: "image/jpeg".to_string(),
            bytes: vec![0; 5_000_000].into(),
        };
        for n in 0..64 {
            recent.put(key(n), large.clone());
        }
        assert!(recent.used() <= INLINE_BYTES);
        assert!(recent.get(&key(63)).is_some(), "the newest is kept");
    }

    fn image(id: &str, cid: Option<&str>, size: i64) -> Attachment {
        Attachment {
            filename: format!("{id}.png"),
            mime_type: "image/png".into(),
            size,
            attachment_id: Some(id.into()),
            content_id: cid.map(Into::into),
            part_id: String::new(),
        }
    }

    fn body(html: Option<&str>, attachments: Vec<Attachment>) -> Arc<MessageBody> {
        Arc::new(MessageBody {
            html: html.map(Into::into),
            attachments,
            ..MessageBody::default()
        })
    }

    #[test]
    fn only_images_a_body_names_are_fetched_inline() {
        let bodies = vec![
            (
                "m1".to_string(),
                body(
                    Some(r#"<img src="cid:logo">"#),
                    vec![
                        image("a1", Some("logo"), 1_000),
                        image("a2", None, 1_000),
                        image("a3", Some("huge"), mailrs_mime::INLINE_LIMIT + 1),
                    ],
                ),
            ),
            (
                "m2".to_string(),
                body(Some("<p>no pictures</p>"), vec![image("a4", Some("x"), 10)]),
            ),
        ];
        let wanted = inline_wanted(&bodies);
        assert_eq!(wanted.len(), 1);
        assert_eq!(wanted[0].attachment_id, "a1");
        assert_eq!(wanted[0].cid.as_deref(), Some("logo"));
    }

    /// Apple Mail and Outlook give attached files a Content-ID too.
    #[test]
    fn an_attached_photo_beside_an_inline_logo_is_not_fetched() {
        let mail = body(
            Some(r#"<img src="cid:logo">"#),
            vec![
                image("a1", Some("logo"), 1_000),
                image("a2", Some("photo"), 12_000_000),
            ],
        );
        let wanted = inline_wanted(&[("m1".into(), mail)]);
        let ids: Vec<&str> = wanted.iter().map(|w| w.attachment_id.as_str()).collect();
        assert_eq!(ids, ["a1"]);
    }

    #[test]
    fn a_full_size_phone_photo_is_fetched_inline() {
        let mail = body(
            Some(r#"<img src="cid:photo">"#),
            vec![image("a1", Some("photo"), 15_000_000)],
        );
        assert_eq!(inline_wanted(&[("m1".into(), mail)]).len(), 1);
    }

    #[test]
    fn an_image_named_in_upper_case_is_fetched_inline_and_leaves_no_row() {
        let shouted = body(
            Some(r#"<img src="CID:logo">"#),
            vec![image("a1", Some("logo"), 1_000)],
        );
        let bodies = [("m1".to_string(), shouted)];
        let inline: Vec<String> = inline_wanted(&bodies)
            .into_iter()
            .map(|w| w.attachment_id)
            .collect();
        assert_eq!(inline, ["a1"]);
        assert!(thumbnails_wanted(&bodies).is_empty());
    }

    #[test]
    fn a_row_picture_is_fetched_once_and_only_for_what_the_body_leaves_out() {
        let shown = body(
            Some(r#"<img src="cid:drawn">"#),
            vec![
                image("a1", Some("drawn"), 10),
                image("a2", None, 10),
                image("a3", None, THUMBNAIL_LIMIT + 1),
            ],
        );
        let again = body(None, vec![image("a2", None, 10)]);
        let wanted = thumbnails_wanted(&[("m1".into(), shown), ("m2".into(), again)]);
        let ids: Vec<&str> = wanted.iter().map(|w| w.attachment_id.as_str()).collect();
        assert_eq!(ids, ["a2"]);
    }

    fn picture(n: u8) -> Picture {
        Picture {
            message_id: format!("m{n}"),
            attachment_id: format!("a{n}"),
            mime_type: "image/png".into(),
            cid: None,
        }
    }

    /// What a fake fetch saw: how many calls, how many ran at once.
    #[derive(Default)]
    struct Seen {
        calls: Cell<usize>,
        running: Cell<usize>,
        most: Cell<usize>,
    }

    #[tokio::test]
    async fn pictures_arrive_several_at_a_time_and_the_cache_answers_next_time() {
        let recent: RefCell<Recent> = RefCell::new(Recent::new(1_000));
        let seen = Rc::new(Seen::default());
        let fetch = |p: Picture| -> LocalBoxFuture<'static, Option<String>> {
            let seen = Rc::clone(&seen);
            Box::pin(async move {
                seen.calls.set(seen.calls.get() + 1);
                seen.running.set(seen.running.get() + 1);
                seen.most.set(seen.most.get().max(seen.running.get()));
                tokio::task::yield_now().await;
                seen.running.set(seen.running.get() - 1);
                Some(format!("uri-{}", p.attachment_id))
            })
        };
        let wanted: Vec<Picture> = (0..10).map(picture).collect();
        let found = gather(&recent, 1, wanted.clone(), &fetch).await;
        assert_eq!(found.len(), 10);
        assert_eq!(seen.most.get(), FETCHES, "a few at once, never one by one");
        assert_eq!(seen.calls.get(), 10);
        let again = gather(&recent, 1, wanted, &fetch).await;
        assert_eq!(again.len(), 10);
        assert_eq!(seen.calls.get(), 10, "the second opening fetched nothing");
    }

    #[tokio::test]
    async fn a_picture_that_would_not_come_is_left_out_and_asked_for_again() {
        let recent: RefCell<Recent> = RefCell::new(Recent::new(1_000));
        let seen = Rc::new(Seen::default());
        let fetch = |_: Picture| -> LocalBoxFuture<'static, Option<String>> {
            let seen = Rc::clone(&seen);
            Box::pin(async move {
                seen.calls.set(seen.calls.get() + 1);
                None
            })
        };
        assert!(
            gather(&recent, 1, vec![picture(1)], &fetch)
                .await
                .is_empty()
        );
        assert!(
            gather(&recent, 1, vec![picture(1)], &fetch)
                .await
                .is_empty()
        );
        assert_eq!(seen.calls.get(), 2);
    }
}
