//! Cópias e resoluções. As imagens ficam em GENERAL dos dois lados.
use super::{barreiras::TUDO, extras, falta};
use crate::{comum::*, criador, criador::objeto::*};
use ash::vk::{self, AccessFlags2 as A, ImageAspectFlags as P, PipelineStageFlags2 as S};
use larp_vk::{formato::{elemento, formato, partes}, lista::Lista};
use windows::{Win32::{Foundation::RECT, Graphics::Direct3D12::*}, core::Result};

const G: vk::ImageLayout = vk::ImageLayout::GENERAL;

/// Um subrecurso de uma imagem.
#[derive(Clone, Copy)]
pub struct Um {
    pub imagem: vk::Image,
    pub formato: vk::Format,
    pub parte: P,
    pub mip: u32,
    pub camada: u32,
    pub mips: u32,
    pub camadas: u32,
    /// Do mip.
    pub tamanho: [u32; 3],
    pub volume: bool,
}
impl Um {
    pub fn novo(r: &Recurso, sub: u32) -> Um {
        let d = &r.desc;
        let (imagem, formato) = match &r.corpo {
            Corpo::Imagem(i) => (i.imagem, i.formato),
            Corpo::DaTela(i, f) => (*i, *f),
            Corpo::Buffer { .. } => (vk::Image::null(), vk::Format::UNDEFINED),
        };
        let volume = d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
        let (mips, fundo) = (u32::from(d.MipLevels).max(1), u32::from(d.DepthOrArraySize).max(1));
        let camadas = if volume { 1 } else { fundo };
        let (mip, camada, plano) = (sub % mips, sub / mips % camadas, sub / (mips * camadas));
        let v = |x: u32| (x >> mip).max(1);
        let parte = match partes(formato) {
            p if p.contains(P::STENCIL) => if plano == 0 { P::DEPTH } else { P::STENCIL },
            p => p,
        };
        Um { imagem, formato, parte, mip, camada, mips, camadas, volume, tamanho: [v(d.Width as u32), v(d.Height), if volume { v(fundo) } else { 1 }] }
    }
    fn onde(&self, camadas: u32) -> vk::ImageSubresourceLayers {
        vk::ImageSubresourceLayers { aspect_mask: self.parte, mip_level: self.mip, base_array_layer: self.camada, layer_count: camadas }
    }
    /// Bytes de um elemento (ou bloco) desta parte, e o lado do bloco.
    fn elemento(&self) -> (u32, u32) {
        if self.parte == P::STENCIL { (1, 1) } else { elemento(self.formato) }
    }
}
/// O lado do bloco da pegada: nela um comprimido pode ir como inteiros, um
/// elemento por bloco, e o contrário.
fn lado_da_pegada(f: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT, u: &Um) -> u32 {
    formato(f.Footprint.Format.0 as u32, false).map_or_else(|| u.elemento().1, |x| elemento(x).1)
}
fn canto(v: [u32; 3]) -> vk::Offset3D {
    vk::Offset3D { x: v[0] as i32, y: v[1] as i32, z: v[2] as i32 }
}
fn extensao(v: [u32; 3]) -> vk::Extent3D {
    vk::Extent3D { width: v[0], height: v[1], depth: v[2] }
}
fn tres(f: impl FnMut(usize) -> u32) -> [u32; 3] {
    std::array::from_fn(f)
}

/// O começo e o tamanho de uma caixa do jogo; vazia, nada.
fn caixa(b: Option<&D3D12_BOX>, tudo: [u32; 3]) -> Option<([u32; 3], [u32; 3])> {
    let Some(b) = b else { return Some(([0; 3], tudo)) };
    let (de, ate) = ([b.left, b.top, b.front], [b.right, b.bottom, b.back]);
    (0..3).all(|i| ate[i] > de[i]).then(|| (de, tres(|i| ate[i] - de[i])))
}

pub fn de_buffer(l: &mut Lista, para: &Recurso, em: u64, de: &Recurso, ini: u64, n: u64) {
    if let (Corpo::Buffer { buffer: p, .. }, Corpo::Buffer { buffer: d, .. }) = (&para.corpo, &de.corpo)
        && n != 0
    {
        let (v, c) = l.crua();
        // SAFETY: buffers vivos, e a faixa é a do jogo.
        unsafe { v.cmd_copy_buffer(c, *d, *p, &[vk::BufferCopy { src_offset: ini, dst_offset: em, size: n }]) };
    }
}

/// Cópias seguidas entre os mesmos dois buffers, num comando só. Nenhuma pode
/// escrever o que outra lê ou escreve.
pub fn regioes(l: &mut Lista, para: &Recurso, de: &Recurso, r: &[vk::BufferCopy]) {
    if let (Corpo::Buffer { buffer: p, .. }, Corpo::Buffer { buffer: d, .. }) = (&para.corpo, &de.corpo)
        && !r.is_empty()
    {
        let (v, c) = l.crua();
        // SAFETY: buffers vivos, e as faixas são as do jogo.
        unsafe { v.cmd_copy_buffer(c, *d, *p, r) };
    }
}

/// # Safety
/// Os lugares são válidos e os recursos vivem.
pub unsafe fn regiao(l: &mut Lista, para: &D3D12_TEXTURE_COPY_LOCATION, em: [u32; 3], de: &D3D12_TEXTURE_COPY_LOCATION, b: Option<&D3D12_BOX>) {
    let (Some(rp), Some(rd)) = (para.pResource.as_ref(), de.pResource.as_ref()) else { return };
    let (rp, rd) = (criador::recurso(rp), criador::recurso(rd));
    let indice = |t: &D3D12_TEXTURE_COPY_LOCATION| t.Type == D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    // SAFETY: o tipo diz o que a união guarda.
    unsafe {
        match (&rp.corpo, &rd.corpo) {
            (Corpo::Buffer { buffer, .. }, Corpo::Buffer { .. }) => {
                let _ = buffer;
                falta("CopyTextureRegion entre dois buffers");
            }
            (_, Corpo::Buffer { buffer, .. }) if indice(para) => {
                let (u, f) = (Um::novo(rp, para.Anonymous.SubresourceIndex), &de.Anonymous.PlacedFootprint);
                let Some((ini, n)) = caixa(b, [f.Footprint.Width, f.Footprint.Height, f.Footprint.Depth]) else { return };
                // A caixa vem em texels da pegada; a imagem quer os dela.
                let (lf, lt) = (lado_da_pegada(f, &u), u.elemento().1);
                let n = if lf == lt { n } else { tres(|i| if i == 2 { n[i] } else { n[i].div_ceil(lf) * lt }) };
                entre(l, true, *buffer, f, ini, u, em, n);
            }
            (Corpo::Buffer { buffer, .. }, _) if indice(de) => {
                let (u, f) = (Um::novo(rd, de.Anonymous.SubresourceIndex), &para.Anonymous.PlacedFootprint);
                let Some((ini, n)) = caixa(b, u.tamanho) else { return };
                entre(l, false, *buffer, f, em, u, ini, n);
            }
            _ => {
                let (p, d) = (Um::novo(rp, para.Anonymous.SubresourceIndex), Um::novo(rd, de.Anonymous.SubresourceIndex));
                let Some((ini, n)) = caixa(b, d.tamanho) else { return };
                let n = tres(|i| n[i].min(d.tamanho[i].saturating_sub(ini[i])));
                // Entre blocos e inteiros, cada elemento vale um bloco.
                let (lp, ld) = (p.elemento().1, d.elemento().1);
                let cabe = |i: usize| {
                    let resta = p.tamanho[i].saturating_sub(em[i]);
                    if i == 2 || lp == ld { resta } else { resta.div_ceil(lp) * ld }
                };
                let n = tres(|i| n[i].min(cabe(i)));
                if n.contains(&0) || !combinam(&p, &d) {
                    return;
                }
                let r = [vk::ImageCopy::default().src_subresource(d.onde(1)).src_offset(canto(ini)).dst_subresource(p.onde(1)).dst_offset(canto(em)).extent(extensao(n))];
                let (v, c) = l.crua();
                v.cmd_copy_image(c, d.imagem, G, p.imagem, G, &r);
            }
        }
    }
}
/// Partes diferentes só se copiam direto se a placa sabe.
fn combinam(p: &Um, d: &Um) -> bool {
    let sim = p.parte == d.parte || placa().base.copia_fundo;
    if !sim {
        falta("cópia entre cor e profundidade nesta placa");
    }
    sim
}

/// Entre um buffer com linhas de `RowPitch` bytes e um subrecurso.
/// # Safety
/// O buffer e a imagem vivem; `ini` e `em` são os cantos de cada lado.
#[allow(clippy::too_many_arguments)]
unsafe fn entre(l: &mut Lista, sobe: bool, buffer: vk::Buffer, f: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT, ini: [u32; 3], u: Um, em: [u32; 3], n: [u32; 3]) {
    let (mut r, mut k) = ([vk::BufferImageCopy::default(); 8], 0);
    let mut grava = |r: &[vk::BufferImageCopy]| {
        let (v, c) = l.crua();
        // SAFETY: a de quem chama.
        unsafe {
            if sobe { v.cmd_copy_buffer_to_image(c, buffer, u.imagem, G, r) } else { v.cmd_copy_image_to_buffer(c, u.imagem, G, buffer, r) }
        }
    };
    recorta(f, ini, &u, em, n, |x| {
        r[k] = x;
        k += 1;
        if k == r.len() {
            grava(&r);
            k = 0;
        }
    });
    if k != 0 {
        grava(&r[..k]);
    }
}

/// Subrecursos inteiros de uma textura, vindos de um buffer só, num comando.
/// `false`, sem copiar nada: não são um buffer e uma imagem, ou um se repete.
pub fn sobe(l: &mut Lista, para: &Recurso, de: &Recurso, lugares: &[(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)]) -> bool {
    let Corpo::Buffer { buffer, .. } = &de.corpo else { return false };
    if matches!(para.corpo, Corpo::Buffer { .. }) || lugares.iter().enumerate().any(|(i, x)| lugares[..i].iter().any(|y| x.0 == y.0)) {
        return false;
    }
    let (mut r, mut imagem) = (Vec::with_capacity(lugares.len()), vk::Image::null());
    for (qual, f) in lugares {
        let u = Um::novo(para, *qual);
        let (lf, lt) = (lado_da_pegada(f, &u), u.elemento().1);
        let n = [f.Footprint.Width, f.Footprint.Height, f.Footprint.Depth];
        let n = if lf == lt { n } else { tres(|i| if i == 2 { n[i] } else { n[i].div_ceil(lf) * lt }) };
        recorta(f, [0; 3], &u, [0; 3], n, |x| r.push(x));
        imagem = u.imagem;
    }
    if !r.is_empty() {
        let (v, c) = l.crua();
        // SAFETY: o buffer e a imagem vivem, e nenhum subrecurso se repete.
        unsafe { v.cmd_copy_buffer_to_image(c, *buffer, imagem, G, &r) };
    }
    true
}

/// As regiões de uma cópia entre um buffer e um subrecurso.
fn recorta(f: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT, ini: [u32; 3], u: &Um, em: [u32; 3], n: [u32; 3], mut poe: impl FnMut(vk::BufferImageCopy)) {
    let (bytes, lado) = u.elemento();
    let lf = lado_da_pegada(f, u);
    let (passo, linhas) = (f.Footprint.RowPitch, f.Footprint.Height.div_ceil(lf));
    let n = tres(|i| n[i].min(u.tamanho[i].saturating_sub(em[i])));
    if n.contains(&0) {
        return;
    }
    let base = f.Offset + u64::from(ini[2]) * u64::from(passo) * u64::from(linhas) + u64::from(ini[1] / lf) * u64::from(passo) + u64::from(ini[0] / lf * bytes);
    let uma = |o: u64, largura: u32, altura: u32, em: [u32; 3], n: [u32; 3]| {
        vk::BufferImageCopy::default().buffer_offset(o).buffer_row_length(largura).buffer_image_height(altura).image_subresource(u.onde(1)).image_offset(canto(em)).image_extent(extensao(n))
    };
    if passo % bytes == 0 && passo / bytes * lado >= n[0] {
        return poe(uma(base, passo / bytes * lado, linhas * lado, em, n));
    }
    // O passo não é um número inteiro de elementos: linha por linha.
    for z in 0..n[2] {
        for y in 0..n[1].div_ceil(lado) {
            let o = base + (u64::from(z) * u64::from(linhas) + u64::from(y)) * u64::from(passo);
            poe(uma(o, 0, 0, [em[0], em[1] + y * lado, em[2] + z], [n[0], lado.min(n[1] - y * lado), 1]));
        }
    }
}

pub fn inteiro(l: &mut Lista, para: &Recurso, de: &Recurso) {
    if let (Corpo::Buffer { .. }, Corpo::Buffer { .. }) = (&para.corpo, &de.corpo) {
        return de_buffer(l, para, 0, de, 0, para.desc.Width.min(de.desc.Width));
    }
    let (p, d) = (Um::novo(para, 0), Um::novo(de, 0));
    if p.imagem == vk::Image::null() || d.imagem == vk::Image::null() || !combinam(&p, &d) {
        return;
    }
    // Dois planos iguais vão juntos; com cor do outro lado, só o primeiro.
    let (pp, pd) = if partes(p.formato) == partes(d.formato) { (partes(p.formato), partes(d.formato)) } else { (p.parte, d.parte) };
    let mips = p.mips.min(d.mips).min(16);
    let mut r = [vk::ImageCopy::default(); 16];
    for mip in 0..mips {
        let lado = |parte| vk::ImageSubresourceLayers { aspect_mask: parte, mip_level: mip, base_array_layer: 0, layer_count: p.camadas.min(d.camadas) };
        let n = tres(|i| if i == 2 && !d.volume { 1 } else { (d.tamanho[i] >> mip).max(1) });
        r[mip as usize] = vk::ImageCopy::default().src_subresource(lado(pd)).dst_subresource(lado(pp)).extent(extensao(n));
    }
    let (v, c) = l.crua();
    // SAFETY: as duas imagens vivem, e têm a mesma forma.
    unsafe { v.cmd_copy_image(c, d.imagem, G, p.imagem, G, &r[..mips as usize]) };
}

/// Várias amostras em uma. `views` guarda as que a lista usa até rodar.
/// # Safety
/// Os recursos vivem até a lista rodar.
pub unsafe fn resolve(l: &mut Lista, views: &mut Vec<vk::ImageView>, (para, sp): (&Recurso, u32), em: [u32; 2], (de, sd): (&Recurso, u32), area: Option<&RECT>, modo: D3D12_RESOLVE_MODE) -> Result<()> {
    let (p, d) = (Um::novo(para, sp), Um::novo(de, sd));
    let (ini, n) = area.map_or(([0; 2], [d.tamanho[0], d.tamanho[1]]), |r| ([r.left.max(0) as u32, r.top.max(0) as u32], [(r.right - r.left).max(0) as u32, (r.bottom - r.top).max(0) as u32]));
    let n: [u32; 2] = std::array::from_fn(|i| n[i].min(p.tamanho[i].saturating_sub(em[i])).min(d.tamanho[i].saturating_sub(ini[i])));
    if n.contains(&0) {
        return Ok(());
    }
    // Sem amostras a juntar é uma cópia.
    if de.desc.SampleDesc.Count <= 1 {
        let r = [vk::ImageCopy::default().src_subresource(d.onde(1)).src_offset(canto([ini[0], ini[1], 0])).dst_subresource(p.onde(1)).dst_offset(canto([em[0], em[1], 0])).extent(extensao([n[0], n[1], 1]))];
        let (v, c) = l.crua();
        // SAFETY: a de quem chama.
        unsafe { v.cmd_copy_image(c, d.imagem, G, p.imagem, G, &r) };
        return Ok(());
    }
    if d.parte == P::COLOR {
        if modo == D3D12_RESOLVE_MODE_MIN || modo == D3D12_RESOLVE_MODE_MAX {
            falta("resolver cor pelo menor ou maior");
        }
        let r = [vk::ImageResolve::default().src_subresource(d.onde(1)).src_offset(canto([ini[0], ini[1], 0])).dst_subresource(p.onde(1)).dst_offset(canto([em[0], em[1], 0])).extent(extensao([n[0], n[1], 1]))];
        let (v, c) = l.crua();
        // SAFETY: a de quem chama.
        unsafe { v.cmd_resolve_image(c, d.imagem, G, p.imagem, G, &r) };
        return Ok(());
    }
    // A profundidade só se resolve no fim de um passe, no mesmo lugar.
    let (Corpo::Imagem(ip), Corpo::Imagem(id)) = (&para.corpo, &de.corpo) else { return Ok(()) };
    if em != ini {
        falta("resolver profundidade para outro lugar");
        return Ok(());
    }
    let mut view = |i: &larp_vk::imagem::Imagem, u: &Um| -> Result<vk::ImageView> {
        let t = if u.camadas > 1 { vk::ImageViewType::TYPE_2D_ARRAY } else { vk::ImageViewType::TYPE_2D };
        // SAFETY: o subrecurso é da imagem.
        let v = unsafe { placa().base.view(i, i.pedido.dxgi, t, vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT, (u.mip, 1), (u.camada, 1), Default::default()) }.map_err(erro_r)?;
        views.push(v);
        Ok(v)
    };
    let como = match modo {
        D3D12_RESOLVE_MODE_MIN => vk::ResolveModeFlags::MIN,
        D3D12_RESOLVE_MODE_MAX => vk::ResolveModeFlags::MAX,
        _ if d.parte == P::DEPTH && extras().media => vk::ResolveModeFlags::AVERAGE,
        _ => vk::ResolveModeFlags::SAMPLE_ZERO,
    };
    let a = vk::RenderingAttachmentInfo::default().image_view(view(id, &d)?).image_layout(G).load_op(vk::AttachmentLoadOp::LOAD).store_op(vk::AttachmentStoreOp::STORE).resolve_mode(como).resolve_image_view(view(ip, &p)?).resolve_image_layout(G);
    let i = vk::RenderingInfo::default().layer_count(1).render_area(vk::Rect2D { offset: vk::Offset2D { x: ini[0] as i32, y: ini[1] as i32 }, extent: vk::Extent2D { width: n[0], height: n[1] } });
    let i = if d.parte == P::DEPTH { i.depth_attachment(&a) } else { i.stencil_attachment(&a) };
    // No Vulkan a resolução acontece na saída de cor, mesmo a de profundidade,
    // e os estados de resolução do jogo não a esperam.
    let estagios = S::COLOR_ATTACHMENT_OUTPUT | S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS;
    let escritas = A::COLOR_ATTACHMENT_WRITE | A::DEPTH_STENCIL_ATTACHMENT_WRITE;
    l.barreira(TUDO, (estagios, escritas | A::COLOR_ATTACHMENT_READ | A::DEPTH_STENCIL_ATTACHMENT_READ));
    let (v, c) = l.crua();
    // SAFETY: a de quem chama; as views vivem no alocador.
    unsafe {
        v.cmd_begin_rendering(c, &i);
        v.cmd_end_rendering(c);
    }
    l.barreira((estagios, escritas), TUDO);
    Ok(())
}
