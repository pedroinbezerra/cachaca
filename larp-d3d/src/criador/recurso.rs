//! Recursos e heaps: próprios, colocados e reservados.
use super::{mapa::Mapa, objeto::*, regioes::{Novo, Regiao, anota}};
use crate::comum::*;
use ash::vk;
use larp_vk::{esparsa::{PEDACO, Trocas, enche}, formato::{comprimido, elemento, formato, partes}, imagem::{Dim, Imagem, Medida, Pedido}, memoria::{Classe, Falta, Lugar, Pedaco}};
use std::ffi::c_void;
use std::sync::OnceLock;
use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY};
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::*};
use windows::core::{Error, GUID, IUnknown, Interface, PCWSTR, Ref, Result, implement};

#[implement(ID3D12Resource2)]
pub struct RecursoCom {
    pub dentro: Recurso,
    pub views: Mapa<[u32; 6], vk::ImageView, 8>,
    pub regiao: Option<Box<Regiao>>,
    ladrilhos: Option<Box<Ladrilhos>>,
    props: Option<(D3D12_HEAP_PROPERTIES, D3D12_HEAP_FLAGS)>,
    presos: Presos,
}
filho!(RecursoCom_Impl, ID3D12Pageable_Impl);

#[implement(ID3D12Heap1)]
pub struct HeapCom {
    pub dentro: Heap,
    /// Cobre o heap todo, quando ele aceita buffers.
    regiao: Option<Box<Regiao>>,
    presos: Presos,
}
filho!(HeapCom_Impl, ID3D12Pageable_Impl);

impl Drop for RecursoCom {
    fn drop(&mut self) {
        let (b, m) = (&placa().base, &placa().memoria);
        drop(self.regiao.take());
        // SAFETY: a última referência saiu: a placa não usa mais nada daqui.
        unsafe {
            self.views.drena(|v| b.dev.destroy_image_view(v, None));
            match &self.dentro.corpo {
                Corpo::Buffer { buffer, endereco, .. } => {
                    larp_vk::falha::buffer(*endereco, 0, false);
                    b.dev.destroy_buffer(*buffer, None);
                }
                Corpo::Imagem(i) => b.dev.destroy_image(i.imagem, None),
                Corpo::DaTela(..) => {}
            }
            self.dentro.pedaco.take().into_iter().for_each(|p| m.solta(p));
        }
    }
}
impl Drop for HeapCom {
    fn drop(&mut self) {
        let p = &mut self.dentro.pedaco;
        // SAFETY: os recursos colocados seguram o heap: não há mais nenhum.
        unsafe {
            if let Some(r) = self.regiao.take() {
                let b = r.buffer;
                drop(r);
                placa().base.dev.destroy_buffer(b, None);
            }
            placa().memoria.solta(std::ptr::read(p));
        }
    }
}

impl ID3D12Resource_Impl for RecursoCom_Impl {
    fn Map(&self, sub: u32, _le: *const D3D12_RANGE, para: *mut *mut c_void) -> Result<()> {
        // A memória que a CPU vê fica mapeada e é coerente.
        match self.dentro.corpo {
            Corpo::Buffer { dados, .. } if dados != 0 && sub == 0 => {
                if !para.is_null() {
                    // SAFETY: ponteiro do jogo.
                    unsafe { *para = dados as *mut c_void };
                }
                Ok(())
            }
            _ => Err(E_INVALIDARG.into()),
        }
    }
    fn Unmap(&self, _sub: u32, _escrito: *const D3D12_RANGE) {}
    fn GetDesc(&self) -> D3D12_RESOURCE_DESC {
        self.dentro.desc
    }
    fn GetGPUVirtualAddress(&self) -> u64 {
        match self.dentro.corpo {
            Corpo::Buffer { endereco, .. } => endereco,
            _ => 0,
        }
    }
    fn WriteToSubresource(&self, _d: u32, _b: *const D3D12_BOX, _s: *const c_void, _l: u32, _f: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn ReadFromSubresource(&self, _d: *mut c_void, _l: u32, _f: u32, _s: u32, _b: *const D3D12_BOX) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetHeapProperties(&self, p: *mut D3D12_HEAP_PROPERTIES, f: *mut D3D12_HEAP_FLAGS) -> Result<()> {
        // Um reservado não tem heap.
        let (props, flags) = self.props.ok_or(Error::from(E_INVALIDARG))?;
        // SAFETY: ponteiros do jogo, ou nulos.
        unsafe {
            p.as_mut().into_iter().for_each(|p| *p = props);
            f.as_mut().into_iter().for_each(|f| *f = flags);
        }
        Ok(())
    }
}
impl ID3D12Resource1_Impl for RecursoCom_Impl {
    fn GetProtectedResourceSession(&self, _r: *const GUID, _p: *mut *mut c_void) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
impl ID3D12Resource2_Impl for RecursoCom_Impl {
    fn GetDesc1(&self) -> D3D12_RESOURCE_DESC1 {
        let d = &self.dentro.desc;
        D3D12_RESOURCE_DESC1 { Dimension: d.Dimension, Alignment: d.Alignment, Width: d.Width, Height: d.Height, DepthOrArraySize: d.DepthOrArraySize, MipLevels: d.MipLevels, Format: d.Format, SampleDesc: d.SampleDesc, Layout: d.Layout, Flags: d.Flags, ..Default::default() }
    }
}
impl ID3D12Heap_Impl for HeapCom_Impl {
    fn GetDesc(&self) -> D3D12_HEAP_DESC {
        self.dentro.desc
    }
}
impl ID3D12Heap1_Impl for HeapCom_Impl {
    fn GetProtectedResourceSession(&self, _r: *const GUID, _p: *mut *mut c_void) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

pub fn sem_desc1(d: &D3D12_RESOURCE_DESC1) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC { Dimension: d.Dimension, Alignment: d.Alignment, Width: d.Width, Height: d.Height, DepthOrArraySize: d.DepthOrArraySize, MipLevels: d.MipLevels, Format: d.Format, SampleDesc: d.SampleDesc, Layout: d.Layout, Flags: d.Flags }
}

/// Um buffer do jogo pode ser usado de qualquer jeito.
fn uso(raios: bool) -> vk::BufferUsageFlags {
    use vk::BufferUsageFlags as U;
    let u = U::TRANSFER_SRC | U::TRANSFER_DST | U::UNIFORM_TEXEL_BUFFER | U::STORAGE_TEXEL_BUFFER | U::UNIFORM_BUFFER | U::STORAGE_BUFFER | U::INDEX_BUFFER | U::VERTEX_BUFFER | U::INDIRECT_BUFFER | U::SHADER_DEVICE_ADDRESS | U::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR;
    if raios { u | U::ACCELERATION_STRUCTURE_STORAGE_KHR } else { u }
}
fn cria_buffer(n: u64, raios: bool) -> Result<(vk::Buffer, vk::MemoryRequirements)> {
    let b = &placa().base;
    let q = b.unicas();
    let i = vk::BufferCreateInfo::default().size(n).usage(uso(raios)).sharing_mode(if q.1 > 1 { vk::SharingMode::CONCURRENT } else { vk::SharingMode::EXCLUSIVE }).queue_family_indices(&q.0[..q.1]);
    // SAFETY: criação simples.
    unsafe {
        let x = b.dev.create_buffer(&i, None).map_err(erro_vk)?;
        Ok((x, b.dev.get_buffer_memory_requirements(x)))
    }
}
fn endereco(b: vk::Buffer) -> u64 {
    // SAFETY: o buffer já tem memória.
    unsafe { placa().base.dev.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(b)) }
}

fn lugar(p: &D3D12_HEAP_PROPERTIES) -> Lugar {
    match p.Type {
        D3D12_HEAP_TYPE_UPLOAD => Lugar::Subida,
        D3D12_HEAP_TYPE_READBACK => Lugar::Leitura,
        D3D12_HEAP_TYPE_GPU_UPLOAD => Lugar::SubidaPlaca,
        D3D12_HEAP_TYPE_CUSTOM => match (p.CPUPageProperty, p.MemoryPoolPreference) {
            (D3D12_CPU_PAGE_PROPERTY_WRITE_BACK, _) => Lugar::Leitura,
            (D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE, D3D12_MEMORY_POOL_L1) => Lugar::SubidaPlaca,
            (D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE, _) => Lugar::Subida,
            _ => Lugar::Placa,
        },
        _ => Lugar::Placa,
    }
}
fn sem_memoria(f: Falta) -> Error {
    match f {
        Falta::Teto => E_OUTOFMEMORY.into(),
        Falta::Placa(e) => erro_vk(e),
    }
}

/// Os tipos de memória em que toda imagem cabe: um heap não sabe o que virá.
pub fn tipos_de_imagem() -> u32 {
    static T: OnceLock<u32> = OnceLock::new();
    *T.get_or_init(|| {
        let p = Pedido { dxgi: 28, dim: Dim::D2, largura: 256, altura: 256, fundo: 1, mips: 1, amostras: 1, alvo: false, profundidade: false, escrita: false };
        let f = |dxgi| Pedido { dxgi, profundidade: true, ..p };
        [p, Pedido { alvo: true, escrita: true, ..p }, Pedido { alvo: true, amostras: 4, ..p }, Pedido { dxgi: 98, ..p }, Pedido { dim: Dim::D3, fundo: 16, ..p }, f(40), f(55), f(20)]
            .iter().filter_map(|p| placa().base.mede(p, Default::default()).ok()).fold(u32::MAX, |a, m| a & m.tipos)
    })
}

fn pedido(d: &D3D12_RESOURCE_DESC, casts: &[DXGI_FORMAT]) -> Result<Pedido> {
    let dim = match d.Dimension {
        D3D12_RESOURCE_DIMENSION_TEXTURE1D => Dim::D1,
        D3D12_RESOURCE_DIMENSION_TEXTURE2D => Dim::D2,
        D3D12_RESOURCE_DIMENSION_TEXTURE3D => Dim::D3,
        _ => return Err(E_INVALIDARG.into()),
    };
    if d.Width == 0 || d.Width > 16384 || d.Height == 0 || d.DepthOrArraySize == 0 || d.Layout == D3D12_TEXTURE_LAYOUT_ROW_MAJOR {
        return Err(E_INVALIDARG.into());
    }
    let tem = |f: D3D12_RESOURCE_FLAGS| d.Flags.contains(f);
    let profundidade = tem(D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL);
    let dxgi = d.Format.0 as u32;
    // Um comprimido que se vê como inteiros pede a mesma permissão das escritas.
    let bloco = |f: u32| formato(f, false).is_some_and(comprimido);
    let outro = bloco(dxgi) && casts.iter().any(|c| !bloco(c.0 as u32));
    Ok(Pedido {
        dxgi, dim, profundidade,
        largura: d.Width as u32, altura: d.Height, fundo: d.DepthOrArraySize.into(), mips: d.MipLevels.into(),
        amostras: d.SampleDesc.Count, alvo: tem(D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET),
        escrita: (tem(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS) && !profundidade) || outro,
    })
}
/// A descrição como o recurso a devolve: mips e alinhamento preenchidos.
fn completa(d: &D3D12_RESOURCE_DESC) -> D3D12_RESOURCE_DESC {
    let mut d = *d;
    d.SampleDesc.Count = d.SampleDesc.Count.max(1);
    if d.Dimension != D3D12_RESOURCE_DIMENSION_BUFFER && d.MipLevels == 0 {
        let fundo = if d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D { d.DepthOrArraySize.into() } else { 1 };
        d.MipLevels = (64 - d.Width.max(d.Height.into()).max(fundo).leading_zeros()) as u16;
    }
    d
}

const ESPARSA: vk::ImageCreateFlags = vk::ImageCreateFlags::from_raw(vk::ImageCreateFlags::SPARSE_BINDING.as_raw() | vk::ImageCreateFlags::SPARSE_RESIDENCY.as_raw() | vk::ImageCreateFlags::SPARSE_ALIASED.as_raw());
const PEQUENO: u64 = 4096;

/// Tamanho e alinhamento no heap; `None` se a placa recusa.
pub fn mede(d: &D3D12_RESOURCE_DESC, casts: &[DXGI_FORMAT]) -> Option<(u64, u64)> {
    if d.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
        return Some((d.Width.max(1).checked_next_multiple_of(PEDACO)?, PEDACO));
    }
    let mut d = completa(d);
    let esparsa = d.Layout == D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE;
    d.Alignment = d.Alignment.max(1);
    let m: Medida = placa().base.mede(&pedido(&d, casts).ok()?, if esparsa { ESPARSA } else { Default::default() }).ok()?;
    let alvo = d.Flags & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL) != D3D12_RESOURCE_FLAG_NONE;
    // As pequenas podem ficar a 4 KB umas das outras, quando o jogo pede assim.
    if d.Alignment == PEQUENO && !alvo && m.alinha <= PEQUENO && m.tamanho <= PEDACO {
        return Some((m.tamanho.next_multiple_of(PEQUENO), PEQUENO));
    }
    let a = m.alinha.max(PEDACO);
    Some((m.tamanho.next_multiple_of(a), a))
}

pub fn cria_heap(d: &D3D12_HEAP_DESC) -> Result<ID3D12Heap1> {
    if d.SizeInBytes == 0 {
        return Err(E_INVALIDARG.into());
    }
    let (n, tem) = (d.SizeInBytes.next_multiple_of(PEDACO), |f| d.Flags.contains(f));
    let onde = lugar(&d.Properties);
    let raios = matches!(onde, Lugar::Placa | Lugar::SubidaPlaca);
    let com = if tem(D3D12_HEAP_FLAG_DENY_BUFFERS) { None } else { Some(cria_buffer(n, raios)?) };
    let desfaz = |e| {
        // SAFETY: ninguém viu o buffer.
        com.iter().for_each(|b| unsafe { placa().base.dev.destroy_buffer(b.0, None) });
        e
    };
    let mut tipos = com.map_or(u32::MAX, |b| b.1.memory_type_bits);
    if !(tem(D3D12_HEAP_FLAG_DENY_RT_DS_TEXTURES) && tem(D3D12_HEAP_FLAG_DENY_NON_RT_DS_TEXTURES)) {
        // Fora da placa o heap serve só a buffers, se as imagens não cabem lá.
        let junto = tipos & tipos_de_imagem();
        if onde == Lugar::Placa || com.is_none() || junto != 0 {
            tipos = junto;
        }
    }
    let alvos = com.is_none() && !tem(D3D12_HEAP_FLAG_DENY_RT_DS_TEXTURES);
    // SAFETY: os tipos vieram da placa.
    let pedaco = unsafe { placa().memoria.pega_em(tipos, onde, Classe::Imagem, n, d.Alignment.max(PEDACO), if alvos { 1.0 } else { 0.5 }) }.map_err(sem_memoria).map_err(desfaz)?;
    if let Some((b, _)) = com {
        // SAFETY: o heap é novo, e o tipo serve ao buffer.
        if let Err(e) = unsafe { placa().base.dev.bind_buffer_memory(b, pedaco.memoria, pedaco.inicio) } {
            // SAFETY: nada usa o pedaço.
            unsafe { placa().memoria.solta(pedaco) };
            return Err(desfaz(erro_vk(e)));
        }
    }
    let mut desc = *d;
    desc.Alignment = d.Alignment.max(PEDACO);
    let (dados, novo) = (pedaco.dados, pedaco.novo);
    let regiao = com.map(|(b, _)| Regiao::nova(b, endereco(b), n, raios));
    let h: ID3D12Heap1 = HeapCom { dentro: Heap { desc, pedaco }, regiao, presos: Presos::default() }.into();
    if !tem(D3D12_HEAP_FLAG_CREATE_NOT_ZEROED) && let Some((buffer, _)) = com {
        zera(&h, dados, novo, buffer, n);
    }
    Ok(h)
}
/// O jogo conta com memória zerada. A CPU zera a que ela vê (menos a `novo`,
/// que é do PC e já vem assim); a placa zera o resto antes do primeiro uso.
fn zera(dono: &impl Interface, dados: usize, novo: bool, buffer: vk::Buffer, tamanho: u64) {
    if dados == 0 {
        let _dono: IUnknown = dono.cast().expect("todo objeto é IUnknown");
        anota(Novo::Bytes { _dono, buffer, tamanho });
    } else if !novo {
        // SAFETY: o pedaço é nosso, mapeado, e ninguém o viu ainda.
        unsafe { (dados as *mut u8).write_bytes(0, tamanho as usize) };
    }
}

pub enum Onde<'a> {
    Proprio(&'a D3D12_HEAP_PROPERTIES, D3D12_HEAP_FLAGS),
    Heap(&'a ID3D12Heap, u64),
    /// Só endereços. Com `raios`, para estruturas.
    Reservado { raios: bool },
}

pub fn cria(d: &D3D12_RESOURCE_DESC, onde: Onde, casts: &[DXGI_FORMAT]) -> Result<ID3D12Resource2> {
    let desc = completa(d);
    if d.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER { buffer(desc, onde) } else { imagem(desc, onde, casts) }
}

fn guarda(desc: D3D12_RESOURCE_DESC, corpo: Corpo, pedaco: Option<Pedaco>, onde: &Onde, regiao: Option<Box<Regiao>>, ladrilhos: Option<Box<Ladrilhos>>) -> ID3D12Resource2 {
    let (heap, props) = match onde {
        Onde::Heap(h, _) => (Some((*h).clone()), Some((super::heap(h).desc.Properties, super::heap(h).desc.Flags))),
        Onde::Proprio(p, f) => (None, Some((**p, *f))),
        Onde::Reservado { .. } => (None, None),
    };
    RecursoCom { dentro: Recurso { desc, corpo, pedaco, esparso: matches!(onde, Onde::Reservado { .. }), heap }, views: Mapa::novo(), regiao, ladrilhos, props, presos: Presos::default() }.into()
}

fn buffer(mut desc: D3D12_RESOURCE_DESC, onde: Onde) -> Result<ID3D12Resource2> {
    let (b, m) = (&placa().base, &placa().memoria);
    if desc.Width == 0 {
        return Err(E_INVALIDARG.into());
    }
    desc.Alignment = PEDACO;
    let n = desc.Width.next_multiple_of(4);
    if let Onde::Reservado { raios } = onde {
        // SAFETY: criação simples; o cheio é enchido antes de sair daqui.
        let (x, e) = unsafe { if raios { b.esparso_cheio(n, uso(true)) } else { b.esparso(n, uso(false)) } }.map_err(erro_r)?;
        let total = desc.Width.div_ceil(PEDACO) as u32;
        if raios && let Err(e) = enche_agora(x, u64::from(total) * PEDACO) {
            // SAFETY: ninguém viu o buffer.
            unsafe { b.dev.destroy_buffer(x, None) };
            return Err(e);
        }
        let r = Regiao::nova(x, e, n, raios);
        let l = Ladrilhos { total, cheio: raios, ..Default::default() };
        larp_vk::falha::buffer(e, n, true);
        return Ok(guarda(desc, Corpo::Buffer { buffer: x, endereco: e, dados: 0 }, None, &onde, Some(r), Some(l.into())));
    }
    let raios = match &onde {
        Onde::Heap(h, _) => matches!(lugar(&super::heap(h).desc.Properties), Lugar::Placa | Lugar::SubidaPlaca),
        Onde::Proprio(p, _) => matches!(lugar(p), Lugar::Placa | Lugar::SubidaPlaca),
        Onde::Reservado { .. } => unreachable!(),
    };
    let (x, nec) = cria_buffer(n, raios)?;
    let resto = || {
        // SAFETY: `x` é novo; o pedaço cobre o buffer, e é de um tipo que serve.
        unsafe {
            match &onde {
                Onde::Heap(h, em) => {
                    let p = &super::heap(h).pedaco;
                    if !em.is_multiple_of(PEDACO) || em + nec.size > p.tamanho || nec.memory_type_bits & 1 << p.tipo() == 0 {
                        return Err(E_INVALIDARG.into());
                    }
                    b.dev.bind_buffer_memory(x, p.memoria, p.inicio + em).map_err(erro_vk)?;
                    Ok((None, if p.dados == 0 { 0 } else { p.dados + *em as usize }))
                }
                Onde::Proprio(props, f) => {
                    let onde = lugar(props);
                    // Na placa, escrito pela CPU e com esta marca: a memória é só dele, para quem muda o mapeamento de lugar.
                    let p = if onde == Lugar::SubidaPlaca && f.contains(D3D12_HEAP_FLAG_ALLOW_SHADER_ATOMICS) {
                        let tipo = m.tipo(nec.memory_type_bits, onde).ok_or(E_OUTOFMEMORY)?;
                        m.pega_sozinho(tipo, Classe::Buffer, nec.size, 0.5)
                    } else {
                        m.pega_em(nec.memory_type_bits, onde, Classe::Buffer, nec.size, nec.alignment.max(PEDACO), 0.5)
                    }.map_err(sem_memoria)?;
                    if let Err(e) = b.dev.bind_buffer_memory(x, p.memoria, p.inicio) {
                        m.solta(p);
                        return Err(erro_vk(e));
                    }
                    let dados = p.dados;
                    Ok((Some(p), dados))
                }
                Onde::Reservado { .. } => unreachable!(),
            }
        }
    };
    let (pedaco, dados) = resto().inspect_err(|_: &Error| {
        // SAFETY: ninguém viu o buffer.
        unsafe { b.dev.destroy_buffer(x, None) }
    })?;
    let e = endereco(x);
    // Num heap, quem responde pelos endereços é o buffer do heap todo.
    let regiao = (super::regioes::buffer_em(e).is_none() || pedaco.is_some()).then(|| Regiao::nova(x, e, n, raios));
    let novo = pedaco.as_ref().map(|p| p.novo);
    larp_vk::falha::buffer(e, n, true);
    let r = guarda(desc, Corpo::Buffer { buffer: x, endereco: e, dados }, pedaco, &onde, regiao, None);
    if let (Onde::Proprio(_, f), Some(novo)) = (&onde, novo) && !f.contains(D3D12_HEAP_FLAG_CREATE_NOT_ZEROED) {
        zera(&r, dados, novo, x, n);
    }
    Ok(r)
}

fn imagem(mut desc: D3D12_RESOURCE_DESC, onde: Onde, casts: &[DXGI_FORMAT]) -> Result<ID3D12Resource2> {
    let (b, m) = (&placa().base, &placa().memoria);
    let p = pedido(&desc, casts)?;
    let esparsa = matches!(onde, Onde::Reservado { .. });
    // SAFETY: a memória é ligada abaixo, ou pelas trocas do jogo.
    let (i, nec) = unsafe { b.imagem_medida(p, if esparsa { ESPARSA } else { Default::default() }) }.map_err(erro_r)?;
    let resto = || {
        // SAFETY: `i` é nova; o pedaço cobre a imagem, e é de um tipo que serve.
        unsafe {
            desc.Alignment = if desc.Alignment == PEQUENO { PEQUENO } else { nec.alinha.max(PEDACO) };
            match &onde {
                Onde::Heap(h, em) => {
                    let p = &super::heap(h).pedaco;
                    if !(p.inicio + em).is_multiple_of(nec.alinha) || em + nec.tamanho > p.tamanho || nec.tipos & 1 << p.tipo() == 0 {
                        return Err(E_INVALIDARG.into());
                    }
                    b.dev.bind_image_memory(i.imagem, p.memoria, p.inicio + em).map_err(erro_vk)?;
                    Ok((None, None))
                }
                Onde::Proprio(props, _) => {
                    // Alvos são os últimos que o sistema deve tirar da placa.
                    let prioridade = if p.alvo || p.profundidade || p.escrita { 1.0 } else { 0.5 };
                    let p = m.pega_em(nec.tipos, lugar(props), Classe::Imagem, nec.tamanho, nec.alinha, prioridade).map_err(sem_memoria)?;
                    if let Err(e) = b.dev.bind_image_memory(i.imagem, p.memoria, p.inicio) {
                        m.solta(p);
                        return Err(erro_vk(e));
                    }
                    Ok((Some(p), None))
                }
                Onde::Reservado { .. } => Ok((None, Some(Box::new(Ladrilhos::da_imagem(&i, nec.alinha)?)))),
            }
        }
    };
    let (pedaco, ladrilhos) = { resto }().inspect_err(|_: &Error| {
        // SAFETY: ninguém viu a imagem.
        unsafe { b.dev.destroy_image(i.imagem, None) }
    })?;
    // Só os alvos mostram o que havia antes; as outras recebem dados logo.
    let zera = matches!(&onde, Onde::Proprio(_, f) if !f.contains(D3D12_HEAP_FLAG_CREATE_NOT_ZEROED)) && (p.alvo || p.profundidade || p.escrita) && !comprimido(i.formato);
    let r = guarda(desc, Corpo::Imagem(i), pedaco, &onde, None, ladrilhos);
    anota(Novo::Imagem { recurso: r.cast()?, zera });
    Ok(r)
}

pub fn da_tela(imagem: vk::Image, formato: DXGI_FORMAT, t: vk::Extent2D) -> ID3D12Resource {
    let desc = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Alignment: PEDACO, Width: t.width.into(), Height: t.height, DepthOrArraySize: 1, MipLevels: 1, Format: formato, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, ..Default::default() };
    let f = larp_vk::formato::formato(formato.0 as u32, false).expect("formato de tela");
    let props = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    guarda(desc, Corpo::DaTela(imagem, f), None, &Onde::Proprio(&props, D3D12_HEAP_FLAG_ALLOW_DISPLAY), None, None).into()
}

// ---- cópias ----

/// Quantos planos o formato tem no jogo: profundidade e estêncil são dois.
pub fn planos(dxgi: u32) -> u32 {
    if matches!(dxgi, 19..=22 | 44..=47) { 2 } else { 1 }
}
/// O formato, os bytes e o lado do bloco de um plano, numa cópia.
fn do_plano(dxgi: u32, plano: u32) -> Option<(i32, u32, u32)> {
    if planos(dxgi) == 2 {
        return Some(if plano == 0 { (39, 4, 1) } else { (60, 1, 1) });
    }
    let (n, lado) = elemento(formato(dxgi, false)?);
    Some((dxgi as i32, n, lado))
}
/// # Safety
/// Os vetores, se não nulos, têm `n` posições.
#[allow(clippy::too_many_arguments)]
pub unsafe fn pegadas(d: &D3D12_RESOURCE_DESC, primeiro: u32, n: u32, base: u64, l: *mut D3D12_PLACED_SUBRESOURCE_FOOTPRINT, linhas: *mut u32, bytes: *mut u64, total: *mut u64) {
    let (d, mut em, mut fim, mut ruim) = (completa(d), 0u64, 0u64, false);
    let volume = d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    let (mips, camadas) = (u32::from(d.MipLevels), if volume { 1 } else { u32::from(d.DepthOrArraySize) });
    for k in 0..n {
        let s = primeiro + k;
        let (mip, plano) = (s % mips.max(1), s / (mips * camadas).max(1));
        let um = if d.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
            (s == 0).then_some((0, 1, 1, d.Width as u32, 1, 1))
        } else {
            do_plano(d.Format.0 as u32, plano).filter(|_| plano < planos(d.Format.0 as u32)).map(|(f, b, lado)| {
                let v = |x: u32| (x >> mip).max(1);
                (f, b, lado, v(d.Width as u32), v(d.Height), if volume { v(d.DepthOrArraySize.into()) } else { 1 })
            })
        };
        let (pe, nl, nb) = match um {
            Some((f, b, lado, w, h, z)) => {
                let (nl, nb) = (h.div_ceil(lado), u64::from(w.div_ceil(lado)) * u64::from(b));
                let passo = nb.next_multiple_of(256);
                em = em.next_multiple_of(512);
                let pe = D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: base + em, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT(f), Width: w.next_multiple_of(lado), Height: h.next_multiple_of(lado), Depth: z, RowPitch: passo as u32 } };
                fim = em + passo * (u64::from(nl) * u64::from(z) - 1) + nb;
                em += passo * u64::from(nl) * u64::from(z);
                (pe, nl, nb)
            }
            None => {
                ruim = true;
                (D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: u64::MAX, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT(-1), Width: u32::MAX, Height: u32::MAX, Depth: u32::MAX, RowPitch: u32::MAX } }, u32::MAX, u64::MAX)
            }
        };
        // SAFETY: a de quem chama.
        unsafe {
            if !l.is_null() { l.add(k as usize).write(pe); }
            if !linhas.is_null() { linhas.add(k as usize).write(nl); }
            if !bytes.is_null() { bytes.add(k as usize).write(nb); }
        }
    }
    // SAFETY: a de quem chama.
    unsafe { total.as_mut().into_iter().for_each(|t| *t = if ruim { u64::MAX } else { fim }) };
}

// ---- ladrilhos ----

#[derive(Clone, Copy)]
struct Parte {
    inicio: u32,
    lado: [u32; 3],
    mip: u32,
    camada: u32,
}
/// Como os ladrilhos de 64 KB de um reservado se numeram.
#[derive(Default)]
struct Ladrilhos {
    total: u32,
    /// Sem memória, aponta para o enchimento.
    cheio: bool,
    grao: [u32; 3],
    partes: Vec<Parte>,
    /// A cauda de mips: primeiro ladrilho, quantos por camada, e onde a placa
    /// a põe (início e passo entre camadas).
    cauda: Option<(u32, u32, u64, u64)>,
    mips_soltos: u32,
}
impl Ladrilhos {
    fn da_imagem(i: &Imagem, alinha: u64) -> Result<Self> {
        // SAFETY: a imagem é esparsa e está viva.
        let v = unsafe { placa().base.dev.get_image_sparse_memory_requirements(i.imagem) };
        // Um plano só, sem dados escondidos e em pedaços de 64 KB: o resto o
        // jogo faz com memória própria.
        let [q] = v[..] else { return Err(E_INVALIDARG.into()) };
        if alinha > PEDACO || q.format_properties.aspect_mask.contains(vk::ImageAspectFlags::METADATA) || partes(i.formato) != q.format_properties.aspect_mask {
            return Err(E_INVALIDARG.into());
        }
        let g = q.format_properties.image_granularity;
        let grao = [g.width, g.height, g.depth];
        let (mut t, mut p) = (0, Vec::new());
        let soltos = q.image_mip_tail_first_lod.min(i.pedido.mips);
        for camada in 0..i.pedido.camadas() {
            for mip in 0..soltos {
                let e = i.pedido.tamanho(mip);
                let lado = [e.width.div_ceil(grao[0]), e.height.div_ceil(grao[1]), e.depth.div_ceil(grao[2])];
                p.push(Parte { inicio: t, lado, mip, camada });
                t += lado[0] * lado[1] * lado[2];
            }
        }
        let mut cauda = None;
        if soltos < i.pedido.mips && q.image_mip_tail_size != 0 {
            let uma = q.format_properties.flags.contains(vk::SparseImageFormatFlags::SINGLE_MIPTAIL);
            let n = q.image_mip_tail_size.div_ceil(PEDACO) as u32;
            cauda = Some((t, n, q.image_mip_tail_offset, q.image_mip_tail_stride));
            t += n * if uma { 1 } else { i.pedido.camadas() };
        }
        Ok(Ladrilhos { total: t, cheio: false, grao, partes: p, cauda, mips_soltos: soltos })
    }
}

/// Uma memória só para tudo o que está reservado e não tem uso.
fn enchimento() -> Result<(vk::DeviceMemory, u64, u64)> {
    static E: OnceLock<Livre<Option<Pedaco>>> = OnceLock::new();
    const N: u64 = 2 << 20;
    let p = E.get_or_init(|| {
        let feito = cria_buffer(N, true).ok().and_then(|(x, nec)| {
            // SAFETY: o buffer só dá os tipos; a memória fica até o fim.
            unsafe {
                placa().base.dev.destroy_buffer(x, None);
                placa().memoria.pega_em(nec.memory_type_bits, Lugar::Placa, Classe::Buffer, N, PEDACO, 0.0).ok()
            }
        });
        Livre(feito)
    });
    p.0.as_ref().map(|p| (p.memoria, p.inicio, N)).ok_or(E_OUTOFMEMORY.into())
}
fn enche_agora(x: vk::Buffer, n: u64) -> Result<()> {
    let p = placa();
    let t = Trocas { buffers: enche(x, 0, n, enchimento()?).collect(), ..Default::default() };
    // SAFETY: a troca termina antes de o buffer ser visto.
    unsafe {
        let c = larp_vk::fila::Cerca::nova(&p.base, 0).map_err(erro_r)?;
        let r = p.filas[0].troca(&p.base, &t, &[], &[(c.0, 1)]).and_then(|()| c.espera(&p.base, 1, u64::MAX));
        p.base.dev.destroy_semaphore(c.0, None);
        r.map(drop).map_err(erro_r)
    }
}

pub fn ladrilhos(t: &mut Trocas, r: &ID3D12Resource, de: D3D12_TILED_RESOURCE_COORDINATE, n: u32, para: Option<(&Heap, u32)>) {
    let r = super::recurso_com(r);
    let Some(l) = &r.ladrilhos else { return };
    let nada = vk::SparseMemoryBindFlags::empty();
    // A memória do ladrilho `k` da faixa.
    let mem = |k: u32| para.map_or((vk::DeviceMemory::null(), 0), |(h, i)| (h.pedaco.memoria, h.pedaco.inicio + u64::from(i + k) * PEDACO));
    match &r.dentro.corpo {
        Corpo::Buffer { buffer, .. } => {
            let n = n.min(l.total.saturating_sub(de.X));
            let (em, bytes) = (u64::from(de.X) * PEDACO, u64::from(n) * PEDACO);
            if n == 0 {
            } else if para.is_none() && l.cheio {
                // Um buffer cheio nasceu com o enchimento: ele existe.
                t.buffers.extend(enchimento().into_iter().flat_map(|e| enche(*buffer, em, bytes, e)));
            } else {
                let (memory, memory_offset) = mem(0);
                t.buffers.push((*buffer, vk::SparseMemoryBind { resource_offset: em, size: bytes, memory, memory_offset, flags: nada }));
            }
        }
        Corpo::Imagem(i) => {
            let mips = i.pedido.mips;
            let (mip, camada) = (de.Subresource % mips, de.Subresource / mips);
            let inicio = if mip < l.mips_soltos {
                let Some(p) = l.partes.get((camada * l.mips_soltos + mip) as usize) else { return };
                p.inicio + de.X + p.lado[0] * (de.Y + p.lado[1] * de.Z)
            } else {
                let Some(c) = l.cauda else { return };
                c.0 + de.X
            };
            let fim = (inicio + n).min(l.total);
            let mut x = inicio;
            let mut p = l.partes.partition_point(|p| p.inicio <= x).saturating_sub(1);
            while x < fim {
                let (memory, memory_offset) = mem(x - inicio);
                if let Some(c) = l.cauda && x >= c.0 {
                    let (camada, k) = ((x - c.0) / c.1, (x - c.0) % c.1);
                    let junto = (c.1 - k).min(fim - x);
                    t.opacas.push((i.imagem, vk::SparseMemoryBind { resource_offset: c.2 + u64::from(camada) * c.3 + u64::from(k) * PEDACO, size: u64::from(junto) * PEDACO, memory, memory_offset, flags: nada }));
                    x += junto;
                    continue;
                }
                let q = l.partes[p];
                let k = x - q.inicio;
                if k >= q.lado[0] * q.lado[1] * q.lado[2] {
                    p += 1;
                    continue;
                }
                // Uma fila de ladrilhos por vez.
                let (cx, cy, cz) = (k % q.lado[0], k / q.lado[0] % q.lado[1], k / q.lado[0] / q.lado[1]);
                let junto = (q.lado[0] - cx).min(fim - x);
                let (e, g) = (i.pedido.tamanho(q.mip), l.grao);
                let o = [cx * g[0], cy * g[1], cz * g[2]];
                t.imagens.push((i.imagem, vk::SparseImageMemoryBind {
                    subresource: vk::ImageSubresource { aspect_mask: partes(i.formato), mip_level: q.mip, array_layer: q.camada },
                    offset: vk::Offset3D { x: o[0] as i32, y: o[1] as i32, z: o[2] as i32 },
                    extent: vk::Extent3D { width: (junto * g[0]).min(e.width - o[0]), height: g[1].min(e.height - o[1]), depth: g[2].min(e.depth - o[2]) },
                    memory, memory_offset, flags: nada,
                }));
                x += junto;
            }
        }
        Corpo::DaTela(..) => {}
    }
}

/// # Safety
/// Ponteiros do jogo, ou nulos; `partes` tem `*n_partes` posições.
pub unsafe fn mostra_ladrilhos(r: &ID3D12Resource, total: *mut u32, cauda: *mut D3D12_PACKED_MIP_INFO, forma: *mut D3D12_TILE_SHAPE, n_partes: *mut u32, primeira: u32, partes: *mut D3D12_SUBRESOURCE_TILING) {
    let r = super::recurso_com(r);
    let vazio = Ladrilhos::default();
    let l = r.ladrilhos.as_deref().unwrap_or(&vazio);
    let (mips, camadas) = match &r.dentro.corpo {
        Corpo::Imagem(i) => (i.pedido.mips, i.pedido.camadas()),
        _ => (1, 1),
    };
    // SAFETY: a de quem chama.
    unsafe {
        total.as_mut().into_iter().for_each(|t| *t = l.total);
        if let Some(c) = cauda.as_mut() {
            let (de, n) = l.cauda.map_or((0, 0), |c| (c.0, l.total - c.0));
            *c = D3D12_PACKED_MIP_INFO { NumStandardMips: l.mips_soltos as u8, NumPackedMips: if l.partes.is_empty() && l.cauda.is_none() { 0 } else { (mips - l.mips_soltos) as u8 }, NumTilesForPackedMips: n, StartTileIndexInOverallResource: de };
        }
        if let Some(f) = forma.as_mut() {
            let g = if l.grao[0] == 0 { [PEDACO as u32, 1, 1] } else { l.grao };
            *f = D3D12_TILE_SHAPE { WidthInTexels: g[0], HeightInTexels: g[1], DepthInTexels: g[2] };
        }
        if let Some(n) = n_partes.as_mut() {
            let mut feitas = 0;
            while feitas < *n && primeira + feitas < mips * camadas && !partes.is_null() {
                let s = primeira + feitas;
                let (mip, camada) = (s % mips, s / mips);
                let p = l.partes.get((camada * l.mips_soltos + mip) as usize).filter(|_| mip < l.mips_soltos);
                let x = match p {
                    Some(p) => D3D12_SUBRESOURCE_TILING { WidthInTiles: p.lado[0], HeightInTiles: p.lado[1] as u16, DepthInTiles: p.lado[2] as u16, StartTileIndexInOverallResource: p.inicio },
                    None if l.grao[0] == 0 => D3D12_SUBRESOURCE_TILING { WidthInTiles: l.total, HeightInTiles: 1, DepthInTiles: 1, StartTileIndexInOverallResource: 0 },
                    None => D3D12_SUBRESOURCE_TILING { StartTileIndexInOverallResource: u32::MAX, ..Default::default() },
                };
                partes.add(feitas as usize).write(x);
                feitas += 1;
            }
            *n = feitas;
        }
    }
}
