//! The notice's latest view and a cached result (including "does not fit"),
//! redrawn by the present that first needs it.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};

use larp_overlay::{Notice, Theme};
use super::copy::{self, Output, Pool, Prepared};
use super::fit;
use crate::host::Host;

struct Slot {
    scene: Arc<Notice>,
    pool: Arc<Mutex<Pool>>,
    pending: Option<Arc<Job>>,
    drawn: Option<Drawn>,
}

struct Job {
    scene: Arc<Notice>,
    output: Output,
    pool: Arc<Mutex<Pool>>,
}

struct Drawn {
    job: Arc<Job>,
    panel: Option<Arc<Prepared>>,
}

static SLOT: Mutex<Option<Slot>> = Mutex::new(None);
static SHOWN: AtomicBool = AtomicBool::new(false);

fn slot() -> MutexGuard<'static, Option<Slot>> {
    SLOT.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn show_progress(notice: Notice) {
    let mut guard = slot();
    let scene = Arc::new(notice);
    if let Some(slot) = guard.as_mut() {
        slot.pending = None;
        slot.scene = scene;
    } else {
        *guard = Some(Slot { scene, pool: Arc::default(), pending: None, drawn: None });
        SHOWN.store(true, Ordering::Release);
    }
}

pub(crate) fn hide_top() {
    let previous = {
        let mut slot = slot();
        SHOWN.store(false, Ordering::Release);
        slot.take()
    };
    drop(previous);
}

pub(crate) fn shown() -> bool {
    SHOWN.load(Ordering::Acquire)
}

pub(super) fn panel(host: &Host, output: Output) -> Option<Arc<Prepared>> {
    let mut guard = slot();
    let slot_now = guard.as_mut()?;
    if let Some(job) = slot_now.request(output) {
        drop(guard);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.draw(host)))
            .unwrap_or_else(|_| {
                tracing::warn!("overlay: drawing panicked");
                Ok(None)
            });
        guard = slot();
        // Another present may have replaced this request while we
        // were unlocked. Never draw its result into this back buffer.
        if !guard.as_mut()?.finish(job, result) {
            return None;
        }
    }
    guard.as_ref()?.drawn.as_ref()?.panel.clone()
}

impl Slot {
    fn request(&mut self, output: Output) -> Option<Arc<Job>> {
        if self.pending.as_ref().is_some_and(|job| job.output.size == output.size) {
            return None;
        }
        self.pending = None;
        if let Some(drawn) = &self.drawn {
            if drawn.job.output == output && Arc::ptr_eq(&self.scene, &drawn.job.scene) {
                return None;
            }
            self.drawn = None;
        }
        let job = Arc::new(Job { scene: self.scene.clone(), output, pool: self.pool.clone() });
        self.pending = Some(job.clone());
        Some(job)
    }

    fn finish(&mut self, job: Arc<Job>, result: Result<Option<Arc<Prepared>>, ()>) -> bool {
        // Never publish an upload from a previous session or resize.
        if self.pending.as_ref().is_none_or(|pending| !Arc::ptr_eq(pending, &job)) {
            return false;
        }
        self.pending = None;
        self.drawn = result.ok().map(|panel| Drawn { job, panel });
        true
    }
}

impl Job {
    /// A failure to fit or a caught panic is cached. Transient failures retry next present.
    fn draw(&self, host: &Host) -> Result<Option<Arc<Prepared>>, ()> {
        let Some(fit) = fit::notice(self.output.size, &self.scene) else { return Ok(None) };
        static THEME: OnceLock<Theme> = OnceLock::new();
        let theme = THEME.get_or_init(|| Theme::parse(&std::env::var("LARP_OVERLAY_THEME").unwrap_or_default()));
        let theme = &theme.for_opacity(self.output.opacity);
        let picture = self.scene.draw_with_opacity(theme, fit.scale, fit.most, self.output.opacity);
        copy::prepare(host, &self.pool, self.output, &picture, fit).map(Some).ok_or(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice() -> Arc<Notice> {
        Arc::new(Notice::Progress { headline: "Preparing".into(), detail: None, done: None, warning: None })
    }

    #[test]
    fn unfit_views_stay_cached_until_scene_or_output_changes() {
        let mut slot = Slot { scene: notice(), pool: Arc::default(), pending: None, drawn: None };
        let small = Output { size: (160, 90), opacity: 80 };
        let first = slot.request(small).unwrap();
        assert!(slot.request(small).is_none());
        slot.finish(first, Ok(None));
        assert!(slot.request(small).is_none());
        slot.scene = notice();
        let stale = slot.request(small).unwrap();
        let large = Output { size: (1920, 1080), ..small };
        let next = slot.request(large).unwrap();
        assert!(!slot.finish(stale, Ok(None)));
        assert!(slot.drawn.is_none());
        assert!(slot.request(large).is_none());
        slot.finish(next, Ok(None));
        slot.scene = notice();
        let retry = slot.request(large).unwrap();
        slot.finish(retry, Err(()));
        assert!(slot.request(large).is_some());
    }
}
