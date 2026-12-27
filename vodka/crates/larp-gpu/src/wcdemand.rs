//! The title's write-combined heap, committed as it is used.
//!
//! The title commits the whole heap at start (`xmem_init_memtype_heaps`,
//! the console's size for it) and its allocator hands out ranges of it;
//! an allocation that finds no room stops the title at a break. The
//! allocator keeps its books beside the heap, not in it, and takes and
//! frees through two entries of its class (`xmem_extheap_alloc_vfn`,
//! `xmem_extheap_free_vfn`).
//! Nothing of the title's needs a byte of the heap
//! outside a live allocation, and none relies on an allocation's memory
//! being cleared.
//!
//! So the heap is only reserved here ([`on_demand`], asked by
//! `XMemVirtualAlloc`), at a size no quality option reaches, and the two
//! entries are detoured: an allocation's pages are committed when the
//! allocator hands it out ([`allocated`]), and when it is freed the pages
//! no neighbour shares are given back ([`freeing`]). The process then
//! holds what the title has allocated, not the console's worst case.
//!
//! The pages are given back before the allocator hears of the free: until
//! then no other allocation can be handed their range, and one handed a
//! neighbouring range meanwhile commits its own pages again before its
//! caller has the address.
//!
//! On the console a freed range stays readable. A read or write of the
//! heap outside a live allocation (the title's after a free, or one of
//! ours of a buffer just released) faults here; the handler commits the
//! page and has the instruction run again, and the count is in the memory
//! line ([`figures`]).

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_DECOMMIT, VirtualAlloc, VirtualFree};

/// The host's page.
const PAGE: usize = 4096;

/// The title's allocator object for the heap, 0 until [`arm`].
static ALLOCATOR: AtomicUsize = AtomicUsize::new(0);
/// The heap's reservation and the protection its pages are committed with,
/// zeros until [`reserved`].
static RANGE: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static PROTECT: AtomicUsize = AtomicUsize::new(0);
/// Live allocations by address: their lengths; and the pages kept.
static LIVE: Mutex<(BTreeMap<usize, usize>, Kept)> = Mutex::new((BTreeMap::new(), Kept::new(KEEP_MOST)));

/// Bytes of freed pages kept committed with `VODKA_AUD_PAGINAS=1`.
const KEEP_MOST: usize = 48 << 20;

/// `VODKA_AUD_PAGINAS=1`: a freed allocation's pages stay committed, up to
/// [`KEEP_MOST`], for the next allocation on them: a commit, a decommit and
/// the faults on the pages zeroed again saved for each, for that much RAM.
/// Off by default.
fn keep_pages() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VODKA_AUD_PAGINAS").is_ok_and(|v| v.trim() == "1"))
}

/// Ranges of whole pages committed with no live allocation on them, disjoint.
struct Kept {
    /// By first byte: the end, and the number of the keeping.
    ranges: BTreeMap<usize, (usize, u64)>,
    /// The keepings in order, for the oldest to be given back first (stale
    /// ones, of ranges taken since, are skipped).
    order: VecDeque<(usize, u64)>,
    bytes: usize,
    most: usize,
    number: u64,
}

impl Kept {
    const fn new(most: usize) -> Self {
        Self { ranges: BTreeMap::new(), order: VecDeque::new(), bytes: 0, most, number: 0 }
    }

    fn put(&mut self, from: usize, to: usize) {
        self.number += 1;
        self.ranges.insert(from, (to, self.number));
        self.order.push_back((from, self.number));
        self.bytes += to - from;
    }

    /// Keeps `[from, to)`; `give_back` is called for each range that no
    /// longer fits, oldest first (`[from, to)` itself if larger than all).
    fn keep(&mut self, from: usize, to: usize, mut give_back: impl FnMut(usize, usize)) {
        if to - from > self.most {
            give_back(from, to);
            return;
        }
        self.put(from, to);
        while self.bytes > self.most {
            let Some((at, number)) = self.order.pop_front() else { break };
            if let Some(&(end, n)) = self.ranges.get(&at)
                && n == number
            {
                self.ranges.remove(&at);
                self.bytes -= end - at;
                give_back(at, end);
            }
        }
        if self.order.len() > 2 * self.ranges.len() + 64 {
            let ranges = &self.ranges;
            self.order.retain(|(at, n)| ranges.get(at).is_some_and(|r| r.1 == *n));
        }
    }

    /// `[from, to)` is about to be in use: its pages leave the list. Whether
    /// all of `[need_from, need_to)`, inside it, was kept (so needs no
    /// commit).
    fn take(&mut self, from: usize, to: usize, need_from: usize, need_to: usize) -> bool {
        let mut covered = need_from;
        // The one beginning below `from`, then those beginning inside.
        let mut at = self.ranges.range(..from).next_back().filter(|(_, r)| r.0 > from).map_or(from, |(&a, _)| a);
        while let Some((&start, &(end, _))) = self.ranges.range(at..to).next() {
            self.ranges.remove(&start);
            self.bytes -= end - start;
            if start <= covered {
                covered = covered.max(end);
            }
            if start < from {
                self.put(start, from);
            }
            if end > to {
                self.put(to, end);
            }
            at = end.min(to);
        }
        covered >= need_to
    }
}
/// Bytes committed now and at most, pages committed by the handler, and
/// commits the host refused; then, since [`figures`] last took them, the
/// commits of [`allocated`], nanoseconds in them, the decommits of
/// [`freeing`] and nanoseconds in them (each under the live allocations'
/// lock, in developer mode: `diagnostico`).
static COUNTS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
const COMMITS: usize = 4;
const COMMIT_NS: usize = 5;
const DECOMMITS: usize = 6;
const DECOMMIT_NS: usize = 7;
/// Frames presented when [`figures`] last took the per-frame counts.
static FIGURES_FRAME: AtomicU64 = AtomicU64::new(0);

/// The detours on the allocator's entries are in place for the allocator
/// object at `allocator`: from now on the heap's reservation is not
/// committed. Call before the title runs.
pub fn arm(allocator: usize) {
    ALLOCATOR.store(allocator, Relaxed);
}

/// Whether a reservation with these arguments of `XMemVirtualAlloc` is the
/// heap's and is to be made without its commit.
pub fn on_demand(kind: u32, flags: u64, protect: u32) -> bool {
    ALLOCATOR.load(Relaxed) != 0 && crate::regions::is_wc_heap(kind, flags, protect)
}

/// The heap was reserved at `[base, base + len)`, its pages to be
/// committed with the host protection `protect`.
pub fn reserved(base: usize, len: usize, protect: u32) {
    PROTECT.store(protect as usize, Relaxed);
    RANGE[1].store(base + len, Relaxed);
    RANGE[0].store(base, Relaxed);
    install();
}

fn in_range(at: usize) -> bool {
    let base = RANGE[0].load(Relaxed);
    base != 0 && base <= at && at < RANGE[1].load(Relaxed)
}

fn live() -> std::sync::MutexGuard<'static, (BTreeMap<usize, usize>, Kept)> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The allocator object `allocator` handed out `[at, at + len)`: its pages
/// are committed before the caller has the address.
pub fn allocated(allocator: usize, at: usize, len: usize) {
    if at == 0 || allocator != ALLOCATOR.load(Relaxed) || !in_range(at) {
        return;
    }
    let len = len.max(1);
    let (from, to) = (at & !(PAGE - 1), (at + len).next_multiple_of(PAGE));
    let mut guard = live();
    let (live, kept) = &mut *guard;
    // A page a live neighbour reaches is committed already (inserted and
    // committed, or freed and given back, under this lock): only the pages
    // between the neighbours' are asked for. A neighbour whose own commit
    // the host refused is left to the handler.
    let (lack_from, lack_to) = uncommitted(live, at, len);
    live.insert(at, len);
    let covered = keep_pages() && kept.take(from, to, lack_from.min(lack_to), lack_to);
    if lack_from < lack_to && !covered {
        let started = diagnostico::Relogio::agora();
        // SAFETY: pages of the heap's reservation; committing a committed
        // page leaves it as it is.
        let done = unsafe {
            VirtualAlloc(lack_from as *const _, lack_to - lack_from, MEM_COMMIT, PROTECT.load(Relaxed) as u32)
        };
        diagnostico::soma(&COUNTS[COMMIT_NS], started.elapsed().as_nanos() as u64);
        diagnostico::soma(&COUNTS[COMMITS], 1);
        if done.is_null() {
            let error = std::io::Error::last_os_error();
            COUNTS[3].fetch_add(1, Relaxed);
            tracing::error!(at = format_args!("{at:#x}"), len, %error, "write-combined heap: an allocation's pages could not be committed");
            return;
        }
    }
    let now = COUNTS[0].fetch_add((to - from) as u64, Relaxed) + (to - from) as u64;
    COUNTS[1].fetch_max(now, Relaxed);
}

/// The pages of `[at, at + len)`, not yet in `live`, that none of the
/// allocations there reaches: empty when `from >= to`.
fn uncommitted(live: &BTreeMap<usize, usize>, at: usize, len: usize) -> (usize, usize) {
    let below = live.range(..at).next_back().map_or(0, |(&a, &n)| a + n);
    let above = live.range(at..).next().map_or(usize::MAX, |(&a, _)| a);
    let from = (at & !(PAGE - 1)).max(below.next_multiple_of(PAGE));
    let to = (at + len).next_multiple_of(PAGE).min(above & !(PAGE - 1));
    (from, to)
}

/// The allocator object `allocator` is about to free the allocation at
/// `at`: the pages no live neighbour shares are given back.
pub fn freeing(allocator: usize, at: usize) {
    if at == 0 || allocator != ALLOCATOR.load(Relaxed) || !in_range(at) {
        return;
    }
    let mut guard = live();
    let (live, kept) = &mut *guard;
    let Some(len) = live.remove(&at) else {
        return;
    };
    let below = live.range(..at).next_back().map_or(0, |(&a, &n)| a + n);
    let above = live.range(at..).next().map_or(usize::MAX, |(&a, _)| a);
    let from = (at & !(PAGE - 1)).max(below.next_multiple_of(PAGE));
    let to = (at + len).next_multiple_of(PAGE).min(above & !(PAGE - 1));
    // What the commit counted and this does not give back stays counted
    // with the neighbours that share it: the figure is pages, not bytes
    // asked for, and a page two allocations share was counted by each.
    COUNTS[0].fetch_sub(((at + len).next_multiple_of(PAGE) - (at & !(PAGE - 1))) as u64, Relaxed);
    if from < to {
        if keep_pages() {
            kept.keep(from, to, give_back);
        } else {
            give_back(from, to);
        }
    }
}

/// Decommits `[from, to)`, under the live allocations' lock.
fn give_back(from: usize, to: usize) {
    let started = diagnostico::Relogio::agora();
    // SAFETY: whole pages of the heap's reservation that no live allocation
    // reaches (a range the allocator has not freed yet, or one kept and not
    // handed out since), so none is handed it meanwhile.
    unsafe { VirtualFree(from as *mut _, to - from, MEM_DECOMMIT) };
    diagnostico::soma(&COUNTS[DECOMMIT_NS], started.elapsed().as_nanos() as u64);
    diagnostico::soma(&COUNTS[DECOMMITS], 1);
}

#[cfg(test)]
mod tests {
    use super::Kept;

    #[test]
    fn kept_pages_are_reused_split_and_given_back_oldest_first() {
        let mut k = Kept::new(0x10000);
        let mut gone = Vec::new();
        k.keep(0x1000, 0x5000, |a, b| gone.push((a, b)));
        // Inside a kept range: no commit, and what is around stays.
        assert!(k.take(0x2000, 0x3000, 0x2000, 0x3000));
        assert_eq!(k.bytes, 0x3000);
        // Taken: not there any more.
        assert!(!k.take(0x2000, 0x3000, 0x2000, 0x3000));
        // Two ranges next to each other cover together; a gap does not.
        k.keep(0x2000, 0x3000, |a, b| gone.push((a, b)));
        assert!(k.take(0x1000, 0x5000, 0x1000, 0x5000));
        assert_eq!(k.bytes, 0);
        k.keep(0x1000, 0x2000, |a, b| gone.push((a, b)));
        k.keep(0x3000, 0x4000, |a, b| gone.push((a, b)));
        assert!(!k.take(0x1000, 0x4000, 0x1000, 0x4000));
        assert!(gone.is_empty());
        // Past the limit the oldest go; a range larger than the limit at once.
        k.keep(0x10000, 0x18000, |a, b| gone.push((a, b)));
        k.keep(0x20000, 0x2a000, |a, b| gone.push((a, b)));
        assert_eq!(gone, [(0x10000, 0x18000)]);
        k.keep(0x40000, 0x60000, |a, b| gone.push((a, b)));
        assert_eq!(gone.last(), Some(&(0x40000, 0x60000)));
    }
}

/// Bytes of the heap committed for live allocations now and at most (a
/// page two allocations share counted for each), pages the handler
/// committed for an access outside a live allocation, and commits the host
/// refused; then per frame since the last call, commits, milliseconds in
/// them, decommits and milliseconds in them. `None` while the heap is the
/// title's own commit.
pub(crate) fn figures() -> Option<([u64; 4], [f64; 4])> {
    if RANGE[0].load(Relaxed) == 0 {
        return None;
    }
    let now = crate::queue::presented();
    let frames = now.saturating_sub(FIGURES_FRAME.swap(now, Relaxed)).max(1) as f64;
    let per_frame = [COMMITS, COMMIT_NS, DECOMMITS, DECOMMIT_NS].map(|i| {
        let n = COUNTS[i].swap(0, Relaxed) as f64 / frames;
        if i == COMMIT_NS || i == DECOMMIT_NS { n / 1e6 } else { n }
    });
    Some((std::array::from_fn(|i| COUNTS[i].load(Relaxed)), per_frame))
}

/// Installs the handler for an access of the heap outside a live
/// allocation, once.
fn install() {
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, NTSTATUS};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn outside(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched.
        let r = unsafe { &*(*info).ExceptionRecord };
        if r.ExceptionCode != EXCEPTION_ACCESS_VIOLATION as NTSTATUS || r.NumberParameters < 2 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let (what, at) = (r.ExceptionInformation[0], r.ExceptionInformation[1]);
        if what > 1 || !in_range(at) {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let page = at & !(PAGE - 1);
        // SAFETY: a page of the heap's reservation. No lock is taken: a
        // free giving the same page back at this moment leaves it to fault
        // once more.
        if unsafe { VirtualAlloc(page as *const _, PAGE, MEM_COMMIT, PROTECT.load(Relaxed) as u32) }.is_null() {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        if COUNTS[2].fetch_add(1, Relaxed) < 8 {
            tracing::warn!(
                at = format_args!("{at:#x}"),
                code = format_args!("{:#x}", r.ExceptionAddress as usize),
                write = what == 1,
                "write-combined heap: an access outside a live allocation, its page committed"
            );
        }
        EXCEPTION_CONTINUE_EXECUTION
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: a handler that reads the record it is given and commits
    // memory of ours.
    ONCE.call_once(|| unsafe {
        AddVectoredExceptionHandler(1, Some(outside));
    });
}

#[cfg(test)]
mod commit_tests {
    use super::*;

    #[test]
    fn only_pages_no_neighbour_reaches_are_asked_for() {
        let mut live = BTreeMap::new();
        assert_eq!(uncommitted(&live, 0x10_010, 0x20), (0x10_000, 0x11_000));
        live.insert(0x10_010, 0x20);
        // Inside the neighbour's page: nothing to ask.
        let (from, to) = uncommitted(&live, 0x10_100, 0x100);
        assert!(from >= to);
        // Into the next page: that one only.
        assert_eq!(uncommitted(&live, 0x10_800, 0x1000), (0x11_000, 0x12_000));
        // Below a neighbour that starts mid-page.
        live.insert(0x20_800, 0x100);
        assert_eq!(uncommitted(&live, 0x1F_000, 0x1800), (0x1F_000, 0x20_000));
    }
}
