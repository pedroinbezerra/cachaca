//! Imagens com memória do nosso gerenciador e as views que o jogo pede.
//!
//! Toda imagem fica em GENERAL do começo ao fim: uma mudança de uso é só uma
//! espera, sem troca de disposição.
use crate::{Base, R, formato::{self, *}, memoria::{Classe, Lugar, Memoria, Pedaco}};
use ash::vk;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dim {
    D1,
    D2,
    D3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Pedido {
    pub dxgi: u32,
    pub dim: Dim,
    pub largura: u32,
    pub altura: u32,
    /// Fatias de um volume, ou camadas.
    pub fundo: u32,
    pub mips: u32,
    pub amostras: u32,
    pub alvo: bool,
    pub profundidade: bool,
    pub escrita: bool,
}

pub struct Imagem {
    pub imagem: vk::Image,
    pub pedaco: Option<Pedaco>,
    pub formato: vk::Format,
    pub pedido: Pedido,
}

impl Pedido {
    pub fn camadas(&self) -> u32 {
        if self.dim == Dim::D3 { 1 } else { self.fundo }
    }
    pub fn tamanho(&self, mip: u32) -> vk::Extent3D {
        let f = if self.dim == Dim::D3 { self.fundo } else { 1 };
        vk::Extent3D { width: (self.largura >> mip).max(1), height: (self.altura >> mip).max(1), depth: (f >> mip).max(1) }
    }
}

/// `depois` aplicada sobre o que `antes` entrega.
fn compoe(antes: [vk::ComponentSwizzle; 4], depois: vk::ComponentMapping) -> vk::ComponentMapping {
    use vk::ComponentSwizzle as C;
    let um = |c, i: usize| match c {
        C::IDENTITY => antes[i],
        C::R => antes[0],
        C::G => antes[1],
        C::B => antes[2],
        C::A => antes[3],
        fixo => fixo,
    };
    vk::ComponentMapping { r: um(depois.r, 0), g: um(depois.g, 1), b: um(depois.b, 2), a: um(depois.a, 3) }
}

/// Uma família por entrada, sem repetir.
pub struct Familias(pub [u32; 3], pub usize);

/// O que a placa pede por uma imagem que ainda não existe.
#[derive(Clone, Copy, Debug, Default)]
pub struct Medida {
    pub tamanho: u64,
    pub alinha: u64,
    pub tipos: u32,
}

/// O que a placa já respondeu, por descrição (`None`: recusa). A resposta
/// nunca muda.
pub type Medidas = std::sync::Mutex<std::collections::HashMap<(Pedido, vk::ImageCreateFlags), Option<Medida>>>;

impl Base {
    /// As filas usam os recursos sem passar a posse: eles são de todas.
    pub fn unicas(&self) -> Familias {
        let (mut v, mut n) = ([0; 3], 0);
        for f in self.familias {
            if !v[..n].contains(&f) {
                v[n] = f;
                n += 1;
            }
        }
        Familias(v, n)
    }
    /// Dá a `faz` a descrição da imagem; `mais` soma opções de criação.
    pub fn descreve<T>(&self, p: &Pedido, mais: vk::ImageCreateFlags, faz: impl FnOnce(&vk::ImageCreateInfo, vk::Format) -> R<T>) -> R<T> {
        use vk::{ImageCreateFlags as C, ImageUsageFlags as U};
        let f = formato(p.dxgi, p.profundidade).ok_or_else(|| format!("formato {} desconhecido", p.dxgi))?;
        let mut uso = U::TRANSFER_SRC | U::TRANSFER_DST | U::SAMPLED;
        let mut cria = mais;
        for (quer, u) in [(p.alvo, U::COLOR_ATTACHMENT), (p.profundidade, U::DEPTH_STENCIL_ATTACHMENT), (p.escrita, U::STORAGE)] {
            uso |= if quer { u } else { U::empty() };
        }
        if partes(f) == vk::ImageAspectFlags::COLOR {
            cria |= C::MUTABLE_FORMAT | C::EXTENDED_USAGE;
        }
        if comprimido(f) && p.escrita {
            cria |= C::BLOCK_TEXEL_VIEW_COMPATIBLE;
        }
        if p.dim == Dim::D2 && p.fundo >= 6 && p.largura == p.altura && p.amostras == 1 {
            cria |= C::CUBE_COMPATIBLE;
        }
        if p.dim == Dim::D3 && p.alvo {
            cria |= C::TYPE_2D_ARRAY_COMPATIBLE;
        }
        let vistas = formato::vistas(p.dxgi);
        let mut lista = vk::ImageFormatListCreateInfo::default().view_formats(vistas);
        let q = self.unicas();
        let i = vk::ImageCreateInfo::default()
            .flags(cria)
            .image_type([vk::ImageType::TYPE_1D, vk::ImageType::TYPE_2D, vk::ImageType::TYPE_3D][p.dim as usize])
            .format(f)
            .extent(p.tamanho(0))
            .mip_levels(p.mips)
            .array_layers(p.camadas())
            .samples(vk::SampleCountFlags::from_raw(p.amostras))
            .sharing_mode(if q.1 > 1 { vk::SharingMode::CONCURRENT } else { vk::SharingMode::EXCLUSIVE })
            .queue_family_indices(&q.0[..q.1])
            .usage(uso);
        // Uma comprimida escrita por shader é vista em inteiros, fora da lista.
        let i = if cria.contains(C::MUTABLE_FORMAT) && !(comprimido(f) && p.escrita) { i.push_next(&mut lista) } else { i };
        faz(&i, f)
    }
    /// Se a placa aceita a imagem como descrita.
    pub fn aceita(&self, i: &vk::ImageCreateInfo) -> bool {
        let q = vk::PhysicalDeviceImageFormatInfo2::default().format(i.format).ty(i.image_type).tiling(i.tiling).usage(i.usage).flags(i.flags);
        let mut r = vk::ImageFormatProperties2::default();
        // SAFETY: só pergunta.
        let ok = unsafe { self.inst.get_physical_device_image_format_properties2(self.fis, &q, &mut r) }.is_ok();
        let (m, e) = (r.image_format_properties, i.extent);
        ok && e.width <= m.max_extent.width && e.height <= m.max_extent.height && e.depth <= m.max_extent.depth
            && i.mip_levels <= m.max_mip_levels && i.array_layers <= m.max_array_layers && m.sample_counts.contains(i.samples)
    }
    pub fn mede(&self, p: &Pedido, mais: vk::ImageCreateFlags) -> R<Medida> {
        let sabida = self.medidas.lock().unwrap().get(&(*p, mais)).copied();
        let m = match sabida {
            Some(m) => m,
            None => {
                let m = self.pergunta(p, mais)?;
                self.medidas.lock().unwrap().insert((*p, mais), m);
                m
            }
        };
        m.ok_or_else(|| "a placa recusa a imagem".into())
    }
    fn pergunta(&self, p: &Pedido, mais: vk::ImageCreateFlags) -> R<Option<Medida>> {
        self.descreve(p, mais, |i, _| {
            if !self.aceita(i) {
                return Ok(None);
            }
            let mut n = vk::MemoryRequirements2::default();
            // SAFETY: só pergunta, por uma descrição que a placa aceita.
            unsafe { self.dev.get_device_image_memory_requirements(&vk::DeviceImageMemoryRequirements::default().create_info(i), &mut n) };
            let n = n.memory_requirements;
            Ok(Some(Medida { tamanho: n.size, alinha: n.alignment, tipos: n.memory_type_bits }))
        })
    }
    /// Com o que ela pede de memória: o mesmo para toda imagem desta descrição.
    /// # Safety
    /// Sem memória: quem chama a liga antes do primeiro uso e destrói a imagem.
    pub unsafe fn imagem_medida(&self, p: Pedido, mais: vk::ImageCreateFlags) -> R<(Imagem, Medida)> {
        let medida = self.mede(&p, mais)?;
        self.descreve(&p, mais, |i, f| {
            // SAFETY: a placa aceita a descrição.
            Ok((Imagem { imagem: unsafe { self.dev.create_image(i, None)? }, pedaco: None, formato: f, pedido: p }, medida))
        })
    }

    /// # Safety
    /// A imagem nasce sem disposição: `prepara` vem antes do primeiro uso.
    pub unsafe fn imagem(&self, m: &Memoria, p: Pedido) -> R<Imagem> {
        // SAFETY: a imagem é ligada à memória antes de sair daqui.
        unsafe {
            let (mut i, n) = self.imagem_medida(p, vk::ImageCreateFlags::empty())?;
            // Alvos são os últimos que o sistema deve tirar da placa.
            let prioridade = if p.alvo || p.profundidade || p.escrita { 1.0 } else { 0.5 };
            let pedaco = m.pega_em(n.tipos, Lugar::Placa, Classe::Imagem, n.tamanho, n.alinha, prioridade).map_err(|e| {
                self.dev.destroy_image(i.imagem, None);
                format!("memória da imagem: {e:?}")
            })?;
            self.dev.bind_image_memory(i.imagem, pedaco.memoria, pedaco.inicio)?;
            i.pedaco = Some(pedaco);
            Ok(i)
        }
    }

    /// # Safety
    /// A placa não usa mais a imagem nem as views dela.
    pub unsafe fn solta_imagem(&self, m: &Memoria, i: Imagem) {
        // SAFETY: a de quem chama.
        unsafe {
            self.dev.destroy_image(i.imagem, None);
            i.pedaco.into_iter().for_each(|p| m.solta(p));
        }
    }

    /// Leva a imagem nova a GENERAL, onde ela fica.
    /// # Safety
    /// `c` está gravando.
    pub unsafe fn prepara(&self, c: vk::CommandBuffer, i: &Imagem) {
        let b = [vk::ImageMemoryBarrier2::default()
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
            .new_layout(vk::ImageLayout::GENERAL)
            .image(i.imagem)
            .subresource_range(vk::ImageSubresourceRange { aspect_mask: partes(i.formato), level_count: vk::REMAINING_MIP_LEVELS, layer_count: vk::REMAINING_ARRAY_LAYERS, ..Default::default() })];
        // SAFETY: a de quem chama.
        unsafe { self.dev.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().image_memory_barriers(&b)) };
    }

    /// Uma view no formato `dxgi`, para o uso `uso`.
    /// # Safety
    /// As faixas estão dentro da imagem.
    pub unsafe fn view(&self, i: &Imagem, dxgi: u32, tipo: vk::ImageViewType, uso: vk::ImageUsageFlags, mips: (u32, u32), camadas: (u32, u32), ordem: vk::ComponentMapping) -> R<vk::ImageView> {
        // SAFETY: a de quem chama.
        unsafe { self.view_desde(i, dxgi, tipo, uso, mips, camadas, ordem, 0.0) }
    }
    /// Como `view`, sem mostrar mais detalhe que o mip `menor` da imagem.
    /// # Safety
    /// Como `view`.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn view_desde(&self, i: &Imagem, dxgi: u32, tipo: vk::ImageViewType, uso: vk::ImageUsageFlags, mips: (u32, u32), camadas: (u32, u32), ordem: vk::ComponentMapping, menor: f32) -> R<vk::ImageView> {
        let cor = partes(i.formato) == vk::ImageAspectFlags::COLOR;
        let f = if cor { formato(dxgi, false).ok_or("formato da view")? } else { i.formato };
        let parte = if uso.contains(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT) { partes(f) } else { parte_lida(dxgi, f) };
        // Um alfa sozinho sobre R8 é lido do vermelho.
        let f = if dxgi == 65 && i.formato != vk::Format::A8_UNORM_KHR { vk::Format::R8_UNORM } else { f };
        if cor && f != i.formato && !(comprimido(i.formato) && i.pedido.escrita) && !formato::vistas(i.pedido.dxgi).contains(&f) {
            static DITOS: std::sync::Mutex<Vec<(u32, u32)>> = std::sync::Mutex::new(Vec::new());
            let mut d = DITOS.lock().unwrap();
            if !d.contains(&(i.pedido.dxgi, dxgi)) {
                d.push((i.pedido.dxgi, dxgi));
                eprintln!("larp-vk: imagem {} vista como {dxgi}, fora da lista de formatos", i.pedido.dxgi);
            }
        }
        let ordem = if uso == vk::ImageUsageFlags::SAMPLED { compoe(formato::ordem(dxgi, f), ordem) } else { ordem };
        let mut u = vk::ImageViewUsageCreateInfo::default().usage(uso);
        let v = vk::ImageViewCreateInfo::default()
            .image(i.imagem)
            .view_type(tipo)
            .format(f)
            .components(ordem)
            .subresource_range(vk::ImageSubresourceRange { aspect_mask: parte, base_mip_level: mips.0, level_count: mips.1, base_array_layer: camadas.0, layer_count: camadas.1 })
            .push_next(&mut u);
        let mut l = vk::ImageViewMinLodCreateInfoEXT::default().min_lod(menor.min((mips.0 + mips.1 - 1) as f32));
        let v = if menor > mips.0 as f32 && self.menor_mip { v.push_next(&mut l) } else { v };
        // SAFETY: a de quem chama.
        Ok(unsafe { self.dev.create_image_view(&v, None)? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Manda bytes ao acaso para cada mip e camada, copia de volta e confere.
    #[test]
    fn cada_formato_guarda_o_que_recebeu() {
        let cor = [2, 3, 10, 11, 12, 16, 17, 24, 25, 26, 28, 29, 30, 34, 36, 41, 42, 49, 54, 56, 57, 61, 62, 67, 71, 72, 74, 77, 80, 83, 84, 87, 91, 95, 96, 98, 99];
        // SAFETY: cada recurso vive até a cerca passar.
        unsafe {
            let b = Base::nova(1024, 64).unwrap();
            let m = Memoria::nova(b.dev.clone(), b.mem, 1 << 30);
            let (n, ram) = (48 << 20, vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT);
            let ida = b.buffer(n, vk::BufferUsageFlags::TRANSFER_SRC, ram).unwrap();
            let volta = b.buffer(n, vk::BufferUsageFlags::TRANSFER_DST, ram).unwrap();
            let mut s = 0x1234_5678_9abc_def1u64;
            let bytes = std::slice::from_raw_parts_mut(ida.dados.cast::<u64>(), n as usize / 8);
            // Sem expoente cheio nem -128: um NaN ou o menor SNORM pode mudar na cópia.
            bytes.iter_mut().for_each(|x| {
                (s ^= s << 13, s ^= s >> 7, s ^= s << 17);
                *x = s & 0x3b3b_3b3b_3b3b_3b3b;
            });
            let pool = b.dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(b.familias[0]), None).unwrap();
            let c = b.dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
            b.dev.begin_command_buffer(c, &vk::CommandBufferBeginInfo::default()).unwrap();
            let (mut onde, mut faixas, mut vivas) = (0u64, Vec::new(), Vec::new());
            for dxgi in cor {
                for (dim, w, h, fundo, mips) in [(Dim::D2, 260, 132, 3, 6), (Dim::D2, 64, 64, 6, 7), (Dim::D3, 32, 24, 20, 5)] {
                    let p = Pedido { dxgi, dim, largura: w, altura: h, fundo, mips, amostras: 1, alvo: false, profundidade: false, escrita: false };
                    let i = b.imagem(&m, p).unwrap();
                    b.prepara(c, &i);
                    let (tam, lado) = elemento(i.formato);
                    let mut r = Vec::new();
                    for mip in 0..mips {
                        let e = p.tamanho(mip);
                        onde = onde.next_multiple_of(48);
                        r.push(vk::BufferImageCopy::default().buffer_offset(onde).image_extent(e).image_subresource(vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: mip, layer_count: p.camadas(), ..Default::default() }));
                        let t = u64::from(e.width.div_ceil(lado) * e.height.div_ceil(lado) * e.depth * p.camadas() * tam);
                        faixas.push((dxgi, dim, mip, onde as usize, t as usize));
                        onde += t;
                    }
                    assert!(onde <= n);
                    b.dev.cmd_copy_buffer_to_image(c, ida.buffer, i.imagem, vk::ImageLayout::GENERAL, &r);
                    let e = [vk::MemoryBarrier2::default().src_stage_mask(vk::PipelineStageFlags2::COPY).src_access_mask(vk::AccessFlags2::TRANSFER_WRITE).dst_stage_mask(vk::PipelineStageFlags2::COPY).dst_access_mask(vk::AccessFlags2::TRANSFER_READ)];
                    b.dev.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().memory_barriers(&e));
                    b.dev.cmd_copy_image_to_buffer(c, i.imagem, vk::ImageLayout::GENERAL, volta.buffer, &r);
                    vivas.push(i);
                }
            }
            b.dev.end_command_buffer(c).unwrap();
            let f = b.dev.create_fence(&vk::FenceCreateInfo::default(), None).unwrap();
            b.dev.queue_submit(b.filas[0], &[vk::SubmitInfo::default().command_buffers(&[c])], f).unwrap();
            b.dev.wait_for_fences(&[f], true, 10_000_000_000).unwrap();
            for &(dxgi, dim, mip, o, t) in &faixas {
                let (a, z) = (std::slice::from_raw_parts(ida.dados.add(o), t), std::slice::from_raw_parts(volta.dados.add(o), t));
                assert!(a == z, "formato {dxgi} {dim:?} mip {mip}");
            }
            println!("{} niveis em {} imagens iguais; memoria {:?}", faixas.len(), vivas.len(), m.uso());
            vivas.drain(..).for_each(|i| b.solta_imagem(&m, i));
            m.enxuga();
            assert_eq!(m.uso(), Default::default());
        }
    }

    #[test]
    fn alvos_profundidade_e_views_sao_aceitos() {
        use vk::{ImageUsageFlags as U, ImageViewType as V};
        // SAFETY: nada é enviado à placa.
        unsafe {
            let b = Base::nova(1024, 64).unwrap();
            let m = Memoria::nova(b.dev.clone(), b.mem, 1 << 30);
            let base = Pedido { dxgi: 28, dim: Dim::D2, largura: 1280, altura: 720, fundo: 1, mips: 1, amostras: 1, alvo: false, profundidade: false, escrita: false };
            let id = vk::ComponentMapping::default();
            for (dxgi, le) in [(39, 41), (53, 56), (19, 21), (19, 22), (44, 46), (44, 47), (40, 41), (55, 56)] {
                let i = b.imagem(&m, Pedido { dxgi, profundidade: true, ..base }).unwrap();
                let a = b.view(&i, dxgi, V::TYPE_2D, U::DEPTH_STENCIL_ATTACHMENT, (0, 1), (0, 1), id).unwrap();
                let l = b.view(&i, le, V::TYPE_2D, U::SAMPLED, (0, 1), (0, 1), id).unwrap();
                [a, l].into_iter().for_each(|v| b.dev.destroy_image_view(v, None));
                b.solta_imagem(&m, i);
            }
            for dxgi in [10, 24, 26, 27, 41, 42, 49, 61, 90] {
                let i = b.imagem(&m, Pedido { dxgi, alvo: true, escrita: true, ..base }).unwrap();
                for u in [U::COLOR_ATTACHMENT, U::STORAGE, U::SAMPLED] {
                    let v = b.view(&i, dxgi, V::TYPE_2D_ARRAY, u, (0, 1), (0, 1), id).unwrap();
                    b.dev.destroy_image_view(v, None);
                }
                b.solta_imagem(&m, i);
            }
            let i = b.imagem(&m, Pedido { dxgi: 97, largura: 256, altura: 256, fundo: 12, mips: 9, ..base }).unwrap();
            for (d, t, n) in [(98, V::TYPE_2D, 1), (99, V::CUBE, 6), (98, V::CUBE_ARRAY, 12), (99, V::TYPE_2D_ARRAY, 12)] {
                let v = b.view(&i, d, t, U::SAMPLED, (1, 8), (0, n), id).unwrap();
                b.dev.destroy_image_view(v, None);
            }
            b.solta_imagem(&m, i);
        }
    }
}
