//! Host copies the slots of a view heap read: how many slots read each, and
//! when one that no slot reads any more may go.
//!
//! The title writes a slot, the card reads it later, and which slots a
//! shader reads nobody is told. So a copy stays while any slot names it (its
//! count, kept as slots change), and one whose count falls to 0 waits until
//! every list recorded before that is done on the card: a list that ran a
//! pass of the heap holds that pass's number ([`Viva`]), and a copy let go
//! at pass `n` goes once no list holds a number below `n`. Nothing is done
//! for the thousands of copies no slot of which changed; each list used to
//! hold every one of them.

use std::collections::{BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use crate::shadow::Shadow;

/// `VODKA_VAGAS=0`: the list of each pass holds every copy, as before.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VODKA_VAGAS").as_deref() != Ok("0"))
}

pub(crate) trait Copia {
    /// Nothing is brought up to date for it: it only has to stay.
    fn so_guarda(&self) -> bool;
    /// The buffer object it is the copy of, by its address.
    fn objeto(&self) -> Option<usize>;
    /// A first slot of a heap reads it, from pass `n` on.
    fn entra(&self, n: u64);
    /// No slot of a heap reads it any more, from pass `n` on.
    fn sai(&self, n: u64);
}

impl Copia for Shadow {
    fn so_guarda(&self) -> bool {
        self.only_held()
    }
    fn objeto(&self) -> Option<usize> {
        self.uploaded_object().map(|o| std::ptr::from_ref(o) as usize)
    }
    fn entra(&self, n: u64) {
        self.vagas.entra(n);
        if let Some(object) = self.uploaded_object() {
            crate::bufobj::entra_em_vaga(object);
        }
    }
    fn sai(&self, n: u64) {
        self.vagas.sai(n);
        if let Some(object) = self.uploaded_object() {
            crate::bufobj::sai_de_vaga(object);
        }
    }
}

#[cfg(test)]
impl Copia for u32 {
    fn so_guarda(&self) -> bool {
        self % 2 == 0
    }
    fn objeto(&self) -> Option<usize> {
        // (Copies 1000 apart are of one object.)
        (self % 4 == 0).then_some((*self % 1000) as usize)
    }
    fn entra(&self, _: u64) {}
    fn sai(&self, _: u64) {}
}

/// Of a copy: the heaps whose slots read it, and the passes it was so in.
pub(crate) struct Marca {
    heaps: AtomicU32,
    /// The first pass it was read in (never raised: a pass between two
    /// stays counts too), and the one it was last let go at.
    desde: AtomicU64,
    ate: AtomicU64,
}

impl Default for Marca {
    fn default() -> Self {
        Self { heaps: AtomicU32::new(0), desde: AtomicU64::new(u64::MAX), ate: AtomicU64::new(0) }
    }
}

impl Marca {
    fn entra(&self, n: u64) {
        self.desde.fetch_min(n, SeqCst);
        self.heaps.fetch_add(1, SeqCst);
    }

    fn sai(&self, n: u64) {
        self.ate.fetch_max(n, SeqCst);
        self.heaps.fetch_sub(1, SeqCst);
    }

    /// Whether a slot may have read it at pass `n`.
    pub(crate) fn em(&self, n: u64) -> bool {
        self.desde.load(SeqCst) <= n && (self.heaps.load(SeqCst) > 0 || n < self.ate.load(SeqCst))
    }
}

struct Fila<T> {
    /// The passes whose lists are not done.
    vivas: BTreeSet<u64>,
    /// What was let go, by the pass it was at, in order.
    soltas: VecDeque<(u64, Vec<Arc<T>>)>,
}

impl<T> Fila<T> {
    const fn new() -> Self {
        Self { vivas: BTreeSet::new(), soltas: VecDeque::new() }
    }

    fn solta(&mut self, n: u64, copias: Vec<Arc<T>>) -> Vec<Vec<Arc<T>>> {
        if !copias.is_empty() {
            debug_assert!(self.soltas.back().is_none_or(|last| last.0 <= n));
            self.soltas.push_back((n, copias));
        }
        self.livres()
    }

    /// What no list on its way can read any more.
    fn livres(&mut self) -> Vec<Vec<Arc<T>>> {
        let first = self.vivas.first().copied().unwrap_or(u64::MAX);
        let mut out = Vec::new();
        while self.soltas.front().is_some_and(|s| s.0 <= first) {
            out.extend(self.soltas.pop_front().map(|s| s.1));
        }
        out
    }
}

static FILA: Mutex<Fila<Shadow>> = Mutex::new(Fila::new());
static PASSADA: AtomicU64 = AtomicU64::new(0);

/// The number of a new pass, above those before. Asked, and given to
/// [`termina`] or [`solta`], under the one lock over the heaps' slots, so
/// the numbers reach the queue in order.
pub(crate) fn passada() -> u64 {
    PASSADA.fetch_add(1, SeqCst) + 1
}

/// How many passes wait for their lists, how many of the last ones back the
/// first of them is, and how many copies wait (for the log).
pub(crate) fn espera() -> (usize, u64, usize) {
    let fila = FILA.lock().unwrap_or_else(|e| e.into_inner());
    let first = fila.vivas.first().copied();
    let back = first.map_or(0, |n| PASSADA.load(SeqCst).saturating_sub(n));
    (fila.vivas.len(), back, fila.soltas.iter().map(|s| s.1.len()).sum())
}

/// A list's hold of the copies the slots read at a pass, until it is done.
pub(crate) struct Viva(u64);

impl Viva {
    pub(crate) fn passada(&self) -> u64 {
        self.0
    }
}

impl Drop for Viva {
    fn drop(&mut self) {
        let livres = {
            let mut fila = FILA.lock().unwrap_or_else(|e| e.into_inner());
            fila.vivas.remove(&self.0);
            fila.livres()
        };
        drop(livres);
    }
}

/// Pass `n` is over and let go of `copias`: its list's hold.
pub(crate) fn termina(n: u64, copias: Vec<Arc<Shadow>>) -> Viva {
    let livres = {
        let mut fila = FILA.lock().unwrap_or_else(|e| e.into_inner());
        fila.vivas.insert(n);
        fila.solta(n, copias)
    };
    drop(livres);
    Viva(n)
}

/// A heap went, and its slots let go of `copias` at `n`.
pub(crate) fn solta(n: u64, copias: Vec<Arc<Shadow>>) {
    let livres = FILA.lock().unwrap_or_else(|e| e.into_inner()).solta(n, copias);
    drop(livres);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_goes_when_the_lists_recorded_before_it_was_let_go_are_done() {
        let mut fila = Fila::<u32>::new();
        let copy = Arc::new(7u32);
        let weak = Arc::downgrade(&copy);
        fila.vivas.extend([1, 2, 3]);
        // Let go at pass 3: the lists of passes 1 and 2 may read it still.
        assert!(fila.solta(3, vec![copy]).is_empty());
        fila.vivas.remove(&2);
        assert!(fila.livres().is_empty() && weak.strong_count() == 1);
        fila.vivas.remove(&1);
        assert_eq!(fila.livres().len(), 1);
        assert_eq!(weak.strong_count(), 0);
        // Nothing on its way: at once.
        fila.vivas.clear();
        assert_eq!(fila.solta(4, vec![Arc::new(8)]).len(), 1);
    }

    #[test]
    fn a_copy_is_named_by_the_passes_it_was_in() {
        let m = Marca::default();
        assert!(!m.em(5));
        m.entra(5);
        assert!(!m.em(4) && m.em(5) && m.em(9));
        m.entra(6);
        m.sai(8);
        assert!(m.em(9));
        m.sai(10);
        assert!(m.em(9) && !m.em(10));
        m.entra(12);
        assert!(m.em(12) && !m.em(4));
    }
}
