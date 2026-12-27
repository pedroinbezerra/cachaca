//! What the translation of the title's lists spends its time on, by stage,
//! and how much of it is the work of the frame before done again. Counted
//! only when asked (`VODKA_DENTRO=1`; `=2` counts the kinds of promoted views
//! too, which costs more): a report, not a default. Apart from the card's time
//! (`LARP_CARD_TIMES`), whose marks on every draw weigh on what is timed here.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Stages timed, each with all that runs inside it.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum T {
    Translate,
    Draw,
    Dispatch,
    Bind,
    Tables,
    Stand,
    Promoted,
    Indirect,
    Calls,
    Before,
    Captures,
    BytesOf,
    EntryOf,
    PSrv,
    PTable,
    UserData,
    Roots,
    PCbv,
    Uavs,
    Finish,
    OfConstants,
    OfEntries,
    OfRest,
    Census,
    Put,
    Lay,
    PRead,
    PBundle,
    PUav,
    PCopy,
    PMiss,
    KReset,
    KClose,
    KBarrier,
    KClear,
    KTexture,
    KWait,
    KRest,
    LOpen,
    LSettle,
    LFills,
    LBack,
    LNative,
}
const TIMES: usize = T::LNative as usize + 1;

/// Events counted.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum C {
    Stages,
    Eligible,
    Hits,
    Resets,
    ByList,
    ByRefresh,
    ByStageSeq,
    ByMoved,
    ByPublished,
    ByTexture,
    ByObjects,
    ByLive,
    ByHeap,
    Tables,
    TablesFrame,
    TablesBefore,
    Entries,
    EntriesFrame,
    MemoHits,
    MemoAbsent,
    MemoUnready,
    UnCarried,
    UnShape,
    UnNamed,
    UnWriteTexture,
    UnWriteBuffer,
    UnTexture,
    UnTexturePlaced,
    UnBuffer,
    UnBufferPlaced,
    MemoResets,
    MemoByList,
    MemoBySeq,
    MemoByMoved,
    MemoByPublished,
    EntriesBefore,
    PStages,
    PStagesLast,
    PStagesFour,
    PViews,
    PViewsLast,
    PBundles,
    PBundlesLast,
}
const COUNTS: usize = C::PBundlesLast as usize + 1;

static TICKS: [AtomicU64; TIMES] = [const { AtomicU64::new(0) }; TIMES];
static CALLS: [AtomicU64; TIMES] = [const { AtomicU64::new(0) }; TIMES];
static N: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

fn level() -> u8 {
    static LEVEL: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *LEVEL.get_or_init(|| std::env::var("VODKA_DENTRO").ok().and_then(|v| v.parse().ok()).unwrap_or(0))
}

#[inline(always)]
pub(crate) fn on() -> bool {
    level() != 0
}

/// Whether the kinds of promoted views are counted.
#[inline(always)]
pub(crate) fn kinds() -> bool {
    level() > 1
}

#[inline(always)]
fn ticks() -> u64 {
    // SAFETY: every x86-64 has it.
    unsafe { std::arch::x86_64::_rdtsc() }
}

thread_local! {
    static MINE: [std::cell::Cell<(u64, u64)>; TIMES] = const { [const { std::cell::Cell::new((0, 0)) }; TIMES] };
}

pub(crate) struct Timed(Option<(T, u64)>);

/// Times until the end of the scope it is kept in.
#[inline(always)]
pub(crate) fn time(t: T) -> Timed {
    Timed(on().then(|| (t, ticks())))
}

impl Drop for Timed {
    #[inline(always)]
    fn drop(&mut self) {
        if let Some((t, from)) = self.0 {
            let took = ticks().wrapping_sub(from);
            // Each thread adds up its own: a shared count would cost more
            // than what it times. Handed over with each chunk translated.
            MINE.with(|m| {
                let (sum, calls) = m[t as usize].get();
                m[t as usize].set((sum + took, calls + 1));
                if matches!(t, T::Translate) {
                    for (i, c) in m.iter().enumerate() {
                        let (sum, calls) = c.replace((0, 0));
                        TICKS[i].fetch_add(sum, Relaxed);
                        CALLS[i].fetch_add(calls, Relaxed);
                    }
                }
            });
        }
    }
}

#[inline(always)]
pub(crate) fn count(c: C) {
    if on() {
        N[c as usize].fetch_add(1, Relaxed);
    }
}

/// Counts each of `why` that holds.
#[inline(always)]
pub(crate) fn reasons(why: &[(bool, C)]) {
    if on() {
        for &(holds, c) in why {
            if holds {
                N[c as usize].fetch_add(1, Relaxed);
            }
        }
    }
}

/// Hashes seen, each with the frame that saw it last (its low byte).
struct Seen(Box<[AtomicU64]>);
const PLACES: usize = 1 << 19;
static TABLES_SEEN: std::sync::OnceLock<Seen> = std::sync::OnceLock::new();
static ENTRIES_SEEN: std::sync::OnceLock<Seen> = std::sync::OnceLock::new();

impl Seen {
    fn new() -> Self {
        Self((0..PLACES).map(|_| AtomicU64::new(0)).collect())
    }

    /// How many frames ago `hash` was last seen (none: not in the last few).
    fn age(&self, hash: u64, frame: u64) -> Option<u64> {
        let place = &self.0[(hash >> 40) as usize & (PLACES - 1)];
        let was = place.swap(hash & !0xff | frame & 0xff, Relaxed);
        (was & !0xff == hash & !0xff).then(|| frame.wrapping_sub(was) & 0xff).filter(|&age| age <= 2)
    }
}

fn mix(h: u64, w: u64) -> u64 {
    let h = (h ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    h ^ (h >> 29)
}

/// A transient table's list is being built: of `records`, laid out by
/// `layout`.
pub(crate) fn table(layout: u64, records: &[[u64; 4]]) {
    static REPEATS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // (Its look-ups cost as much as the build of a list: asked for apart.)
    if !on() || !*REPEATS.get_or_init(|| std::env::var_os("VODKA_REPETICAO").is_some()) {
        return;
    }
    let frame = crate::frame::current();
    let entries = ENTRIES_SEEN.get_or_init(Seen::new);
    let mut all = mix(0x51, layout);
    let (mut now, mut before) = (0, 0);
    for r in records {
        let h = r.iter().fold(0x17, |h, &w| mix(h, w));
        all = mix(all, h);
        match entries.age(h, frame) {
            Some(0) => now += 1,
            Some(_) => before += 1,
            None => {}
        }
    }
    N[C::Entries as usize].fetch_add(records.len() as u64, Relaxed);
    N[C::EntriesFrame as usize].fetch_add(now, Relaxed);
    N[C::EntriesBefore as usize].fetch_add(before, Relaxed);
    count(C::Tables);
    match TABLES_SEEN.get_or_init(Seen::new).age(all, frame) {
        Some(0) => count(C::TablesFrame),
        Some(_) => count(C::TablesBefore),
        None => {}
    }
}

/// What the card would need to read the title's tables itself: of the lists
/// built, by what their entries are and whether the table lies in the heap
/// fed in the card's memory.
const KINDS: usize = 6;
const KIND_NAMES: [&str; KINDS] = ["nulas", "bytes", "constantes no heap", "constantes fora", "texturas e buffers com entrada", "outras"];
static KIND: [AtomicU64; KINDS] = [const { AtomicU64::new(0) }; KINDS];
/// Tables: built, transient, in the fed heap; then of those in the fed heap,
/// only of nulls and bytes, with constants too, with views of entries too.
const REACH: usize = 6;
static REACHED: [AtomicU64; REACH] = [const { AtomicU64::new(0) }; REACH];
/// Entries of the tables of each of the last three.
static REACHED_ENTRIES: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

pub(crate) fn census(table: u64, count: u32, transient: bool, host: &crate::descriptor::host::HostHeap, records: &[[u64; 4]]) -> T {
    use crate::descriptor::{DecodedRecord, record_from_words, stage};
    if !on() {
        return T::OfRest;
    }
    let _timed = time(T::Census);
    let mut n = [0u64; KINDS];
    for r in records {
        let fed = |at: u64, len: u32| host.heap_view(at, len).is_some() && crate::heapfeed::holds(at, u64::from(len));
        n[match record_from_words(*r) {
            None => 0,
            Some(DecodedRecord::Constant(at, size)) => if fed(at, size) { 2 } else { 3 },
            Some(DecodedRecord::Staged(r)) => match stage::carried_bytes(&r) {
                Some((at, len)) if fed(at, len) => 1,
                Some(_) => 5,
                None if r.carried != [0; 5] => 4,
                None => 5,
            },
        }] += 1;
    }
    for (all, n) in KIND.iter().zip(n) {
        all.fetch_add(n, Relaxed);
    }
    let holds = crate::heapfeed::holds(table, u64::from(count) * 32);
    let bytes = holds && n[2] + n[3] + n[4] + n[5] == 0;
    let constants = holds && n[3] + n[4] + n[5] == 0;
    let entries = holds && n[3] + n[5] == 0;
    for (all, is) in REACHED.iter().zip([true, transient, holds, bytes, constants, entries]) {
        all.fetch_add(u64::from(is), Relaxed);
    }
    for (all, is) in REACHED_ENTRIES.iter().zip([bytes, constants, entries]) {
        all.fetch_add(if is { records.len() as u64 } else { 0 }, Relaxed);
    }
    if constants { T::OfConstants } else if entries { T::OfEntries } else { T::OfRest }
}

fn census_report(frames: f64) {
    let of = |a: &AtomicU64| a.swap(0, Relaxed) as f64 / frames;
    let kinds: Vec<String> = KIND.iter().zip(KIND_NAMES).map(|(k, name)| format!("{name} {:.0}", of(k))).collect();
    let t: Vec<f64> = REACHED.iter().map(of).collect();
    let e: Vec<f64> = REACHED_ENTRIES.iter().map(of).collect();
    tracing::info!(
        "censo das tabelas, por quadro: montadas {:.0}, transitorias {:.0}, no heap da placa {:.0}; dessas, so nulas e \
         bytes {:.0} ({:.0} entradas), com constantes {:.0} ({:.0}), com entradas de textura {:.0} ({:.0}). Entradas: {}",
        t[0], t[1], t[2], t[3], e[0], t[4], e[1], t[5], e[2], kinds.join(", ")
    );
}

/// The finer stages, with the words the report has for them.
const FINER: [(T, &str); 36] = [
    (T::Indirect, "indiretos"),
    (T::Calls, "chamadas da lista"),
    (T::Before, "bind antes dos estagios"),
    (T::Captures, "captura"),
    (T::BytesOf, "entradas de bytes"),
    (T::EntryOf, "entradas procuradas"),
    (T::PSrv, "prom. srv"),
    (T::PTable, "prom. tabela"),
    (T::UserData, "dados do usuario"),
    (T::Roots, "raizes"),
    (T::PCbv, "prom. cbv"),
    (T::Uavs, "uavs de raiz"),
    (T::Finish, "fim do bind"),
    (T::OfConstants, "montar so constantes"),
    (T::OfEntries, "montar com entradas"),
    (T::OfRest, "montar o resto"),
    (T::Census, "o proprio censo"),
    (T::Put, "escrever listas"),
    (T::Lay, "arrumar listas"),
    (T::PRead, "prom. leitura"),
    (T::PBundle, "prom. grupos"),
    (T::PUav, "prom. escritas"),
    (T::PCopy, "prom. copia de grupo"),
    (T::PMiss, "prom. fora do atalho"),
    (T::KReset, "ch. recomeco"),
    (T::KClose, "ch. fecho"),
    (T::KBarrier, "ch. barreiras"),
    (T::KClear, "ch. limpezas"),
    (T::KTexture, "ch. copia de textura"),
    (T::KWait, "ch. esperas"),
    (T::KRest, "ch. outras"),
    (T::LOpen, "lista: abrir"),
    (T::LSettle, "lista: acertos"),
    (T::LFills, "lista: preenchimentos"),
    (T::LBack, "lista: volta"),
    (T::LNative, "lista: fechar no driver"),
];

/// Whether what a stage's promoted views name is what the same stage's named
/// at one of its last binds in the same list (`scope`).
pub(crate) fn repeats(stage: usize, scope: u64, bundle: bool, records: &[[u64; 4]]) {
    type Last = std::collections::HashMap<(usize, bool), (u64, std::collections::VecDeque<Vec<[u64; 4]>>)>;
    thread_local! {
        static LAST: std::cell::RefCell<Last> = std::cell::RefCell::new(Last::new());
    }
    if level() < 2 || records.is_empty() {
        return;
    }
    LAST.with_borrow_mut(|last| {
        let (of, held) = last.entry((stage, bundle)).or_default();
        if *of != scope {
            *of = scope;
            held.clear();
        }
        let add = |c: C, n: usize| { N[c as usize].fetch_add(n as u64, Relaxed); };
        add(if bundle { C::PBundles } else { C::PStages }, 1);
        add(C::PViews, records.len());
        if let Some(front) = held.front() {
            add(C::PViewsLast, front.iter().zip(records).filter(|(a, b)| a == b).count());
            if front[..] == *records {
                add(if bundle { C::PBundlesLast } else { C::PStagesLast }, 1);
            }
        }
        if held.iter().any(|h| h[..] == *records) {
            add(C::PStagesFour, 1);
        }
        held.push_front(records.to_vec());
        held.truncate(4);
    });
}

/// Behind the frame line.
pub(crate) fn report() {
    if !on() {
        return;
    }
    // (The frame line's own count is of its last second only.)
    static FRAME: AtomicU64 = AtomicU64::new(0);
    let now = crate::frame::current();
    let frames = now.wrapping_sub(FRAME.swap(now, Relaxed)).max(1) as f64;
    crate::draw::promoted_srv_report(frames);
    census_report(frames);
    alone_report(frames);
    static LAST: Mutex<Option<(std::time::Instant, u64)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let at = (std::time::Instant::now(), ticks());
    let was = last.replace(at);
    let t: [f64; TIMES] = std::array::from_fn(|i| TICKS[i].swap(0, Relaxed) as f64);
    let c: [f64; TIMES] = std::array::from_fn(|i| CALLS[i].swap(0, Relaxed) as f64 / frames);
    let n: [f64; COUNTS] = std::array::from_fn(|i| N[i].swap(0, Relaxed) as f64 / frames);
    let Some((then, from)) = was else { return };
    let per_ms = at.1.wrapping_sub(from) as f64 / (at.0 - then).as_secs_f64() / 1e3;
    let ms = |i: T| t[i as usize] / per_ms / frames;
    let k = |i: T| c[i as usize];
    let e = |i: C| n[i as usize];
    let finer: Vec<String> = FINER.iter().map(|&(i, name)| format!("{name} {:.2} ms ({:.0})", ms(i), k(i))).collect();
    tracing::info!("dentro da traducao, em detalhe: {}", finer.join("; "));
    tracing::info!(
        "texturas livres de anotacao, vistas feitas desde o comeco: livres {}; fora: por copia {}, \
         sem textura {}, estado proprio {}",
        FIRMES[0].load(Relaxed), FIRMES[1].load(Relaxed), FIRMES[2].load(Relaxed), FIRMES[3].load(Relaxed),
    );
    tracing::info!(
        "atalho das vistas, por quadro: acertos {:.0}, ausentes {:.0}, nao prontas {:.0}; zerado {:.0}: lista {:.0}, \
         mudanca {:.0}, moved {:.0}, published {:.0}",
        e(C::MemoHits), e(C::MemoAbsent), e(C::MemoUnready), e(C::MemoResets), e(C::MemoByList), e(C::MemoBySeq),
        e(C::MemoByMoved), e(C::MemoByPublished),
    );
    tracing::info!(
        "repeticao das vistas promovidas: estagios {:.0}, iguais ao ultimo {:.0}; grupos {:.0}, iguais ao ultimo {:.0}; \
         iguais a um dos 4 ultimos {:.0}; vistas {:.0}, iguais a ultima {:.0}",
        e(C::PStages), e(C::PStagesLast), e(C::PBundles), e(C::PBundlesLast), e(C::PStagesFour), e(C::PViews), e(C::PViewsLast),
    );
    tracing::info!(
        "nao prontas, por tipo: carga diferente {:.0}, forma diferente {:.0}, sem nome {:.0}, escrita em textura {:.0}, \
         escrita em buffer {:.0}, leitura de textura {:.0}, de textura colocada {:.0}, de buffer {:.0}, de buffer \
         colocado {:.0}",
        e(C::UnCarried), e(C::UnShape), e(C::UnNamed), e(C::UnWriteTexture), e(C::UnWriteBuffer),
        e(C::UnTexture), e(C::UnTexturePlaced), e(C::UnBuffer), e(C::UnBufferPlaced),
    );
    tracing::info!(
        "dentro da traducao, por quadro (tempo de relogio somado das threads, cada um com o que roda dentro): \
         traducao {:.2} ms; desenhos {:.2} ms ({:.0}); dispatches {:.2} ms ({:.0}); bind {:.2} ms ({:.0}); listas de \
         tabelas {:.2} ms ({:.0}); stand {:.2} ms ({:.0}); promovidos {:.2} ms ({:.0}). Estagios {:.0}, com cache {:.0}, \
         acertos {:.0}; cache zerado {:.0}: lista {:.0}, refresh {:.0}, stage_seq {:.0}, moved {:.0}, published {:.0}, \
         textura {:.0}, objetos {:.0}, live {:.0}, heap {:.0}. Tabelas {:.0}: ja no quadro {:.0}, no quadro anterior \
         {:.0}. Entradas {:.0}: ja no quadro {:.0}, no quadro anterior {:.0}",
        ms(T::Translate), ms(T::Draw), k(T::Draw), ms(T::Dispatch), k(T::Dispatch), ms(T::Bind), k(T::Bind),
        ms(T::Tables), k(T::Tables), ms(T::Stand), k(T::Stand), ms(T::Promoted), k(T::Promoted),
        e(C::Stages), e(C::Eligible), e(C::Hits), e(C::Resets), e(C::ByList), e(C::ByRefresh), e(C::ByStageSeq),
        e(C::ByMoved), e(C::ByPublished), e(C::ByTexture), e(C::ByObjects), e(C::ByLive), e(C::ByHeap), e(C::Tables),
        e(C::TablesFrame), e(C::TablesBefore), e(C::Entries), e(C::EntriesFrame), e(C::EntriesBefore),
    );
}

/// Entradas lidas das tabelas montadas, por que a placa não as leria sozinha: 0, leria; escrita; constante fora do heap;
/// vista própria da lista; textura com trabalho; buffer com trabalho.
static ALONE: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
/// Tabelas: todas, as que ela leria inteiras, as que só não leria por escritas, só por constantes fora, só por buffers.
static ALONE_TABLES: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

pub(crate) fn alone(why: usize) {
    ALONE[why].fetch_add(1, Relaxed);
}

pub(crate) fn alone_table(why: u32) {
    let why = why & !1;
    for (n, is) in ALONE_TABLES.iter().zip([true, why == 0, why == 2, why == 4, why == 32]) {
        n.fetch_add(u64::from(is), Relaxed);
    }
}

fn alone_report(frames: f64) {
    let of = |a: &AtomicU64| a.swap(0, Relaxed) as f64 / frames;
    let (e, t): (Vec<f64>, Vec<f64>) = (ALONE.iter().map(of).collect(), ALONE_TABLES.iter().map(of).collect());
    tracing::info!(
        "placa sozinha, por quadro: tabelas {:.0}, leria inteiras {:.0}, falta so escrita {:.0}, so constante fora {:.0}, so buffer \
         {:.0}. Entradas lidas: leria {:.0}, escrita {:.0}, constante fora {:.0}, vista propria {:.0}, textura {:.0}, buffer {:.0}",
        t[0], t[1], t[2], t[3], t[4], e[0], e[1], e[2], e[3], e[4], e[5],
    );
}

static FIRMES: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Uma vista de textura foi feita: 0, a leitura dela não deve nada à lista; senão, por que deve.
pub(crate) fn firme(why: usize) {
    if on() {
        FIRMES[why].fetch_add(1, Relaxed);
    }
}
