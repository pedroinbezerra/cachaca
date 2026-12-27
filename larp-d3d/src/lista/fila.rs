//! As filas. As listas saem na hora em que o jogo as entrega; as trocas de ladrilhos entram na mesma ordem.
use super::{comandos, falta, qual_fila};
use crate::{comum::*, criador, criador::objeto::*};
use ash::vk::{self, AccessFlags2 as A, PipelineStageFlags2 as S};
use larp_vk::{esparsa::Trocas, fila::Cerca};
use std::{collections::VecDeque, ffi::c_void, sync::{Mutex, OnceLock}};
use windows::{
    Win32::{Foundation::{E_INVALIDARG, E_NOTIMPL}, Graphics::Direct3D12::*},
    core::{GUID, IUnknown, Interface, PCWSTR, Ref, Result, implement},
};

pub type Marca = (vk::Semaphore, u64);

#[implement(ID3D12CommandQueue)]
pub struct Fila {
    desc: D3D12_COMMAND_QUEUE_DESC,
    qual: usize,
    /// Conta os envios desta fila, para as trocas entrarem na ordem.
    ordem: Cerca,
    dentro: Mutex<Estado>,
    presos: Presos,
}
filho!(Fila_Impl, ID3D12Pageable_Impl);

#[derive(Default)]
struct Estado {
    esperas: Vec<Marca>,
    listas: Vec<vk::CommandBuffer>,
    trocas: Trocas,
    /// Os recursos e heaps de `trocas`: o jogo pode soltá-los logo depois do
    /// pedido, e a placa não pode trocar páginas de um recurso destruído.
    usados: Vec<Usado>,
    trocando: VecDeque<(u64, Vec<Usado>)>,
    /// O último valor de `ordem`, e se a última coisa enviada foi uma troca.
    enviado: u64,
    trocou: bool,
    /// O último preparo que esta fila já esperou.
    visto: u64,
    /// Só com `VODKA_VIGIA`: os últimos envios, para `vigia`.
    diario: VecDeque<Envio>,
}
type Usado = (ID3D12Resource, Option<ID3D12Heap>);
struct Envio {
    valor: u64,
    o_que: &'static str,
    listas: usize,
    esperas: Vec<Marca>,
    sinais: Vec<Marca>,
}

/// `VODKA_VIGIA=1`, no modo de desenvolvedor: quando uma fila passa 3 s sem andar, diz o que cada envio
/// pendente espera e quanto falta.
fn vigia_ligada() -> bool {
    static V: OnceLock<bool> = OnceLock::new();
    *V.get_or_init(|| diagnostico::ligado() && std::env::var_os("VODKA_VIGIA").is_some_and(|v| v == "1"))
}
unsafe extern "C" {
    fn signal(qual: i32, trata: extern "C" fn(i32)) -> usize;
}
#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn RtlCaptureStackBackTrace(pula: u32, n: u32, para: *mut usize, soma: *mut u32) -> u16;
}
/// De onde veio um `abort` das bibliotecas em C++, que não dizem nada.
extern "C" fn abortou(_: i32) {
    let mut p = [0usize; 40];
    // SAFETY: cabe em `p`; o módulo é o do próprio programa.
    let (n, base) = unsafe { (RtlCaptureStackBackTrace(0, 40, p.as_mut_ptr(), std::ptr::null_mut()), windows::Win32::System::LibraryLoader::GetModuleHandleW(None).map_or(0, |m| m.0 as usize)) };
    eprintln!("larp-d3d: abort na thread {:?}, base {base:#x}: {}", std::thread::current().name(), p[..n as usize].iter().map(|e| format!("{:#x}", e.wrapping_sub(base))).collect::<Vec<_>>().join(" "));
}
fn vigia(filas: &'static Mutex<Vec<ID3D12CommandQueue>>) {
    let b = &placa().base;
    let (mut antes, mut parada, mut volta) = (Vec::new(), 0, 0);
    eprintln!("larp-d3d vigia: ligada");
    // SAFETY: um tratador simples, da nossa CRT; 22 é SIGABRT.
    unsafe { signal(22, abortou) };
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let filas = filas.lock().unwrap().clone();
        let filas: Vec<&Fila> = filas.iter().filter_map(|q| fila(q).ok()).collect();
        let agora: Vec<u64> = filas.iter().map(|f| f.ordem.valor(b)).collect();
        let presa = filas.iter().zip(&agora).any(|(f, v)| f.dentro.try_lock().map_or(true, |e| e.enviado > *v || !e.listas.is_empty() || !e.esperas.is_empty()));
        parada = if presa && agora == antes { parada + 1 } else { 0 };
        antes = agora;
        volta += 1;
        if parada != 3 && volta % 8 != 0 {
            continue;
        }
        // Sem perguntar o valor atual: o jogo pode já ter apagado o semáforo.
        let valor = |m: &Marca| format!("{:?}={}", m.0, m.1);
        eprintln!("larp-d3d vigia: estado");
        crate::criador::AVISOS.lock().unwrap().iter().for_each(|a| eprintln!("    aviso {a}"));
        for (f, v) in filas.iter().zip(&antes) {
            let Ok(e) = f.dentro.try_lock() else {
                eprintln!("larp-d3d vigia: fila {} trancada, em {v}", f.qual);
                continue;
            };
            eprintln!("larp-d3d vigia: fila {} ({:?}) em {v} de {}; guardadas {} listas, {} esperas", f.qual, f.ordem.0, e.enviado, e.listas.len(), e.esperas.len());
            for x in e.esperas.iter() {
                eprintln!("    guardada: espera {}", valor(x));
            }
            for x in e.diario.iter().filter(|x| x.valor + 4 > *v).take(8) {
                eprintln!("    {} {}: {} listas; espera {:?}; sinaliza {:?}", x.o_que, x.valor, x.listas, x.esperas.iter().map(valor).collect::<Vec<_>>(), x.sinais.iter().map(valor).collect::<Vec<_>>());
            }
        }
    }
}
impl Estado {
    fn anota(&mut self, o_que: &'static str, listas: usize, sinais: &[Marca]) {
        if vigia_ligada() {
            if self.diario.len() == 64 {
                self.diario.pop_front();
            }
            self.diario.push_back(Envio { valor: self.enviado + 1, o_que, listas, esperas: self.esperas.clone(), sinais: sinais.to_vec() });
        }
    }
}

pub fn nova(d: &D3D12_COMMAND_QUEUE_DESC) -> Result<ID3D12CommandQueue> {
    // SAFETY: solta com a fila.
    let ordem = unsafe { Cerca::nova(&placa().base, 0) }.map_err(erro_r)?;
    let q: ID3D12CommandQueue = Fila { desc: *d, qual: qual_fila(d.Type), ordem, dentro: Mutex::default(), presos: Presos::default() }.into();
    if vigia_ligada() {
        static TODAS: Mutex<Vec<ID3D12CommandQueue>> = Mutex::new(Vec::new());
        let mut t = TODAS.lock().unwrap();
        t.push(q.clone());
        if t.len() == 1 {
            std::thread::spawn(|| vigia(&TODAS));
        }
    }
    Ok(q)
}
pub fn fila(q: &ID3D12CommandQueue) -> Result<&Fila> {
    q.cast_object_ref::<Fila>().map(|f| &f.this).map_err(|_| E_INVALIDARG.into())
}

/// Entre uma entrega e outra o jogo não põe barreira: tudo o que foi escrito
/// aparece para as seguintes, e para a CPU. Gravada uma vez por fila.
fn fecho(qual: usize) -> Result<vk::CommandBuffer> {
    static F: [OnceLock<vk::CommandBuffer>; 3] = [const { OnceLock::new() }; 3];
    if let Some(c) = F[qual].get() {
        return Ok(*c);
    }
    let (p, d) = (placa(), &placa().base.dev);
    let grava = || {
        // SAFETY: um pool e uma lista que vivem com o processo.
        unsafe {
            let pool = d.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(p.filas[qual].familia), None)?;
            let c = d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1))?[0];
            d.begin_command_buffer(c, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::SIMULTANEOUS_USE))?;
            let m = [vk::MemoryBarrier2::default().src_stage_mask(S::ALL_COMMANDS).src_access_mask(A::MEMORY_WRITE).dst_stage_mask(S::ALL_COMMANDS | S::HOST).dst_access_mask(A::MEMORY_READ | A::MEMORY_WRITE | A::HOST_READ)];
            d.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().memory_barriers(&m));
            d.end_command_buffer(c)?;
            Ok(c)
        }
    };
    let c = grava().map_err(erro_vk)?;
    // Duas threads podem gravar uma cada; a que perde fica sem uso.
    Ok(*F[qual].get_or_init(|| c))
}

/// O que os recursos novos pedem, sempre na fila gráfica.
struct Preparo {
    cerca: Cerca,
    pool: vk::CommandPool,
    valor: u64,
    livres: Vec<vk::CommandBuffer>,
    voando: VecDeque<(u64, vk::CommandBuffer, criador::Preparos)>,
}
static PREPARO: Mutex<Option<Preparo>> = Mutex::new(None);

/// Grava os preparos pendentes e os entrega a `envia` (a lista e o sinal
/// dela), com `PREPARO` trancado; devolve o último.
fn prepara(envia: impl FnOnce(vk::CommandBuffer, Marca) -> Result<()>) -> Result<Option<Marca>> {
    let (p, d) = (placa(), &placa().base.dev);
    let mut t = PREPARO.lock().unwrap();
    // Sempre: os que terminaram seguram recursos que o jogo já pode ter solto.
    if let Some(t) = t.as_mut().filter(|t| !t.voando.is_empty()) {
        let feito = t.cerca.valor(&p.base);
        while let Some(v) = t.voando.pop_front_if(|v| v.0 <= feito) {
            t.livres.push(v.1);
        }
    }
    if let Some(novo) = criador::preparos() {
        if t.is_none() {
            let i = vk::CommandPoolCreateInfo::default().queue_family_index(p.filas[0].familia).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
            // SAFETY: vivem com o processo.
            *t = Some(unsafe { Preparo { cerca: Cerca::nova(&p.base, 0).map_err(erro_r)?, pool: d.create_command_pool(&i, None).map_err(erro_vk)?, valor: 0, livres: vec![], voando: VecDeque::new() } });
        }
        let t = t.as_mut().unwrap();
        // SAFETY: `c` está livre, e `novo` vive até a placa terminar.
        unsafe {
            let c = match t.livres.pop() {
                Some(c) => c,
                None => d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(t.pool).command_buffer_count(1)).map_err(erro_vk)?[0],
            };
            d.begin_command_buffer(c, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).map_err(erro_vk)?;
            novo.grava(c);
            d.end_command_buffer(c).map_err(erro_vk)?;
            envia(c, (t.cerca.0, t.valor + 1))?;
            t.valor += 1;
            t.voando.push_back((t.valor, c, novo));
        }
    }
    Ok(t.as_ref().map(|t| (t.cerca.0, t.valor)))
}

thread_local! {
    static SINAL_VEM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// O próximo `ExecuteCommandLists` desta thread é seguido, sem nada no meio, de um `Signal` na mesma fila: as listas
/// esperam por ele.
pub fn sinal_vem() {
    SINAL_VEM.set(true);
}
/// Os `vkQueueSubmit2` feitos até agora.
pub fn envios() -> u64 {
    larp_vk::fila::ENVIOS.load(std::sync::atomic::Ordering::Relaxed)
}

impl Fila {
    pub fn qual(&self) -> usize {
        self.qual
    }
    /// Envia o que está guardado: primeiro as trocas, depois as listas.
    fn despacha(&self, e: &mut Estado, sinais: &[Marca]) -> Result<()> {
        let p = placa();
        let trocas = std::mem::take(&mut e.trocas);
        if !e.trocando.is_empty() {
            let feito = self.ordem.valor(&p.base);
            while e.trocando.pop_front_if(|t| t.0 <= feito).is_some() {}
        }
        if !(trocas.buffers.is_empty() && trocas.opacas.is_empty() && trocas.imagens.is_empty()) {
            if e.enviado != 0 {
                e.esperas.push((self.ordem.0, e.enviado));
            }
            e.anota("trocas", 0, &[]);
            // SAFETY: espera tudo o que esta fila enviou antes.
            unsafe { p.filas[self.qual].troca(&p.base, &trocas, &e.esperas, &[(self.ordem.0, e.enviado + 1)]) }.map_err(erro_r)?;
            e.esperas.clear();
            e.enviado += 1;
            e.trocou = true;
            let usados = std::mem::take(&mut e.usados);
            e.trocando.push_back((e.enviado, usados));
        }
        if e.listas.is_empty() && e.esperas.is_empty() && sinais.is_empty() {
            return Ok(());
        }
        let troca = e.trocou.then_some((self.ordem.0, e.enviado));
        e.esperas.extend(troca);
        let proximo = (self.ordem.0, e.enviado + 1);
        let (mut perto, mut longe) = ([proximo; 4], Vec::new());
        let s: &[Marca] = if sinais.len() < perto.len() {
            perto[1..=sinais.len()].copy_from_slice(sinais);
            &perto[..=sinais.len()]
        } else {
            longe.push(proximo);
            longe.extend_from_slice(sinais);
            &longe
        };
        let fila = &p.filas[self.qual];
        let mut foi = false;
        if !e.listas.is_empty() {
            // A fila gráfica recebe o preparo antes: a ordem dela basta.
            let m = prepara(|c, sinal| {
                // SAFETY: o preparo está gravado; o jogo mantém as listas até
                // uma cerca dizer que rodaram.
                unsafe {
                    if self.qual == 0 {
                        e.anota("listas", e.listas.len(), sinais);
                        fila.envia_juntos(&p.base, [(troca.as_slice(), &[c], &[sinal]), (&e.esperas, &e.listas, s)]).map_err(erro_r)?;
                        foi = true;
                        Ok(())
                    } else {
                        p.filas[0].envia(&p.base, troca.as_slice(), &[c], &[sinal]).map_err(erro_r)
                    }
                }
            })?;
            if let Some(m) = m && self.qual != 0 && m.1 > e.visto {
                e.visto = m.1;
                e.esperas.push(m);
            }
        }
        if !foi {
            e.anota("listas", e.listas.len(), sinais);
            // SAFETY: o jogo mantém as listas até uma cerca dizer que rodaram.
            unsafe { fila.envia(&p.base, &e.esperas, &e.listas, s) }.map_err(erro_r)?;
        }
        e.esperas.clear();
        e.listas.clear();
        e.enviado += 1;
        e.trocou = false;
        Ok(())
    }
    /// Uma lista nossa depois de tudo o que o jogo entregou, com os semáforos
    /// da tela. Devolve o valor que marca o fim dela em `ordem`.
    pub fn envia_nossa(&self, c: vk::CommandBuffer, espera: Marca, sinal: Marca) -> Result<u64> {
        let mut e = self.dentro.lock().unwrap();
        // O desenho não espera a tela: só a nossa lista.
        if !e.listas.is_empty() {
            self.despacha(&mut e, &[])?;
        }
        e.listas.push(c);
        e.esperas.push(espera);
        self.despacha(&mut e, &[sinal])?;
        Ok(e.enviado)
    }
    pub fn despeja(&self) -> Result<()> {
        self.despacha(&mut self.dentro.lock().unwrap(), &[])
    }
    pub fn espera(&self, valor: u64) -> Result<()> {
        self.ordem.espera(&placa().base, valor, u64::MAX).map(drop).map_err(erro_r)
    }
}
impl Drop for Fila {
    fn drop(&mut self) {
        let _ = self.despeja();
        let v = self.dentro.get_mut().unwrap().enviado;
        let _ = self.espera(v);
        // SAFETY: a placa terminou tudo o que esta fila enviou.
        unsafe { placa().base.dev.destroy_semaphore(self.ordem.0, None) };
    }
}

/// Uma vista de `n` valores do jogo, ou nada se o ponteiro é nulo.
/// # Safety
/// `p`, se não nulo, tem `n` valores.
unsafe fn lista<'a, T>(p: *const T, n: u32) -> Option<&'a [T]> {
    // SAFETY: a de quem chama.
    (!p.is_null()).then(|| unsafe { std::slice::from_raw_parts(p, n as usize) })
}
/// Mais ladrilhos do que qualquer recurso tem.
const TODOS: u32 = 1 << 30;

impl ID3D12CommandQueue_Impl for Fila_Impl {
    fn UpdateTileMappings(&self, r: Ref<ID3D12Resource>, nr: u32, onde: *const D3D12_TILED_RESOURCE_COORDINATE, tam: *const D3D12_TILE_REGION_SIZE, h: Ref<ID3D12Heap>, nf: u32, modos: *const D3D12_TILE_RANGE_FLAGS, inicios: *const u32, contas: *const u32, _f: D3D12_TILE_MAPPING_FLAGS) {
        let Some(r) = r.as_ref() else { return };
        let usado = (r.clone(), h.as_ref().cloned());
        let h = h.as_ref().map(criador::heap);
        // SAFETY: vetores do jogo, com os tamanhos dele.
        let (onde, tam, modos, inicios, contas) = unsafe { (lista(onde, nr), lista(tam, nr), lista(modos, nf), lista(inicios, nf), lista(contas, nf)) };
        let mut e = self.dentro.lock().unwrap();
        // As listas já entregues ainda veem a memória antiga.
        if !e.listas.is_empty() && let Err(x) = self.despacha(&mut e, &[]) {
            eprintln!("larp-d3d: envio antes das trocas: {x}");
        }
        e.usados.push(usado);
        let t = &mut e.trocas;
        // A faixa atual do heap, e quanto dela já foi.
        let (mut f, mut k) = (0usize, 0u32);
        let mut trecho = |mut de: D3D12_TILED_RESOURCE_COORDINATE, mut n: u32| {
            while n != 0 && f < nf as usize {
                let conta = contas.map_or(TODOS, |c| c[f]);
                let junto = n.min(conta - k);
                let em = inicios.map_or(0, |i| i[f]);
                match modos.map_or(D3D12_TILE_RANGE_FLAG_NONE, |m| m[f]) {
                    D3D12_TILE_RANGE_FLAG_SKIP => {}
                    D3D12_TILE_RANGE_FLAG_NULL => criador::ladrilhos(t, r, de, junto, None),
                    D3D12_TILE_RANGE_FLAG_REUSE_SINGLE_TILE => {
                        let fim = junto.min(criador::recurso(r).desc.Width.div_ceil(1 << 16).max(1 << 16) as u32);
                        (0..fim).for_each(|i| criador::ladrilhos(t, r, D3D12_TILED_RESOURCE_COORDINATE { X: de.X + i, ..de }, 1, h.map(|h| (h, em))));
                    }
                    _ => criador::ladrilhos(t, r, de, junto, h.map(|h| (h, em + k))),
                }
                de.X += junto;
                n -= junto;
                k += junto;
                if k == conta {
                    (f, k) = (f + 1, 0);
                }
            }
        };
        for i in 0..nr as usize {
            let de = onde.map_or_else(Default::default, |o| o[i]);
            match tam.map(|t| t[i]) {
                Some(t) if t.UseBox.as_bool() => {
                    for z in 0..u32::from(t.Depth) {
                        for y in 0..u32::from(t.Height) {
                            trecho(D3D12_TILED_RESOURCE_COORDINATE { Y: de.Y + y, Z: de.Z + z, ..de }, t.Width);
                        }
                    }
                }
                Some(t) => trecho(de, t.NumTiles),
                None => trecho(de, if onde.is_some() { 1 } else { TODOS }),
            }
        }
    }
    fn CopyTileMappings(&self, _p: Ref<ID3D12Resource>, _cp: *const D3D12_TILED_RESOURCE_COORDINATE, _d: Ref<ID3D12Resource>, _cd: *const D3D12_TILED_RESOURCE_COORDINATE, _t: *const D3D12_TILE_REGION_SIZE, _f: D3D12_TILE_MAPPING_FLAGS) {
        falta("CopyTileMappings");
    }
    fn ExecuteCommandLists(&self, n: u32, p: *const Option<ID3D12CommandList>) {
        // SAFETY: o vetor do jogo.
        let v = unsafe { lista(p, n) }.unwrap_or_default();
        let junta = SINAL_VEM.take();
        let Ok(fecho) = fecho(self.qual) else { return };
        let mut e = self.dentro.lock().unwrap();
        let antes = e.listas.len();
        for l in v.iter().flatten() {
            match comandos::prontas(l) {
                Some((zera, c)) => e.listas.extend(zera.into_iter().chain([c])),
                None => eprintln!("larp-d3d: uma lista aberta ou com erro foi entregue"),
            }
        }
        if e.listas.len() != antes {
            e.listas.push(fecho);
            // Já: o jogo espera o que as listas escrevem na memória, e nem sempre
            // por uma cerca. Se quem chama avisou que o sinal vem em seguida, elas
            // saem com ele, num envio só.
            if !junta && let Err(x) = self.despacha(&mut e, &[]) {
                eprintln!("larp-d3d: ExecuteCommandLists: {x}");
            }
        }
    }
    fn SetMarker(&self, _m: u32, _p: *const c_void, _n: u32) {}
    fn BeginEvent(&self, _m: u32, _p: *const c_void, _n: u32) {}
    fn EndEvent(&self) {}
    fn Signal(&self, c: Ref<ID3D12Fence>, v: u64) -> Result<()> {
        let c = criador::cerca(c.ok()?).cerca.0;
        self.despacha(&mut self.dentro.lock().unwrap(), &[(c, v)])
    }
    fn Wait(&self, c: Ref<ID3D12Fence>, v: u64) -> Result<()> {
        let c = &criador::cerca(c.ok()?).cerca;
        if c.valor(&placa().base) >= v {
            return Ok(());
        }
        let mut e = self.dentro.lock().unwrap();
        // Só o que veio antes e ainda não saiu não pode esperar por esta: sem
        // nada disso, as esperas se juntam no próximo envio, sem um vazio.
        let t = &e.trocas;
        if !(e.listas.is_empty() && t.buffers.is_empty() && t.opacas.is_empty() && t.imagens.is_empty()) {
            self.despacha(&mut e, &[])?;
        }
        e.esperas.push((c.0, v));
        Ok(())
    }
    fn GetTimestampFrequency(&self) -> Result<u64> {
        let b = &placa().base;
        // SAFETY: uma pergunta simples.
        let ns = unsafe { b.inst.get_physical_device_properties(b.fis) }.limits.timestamp_period;
        Ok((1e9 / f64::from(ns)).round() as u64)
    }
    fn GetClockCalibration(&self, placa_: *mut u64, cpu: *mut u64) -> Result<()> {
        let r = placa().base.relogio.as_ref().ok_or(windows::core::Error::from(E_NOTIMPL))?;
        let d = |t| vk::CalibratedTimestampInfoEXT::default().time_domain(t);
        // SAFETY: os dois relógios existem quando `relogio` existe; os
        // ponteiros são do jogo.
        unsafe {
            let (v, _) = r.get_calibrated_timestamps(&[d(vk::TimeDomainEXT::DEVICE), d(vk::TimeDomainEXT::QUERY_PERFORMANCE_COUNTER)]).map_err(erro_vk)?;
            placa_.as_mut().into_iter().for_each(|p| *p = v[0]);
            cpu.as_mut().into_iter().for_each(|p| *p = v[1]);
        }
        Ok(())
    }
    fn GetDesc(&self) -> D3D12_COMMAND_QUEUE_DESC {
        self.desc
    }
}
