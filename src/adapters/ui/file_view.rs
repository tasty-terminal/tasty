//! Files a popup or the tutorial shows, read off the window thread. The view draws the last value it received.
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tasty_utils::path::tasty_home;

/// A view that keeps drawing reads its files at most this often unless it asks for another interval.
const REREAD: Duration = Duration::from_millis(250);

struct Slot<T> {
    value: Option<Arc<T>>,
    reading: bool,
    started: Option<Instant>,
    interval: Duration,
}

/// Clones share one slot, so the view state can be copied between frames.
pub(in crate::adapters::ui) struct FileView<T>(Arc<Mutex<Slot<T>>>);

impl<T> Clone for FileView<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<T> Default for FileView<T> {
    fn default() -> Self {
        Self::every(REREAD)
    }
}

/// Ends a read even if `read` panicked, so the view can ask again.
struct Reading<T>(FileView<T>);
impl<T> Drop for Reading<T> {
    fn drop(&mut self) {
        self.0.slot().reading = false;
    }
}

impl<T: PartialEq + Send + Sync + 'static> FileView<T> {
    /// The value read last, or `None` until the first read ends. Starts another read when none is
    /// running and the last one started long enough ago; otherwise asks for a frame that will.
    /// `read` receives the data root, resolved here on the calling thread, and the previous value.
    pub(in crate::adapters::ui) fn latest(
        &self,
        ctx: &egui::Context,
        read: impl FnOnce(Option<&Path>, Option<&T>) -> T + Send + 'static,
    ) -> Option<Arc<T>> {
        #[cfg(test)]
        if !tests::ON_WORKER.get() {
            let value = Arc::new(read(tasty_home().as_deref(), self.slot().value.as_deref()));
            self.slot().value = Some(value.clone());
            return Some(value);
        }
        let mut slot = self.slot();
        let wait = slot.started.map_or(Duration::ZERO, |at| {
            slot.interval.saturating_sub(at.elapsed())
        });
        if slot.reading || !wait.is_zero() {
            ctx.request_repaint_after(if slot.reading { slot.interval } else { wait });
            return slot.value.clone();
        }
        slot.reading = true;
        slot.started = Some(Instant::now());
        let shown = slot.value.clone();
        drop(slot);
        let reading = Reading(self.clone());
        let ctx = ctx.clone();
        let previous = shown.clone();
        let home = tasty_home();
        if let Err(error) = std::thread::Builder::new()
            .name("view-files".into())
            .spawn(move || {
                tasty_utils::loop_thread::assert_may_wait("view file read");
                let value = read(home.as_deref(), previous.as_deref());
                let changed = previous.as_deref() != Some(&value);
                if changed {
                    reading.0.slot().value = Some(Arc::new(value));
                }
                drop(reading);
                if changed {
                    ctx.request_repaint();
                }
            })
        {
            tracing::warn!(%error, "view file read could not start");
        }
        shown
    }
}
impl<T> FileView<T> {
    /// Reads at most once per `interval`.
    pub(super) fn every(interval: Duration) -> Self {
        Self(Arc::new(Mutex::new(Slot {
            value: None,
            reading: false,
            started: None,
            interval,
        })))
    }

    /// The files were just written: the next frame reads them without waiting.
    pub(in crate::adapters::ui) fn reread(&self) {
        self.slot().started = None;
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Slot<T>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    thread_local! {
        /// Popup tests draw one frame and expect its files, so they read in place.
        pub(super) static ON_WORKER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn until(mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready() {
            assert!(Instant::now() < deadline, "the read did not finish");
            tasty_utils::time::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_stalled_read_leaves_the_popup_drawing_and_starts_no_second_read() {
        ON_WORKER.set(true);
        let ctx = egui::Context::default();
        let view = FileView::<u32>::default();
        let (release, held) = mpsc::channel::<()>();
        assert!(
            view.latest(&ctx, move |_, _| {
                held.recv().unwrap();
                1
            })
            .is_none()
        );
        for _ in 0..3 {
            view.reread();
            assert!(
                view.latest(&ctx, |_, _| panic!("a read is already running"))
                    .is_none()
            );
        }
        release.send(()).unwrap();
        until(|| !view.slot().reading);
        assert_eq!(view.slot().value.as_deref(), Some(&1));

        // `reread` was called while the first read ran, so the next frame reads at once.
        assert_eq!(
            view.latest(&ctx, |_, previous| previous.unwrap() + 1)
                .as_deref(),
            Some(&1)
        );
        until(|| view.slot().value.as_deref() == Some(&2));
        until(|| !view.slot().reading);

        // Without it the interval holds.
        assert_eq!(
            view.latest(&ctx, |_, _| panic!("read again too soon"))
                .as_deref(),
            Some(&2)
        );
    }

    #[test]
    fn a_view_with_its_own_interval_waits_that_long() {
        ON_WORKER.set(true);
        let ctx = egui::Context::default();
        let view = FileView::<u32>::every(Duration::from_secs(60));
        view.latest(&ctx, |_, _| 1);
        until(|| !view.slot().reading);
        view.slot().started = Some(Instant::now() - REREAD * 2);
        view.latest(&ctx, |_, _| panic!("read again too soon"));
        view.slot().started = Some(Instant::now() - Duration::from_secs(60));
        view.latest(&ctx, |_, _| 2);
        until(|| view.slot().value.as_deref() == Some(&2));
    }

    #[test]
    fn the_read_uses_the_data_root_of_the_window_thread() {
        ON_WORKER.set(true);
        let _home = tasty_test_support::IsolatedHome::new();
        let view = FileView::<Option<std::path::PathBuf>>::default();
        view.latest(&egui::Context::default(), |home, _| {
            home.map(Path::to_path_buf)
        });
        until(|| view.slot().value.is_some());
        assert_eq!(view.slot().value.as_deref(), Some(&tasty_home()));
    }
}
