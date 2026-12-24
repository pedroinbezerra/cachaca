//! The progress notice at the top, blended over the completed back buffer.
//! While hidden, the present only reads one flag.

mod blend;
mod copy;
mod fit;
mod places;

pub(crate) use copy::record;
pub(crate) use places::{hide_top, show_progress, shown};

use std::sync::atomic::{AtomicU32, Ordering};

static OPACITY: AtomicU32 = AtomicU32::new(80);

pub fn ask_overlay_opacity(percent: u32) {
    OPACITY.store(percent.clamp(40, 100), Ordering::Relaxed);
}

pub fn overlay_opacity() -> u32 {
    OPACITY.load(Ordering::Relaxed)
}
