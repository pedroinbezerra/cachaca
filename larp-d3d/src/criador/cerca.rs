//! Cercas, consultas e comandos indiretos.
use super::objeto::*;
use crate::comum::*;
use ash::vk;
use larp_vk::fila::Cerca;
use std::ffi::c_void;
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, OnceLock};
use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, HANDLE};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::System::Threading::SetEvent;
use windows::core::{Error, GUID, IUnknown, IUnknownImpl, PCWSTR, Ref, Result, implement};

#[implement(ID3D12Fence1)]
pub struct CercaDoJogo {
    pub dentro: CercaCom,
    opcoes: D3D12_FENCE_FLAGS,
    presos: Presos,
}
filho!(CercaDoJogo_Impl, ID3D12Pageable_Impl);
impl Drop for CercaDoJogo {
    fn drop(&mut self) {
        // SAFETY: quem espera ou sinaliza segura a cerca; não há mais ninguém.
        unsafe { placa().base.dev.destroy_semaphore(self.dentro.cerca.0, None) };
    }
}
pub fn cria(valor: u64, opcoes: D3D12_FENCE_FLAGS) -> Result<ID3D12Fence1> {
    // SAFETY: o dispositivo vive até o fim.
    let cerca = unsafe { Cerca::nova(&placa().base, valor) }.map_err(erro_r)?;
    Ok(CercaDoJogo { dentro: CercaCom { cerca }, opcoes, presos: Presos::default() }.into())
}
impl ID3D12Fence_Impl for CercaDoJogo_Impl {
    fn GetCompletedValue(&self) -> u64 {
        self.dentro.cerca.valor(&placa().base)
    }
    fn SetEventOnCompletion(&self, valor: u64, evento: HANDLE) -> Result<()> {
        let (b, c) = (&placa().base, &self.dentro.cerca);
        if evento.is_invalid() {
            return c.espera(b, valor, u64::MAX).map(drop).map_err(erro_r);
        }
        if c.valor(b) >= valor {
            // SAFETY: evento do jogo.
            let r = unsafe { SetEvent(evento) };
            anota("na hora", &self.to_interface(), valor, evento, if r.is_ok() { "ok" } else { "ERRO" });
            return r;
        }
        let i: ID3D12Fence1 = self.to_interface();
        anota("pedido", &i, valor, evento, "");
        espera(Pedido { cercas: vec![(i, valor)], todas: true, evento });
        Ok(())
    }
    fn Signal(&self, valor: u64) -> Result<()> {
        let (b, c) = (&placa().base, &self.dentro.cerca);
        // Um semáforo só cresce; o jogo não anda para trás.
        if valor <= c.valor(b) {
            return Ok(());
        }
        c.sinaliza(b, valor).inspect_err(|e| eprintln!("larp-d3d: Signal da CPU: {e}")).map_err(erro_r)
    }
}
impl ID3D12Fence1_Impl for CercaDoJogo_Impl {
    fn GetCreationFlags(&self) -> D3D12_FENCE_FLAGS {
        self.opcoes
    }
}

// ---- eventos ----

pub struct Pedido {
    pub cercas: Vec<(ID3D12Fence1, u64)>,
    pub todas: bool,
    pub evento: HANDLE,
}
/// Cada pedido tem uma thread que dorme direto nas cercas dele; as que
/// terminam ficam para o próximo. São poucos pedidos ao mesmo tempo.
#[derive(Default)]
struct Espera {
    pedidos: VecDeque<Livre<Pedido>>,
    paradas: usize,
}
static ESPERA: Mutex<Espera> = Mutex::new(Espera { pedidos: VecDeque::new(), paradas: 0 });
static CHEGOU: Condvar = Condvar::new();
pub fn espera(p: Pedido) {
    let mut e = ESPERA.lock().unwrap();
    e.pedidos.push_back(Livre(p));
    if e.paradas >= e.pedidos.len() {
        CHEGOU.notify_one();
    } else {
        drop(e);
        std::thread::Builder::new().name("larp cercas".into()).stack_size(64 << 10).spawn(espera_cercas).expect("thread das cercas");
    }
}
fn espera_cercas() {
    let b = &placa().base;
    loop {
        let p = {
            let mut e = ESPERA.lock().unwrap();
            loop {
                if let Some(p) = e.pedidos.pop_front() {
                    break p;
                }
                e.paradas += 1;
                e = CHEGOU.wait(e).unwrap();
                e.paradas -= 1;
            }
        };
        let p = &p.0;
        // Quase sempre uma cerca só: na pilha.
        let (um, varios): (([_; 1], [_; 1]), (Vec<_>, Vec<_>));
        let (s, x): (&[_], &[_]) = if let [(c, v)] = p.cercas.as_slice() {
            um = ([super::cerca(c).cerca.0], [*v]);
            (&um.0, &um.1)
        } else {
            varios = p.cercas.iter().map(|(c, v)| (super::cerca(c).cerca.0, *v)).unzip();
            (&varios.0, &varios.1)
        };
        let como = if p.todas { vk::SemaphoreWaitFlags::empty() } else { vk::SemaphoreWaitFlags::ANY };
        // SAFETY: o pedido segura as cercas. Com a placa perdida a espera acaba
        // com erro, e quem espera precisa acordar para saber.
        if let Err(e) = unsafe { b.dev.wait_semaphores(&vk::SemaphoreWaitInfo::default().flags(como).semaphores(s).values(x), u64::MAX) } {
            eprintln!("larp-d3d: espera de uma cerca: {e}");
        }
        // SAFETY: evento do jogo; se ele já o fechou, nada acontece.
        let r = unsafe { SetEvent(p.evento) };
        p.cercas.iter().for_each(|(c, v)| anota("dado", c, *v, p.evento, if r.is_ok() { "ok" } else { "ERRO" }));
    }
}

/// Para o diagnóstico: os últimos avisos pedidos e dados.
pub static AVISOS: Mutex<Vec<String>> = Mutex::new(Vec::new());
fn anota(o_que: &str, c: &ID3D12Fence1, v: u64, e: HANDLE, r: &str) {
    static V: OnceLock<bool> = OnceLock::new();
    if *V.get_or_init(|| diagnostico::ligado() && std::env::var_os("VODKA_VIGIA").is_some_and(|v| v == "1")) {
        let s = super::cerca(c);
        let t = std::thread::current();
        let l = format!("{o_que} {:?}={v} (em {}) evento {:?} {r} {:?}", s.cerca.0, s.cerca.valor(&placa().base), e.0, t.name().unwrap_or("?"));
        let mut a = AVISOS.lock().unwrap();
        if a.len() == 40 {
            a.remove(0);
        }
        a.push(l);
    }
}
// ---- consultas e indiretos ----

#[implement(ID3D12QueryHeap)]
pub struct ConsultasCom {
    pub dentro: Consultas,
    presos: Presos,
}
filho!(ConsultasCom_Impl, ID3D12Pageable_Impl, ID3D12QueryHeap_Impl);
impl Drop for ConsultasCom {
    fn drop(&mut self) {
        // SAFETY: a placa não usa mais as consultas.
        unsafe { placa().base.dev.destroy_query_pool(self.dentro.pool, None) };
    }
}
pub fn consultas(d: &D3D12_QUERY_HEAP_DESC) -> Result<ID3D12QueryHeap> {
    use vk::QueryPipelineStatisticFlags as S;
    let (tipo, conta) = match d.Type {
        D3D12_QUERY_HEAP_TYPE_OCCLUSION => (vk::QueryType::OCCLUSION, S::empty()),
        D3D12_QUERY_HEAP_TYPE_TIMESTAMP | D3D12_QUERY_HEAP_TYPE_COPY_QUEUE_TIMESTAMP => (vk::QueryType::TIMESTAMP, S::empty()),
        // Os onze contadores do jogo, na mesma ordem.
        D3D12_QUERY_HEAP_TYPE_PIPELINE_STATISTICS => (vk::QueryType::PIPELINE_STATISTICS, S::from_raw(0x7ff)),
        _ => return Err(E_NOTIMPL.into()),
    };
    if d.Count == 0 {
        return Err(E_INVALIDARG.into());
    }
    let b = &placa().base;
    // SAFETY: consultas novas começam zeradas, para que ler uma nunca feita seja válido.
    let pool = unsafe {
        let p = b.dev.create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(tipo).query_count(d.Count).pipeline_statistics(conta), None).map_err(erro_vk)?;
        b.dev.reset_query_pool(p, 0, d.Count);
        p
    };
    Ok(ConsultasCom { dentro: Consultas { pool, tipo: d.Type, quantas: d.Count }, presos: Presos::default() }.into())
}

#[implement(ID3D12CommandSignature)]
pub struct IndiretoCom {
    pub dentro: Indireto,
    presos: Presos,
}
filho!(IndiretoCom_Impl, ID3D12Pageable_Impl, ID3D12CommandSignature_Impl);
/// Só um comando por registro: é o que o jogo pede.
pub fn indireto(d: &D3D12_COMMAND_SIGNATURE_DESC) -> Result<ID3D12CommandSignature> {
    if d.NumArgumentDescs != 1 || d.pArgumentDescs.is_null() {
        return Err(E_NOTIMPL.into());
    }
    // SAFETY: um argumento do jogo.
    let tipo = unsafe { (*d.pArgumentDescs).Type };
    let minimo = match tipo {
        D3D12_INDIRECT_ARGUMENT_TYPE_DRAW => 16,
        D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED => 20,
        D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH | D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH => 12,
        _ => return Err(E_NOTIMPL.into()),
    };
    if d.ByteStride < minimo || !d.ByteStride.is_multiple_of(4) {
        return Err(Error::from(E_INVALIDARG));
    }
    Ok(IndiretoCom { dentro: Indireto { tipo, passo: d.ByteStride }, presos: Presos::default() }.into())
}
