//! O modo de desenvolvedor: a chave única de tudo o que mede, confere ou sonda.
//!
//! Desligado (o padrão ao jogar), nenhum relógio é lido, nenhum contador de relato é somado e as variáveis de
//! diagnóstico não existem para o programa. O Lançador liga com `VODKA_DEV=1` (opção "Habilitar modo de
//! desenvolvedor").
//!
//! Para acrescentar um diagnóstico:
//! 1. Uma medição usa [`Relogio`] no lugar de `Instant` e [`soma`], [`tira`] ou [`maior`] no lugar de `fetch_add`,
//!    `fetch_sub` ou `fetch_max`. Qualquer outro trabalho fica dentro de `if diagnostico::ligado()`.
//! 2. Uma variável de ambiente nova entra em [`VARIAVEIS`]; a leitura continua sendo `std::env::var`.
//! 3. O que for pesado mesmo com a chave ligada pede também a variável própria.
//! 4. Se alguma decisão do programa depende do valor, não é diagnóstico: use `Instant` e o contador direto.

use std::ops::Sub;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Liga o modo de desenvolvedor quando vale `1`.
pub const CHAVE: &str = "VODKA_DEV";

/// Valor da chave para medir por fora o jogo como ele roda com o modo desligado: nada mede, mas as variáveis (o roteiro
/// de comandos, as fotos) continuam valendo.
pub const POR_FORA: &str = "medir";

/// Nasce ligada, para os testes verem os contadores; o programa a acerta em [`inicia`].
static LIGADO: AtomicBool = AtomicBool::new(true);

/// Se o modo de desenvolvedor está ligado. Não muda depois de [`inicia`].
#[inline(always)]
pub fn ligado() -> bool {
    LIGADO.load(Relaxed)
}

/// Lê a chave e, com o modo desligado, tira do ambiente todas as [`VARIAVEIS`]. `sempre` é para as compilações de
/// diagnóstico, em que o modo não desliga.
///
/// # Safety
/// Só no começo do programa, antes de haver outra thread: mexe nas variáveis de ambiente.
pub unsafe fn inicia(sempre: bool) {
    let chave = std::env::var(CHAVE).unwrap_or_default();
    let ligado = sempre || chave.trim() == "1";
    LIGADO.store(ligado, Relaxed);
    if !ligado && chave.trim() != POR_FORA {
        for nome in VARIAVEIS {
            // SAFETY: não há outra thread, pelo contrato desta função.
            unsafe { std::env::remove_var(nome) };
        }
    }
}

/// Um instante que só é lido com o modo ligado; desligado, todo tempo medido é zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Relogio(Option<Instant>);

impl Relogio {
    #[inline(always)]
    pub fn agora() -> Self {
        Self(ligado().then(Instant::now))
    }

    #[inline(always)]
    pub fn elapsed(&self) -> Duration {
        self.0.map_or(Duration::ZERO, |t| t.elapsed())
    }
}

impl Sub for Relogio {
    type Output = Duration;

    #[inline(always)]
    fn sub(self, antes: Self) -> Duration {
        match (self.0, antes.0) {
            (Some(depois), Some(antes)) => depois.saturating_duration_since(antes),
            _ => Duration::ZERO,
        }
    }
}

/// Os contadores que [`soma`], [`tira`] e [`maior`] aceitam.
pub trait Contador {
    type Valor;
    fn soma(&self, n: Self::Valor);
    fn tira(&self, n: Self::Valor);
    fn maior(&self, n: Self::Valor);
}

macro_rules! contador {
    ($($tipo:ty: $valor:ty),*) => {$(
        impl Contador for $tipo {
            type Valor = $valor;
            #[inline(always)]
            fn soma(&self, n: $valor) {
                self.fetch_add(n, Relaxed);
            }
            #[inline(always)]
            fn tira(&self, n: $valor) {
                self.fetch_sub(n, Relaxed);
            }
            #[inline(always)]
            fn maior(&self, n: $valor) {
                self.fetch_max(n, Relaxed);
            }
        }
    )*};
}
contador!(AtomicU32: u32, AtomicU64: u64, AtomicUsize: usize, AtomicI64: i64);

/// Soma `n` a um contador que só relatos leem.
#[inline(always)]
pub fn soma<C: Contador>(contador: &C, n: C::Valor) {
    if ligado() {
        contador.soma(n);
    }
}

/// Tira `n` de um contador que só relatos leem.
#[inline(always)]
pub fn tira<C: Contador>(contador: &C, n: C::Valor) {
    if ligado() {
        contador.tira(n);
    }
}

/// Guarda o maior valor visto por um contador que só relatos leem.
#[inline(always)]
pub fn maior<C: Contador>(contador: &C, n: C::Valor) {
    if ligado() {
        contador.maior(n);
    }
}

/// As variáveis de diagnóstico, em ordem. Com o modo desligado o Lançador não as passa e o programa não as vê.
pub const VARIAVEIS: &[&str] = &[
    "LARP_AFTERMATH",
    "LARP_AFTERMATH_PATH",
    "LARP_ALIAS_POOL_DUMP",
    "LARP_ASK_WHY",
    "LARP_AUDIO_TIMING",
    "LARP_CAPTURE",
    "LARP_CAPTURE_FRAMES",
    "LARP_CAPTURE_FULLRES",
    "LARP_CAPTURE_SCENE",
    "LARP_CAPTURE_WORLD",
    "LARP_CAPTURE_WORLD_EVERY",
    "LARP_CARD_CLOCK",
    "LARP_CARD_TIMES",
    "LARP_CLZERO_STATS",
    "LARP_COMPACT_TIMING",
    "LARP_D3D12_DEBUG",
    "LARP_D3D12_DRED",
    "LARP_D3D12_GBV",
    "LARP_DSTORAGE_CACHE_CHECK",
    "LARP_DUMP_DRAW_BYTES",
    "LARP_DUMP_TARGETS",
    "LARP_EMIT_DUMP",
    "LARP_GPU_TIMING",
    "LARP_HAPTICS_LOG",
    "LARP_HEAP_CHECK",
    "LARP_HITCH_MS",
    "LARP_INFLATE_STATS",
    "LARP_INPUT_SCRIPT",
    "LARP_KEPT_CHECK",
    "LARP_LIGHTING_PROF",
    "LARP_LOG_FENCE_WAITS",
    "LARP_LOG_STREAM_PRESSURE",
    "LARP_LOG_TICKS",
    "LARP_LOOP_REPORT",
    "LARP_MEM_LOG",
    "LARP_MIXER_CADENCE",
    "LARP_NAME_OBJECTS",
    "LARP_NOTE_BUFFERS",
    "LARP_PAD_EFFECTS_LOG",
    "LARP_PIX",
    "LARP_PSO_BIND_TRACE_US",
    "LARP_RECORD",
    "LARP_RECORD_BACKLOG_MB",
    "LARP_RECORD_CHUNK_MB",
    "LARP_RECORD_CONSTANTS",
    "LARP_RECORD_COPIES",
    "LARP_RECORD_CROP",
    "LARP_RECORD_DEPTH",
    "LARP_RECORD_FIRST",
    "LARP_RECORD_FLASH",
    "LARP_RECORD_POOL_MB",
    "LARP_RECORD_RING_MB",
    "LARP_RECORD_TOGGLE_GB",
    "LARP_REPLAY_UNPACED",
    "LARP_SHADER_NAMES",
    "LARP_SHADER_SAVE",
    "LARP_STACKS",
    "LARP_STREAMED_FINAL_CHECK",
    "LARP_SYNC_LOG",
    "LARP_TABLE_REPLAY_AFTER",
    "LARP_TABLE_REPLAY_CAPTURE",
    "LARP_THIN_TRACE_MS",
    "LARP_TRACE_FOV",
    "LARP_TRACY_FINE",
    "LARP_TRACY_WAIT",
    "LARP_WATCH_PICKS",
    "LARP_WCHEAP_FINAL_CHECK",
    "LARP_WRITERS",
    "VODKA_CONFERE_PLACA",
    "VODKA_CONTA_SOBRA",
    "VODKA_DENTRO",
    "VODKA_ENXUGA",
    "VODKA_FALHA",
    "VODKA_PASSOS",
    "VODKA_PAUSAS",
    "VODKA_RASTRO",
    "VODKA_RELOGIO",
    "VODKA_RELOGIO_CONTA",
    "VODKA_RELOGIO_FINO",
    "VODKA_RELOGIO_SALVA",
    "VODKA_RELOGIO_SEM_PIXELS",
    "VODKA_REPETICAO",
    "VODKA_TEMPOS",
];

#[cfg(test)]
mod testes {
    use super::*;

    /// Um teste só para isto: a chave e o ambiente são do processo inteiro.
    #[test]
    fn desligado_nada_mede_e_as_variaveis_somem() {
        let c = AtomicU64::new(0);
        soma(&c, 2);
        assert_eq!(c.load(Relaxed), 2);
        // SAFETY: é o único teste que lê ou muda o ambiente.
        unsafe {
            std::env::set_var(VARIAVEIS[0], "1");
            std::env::remove_var(CHAVE);
            inicia(false);
        }
        assert!(!ligado());
        assert!(std::env::var_os(VARIAVEIS[0]).is_none());
        let t = Relogio::agora();
        assert_eq!((t.elapsed(), Relogio::agora() - t), (Duration::ZERO, Duration::ZERO));
        soma(&c, 2);
        maior(&c, 9);
        tira(&c, 1);
        assert_eq!(c.load(Relaxed), 2);
        // SAFETY: como acima.
        unsafe {
            std::env::set_var(CHAVE, POR_FORA);
            std::env::set_var(VARIAVEIS[0], "1");
            inicia(false);
        }
        assert!(!ligado() && std::env::var_os(VARIAVEIS[0]).is_some());
        // SAFETY: como acima.
        unsafe {
            std::env::set_var(CHAVE, "1");
            std::env::set_var(VARIAVEIS[0], "1");
            inicia(false);
        }
        assert!(ligado());
        assert!(std::env::var_os(VARIAVEIS[0]).is_some());
        assert!(Relogio::agora().0.is_some());
    }

    #[test]
    fn variaveis_em_ordem_e_sem_repetir() {
        assert!(VARIAVEIS.windows(2).all(|p| p[0] < p[1]));
        assert!(!VARIAVEIS.contains(&CHAVE));
    }
}
