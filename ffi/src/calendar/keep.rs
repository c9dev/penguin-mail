//! The calendar copy kept fresh by the owner: the keeper of `client`
//! ticks on the owner's own clock, and what a pass finds reaches Swift as
//! `CalendarChanged` and the open conversations as a look for their event.

use std::rc::{Rc, Weak};
use std::sync::Arc;

use mailrs_client::calendar::keeper::{Changed, CoreSource, Hears, Keeper, TICK};
use mailrs_client::sending::Clock;

use crate::PenguinMail;
use crate::events::{EngineEvent, EngineListener};
use crate::listing::OwnerClock;
use crate::owner::Owned;

/// The owner's side of the keeper. It holds the owner weakly, since the
/// owner keeps the keeper.
struct OwnerEars {
    owned: Weak<Owned>,
    listener: Arc<dyn EngineListener>,
}

impl Hears for OwnerEars {
    fn refreshed(&self, changed: Changed) {
        if changed.reload || changed.next_event {
            self.listener.changed(EngineEvent::CalendarChanged);
            if let Some(owned) = self.owned.upgrade() {
                owned.refresh_next_event();
                owned.check_reminders();
            }
        }
        if changed.reload
            && let Some(owned) = self.owned.upgrade()
        {
            owned.reload_calendars();
            owned.spaces_changed();
        }
        // An invitation open in a conversation looks for its event again.
        if changed.threads
            && let Some(owned) = self.owned.upgrade()
        {
            for thread in owned.open_threads() {
                thread.calendar_read();
            }
        }
        for turned_down in changed.turned_down {
            tracing::info!(event = %turned_down.event, "a calendar change was turned down");
            if let Some(owned) = self.owned.upgrade() {
                super::changes::turned_down(&owned, turned_down);
            }
        }
    }

    fn ended(&self, ok: bool) {
        let Some(owned) = self.owned.upgrade() else {
            return;
        };
        owned.calendar_sync_failed.set(!ok);
        if ok {
            owned
                .calendar_last_synced
                .set(Some(chrono::Local::now().time()));
        }
        owned.calendars_bar();
    }

    fn offline(&self) {
        if let Some(owned) = self.owned.upgrade() {
            owned.calendars_bar();
        }
    }

    fn no_accounts(&self) {}

    fn api_off(&self, service: String, enable_url: String) {
        tracing::warn!(%service, %enable_url, "the calendar API is switched off");
        if let Some(listener) = self
            .owned
            .upgrade()
            .and_then(|owned| owned.calendar_changes.listener())
        {
            listener.api_off(crate::thread::ApiOffData {
                service,
                enable_url,
            });
        }
    }
}

impl Owned {
    /// Starts the calendar keeper: a pass now and one every 15 seconds,
    /// on the owner's tasks.
    pub(crate) fn start_calendars(self: &Rc<Self>) {
        let keeper = Rc::new(Keeper::new(
            Rc::new(CoreSource(Rc::clone(&self.core))),
            Rc::new(OwnerEars {
                owned: Rc::downgrade(self),
                listener: Arc::clone(&self.listener),
            }),
        ));
        *self.keeper.borrow_mut() = Some(Rc::clone(&keeper));
        self.start_next_event();
        self.start_reminders();
        let clock = OwnerClock {
            core: Rc::clone(&self.core),
            tasks: self.tasks.spawner(),
        };
        self.tasks.spawner().spawn(Box::pin(async move {
            loop {
                keeper.tick().await;
                clock.sleep(TICK).await;
            }
        }));
    }

    /// The keeper, once the owner started it.
    pub(crate) fn calendar_keeper(&self) -> Option<Rc<Keeper>> {
        self.keeper.borrow().clone()
    }

    /// A pass now, on the owner's tasks: the network came back or the
    /// person pressed Refresh.
    pub(crate) fn calendars_now(&self) {
        let Some(keeper) = self.calendar_keeper() else {
            return;
        };
        self.tasks.spawner().spawn(Box::pin(async move {
            keeper.tick().await;
        }));
    }

    /// Says the calendar copy changed under a window that reads it: an
    /// answer, an Add to Calendar, a Remove.
    pub(crate) fn calendar_changed(&self) {
        self.listener.changed(EngineEvent::CalendarChanged);
        self.refresh_next_event();
        self.reload_calendars();
        self.spaces_changed();
    }

    /// Says each open calendar's header again, as after the network came or
    /// went or a pass ended.
    pub(crate) fn calendars_bar(&self) {
        let open: Vec<_> = self.calendars_open.borrow().values().cloned().collect();
        for calendar in open {
            calendar.show_bar();
        }
    }

    /// Reads again what each open calendar shows, as after the copy changed.
    pub(crate) fn reload_calendars(&self) {
        let open: Vec<_> = self.calendars_open.borrow().values().cloned().collect();
        for calendar in open {
            calendar.refresh();
        }
    }
}

#[uniffi::export]
impl PenguinMail {
    /// Reads the calendars now rather than at the next tick, and sends the
    /// changes waiting to go. The copy reads an account only when its
    /// minute is up, as a tick does. The answer comes when the pass ended,
    /// whatever it found, so a Refresh button can turn while it runs.
    pub async fn refresh_calendars(&self) {
        let _ = self
            .run(|owned| {
                let keeper = owned.calendar_keeper();
                Box::pin(async move {
                    if let Some(keeper) = keeper {
                        keeper.tick().await;
                    }
                })
            })
            .await;
    }
}

#[cfg(feature = "fake")]
impl PenguinMail {
    /// One pass now, waited for: whether the copy was read.
    pub async fn calendar_tick_for_tests(&self) -> bool {
        self.run(|owned| {
            let keeper = owned.calendar_keeper();
            Box::pin(async move {
                match keeper {
                    Some(keeper) => keeper.tick().await,
                    None => false,
                }
            })
        })
        .await
        .unwrap_or(false)
    }
}
