//! One part of a submission's preparing on a second thread, beside the rest.
//! The submission lock allows one at a time, so one thread serves.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};

type Job = Box<dyn FnOnce() + Send>;

fn helper() -> Option<&'static Sender<Job>> {
    static HELPER: OnceLock<Option<Sender<Job>>> = OnceLock::new();
    HELPER
        .get_or_init(|| {
            let (to, jobs) = channel::<Job>();
            // (The launcher gives the thread its priority by this name.)
            std::thread::Builder::new()
                .name("larp-preparo".into())
                .spawn(move || jobs.into_iter().for_each(|job| job()))
                .inspect_err(|error| tracing::warn!(%error, "submissions: no second thread, prepared on one"))
                .ok()?;
            Some(to)
        })
        .as_ref()
}

/// Waits for the job wherever `beside` is left, as it borrows from there.
struct Wait<'a>(&'a AtomicBool);

impl Drop for Wait<'_> {
    fn drop(&mut self) {
        let mut spins = 0;
        while !self.0.load(Ordering::Acquire) {
            spins += 1;
            if spins < 256 {
                std::hint::spin_loop();
            } else {
                std::thread::park();
            }
        }
    }
}

/// Runs `job` on the second thread while this one runs `rest`; back once both
/// are done.
pub(super) fn beside<R: Send, M>(job: impl FnOnce() -> R + Send, rest: impl FnOnce() -> M) -> (R, M) {
    let Some(helper) = helper() else {
        let made = job();
        return (made, rest());
    };
    let mut made: Option<Result<R, Box<dyn Any + Send>>> = None;
    let done = AtomicBool::new(false);
    let other = {
        let (slot, flag, caller) = (&mut made, &done, std::thread::current());
        let run: Box<dyn FnOnce() + Send + '_> = Box::new(move || {
            *slot = Some(catch_unwind(AssertUnwindSafe(job)));
            // Nothing borrowed is touched past the store.
            flag.store(true, Ordering::Release);
            caller.unpark();
        });
        // SAFETY: only the lifetime changes. `Wait` keeps this frame, and all
        // the job borrows, until the job has stored the flag.
        let run = unsafe { std::mem::transmute::<Box<dyn FnOnce() + Send + '_>, Job>(run) };
        let wait = Wait(&done);
        if let Err(back) = helper.send(run) {
            back.0();
        }
        let other = rest();
        drop(wait);
        other
    };
    match made.expect("the job stored its result") {
        Ok(made) => (made, other),
        Err(panic) => resume_unwind(panic),
    }
}

#[cfg(test)]
mod tests {
    use super::beside;

    #[test]
    fn both_parts_run_and_the_job_may_borrow() {
        for round in 0..2_000u64 {
            let input = vec![round; 64];
            let mut here = 0;
            let (sum, ()) = beside(|| input.iter().sum::<u64>(), || here = round + 1);
            assert_eq!((sum, here), (round * 64, round + 1));
        }
    }

    #[test]
    fn a_panic_of_either_part_arrives_after_the_job_ended() {
        let ended = std::sync::atomic::AtomicBool::new(false);
        let rest = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            beside(
                || {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    ended.store(true, std::sync::atomic::Ordering::Release);
                },
                || panic!("rest"),
            )
        }));
        assert!(rest.is_err() && ended.load(std::sync::atomic::Ordering::Acquire));
        assert!(std::panic::catch_unwind(|| beside(|| panic!("job"), || ())).is_err());
        assert_eq!(beside(|| 7, || 8), (7, 8));
    }
}
