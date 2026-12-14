//! How `ffi` reaches GTK's main thread when the app hosts the core.

use futures::future::LocalBoxFuture;
use gtk::glib;
use mailrs_ffi::Spawner;

/// Runs work handed over from any thread as a local future on GLib's
/// default main context, the one GTK's main loop runs.
pub(crate) struct GlibSpawner;

impl Spawner for GlibSpawner {
    fn spawn(&self, work: Box<dyn FnOnce() -> LocalBoxFuture<'static, ()> + Send>) {
        let context = glib::MainContext::default();
        // `invoke` runs the closure on the thread that owns the context,
        // at once when that is this one, where the future may be local.
        context.clone().invoke(move || {
            context.spawn_local(work());
        });
    }
}

#[cfg(test)]
pub(crate) mod checks {
    use std::sync::Arc;

    use futures::FutureExt;
    use gtk::glib;
    use mailrs_ffi::Spawner;

    use super::GlibSpawner;

    /// Run from the one GTK test, on the thread that owns the default
    /// context.
    pub(crate) fn run() {
        the_glib_spawner_runs_work_on_the_default_context();
    }

    fn the_glib_spawner_runs_work_on_the_default_context() {
        let main = std::thread::current().id();
        let (ran, heard) = async_channel::bounded(1);
        let spawner: Arc<dyn Spawner> = Arc::new(GlibSpawner);
        let handing = std::thread::spawn(move || {
            spawner.spawn(Box::new(move || {
                async move {
                    // Yields once, so the future runs on as a local task
                    // of the context rather than inside `invoke` alone.
                    glib::timeout_future(std::time::Duration::ZERO).await;
                    let _ = ran.send(std::thread::current().id()).await;
                }
                .boxed_local()
            }));
        });
        handing.join().expect("the handing thread ends");
        let on = glib::MainContext::default()
            .block_on(heard.recv())
            .expect("the work ran");
        assert_eq!(on, main, "the work runs on the context's own thread");
    }
}
