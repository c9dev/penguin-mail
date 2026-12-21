//! Ask for a suggestion, review it, then replace the held words.

use super::*;
use mailrs_client::assistant;
use mailrs_client::compose::writing;

impl Composer {
    pub(super) fn wire_ai(self: &Rc<Self>, header: &adw::HeaderBar) {
        let menu = gio::Menu::new();
        let group = gio::SimpleActionGroup::new();
        let replying = self.base.borrow().in_reply_to.is_some();
        for action in writing::Action::menu(replying) {
            let item = gio::SimpleAction::new(action.key(), None);
            let weak = Rc::downgrade(self);
            item.connect_activate(move |_, _| {
                if let Some(c) = weak.upgrade() {
                    c.ai_dialog(action);
                }
            });
            group.add_action(&item);
            menu.append(Some(&action.label()), Some(&format!("writing.{}", action.key())));
        }
        self.window.insert_action_group("writing", Some(&group));
        let button = gtk::MenuButton::builder()
            .icon_name("penguin-mail-sparkle-symbolic")
            .tooltip_text(writing::title())
            .menu_model(&menu)
            .build();
        button.set_visible(assistant::offers_summary(&(self.ai)()));
        name(&button, &writing::title());
        super::super::name_menu_items_of(&button);
        header.pack_start(&button);
    }

    fn ai_dialog(self: &Rc<Self>, action: writing::Action) {
        if self.locked.get() || self.handed.get() || self.work.is_busy() {
            return;
        }
        let ai = (self.ai)();
        let disclosure = match writing::disclosure(&ai, action) {
            Ok(disclosure) => disclosure,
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
            .title(writing::title())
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
        let disclosure = gtk::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .label(disclosure)
            .build();
        content.append(&disclosure);
        let instruction = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .height_request(90)
            .build();
        instruction.buffer().set_text(&action.request());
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
            if let Some(problem) =
                writing::apply_problem(&text, c.editor.writing_unchanged(&held))
            {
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
            status.set_label(&writing::generating());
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
                        if action.reads_conversation() {
                            let thread = draft.thread_id.clone().filter(|_| draft.in_reply_to.is_some());
                            writing::reply_reader(&c.core, draft.account_id, thread, &ai).await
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
                            action.feature(),
                            &request,
                            &text,
                            &draft.subject,
                            action
                                .reads_conversation()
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
                        status.set_label(&writing::ready());
                    }
                    Err(error) => status.set_label(&writing::failed(&format!("{error:#}"))),
                    _ => status.set_label(&writing::nothing()),
                }
            });
        });
        dialog.present(Some(&self.window));
    }
}
