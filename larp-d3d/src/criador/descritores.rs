//! Heaps de descritores. O ponteiro de CPU é a própria posição: na memória da
//! placa nos visíveis, na do PC nos outros. Escrever ou copiar é montar os
//! bytes e pôr no lugar, sem trancas nem memória nova.
use super::{mapa::Mapa, objeto::*, recurso::RecursoCom, regioes::estrutura_em};
use crate::comum::*;
use ash::vk;
use larp_vk::{formato::{elemento, formato, partes}, imagem::{Dim, Imagem, Pedido}, memoria::{Classe, Lugar, Pedaco}};
use std::ffi::c_void;
use windows::Win32::Foundation::{E_INVALIDARG, E_OUTOFMEMORY};
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{GUID, IUnknown, PCWSTR, Ref, Result, implement};

type H = D3D12_CPU_DESCRIPTOR_HANDLE;
/// As tabelas dos layouts: nenhum heap visível é maior.
pub const TABELAS: (u32, u32) = (1 << 20, 2048);
/// Nenhuma placa usa posições maiores (`cria_dispositivo` confere).
pub const MAIOR_PASSO: usize = 256;

#[implement(ID3D12DescriptorHeap)]
pub struct HeapDescritores {
    pub dentro: HeapVisivel,
    desc: D3D12_DESCRIPTOR_HEAP_DESC,
    cpu: usize,
    dono: Dono,
    presos: Presos,
}
filho!(HeapDescritores_Impl, ID3D12Pageable_Impl);
enum Dono {
    Placa(vk::Buffer, Option<Pedaco>),
    Pc(*mut [u128]),
}
impl Drop for HeapDescritores {
    fn drop(&mut self) {
        // SAFETY: a placa não usa mais o heap; cada dono sai uma vez.
        unsafe {
            match &mut self.dono {
                Dono::Placa(b, p) => {
                    placa().base.dev.destroy_buffer(*b, None);
                    p.take().into_iter().for_each(|p| placa().memoria.solta(p));
                }
                Dono::Pc(p) => drop(Box::from_raw(*p)),
            }
        }
    }
}
impl ID3D12DescriptorHeap_Impl for HeapDescritores_Impl {
    fn GetDesc(&self) -> D3D12_DESCRIPTOR_HEAP_DESC {
        self.desc
    }
    fn GetCPUDescriptorHandleForHeapStart(&self) -> H {
        H { ptr: self.cpu }
    }
    fn GetGPUDescriptorHandleForHeapStart(&self) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        D3D12_GPU_DESCRIPTOR_HANDLE { ptr: self.dentro.base_gpu }
    }
}

pub fn passo(t: D3D12_DESCRIPTOR_HEAP_TYPE) -> usize {
    match t {
        D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV => placa().base.passo[0] as usize,
        D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER => placa().base.passo[1] as usize,
        _ => size_of::<Alvo>(),
    }
}

pub fn cria_heap(d: &D3D12_DESCRIPTOR_HEAP_DESC) -> Result<ID3D12DescriptorHeap> {
    let (b, m) = (&placa().base, &placa().memoria);
    let (samplers, alvos) = (d.Type == D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, d.Type == D3D12_DESCRIPTOR_HEAP_TYPE_RTV || d.Type == D3D12_DESCRIPTOR_HEAP_TYPE_DSV);
    let visivel = d.Flags.contains(D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE);
    if d.NumDescriptors == 0 || (visivel && (alvos || d.NumDescriptors > if samplers { TABELAS.1 } else { TABELAS.0 })) {
        return Err(E_INVALIDARG.into());
    }
    let p = passo(d.Type);
    let n = p * d.NumDescriptors as usize;
    let mut dentro = HeapVisivel { samplers, endereco: 0, base_gpu: 0, passo: p as u64, quantos: d.NumDescriptors };
    let (cpu, dono) = if visivel {
        let uso = if samplers { vk::BufferUsageFlags::SAMPLER_DESCRIPTOR_BUFFER_EXT } else { vk::BufferUsageFlags::RESOURCE_DESCRIPTOR_BUFFER_EXT } | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
        // SAFETY: o buffer ganha memória de um tipo que serve antes de sair.
        unsafe {
            let x = b.dev.create_buffer(&vk::BufferCreateInfo::default().size(n as u64).usage(uso), None).map_err(erro_vk)?;
            let q = b.dev.get_buffer_memory_requirements(x);
            let feito = m.pega_em(q.memory_type_bits, Lugar::SubidaPlaca, Classe::Buffer, q.size, q.alignment.max(256), 1.0).map_err(|_| E_OUTOFMEMORY.into()).and_then(|k| match b.dev.bind_buffer_memory(x, k.memoria, k.inicio) {
                Ok(()) => Ok(k),
                Err(e) => {
                    m.solta(k);
                    Err(erro_vk(e))
                }
            });
            let k = feito.inspect_err(|_| b.dev.destroy_buffer(x, None))?;
            dentro.endereco = b.dev.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(x));
            dentro.base_gpu = dentro.endereco;
            (k.dados, Dono::Placa(x, Some(k)))
        }
    } else {
        let v = Box::into_raw(vec![0u128; n.div_ceil(16)].into_boxed_slice());
        (v.cast::<u8>() as usize, Dono::Pc(v))
    };
    if d.Type == D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV {
        // Posições nunca escritas leem zero.
        let v = monta(vk::DescriptorType::SAMPLED_IMAGE, vk::DescriptorDataEXT { p_sampled_image: std::ptr::null() });
        if visivel || v.0[..p].iter().any(|&x| x != 0) {
            // SAFETY: `n` bytes nossos.
            (0..d.NumDescriptors as usize).for_each(|i| unsafe { std::ptr::copy_nonoverlapping(v.0.as_ptr(), (cpu + i * p) as *mut u8, p) });
        }
    }
    Ok(HeapDescritores { dentro, desc: *d, cpu, dono, presos: Presos::default() }.into())
}

#[repr(align(16))]
struct Posicao([u8; MAIOR_PASSO]);
fn monta(tipo: vk::DescriptorType, dado: vk::DescriptorDataEXT) -> Posicao {
    let mut p = Posicao([0; MAIOR_PASSO]);
    // SAFETY: a posição cabe; `dado` aponta para valores vivos.
    unsafe { placa().base.escreve(p.0.as_mut_ptr(), 0, tipo, dado) };
    p
}
fn poe(em: H, tipo: vk::DescriptorType, dado: vk::DescriptorDataEXT) {
    let n = placa().base.passo[usize::from(tipo == vk::DescriptorType::SAMPLER)] as usize;
    // O que o descritor não ocupa da posição tem de ir zerado: quem a lê como outro tipo acharia lixo e travaria a placa.
    let p = monta(tipo, dado);
    // SAFETY: `em` é uma posição de um heap nosso, com `n` bytes.
    unsafe { std::ptr::copy_nonoverlapping(p.0.as_ptr(), em.ptr as *mut u8, n) };
}

/// O pedaço de um buffer que uma view vê.
struct Trecho {
    primeiro: u64,
    n: u32,
    /// Passo de um estruturado, ou zero.
    passo: u32,
    cru: bool,
}
// Um estruturado cru começa em múltiplo do alinhamento da placa (16 na NVIDIA):
// o larp-gpu já recua o começo e soma a diferença no shader (`raw_window`).
fn buffer(em: H, r: Option<&Recurso>, dxgi: u32, t: &Trecho, escreve: bool) {
    use vk::DescriptorType as T;
    // O cru de escrita também é de texels: ver `de_onde`, no larp-vk.
    let texel = t.passo == 0 && (!t.cru || escreve);
    let f = if t.cru { vk::Format::R32_UINT } else { formato(dxgi, false).unwrap_or(vk::Format::R32_UINT) };
    let cada = if t.cru { 4 } else if texel { elemento(f).0 } else { t.passo };
    let (inicio, cada) = (t.primeiro * u64::from(cada), u64::from(cada));
    let i = r.and_then(|r| match r.corpo {
        Corpo::Buffer { endereco, .. } => {
            // Nunca além do buffer, e só elementos inteiros.
            let resto = r.desc.Width.next_multiple_of(4).checked_sub(inicio)?;
            let n = (u64::from(t.n) * cada).min(if texel { resto / cada * cada } else { resto }).min(if texel { cada << 27 } else { u64::from(u32::MAX) & !3 });
            (n != 0).then(|| vk::DescriptorAddressInfoEXT::default().address(endereco + inicio).range(n).format(if texel { f } else { vk::Format::UNDEFINED }))
        }
        _ => None,
    });
    let p = i.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
    let (tipo, dado) = match (texel, escreve) {
        (false, _) => (T::STORAGE_BUFFER, vk::DescriptorDataEXT { p_storage_buffer: p }),
        (true, false) => (T::UNIFORM_TEXEL_BUFFER, vk::DescriptorDataEXT { p_uniform_texel_buffer: p }),
        (true, true) => (T::STORAGE_TEXEL_BUFFER, vk::DescriptorDataEXT { p_storage_texel_buffer: p }),
    };
    poe(em, tipo, dado);
}

pub fn cbv(d: *const D3D12_CONSTANT_BUFFER_VIEW_DESC, em: H) {
    // SAFETY: descrição do jogo, ou nula.
    let i = unsafe { d.as_ref() }.filter(|d| d.BufferLocation != 0 && d.SizeInBytes != 0).map(|d| vk::DescriptorAddressInfoEXT::default().address(d.BufferLocation).range(d.SizeInBytes.min(65536).into()));
    poe(em, vk::DescriptorType::UNIFORM_BUFFER, vk::DescriptorDataEXT { p_uniform_buffer: i.as_ref().map_or(std::ptr::null(), std::ptr::from_ref) });
}

/// Uma view da imagem do recurso, feita uma vez e guardada até ele sair.
fn view(r: &RecursoCom, dxgi: u32, tipo: vk::ImageViewType, uso: vk::ImageUsageFlags, mips: (u32, u32), camadas: (u32, u32), mapa: u32, menor: f32) -> Option<(vk::ImageView, vk::ImageSubresourceRange)> {
    use vk::ComponentSwizzle as C;
    let b = &placa().base;
    let da_tela;
    let i = match &r.dentro.corpo {
        Corpo::Imagem(i) => i,
        Corpo::DaTela(imagem, formato) => {
            let d = &r.dentro.desc;
            da_tela = Imagem { imagem: *imagem, pedaco: None, formato: *formato, pedido: Pedido { dxgi: d.Format.0 as u32, dim: Dim::D2, largura: d.Width as u32, altura: d.Height, fundo: 1, mips: 1, amostras: 1, alvo: true, profundidade: false, escrita: false } };
            &da_tela
        }
        Corpo::Buffer { .. } => return None,
    };
    let p = &i.pedido;
    let ha = if p.dim == Dim::D3 && tipo == vk::ImageViewType::TYPE_2D_ARRAY { p.tamanho(mips.0).depth } else { p.camadas() };
    let (m, c) = ((mips.0, mips.1.min(p.mips.checked_sub(mips.0)?)), (camadas.0, camadas.1.min(ha.checked_sub(camadas.0)?)));
    if m.1 == 0 || c.1 == 0 {
        return None;
    }
    let dxgi = if dxgi == 0 { p.dxgi } else { dxgi };
    let ordem = [0, 3, 6, 9].map(|k| [C::R, C::G, C::B, C::A, C::ZERO, C::ONE, C::ZERO, C::ZERO][(mapa >> k & 7) as usize]);
    let ordem = if uso == vk::ImageUsageFlags::SAMPLED { vk::ComponentMapping { r: ordem[0], g: ordem[1], b: ordem[2], a: ordem[3] } } else { Default::default() };
    let chave = [dxgi, (tipo.as_raw() as u32) << 16 | uso.as_raw(), m.0 | m.1 << 16, c.0 | c.1 << 16, mapa, menor.to_bits()];
    // SAFETY: as faixas estão dentro da imagem; a que sobra ninguém viu.
    let v = r.views.acha_ou(chave, || unsafe { b.view_desde(i, dxgi, tipo, uso, m, c, ordem, menor) }, |v| unsafe { b.dev.destroy_image_view(v, None) }).ok()?;
    Some((v, vk::ImageSubresourceRange { aspect_mask: partes(i.formato), base_mip_level: m.0, level_count: m.1, base_array_layer: c.0, layer_count: c.1 }))
}
/// A imagem inteira, para o DLSS ler ou escrever.
pub fn para_dlss(r: &ID3D12Resource, escreve: bool) -> Option<larp_vk::dlss::Imagem> {
    let r = super::recurso_com(r);
    let Corpo::Imagem(i) = &r.dentro.corpo else { return None };
    let uso = if escreve { vk::ImageUsageFlags::STORAGE } else { vk::ImageUsageFlags::SAMPLED };
    // Cada componente no seu lugar.
    let (v, mut faixa) = view(r, 0, V::TYPE_2D, uso, (0, 1), (0, 1), 0b011_010_001_000, 0.0)?;
    faixa.aspect_mask &= vk::ImageAspectFlags::COLOR | vk::ImageAspectFlags::DEPTH;
    Some(larp_vk::dlss::Imagem { view: v, imagem: i.imagem, faixa, formato: i.formato, tamanho: [i.pedido.largura, i.pedido.altura], escreve })
}
fn imagem(em: H, v: Option<vk::ImageView>, escreve: bool) {
    let i = v.map(|v| vk::DescriptorImageInfo { image_view: v, image_layout: vk::ImageLayout::GENERAL, ..Default::default() });
    let p = i.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
    if escreve {
        poe(em, vk::DescriptorType::STORAGE_IMAGE, vk::DescriptorDataEXT { p_storage_image: p });
    } else {
        poe(em, vk::DescriptorType::SAMPLED_IMAGE, vk::DescriptorDataEXT { p_sampled_image: p });
    }
}

/// A dimensão que uma view sem descrição tem, nos números das SRV.
fn dimensao(d: &D3D12_RESOURCE_DESC) -> i32 {
    let (lista, varias) = (i32::from(d.DepthOrArraySize > 1), d.SampleDesc.Count > 1);
    match d.Dimension {
        D3D12_RESOURCE_DIMENSION_BUFFER => 1,
        D3D12_RESOURCE_DIMENSION_TEXTURE1D => 2 + lista,
        D3D12_RESOURCE_DIMENSION_TEXTURE3D => 8,
        _ => if varias { 6 + lista } else { 4 + lista },
    }
}
const TUDO: u32 = 0xffff;
use vk::ImageViewType as V;

pub fn srv(r: Option<&RecursoCom>, d: *const D3D12_SHADER_RESOURCE_VIEW_DESC, em: H) {
    // SAFETY: descrição do jogo, ou nula; a dimensão escolhe a parte da união.
    unsafe {
        let Some(d) = d.as_ref() else {
            let Some(r) = r else { return imagem(em, None, false) };
            let q = &r.dentro.desc;
            let tipo = [V::TYPE_1D, V::TYPE_1D_ARRAY, V::TYPE_2D, V::TYPE_2D_ARRAY, V::TYPE_2D, V::TYPE_2D_ARRAY, V::TYPE_3D][(dimensao(q) - 2).max(0) as usize];
            return imagem(em, view(r, 0, tipo, vk::ImageUsageFlags::SAMPLED, (0, TUDO), (0, TUDO), 0x1688, 0.0).map(|v| v.0), false);
        };
        let (a, f) = (&d.Anonymous, d.Format.0 as u32);
        let (tipo, mips, camadas) = match d.ViewDimension.0 {
            1 => {
                let x = a.Buffer;
                return buffer(em, r.map(|r| &r.dentro), f, &Trecho { primeiro: x.FirstElement, n: x.NumElements, passo: x.StructureByteStride, cru: x.Flags == D3D12_BUFFER_SRV_FLAG_RAW }, false);
            }
            11 => {
                let em_placa = a.RaytracingAccelerationStructure.Location;
                // O descritor guarda o endereço; a estrutura tem de existir nele.
                let acceleration_structure = if estrutura_em(em_placa).is_some() { em_placa } else { 0 };
                return poe(em, vk::DescriptorType::ACCELERATION_STRUCTURE_KHR, vk::DescriptorDataEXT { acceleration_structure });
            }
            2 => (V::TYPE_1D, (a.Texture1D.MostDetailedMip, a.Texture1D.MipLevels), (0, 1)),
            3 => (V::TYPE_1D_ARRAY, (a.Texture1DArray.MostDetailedMip, a.Texture1DArray.MipLevels), (a.Texture1DArray.FirstArraySlice, a.Texture1DArray.ArraySize)),
            4 => (V::TYPE_2D, (a.Texture2D.MostDetailedMip, a.Texture2D.MipLevels), (0, 1)),
            5 => (V::TYPE_2D_ARRAY, (a.Texture2DArray.MostDetailedMip, a.Texture2DArray.MipLevels), (a.Texture2DArray.FirstArraySlice, a.Texture2DArray.ArraySize)),
            6 => (V::TYPE_2D, (0, 1), (0, 1)),
            7 => (V::TYPE_2D_ARRAY, (0, 1), (a.Texture2DMSArray.FirstArraySlice, a.Texture2DMSArray.ArraySize)),
            8 => (V::TYPE_3D, (a.Texture3D.MostDetailedMip, a.Texture3D.MipLevels), (0, 1)),
            9 => (V::CUBE, (a.TextureCube.MostDetailedMip, a.TextureCube.MipLevels), (0, 6)),
            10 => (V::CUBE_ARRAY, (a.TextureCubeArray.MostDetailedMip, a.TextureCubeArray.MipLevels), (a.TextureCubeArray.First2DArrayFace, a.TextureCubeArray.NumCubes.min(4096) * 6)),
            _ => return imagem(em, None, false),
        };
        // Os níveis abaixo deste ainda não chegaram.
        let menor = match d.ViewDimension.0 {
            2 => a.Texture1D.ResourceMinLODClamp,
            3 => a.Texture1DArray.ResourceMinLODClamp,
            4 => a.Texture2D.ResourceMinLODClamp,
            5 => a.Texture2DArray.ResourceMinLODClamp,
            8 => a.Texture3D.ResourceMinLODClamp,
            9 => a.TextureCube.ResourceMinLODClamp,
            10 => a.TextureCubeArray.ResourceMinLODClamp,
            _ => 0.0,
        };
        // Até a base da view ele não muda nada, e as views iguais se juntam. Em
        // passos de 1/16, para cima: um limite que anda aos poucos não faz uma
        // view por quadro, nem mostra o que ainda não chegou.
        let menor = if menor > mips.0 as f32 { (menor.min(16.0) * 16.0).ceil() / 16.0 } else { 0.0 };
        let v = r.and_then(|r| view(r, f, tipo, vk::ImageUsageFlags::SAMPLED, (mips.0, mips.1.min(TUDO)), (camadas.0, camadas.1.min(TUDO)), d.Shader4ComponentMapping & 0xfff, menor));
        imagem(em, v.map(|v| v.0), false);
    }
}

pub fn uav(r: Option<&RecursoCom>, d: *const D3D12_UNORDERED_ACCESS_VIEW_DESC, em: H) {
    // SAFETY: descrição do jogo, ou nula; a dimensão escolhe a parte da união.
    unsafe {
        let Some(d) = d.as_ref() else {
            let Some(r) = r else { return imagem(em, None, true) };
            let tipo = [V::TYPE_1D, V::TYPE_1D_ARRAY, V::TYPE_2D, V::TYPE_2D_ARRAY, V::TYPE_2D, V::TYPE_2D_ARRAY, V::TYPE_3D][(dimensao(&r.dentro.desc) - 2).max(0) as usize];
            return imagem(em, view(r, 0, tipo, vk::ImageUsageFlags::STORAGE, (0, 1), (0, TUDO), 0, 0.0).map(|v| v.0), true);
        };
        let (a, f) = (&d.Anonymous, d.Format.0 as u32);
        let (tipo, mip, camadas) = match d.ViewDimension.0 {
            1 => {
                let x = a.Buffer;
                return buffer(em, r.map(|r| &r.dentro), f, &Trecho { primeiro: x.FirstElement, n: x.NumElements, passo: x.StructureByteStride, cru: x.Flags == D3D12_BUFFER_UAV_FLAG_RAW }, true);
            }
            2 => (V::TYPE_1D, a.Texture1D.MipSlice, (0, 1)),
            3 => (V::TYPE_1D_ARRAY, a.Texture1DArray.MipSlice, (a.Texture1DArray.FirstArraySlice, a.Texture1DArray.ArraySize)),
            4 => (V::TYPE_2D, a.Texture2D.MipSlice, (0, 1)),
            5 => (V::TYPE_2D_ARRAY, a.Texture2DArray.MipSlice, (a.Texture2DArray.FirstArraySlice, a.Texture2DArray.ArraySize)),
            8 => (V::TYPE_3D, a.Texture3D.MipSlice, (0, 1)),
            _ => return imagem(em, None, true),
        };
        let v = r.and_then(|r| view(r, f, tipo, vk::ImageUsageFlags::STORAGE, (mip, 1), (camadas.0, camadas.1.min(TUDO)), 0, 0.0));
        imagem(em, v.map(|v| v.0), true);
    }
}

fn alvo(em: H, r: Option<&RecursoCom>, dxgi: u32, tipo: vk::ImageViewType, mip: u32, camadas: (u32, u32), fundo: bool) {
    let uso = if fundo { vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT } else { vk::ImageUsageFlags::COLOR_ATTACHMENT };
    // Sem imagem fica só o formato: o alvo existe para o pipeline, e nada o recebe.
    let dxgi = if dxgi == 0 { r.map_or(0, |r| r.dentro.desc.Format.0 as u32) } else { dxgi };
    let formato = formato(dxgi, fundo).unwrap_or_default();
    let mut a = Alvo { formato, partes: partes(formato), ..Default::default() };
    if let Some(r) = r && let Some((view, faixa)) = view(r, dxgi, tipo, uso, (mip, 1), (camadas.0, camadas.1.min(TUDO)), 0, 0.0) {
        let (d, imagem) = (&r.dentro.desc, match &r.dentro.corpo {
            Corpo::Imagem(i) => i.imagem,
            Corpo::DaTela(i, _) => *i,
            Corpo::Buffer { .. } => vk::Image::null(),
        });
        let tamanho = vk::Extent2D { width: (d.Width as u32 >> mip).max(1), height: (d.Height >> mip).max(1) };
        a = Alvo { view, imagem, tamanho, faixa, ..a };
    }
    // SAFETY: `em` é uma posição de um heap de alvos nosso.
    unsafe { (em.ptr as *mut Alvo).write(a) };
}
pub fn rtv(r: Option<&RecursoCom>, d: *const D3D12_RENDER_TARGET_VIEW_DESC, em: H) {
    // SAFETY: descrição do jogo, ou nula; a dimensão escolhe a parte da união.
    unsafe {
        let Some(d) = d.as_ref() else { return alvo(em, r, 0, V::TYPE_2D_ARRAY, 0, (0, TUDO), false) };
        let a = &d.Anonymous;
        let (tipo, mip, camadas) = match d.ViewDimension.0 {
            2 => (V::TYPE_1D, a.Texture1D.MipSlice, (0, 1)),
            3 => (V::TYPE_1D_ARRAY, a.Texture1DArray.MipSlice, (a.Texture1DArray.FirstArraySlice, a.Texture1DArray.ArraySize)),
            4 => (V::TYPE_2D, a.Texture2D.MipSlice, (0, 1)),
            5 => (V::TYPE_2D_ARRAY, a.Texture2DArray.MipSlice, (a.Texture2DArray.FirstArraySlice, a.Texture2DArray.ArraySize)),
            7 => (V::TYPE_2D_ARRAY, 0, (a.Texture2DMSArray.FirstArraySlice, a.Texture2DMSArray.ArraySize)),
            8 => (V::TYPE_2D_ARRAY, a.Texture3D.MipSlice, (a.Texture3D.FirstWSlice, a.Texture3D.WSize)),
            _ => (V::TYPE_2D, 0, (0, 1)),
        };
        alvo(em, r, d.Format.0 as u32, tipo, mip, camadas, false);
    }
}
pub fn dsv(r: Option<&RecursoCom>, d: *const D3D12_DEPTH_STENCIL_VIEW_DESC, em: H) {
    // SAFETY: descrição do jogo, ou nula; a dimensão escolhe a parte da união.
    unsafe {
        let Some(d) = d.as_ref() else { return alvo(em, r, 0, V::TYPE_2D_ARRAY, 0, (0, TUDO), true) };
        let a = &d.Anonymous;
        let (tipo, mip, camadas) = match d.ViewDimension.0 {
            1 => (V::TYPE_1D, a.Texture1D.MipSlice, (0, 1)),
            2 => (V::TYPE_1D_ARRAY, a.Texture1DArray.MipSlice, (a.Texture1DArray.FirstArraySlice, a.Texture1DArray.ArraySize)),
            3 => (V::TYPE_2D, a.Texture2D.MipSlice, (0, 1)),
            4 => (V::TYPE_2D_ARRAY, a.Texture2DArray.MipSlice, (a.Texture2DArray.FirstArraySlice, a.Texture2DArray.ArraySize)),
            6 => (V::TYPE_2D_ARRAY, 0, (a.Texture2DMSArray.FirstArraySlice, a.Texture2DMSArray.ArraySize)),
            _ => (V::TYPE_2D, 0, (0, 1)),
        };
        alvo(em, r, d.Format.0 as u32, tipo, mip, camadas, true);
    }
}

// ---- samplers ----

/// Os números de um sampler do jogo; a borda já é uma das três do Vulkan.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Amostra {
    pub filtro: u32,
    pub bordas: [u32; 3],
    pub desvio: u32,
    pub aniso: u32,
    pub compara: u32,
    pub cor: i32,
    pub lod: [u32; 2],
}
/// Os samplers do Vulkan são poucos (4000 nas NVIDIA): iguais são o mesmo, e
/// ficam até o fim.
static SAMPLERS: Mapa<Amostra, vk::Sampler, 1024> = Mapa::novo();

impl Amostra {
    pub fn sampler(&self) -> Result<vk::Sampler> {
        let b = &placa().base;
        // SAFETY: criação simples; o que sobra ninguém viu.
        SAMPLERS.acha_ou(*self, || self.descreve(|i| unsafe { b.dev.create_sampler(i, None) }), |s| unsafe { b.dev.destroy_sampler(s, None) }).map_err(erro_vk)
    }
    fn descreve<T>(&self, f: impl FnOnce(&vk::SamplerCreateInfo) -> T) -> T {
        use vk::{Filter as F, SamplerAddressMode as M, SamplerReductionMode as R};
        let f2 = |bit| if self.filtro & bit != 0 { F::LINEAR } else { F::NEAREST };
        let modo = |m: u32| [M::REPEAT, M::REPEAT, M::MIRRORED_REPEAT, M::CLAMP_TO_EDGE, M::CLAMP_TO_BORDER, M::MIRROR_CLAMP_TO_EDGE][(m as usize).min(5)];
        let reduz = self.filtro >> 7 & 3;
        let (lo, hi) = (f32::from_bits(self.lod[0]).max(0.0), f32::from_bits(self.lod[1]));
        let mut r = vk::SamplerReductionModeCreateInfo::default().reduction_mode(if reduz == 3 { R::MAX } else { R::MIN });
        let mut i = vk::SamplerCreateInfo::default()
            .mag_filter(f2(4)).min_filter(f2(0x10))
            .mipmap_mode(if self.filtro & 1 != 0 { vk::SamplerMipmapMode::LINEAR } else { vk::SamplerMipmapMode::NEAREST })
            .address_mode_u(modo(self.bordas[0])).address_mode_v(modo(self.bordas[1])).address_mode_w(modo(self.bordas[2]))
            .mip_lod_bias(f32::from_bits(self.desvio).clamp(-15.99, 15.99))
            .anisotropy_enable(self.filtro & 0x40 != 0 && self.aniso > 1).max_anisotropy(self.aniso.clamp(1, 16) as f32)
            .compare_enable(reduz == 1).compare_op(vk::CompareOp::from_raw(self.compara.clamp(1, 8) as i32 - 1))
            .min_lod(lo).max_lod(hi.max(lo)).border_color(vk::BorderColor::from_raw(self.cor));
        if reduz >= 2 {
            i = i.push_next(&mut r);
        }
        f(&i)
    }
}
pub fn sampler(d: *const D3D12_SAMPLER_DESC, em: H) {
    // SAFETY: descrição do jogo.
    let Some(d) = (unsafe { d.as_ref() }) else { return };
    let c = d.BorderColor;
    let cor = if c[3] < 0.5 { vk::BorderColor::FLOAT_TRANSPARENT_BLACK } else if c[0] < 0.5 { vk::BorderColor::FLOAT_OPAQUE_BLACK } else { vk::BorderColor::FLOAT_OPAQUE_WHITE };
    let a = Amostra {
        filtro: d.Filter.0 as u32, bordas: [d.AddressU.0 as u32, d.AddressV.0 as u32, d.AddressW.0 as u32], desvio: d.MipLODBias.to_bits(),
        aniso: d.MaxAnisotropy, compara: d.ComparisonFunc.0 as u32, cor: cor.as_raw(), lod: [d.MinLOD.to_bits(), d.MaxLOD.to_bits()],
    };
    if let Ok(s) = a.sampler() {
        poe(em, vk::DescriptorType::SAMPLER, vk::DescriptorDataEXT { p_sampler: &s });
    }
}

// ---- cópias ----

/// # Safety
/// As faixas são de heaps nossos do tipo dado.
pub unsafe fn copia(n: u32, para: H, de: H, t: D3D12_DESCRIPTOR_HEAP_TYPE) {
    // SAFETY: a de quem chama.
    unsafe { std::ptr::copy(de.ptr as *const u8, para.ptr as *mut u8, n as usize * passo(t)) };
}
/// # Safety
/// Como `copia`; tamanhos nulos valem um por faixa.
pub unsafe fn copia_faixas((np, para, tp): (u32, *const H, *const u32), (nd, de, td): (u32, *const H, *const u32), t: D3D12_DESCRIPTOR_HEAP_TYPE) {
    let p = passo(t);
    let (mut i, mut j, mut x, mut y) = (0, 0, 0, 0);
    // SAFETY: a de quem chama.
    unsafe {
        let tam = |v: *const u32, i: u32| if v.is_null() { 1 } else { *v.add(i as usize) };
        while i < np && j < nd {
            let (a, b) = (tam(tp, i) - x, tam(td, j) - y);
            let n = a.min(b);
            copia(n, H { ptr: (*para.add(i as usize)).ptr + x as usize * p }, H { ptr: (*de.add(j as usize)).ptr + y as usize * p }, t);
            (x, y) = (x + n, y + n);
            if n == a {
                (i, x) = (i + 1, 0);
            }
            if n == b {
                (j, y) = (j + 1, 0);
            }
        }
    }
}
