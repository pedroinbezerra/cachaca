//! The submit path's zones in the profiler (builds that are its client,
//! `larp_tracy::ON`; nothing otherwise): the title's queue calls and
//! present, the frame event wait, the layer's places around a submission
//! ([`enter`]), the stages of a submission one after another inside it
//! ([`submission`], [`to`]), and the waits and host calls inside those
//! ([`within`], [`host`]).
//!
//! A place entered is a zone until its guard goes; a stage is a zone from
//! its [`to`] until the next one or the end of the place it is in. A place
//! entered inside a stage is a zone inside the stage's, its own stages end
//! with it, and the stage goes on after it: zones end in the order they
//! began.
//! A reader of the trace finds the frames by "the title's present".

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use diagnostico::Relogio;
use larp_tracy::Zone;

/// A place or stage that has a zone.
#[derive(Clone, Copy)]
pub(crate) enum Place {
    // `Host::submit`, stage by stage.
    /// Waiting for the submission lock.
    Lock,
    /// `plan_card_order`.
    Plan,
    /// `late_blocked` and the settle or wait it asks for.
    Blocked,
    /// The sweep, with the settle made for it.
    Sweep,
    /// `make_waiting`, `shadow::preparing`.
    Begin,
    /// The one write-watch asking, its rechecks and the settles they ask for.
    AskOnce,
    /// `run_deferred` of each list (with its planned fills' wait).
    Steps,
    /// `prelude` of each list.
    Preludes,
    /// `Batch::flush`.
    Flush,
    /// `ask_once_end`, `take_snapshots`, the settle for card results.
    Snapshots,
    PiecesSend,
    TextureSend,
    SmallSend,
    CardBefore,
    /// The host's `ExecuteCommandLists` of the lists, its `Signal`, the
    /// card clock's signal.
    Execute,
    /// After the send: the ranges the flight declares, until the return.
    After,
    /// A submission that is waited for: from its execute to the return.
    Sync,
    // Outside `Host::submit`.
    /// The title's `ExecuteCommandLists`, outside what is below.
    Queue,
    /// `execute_late` around its submission: joining the line of flights.
    Join,
    /// `execute_late` after the join: the settle or wait it asks for
    /// (fewer than 256 lists in the air; bottom-of-pipe writes).
    Most,
    /// `land`: landed flights' lists reset and kept.
    Land,
    /// `queue::release_held`, outside the submissions it makes.
    Release,
    /// The title's present, outside the above.
    Present,
    /// The title's queue `Signal`.
    Signal,
    /// The title's queue `Wait`.
    Wait,
    /// The frame event wait (`frame::wait`, sleeping to the tick).
    FrameWait,
}

/// A wait or host call inside a place ([`within`]).
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    /// Waiting for flights to land, or for the card.
    Landings,
    /// Waiting for the submission lock outside a submission.
    Lock,
    /// A host call of the layer's own: list resets and closes,
    /// `ExecuteCommandLists`, `UpdateTileMappings`, signals.
    Host,
}

/// The stages of a submission the clock tells apart, by [`Place`].
const STAGES: [&str; 17] = [
    "lock", "plan", "blocked", "sweep", "begin", "ask_once", "steps", "preludes", "flush", "snapshots", "pieces_send",
    "texture_send", "small_send", "card_before", "execute", "after", "sync",
];
/// The kinds of a list's steps, in the order `HostList::run_deferred` numbers them.
/// Then the parts of the texture send ([`Textures`]).
const STEPS: [&str; 12] = [
    "copy", "fill", "refresh", "exact", "run", "host", "gpu_write", "tex_land", "tex_ops", "tex_slots", "tex_events", "tex_due",
];

/// The parts of `Host::texture_send`, numbered after a list's steps.
#[derive(Clone, Copy)]
pub(crate) enum Textures {
    /// Loaded textures a view needs now, detiled here or waited for.
    Land = 7,
    /// The streamed textures' copies, written down and published.
    Ops,
    /// The slots that show them, made again.
    Slots,
    /// The texture events' uploads and slots.
    Events,
    /// Held slots due and the ends of lingers.
    Due,
}
/// Nanoseconds in each since the last report; and how many steps.
static STAGE_NS: [AtomicU64; STAGES.len()] = [const { AtomicU64::new(0) }; STAGES.len()];
static STEP_NS: [[AtomicU64; 2]; STEPS.len()] = [const { [const { AtomicU64::new(0) }; 2] }; STEPS.len()];

thread_local! {
    /// The stage of this thread's submission and when it began. A place
    /// entered inside a stage counts as the stage's.
    static CLOCK: Cell<Option<(usize, Relogio)>> = const { Cell::new(None) };
}

/// Ends the thread's stage, if it is in a submission, and begins `next`.
fn clock(next: Option<Place>) {
    let Some((stage, began)) = CLOCK.get() else { return };
    let now = Relogio::agora();
    if let Some(ns) = STAGE_NS.get(stage) {
        ns.fetch_add((now - began).as_nanos() as u64, Relaxed);
    }
    CLOCK.set(next.map(|place| (place as usize, now)));
}

/// A step of a list, of kind `kind` of [`STEPS`], timed until it goes.
pub(crate) struct Step(usize, Relogio);

pub(crate) fn step(kind: usize) -> Step {
    Step(kind, Relogio::agora())
}

/// As [`step`] for the steps of a list, some two thousand a frame: the
/// clock alone costs there, so only when asked for (`VODKA_PASSOS=1`).
#[inline]
pub(crate) fn list_step(kind: impl FnOnce() -> usize) -> Option<Step> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    ON.get_or_init(|| cfg!(feature = "diagnostics") || std::env::var("VODKA_PASSOS").is_ok_and(|v| v == "1"))
        .then(|| step(kind()))
}

impl Drop for Step {
    fn drop(&mut self) {
        let [ns, times] = &STEP_NS[self.0];
        diagnostico::soma(ns, self.1.elapsed().as_nanos() as u64);
        diagnostico::soma(times, 1);
    }
}

/// The report's lines: where the submissions since the last report spent
/// their time, in milliseconds a frame shown since then.
pub(crate) fn report() {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let shown = crate::queue::presented();
    let frames = (shown - LAST.swap(shown, Relaxed)).max(1) as f64;
    let ms = |ns: &AtomicU64| ns.swap(0, Relaxed) as f64 / 1e6 / frames;
    let stages: String = STAGES.iter().zip(&STAGE_NS).map(|(name, ns)| format!(" {name}={:.2}", ms(ns))).collect();
    let steps: String = STEPS
        .iter()
        .zip(&STEP_NS)
        .map(|(name, [ns, times])| format!(" {name}={:.2}/{:.0}", ms(ns), times.swap(0, Relaxed) as f64 / frames))
        .collect();
    tracing::info!("submission by stage, ms/frame:{stages}; its steps, ms/count:{steps}");
}

thread_local! {
    /// The zone of the stage this thread is in.
    static STAGE: RefCell<Option<Zone>> = const { RefCell::new(None) };
}

fn of(place: Place) -> Zone {
    use larp_tracy::location as at;
    if !larp_tracy::connected() {
        return Zone::off();
    }
    Zone::at(match place {
        Place::Lock => at!("submit: the submission lock"),
        Place::Plan => at!("submit: plan_card_order"),
        Place::Blocked => at!("submit: late_blocked"),
        Place::Sweep => at!("submit: sweep"),
        Place::Begin => at!("submit: make_waiting"),
        Place::AskOnce => at!("submit: the write-watch asking"),
        Place::Steps => at!("submit: steps (copies, refreshes, fills)"),
        Place::Preludes => at!("submit: preludes"),
        Place::Flush => at!("submit: flushes"),
        Place::Snapshots => at!("submit: snapshots"),
        Place::PiecesSend => at!("submit: pieces_send"),
        Place::TextureSend => at!("submit: texture_send"),
        Place::SmallSend => at!("submit: small_send"),
        Place::CardBefore => at!("submit: card_before"),
        Place::Execute => at!("submit: execute and signal"),
        Place::After => at!("submit: after the send"),
        Place::Sync => at!("submit: waited-for submission"),
        Place::Queue => at!("the title's ExecuteCommandLists"),
        Place::Join => at!("execute_late: join the line"),
        Place::Most => at!("execute_late: the wait under 256 lists"),
        Place::Land => at!("land: lists reset"),
        Place::Release => at!("release_held"),
        Place::Present => at!("the title's present"),
        Place::Signal => at!("the title's queue Signal"),
        Place::Wait => at!("the title's queue Wait"),
        Place::FrameWait => at!("frame event wait"),
    })
}

/// A place's zone and the stage it interrupts, until the guard goes.
#[must_use]
pub(crate) struct Opened {
    zone: Option<Zone>,
    outer: Option<Zone>,
    /// It is a submission: its last stage ends with it.
    submission: bool,
}

/// In `place` until the guard goes.
pub(crate) fn enter(place: Place) -> Opened {
    if !larp_tracy::ON {
        return Opened { zone: None, outer: None, submission: false };
    }
    let zone = of(place);
    let outer = STAGE.with(|s| s.take());
    Opened { zone: Some(zone), outer, submission: false }
}

/// `Host::submit` until the guard goes: its first stage is the lock.
pub(crate) fn submission() -> Opened {
    if diagnostico::ligado() {
        CLOCK.set(Some((Place::Lock as usize, Relogio::agora())));
    }
    if !larp_tracy::ON {
        return Opened { zone: None, outer: None, submission: true };
    }
    let zone = larp_tracy::zone!("submission");
    let outer = STAGE.with(|s| s.replace(Some(of(Place::Lock))));
    Opened { zone: Some(zone), outer, submission: true }
}

impl Drop for Opened {
    fn drop(&mut self) {
        if self.submission {
            clock(None);
        }
        if !larp_tracy::ON {
            return;
        }
        // Its last stage, then itself, then the stage it interrupted
        // goes on: zones end in the order they began.
        drop(STAGE.with(|s| s.take()));
        drop(self.zone.take());
        let outer = self.outer.take();
        STAGE.with(|s| *s.borrow_mut() = outer);
    }
}

/// The next stage of a submission (or the next part of a place).
pub(crate) fn to(place: Place) {
    clock(Some(place));
    if !larp_tracy::ON {
        return;
    }
    drop(STAGE.with(|s| s.take()));
    let next = of(place);
    STAGE.with(|s| *s.borrow_mut() = Some(next));
}

/// A wait or host call, a zone until it goes.
pub(crate) fn within(kind: Kind) -> Zone {
    use larp_tracy::location as at;
    if !larp_tracy::connected() {
        return Zone::off();
    }
    Zone::at(match kind {
        Kind::Landings => at!("wait: landings or the card"),
        Kind::Lock => at!("wait: the submission lock"),
        Kind::Host => at!("host call"),
    })
}

/// `f`, a host call of the layer's own ([`Kind::Host`]).
pub(crate) fn host<R>(f: impl FnOnce() -> R) -> R {
    let _host = within(Kind::Host);
    f()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_names_each_stage_by_its_place() {
        for (place, name) in [
            (Place::Lock, "lock"), (Place::Sweep, "sweep"), (Place::AskOnce, "ask_once"), (Place::Steps, "steps"),
            (Place::Flush, "flush"), (Place::SmallSend, "small_send"), (Place::CardBefore, "card_before"),
            (Place::Execute, "execute"), (Place::After, "after"), (Place::Sync, "sync"),
        ] {
            assert_eq!(STAGES[place as usize], name);
        }
        // Outside a submission a stage is not timed; its last ends with it.
        to(Place::Most);
        assert!(CLOCK.get().is_none());
        let zones = submission();
        to(Place::Plan);
        assert_eq!(CLOCK.get().unwrap().0, Place::Plan as usize);
        drop(enter(Place::Land));
        assert_eq!(CLOCK.get().unwrap().0, Place::Plan as usize);
        drop(zones);
        assert!(CLOCK.get().is_none());
    }
}
