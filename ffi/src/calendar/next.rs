//! The next-event card for Swift: the owner reads the shown calendars of
//! every account through the calendar run's rule (`NextCard`), keeps the
//! latest card and says `NextEventChanged` when it differs. A tick each
//! minute, a pass of the keeper that changed the copy and a change to which
//! calendars show or what color they are read it again.

use std::rc::{Rc, Weak};
#[cfg(feature = "fake")]
use std::sync::Arc;

use mailrs_client::calendar::core_calendar::CoreCalendar;
use mailrs_client::calendar::next::{self, NextUp};
use mailrs_client::calendar::run::{Answer, Card, CardRead, NextCard, Work};
use mailrs_client::sending::Clock;
use mailrs_domain::EpochMillis;

use super::records::EventSpotData;
use crate::events::EngineEvent;
use crate::listing::OwnerClock;
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// What the card says: the two lines, the event's color and the event, to
/// show on a click.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NextEventData {
    pub spot: EventSpotData,
    /// "Next · in 20 min", or "Now · until 10:30".
    pub when: String,
    /// "Sprint planning · 10:00".
    pub what: String,
    /// `#rrggbb`.
    pub color: String,
    /// Both lines, as a screen reader says them.
    pub spoken: String,
}

/// The card as the owner holds it.
pub(crate) struct OwnedNext {
    card: Rc<NextCard>,
    latest: std::cell::RefCell<Option<NextEventData>>,
    /// How many reads have been drawn, for a test that waits for one.
    shown: std::cell::Cell<u64>,
    #[cfg(feature = "fake")]
    hold: std::cell::RefCell<Option<Arc<dyn super::CalendarHold>>>,
}

struct Port(Weak<Owned>);

impl Card for Port {
    fn now(&self) -> EpochMillis {
        mailrs_sync::now_millis()
    }

    fn read(&self, from: EpochMillis, to: EpochMillis) -> Answer<'_, Result<CardRead, String>> {
        let Some(owned) = self.0.upgrade() else {
            return Box::pin(async { Err("the owner closed".to_string()) });
        };
        let read = CoreCalendar(Rc::clone(&owned.core)).next_read(from, to);
        #[cfg(feature = "fake")]
        {
            let hold = owned
                .next
                .borrow()
                .as_ref()
                .and_then(|n| n.hold.borrow().clone());
            if let Some(hold) = hold {
                return Box::pin(async move {
                    let answer = read.await;
                    if let Some(wait) = hold.answering("read") {
                        wait.await;
                    }
                    answer
                });
            }
        }
        read
    }

    fn show(&self, next: Option<(NextUp, String)>) {
        let Some(owned) = self.0.upgrade() else {
            return;
        };
        let data = next.map(|(up, color)| {
            let words = next::words(&up, mailrs_sync::now_millis(), &chrono::Local);
            NextEventData {
                spot: EventSpotData::of(up.occurrence()),
                spoken: next::spoken(&words),
                when: words.when,
                what: words.what,
                color,
            }
        });
        let changed = {
            let state = owned.next.borrow();
            let Some(state) = state.as_ref() else { return };
            state.shown.set(state.shown.get() + 1);
            state.latest.replace(data.clone()) != data
        };
        if changed {
            owned.listener.changed(EngineEvent::NextEventChanged);
        }
    }

    fn spawn(&self, work: Work) {
        if let Some(owned) = self.0.upgrade() {
            owned.tasks.spawner().spawn(work);
        }
    }
}

impl Owned {
    /// Starts the card: a read now, then one each minute.
    pub(crate) fn start_next_event(self: &Rc<Self>) {
        let card = Rc::new(NextCard::new(Rc::new(Port(Rc::downgrade(self)))));
        *self.next.borrow_mut() = Some(OwnedNext {
            card,
            latest: std::cell::RefCell::default(),
            shown: std::cell::Cell::new(0),
            #[cfg(feature = "fake")]
            hold: std::cell::RefCell::default(),
        });
        self.refresh_next_event();
        let clock = OwnerClock {
            core: Rc::clone(&self.core),
            tasks: self.tasks.spawner(),
        };
        let weak = Rc::downgrade(self);
        self.tasks.spawner().spawn(Box::pin(async move {
            loop {
                clock.sleep(std::time::Duration::from_secs(60)).await;
                let Some(owned) = weak.upgrade() else { return };
                owned.refresh_next_event();
            }
        }));
    }

    /// Reads the next event again.
    pub(crate) fn refresh_next_event(&self) {
        let card = self.next.borrow().as_ref().map(|n| Rc::clone(&n.card));
        if let Some(card) = card {
            card.refresh();
        }
    }
}

impl Owned {
    /// The card as it stands.
    pub(crate) fn next_card(&self) -> Option<NextEventData> {
        self.next
            .borrow()
            .as_ref()
            .and_then(|n| n.latest.borrow().clone())
    }
}

#[uniffi::export]
impl PenguinMail {
    /// The card as it stands: none while no event is under way or due
    /// within three hours today.
    pub async fn next_event(&self) -> Result<Option<NextEventData>, FfiError> {
        self.run(|owned| {
            Box::pin(async move {
                owned.next_card()
            })
        })
        .await
    }
}

#[cfg(feature = "fake")]
impl PenguinMail {
    /// A read now, waited for until it was drawn (or dropped as old).
    pub async fn next_event_tick_for_tests(&self) {
        let before = self
            .run(|owned| {
                Box::pin(async move {
                    let before = owned.next.borrow().as_ref().map_or(0, |n| n.shown.get());
                    owned.refresh_next_event();
                    before
                })
            })
            .await
            .unwrap_or(0);
        for _ in 0..100 {
            let now = self
                .run(|owned| {
                    Box::pin(
                        async move { owned.next.borrow().as_ref().map_or(0, |n| n.shown.get()) },
                    )
                })
                .await
                .unwrap_or(0);
            if now > before {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    /// Holds each read's answer until `hold` lets it go.
    pub async fn hold_next_event_for_tests(&self, hold: Arc<dyn super::CalendarHold>) {
        let _ = self
            .run(move |owned| {
                Box::pin(async move {
                    if let Some(state) = owned.next.borrow().as_ref() {
                        state.hold.replace(Some(hold));
                    }
                })
            })
            .await;
    }

    /// Reads now without waiting, for a test that holds the answer.
    pub async fn refresh_next_event_for_tests(&self) {
        let _ = self
            .run(|owned| Box::pin(async move { owned.refresh_next_event() }))
            .await;
    }
}
