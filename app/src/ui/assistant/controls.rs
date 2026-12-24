//! Model selection and tool sources for the current assistant pane.

use super::AssistantPane;
use adw::prelude::*;
use futures::FutureExt;
use gtk::glib;
use mailrs_client::assistant::models;
use mailrs_client::assistant::words;
use mailrs_client::settings::{AiProvider, Change, Choice};
use mailrs_domain::translate::gettext;
use std::rc::Rc;
use std::time::Instant;

pub(super) fn icon_button(icon: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(label)
        .css_classes(["flat", "circular"])
        .build();
    crate::ui::name(&button, label);
    button
}

pub(super) fn install(
    pane: &Rc<AssistantPane>,
    header: &adw::HeaderBar,
    setup: Rc<dyn Fn()>,
    change: Rc<dyn Fn(Change)>,
) {
    let model_popover = gtk::Popover::new();
    model_popover.add_css_class("assistant-model-popover");
    pane.model.set_popover(Some(&model_popover));
    let weak = Rc::downgrade(pane);
    let setup_models = Rc::clone(&setup);
    model_popover.connect_show(move |popover| {
        if let Some(pane) = weak.upgrade() {
            models(&pane, popover, Rc::clone(&setup_models), Rc::clone(&change));
        }
    });

    let tools = gtk::MenuButton::builder()
        .icon_name("preferences-system-symbolic")
        .tooltip_text(gettext("Tools"))
        .css_classes(["flat", "circular"])
        .build();
    crate::ui::name(&tools, &gettext("Tools"));
    header.pack_start(&tools);
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(8)
        .margin_end(8)
        .build();
    let popover = gtk::Popover::builder().child(&content).build();
    tools.set_popover(Some(&popover));
    let [mcp, skills] = words::tool_switches();
    for (is_mcp, label, description) in [
        (true, mcp.title, mcp.description),
        (false, skills.title, skills.description),
    ] {
        let words = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(3)
            .hexpand(true)
            .build();
        words.append(
            &gtk::Label::builder()
                .label(&label)
                .xalign(0.0)
                .css_classes(["heading"])
                .build(),
        );
        words.append(
            &gtk::Label::builder()
                .label(&description)
                .xalign(0.0)
                .wrap(true)
                .max_width_chars(30)
                .css_classes(["caption", "dim-label"])
                .build(),
        );
        let switch = gtk::Switch::builder()
            .active(true)
            .valign(gtk::Align::Center)
            .build();
        crate::ui::name(&switch, &label);
        crate::ui::describe(&switch, &label, &description);
        let row = gtk::Box::builder().spacing(12).build();
        row.append(&words);
        row.append(&switch);
        content.append(&row);
        let weak = Rc::downgrade(pane);
        switch.connect_active_notify(move |switch| {
            if let Some(pane) = weak.upgrade() {
                let enabled = if is_mcp { &pane.mcp } else { &pane.skills };
                enabled.set(switch.is_active());
            }
        });
    }
    content.append(
        &gtk::Label::builder()
            .label(words::tools_footer())
            .xalign(0.0)
            .wrap(true)
            .max_width_chars(30)
            .css_classes(["caption", "dim-label"])
            .build(),
    );
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let manage = gtk::Button::builder()
        .label(gettext("Manage in Preferences"))
        .css_classes(["flat"])
        .build();
    content.append(&manage);
    let popup = popover.downgrade();
    manage.connect_clicked(move |_| {
        if let Some(popup) = popup.upgrade() {
            popup.popdown();
        }
        setup();
    });
}

fn models(
    pane: &Rc<AssistantPane>,
    popover: &gtk::Popover,
    setup: Rc<dyn Fn()>,
    change: Rc<dyn Fn(Change)>,
) {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(8)
        .margin_end(8)
        .build();
    let search = gtk::SearchEntry::builder()
        .placeholder_text(models::search_name())
        .build();
    crate::ui::name(&search, &models::search_name());
    content.append(&search);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["assistant-model-list"])
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(
            pane.page
                .root()
                .and_downcast::<gtk::Window>()
                .map_or(360, |w| (w.height() - 180).clamp(120, 360)),
        )
        .min_content_width(240)
        .max_content_width(320)
        .propagate_natural_width(true)
        .build();
    content.append(&scroller);
    let manage = gtk::Button::builder()
        .label(gettext("Manage in Preferences"))
        .css_classes(["flat"])
        .build();
    content.append(&manage);
    popover.set_child(Some(&content));
    let popup = popover.downgrade();
    manage.connect_clicked(move |_| {
        if let Some(popup) = popup.upgrade() {
            popup.popdown();
        }
        setup();
    });
    let ai = (pane.settings)().ai;
    for provider in [ai.provider].into_iter().filter(|p| *p != AiProvider::Off) {
        let section = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .build();
        section.append(
            &gtk::Label::builder()
                .label(provider.label())
                .xalign(0.0)
                .css_classes(["caption-heading"])
                .margin_top(6)
                .build(),
        );
        let waiting = gtk::Label::builder()
            .label(models::waiting_note())
            .wrap(true)
            .max_width_chars(32)
            .xalign(0.0)
            .css_classes(["caption", "dim-label"])
            .build();
        section.append(&waiting);
        list.append(&section);
        let row = section.parent().and_downcast::<gtk::ListBoxRow>();
        if let Some(row) = &row {
            row.set_activatable(false);
            row.set_selectable(false);
        }
        let config = models::list_config(&ai, provider);
        let core = Rc::clone(&pane.core);
        let found = match config {
            Ok(config) => {
                let query = config.clone();
                pane.model_catalog
                    .borrow_mut()
                    .request(config, Instant::now(), move || {
                        async move {
                            core.call(async move { mailrs_ai::list_models(&query).await })
                                .await
                                .map_err(|e| e.to_string())
                        }
                        .boxed_local()
                    })
            }
            Err(problem) => async move { Err(problem) }.boxed_local().shared(),
        };
        let weak = Rc::downgrade(pane);
        let popup = popover.downgrade();
        let change = Rc::clone(&change);
        let selected = ai.clone();
        let search = search.downgrade();
        glib::spawn_future_local(async move {
            let found = found.await;
            if section.root().is_none() {
                return;
            }
            let menu = models::menu(&selected, provider, found);
            waiting.set_visible(false);
            if let Some((id, caption)) = menu.current()
                && let Some(pane) = weak.upgrade()
            {
                let now = (pane.settings)().ai;
                if now.provider == provider && now.model_on(provider) == id {
                    *pane.known_model.borrow_mut() = Some((provider, id, caption));
                    pane.refresh();
                }
            }
            for row in menu.rows {
                let label = row.caption.clone();
                let button = gtk::Button::builder()
                    .css_classes(["flat", "model-choice"])
                    .build();
                let line = gtk::Box::builder().spacing(6).build();
                let checked = gtk::Image::from_icon_name("object-select-symbolic");
                checked.set_accessible_role(gtk::AccessibleRole::Presentation);
                checked.set_opacity(if row.chosen { 1.0 } else { 0.0 });
                line.append(&checked);
                line.append(
                    &gtk::Label::builder()
                        .label(&label)
                        .xalign(0.0)
                        .wrap(true)
                        .wrap_mode(gtk::pango::WrapMode::WordChar)
                        .max_width_chars(30)
                        .build(),
                );
                button.set_child(Some(&line));
                crate::ui::name(&button, &format!("{label}, {}", provider.label()));
                if row.chosen {
                    button.add_css_class("model-current");
                    button.update_property(&[gtk::accessible::Property::Description(
                        &gettext("Current model"),
                    )]);
                }
                section.append(&button);
                if let Some(search) = search.upgrade() {
                    let shown_row = row.clone();
                    button.set_visible(models::matches(&row, &search.text()));
                    let shown = button.downgrade();
                    search.connect_search_changed(move |search| {
                        if let Some(button) = shown.upgrade() {
                            button.set_visible(models::matches(&shown_row, &search.text()));
                        }
                    });
                }
                let (weak, popup, change) = (weak.clone(), popup.clone(), Rc::clone(&change));
                button.connect_clicked(move |_| {
                    let Some(pane) = weak.upgrade() else { return };
                    let ai = (pane.settings)().ai;
                    if pane.running.get() || ai.provider != provider {
                        return;
                    }
                    if let Some(popup) = popup.upgrade() {
                        popup.popdown();
                    }
                    let Some(chosen) = models::choose(&ai, provider, &row.id, false) else {
                        return;
                    };
                    *pane.known_model.borrow_mut() =
                        Some((provider, row.id.clone(), row.caption.clone()));
                    change(chosen);
                    pane.refresh();
                });
            }
            if let Some(note) = menu.note {
                waiting.set_label(&note);
                waiting.set_visible(true);
            }
        });
    }
}
