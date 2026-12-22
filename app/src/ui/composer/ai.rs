//! Ask for a suggestion, review it, then replace the held words.

use super::*;
use mailrs_client::assistant::{self, reading::Reader};
use mailrs_client::settings::Feature;
use std::sync::Arc;

impl Composer {
    pub(super) fn wire_ai(self: &Rc<Self>, header: &adw::HeaderBar) {
        let menu = gio::Menu::new();
        let group = gio::SimpleActionGroup::new();
        for (key, label, request) in [
            (
                "write",
                gettext("Write a Message…"),
                gettext("Write a message based on these notes:"),
            ),
            (
                "improve",
                gettext("Improve Writing…"),
                gettext("Improve clarity and tone while keeping the meaning."),
            ),
            (
                "correct",
                gettext("Correct Spelling and Grammar…"),
                gettext("Correct spelling and grammar without changing the meaning."),
            ),
            (
                "translate",
                gettext("Translate…"),
                gettext("Translate into the language chosen in AI preferences."),
            ),
            (
                "reply",
                gettext("Suggest a Reply…"),
                gettext(
                    "Suggest a reply to the correspondence. Do not invent facts or commitments.",
                ),
            ),
        ] {
            if key == "reply" && self.base.borrow().in_reply_to.is_none() {
                continue;
            }
            let action = gio::SimpleAction::new(key, None);
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(c) = weak.upgrade() {
                    c.ai_dialog(key, &request);
                }
            });
            group.add_action(&action);
            menu.append(Some(&label), Some(&format!("writing.{key}")));
        }
        self.window.insert_action_group("writing", Some(&group));
        let button = gtk::MenuButton::builder()
            .icon_name("penguin-mail-sparkle-symbolic")
            .tooltip_text(gettext("Write with AI"))
            .menu_model(&menu)
            .build();
        button.set_visible(assistant::offers_summary(&(self.ai)()));
        name(&button, &gettext("Write with AI"));
        super::super::name_menu_items_of(&button);
        header.pack_start(&button);
    }

    fn ai_dialog(self: &Rc<Self>, action: &'static str, request: &str) {
        if self.locked.get() || self.handed.get() || self.work.is_busy() {
            return;
        }
        let ai = (self.ai)();
        let config = match assistant::model_for(&ai, writing_feature(action)) {
            Ok(config) => config,
            Err(error) => return self.toast(&error),
        };
        let held = match self.editor.hold_writing(
            &self.signature.borrow(),
            self.base.borrow().signature_separator,
        ) {
            Ok(held) => Rc::new(held),
            Err(error) => return self.toast(&error),
        };
        let original_text = held.text.clone();
        let revision = self.edits.get();
        let dialog = adw::Dialog::builder()
            .title(gettext("Write with AI"))
            .content_width(660)
            .content_height(620)
            .build();
        let layout = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        layout.add_top_bar(&header);
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_start(18)
            .margin_end(18)
            .margin_top(12)
            .margin_bottom(18)
            .build();
        let disclosure = gtk::Label::builder().wrap(true).xalign(0.0)
            .label(format!("{}\n{}", mailrs_client::translation::goes_to(&config), gettext("Review the suggestion before applying it. It replaces the selected text, or the body above the signature. Formatting in that part is replaced. Only Suggest a Reply can read the conversation and its attachments."))).build();
        content.append(&disclosure);
        let instruction = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .height_request(90)
            .build();
        let request = if action == "write" {
            format!("{request}\n")
        } else {
            request.to_owned()
        };
        instruction.buffer().set_text(&request);
        instruction
            .buffer()
            .place_cursor(&instruction.buffer().end_iter());
        name(&instruction, &gettext("Writing Instructions"));
        content.append(
            &gtk::ScrolledWindow::builder()
                .child(&instruction)
                .min_content_height(90)
                .has_frame(true)
                .build(),
        );
        let generate = gtk::Button::with_label(&gettext("Generate Suggestion"));
        let stop = gtk::Button::with_label(&gettext("Stop"));
        stop.set_sensitive(false);
        let apply = gtk::Button::with_label(&gettext("Apply to Draft"));
        apply.add_css_class("suggested-action");
        apply.set_sensitive(false);
        generate.set_icon_name("penguin-mail-sparkle-symbolic");
        generate.set_tooltip_text(Some(&gettext("Generate Suggestion")));
        name(&generate, &gettext("Generate Suggestion"));
        stop.set_icon_name("media-playback-stop-symbolic");
        stop.set_tooltip_text(Some(&gettext("Stop")));
        name(&stop, &gettext("Stop"));
        header.pack_start(&generate);
        header.pack_start(&stop);
        header.pack_end(&apply);
        let status = gtk::Label::builder().wrap(true).xalign(0.0).build();
        content.append(&status);
        let preview = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .vexpand(true)
            .build();
        name(&preview, &gettext("Suggested Text"));
        content.append(
            &gtk::ScrolledWindow::builder()
                .child(&preview)
                .has_frame(true)
                .vexpand(true)
                .build(),
        );
        layout.set_content(Some(&content));
        dialog.set_child(Some(&layout));
        dialog.set_focus(Some(&instruction));
        let cancel: Rc<RefCell<Option<async_channel::Sender<()>>>> = Rc::default();
        let active = Rc::new(Cell::new(true));
        let cancel_stop = Rc::clone(&cancel);
        stop.connect_clicked(move |_| {
            if let Some(stop) = cancel_stop.borrow().as_ref() {
                let _ = stop.try_send(());
            }
        });
        let weak = Rc::downgrade(self);
        let held_close = Rc::clone(&held);
        let active_close = Rc::clone(&active);
        let cancel_close = Rc::clone(&cancel);
        dialog.connect_closed(move |dialog| {
            dialog.set_child(None::<&gtk::Widget>);
            active_close.set(false);
            if let Some(stop) = cancel_close.borrow_mut().take() {
                let _ = stop.try_send(());
            }
            if let Some(c) = weak.upgrade() {
                c.editor.drop_link_owned(&held_close);
            }
        });
        let weak = Rc::downgrade(self);
        let dialog_apply = dialog.clone();
        let preview_apply = preview.clone();
        let status_apply = status.clone();
        apply.connect_clicked(move |_| {
            let Some(c) = weak.upgrade() else { return };
            if c.locked.get()
                || c.handed.get()
                || c.edits.get() != revision
                || !c.window.is_visible()
            {
                status_apply.set_label(&gettext(
                    "The draft changed. Close this dialog and try again.",
                ));
                return;
            }
            let buffer = preview_apply.buffer();
            let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
            if let Some(problem) = apply_problem(&text, c.editor.writing_unchanged(&held)) {
                status_apply.set_label(&problem);
                return;
            }
            if c.editor.apply_writing(&held, &text) {
                c.touch();
                dialog_apply.close();
                c.body.grab_focus();
            }
        });
        let weak = Rc::downgrade(self);
        generate.connect_clicked(move |generate| {
            let Some(c) = weak.upgrade() else { return };
            if cancel.borrow().is_some() {
                return;
            }
            let buf = instruction.buffer();
            let request = buf
                .text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string();
            if request.trim().is_empty() {
                return;
            }
            let Some(draft) = c.collect() else { return };
            let text = original_text.clone();
            let ai = ai.clone();
            generate.set_sensitive(false);
            apply.set_sensitive(false);
            stop.set_sensitive(true);
            preview.set_editable(false);
            status.set_label(&gettext("Generating suggestion…"));
            let (stop_loading, stopped) = async_channel::bounded(1);
            *cancel.borrow_mut() = Some(stop_loading);
            let (generate, apply, stop, preview, status, cancel, active) = (
                generate.clone(),
                apply.clone(),
                stop.clone(),
                preview.clone(),
                status.clone(),
                Rc::clone(&cancel),
                Rc::clone(&active),
            );
            glib::spawn_future_local(async move {
                let loaded = futures::future::select(
                    Box::pin(async {
                        if needs_correspondence(action) {
                            c.reply_reader(&draft, &ai).await
                        } else {
                            Ok(None)
                        }
                    }),
                    Box::pin(stopped.recv()),
                )
                .await;
                let result = match loaded {
                    futures::future::Either::Left((Ok(reader), _)) if active.get() => {
                        match assistant::writing::question(
                            &ai,
                            writing_feature(action),
                            &request,
                            &text,
                            &draft.subject,
                            needs_correspondence(action)
                                .then_some(draft.quoted.as_deref())
                                .flatten(),
                            reader,
                        ) {
                            Ok(question) => {
                                *cancel.borrow_mut() = Some(question.stop.clone());
                                c.core.call(question.answer).await
                            }
                            Err(error) => Err(anyhow::Error::msg(error)),
                        }
                    }
                    futures::future::Either::Left((Err(error), _)) => Err(error),
                    _ => Ok(String::new()),
                };
                if !active.get() {
                    return;
                }
                cancel.borrow_mut().take();
                generate.set_sensitive(true);
                stop.set_sensitive(false);
                preview.set_editable(true);
                match result {
                    Ok(text) if !text.trim().is_empty() => {
                        preview.buffer().set_text(&text);
                        apply.set_sensitive(true);
                        status.set_label(&gettext(
                            "Review and edit the suggestion, then apply it to the draft.",
                        ));
                    }
                    Err(error) => status.set_label(&with_reason(
                        &gettext("Could not generate a suggestion: {reason}"),
                        &error,
                        &[],
                    )),
                    _ => status.set_label(&gettext("No suggestion was applied.")),
                }
            });
        });
        dialog.present(Some(&self.window));
    }

    async fn reply_reader(
        &self,
        draft: &Draft,
        ai: &mailrs_client::settings::AiSettings,
    ) -> anyhow::Result<Option<Reader>> {
        let Some(thread) = draft
            .thread_id
            .clone()
            .filter(|_| draft.in_reply_to.is_some())
        else {
            return Ok(None);
        };
        let sync = self
            .core
            .account(draft.account_id)
            .ok_or_else(|| anyhow::anyhow!(gettext("That account is not connected.")))?;
        let (s, id) = (Arc::clone(&sync), thread.clone());
        self.core
            .call(async move { s.ensure_thread(&id).await })
            .await?;
        let account = draft.account_id;
        let messages = self
            .core
            .read(move |db| mailrs_store::messages::thread_messages(db, account, &thread))
            .await?;
        if messages.is_empty() {
            anyhow::bail!(gettext("The original conversation is no longer available."));
        }
        Ok(Some(
            Reader::lazy(messages, sync).with_files(ai.image_attachments, ai.file_attachments),
        ))
    }
}

fn writing_feature(action: &str) -> Feature {
    if action == "translate" {
        Feature::Translation
    } else {
        Feature::Assistant
    }
}

fn needs_correspondence(action: &str) -> bool {
    action == "reply"
}

fn apply_problem(text: &str, unchanged: bool) -> Option<String> {
    if text.trim().is_empty() {
        Some(gettext("No suggestion was applied."))
    } else if !unchanged {
        Some(gettext(
            "The draft changed. Close this dialog and try again.",
        ))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_reply_requests_correspondence() {
        for action in ["write", "improve", "correct", "translate"] {
            assert!(!needs_correspondence(action));
        }
        assert!(needs_correspondence("reply"));
        assert_eq!(writing_feature("translate"), Feature::Translation);
        for action in ["write", "improve", "correct", "reply"] {
            assert_eq!(writing_feature(action), Feature::Assistant);
        }
    }

    #[test]
    fn applying_empty_or_stale_text_explains_why() {
        assert!(apply_problem(" \n", true).is_some());
        assert!(apply_problem("Suggested text", false).is_some());
        assert!(apply_problem("Suggested text", true).is_none());
    }
}
