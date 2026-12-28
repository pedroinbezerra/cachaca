//! O dispositivo e tudo o que ele cria (metade A). As funções públicas daqui
//! são o que a metade B usa para chegar dentro dos objetos.
mod assinatura;
mod capacidades;
mod cerca;
pub use cerca::AVISOS;
mod descritores;
pub use descritores::para_dlss;
mod dispositivo;
mod mapa;
pub(crate) mod objeto;
mod pipeline;
mod raios;
mod recurso;
mod regioes;

use crate::comum::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{AsImpl, Interface, Result};

pub use assinatura::{desserializa, serializa};
pub use raios::geometrias;
pub use recurso::{da_tela, ladrilhos};
/// Em cada ExecuteCommandLists, depois das trocas de ladrilhos e antes das
/// listas: `if let Some(p) = preparos()`, grave com `p.grava`, envie, faça as
/// outras filas esperarem, e só solte `p` quando a placa terminar (ele segura
/// os recursos).
pub use regioes::{Preparos, preparos};
/// Por endereço, sem trancas. `estrutura_em` dá uma do tipo genérico (serve
/// para topo e base), criada no primeiro pedido.
pub use regioes::{buffer_em, estrutura_em};

/// O dispositivo do processo, com `comum::PLACA` cheia. A segunda chamada
/// devolve o mesmo.
pub fn cria_dispositivo() -> Result<ID3D12Device> {
    dispositivo::cria()
}
/// O mesmo dispositivo, para os `GetDevice` da metade B.
pub fn dispositivo() -> &'static ID3D12Device12 {
    dispositivo::unico()
}

/// A estrutura atrás de uma interface. Todos os objetos do processo são
/// nossos, e cada classe tem uma cadeia só de interfaces: o ponteiro da base é
/// o da mais nova.
fn dentro<B: Interface, D: Interface + AsImpl<T> + 'static, T: windows::core::ComObjectInner>(b: &B) -> &T {
    // SAFETY: `B` é base de `D`, que é a interface da classe `T`.
    unsafe { (*std::ptr::from_ref(b).cast::<D>()).as_impl() }
}
fn recurso_com(r: &ID3D12Resource) -> &recurso::RecursoCom {
    dentro::<_, ID3D12Resource2, _>(r)
}
fn assinatura_com(a: &ID3D12RootSignature) -> &assinatura::AssinaturaCom {
    dentro::<_, ID3D12RootSignature, _>(a)
}

pub fn recurso(r: &ID3D12Resource) -> &Recurso {
    &recurso_com(r).dentro
}
pub fn heap(h: &ID3D12Heap) -> &Heap {
    &dentro::<_, ID3D12Heap1, recurso::HeapCom>(h).dentro
}
/// Só tem endereço (e `base_gpu`) o heap criado como visível.
pub fn heap_visivel(h: &ID3D12DescriptorHeap) -> &HeapVisivel {
    &dentro::<_, ID3D12DescriptorHeap, descritores::HeapDescritores>(h).dentro
}
pub fn assinatura(a: &ID3D12RootSignature) -> &Assinatura {
    &assinatura_com(a).dentro
}
/// Com vértices, o passo é dinâmico: ligue-os com `cmd_bind_vertex_buffers2`.
pub fn pipeline(p: &ID3D12PipelineState) -> &Pipeline {
    &dentro::<_, ID3D12PipelineState, pipeline::PipelineCom>(p).dentro
}
pub fn indireto(i: &ID3D12CommandSignature) -> &Indireto {
    &dentro::<_, ID3D12CommandSignature, cerca::IndiretoCom>(i).dentro
}
pub fn consultas(q: &ID3D12QueryHeap) -> &Consultas {
    &dentro::<_, ID3D12QueryHeap, cerca::ConsultasCom>(q).dentro
}
pub fn cerca(c: &ID3D12Fence) -> &CercaCom {
    &dentro::<_, ID3D12Fence1, cerca::CercaDoJogo>(c).dentro
}

/// Trata a placa como uma com só `bytes` de memória (0: a que ela tem). Antes de criar o dispositivo.
pub fn limita(bytes: u64) {
    larp_vk::memoria::LIMITE.store(bytes, std::sync::atomic::Ordering::Relaxed);
}

/// O que a nossa camada tem de memória, para o registro.
pub fn conta_de_memoria() -> String {
    let m = &placa().memoria;
    let (u, mb) = (m.uso(), |n: u64| n >> 20);
    let partes: Vec<_> = m.por_classe().into_iter().map(|(t, c, n, r, usado)| format!("tipo {t} {c:?}: {n} blocos, {} de {}", mb(usado), mb(r))).collect();
    let fora = larp_vk::FORA_DA_CONTA.load(std::sync::atomic::Ordering::Relaxed);
    format!("na placa {} MB reservados, {} em uso, {} sozinhos; por fora {}; {}; maiores {:?}", mb(u.reservado), mb(u.usado), u.sozinhos, mb(fora), partes.join("; "), m.maiores(24))
}
