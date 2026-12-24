//! De onde saem os buffers de comandos: um por lista aberta, usados de novo
//! quando o jogo diz que a placa terminou.
use super::qual_fila;
use crate::{comum::placa, criador::objeto::*};
use ash::vk;
use larp_vk::Buffer;
use std::{cell::UnsafeCell, ffi::c_void};
use windows::{
    Win32::{Foundation::E_INVALIDARG, Graphics::Direct3D12::*},
    core::{GUID, IUnknown, Interface, PCWSTR, Ref, Result, implement},
};

#[implement(ID3D12CommandAllocator)]
pub struct Alocador {
    dentro: UnsafeCell<Piscina>,
    pub qual: usize,
    presos: Presos,
}
filho!(Alocador_Impl, ID3D12Pageable_Impl);

/// Consultas de tamanho compactado por conjunto, e bytes por rascunho.
const TAMANHOS: u32 = 256;
const RASCUNHO: u64 = 64 << 10;

/// Tudo aqui é de uma lista por vez, e volta inteiro em `Reset`.
pub struct Piscina {
    pool: vk::CommandPool,
    feitos: Vec<vk::CommandBuffer>,
    usados: usize,
    tamanhos: Vec<vk::QueryPool>,
    tam_usados: u32,
    pub views: Vec<vk::ImageView>,
    rascunhos: Vec<Buffer>,
    ras_usados: u64,
}

pub fn novo(tipo: D3D12_COMMAND_LIST_TYPE) -> Result<ID3D12CommandAllocator> {
    let (p, qual) = (placa(), qual_fila(tipo));
    let i = vk::CommandPoolCreateInfo::default().queue_family_index(p.filas[qual].familia);
    // SAFETY: criação simples.
    let pool = unsafe { p.base.dev.create_command_pool(&i, None) }.map_err(erro_vk)?;
    let dentro = Piscina { pool, feitos: vec![], usados: 0, tamanhos: vec![], tam_usados: 0, views: vec![], rascunhos: vec![], ras_usados: 0 };
    Ok(Alocador { dentro: UnsafeCell::new(dentro), qual, presos: Presos::default() }.into())
}
pub fn alocador(a: &ID3D12CommandAllocator) -> Result<&Alocador> {
    a.cast_object_ref::<Alocador>().map(|a| &a.this).map_err(|_| E_INVALIDARG.into())
}

impl Alocador {
    /// # Safety
    /// Só a lista que grava neste alocador, ou `Reset` sem nenhuma, chama.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn piscina(&self) -> &mut Piscina {
        // SAFETY: a de quem chama.
        unsafe { &mut *self.dentro.get() }
    }
}

impl Piscina {
    pub fn proximo(&mut self) -> Result<vk::CommandBuffer> {
        if self.usados == self.feitos.len() {
            let i = vk::CommandBufferAllocateInfo::default().command_pool(self.pool).command_buffer_count(4);
            // SAFETY: o pool é só deste alocador.
            self.feitos.extend(unsafe { placa().base.dev.allocate_command_buffers(&i) }.map_err(erro_vk)?);
        }
        self.usados += 1;
        Ok(self.feitos[self.usados - 1])
    }
    /// Até `n` consultas seguidas de tamanho compactado, por zerar.
    pub fn tamanhos(&mut self, n: u32) -> Result<(vk::QueryPool, u32, u32)> {
        let (qual, em) = (self.tam_usados / TAMANHOS, self.tam_usados % TAMANHOS);
        if qual as usize == self.tamanhos.len() {
            let i = vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR).query_count(TAMANHOS);
            // SAFETY: criação simples.
            self.tamanhos.push(unsafe { placa().base.dev.create_query_pool(&i, None) }.map_err(erro_vk)?);
        }
        let n = n.min(TAMANHOS - em);
        self.tam_usados += n;
        Ok((self.tamanhos[qual as usize], em, n))
    }
    /// Memória da placa que vale até a lista rodar: buffer, início e endereço.
    pub fn rascunho(&mut self, n: u64) -> Result<(vk::Buffer, u64, u64)> {
        let n = n.next_multiple_of(256);
        // Antes de andar no rascunho: recusado depois, o próximo pedido pularia um buffer.
        if n > RASCUNHO {
            return Err(E_INVALIDARG.into());
        }
        let resta = RASCUNHO - self.ras_usados % RASCUNHO;
        if n > resta {
            self.ras_usados += resta;
        }
        let (qual, em) = ((self.ras_usados / RASCUNHO) as usize, self.ras_usados % RASCUNHO);
        if qual == self.rascunhos.len() {
            let uso = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::INDIRECT_BUFFER | vk::BufferUsageFlags::TRANSFER_DST;
            // SAFETY: solto com o alocador.
            self.rascunhos.push(unsafe { placa().base.buffer(RASCUNHO, uso, vk::MemoryPropertyFlags::DEVICE_LOCAL) }.map_err(erro_r)?);
        }
        self.ras_usados += n;
        let b = &self.rascunhos[qual];
        Ok((b.buffer, em, b.endereco + em))
    }
    fn solta_views(&mut self) {
        // SAFETY: a placa terminou as listas deste alocador.
        self.views.drain(..).for_each(|v| unsafe { placa().base.dev.destroy_image_view(v, None) });
    }
}

impl ID3D12CommandAllocator_Impl for Alocador_Impl {
    fn Reset(&self) -> Result<()> {
        // SAFETY: o jogo garante que a placa terminou e que ninguém grava aqui.
        unsafe {
            let p = self.piscina();
            p.solta_views();
            (p.usados, p.tam_usados, p.ras_usados) = (0, 0, 0);
            placa().base.dev.reset_command_pool(p.pool, vk::CommandPoolResetFlags::empty()).map_err(erro_vk)
        }
    }
}
impl Drop for Alocador {
    fn drop(&mut self) {
        let (d, p) = (&placa().base.dev, self.dentro.get_mut());
        p.solta_views();
        // SAFETY: a placa terminou as listas deste alocador.
        unsafe {
            d.destroy_command_pool(p.pool, None);
            p.tamanhos.drain(..).for_each(|q| d.destroy_query_pool(q, None));
            for b in p.rascunhos.drain(..) {
                d.destroy_buffer(b.buffer, None);
                d.free_memory(b.memoria, None);
            }
        }
    }
}
