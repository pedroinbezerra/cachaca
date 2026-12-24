//! Um mapa que só cresce: achar não pega tranca nem memória. Serve às views de
//! uma imagem, aos samplers e às estruturas de raios de um buffer.
use std::hash::{BuildHasher, BuildHasherDefault, Hash, Hasher};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, Ordering::*};

/// Uma multiplicação por palavra: as chaves são pequenas e nossas, não
/// precisam do SipHash. Só escolhe o balde.
#[derive(Default)]
struct Mistura(u64);
impl Hasher for Mistura {
    fn write(&mut self, b: &[u8]) {
        for p in b.chunks(8) {
            let mut x = [0; 8];
            x[..p.len()].copy_from_slice(p);
            self.0 = (self.0.rotate_left(5) ^ u64::from_le_bytes(x)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn finish(&self) -> u64 {
        // Os bits de cima são os bem misturados.
        self.0 >> 32
    }
}

struct No<K, V> {
    chave: K,
    valor: V,
    outro: *mut No<K, V>,
}
pub struct Mapa<K, V, const N: usize>([AtomicPtr<No<K, V>>; N]);
// SAFETY: um nó publicado não muda mais até o mapa sair.
unsafe impl<K: Send, V: Send, const N: usize> Send for Mapa<K, V, N> {}
// SAFETY: a mesma.
unsafe impl<K: Sync + Send, V: Sync + Send, const N: usize> Sync for Mapa<K, V, N> {}

impl<K: Copy + Eq + Hash, V: Copy, const N: usize> Mapa<K, V, N> {
    pub const fn novo() -> Self {
        Mapa([const { AtomicPtr::new(null_mut()) }; N])
    }
    fn balde(&self, k: &K) -> &AtomicPtr<No<K, V>> {
        &self.0[BuildHasherDefault::<Mistura>::default().hash_one(k) as usize % N]
    }
    fn procura(mut p: *mut No<K, V>, ate: *mut No<K, V>, k: &K) -> Option<V> {
        while p != ate {
            // SAFETY: nós publicados vivem tanto quanto o mapa.
            let n = unsafe { &*p };
            if n.chave == *k {
                return Some(n.valor);
            }
            p = n.outro;
        }
        None
    }
    pub fn acha(&self, k: &K) -> Option<V> {
        Self::procura(self.balde(k).load(Acquire), null_mut(), k)
    }
    /// Se duas threads criam o mesmo, a segunda desfaz o dela.
    pub fn acha_ou<E>(&self, k: K, cria: impl FnOnce() -> Result<V, E>, desfaz: impl FnOnce(V)) -> Result<V, E> {
        let b = self.balde(&k);
        let mut topo = b.load(Acquire);
        if let Some(v) = Self::procura(topo, null_mut(), &k) {
            return Ok(v);
        }
        let valor = cria()?;
        let no = Box::into_raw(Box::new(No { chave: k, valor, outro: topo }));
        while let Err(novo) = b.compare_exchange(topo, no, AcqRel, Acquire) {
            if let Some(v) = Self::procura(novo, topo, &k) {
                // SAFETY: o nó não foi publicado.
                drop(unsafe { Box::from_raw(no) });
                desfaz(valor);
                return Ok(v);
            }
            topo = novo;
            // SAFETY: a mesma.
            unsafe { (*no).outro = topo };
        }
        Ok(valor)
    }
}
impl<K, V, const N: usize> Mapa<K, V, N> {
    pub fn drena(&mut self, mut f: impl FnMut(V)) {
        for b in &mut self.0 {
            let mut p = std::mem::replace(b.get_mut(), null_mut());
            while !p.is_null() {
                // SAFETY: ninguém mais tem o mapa; cada nó sai uma vez.
                let n = *unsafe { Box::from_raw(p) };
                p = n.outro;
                f(n.valor);
            }
        }
    }
}
impl<K, V, const N: usize> Drop for Mapa<K, V, N> {
    fn drop(&mut self) {
        self.drena(drop);
    }
}
