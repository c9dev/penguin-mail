//! Image paste shares the text view's action, including its menu and keyboard paths.
use super::*;

fn offers_image(texture: bool, mime_types: &[&str]) -> bool {
    texture || mime_types.iter().any(|mime| mime.starts_with("image/"))
}

fn image_cids(body: &RichBody) -> Vec<&str> {
    let mut cids = Vec::new();
    for span in body.blocks.iter().flat_map(|block| block.spans.iter()) {
        let Some(cid) = span
            .image
            .as_deref()
            .and_then(|src| src.strip_prefix("cid:"))
        else {
            continue;
        };
        if !cids.contains(&cid) {
            cids.push(cid);
        }
    }
    cids
}

fn referenced_parts(
    body: &RichBody,
    attachments: &[OutgoingAttachment],
) -> Vec<OutgoingAttachment> {
    image_cids(body)
        .into_iter()
        .filter_map(|cid| {
            attachments
                .iter()
                .find(|part| part.content_id.as_deref() == Some(cid))
                .cloned()
        })
        .collect()
}

fn pictures_resolved(body: &RichBody, attachments: &[OutgoingAttachment]) -> bool {
    body.blocks
        .iter()
        .flat_map(|block| block.spans.iter())
        .filter_map(|span| span.image.as_deref())
        .all(|src| {
            src.strip_prefix("cid:").is_some_and(|cid| {
                attachments
                    .iter()
                    .any(|part| part.content_id.as_deref() == Some(cid))
            })
        })
}

fn local_target(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    let windows_drive = target.len() >= 3
        && target.as_bytes()[0].is_ascii_alphabetic()
        && target.as_bytes()[1] == b':'
        && matches!(target.as_bytes()[2], b'/' | b'\\');
    lower.starts_with("file:")
        || target.starts_with('/')
        || target.starts_with("\\")
        || windows_drive
}

fn external_projection(body: &RichBody) -> RichBody {
    let mut projected = body.clone();
    for span in projected
        .blocks
        .iter_mut()
        .flat_map(|block| block.spans.iter_mut())
    {
        if span.link.as_deref().is_some_and(local_target) {
            span.link = None;
        }
        if span.image.as_deref().is_some_and(local_target) {
            span.image = Some(String::new());
        }
    }
    projected
}

fn merge_parts(
    attachments: &[OutgoingAttachment],
    parts: &[OutgoingAttachment],
) -> Option<(Vec<OutgoingAttachment>, Vec<OutgoingAttachment>)> {
    let mut available = Vec::new();
    let mut additions = Vec::new();
    for part in parts {
        let Some(cid) = part.content_id.as_deref() else {
            continue;
        };
        if let Some(held) = available
            .iter()
            .find(|held: &&OutgoingAttachment| held.content_id.as_deref() == Some(cid))
        {
            if held.data != part.data {
                return None;
            }
            continue;
        }
        if let Some(held) = attachments
            .iter()
            .find(|held| held.content_id.as_deref() == Some(cid))
        {
            if held.data != part.data {
                return None;
            }
            available.push(held.clone());
            continue;
        }
        available.push(part.clone());
        additions.push(part.clone());
    }
    Some((available, additions))
}

impl Composer {
    pub(super) fn copy_or_cut_structured(
        self: &Rc<Self>,
        view: &gtk::TextView,
        cut: bool,
        body: RichBody,
        exact: bool,
        publish: impl FnOnce(&gdk::ContentProvider) -> bool,
    ) {
        let buffer = view.buffer();
        let selected = buffer
            .selection_bounds()
            .map(|(start, end)| (start.offset(), end.offset()));
        let attachments = self.attachments.borrow();
        let parts = referenced_parts(&body, &attachments);
        let internal = exact && pictures_resolved(&body, &attachments);
        let mut external = external_projection(&body);
        let plain = external.to_plain_fragment();
        for span in external
            .blocks
            .iter_mut()
            .flat_map(|block| &mut block.spans)
        {
            if let Some(src) = &mut span.image
                && let Some(cid) = src.strip_prefix("cid:")
                && let Some(part) = parts
                    .iter()
                    .find(|part| part.content_id.as_deref() == Some(cid))
            {
                *src = mailrs_client::compose::with_parts_as_data(
                    src.clone(),
                    std::slice::from_ref(part),
                );
            }
        }
        let html = mailrs_client::sanitize::sanitize_html(&external.to_html(), None);
        drop(attachments);
        let mut providers = vec![
            gdk::ContentProvider::for_value(&plain.to_value()),
            gdk::ContentProvider::for_bytes(
                "text/html",
                &glib::Bytes::from_owned(html.into_bytes()),
            ),
        ];
        if internal {
            providers.push(gdk::ContentProvider::for_value(
                &ClipboardBody {
                    body: body.clone(),
                    parts,
                }
                .to_value(),
            ));
        }
        let provider = gdk::ContentProvider::new_union(&providers);
        if !publish(&provider) {
            self.toast(&gettext("Could not copy the selection"));
            return;
        }
        if !cut {
            return;
        }
        if !internal {
            self.toast(&gettext(
                "This selection cannot be cut without losing content.",
            ));
            return;
        }
        if !view.is_editable() || self.locked.get() {
            return;
        }
        let unchanged = buffer
            .selection_bounds()
            .map(|(start, end)| (start.offset(), end.offset()))
            == selected
            && self
                .editor
                .selected_body_with_tables()
                .is_some_and(|(current, exact_now)| exact_now && current == body);
        if unchanged {
            buffer.begin_user_action();
            buffer.delete_selection(true, true);
            buffer.end_user_action();
        } else {
            self.toast(&gettext(
                "This selection cannot be cut without losing content.",
            ));
        }
    }

    pub(super) fn paste_structured(self: &Rc<Self>, view: &gtk::TextView) -> bool {
        if self.editor.format() != ComposeFormat::Rich {
            return false;
        }
        let clipboard = view.clipboard();
        if !clipboard.is_local() {
            return false;
        }
        let Some(content) = clipboard.content() else {
            return false;
        };
        let held = content
            .value(ClipboardBody::static_type())
            .ok()
            .and_then(|value| value.get::<ClipboardBody>().ok());
        let Some(held) = held else {
            return false;
        };
        view.stop_signal_emission_by_name("paste-clipboard");
        if self.locked.get() || self.work.is_busy() || !view.is_editable() {
            return true;
        }
        let merged = {
            let attachments = self.attachments.borrow();
            merge_parts(&attachments, &held.parts)
        };
        let Some((parts, additions)) = merged else {
            self.toast(&gettext(
                "This selection cannot be pasted without losing content.",
            ));
            return true;
        };
        if !self.editor.paste_rich_fragment(&held.body, &parts) {
            self.toast(&gettext(
                "This selection cannot be pasted without losing content.",
            ));
            return true;
        }
        if !additions.is_empty() {
            self.attachments.borrow_mut().extend(additions);
            self.refresh_files();
        }
        self.touch();
        true
    }
}

impl Composer {
    pub(super) fn paste_image(self: &Rc<Self>, view: &gtk::TextView) -> bool {
        let clipboard = view.clipboard();
        let formats = clipboard.formats();
        let offered = formats.mime_types();
        if !offers_image(
            formats.contains_type(gdk::Texture::static_type()),
            &offered.iter().map(|mime| mime.as_str()).collect::<Vec<_>>(),
        ) {
            return false;
        }
        view.stop_signal_emission_by_name("paste-clipboard");
        if self.locked.get() || self.work.is_busy() || !view.is_editable() {
            return true;
        }
        let Some(ticket) = self.work.begin() else {
            return true;
        };
        self.show_busy(false, false);
        let buffer = view.buffer();
        let mark = buffer.create_mark(None, &buffer.iter_at_mark(&buffer.get_insert()), true);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let image = clipboard.read_texture_future().await;
            let at = buffer.iter_at_mark(&mark);
            buffer.delete_mark(&mark);
            let Some(c) = weak.upgrade() else { return };
            if !c.work.finish(ticket) || !c.window.is_visible() || c.locked.get() {
                return;
            }
            c.show_idle();
            match image {
                Ok(Some(texture)) => {
                    let png = texture.save_to_png_bytes();
                    buffer.place_cursor(&at);
                    c.add_inline_image(
                        "pasted-image.png".into(),
                        "",
                        "image/png".into(),
                        png.to_vec(),
                    );
                }
                _ => c.toast(&gettext("Could not paste the image")),
            }
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::offers_image;

    #[test]
    fn an_image_wins_over_its_text_fallback_and_plain_text_stays_text() {
        assert!(offers_image(true, &["text/plain"]));
        assert!(offers_image(false, &["image/tiff", "text/plain"]));
        assert!(offers_image(false, &["image/png"]));
        assert!(!offers_image(false, &["text/plain", "text/html"]));
        assert!(!offers_image(false, &["text/uri-list"]));
    }
}

#[cfg(test)]
pub(super) mod checks {
    use super::*;

    pub fn run() {
        let core = Core::open(true).expect("isolated demo core");
        let address = Address {
            name: Some("Writer".into()),
            email: "writer@example.com".into(),
        };
        let c = Composer::open(
            core,
            Writing {
                ai: Rc::new(Default::default),
                identities: vec![Identity {
                    suffixes: Default::default(),
                    account_id: 1,
                    account_email: address.email.clone(),
                    address: address.clone(),
                    signature: String::new(),
                    default: true,
                    masks: false,
                }],
                signature: String::new(),
                last_used: Vec::new(),
                dictionaries: Box::pin(async { Rc::new(spell::Dictionaries::load(&[], &[])) }),
                remember: Rc::new(|_| {}),
                check_attachments: false,
                autosave_drafts: Rc::new(|| false),
                compose_defaults: Rc::new(Default::default),
                sign_by_default: false,
                encrypt_when_possible: false,
            },
            Default::default(),
            Draft::new(1, address),
            ComposeFormat::Rich,
            |_, _, _| {},
        );
        let texture = gdk::MemoryTexture::new(
            1,
            1,
            gdk::MemoryFormat::R8g8b8a8,
            &glib::Bytes::from_static(&[0, 120, 255, 255]),
            4,
        );
        let clipboard = c.body.clipboard();
        let offer = gdk::ContentProvider::new_union(&[
            gdk::ContentProvider::for_value(&texture.upcast::<gdk::Texture>().to_value()),
            gdk::ContentProvider::for_value(&"image fallback".to_value()),
        ]);
        clipboard.set_content(Some(&offer)).unwrap();
        let context = glib::MainContext::default();
        for format in [ComposeFormat::Rich, ComposeFormat::Markdown] {
            c.editor.switch_format(format, &c.attachments.borrow());
            let before = c.attachments.borrow().len();
            c.body.emit_by_name::<()>("paste-clipboard", &[]);
            context.block_on(async {
                for _ in 0..100 {
                    if c.attachments.borrow().len() > before {
                        return;
                    }
                    glib::timeout_future(std::time::Duration::from_millis(10)).await;
                }
                panic!("image paste never arrived");
            });
            assert_eq!(c.attachments.borrow().len(), before + 1);
            let files = c.attachments.borrow();
            let file = files.last().unwrap();
            assert_eq!(file.mime_type, "image/png");
            assert!(file.content_id.is_some());
            assert!(
                c.editor
                    .html()
                    .contains(&format!("cid:{}", file.content_id.as_ref().unwrap()))
            );
            assert!(!c.editor.source().contains("image fallback"));
        }
        let mut file = c.attachments.borrow()[0].clone();
        file.content_id = None;
        file.filename = "preview.png".into();
        c.attachments.borrow_mut().push(file.clone());
        c.refresh_files();
        let row = c
            .files
            .last_child()
            .unwrap()
            .downcast::<gtk::Box>()
            .unwrap();
        let open = row
            .first_child()
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap();
        open.emit_clicked();
        context.block_on(async {
            for _ in 0..100 {
                if c.window.visible_dialog().is_some() {
                    return;
                }
                glib::timeout_future(std::time::Duration::from_millis(10)).await;
            }
            panic!("the attachment preview never opened");
        });
        let preview = c.window.visible_dialog().unwrap();
        assert_eq!(preview.title(), "preview.png");
        assert_eq!(c.attachments.borrow().last(), Some(&file));
        preview.close();
        let before = c.attachments.borrow().len();
        c.locked.set(true);
        c.body.emit_by_name::<()>("paste-clipboard", &[]);
        assert_eq!(c.attachments.borrow().len(), before);
        clipboard
            .set_content(None::<&gdk::ContentProvider>)
            .unwrap();
        c.closing.set(true);
        c.window.close();
    }
}
