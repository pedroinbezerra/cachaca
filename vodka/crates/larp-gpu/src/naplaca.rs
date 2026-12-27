//! O objeto que o jogo reescreve a cada quadro (`crate::bufobj`) escrito direto na memória da placa: a trava de
//! escrita entrega ao jogo o endereço da cópia mapeada (`crate::shadow`'s `objdirect`) no lugar do endereço da RAM.
//! No fechamento não há nada a ler, comparar ou copiar.
//!
//! Um objeto só muda depois de [`MEDIDOS`] fechamentos, sem envio a caminho, e sem que a camada tenha lido os bytes dele
//! na RAM. Dali em diante a verdade é a placa, e a RAM fica velha. Quem precisar dos bytes na
//! RAM (uma leitura da camada, uma trava de leitura, a saída da classe) passa antes por [`barra`], que os traz de volta
//! uma vez e deixa o objeto na RAM para sempre: ler a placa pelo processador é cerca de 150 vezes mais lento.
//!
//! A ordem entre o que o jogo escreve e o que a placa lê é a do console, onde essa memória também é uma só: o jogo não
//! reescreve o que uma lista ainda por rodar vai ler.
//!
//! O próprio jogo pode reler o que escreve. Isso aparece no tempo entre abrir e fechar a trava: se ele cresce muito em
//! relação ao que era na RAM, o objeto volta para ela.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::bufobj::Object;
use crate::shadow::Shadow;

/// Fechamentos na RAM antes de mudar: dão o tempo normal da trava aberta.
const MEDIDOS: u64 = 60;
/// De quantos em quantos fechamentos na placa os lentos são julgados, e quantos lentos trazem o objeto de volta.
const JULGA: u64 = 128;
const LENTOS: u64 = 32;
/// Lento: mais de quatro vezes o normal e mais isto, em nanossegundos.
const FOLGA_NS: u64 = 20_000;

const NA_RAM: u8 = 0;
const NA_PLACA: u8 = 1;
const BARRADO: u8 = 2;

/// O que cada objeto tem.
#[derive(Default)]
pub(crate) struct Estado {
    onde: AtomicU8,
    /// Quando a última trava abriu; fechamentos e nanossegundos abertos na RAM; fechamentos e lentos na placa.
    abriu: AtomicU64,
    na_ram: [AtomicU64; 2],
    julgados: [AtomicU64; 2],
    /// A camada leu os bytes dele na RAM.
    lido: AtomicBool,
    placa: Mutex<Option<Placa>>,
}

struct Placa {
    /// Mantém a cópia viva. O ciclo com o objeto se desfaz em [`larga`] ou [`barra`].
    _copia: Option<Arc<Shadow>>,
    mapa: usize,
    /// Travas de escrita abertas com o endereço da placa.
    abertas: u32,
}

impl Estado {
    fn placa(&self) -> MutexGuard<'_, Option<Placa>> {
        self.placa.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Uma trava ficou aberta `ns` na placa: se o objeto deve voltar para a RAM.
    fn devagar(&self, ns: u64) -> bool {
        let [vezes, soma] = self.na_ram.each_ref().map(|c| c.load(Relaxed));
        let lentos = match ns > 4 * soma / vezes.max(1) + FOLGA_NS {
            true => self.julgados[1].fetch_add(1, Relaxed) + 1,
            false => self.julgados[1].load(Relaxed),
        };
        if self.julgados[0].fetch_add(1, Relaxed) + 1 == JULGA {
            self.julgados.iter().for_each(|c| c.store(0, Relaxed));
        }
        lentos >= LENTOS
    }

    pub(crate) fn barrado(&self) -> bool {
        self.onde.load(Acquire) == BARRADO
    }

    pub(crate) fn na_placa(&self) -> bool {
        self.onde.load(Acquire) == NA_PLACA
    }
}

/// Os blocos de 64 KiB (abaixo de 1 TiB) onde há objeto com cópia mapeada: a pergunta que a camada faz a cada leitura.
static BLOCOS: [AtomicU64; 1 << 18] = [const { AtomicU64::new(0) }; 1 << 18];

/// Objetos na placa agora, fechamentos e bytes escritos direto, objetos trazidos de volta e, deles, por lentidão (modo
/// de desenvolvedor).
static CONTAS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

fn agora() -> u64 {
    static ZERO: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    ZERO.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64
}

/// O objeto ganhou uma cópia mapeada.
pub(crate) fn mapeado(objeto: &Object) {
    for b in objeto.start >> 16..=(objeto.start + objeto.len.max(1) - 1) >> 16 {
        if let Some(bits) = BLOCOS.get(b / 64) {
            bits.fetch_or(1 << (b % 64), Relaxed);
        }
    }
}

/// A camada vai ler os `len` bytes da memória do jogo em `at`, agora ou no envio.
#[inline]
pub(crate) fn vai_ler(at: usize, len: usize) {
    let (de, ate) = (at >> 16, (at + len.max(1) - 1) >> 16);
    if (de..=ate).any(|b| BLOCOS.get(b / 64).is_some_and(|bits| bits.load(Relaxed) >> (b % 64) & 1 != 0)) {
        le(at, len);
    }
}

#[cold]
fn le(at: usize, len: usize) {
    // Só os que ainda podem mudar: os barrados (quase sempre todos, num endereço reaproveitado) ficam de fora, e a
    // lista vazia não aloca.
    for objeto in crate::bufobj::over_unbarred(at, len) {
        objeto.na_placa.lido.store(true, Relaxed);
        barra(&objeto);
    }
}

/// Uma trava de escrita no objeto acaba de abrir, com o endereço `ptr` dele: o endereço a entregar no lugar.
pub(crate) fn abre(objeto: &Arc<Object>, ptr: usize) -> Option<usize> {
    let e = &objeto.na_placa;
    let dentro = ptr.checked_sub(objeto.start).filter(|&d| d < objeto.len)?;
    let onde = e.onde.load(Acquire);
    if onde != BARRADO {
        e.abriu.store(agora().max(1), Relaxed);
    }
    match onde {
        BARRADO => return None,
        NA_RAM => {
            // (A trava que abriu já está na conta.)
            if e.na_ram[0].load(Relaxed) < MEDIDOS || e.lido.load(Relaxed) || objeto.locks_open() != 1 {
                return None;
            }
            let copia = crate::shadow::object_copy(objeto)?;
            let mapa = crate::shadow::object_quiet(&copia, || {
                let mut placa = e.placa();
                let Some(mapa) = crate::shadow::object_map(&copia) else { return None };
                if e.onde.load(Relaxed) != NA_RAM {
                    return None;
                }
                *placa = Some(Placa { _copia: Some(copia.clone()), mapa, abertas: 0 });
                e.onde.store(NA_PLACA, Release);
                Some(mapa)
            });
            mapa?;
            // Uma leitura anotada entre a pergunta e a mudança.
            if e.lido.load(SeqCst) {
                barra(objeto);
                return None;
            }
            diagnostico::soma(&CONTAS[0], 1);
            confere(objeto, true);
        }
        _ => {}
    }
    let mut placa = e.placa();
    if e.onde.load(Relaxed) != NA_PLACA {
        return None;
    }
    let p = placa.as_mut()?;
    p.abertas += 1;
    Some(p.mapa + dentro)
}

/// A trava com o endereço `ptr` vai fechar: se era o da placa, o endereço da RAM que o jogo conhece.
pub(crate) fn fecha(objeto: &Object, ptr: usize) -> Option<usize> {
    let e = &objeto.na_placa;
    let onde = e.onde.load(Acquire);
    let abriu = if onde == BARRADO { 0 } else { e.abriu.swap(0, Relaxed) };
    let aberta = if abriu == 0 { 0 } else { agora().saturating_sub(abriu) };
    if onde == NA_RAM {
        if abriu == 0 {
            return None;
        }
        e.na_ram[1].fetch_add(aberta, Relaxed);
        e.na_ram[0].fetch_add(1, Relaxed);
        return None;
    }
    let mut placa = e.placa();
    let p = placa.as_mut()?;
    let dentro = ptr.checked_sub(p.mapa).filter(|&d| d < objeto.len)?;
    p.abertas = p.abertas.saturating_sub(1);
    let devagar = e.onde.load(Relaxed) == NA_PLACA && e.devagar(aberta);
    diagnostico::soma(&CONTAS[1], 1);
    diagnostico::soma(&CONTAS[2], objeto.len as u64);
    if e.onde.load(Relaxed) == BARRADO {
        // Barrado com a trava aberta: o que o jogo escreveu desde então está só na placa.
        traz(p.mapa, objeto);
        if p.abertas == 0 {
            *placa = None;
        }
    }
    drop(placa);
    if devagar {
        diagnostico::soma(&CONTAS[4], 1);
        barra(objeto);
    }
    Some(objeto.start + dentro)
}

/// Os bytes voltam à RAM, e o objeto não muda mais.
pub(crate) fn barra(objeto: &Object) {
    let e = &objeto.na_placa;
    if e.onde.load(Acquire) == BARRADO {
        return;
    }
    let mut placa = e.placa();
    if e.onde.load(Relaxed) == NA_PLACA {
        confere(objeto, false);
        if let Some(p) = placa.as_ref() {
            traz(p.mapa, objeto);
            if p.abertas == 0 {
                *placa = None;
            }
        }
        diagnostico::tira(&CONTAS[0], 1);
        diagnostico::soma(&CONTAS[3], 1);
    }
    e.onde.store(BARRADO, Release);
}

/// O objeto vai ganhar outra cópia, feita da RAM.
pub(crate) fn barra_se_na_placa(objeto: &Object) {
    if objeto.na_placa.na_placa() {
        barra(objeto);
    }
}

/// O jogo soltou o objeto: a memória dele não é mais lida.
pub(crate) fn larga(objeto: &Object) {
    let e = &objeto.na_placa;
    let velha = {
        let mut placa = e.placa();
        if e.onde.swap(BARRADO, AcqRel) == NA_PLACA {
            confere(objeto, false);
            diagnostico::tira(&CONTAS[0], 1);
        }
        placa.take()
    };
    drop(velha);
}

fn traz(mapa: usize, objeto: &Object) {
    // SAFETY: a cópia está mapeada por inteiro e viva, e a memória do objeto é dele até ser solto.
    unsafe { copia_da_placa(mapa as *const u8, objeto.start as *mut u8, objeto.len) };
}

/// Lê memória da placa em linhas inteiras, o jeito menos lento.
///
/// # Safety
/// `len` bytes legíveis em `de`, alinhado a 32, e graváveis em `para`.
pub(crate) unsafe fn copia_da_placa(de: *const u8, para: *mut u8, len: usize) {
    #[target_feature(enable = "avx2")]
    unsafe fn linhas(de: *const u8, para: *mut u8, len: usize) {
        use std::arch::x86_64::*;
        // SAFETY: pelo contrato da função de fora.
        unsafe {
            for at in (0..len).step_by(32) {
                _mm256_storeu_si256(para.add(at).cast(), _mm256_stream_load_si256(de.add(at).cast()));
            }
        }
    }
    let inteiras = if de as usize % 32 == 0 && std::arch::is_x86_feature_detected!("avx2") { len & !31 } else { 0 };
    // SAFETY: AVX2 conferido; dentro dos `len` bytes.
    unsafe {
        std::arch::x86_64::_mm_mfence();
        linhas(de, para, inteiras);
        std::ptr::copy_nonoverlapping(de.add(inteiras), para.add(inteiras), len - inteiras);
    }
}

/// `VODKA_CONFERE_PLACA=1`, no modo de desenvolvedor: a RAM de um objeto que está na placa não pode ser tocada, e quem
/// tocar aparece no registro de quedas.
fn confere(objeto: &Object, fecha: bool) {
    static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*L.get_or_init(|| diagnostico::ligado() && std::env::var("VODKA_CONFERE_PLACA").is_ok_and(|v| v.trim() == "1")) {
        return;
    }
    use windows_sys::Win32::System::Memory::{PAGE_NOACCESS, PAGE_READWRITE, VirtualProtect};
    let (de, ate) = (objeto.start.next_multiple_of(4096), (objeto.start + objeto.len) & !4095);
    if de < ate {
        let mut antes = 0;
        // SAFETY: páginas inteiras do objeto; é o teste que quer a falha.
        unsafe { VirtualProtect(de as *const _, ate - de, if fecha { PAGE_NOACCESS } else { PAGE_READWRITE }, &mut antes) };
    }
}

pub(crate) fn linha(frames: f64) {
    let [n, trazidos, lentos] = [&CONTAS[0], &CONTAS[3], &CONTAS[4]].map(|c| c.load(Relaxed));
    let [vezes, bytes] = [&CONTAS[1], &CONTAS[2]].map(|c| c.swap(0, Relaxed) as f64 / frames);
    if n + trazidos > 0 {
        tracing::info!(
            "objetos escritos direto na placa: {n} agora, {vezes:.1} fechamentos e {:.2} MB por quadro; {trazidos} trazidos de volta, {lentos} deles por lentidao",
            bytes / 1e6
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[repr(align(64))]
    struct Mem([u8; 4096]);

    fn objeto(ram: &mut Mem, len: usize) -> Arc<Object> {
        Object::new(ram.0.as_mut_ptr() as usize, len, 0, 0, crate::bufobj::Heap::WcHeap, false, false)
    }

    fn poe(o: &Object, placa: &mut Mem) {
        *o.na_placa.placa() = Some(Placa { _copia: None, mapa: placa.0.as_mut_ptr() as usize, abertas: 0 });
        o.na_placa.onde.store(NA_PLACA, Release);
    }

    #[test]
    fn o_que_foi_escrito_na_placa_volta_inteiro() {
        for len in [1, 31, 32, 100, 4096] {
            let (mut ram, mut placa) = (Mem([1; 4096]), Mem([2; 4096]));
            let o = objeto(&mut ram, len);
            assert_eq!(abre(&o, o.start), None, "ainda na RAM");
            poe(&o, &mut placa);
            let p = abre(&o, o.start + len - 1).unwrap();
            assert_eq!(p, placa.0.as_ptr() as usize + len - 1);
            // SAFETY: o endereço acima está na memória do teste.
            unsafe { (p as *mut u8).write_volatile(7) };
            // Barrado com a trava aberta, e escrito de novo antes de fechar.
            barra(&o);
            // SAFETY: como acima.
            assert_eq!(unsafe { ((o.start + len - 1) as *const u8).read_volatile() }, 7);
            // SAFETY: como acima.
            unsafe { (p as *mut u8).write_volatile(9) };
            assert_eq!(fecha(&o, p), Some(o.start + len - 1));
            // SAFETY: como acima.
            let agora = unsafe { std::slice::from_raw_parts(o.start as *const u8, len) };
            assert!(agora[..len - 1].iter().all(|&b| b == 2) && agora[len - 1] == 9);
            assert!(ram.0[len..].iter().all(|&b| b == 1), "nada alem do objeto");
            assert!(o.na_placa.placa().is_none());
            assert_eq!(abre(&o, o.start), None, "barrado para sempre");
            assert_eq!(fecha(&o, o.start), None);
        }
    }

    #[test]
    fn um_objeto_que_o_jogo_rele_volta_para_a_ram() {
        let (mut ram, mut placa) = (Mem([1; 4096]), Mem([2; 4096]));
        let o = objeto(&mut ram, 4096);
        o.na_placa.na_ram[0].store(60, Relaxed);
        o.na_placa.na_ram[1].store(60_000, Relaxed);
        poe(&o, &mut placa);
        // Um lento de vez em quando é a máquina, não o jogo.
        for i in 0..10 * JULGA {
            assert!(!o.na_placa.devagar(if i % 8 == 0 { 1 << 30 } else { 5_000 }));
        }
        while agora() < 1_000_000 {}
        let voltou = (0..JULGA).position(|_| {
            let p = abre(&o, o.start).unwrap();
            o.na_placa.abriu.store(1, Relaxed);
            assert_eq!(fecha(&o, p), Some(o.start));
            !o.na_placa.na_placa()
        });
        assert!(voltou.is_some_and(|n| n <= LENTOS as usize), "{voltou:?}");
        assert!(ram.0.iter().all(|&b| b == 2));
    }

    #[test]
    fn duas_travas_e_um_objeto_solto() {
        let (mut ram, mut placa) = (Mem([1; 4096]), Mem([2; 4096]));
        let o = objeto(&mut ram, 4096);
        poe(&o, &mut placa);
        let (a, b) = (abre(&o, o.start).unwrap(), abre(&o, o.start + 64).unwrap());
        assert_eq!(b - a, 64);
        assert_eq!(fecha(&o, a), Some(o.start));
        assert!(o.na_placa.na_placa());
        larga(&o);
        assert_eq!(fecha(&o, b), None);
        assert!(ram.0.iter().all(|&x| x == 1), "solto: nada volta");
    }
}
