//! Reconnecting every account after the computer slept or changed network.
//!
//! A suspend leaves each IMAP socket dead, and the network monitor's
//! availability flag often stays true across it, so nothing else tells the
//! app to sign in again. A network change and the system's wake signal
//! do. Both can fire several times in a row; one reset follows the burst.

use std::cell::Cell;
use std::future::Future;
use std::rc::Rc;
use std::time::Duration;

/// How long a burst of signals gathers before the reset runs.
pub const SETTLE: Duration = Duration::from_secs(3);

/// Lets one run through per burst.
#[derive(Default)]
pub struct Burst(Cell<bool>);

impl Burst {
    /// True for the first call after the last `release`.
    fn claim(&self) -> bool {
        !self.0.replace(true)
    }

    fn release(&self) {
        self.0.set(false);
    }
}

/// A signal arrived. The first of a burst waits `settle` with `sleep`,
/// then runs `reset`; the rest of the burst, arriving meanwhile, do
/// nothing. The next signal after the reset starts a burst of its own.
pub async fn stir<S: Future<Output = ()>>(
    burst: Rc<Burst>,
    settle: Duration,
    sleep: impl FnOnce(Duration) -> S,
    reset: impl FnOnce(),
) {
    if !burst.claim() {
        return;
    }
    sleep(settle).await;
    burst.release();
    reset();
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use futures::channel::oneshot;
    use futures::executor::LocalPool;
    use futures::task::LocalSpawnExt;

    use super::*;

    #[test]
    fn a_burst_of_signals_claims_the_reset_once() {
        let burst = Burst::default();
        assert!(burst.claim());
        assert!(!burst.claim());
        assert!(!burst.claim());
        burst.release();
        assert!(burst.claim());
    }

    #[test]
    fn a_burst_resets_once_and_the_next_burst_resets_again() {
        let mut pool = LocalPool::new();
        let spawn = pool.spawner();
        let burst = Rc::new(Burst::default());
        let resets = Rc::new(Cell::new(0));
        let (wake, woken) = oneshot::channel::<()>();
        let signal = |sleep: Option<oneshot::Receiver<()>>| {
            let (burst, resets) = (Rc::clone(&burst), Rc::clone(&resets));
            spawn
                .spawn_local(stir(
                    burst,
                    SETTLE,
                    move |_| async move {
                        if let Some(sleep) = sleep {
                            let _ = sleep.await;
                        }
                    },
                    move || resets.set(resets.get() + 1),
                ))
                .unwrap();
        };
        // Three signals inside one settle.
        signal(Some(woken));
        signal(None);
        signal(None);
        pool.run_until_stalled();
        assert_eq!(resets.get(), 0, "nothing runs before the burst settles");
        wake.send(()).unwrap();
        pool.run_until_stalled();
        assert_eq!(resets.get(), 1, "one reset for the burst");
        // The burst is over: a signal after it starts the next.
        signal(None);
        pool.run_until_stalled();
        assert_eq!(resets.get(), 2);
    }

    #[test]
    fn the_wait_is_the_settle_the_caller_gave() {
        let waited = Rc::new(Cell::new(Duration::ZERO));
        let mut pool = LocalPool::new();
        let seen = Rc::clone(&waited);
        pool.run_until(stir(
            Rc::default(),
            Duration::from_millis(40),
            move |time| async move { seen.set(time) },
            || {},
        ));
        assert_eq!(waited.get(), Duration::from_millis(40));
    }
}
