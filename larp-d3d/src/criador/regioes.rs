//! De um endereço da placa ao buffer que o cobre e à estrutura de raios nele,
//! e o que os recursos novos pedem antes do primeiro uso.
use super::{mapa::Mapa, objeto::{Livre, erro_r}, recurso};
use crate::comum::*;
use ash::vk;
use larp_vk::formato::partes;
use std::ptr::null_mut;
use std::sync::{Mutex, OnceLock, atomic::{AtomicPtr, Ordering::*}};
use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::{IUnknown, Interface};

const PAGINA: u64 = 64 << 10;
const FOLHA: usize = 1 << 15;
type Folha = [AtomicPtr<Regiao>; FOLHA];
/// Dois níveis de páginas de 64 KB em 48 bits. As folhas nunca saem; uma
/// entrada some antes da região dela, e só se procura um endereço vivo.
static TABELA: [AtomicPtr<Folha>; 1 << 17] = [const { AtomicPtr::new(null_mut()) }; 1 << 17];

/// Um buffer inteiro, dono da faixa de endereços dele.
pub struct Regiao {
    pub buffer: vk::Buffer,
    pub endereco: u64,
    pub tamanho: u64,
    /// O Vulkan não aceita estruturas em buffers de residência parcial.
    pub raios: bool,
    estruturas: OnceLock<Box<Mapa<u64, vk::AccelerationStructureKHR, 256>>>,
}

fn entrada(pagina: u64, cria: bool) -> Option<&'static AtomicPtr<Regiao>> {
    let f = TABELA.get(pagina as usize / FOLHA)?;
    let mut p = f.load(Acquire);
    if p.is_null() {
        if !cria {
            return None;
        }
        let v: Box<[AtomicPtr<Regiao>]> = (0..FOLHA).map(|_| AtomicPtr::default()).collect();
        let nova = Box::into_raw(v).cast::<Folha>();
        p = match f.compare_exchange(null_mut(), nova, AcqRel, Acquire) {
            Ok(_) => nova,
            Err(outra) => {
                // SAFETY: a nossa não foi publicada.
                drop(unsafe { Box::from_raw(nova) });
                outra
            }
        };
    }
    // SAFETY: as folhas vivem até o fim do processo.
    Some(&unsafe { &*p }[pagina as usize % FOLHA])
}

impl Regiao {
    pub fn nova(buffer: vk::Buffer, endereco: u64, tamanho: u64, raios: bool) -> Box<Regiao> {
        let r = Box::new(Regiao { buffer, endereco, tamanho, raios, estruturas: OnceLock::new() });
        for p in r.paginas() {
            entrada(p, true).expect("endereço de 48 bits").store(std::ptr::from_ref(&*r).cast_mut(), Release);
        }
        r
    }
    fn paginas(&self) -> std::ops::Range<u64> {
        self.endereco / PAGINA..(self.endereco + self.tamanho).div_ceil(PAGINA)
    }
}
impl Drop for Regiao {
    fn drop(&mut self) {
        // Antes de o endereço poder ser de outro buffer.
        larp_vk::raiz::buffer_saiu();
        let eu = std::ptr::from_mut(self);
        for e in self.paginas().filter_map(|p| entrada(p, false)) {
            let _ = e.compare_exchange(eu, null_mut(), AcqRel, Relaxed);
        }
        if let Some(m) = self.estruturas.get_mut() {
            // SAFETY: o recurso sai, e com ele as estruturas: a placa já terminou.
            m.drena(|a| unsafe { placa().base.raios.destroy_acceleration_structure(a, None) });
        }
    }
}

fn regiao(endereco: u64) -> Option<&'static Regiao> {
    let p = entrada(endereco / PAGINA, false)?.load(Acquire);
    // SAFETY: a entrada some antes da região, e quem pergunta tem o recurso vivo.
    let r = unsafe { p.as_ref() }?;
    (endereco >= r.endereco && endereco - r.endereco < r.tamanho).then_some(r)
}
pub fn buffer_em(endereco: u64) -> Option<(vk::Buffer, u64)> {
    regiao(endereco).map(|r| (r.buffer, endereco - r.endereco))
}
/// Com o que resta do buffer a partir dele.
pub fn resto_em(endereco: u64) -> Option<(vk::Buffer, u64, u64)> {
    regiao(endereco).map(|r| (r.buffer, endereco - r.endereco, r.endereco + r.tamanho - endereco))
}
pub fn estrutura_em(endereco: u64) -> Option<vk::AccelerationStructureKHR> {
    let r = regiao(endereco).filter(|r| r.raios && endereco.is_multiple_of(256))?;
    let (b, em) = (&placa().base, endereco - r.endereco);
    r.estruturas.get_or_init(|| Box::new(Mapa::novo())).acha_ou(
        em,
        // SAFETY: vai até o fim do buffer, que vive mais que ela.
        || unsafe { b.estrutura_geral(r.buffer, em, r.tamanho - em) }.map_err(erro_r),
        // SAFETY: ninguém a viu.
        |a| unsafe { b.raios.destroy_acceleration_structure(a, None) },
    ).ok()
}

pub enum Novo {
    Imagem { recurso: ID3D12Resource, zera: bool },
    /// O objeto que tem o buffer, e quantos bytes zerar.
    Bytes { _dono: IUnknown, buffer: vk::Buffer, tamanho: u64 },
}
static NOVOS: Mutex<Livre<Vec<Novo>>> = Mutex::new(Livre(Vec::new()));
/// O vetor de um preparo que a placa terminou, para o próximo.
static SOBRA: Mutex<Livre<Vec<Novo>>> = Mutex::new(Livre(Vec::new()));
pub fn anota(n: Novo) {
    let mut v = NOVOS.lock().unwrap();
    v.0.push(n);
    // Uma carga longa sem envios não segura o que o jogo já soltou.
    let soltos = if v.0.len().is_power_of_two() && v.0.len() >= 64 { separa(&mut v.0) } else { vec![] };
    drop(v);
    drop(soltos);
}
/// Tira os que só esta lista ainda segura: ninguém mais os alcança.
fn separa(v: &mut Vec<Novo>) -> Vec<Novo> {
    v.extract_if(.., |n| {
        let i: &IUnknown = match n {
            Novo::Imagem { recurso, .. } => (&*recurso).into(),
            Novo::Bytes { _dono, .. } => _dono,
        };
        // SAFETY: `i` está vivo, e a referência a mais volta logo.
        unsafe {
            (i.vtable().AddRef)(i.as_raw());
            (i.vtable().Release)(i.as_raw()) == 1
        }
    }).collect()
}

/// O que os recursos novos pedem antes do primeiro uso.
pub struct Preparos(Vec<Novo>);
// SAFETY: guarda interfaces nossas, de qualquer thread.
unsafe impl Send for Preparos {}

pub fn preparos() -> Option<Preparos> {
    let v = {
        let mut n = NOVOS.lock().unwrap();
        if n.0.is_empty() {
            return None;
        }
        std::mem::replace(&mut n.0, std::mem::take(&mut SOBRA.lock().unwrap().0))
    };
    let mut p = Preparos(v);
    drop(separa(&mut p.0));
    (!p.0.is_empty()).then_some(p)
}
impl Drop for Preparos {
    fn drop(&mut self) {
        let mut v = std::mem::take(&mut self.0);
        // Solta os recursos fora das travas.
        v.clear();
        // O de uma carga grande não fica.
        if v.capacity() <= 1024 {
            let mut s = SOBRA.lock().unwrap();
            if s.0.capacity() < v.capacity() {
                s.0 = v;
            }
        }
    }
}

impl Preparos {
    /// `c` grava, e é da fila gráfica.
    /// # Safety
    /// `c` está aberta, fora de um passe.
    pub unsafe fn grava(&self, c: vk::CommandBuffer) {
        use vk::{AccessFlags2 as A, ImageAspectFlags as P, PipelineStageFlags2 as S};
        let d = &placa().base.dev;
        let (mut muda, mut limpa, mut zerou) = (Vec::new(), Vec::new(), false);
        // SAFETY: `self` segura todos os recursos; a de quem chama.
        unsafe {
            for n in &self.0 {
                match n {
                    Novo::Bytes { buffer, tamanho, .. } => {
                        d.cmd_fill_buffer(c, *buffer, 0, *tamanho, 0);
                        zerou = true;
                    }
                    Novo::Imagem { recurso: r, zera } => {
                        let Corpo::Imagem(i) = &recurso(r).corpo else { continue };
                        let faixa = vk::ImageSubresourceRange { aspect_mask: partes(i.formato), level_count: vk::REMAINING_MIP_LEVELS, layer_count: vk::REMAINING_ARRAY_LAYERS, ..Default::default() };
                        if muda.is_empty() {
                            muda.reserve(self.0.len());
                        }
                        muda.push(vk::ImageMemoryBarrier2::default().src_stage_mask(S::TRANSFER).src_access_mask(A::TRANSFER_WRITE).dst_stage_mask(S::ALL_COMMANDS).dst_access_mask(A::MEMORY_READ | A::MEMORY_WRITE).new_layout(vk::ImageLayout::GENERAL).image(i.imagem).subresource_range(faixa));
                        if *zera {
                            limpa.push((i.imagem, faixa));
                        }
                    }
                }
            }
            // Primeiro a memória, depois as imagens que podem estar nela.
            if !muda.is_empty() {
                d.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().image_memory_barriers(&muda));
            }
            for &(i, f) in &limpa {
                if f.aspect_mask == P::COLOR {
                    d.cmd_clear_color_image(c, i, vk::ImageLayout::GENERAL, &vk::ClearColorValue::default(), &[f]);
                } else {
                    d.cmd_clear_depth_stencil_image(c, i, vk::ImageLayout::GENERAL, &vk::ClearDepthStencilValue::default(), &[f]);
                }
            }
            if zerou || !limpa.is_empty() {
                let m = [vk::MemoryBarrier2::default().src_stage_mask(S::TRANSFER).src_access_mask(A::TRANSFER_WRITE).dst_stage_mask(S::ALL_COMMANDS).dst_access_mask(A::MEMORY_READ | A::MEMORY_WRITE)];
                d.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().memory_barriers(&m));
            }
        }
    }
}
