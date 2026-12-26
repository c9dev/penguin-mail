//! Mail actions on their way to the server, as the window shows them: the
//! toast widget and its Undo. What the actions in flight are, and what the
//! toast says as they end, is `mailrs_client::press::in_flight`.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::glib;
use mailrs_domain::translate::gettext;
use mailrs_sync::{MailAction, Outcome, Recorded, Undone};

use super::MainWindow;
use mailrs_client::press::aftermath::Cause;
use mailrs_client::press::in_flight::{Retitle, TOAST_SECONDS, press_undo};
use mailrs_client::press::undo::{Run, Undo};
use mailrs_client::press::words;

pub(super) use mailrs_client::press::in_flight::InFlight;

/// The toast widget on screen for the actions [`InFlight`] holds a group
/// for.
#[derive(Default)]
pub(super) struct ToastOnScreen(RefCell<Option<adw::Toast>>);

impl MainWindow {
    /// Starts showing a recorded action: its toast at once, or the toast on
    /// screen counting it too, which then starts its time again. `message`
    /// words the toast in place of the count, and such a toast stands
    /// alone. An action with no words gets no toast, and the keyboard's
    /// Undo still reaches it.
    pub(super) fn announce(
        self: &Rc<Self>,
        action: &MailAction,
        count: usize,
        message: Option<String>,
    ) -> Rc<Run> {
        let (run, _) = self.in_flight.announce(action, count, message);
        self.show_toast();
        run
    }

    /// Shows `message` with an Undo for an action that has already run, as
    /// Mark All as Read on a folder does: `recorded` is the one entry the
    /// whole run went into.
    pub(super) fn announce_done(self: &Rc<Self>, message: String, recorded: Option<Recorded>) {
        let action = MailAction::Triage(mailrs_sync::TriageAction::MarkRead);
        let _ = self.announce(&action, 1, Some(message)).finish(recorded);
    }

    /// Takes the toast widget on screen down, if any. The borrow ends
    /// first: dismissing emits `dismissed`, whose handler borrows again.
    fn take_toast_down(&self) {
        let gone = self.toast_on_screen.0.borrow_mut().take();
        if let Some(gone) = gone {
            gone.dismiss();
        }
    }

    /// Puts up the toast for the group [`InFlight`] holds in place of the
    /// one on screen.
    fn show_toast(self: &Rc<Self>) {
        self.take_toast_down();
        let threading = self.settings_with(|s| s.threading);
        let Some((title, runs)) = self.in_flight.with_shown(|group| {
            let title = group
                .message
                .clone()
                .or_else(|| words::done(&group.action, group.count(), threading));
            (title, Rc::clone(&group.runs))
        }) else {
            return;
        };
        let Some(title) = title else {
            return;
        };
        // High, so the newest action's toast shows now instead of queueing
        // behind the last one.
        let toast = adw::Toast::builder()
            .title(super::toast_title(&title))
            .button_label(gettext("Undo"))
            .timeout(TOAST_SECONDS)
            .priority(adw::ToastPriority::High)
            .build();
        let weak = Rc::downgrade(self);
        toast.connect_button_clicked(move |_| {
            if let Some(win) = weak.upgrade() {
                win.undo_runs(&runs.borrow());
            }
        });
        let weak = Rc::downgrade(self);
        toast.connect_dismissed(move |gone| {
            let Some(win) = weak.upgrade() else { return };
            let mut shown = win.toast_on_screen.0.borrow_mut();
            if shown.as_ref().is_some_and(|toast| toast == gone) {
                shown.take();
                drop(shown);
                win.in_flight.take_down();
            }
        });
        self.toasts.add_toast(toast.clone());
        self.toast_on_screen.0.replace(Some(toast));
    }

    /// The action behind `run` ended. Its toast counts what it changed,
    /// or goes when the actions it speaks for changed nothing, and the
    /// action is undone now if Undo was pressed while it ran.
    pub(super) fn ran(self: &Rc<Self>, run: &Rc<Run>, outcome: &Outcome) {
        let ran = self.in_flight.ran(run, outcome);
        match ran.retitle {
            Retitle::Take => {
                self.in_flight.take_down();
                self.take_toast_down();
            }
            Retitle::Count { action, count } => {
                let threading = self.settings_with(|s| s.threading);
                if let (Some(title), Some(toast)) = (
                    words::done(&action, count, threading),
                    self.toast_on_screen.0.borrow().as_ref(),
                ) {
                    toast.set_title(&super::toast_title(&title));
                }
            }
            Retitle::Keep => {}
        }
        if let Some(recorded) = ran.undo_now {
            self.undo_recorded(vec![recorded]);
        }
    }

    /// The keyboard's Undo: the newest action, which waits for it to end
    /// when it still runs. False once it is undone or recorded nothing, and
    /// the top of the undo stack answers.
    pub(super) fn undo_newest(self: &Rc<Self>) -> bool {
        match self.in_flight.undo_newest() {
            Undo::Later => self.say_now(&gettext("Undo will run when this finishes")),
            Undo::Now(recorded) => self.undo_recorded(vec![recorded]),
            Undo::Nothing => return false,
        }
        true
    }

    /// The toast's Undo: each action it speaks for, newest first. One
    /// still running is undone when it ends.
    fn undo_runs(self: &Rc<Self>, runs: &[Rc<Run>]) {
        let pressed = press_undo(runs);
        if !pressed.now.is_empty() {
            self.undo_recorded(pressed.now);
        } else if pressed.later {
            self.say_now(&gettext("Undo will run when this finishes"));
        }
    }

    /// Reverses these actions in order and says how it went: the first
    /// failure, or what the last one took back.
    fn undo_recorded(self: &Rc<Self>, records: Vec<Recorded>) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let mut said: Option<Undone> = None;
            for recorded in records {
                let Some(undone) = this.core.undo_this(recorded).await else {
                    continue;
                };
                this.after_mail(Cause::Undid, &undone.outcome, None);
                let failed_before = said
                    .as_ref()
                    .is_some_and(|s| s.outcome.first_error().is_some());
                if !failed_before {
                    said = Some(undone);
                }
            }
            this.say_undone(said);
        });
    }

    /// The toast after an undo: what it took back, or why it could not.
    pub(super) fn say_undone(self: &Rc<Self>, undone: Option<Undone>) {
        self.say_now(&words::undone(undone.as_ref()));
    }

    /// A toast that shows at once, beside the action toasts that do.
    pub(super) fn say_now(&self, text: &str) {
        self.toasts.add_toast(
            adw::Toast::builder()
                .title(super::toast_title(text))
                .timeout(4)
                .priority(adw::ToastPriority::High)
                .build(),
        );
    }
}
