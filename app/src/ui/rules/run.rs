//! Run Rule Now and Run All Rules Now: a page in the Rules dialog that
//! picks a folder, shows what the rules would do to the mail stored there,
//! and runs them on one click. Cancel does nothing, and a run that
//! finished offers Undo.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;
use mailrs_client::rules::{describe_criteria, now, why_not_run};
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{Filter, MailSet};
use mailrs_sync::rules::run_now::{Progress, RunPlan};

use super::Rules;

/// What the page knows while it is open.
struct Run {
    /// The check now running or last finished. A newer check cancels it.
    progress: RefCell<Arc<Progress>>,
    plan: RefCell<Option<RunPlan>>,
    /// Counts the checks, so an answer that arrives after the folder
    /// changed again is dropped.
    generation: Cell<u32>,
    running: Cell<bool>,
}

impl Rules {
    /// The folders a run can look in: the Inbox, then the account's own
    /// labels or folders.
    fn places(&self) -> Vec<(String, MailSet)> {
        now::places(&self.labels)
    }

    /// The row menu's button, with Run Rule Now in it. When the rule
    /// cannot run, the item is off and the words say why.
    pub(super) fn run_menu(self: &Rc<Self>, filter: &Filter, gmail: bool) -> gtk::MenuButton {
        let item = gtk::Button::builder()
            .label(now::run_title(false))
            .css_classes(["flat"])
            .build();
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .build();
        body.append(&item);
        if let Some(reason) = why_not_run(filter, gmail) {
            item.set_sensitive(false);
            item.set_tooltip_text(Some(&reason));
            body.append(
                &gtk::Label::builder()
                    .label(&reason)
                    .wrap(true)
                    .max_width_chars(34)
                    .xalign(0.0)
                    .margin_start(12)
                    .margin_end(12)
                    .margin_bottom(6)
                    .css_classes(["caption"])
                    .build(),
            );
        }
        let popover = gtk::Popover::builder().child(&body).build();
        let menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(gettext("More"))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .popover(&popover)
            .build();
        crate::ui::name(
            &menu,
            &fill(
                &gettext("Options for the rule for {mail}"),
                &[("mail", &describe_criteria(&filter.criteria))],
            ),
        );
        let (weak, rule) = (Rc::downgrade(self), filter.clone());
        item.connect_clicked(move |_| {
            popover.popdown();
            if let Some(rules) = weak.upgrade() {
                rules.show_run(vec![rule.clone()], now::run_title(false));
            }
        });
        menu
    }

    /// Pushes the page that runs `rules`, in this order, over a folder.
    pub(super) fn show_run(self: &Rc<Self>, rules: Vec<Filter>, title: String) {
        let places = self.places();
        let folder = adw::ComboRow::builder()
            .title(gettext("Folder"))
            .model(&gtk::StringList::new(
                &places.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            ))
            .build();
        crate::ui::combo_value::widen_value(&folder);
        crate::ui::combo_value::searchable(&folder, &self.filing.no_match(), false);
        let chooser = adw::PreferencesGroup::new();
        chooser.add(&folder);
        let preview = adw::PreferencesGroup::builder()
            .title(now::plan_title())
            .build();
        let bar = gtk::ProgressBar::builder().visible(false).build();
        crate::ui::name(&bar, &title);
        let page = adw::PreferencesPage::new();
        page.add(&chooser);
        page.add(&preview);
        let go = gtk::Button::builder()
            .label(gettext("Run"))
            .css_classes(["suggested-action"])
            .sensitive(false)
            .build();
        let cancel = gtk::Button::builder().label(gettext("Cancel")).build();
        // Cancel is the way out, so no close button beside it.
        let header = adw::HeaderBar::builder()
            .show_back_button(false)
            .show_end_title_buttons(false)
            .build();
        header.pack_start(&cancel);
        header.pack_end(&go);
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&page));
        toolbar.add_bottom_bar(&bar);
        let shown = adw::NavigationPage::builder()
            .title(&title)
            .tag("run-rules")
            .child(&toolbar)
            .build();
        self.nav.push(&shown);

        let run = Rc::new(Run {
            progress: RefCell::new(Arc::default()),
            plan: RefCell::new(None),
            generation: Cell::new(0),
            running: Cell::new(false),
        });
        // Escape leaves the page too, and a check still going must not come
        // back to close whatever is open by then.
        shown.connect_hidden({
            let run = Rc::clone(&run);
            move |_| {
                run.progress.borrow().cancel.store(true, Ordering::Relaxed);
                run.generation.set(run.generation.get() + 1);
            }
        });
        let rows: Rc<RefCell<Vec<gtk::Widget>>> = Rc::default();
        let check = {
            let (this, run, rows, preview, go, folder) = (
                Rc::clone(self),
                Rc::clone(&run),
                Rc::clone(&rows),
                preview.clone(),
                go.clone(),
                folder.clone(),
            );
            Rc::new(move || {
                run.progress.borrow().cancel.store(true, Ordering::Relaxed);
                let progress: Arc<Progress> = Arc::default();
                *run.progress.borrow_mut() = Arc::clone(&progress);
                let generation = run.generation.get() + 1;
                run.generation.set(generation);
                run.plan.borrow_mut().take();
                go.set_sensitive(false);
                clear(&preview, &rows);
                let waiting = adw::ActionRow::builder()
                    .title(gettext("Checking…"))
                    .build();
                waiting.add_prefix(&adw::Spinner::new());
                preview.add(&waiting);
                rows.borrow_mut().push(waiting.upcast());
                let place = places[folder.selected() as usize].1.clone();
                let (this, run, rows, preview, go, rules) = (
                    Rc::clone(&this),
                    Rc::clone(&run),
                    Rc::clone(&rows),
                    preview.clone(),
                    go.clone(),
                    rules.clone(),
                );
                glib::spawn_future_local(async move {
                    let account_id = this.account.id;
                    let planned = this
                        .core
                        .plan_rules(account_id, rules, place, Arc::clone(&progress))
                        .await;
                    if run.generation.get() != generation {
                        return;
                    }
                    clear(&preview, &rows);
                    match planned {
                        Ok(plan) => {
                            show_plan(&this, &plan, &preview, &rows);
                            go.set_sensitive(plan.changes() > 0);
                            *run.plan.borrow_mut() = Some(plan);
                        }
                        Err(err) => {
                            this.toast(&now::check_failed(&err));
                            this.nav.pop();
                        }
                    }
                });
            })
        };
        {
            let check = Rc::clone(&check);
            folder.connect_selected_notify(move |_| check());
        }
        check();

        {
            let (weak, run) = (Rc::downgrade(self), Rc::clone(&run));
            cancel.connect_clicked(move |_| {
                run.progress.borrow().cancel.store(true, Ordering::Relaxed);
                // A run in flight stops between batches and then closes the
                // page; a check or an idle page closes at once.
                if let (Some(rules), false) = (weak.upgrade(), run.running.get()) {
                    run.generation.set(run.generation.get() + 1);
                    rules.nav.pop();
                }
            });
        }
        let (this, shown) = (Rc::clone(self), shown.downgrade());
        go.connect_clicked(move |go| {
            let Some(plan) = run.plan.borrow_mut().take() else {
                return;
            };
            go.set_sensitive(false);
            folder.set_sensitive(false);
            run.running.set(true);
            // Until it ends only Cancel leaves: the page closes itself then,
            // and its Undo needs the dialog.
            if let Some(shown) = shown.upgrade() {
                shown.set_can_pop(false);
            }
            this.dialog.set_can_close(false);
            let progress: Arc<Progress> = Arc::default();
            *run.progress.borrow_mut() = Arc::clone(&progress);
            bar.set_fraction(0.0);
            bar.set_visible(true);
            let ticking = bar.clone();
            let watched = Arc::clone(&progress);
            glib::timeout_add_local(Duration::from_millis(150), move || {
                let total = watched.total.load(Ordering::Relaxed).max(1);
                ticking.set_fraction(watched.done.load(Ordering::Relaxed) as f64 / total as f64);
                if ticking.is_visible() {
                    glib::ControlFlow::Continue
                } else {
                    glib::ControlFlow::Break
                }
            });
            let (this, bar) = (Rc::clone(&this), bar.clone());
            glib::spawn_future_local(async move {
                let done = this.core.apply_rules(plan, progress).await;
                bar.set_visible(false);
                this.dialog.set_can_close(true);
                this.nav.pop();
                this.ran(done);
            });
        });
    }

    /// Says what a run did, with Undo while there is something to take back.
    fn ran(self: &Rc<Self>, done: anyhow::Result<mailrs_sync::rules::run_now::RunDone>) {
        let done = match done {
            Ok(done) => done,
            Err(err) => return self.toast(&now::run_failed(&err)),
        };
        let said = now::ran(&done);
        if let Some(failed) = said.failed {
            self.toast(&failed);
        }
        let Some(changed) = said.changed else { return };
        let toast = crate::ui::toast(&changed);
        toast.set_button_label(Some(&gettext("Undo")));
        toast.set_timeout(15);
        let (weak, recorded) = (Rc::downgrade(self), done.recorded);
        toast.connect_button_clicked(move |_| {
            let Some(rules) = weak.upgrade() else { return };
            let recorded = recorded.clone();
            glib::spawn_future_local(async move {
                match rules.core.undo_rules(recorded).await {
                    Ok(undone) => rules.toast(&now::undone(&undone)),
                    Err(err) => rules.toast(&now::run_failed(&err)),
                }
            });
        });
        self.toasts.add_toast(toast);
    }
}

fn clear(group: &adw::PreferencesGroup, rows: &RefCell<Vec<gtk::Widget>>) {
    for row in rows.borrow_mut().drain(..) {
        group.remove(&row);
    }
}

/// One row per rule that would change mail, with how many messages, then
/// what was left out.
fn show_plan(
    rules: &Rules,
    plan: &RunPlan,
    group: &adw::PreferencesGroup,
    rows: &RefCell<Vec<gtk::Widget>>,
) {
    let add = |row: adw::ActionRow| {
        group.add(&row);
        rows.borrow_mut().push(row.upcast());
    };
    let view = now::plan_view(plan, |id| rules.label_name(id));
    for planned in view.rows {
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&planned.criteria))
            .subtitle(glib::markup_escape_text(&planned.action))
            .build();
        row.add_suffix(
            &gtk::Label::builder()
                .label(planned.count)
                .css_classes(["dim-label", "numeric"])
                .build(),
        );
        add(row);
    }
    for note in view.notes {
        add(adw::ActionRow::builder()
            .title(glib::markup_escape_text(&note))
            .build());
    }
}
