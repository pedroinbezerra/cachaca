//! `LARP_OBJECT_DIRECT=1` (opt-in, default off; LarpCity #5707, after Nipeno's
//! `RicerBoy/DropItLikeItsHot#289` design): a buffer object's copy in card
//! memory the CPU maps (`Shadow::uploaded_copy`), and the whole object
//! written there in place at first use and at a write lock's close, where
//! that is as safe as the queued upload it replaces. First use adapted from
//! ka1qux/clancy-larp b7352bf0, retaining the cut and copy guards here.
//!
//! The rule is the fed heap's (`crate::heapfeed::direct_may_write`), with
//! the object as its one stripe: the newest submission whose take of the
//! queued uploads (`owned_sends`) took an upload of the copy, or pending
//! while one waits for a take; and the first submission that can see the
//! newest write in place, numbered by the host submissions' cut
//! (`crate::heapfeed::direct_cut`). A close's upload is queued as before
//! while a queued upload of the copy has not run, while a submission in
//! flight is the first to see the copy's newest write in place, or while a
//! cut submission has not been handed to the card yet (`post_cut`). The
//! decision is made under `OWNED_SENDS` (so in order with the uploads queued
//! around it); each write enters the shared epoch under it too, and the
//! bytes are written under the copy's own lock with `OWNED_SENDS` let go,
//! before returning from the first lookup or close. `heapfeed::cut` waits
//! for the epoch, bumping it under the same lock, so it cannot miss an
//! in-flight write.
//!
//! PCIe safety: the copy's mapping is write-combined card memory. It is only
//! ever written (title memory is read beside it, never the card back, not
//! even by diagnostics: [`check`] excludes direct objects from every
//! read-back path). The write-combining drain after the bytes land is an
//! `SFENCE` on x86-64 (cheaper than a full `SeqCst` fence); other
//! architectures keep the `SeqCst` fence.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};

use super::{OWNED_SENDS, Shadow};

/// A copy's mark while an upload of it waits for a take.
const PENDING: u64 = u64::MAX;

/// What a buffer object's copy in card memory the CPU maps has.
pub(super) struct Direct {
    /// Where the CPU maps the copy's buffer (`len` bytes at least).
    map: usize,
    /// The newest submission whose take took an upload of the copy
    /// ([`PENDING`] while one waits), and the first one that can see its
    /// newest write in place.
    marks: [AtomicU64; 2],
    /// Held while bytes are written in place (and by the check), so two
    /// closes write in turn. Taken with `OWNED_SENDS` held, in that order only.
    lock: Mutex<Empty>,
}

const BLOCK: usize = 4096;

/// Which blocks of a copy hold nothing but zeros, as far as is known: the
/// title makes its objects for the most they may ever hold and fills their
/// start, and each close states the whole (in the game's streets 15.8 MB a
/// frame, 13.8 of them zeros after the last byte in use). A block that is
/// empty and was written empty is not written again. A bit is set only by a
/// write of zeros of ours, never read back from the card, and what stands in
/// title memory is taken once, so a title thread writing beside it leaves
/// the copy as one of the two.
#[derive(Default)]
pub(super) struct Empty(Vec<u64>);

/// Bytes written, and passed over as empty on both sides, since the last line.
static BLOCKS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

impl Empty {
    /// The copy was, or will be, written another way.
    pub(super) fn forget(&mut self) {
        self.0.clear();
    }

    /// Writes the bytes at `from` over the copy's at `into`. False if a page
    /// of them could not be read: the copy is then to be written whole.
    fn put(&mut self, from: *const u8, into: &mut [u8]) -> bool {
        #[repr(align(64))]
        struct Taken([u8; BLOCK]);
        let mut taken = Taken([0; BLOCK]);
        self.0.resize(into.len().div_ceil(BLOCK).div_ceil(64), 0);
        let (mut wrote, mut passed) = (0, 0);
        for (i, to) in into.chunks_mut(BLOCK).enumerate() {
            let (word, bit) = (&mut self.0[i / 64], 1u64 << (i % 64));
            // Written empty before and still so: looked at where it lies.
            if *word & bit != 0 && crate::safecopy::all_zero_known(from.wrapping_add(i * BLOCK), to.len()) {
                passed += to.len() as u64;
                continue;
            }
            // (A read past a fault returns false, so any address will do.)
            if !crate::safecopy::copy_known(from.wrapping_add(i * BLOCK), taken.0.as_mut_ptr(), to.len()) {
                self.forget();
                return false;
            }
            let now = &taken.0[..to.len()];
            // (Lines of a fixed size, for vectors: most of a buffer is empty.)
            let (lines, rest) = now.as_chunks::<64>();
            let empty = lines.iter().all(|line| line.iter().fold(0, |all, b| all | b) == 0) && rest.iter().all(|&b| b == 0);
            if empty && *word & bit != 0 {
                passed += to.len() as u64;
                continue;
            }
            to.copy_from_slice(now);
            *word = if empty { *word | bit } else { *word & !bit };
            wrote += to.len() as u64;
        }
        diagnostico::soma(&BLOCKS[0], wrote);
        diagnostico::soma(&BLOCKS[1], passed);
        true
    }

    /// For an upload that waits in the queue: the bytes at `from` into the
    /// upload memory `into`, up to the last block that is not empty on both
    /// sides, and how many bytes of it are to be copied. None if a page could
    /// not be read: all of it is then to be sent. No block becomes known as
    /// empty here, only the other way: two closes may read out of the
    /// queue's order (`VODKA_LE_FORA`).
    pub(super) fn put_queued(&mut self, from: *const u8, into: &mut [u8]) -> Option<usize> {
        self.0.resize(into.len().div_ceil(BLOCK).div_ceil(64), 0);
        let mut end = 0;
        for at in (0..into.len()).step_by(BLOCK) {
            let (i, to) = (at / BLOCK, (at + BLOCK).min(into.len()));
            let (word, bit) = (&mut self.0[i / 64], 1u64 << (i % 64));
            // (The first goes always: a copy of no bytes is none.)
            if at > 0 && *word & bit != 0 && crate::safecopy::all_zero_known(from.wrapping_add(at), to - at) {
                continue;
            }
            *word &= !bit;
            // The empty blocks passed over since lie inside what is copied.
            into[end..at].fill(0);
            if !crate::safecopy::copy_known(from.wrapping_add(at), into[at..to].as_mut_ptr(), to - at) {
                self.forget();
                return None;
            }
            end = to;
        }
        diagnostico::soma(&QUEUED[0], end as u64);
        diagnostico::soma(&QUEUED[1], (into.len() - end) as u64);
        Some(end)
    }
}

/// Of the queued uploads: bytes sent, and left out as empty on both sides,
/// since the last line.
pub(super) static QUEUED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

impl Direct {
    pub(super) fn new(map: *mut u8) -> Direct {
        Direct { map: map as usize, marks: [AtomicU64::new(0), AtomicU64::new(0)], lock: Mutex::new(Empty::default()) }
    }

    /// Called under OWNED_SENDS. A queued fallback must also take this
    /// lock before reading, so it cannot pass an unfinished first write.
    pub(super) fn lock(&self) -> MutexGuard<'_, Empty> {
        self.lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn reserve(&self, finished: u64, cut: u64, post_cut: bool) -> Option<MutexGuard<'_, Empty>> {
        if post_cut
            || !crate::heapfeed::direct_may_write(self.marks[0].load(Relaxed), self.marks[1].load(Relaxed), finished, cut)
        {
            return None;
        }
        self.marks[1].fetch_max(cut + 1, Relaxed);
        Some(self.lock())
    }
}

/// `LARP_OBJECT_DIRECT`: since the last line, closes written in place
/// (count, bytes), and queued instead because the marks did not allow it
/// (count, bytes).
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// An upload of `shadow` was queued (under `OWNED_SENDS`): pending until a
/// take.
pub(super) fn queued(shadow: &Shadow) {
    if let Some(d) = &shadow.object_direct {
        d.marks[0].store(PENDING, Relaxed);
    }
}

/// Submission `number` took the queued uploads, `shadow`'s among them
/// (under `OWNED_SENDS`; a take empties the list).
pub(super) fn taken(shadow: &Shadow, number: u64) {
    if let Some(d) = &shadow.object_direct {
        d.marks[0].store(number, Relaxed);
    }
}

/// A write reserved before the table publishes a new copy, or at close.
/// A cut cannot pass the reservation until the mapped stores have drained.
pub(super) struct Write<'a> {
    shadow: &'a Arc<Shadow>,
    object: &'a crate::bufobj::Object,
    direct: &'a Direct,
    why: crate::bufobj::Sent,
    writing: MutexGuard<'a, Empty>,
    epoch: u64,
}

/// Where the CPU maps the copy.
pub(crate) fn object_map(shadow: &Shadow) -> Option<usize> {
    shadow.object_direct.as_deref().map(|d| d.map)
}

/// Runs `then` with no upload of the copy on its way and none able to start:
/// what stands in the copy is what the title last closed. None (not run)
/// otherwise.
pub(crate) fn object_quiet<T>(shadow: &Shadow, then: impl FnOnce() -> Option<T>) -> Option<T> {
    let direct = shadow.object_direct.as_deref()?;
    let _sends = OWNED_SENDS.lock().unwrap_or_else(|e| e.into_inner());
    // (A submission still reading the copy does not matter: nothing is written here.)
    if direct.marks[0].load(Relaxed) > crate::host::finished() {
        return None;
    }
    // From here on the title writes past what is known of its blocks.
    direct.lock().forget();
    then()
}

/// The title closed a lock whose bytes it wrote straight into the copy.
pub(super) fn written_by_title(shadow: &Shadow) {
    std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
    if let Some(direct) = shadow.object_direct.as_deref() {
        let _sends = OWNED_SENDS.lock().unwrap_or_else(|e| e.into_inner());
        direct.marks[1].fetch_max(crate::heapfeed::direct_cut() + 1, Relaxed);
    }
}

/// Decide under OWNED_SENDS so a cut cannot miss the shared write epoch.
/// At first use the copy is still private, so its own lock is uncontended.
/// None leaves the ordinary queued upload responsible for the bytes.
pub(super) fn begin(shadow: &Arc<Shadow>, why: crate::bufobj::Sent) -> Option<Write<'_>> {
    let direct = shadow.object_direct.as_deref()?;
    let object = shadow.uploaded.as_deref()?;
    let _sends = OWNED_SENDS.lock().unwrap_or_else(|e| e.into_inner());
    let (finished, cut) = (crate::host::finished(), crate::heapfeed::direct_cut());
    let Some(writing) = direct.reserve(finished, cut, crate::heapfeed::post_cut()) else {
        if matches!(why, crate::bufobj::Sent::Close) {
            diagnostico::soma(&COUNTS[2], 1);
            diagnostico::soma(&COUNTS[3], shadow.len);
        }
        return None;
    };
    let epoch = crate::heapfeed::direct_write_enter(1);
    Some(Write { shadow, object, direct, why, writing, epoch })
}

impl Write<'_> {
    /// No table or send lock is held over the title read.
    pub(super) fn finish(mut self) {
        let started = diagnostico::Relogio::agora();
        #[cfg(feature = "diagnostics")]
        check::written(self.shadow);
        // SAFETY: the copy is mapped whole and held alive by shadow.
        // The per-copy lock excludes any overlapping writes.
        let into = unsafe { std::slice::from_raw_parts_mut(self.direct.map as *mut u8, self.shadow.len as usize) };
        if cfg!(not(feature = "diagnostics"))
            && self.writing.put(self.object.start as *const u8, into)
        {
            crate::bufobj::sent(self.object, self.why, into);
        } else {
            self.writing.forget();
            super::write_object(self.object, self.why, into);
        }
        if matches!(self.why, crate::bufobj::Sent::Close) {
            diagnostico::soma(&COUNTS[0], 1);
            diagnostico::soma(&COUNTS[1], self.shadow.len);
        }
        diagnostico::soma(&SPENT, started.elapsed().as_nanos() as u64);
    }
}

/// Since the last line: nanoseconds writing in place.
static SPENT: AtomicU64 = AtomicU64::new(0);

impl Drop for Write<'_> {
    fn drop(&mut self) {
        // Drain write-combined stores before letting the next writer in.
        crate::heapfeed::direct_write_done(self.epoch, 1);
    }
}

/// Diagnostics, `LARP_OBJECT_DIRECT`: buffer objects' copies written in
/// place. Never reads the card back: the copies sit in write-combined card
/// memory, and a CPU read of them would crawl over PCIe, so direct objects
/// are excluded from every read-back and only their guard conditions are
/// re-checked here. Up to [`check::EACH`] copies a submission, in turn.
#[cfg(feature = "diagnostics")]
pub(crate) mod check {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use std::sync::{Arc, Mutex, Weak};

    use super::Shadow;

    /// Copies written in place checked a submission at most.
    pub(crate) const EACH: usize = 16;

    /// The copies written in place so far, by address.
    static COPIES: Mutex<Vec<(usize, Weak<Shadow>)>> = Mutex::new(Vec::new());
    static NEXT: AtomicU64 = AtomicU64::new(0);
    /// Since the last line: re-checked, passed over (a lock open, left, or an
    /// upload pending); direct copies are never read back over PCIe.
    static COUNTS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

    /// `shadow` was written in place: watched from now on.
    pub(super) fn written(shadow: &Arc<Shadow>) {
        let at = Arc::as_ptr(shadow) as usize;
        let mut copies = COPIES.lock().unwrap_or_else(|e| e.into_inner());
        if !copies.iter().any(|(a, w)| *a == at && w.strong_count() > 0) {
            copies.retain(|(_, w)| w.strong_count() > 0);
            copies.push((at, Arc::downgrade(shadow)));
        }
    }

    /// At a submission: the next copies' guard conditions re-checked. The
    /// card's bytes are deliberately NOT read: write-combined card memory
    /// must never be read back over PCIe ([`super`]).
    pub(crate) fn sweep() {
        let picked: Vec<Arc<Shadow>> = {
            let copies = COPIES.lock().unwrap_or_else(|e| e.into_inner());
            if copies.is_empty() {
                return;
            }
            let from = NEXT.fetch_add(EACH as u64, Relaxed) as usize;
            (0..EACH.min(copies.len())).filter_map(|k| copies[(from + k) % copies.len()].1.upgrade()).collect()
        };
        let finished = crate::host::finished();
        for copy in picked {
            let (Some(object), Some(d)) = (&copy.uploaded, &copy.object_direct) else { continue };
            let pending = d.marks[0].load(Relaxed) > finished;
            // Under its lock, so a close writing in place meanwhile is
            // ordered against this look: the guards it decided by still hold.
            let _writing = d.lock.lock().unwrap_or_else(|e| e.into_inner());
            if object.lock_open() || !object.in_class() || pending {
                diagnostico::soma(&COUNTS[1], 1);
                continue;
            }
            diagnostico::soma(&COUNTS[0], 1);
        }
    }

    /// The line, since the last one.
    pub(super) fn line() {
        let [checked, passed] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
        if checked + passed > 0 {
            tracing::debug!(
                "buffer objects' copies written in place (LARP_OBJECT_DIRECT): {checked} re-checked, \
                 {passed} passed over (a lock open, left the class or an upload pending); never read back over PCIe"
            );
        }
    }
}

/// `LARP_OBJECT_DIRECT`'s line with the frame line, when in use.
pub(crate) fn line(frames: f64) {
    if !crate::bufobj::direct_wanted() {
        return;
    }
    #[cfg(feature = "diagnostics")]
    check::line();
    let c: [u64; 4] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
    let all = c[0] + c[2];
    tracing::info!(
        "buffer objects written in place at their closes (LARP_OBJECT_DIRECT=1) per frame: {:.1} ({:.2} MB); queued \
         instead, an upload pending or a submission in flight saw it {:.1} ({:.2} MB); {:.1} % in place",
        c[0] as f64 / frames,
        c[1] as f64 / 1e6 / frames,
        c[2] as f64 / frames,
        c[3] as f64 / 1e6 / frames,
        if all == 0 { 0.0 } else { 100.0 * c[0] as f64 / all as f64 },
    );
    let [wrote, passed] = BLOCKS.each_ref().map(|b| b.swap(0, Relaxed) as f64 / 1e6 / frames);
    if wrote + passed > 0.0 {
        tracing::info!("objetos escritos por blocos, por quadro: {wrote:.2} MB copiados, {passed:.2} MB vazios nao copiados de novo");
    }
    tracing::info!("objetos escritos no lugar: {:.3} ms por quadro", SPENT.swap(0, Relaxed) as f64 / 1e6 / frames);
    crate::naplaca::linha(frames);
    let [sent, left] = QUEUED.each_ref().map(|b| b.swap(0, Relaxed) as f64 / 1e6 / frames);
    if sent + left > 0.0 {
        tracing::info!("objetos pela fila, por quadro: {sent:.2} MB enviados, {left:.2} MB vazios de fora");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_written_by_blocks_is_the_whole_copy() {
        for len in [1, 63, BLOCK, BLOCK + 1, 70 * BLOCK + 777] {
            let mut title = vec![0u8; len];
            // (What the card's memory holds before its first write: anything.)
            let mut card = vec![0xa5u8; len];
            let mut empty = Empty::default();
            let mut x = 0x9e37_79b9u32;
            let mut next = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x as usize };
            for round in 0..400 {
                for _ in 0..next() % 4 {
                    let a = next() % len;
                    let b = (a + next() % (3 * BLOCK)).min(len);
                    let with = if next() % 2 == 0 { 0 } else { next() as u8 };
                    title[a..b].fill(with);
                }
                if next() % 5 == 0 {
                    // One lone byte, first or last of a block too.
                    title[(next() % len) / BLOCK * BLOCK] = 1;
                    title[len - 1] = next() as u8;
                }
                if round % 37 == 36 {
                    // A queued upload in between, of other bytes.
                    card.fill(0x5a);
                    empty.forget();
                }
                assert!(empty.put(title.as_ptr(), &mut card));
                assert!(title == card, "{len} bytes, round {round}");
            }
        }
    }

    #[test]
    fn queued_uploads_leave_the_copy_whole() {
        for len in [1, 63, BLOCK, BLOCK + 1, 9 * BLOCK, 70 * BLOCK + 777] {
            let mut title = vec![0u8; len];
            let mut card = vec![0xa5u8; len];
            let mut empty = Empty::default();
            let mut x = 0x1234_5677u32;
            let mut next = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x as usize };
            let mut left = 0;
            for round in 0..600 {
                for _ in 0..next() % 4 {
                    let a = next() % len;
                    let b = (a + next() % (3 * BLOCK)).min(len);
                    title[a..b].fill(if next() % 3 != 0 { 0 } else { next() as u8 });
                }
                if next() % 2 == 0 {
                    // (What upload memory holds from before: anything.)
                    let mut upload = vec![0x5au8; len];
                    let n = empty.put_queued(title.as_ptr(), &mut upload).unwrap();
                    assert!(n > 0 && n <= len);
                    card[..n].copy_from_slice(&upload[..n]);
                    left += len - n;
                } else {
                    assert!(empty.put(title.as_ptr(), &mut card));
                }
                assert!(title == card, "{len} bytes, round {round}");
            }
            // (Under 32 bytes a last block is not looked at: always sent.)
            assert!(len < 2 * BLOCK || left > 0);
        }
    }

    #[test]
    fn empty_blocks_are_written_once() {
        let title = vec![0u8; 8 * BLOCK];
        let mut card = vec![1u8; 8 * BLOCK];
        let mut empty = Empty::default();
        assert!(empty.put(title.as_ptr(), &mut card));
        assert!(card.iter().all(|&b| b == 0));
        // Seen only here: a second write leaves the copy alone.
        card[5 * BLOCK] = 7;
        assert!(empty.put(title.as_ptr(), &mut card));
        assert_eq!(card[5 * BLOCK], 7);
        empty.forget();
        assert!(empty.put(title.as_ptr(), &mut card));
        assert_eq!(card[5 * BLOCK], 0);
    }

    #[test]
    fn mapped_first_write_serializes_closes_and_marks_the_next_cut() {
        let mut byte = 0u8;
        let direct = Direct::new(&raw mut byte);
        let first = direct.reserve(8, 10, false).expect("the new mapping has no pending copies");
        assert_eq!(direct.marks[1].load(Relaxed), 11);
        assert!(direct.lock.try_lock().is_err());
        drop(first);
        // A later close before the cut can replace the same bytes. Once
        // the cut has seen them, the GPU must finish before the next one.
        assert!(direct.reserve(8, 10, false).is_some());
        assert!(direct.reserve(10, 11, false).is_none());
        assert!(direct.reserve(11, 11, false).is_some());
        assert_eq!(direct.marks[1].load(Relaxed), 12);
    }

    #[test]
    fn mapped_first_write_falls_back_across_a_cut_or_queued_copy() {
        let mut byte = 0u8;
        let direct = Direct::new(&raw mut byte);
        assert!(direct.reserve(4, 5, true).is_none());
        direct.marks[0].store(PENDING, Relaxed);
        assert!(direct.reserve(5, 5, false).is_none());
        direct.marks[0].store(6, Relaxed);
        assert!(direct.reserve(5, 6, false).is_none());
        assert_eq!(direct.marks[1].load(Relaxed), 0);
        assert!(direct.reserve(6, 6, false).is_some());
    }
}
