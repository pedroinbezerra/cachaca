//! O binário que o driver compila, pipeline a pipeline
//! (`VK_KHR_pipeline_binary`, que o ash ainda não tem). Com ele nada depende
//! do cache em disco do driver, que na NVIDIA perde o que não coube nem
//! gravou a tempo.
use crate::{R, zstd};
use ash::vk;
use std::ffi::{CStr, c_void};
use std::ptr::null;

pub(crate) const NOME: &CStr = c"VK_KHR_pipeline_binary";
const CAPTURA: u64 = 1 << 31;
const T: i32 = 1_000_483_000;

/// `VkDevicePipelineBinaryInternalCacheControlKHR`, com a mesma forma de `Recurso`.
pub(crate) const SEM_CACHE_INTERNO: i32 = T + 8;

/// `VkPhysicalDevicePipelineBinaryFeaturesKHR`.
#[repr(C)]
pub(crate) struct Recurso {
    pub tipo: i32,
    pub p_next: *mut c_void,
    pub liga: vk::Bool32,
}
impl Recurso {
    pub fn novo(p_next: *mut c_void) -> Self {
        Recurso { tipo: T, p_next, liga: 1 }
    }
}

type Punho = u64;
#[repr(C)]
#[derive(Clone, Copy)]
struct Chave {
    tipo: i32,
    p_next: *const c_void,
    n: u32,
    chave: [u8; 32],
}
const CHAVE: Chave = Chave { tipo: T + 3, p_next: null(), n: 0, chave: [0; 32] };
#[repr(C)]
struct Dado {
    n: usize,
    p: *const u8,
}
#[repr(C)]
struct ChavesEDados {
    n: u32,
    chaves: *const Chave,
    dados: *const Dado,
}
#[repr(C)]
struct Cria {
    tipo: i32,
    p_next: *const c_void,
    dados: *const ChavesEDados,
    pipeline: vk::Pipeline,
    info: *const c_void,
}
#[repr(C)]
struct Punhos {
    tipo: i32,
    p_next: *const c_void,
    n: u32,
    p: *mut Punho,
}
/// `VkReleaseCapturedPipelineDataInfoKHR` e `VkPipelineBinaryDataInfoKHR`.
#[repr(C)]
struct DeUm {
    tipo: i32,
    p_next: *const c_void,
    punho: u64,
}
/// `VkPipelineBinaryInfoKHR`.
#[repr(C)]
struct Usa {
    tipo: i32,
    p_next: *const c_void,
    n: u32,
    p: *const Punho,
}

/// Uma parte do binário de um pipeline, como vai a disco.
#[derive(Clone, PartialEq, Debug)]
pub struct Parte {
    pub chave: Vec<u8>,
    pub dados: Vec<u8>,
    /// Sem compressão: vale a pena comprimir ao guardar.
    pub solto: bool,
}

/// De onde vem o código de máquina.
#[derive(Clone, Copy)]
pub enum Origem<'a> {
    Compila,
    /// Compila e deixa `Base::binarios` ler o resultado.
    Captura,
    /// Nada é compilado, e os estágios não precisam de shader.
    Prontos(&'a Prontos<'a>),
}

type Fn4<A, B, C> = unsafe extern "system" fn(vk::Device, A, B, C) -> vk::Result;
pub struct Funcoes {
    cria: Fn4<*const Cria, *const c_void, *mut Punhos>,
    destroi: unsafe extern "system" fn(vk::Device, Punho, *const c_void),
    le: unsafe extern "system" fn(vk::Device, *const DeUm, *mut Chave, *mut usize, *mut u8) -> vk::Result,
    solta: unsafe extern "system" fn(vk::Device, *const DeUm, *const c_void) -> vk::Result,
}
impl Funcoes {
    /// # Safety
    /// O dispositivo foi criado com a extensão.
    pub(crate) unsafe fn carrega(inst: &ash::Instance, dev: &ash::Device) -> Option<Self> {
        // SAFETY: os tipos são os da especificação.
        unsafe {
            let f = |n: &CStr| inst.get_device_proc_addr(dev.handle(), n.as_ptr());
            Some(Funcoes {
                cria: std::mem::transmute::<unsafe extern "system" fn(), _>(f(c"vkCreatePipelineBinariesKHR")?),
                destroi: std::mem::transmute::<unsafe extern "system" fn(), _>(f(c"vkDestroyPipelineBinaryKHR")?),
                le: std::mem::transmute::<unsafe extern "system" fn(), _>(f(c"vkGetPipelineBinaryDataKHR")?),
                solta: std::mem::transmute::<unsafe extern "system" fn(), _>(f(c"vkReleaseCapturedPipelineDataKHR")?),
            })
        }
    }
}

/// Binários lidos do disco, enquanto se cria o pipeline com eles.
pub struct Prontos<'a> {
    base: &'a crate::Base,
    punhos: Vec<Punho>,
}
impl Drop for Prontos<'_> {
    fn drop(&mut self) {
        if let Some(f) = &self.base.binario {
            // SAFETY: são nossos, e o pipeline não precisa mais deles.
            self.punhos.iter().filter(|&&p| p != 0).for_each(|&p| unsafe { (f.destroi)(self.base.dev.handle(), p, null()) });
        }
    }
}

/// O que se prende à criação: as opções e, se houver, os binários.
pub(crate) struct Corrente {
    opcoes: vk::PipelineCreateFlags2CreateInfoKHR<'static>,
    usa: Usa,
}
impl Corrente {
    pub fn nova(o: Origem) -> Self {
        let mut f = vk::PipelineCreateFlags2KHR::DESCRIPTOR_BUFFER_EXT;
        let mut usa = Usa { tipo: T + 2, p_next: null(), n: 0, p: null() };
        match o {
            Origem::Compila => {}
            Origem::Captura => f |= vk::PipelineCreateFlags2KHR::from_raw(CAPTURA),
            Origem::Prontos(p) => (usa.n, usa.p) = (p.punhos.len() as u32, p.punhos.as_ptr()),
        }
        Corrente { opcoes: vk::PipelineCreateFlags2CreateInfoKHR::default().flags(f), usa }
    }
    /// Põe tudo antes de `resto`. Vale enquanto `self` não se mover.
    pub fn liga(&mut self, resto: *const c_void) -> *const c_void {
        self.usa.p_next = resto;
        self.opcoes.p_next = if self.usa.n == 0 { resto } else { (&raw const self.usa).cast() };
        (&raw const self.opcoes).cast()
    }
}

/// Depois de uns milhares de shaders o driver da NVIDIA treina um dicionário
/// zstd e o entrega como mais uma parte, de 2 MB, em cada pipeline. E recusa
/// em outro processo tudo o que depende dele (medido: 100 de 100). O mesmo
/// conteúdo num quadro sem dicionário ele aceita: cada parte é o tamanho
/// aberto (4 bytes) e o quadro.
fn sem_dicionario(partes: Vec<Parte>) -> R<Vec<Parte>> {
    let e_dic = |p: &Parte| p.dados.starts_with(&zstd::DICIONARIO);
    let Some(d) = partes.iter().position(e_dic) else { return Ok(partes) };
    let dic = zstd::dicionario(&partes[d].dados).ok_or("dicionário que não abre")?;
    partes.iter().filter(|p| !e_dic(p)).map(|p| {
        let (n, quadro) = p.dados.split_first_chunk::<4>().ok_or("parte curta")?;
        let aberto = zstd::abre(quadro, &dic).filter(|a| a.len() == u32::from_le_bytes(*n) as usize).ok_or("quadro que não abre")?;
        Ok(Parte { chave: p.chave.clone(), dados: [&n[..], &zstd::embala(&aberto)].concat(), solto: true })
    }).collect()
}

impl crate::Base {
    /// A placa entrega e aceita binários por pipeline.
    pub fn tem_binarios(&self) -> bool {
        self.binario.is_some()
    }

    /// Lê e solta o que um pipeline criado com `Origem::Captura` guardou.
    /// # Safety
    /// O pipeline está vivo e foi criado assim.
    pub unsafe fn binarios(&self, pipeline: vk::Pipeline) -> R<Vec<Parte>> {
        let f = self.binario.as_ref().ok_or("sem VK_KHR_pipeline_binary")?;
        let d = self.dev.handle();
        // SAFETY: a de quem chama; as estruturas vivem até o fim de cada chamada.
        unsafe {
            let c = Cria { tipo: T + 1, p_next: null(), dados: null(), pipeline, info: null() };
            let mut n = Punhos { tipo: T + 9, p_next: null(), n: 0, p: std::ptr::null_mut() };
            (f.cria)(d, &c, null(), &mut n).result()?;
            let mut p = Prontos { base: self, punhos: vec![0; n.n as usize] };
            n.p = p.punhos.as_mut_ptr();
            (f.cria)(d, &c, null(), &mut n).result()?;
            let partes = p.punhos.iter().map(|&punho| {
                let i = DeUm { tipo: T + 6, p_next: null(), punho };
                let (mut chave, mut n) = (CHAVE, 0);
                (f.le)(d, &i, &mut chave, &mut n, std::ptr::null_mut()).result()?;
                let mut dados = vec![0; n];
                (f.le)(d, &i, &mut chave, &mut n, dados.as_mut_ptr()).result()?;
                dados.truncate(n);
                Ok(Parte { chave: chave.chave[..chave.n.min(32) as usize].to_vec(), dados, solto: false })
            }).collect::<R<Vec<_>>>().and_then(sem_dicionario);
            let s = DeUm { tipo: T + 5, p_next: null(), punho: ash::vk::Handle::as_raw(pipeline) };
            (f.solta)(d, &s, null()).result()?;
            partes
        }
    }

    /// Entrega ao driver binários que vieram do disco.
    pub fn prontos(&self, partes: &[Parte]) -> R<Prontos<'_>> {
        let f = self.binario.as_ref().ok_or("sem VK_KHR_pipeline_binary")?;
        if partes.is_empty() || partes.iter().any(|p| p.chave.len() > 32) {
            return Err("binário vazio".into());
        }
        let chaves: Vec<_> = partes.iter().map(|p| {
            let mut c = Chave { n: p.chave.len() as u32, ..CHAVE };
            c.chave[..p.chave.len()].copy_from_slice(&p.chave);
            c
        }).collect();
        let dados: Vec<_> = partes.iter().map(|p| Dado { n: p.dados.len(), p: p.dados.as_ptr() }).collect();
        let k = ChavesEDados { n: partes.len() as u32, chaves: chaves.as_ptr(), dados: dados.as_ptr() };
        let c = Cria { tipo: T + 1, p_next: null(), dados: &k, pipeline: vk::Pipeline::null(), info: null() };
        let mut r = Prontos { base: self, punhos: vec![0; partes.len()] };
        let mut n = Punhos { tipo: T + 9, p_next: null(), n: partes.len() as u32, p: r.punhos.as_mut_ptr() };
        // SAFETY: tudo vive até o fim da chamada.
        unsafe { (f.cria)(self.dev.handle(), &c, null(), &mut n) }.result()?;
        Ok(r)
    }
}
