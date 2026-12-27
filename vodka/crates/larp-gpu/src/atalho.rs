//! O atalho: um trecho da memória do jogo que é a própria VRAM.
//!
//! No console a memória é uma só: o que chega do disco já está onde a placa lê. Aqui a geometria chegava na RAM e era
//! copiada para a placa, e ficava nas duas. A zona é o fim da arena do gerenciador ([`crate::pager`]), feita de blocos
//! de [`BLOCO`]. Cada bloco é um buffer da placa em que a CPU escreve direto (Resizable BAR), e o lugar dele na
//! memória do processo passa a ser o endereço do jogo: uma chamada ao sistema por bloco, nenhuma por pedaço. O
//! endereço que a placa usa sai do endereço do jogo por uma conta ([`na_placa`]), sem cópia e sem tabela.
//!
//! Escrever ali é rápido, e ler é umas 150 vezes mais lento, mas certo. Por isso quem descompacta trabalha na RAM e
//! copia no fim ([`grava`]), e os bytes ficam na RAM até o jogo montar o objeto ([`montado`]), que é quando as
//! texturas do mesmo bloco são lidas ([`le`]).
//!
//! Há listas que o jogo relê a cada quadro (as posições dos objetos, para decidir o que aparece). As páginas delas ficam
//! nas duas memórias ([`jogo_rele`]), como as imagens dos vídeos que passam no mundo ([`video`]): no endereço do jogo entra uma página de RAM com os mesmos bytes, e a da placa vai
//! para um lugar ao lado. O endereço que a placa usa não muda. Cada pedido do jogo tem páginas só dele, então a troca
//! acontece antes de alguém ler e se desfaz quando ele devolve a memória.
//!
//! Um bloco em que não sobrou nada do jogo volta para a placa ([`devolve`]); o endereço dele fica, e pede memória de
//! novo se for preciso.
//!
//! O que o jogo devolve descansa até a placa terminar os envios já começados ([`soltou`], [`descansando`]).

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

/// Pequeno, para esvaziar e voltar para a placa mesmo com o jogo espalhando os pedidos.
pub(crate) const BLOCO: usize = 4 << 20;
/// O que cada buffer tem depois do bloco: uma leitura da placa arredondada para cima ainda cai nele.
const SOBRA: usize = 64 << 10;
/// Quantos blocos vazios ficam prontos para os próximos pedidos.
const RESERVA: usize = 4;
/// A zona começa e termina onde começa um buffer de peças.
const TRECHO: usize = crate::pieces::LARGE as usize;
/// O máximo de endereços da zona; a VRAM só é pedida bloco a bloco.
const MAIOR: usize = 4 << 30;
/// O maior pedido, que ocupa dois blocos com um buffer só. Os maiores são de texturas, que já vão para a placa por outro
/// caminho.
const PEDIDO: u64 = 2 * BLOCO as u64;
/// O máximo guardado na RAM entre a leitura do disco e a montagem.
const GUARDA: usize = 64 << 20;
const FATIA: usize = 4 << 10;
/// Quanto os bytes do disco ainda ficam na RAM depois de o jogo dar o bloco por pronto: as listas que ele relê são
/// criadas logo em seguida, a partir deles.
const DEPOIS: std::time::Duration = std::time::Duration::from_secs(2);

/// Muda o lugar de um mapeamento: de, para, bytes; se deu certo.
pub type Mover = fn(usize, usize, usize) -> bool;
static MOVER: OnceLock<Mover> = OnceLock::new();
/// O mesmo, e no lugar antigo fica RAM comum.
static POR_RAM: OnceLock<Mover> = OnceLock::new();
/// Onde ficam as páginas da placa cujo endereço o jogo vê como RAM: uma reserva do tamanho da zona.
static AO_LADO: AtomicUsize = AtomicUsize::new(0);
/// Páginas da zona que são RAM para o jogo.
static NA_RAM: AtomicUsize = AtomicUsize::new(0);
static VIDEO: AtomicUsize = AtomicUsize::new(0);

/// Começo e bytes da zona (0: desligada), e o endereço dela na faixa das peças.
static ZONA: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
static PLACA: AtomicU64 = AtomicU64::new(0);
/// O buffer que está num bloco: começa em `primeiro` e ocupa `n`, 1 ou 2.
#[derive(Clone)]
struct Posto {
    buffer: ID3D12Resource,
    primeiro: usize,
    n: usize,
}
static BLOCOS: Mutex<Vec<Option<Posto>>> = Mutex::new(Vec::new());
static PRONTOS: AtomicUsize = AtomicUsize::new(0);
static CHEIA: AtomicBool = AtomicBool::new(false);
/// Quanto um bloco fica vazio antes de voltar para a placa: pedir outro custa uns 14 ms a quem carrega.
const VAZIO_POR: std::time::Duration = std::time::Duration::from_secs(5);

/// Um bloco que saiu, seguro até a placa não poder mais lê-lo.
struct Saiu {
    envio: u64,
    quando: std::time::Instant,
    _buffer: ID3D12Resource,
    _copia: Option<Arc<crate::shadow::Shadow>>,
}
static SAINDO: Mutex<Vec<Saiu>> = Mutex::new(Vec::new());
/// Desde quando cada bloco está vazio.
static VAZIOS: Mutex<Vec<Option<std::time::Instant>>> = Mutex::new(Vec::new());
static DEVOLVIDOS: AtomicUsize = AtomicUsize::new(0);

struct Fatia {
    /// O envio que tem de terminar antes de a memória ser de outro.
    solta: AtomicU64,
    /// Um shader foi declarado para escrever ali.
    escrita: AtomicBool,
    /// O jogo vê RAM ali, e a página da placa está ao lado.
    na_ram: AtomicBool,
}
static FATIAS: OnceLock<Vec<Fatia>> = OnceLock::new();

pub fn instala(mover: Mover, por_ram: Mover) {
    let _ = (MOVER.set(mover), POR_RAM.set(por_ram));
}

/// Quanto do fim de uma arena de `len` bytes é a zona: em blocos inteiros, contados do começo dela.
fn tamanho(len: usize) -> usize {
    (len / TRECHO / 4).min(MAIOR / TRECHO) * TRECHO
}

/// A arena abriu: os endereços da zona, se houver.
pub(crate) fn abre(arena: usize, len: usize) -> Option<(usize, usize)> {
    ZONA[1].store(0, Relaxed);
    MOVER.get()?;
    if !crate::host::host().is_some_and(|h| h.card_mapped_supported()) {
        tracing::info!("atalho: a placa nao deixa a CPU escrever nela (Resizable BAR); fica como antes");
        return None;
    }
    let n = tamanho(len);
    if n == 0 || PRONTOS.load(Relaxed) != 0 {
        return None;
    }
    let base = arena + len / TRECHO * TRECHO - n;
    FATIAS.get_or_init(|| (0..n / FATIA).map(|_| Fatia { solta: AtomicU64::new(0), escrita: AtomicBool::new(false), na_ram: AtomicBool::new(false) }).collect());
    *BLOCOS.lock().unwrap() = vec![None; n / BLOCO];
    if POR_RAM.get().is_some() {
        use windows_sys::Win32::System::Memory::{MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc};
        // SAFETY: só reserva endereços.
        AO_LADO.store(unsafe { VirtualAlloc(std::ptr::null(), n, MEM_RESERVE, PAGE_NOACCESS) } as usize, Relaxed);
    }
    ZONA[0].store(base, Relaxed);
    ZONA[1].store(n, Relaxed);
    tracing::info!(base = format_args!("{base:#x}"), mb = n >> 20, "atalho: o fim da arena e memoria da placa");
    Some((base, n))
}

/// Onde a faixa das peças põe a zona: no mesmo deslocamento que ela tem na arena.
pub(crate) fn faixa(arena: usize, pecas: u64) -> Option<(u64, u64)> {
    let n = ZONA[1].load(Relaxed);
    let em = pecas + (ZONA[0].load(Relaxed).checked_sub(arena)?) as u64;
    (n != 0).then(|| {
        PLACA.store(em, Relaxed);
        (em, n as u64)
    })
}

/// Se `[at, at + len)` começa e termina na zona.
#[inline]
pub fn dentro(at: usize, len: usize) -> bool {
    let n = ZONA[1].load(Relaxed);
    let em = at.wrapping_sub(ZONA[0].load(Relaxed));
    em < n && len <= n - em
}

/// Se um pedido de `len` bytes para a placa vai para a zona. O que vem do disco em blocos próprios vem em múltiplos de
/// 64 KiB. Os outros tamanhos são memória que o jogo mesmo preenche, como os quadros dos vídeos (3840x2160 e as cores
/// deles): o decodificador lê um quadro para fazer o seguinte, e na placa o carregamento parava ali.
pub(crate) fn serve(len: u64) -> bool {
    const BLOCO_DO_JOGO: u64 = 64 << 10;
    len <= PEDIDO && (len <= BLOCO_DO_JOGO || len.is_multiple_of(BLOCO_DO_JOGO))
}

/// O endereço com que a placa lê o endereço `at` da zona.
#[inline]
pub fn na_placa(at: usize) -> Option<u64> {
    let placa = PLACA.load(Relaxed);
    (placa != 0 && dentro(at, 1)).then(|| placa + (at - ZONA[0].load(Relaxed)) as u64)
}

/// O contrário de [`na_placa`].
#[inline]
pub(crate) fn no_jogo(gpu: u64) -> Option<usize> {
    let em = gpu.wrapping_sub(PLACA.load(Relaxed));
    (em < ZONA[1].load(Relaxed) as u64).then(|| ZONA[0].load(Relaxed) + em as usize)
}

/// O bloco do endereço `gpu`, um dos que [`na_placa`] dá.
#[inline]
pub(crate) fn bloco_de(gpu: u64) -> Option<usize> {
    let em = gpu.wrapping_sub(PLACA.load(Relaxed));
    (em < ZONA[1].load(Relaxed) as u64).then_some(em as usize / BLOCO)
}

fn fatias(at: usize, len: usize) -> &'static [Fatia] {
    let (Some(f), true) = (FATIAS.get(), dentro(at, len)) else { return &[] };
    let em = at - ZONA[0].load(Relaxed);
    &f[em / FATIA..(em + len).div_ceil(FATIA)]
}

/// O lugar ao lado de cada página de `[at, at + len)`, com o endereço dela e o estado.
fn paginas(at: usize, len: usize) -> impl Iterator<Item = (usize, usize, &'static Fatia)> {
    let (inicio, zona, lado) = (at & !(FATIA - 1), ZONA[0].load(Relaxed), AO_LADO.load(Relaxed));
    let f = if lado == 0 { &[] } else { fatias(at, len) };
    f.iter().enumerate().map(move |(i, f)| {
        let aqui = inicio + i * FATIA;
        (aqui, lado + (aqui - zona), f)
    })
}

/// O jogo vai reler `[at, at + len)` a cada quadro, e acabou de receber: daqui em diante lê da RAM. O pedido a que os
/// bytes pertencem ainda está sendo montado, então ninguém os lê durante a troca.
pub(crate) fn jogo_rele(at: usize, len: usize) {
    let Some(por_ram) = POR_RAM.get() else { return };
    let mut faltam = paginas(at, len.max(1)).filter(|p| !p.2.na_ram.load(Relaxed)).peekable();
    while let Some((aqui, lado, f)) = faltam.next() {
        let mut seguidas: smallvec::SmallVec<[&Fatia; 16]> = smallvec::smallvec![f];
        while let Some((_, _, f)) = faltam.next_if(|p| p.0 == aqui + seguidas.len() * FATIA) {
            seguidas.push(f);
        }
        let bytes = le(aqui, seguidas.len() * FATIA);
        if por_ram(aqui, lado, bytes.len()) {
            // SAFETY: as páginas acabaram de virar RAM com leitura e escrita, e ninguém mais as usa durante a troca.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), aqui as *mut u8, bytes.len()) };
            seguidas.iter().for_each(|f| f.na_ram.store(true, Relaxed));
            diagnostico::soma(&NA_RAM, seguidas.len());
        }
    }
}

/// O jogo acabou de fazer em `at` uma imagem de vídeo, que o decodificador relê para fazer as próximas: daqui em diante
/// ela fica na RAM. `len` só é perguntado na primeira vez. O jogo avisa com o decodificador parado.
pub(crate) fn video(at: usize, len: impl FnOnce() -> Option<usize>) {
    if fatias(at, 1).first().is_some_and(|f| !f.na_ram.load(Relaxed))
        && let Some(len) = len()
    {
        jogo_rele(at, len);
        VIDEO.fetch_add(len, Relaxed);
    }
}

/// Bytes de vídeo que já passaram da zona para a RAM.
pub(crate) fn de_video() -> usize {
    VIDEO.load(Relaxed)
}

/// O jogo devolveu a memória.
pub(crate) fn soltou(at: usize, len: usize) {
    let comecados = crate::host::submissions().0;
    if let Some(mover) = MOVER.get() {
        for (aqui, lado, f) in paginas(at, len).filter(|p| p.2.na_ram.load(Relaxed)) {
            // A página da placa volta, e a de RAM some.
            if mover(lado, aqui, FATIA) {
                f.na_ram.store(false, Relaxed);
                diagnostico::tira(&NA_RAM, 1);
            }
        }
    }
    for f in fatias(at, len) {
        f.solta.store(comecados, Relaxed);
        f.escrita.store(false, Relaxed);
    }
    // Nem tudo o que é lido chega a ser montado.
    LIDOS.lock().unwrap_or_else(|e| e.into_inner()).limpa(at, at + len);
}

/// Se a placa ainda pode estar lendo o que o jogo devolveu ali.
pub(crate) fn descansando(at: usize, len: usize) -> bool {
    let f = fatias(at, len);
    !f.is_empty() && {
        let terminados = crate::host::submissions().1;
        f.iter().any(|f| f.solta.load(Relaxed) > terminados)
    }
}

pub(crate) fn placa_escreve(at: usize, len: usize) {
    fatias(at, len).iter().for_each(|f| f.escrita.store(true, Relaxed));
}

pub(crate) fn placa_escreveu(at: usize, len: usize) -> bool {
    fatias(at, len).iter().any(|f| f.escrita.load(Relaxed))
}

/// `[at, at + len)`, um pedido novo do jogo, tem memória da placa, num buffer só. O pedido começa num múltiplo do seu
/// tamanho arredondado: ou cabe num bloco, ou ocupa dois inteiros, em que não há mais nada.
pub(crate) fn garante(at: usize, len: usize) -> bool {
    let em = at - ZONA[0].load(Relaxed);
    let (i, n) = (em / BLOCO, len.div_ceil(BLOCO).max(1));
    debug_assert!(n <= 2 && em % BLOCO + len <= n * BLOCO);
    let mut blocos = BLOCOS.lock().unwrap_or_else(|e| e.into_inner());
    if blocos[i].as_ref().is_some_and(|p| p.primeiro + p.n >= i + n) {
        return true;
    }
    for k in i..i + n {
        sai(&mut blocos, k);
    }
    let Some(buffer) = poe(i, n) else { return false };
    blocos[i..i + n].fill(Some(Posto { buffer, primeiro: i, n }));
    true
}

/// O buffer do bloco `i`, em que não há nada do jogo, volta para a placa assim que ela terminar de usá-lo.
fn sai(blocos: &mut [Option<Posto>], i: usize) {
    let Some(Posto { buffer, primeiro, n }) = blocos[i].take() else { return };
    blocos[primeiro..primeiro + n].fill(None);
    let copia = crate::pieces::sai_da_zona(primeiro, n, PLACA.load(Relaxed) + (primeiro * BLOCO) as u64);
    let at = ZONA[0].load(Relaxed) + primeiro * BLOCO;
    // SAFETY: nada do jogo está ali. As páginas da placa saem do endereço, que continua reservado.
    unsafe {
        use windows_sys::Win32::System::Memory::{MEM_DECOMMIT, VirtualFree};
        VirtualFree(at as *mut _, n * BLOCO, MEM_DECOMMIT);
    }
    PRONTOS.fetch_sub(n, Relaxed);
    DEVOLVIDOS.fetch_add(n, Relaxed);
    CHEIA.store(false, Relaxed);
    let (envio, quando) = (crate::host::submissions().0, std::time::Instant::now());
    SAINDO.lock().unwrap_or_else(|e| e.into_inner()).push(Saiu { envio, quando, _buffer: buffer, _copia: copia });
}

/// Os blocos a devolver: os vazios há [`VAZIO_POR`], menos os [`RESERVA`] primeiros vazios, que são os próximos a ser
/// usados.
fn quais_saem(vazios: &[Option<std::time::Instant>], agora: std::time::Instant) -> Vec<usize> {
    let todos = vazios.iter().enumerate().filter_map(|(i, v)| Some((i, (*v)?)));
    todos.skip(RESERVA).filter(|(_, t)| agora.duration_since(*t) >= VAZIO_POR).map(|(i, _)| i).collect()
}

/// Devolve os blocos vazios; `vazio` diz se nada do jogo está em um, e continua valendo até esta função voltar.
pub(crate) fn devolve(vazio: impl Fn(usize) -> bool) {
    let agora = std::time::Instant::now();
    let mut blocos = BLOCOS.lock().unwrap_or_else(|e| e.into_inner());
    let mut vazios = VAZIOS.lock().unwrap_or_else(|e| e.into_inner());
    vazios.resize(blocos.len(), None);
    for (i, (v, b)) in vazios.iter_mut().zip(blocos.iter()).enumerate() {
        // Um buffer de dois blocos conta uma vez, pelo primeiro.
        let livre = b.as_ref().is_some_and(|p| p.primeiro == i && (i..i + p.n).all(&vazio));
        *v = livre.then(|| v.unwrap_or(agora));
    }
    for i in quais_saem(&vazios, agora) {
        vazios[i] = None;
        sai(&mut blocos, i);
    }
}

/// Uma vez por segundo.
pub(crate) fn segundo() {
    if ZONA[1].load(Relaxed) == 0 {
        return;
    }
    let (terminados, agora) = (crate::host::submissions().1, std::time::Instant::now());
    // Uma lista já gravada pode ainda não ter sido enviada: mais uns segundos.
    let prontos: Vec<Saiu> = SAINDO.lock().unwrap_or_else(|e| e.into_inner()).extract_if(.., |s| s.envio <= terminados && agora.duration_since(s.quando) >= VAZIO_POR).collect();
    drop(prontos);
    crate::pager::zona_devolve();
}

/// Para o log: MB da placa na zona, MB em uso pelo jogo e quantos blocos já voltaram.
pub(crate) fn resumo() -> (usize, u64, usize) {
    let vivos = crate::pager::zona_em_uso().map_or(0, |z| z.0 >> 20);
    (PRONTOS.load(Relaxed) * BLOCO >> 20, vivos, DEVOLVIDOS.load(Relaxed))
}

fn novo_buffer(bytes: usize) -> Option<(ID3D12Resource, usize)> {
    let (buffer, dados) = crate::host::host()?.card_mapped_alone(crate::hostmem::Pool::Geometry, (bytes + SOBRA) as u64)?;
    Some((buffer, dados as usize))
}

/// Um buffer novo da placa nos blocos `i..i + n`, vazios.
fn poe(i: usize, n: usize) -> Option<ID3D12Resource> {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, PAGE_READWRITE, VirtualAlloc};
    if CHEIA.load(Relaxed) {
        return None;
    }
    let antes = std::time::Instant::now();
    let (para, bytes) = (ZONA[0].load(Relaxed) + i * BLOCO, n * BLOCO);
    let feito = (|| {
        let (buffer, dados) = novo_buffer(bytes)?;
        // Para o Wine as páginas são do jogo, com leitura e escrita; nenhuma chega a ocupar a RAM.
        // SAFETY: dentro da reserva da arena, que é nossa.
        let nossas = unsafe { VirtualAlloc(para as *const _, bytes, MEM_COMMIT, PAGE_READWRITE) };
        (!nossas.is_null() && MOVER.get()?(dados, para, bytes)).then_some(buffer)
    })();
    let Some(buffer) = feito else {
        CHEIA.store(true, Relaxed);
        tracing::warn!(i, "atalho: sem mais memoria da placa para a zona; o resto fica como antes");
        return None;
    };
    crate::host::name(&buffer, || format!("atalho {para:#x}"));
    crate::pieces::da_zona(i, n, PLACA.load(Relaxed) + (i * BLOCO) as u64, &buffer);
    let prontos = PRONTOS.fetch_add(n, Relaxed) + n;
    tracing::debug!(prontos, ms = antes.elapsed().as_secs_f32() * 1e3, "atalho: mais um bloco");
    Some(buffer)
}

/// O que veio do disco e o jogo ainda não montou.
#[derive(Default)]
struct Lidos {
    /// `Arc`: um bloco que o cache de RAM do disco já tem não é copiado para cá.
    por_lugar: BTreeMap<usize, Arc<Vec<u8>>>,
    ordem: VecDeque<usize>,
    bytes: usize,
    /// Blocos já prontos, e quando.
    prontos: VecDeque<(std::time::Instant, usize, usize)>,
}

impl Lidos {
    /// Tira os bytes dos blocos prontos há mais de [`DEPOIS`].
    fn vence(&mut self, agora: std::time::Instant) {
        while let Some(&(quando, a, b)) = self.prontos.front()
            && agora.duration_since(quando) >= DEPOIS
        {
            self.prontos.pop_front();
            self.limpa(a, b);
        }
    }
    fn tira(&mut self, at: usize) {
        if let Some(v) = self.por_lugar.remove(&at) {
            self.bytes -= v.len();
        }
    }
    /// Tira o que encosta em `[a, b)`.
    fn limpa(&mut self, a: usize, b: usize) {
        while let Some((&at, _)) = self.por_lugar.range(..b).next_back().filter(|(at, v)| **at + v.len() > a) {
            self.tira(at);
        }
    }
    fn poe(&mut self, at: usize, v: impl Into<Arc<Vec<u8>>>, teto: usize) {
        let v = v.into();
        self.limpa(at, at + v.len());
        if v.is_empty() || v.len() > teto {
            return;
        }
        while self.bytes + v.len() > teto {
            let Some(velho) = self.ordem.pop_front() else { break };
            self.tira(velho);
        }
        self.bytes += v.len();
        self.ordem.push_back(at);
        self.por_lugar.insert(at, v);
        // Lugares já tirados saem da fila de vez em quando.
        if self.ordem.len() > 2 * self.por_lugar.len() + 64 {
            let vivos = &self.por_lugar;
            self.ordem.retain(|at| vivos.contains_key(at));
        }
    }
    /// `[at, at + len)` se ele está todo aqui, em um ou mais pedaços seguidos.
    fn pega(&self, at: usize, len: usize) -> Option<Vec<u8>> {
        let mut sai = Vec::with_capacity(len);
        while sai.len() < len {
            let quer = at + sai.len();
            let (&a, v) = self.por_lugar.range(..=quer).next_back()?;
            let resto = v.get(quer - a..).filter(|r| !r.is_empty())?;
            sai.extend_from_slice(&resto[..resto.len().min(len - sai.len())]);
        }
        Some(sai)
    }
    /// [`Lidos::pega`] straight into `into` (only written: it may be upload
    /// memory). False, with `into` partly written, if a piece is missing.
    fn pega_em(&self, at: usize, into: &mut [u8]) -> bool {
        let mut feito = 0;
        while feito < into.len() {
            let quer = at + feito;
            let Some((&a, v)) = self.por_lugar.range(..=quer).next_back() else { return false };
            let Some(resto) = v.get(quer - a..).filter(|r| !r.is_empty()) else { return false };
            let n = resto.len().min(into.len() - feito);
            into[feito..feito + n].copy_from_slice(&resto[..n]);
            feito += n;
        }
        true
    }
}

static LIDOS: Mutex<Lidos> = Mutex::new(Lidos { por_lugar: BTreeMap::new(), ordem: VecDeque::new(), bytes: 0, prontos: VecDeque::new() });
/// Leituras respondidas pela RAM e as que foram à placa, em bytes.
static LEU: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Põe `dados`, que vieram do disco, no endereço `at` da zona.
///
/// # Safety
/// O destino é do jogo, com lugar para eles, e ninguém mais escreve ali até o pedido terminar.
pub unsafe fn grava(at: usize, dados: impl Into<Arc<Vec<u8>>>) {
    let dados: Arc<Vec<u8>> = dados.into();
    debug_assert!(dentro(at, dados.len()));
    // SAFETY: a de quem chama.
    unsafe { std::ptr::copy_nonoverlapping(dados.as_ptr(), at as *mut u8, dados.len()) };
    // Nas páginas que o jogo vê como RAM, a da placa recebe os mesmos bytes.
    for (aqui, lado, _) in paginas(at, dados.len()).filter(|p| p.2.na_ram.load(Relaxed)) {
        let (a, b) = (aqui.max(at), (aqui + FATIA).min(at + dados.len()));
        // SAFETY: a página da placa está ao lado enquanto `na_ram` vale.
        unsafe { std::ptr::copy_nonoverlapping(dados[a - at..].as_ptr(), (lado + (a - aqui)) as *mut u8, b - a) };
    }
    LIDOS.lock().unwrap_or_else(|e| e.into_inner()).poe(at, dados, GUARDA);
}

/// Os bytes de `[at, at + len)` da zona: os que vieram do disco, ou lidos da placa, devagar.
pub(crate) fn le(at: usize, len: usize) -> Vec<u8> {
    let guardado = LIDOS.lock().unwrap_or_else(|e| e.into_inner()).pega(at, len);
    diagnostico::soma(&LEU[usize::from(guardado.is_none())], len as u64);
    guardado.unwrap_or_else(|| {
        let mut bytes = Vec::with_capacity(len);
        // SAFETY: páginas da zona já entregues ao jogo, que ficam mapeadas até o fim; `bytes` tem lugar para todos.
        unsafe {
            crate::naplaca::copia_da_placa(at as *const u8, bytes.as_mut_ptr(), len);
            bytes.set_len(len);
        }
        bytes
    })
}

/// [`le`] direto no destino `into`, sem cópia intermediária. `into` só é escrito: pode ser memória de envio.
pub(crate) fn le_em(at: usize, into: &mut [u8]) {
    let len = into.len();
    let guardado = LIDOS.lock().unwrap_or_else(|e| e.into_inner()).pega_em(at, into);
    diagnostico::soma(&LEU[usize::from(!guardado)], len as u64);
    if !guardado {
        // SAFETY: páginas da zona já entregues ao jogo, que ficam mapeadas até o fim; `into` tem lugar para todos.
        unsafe { crate::naplaca::copia_da_placa(at as *const u8, into.as_mut_ptr(), len) };
    }
}

/// O jogo deu estes blocos por prontos: daqui a pouco ninguém mais precisa dos bytes na RAM.
pub(crate) fn montado(blocos: &[(usize, usize)]) {
    if ZONA[1].load(Relaxed) == 0 {
        return;
    }
    let agora = std::time::Instant::now();
    let mut l = LIDOS.lock().unwrap_or_else(|e| e.into_inner());
    l.vence(agora);
    l.prontos.extend(blocos.iter().filter(|b| dentro(b.0, 1)).map(|&(at, len)| (agora, at, at + len)));
}

/// Uma linha junto do resumo da placa.
pub(crate) fn linha() {
    let prontos = PRONTOS.load(Relaxed);
    if prontos != 0 {
        let guardados_kb = {
            let mut l = LIDOS.lock().unwrap_or_else(|e| e.into_inner());
            l.vence(std::time::Instant::now());
            l.bytes >> 10
        };
        let [ram_kb, placa_kb] = LEU.each_ref().map(|l| l.load(Relaxed) >> 10);
        let nas_duas_kb = NA_RAM.load(Relaxed) * FATIA >> 10;
        let (vivos, descansando) = crate::pager::zona_em_uso().unwrap_or_default();
        tracing::info!(blocos_mb = prontos * BLOCO >> 20, vivos_mb = vivos >> 20, descansando_mb = descansando >> 20, devolvidos = DEVOLVIDOS.load(Relaxed), nas_duas_kb, guardados_kb, lidos_da_ram_kb = ram_kb, lidos_da_placa_kb = placa_kb, "atalho");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_bytes_do_bloco_pronto_saem_depois_do_prazo() {
        let (mut l, t) = (Lidos::default(), std::time::Instant::now());
        l.poe(0x1000, vec![1; 0x1000], GUARDA);
        l.poe(0x2000, vec![2; 0x1000], GUARDA);
        l.prontos.push_back((t, 0x1000, 0x2000));
        l.vence(t + DEPOIS / 2);
        assert_eq!(l.pega(0x1000, 0x1000), Some(vec![1; 0x1000]));
        l.vence(t + DEPOIS);
        assert_eq!((l.pega(0x1000, 1), l.bytes, l.prontos.len()), (None, 0x1000, 0));
        assert_eq!(l.pega(0x2000, 1), Some(vec![2]));
    }

    #[test]
    fn voltam_os_blocos_vazios_ha_tempo_menos_a_reserva() {
        let t = std::time::Instant::now();
        let depois = t + VAZIO_POR;
        let mut v = vec![Some(t); RESERVA];
        assert!(quais_saem(&v, depois).is_empty());
        v.extend([Some(t), None, Some(depois), Some(t)]);
        assert_eq!(quais_saem(&v, depois), [RESERVA, RESERVA + 3]);
        assert!(quais_saem(&v, t + VAZIO_POR / 2).is_empty());
        // Um da reserva em uso: o seguinte ocupa o lugar dele.
        v[0] = None;
        assert_eq!(quais_saem(&v, depois), [RESERVA + 3]);
    }

    #[test]
    fn a_zona_e_o_fim_da_arena_em_blocos_inteiros() {
        assert_eq!(tamanho(16 << 30), 4 << 30);
        assert_eq!(tamanho(1 << 30), 256 << 20);
        assert_eq!(tamanho(3 * TRECHO), 0);
    }

    #[test]
    fn os_quadros_do_video_ficam_na_ram() {
        assert!([4096, 62_464, 65_536, 0x20_0000, 0x40_0000].into_iter().all(serve));
        assert!(![0x7e_9000, 0x21_c000, 0x15_6000, 16 << 20].into_iter().any(serve));
    }

    #[test]
    fn o_que_veio_do_disco_responde_ate_ser_tirado() {
        let mut l = Lidos::default();
        l.poe(100, vec![1; 10], 100);
        l.poe(110, vec![2; 10], 100);
        // Dois pedaços seguidos respondem juntos; um buraco não responde.
        assert_eq!(l.pega(105, 10).unwrap(), [1, 1, 1, 1, 1, 2, 2, 2, 2, 2]);
        let mut em = [0; 10];
        assert!(l.pega_em(105, &mut em) && em == [1, 1, 1, 1, 1, 2, 2, 2, 2, 2]);
        assert!(!l.pega_em(115, &mut em[..6]) && !l.pega_em(99, &mut em[..2]));
        assert!(l.pega(115, 6).is_none() && l.pega(99, 2).is_none());
        // Uma leitura nova por cima tira a velha inteira.
        l.poe(108, vec![3; 4], 100);
        assert!(l.pega(100, 4).is_none());
        assert_eq!((l.pega(108, 4).unwrap(), l.bytes), (vec![3; 4], 4));
        l.limpa(0, 1000);
        assert_eq!((l.bytes, l.por_lugar.len()), (0, 0));
    }

    #[test]
    fn o_teto_tira_os_mais_antigos() {
        let mut l = Lidos::default();
        for i in 0..5 {
            l.poe(i * 100, vec![i as u8; 40], 100);
        }
        assert_eq!(l.bytes, 80);
        assert!(l.pega(200, 1).is_none() && l.pega(300, 1).is_some() && l.pega(400, 1).is_some());
        l.poe(900, vec![0; 101], 100);
        assert!(l.pega(900, 1).is_none());
    }
}
