//! O que as duas metades (dispositivo e listas) compartilham. Cada objeto COM
//! guarda um destes; a outra metade chega nele por `dentro`.
use ash::vk;
use larp_vk::{Base, fila::{Cerca, Fila}, imagem::Imagem, memoria::{Memoria, Pedaco}, raiz::Raiz};
use std::sync::{Arc, OnceLock};
use windows::Win32::Graphics::Direct3D12::*;

/// O dispositivo único do processo.
pub struct Placa {
    pub base: Base,
    pub memoria: Memoria,
    /// Gráfica, computação e cópia.
    pub filas: [Fila; 3],
}
pub static PLACA: OnceLock<Placa> = OnceLock::new();
pub fn placa() -> &'static Placa {
    PLACA.get().expect("o dispositivo vem antes")
}

pub enum Corpo {
    Buffer { buffer: vk::Buffer, endereco: u64, dados: usize },
    Imagem(Imagem),
    /// Da tela: não é nossa para destruir.
    DaTela(vk::Image, vk::Format),
}
pub struct Recurso {
    pub desc: D3D12_RESOURCE_DESC,
    pub corpo: Corpo,
    pub pedaco: Option<Pedaco>,
    pub esparso: bool,
    /// O heap em que foi colocado vive enquanto o recurso viver.
    pub heap: Option<ID3D12Heap>,
}
pub struct Heap {
    pub desc: D3D12_HEAP_DESC,
    pub pedaco: Pedaco,
}

/// Uma view de alvo ou profundidade, já pronta para o passe.
#[derive(Clone, Copy, Default)]
pub struct Alvo {
    pub view: vk::ImageView,
    pub imagem: vk::Image,
    pub formato: vk::Format,
    pub tamanho: vk::Extent2D,
    pub partes: vk::ImageAspectFlags,
    pub faixa: vk::ImageSubresourceRange,
}
/// O ponteiro de CPU de um RTV ou DSV é o endereço de um destes.
/// # Safety
/// `h` veio de um heap RTV ou DSV vivo, com a posição já escrita.
pub unsafe fn alvo(h: D3D12_CPU_DESCRIPTOR_HANDLE) -> Alvo {
    // SAFETY: a de quem chama.
    unsafe { *(h.ptr as *const Alvo) }
}

/// Um heap de recursos ou samplers visível aos shaders. O handle de GPU da
/// posição `i` é `base_gpu + i * passo`, e `passo` é o que
/// `GetDescriptorHandleIncrementSize` devolve; `base_gpu` nunca é zero.
pub struct HeapVisivel {
    pub samplers: bool,
    /// O endereço do buffer de descritores na placa.
    pub endereco: u64,
    pub base_gpu: u64,
    pub passo: u64,
    pub quantos: u32,
}

pub struct Assinatura {
    pub raiz: Arc<Raiz>,
    pub layout: vk::PipelineLayout,
}
pub struct Pipeline {
    pub pipeline: vk::Pipeline,
    pub compute: bool,
    pub malha: bool,
    /// O valor de índice que corta uma faixa está ligado.
    pub corta_faixa: bool,
    pub layout: vk::PipelineLayout,
}
/// Um comando indireto por registro, com o passo entre registros.
pub struct Indireto {
    pub tipo: D3D12_INDIRECT_ARGUMENT_TYPE,
    pub passo: u32,
}
pub struct Consultas {
    pub pool: vk::QueryPool,
    pub tipo: D3D12_QUERY_HEAP_TYPE,
    pub quantas: u32,
}
pub struct CercaCom {
    pub cerca: Cerca,
}
