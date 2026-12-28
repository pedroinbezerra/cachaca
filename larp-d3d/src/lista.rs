//! Metade B: filas, alocadores e listas de comandos.
mod alocador;
mod barreiras;
mod comandos;
mod copias;
pub(crate) mod fila;

pub use comandos::{copia_regioes, dlss, sobe_textura};
pub use fila::{envios, sinal_vem};

use crate::comum::placa;
use ash::{khr, vk};
use std::sync::{Mutex, OnceLock};
use windows::{Win32::Graphics::Direct3D12::*, core::Result};

pub fn cria_fila(d: &D3D12_COMMAND_QUEUE_DESC) -> Result<ID3D12CommandQueue> {
    fila::nova(d)
}
pub fn cria_alocador(tipo: D3D12_COMMAND_LIST_TYPE) -> Result<ID3D12CommandAllocator> {
    alocador::novo(tipo)
}
/// Sem alocador a lista nasce fechada, como a de `CreateCommandList1`.
pub fn cria_lista(tipo: D3D12_COMMAND_LIST_TYPE, a: Option<&ID3D12CommandAllocator>) -> Result<ID3D12GraphicsCommandList7> {
    comandos::nova(tipo, a)
}

/// Gráfica, computação ou cópia: a posição em `Placa::filas`.
fn qual_fila(tipo: D3D12_COMMAND_LIST_TYPE) -> usize {
    match tipo {
        D3D12_COMMAND_LIST_TYPE_COMPUTE => 1,
        D3D12_COMMAND_LIST_TYPE_COPY => 2,
        _ => 0,
    }
}

/// O que as listas usam e a base não guarda.
struct Extras {
    indices: khr::maintenance5::Device,
    /// Tabelas vazias, para a lista que não pôs as dela.
    vazias: [u64; 2],
    /// A profundidade de várias amostras pode virar a média delas.
    media: bool,
}
fn extras() -> &'static Extras {
    static E: OnceLock<Extras> = OnceLock::new();
    E.get_or_init(|| {
        use vk::BufferUsageFlags as U;
        let b = &placa().base;
        // SAFETY: buffers pequenos que vivem com o processo.
        let vazias = [U::RESOURCE_DESCRIPTOR_BUFFER_EXT, U::SAMPLER_DESCRIPTOR_BUFFER_EXT].map(|u| unsafe { b.buffer(1 << 16, u, vk::MemoryPropertyFlags::DEVICE_LOCAL) }.map_or(0, |b| b.endereco));
        let mut r = vk::PhysicalDeviceVulkan12Properties::default();
        // SAFETY: uma pergunta simples.
        unsafe { b.inst.get_physical_device_properties2(b.fis, &mut vk::PhysicalDeviceProperties2::default().push_next(&mut r)) };
        Extras { indices: khr::maintenance5::Device::new(&b.inst, &b.dev), vazias, media: r.supported_depth_resolve_modes.contains(vk::ResolveModeFlags::AVERAGE) }
    })
}

/// O que o jogo pediu e aqui não existe: dito uma vez cada.
fn falta(o_que: &'static str) {
    static DITOS: Mutex<Vec<&str>> = Mutex::new(Vec::new());
    let mut d = DITOS.lock().unwrap();
    if !d.contains(&o_que) {
        d.push(o_que);
        eprintln!("larp-d3d: sem suporte: {o_que}");
    }
}
