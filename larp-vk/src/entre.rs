//! O quadro do meio entre dois do jogo, só com as imagens prontas: vale para
//! qualquer placa com Vulkan e não depende do que o jogo sabe do movimento.
//!
//! Os shaders são os `.comp` da pasta `entre`, compilados com
//! `glslangValidator -V --target-env vulkan1.3`.
use crate::{Base, Buffer, R, imagem::{Dim, Imagem, Pedido}, memoria::Memoria};
use ash::vk::{self, AccessFlags2 as A, PipelineStageFlags2 as S};

const NIVEIS: u32 = 5;
/// Quadros guardados: os dois de agora e o que o jogo está escrevendo.
pub const GUARDA: usize = 3;
const CONJUNTOS: usize = 2 * NIVEIS as usize + 1;

pub struct Entre {
    pub quadros: [Imagem; GUARDA],
    pub novo: Imagem,
    brilhos: [Imagem; 2],
    fluxo: Imagem,
    v_quadros: Vec<vk::ImageView>,
    v_novo: vk::ImageView,
    v_brilhos: [Vec<vk::ImageView>; 2],
    v_fluxo: Vec<vk::ImageView>,
    conta: Buffer,
    amostra: vk::Sampler,
    forma: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipes: [vk::Pipeline; 3],
    pool: vk::DescriptorPool,
    conjuntos: Vec<vk::DescriptorSet>,
    vez: usize,
    tem_antes: bool,
}

// SAFETY: o ponteiro é de uma memória mapeada só desta estrutura.
unsafe impl Send for Entre {}

#[repr(C)]
struct Constantes {
    inv: [f32; 2],
    grade: [i32; 2],
    modo: i32,
}

fn spv(b: &[u8]) -> Vec<u32> {
    b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}
fn menor(n: u32, k: u32) -> u32 {
    (n >> k).max(1)
}

impl Entre {
    /// # Safety
    /// Solto com `solta`, depois que a placa terminar.
    pub unsafe fn novo(b: &Base, m: &Memoria, dxgi: u32, t: vk::Extent2D) -> R<Entre> {
        use vk::{ImageUsageFlags as U, ImageViewType as V};
        let img = |dxgi, w: u32, h: u32, mips| {
            let p = Pedido { dxgi, dim: Dim::D2, largura: w.max(1), altura: h.max(1), fundo: 1, mips, amostras: 1, alvo: false, profundidade: false, escrita: true };
            // SAFETY: solta em `solta`.
            unsafe { b.imagem(m, p) }
        };
        let cheio = || img(dxgi, t.width, t.height, 1);
        let (bw, bh) = ((t.width / 2).max(64), (t.height / 2).max(64));
        // SAFETY: criações simples; os shaders combinam com o layout.
        unsafe {
            let quadros = [cheio()?, cheio()?, cheio()?];
            let novo = cheio()?;
            // R8 e RGBA16F.
            let brilhos = [img(61, bw, bh, NIVEIS)?, img(61, bw, bh, NIVEIS)?];
            let fluxo = img(10, bw / 4, bh / 4, NIVEIS)?;
            let ver = |i: &Imagem, mip| b.view(i, i.pedido.dxgi, V::TYPE_2D, U::SAMPLED | U::STORAGE, (mip, 1), (0, 1), Default::default());
            let todos = |i: &Imagem| (0..i.pedido.mips).map(|k| ver(i, k)).collect::<R<Vec<_>>>();
            let v_quadros = quadros.iter().map(|q| ver(q, 0)).collect::<R<Vec<_>>>()?;
            let (v_novo, v_brilhos, v_fluxo) = (ver(&novo, 0)?, [todos(&brilhos[0])?, todos(&brilhos[1])?], todos(&fluxo)?);
            let ram = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let conta = b.buffer(8, vk::BufferUsageFlags::STORAGE_BUFFER, ram)?;
            let borda = vk::SamplerAddressMode::CLAMP_TO_EDGE;
            let amostra = b.dev.create_sampler(&vk::SamplerCreateInfo::default().mag_filter(vk::Filter::LINEAR).min_filter(vk::Filter::LINEAR).address_mode_u(borda).address_mode_v(borda).address_mode_w(borda), None)?;
            use vk::DescriptorType as T;
            let l = [T::COMBINED_IMAGE_SAMPLER, T::COMBINED_IMAGE_SAMPLER, T::COMBINED_IMAGE_SAMPLER, T::STORAGE_IMAGE, T::STORAGE_BUFFER];
            let l: Vec<_> = l.iter().zip(0..).map(|(&t, i)| vk::DescriptorSetLayoutBinding::default().binding(i).descriptor_type(t).descriptor_count(1).stage_flags(vk::ShaderStageFlags::COMPUTE)).collect();
            let forma = b.dev.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&l), None)?;
            let (formas, faixa) = ([forma], [vk::PushConstantRange { stage_flags: vk::ShaderStageFlags::COMPUTE, offset: 0, size: size_of::<Constantes>() as u32 }]);
            let layout = b.dev.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&formas).push_constant_ranges(&faixa), None)?;
            let mut pipes = [vk::Pipeline::null(); 3];
            for (p, s) in pipes.iter_mut().zip([&include_bytes!("entre/luma.spv")[..], &include_bytes!("entre/fluxo.spv")[..], &include_bytes!("entre/quadro.spv")[..]]) {
                let s = spv(s);
                let modulo = b.dev.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&s), None)?;
                let e = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).name(c"main").module(modulo);
                let r = b.dev.create_compute_pipelines(vk::PipelineCache::null(), &[vk::ComputePipelineCreateInfo::default().stage(e).layout(layout)], None);
                b.dev.destroy_shader_module(modulo, None);
                *p = r.map_err(|e| e.1)?[0];
            }
            let n = CONJUNTOS as u32;
            let conta_de = |ty, k| vk::DescriptorPoolSize { ty, descriptor_count: n * k };
            let pool = b.dev.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(n).pool_sizes(&[conta_de(T::COMBINED_IMAGE_SAMPLER, 3), conta_de(T::STORAGE_IMAGE, 1), conta_de(T::STORAGE_BUFFER, 1)]), None)?;
            let conjuntos = b.dev.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&[forma; CONJUNTOS]))?;
            Ok(Entre { quadros, novo, brilhos, fluxo, v_quadros, v_novo, v_brilhos, v_fluxo, conta, amostra, forma, layout, pipes, pool, conjuntos, vez: 0, tem_antes: false })
        }
    }
    /// Leva as imagens novas a GENERAL, menos `quadros`, que são de quem os
    /// escreve; uma vez, antes de tudo.
    /// # Safety
    /// `c` está gravando.
    pub unsafe fn prepara(&self, b: &Base, c: vk::CommandBuffer) {
        for i in self.brilhos.iter().chain([&self.novo, &self.fluxo]) {
            // SAFETY: a de quem chama.
            unsafe { b.prepara(c, i) };
        }
    }

    /// Grava a conta do quadro `agora`, e o do meio entre `antes` e ele quando
    /// o último gravado foi `antes`. Falso: ainda não há meio.
    /// # Safety
    /// `c` está gravando, numa fila de computação; a conta anterior terminou.
    pub unsafe fn grava(&mut self, b: &Base, c: vk::CommandBuffer, antes: usize, agora: usize) -> bool {
        let d = &b.dev;
        let t = |i: &Imagem, k| [menor(i.pedido.largura, k), menor(i.pedido.altura, k)];
        let nulo = vk::ImageView::null();
        let mut n = 0;
        let mut passo = |pipe: usize, entra: [vk::ImageView; 3], sai: vk::ImageView, inv: [u32; 2], grade: [u32; 2], modo: i32| {
            let s = self.conjuntos[n];
            n += 1;
            let im = |v| [vk::DescriptorImageInfo { sampler: self.amostra, image_view: v, image_layout: vk::ImageLayout::GENERAL }];
            let (e, z) = (entra.map(im), im(sai));
            let conta = [vk::DescriptorBufferInfo { buffer: self.conta.buffer, offset: 0, range: vk::WHOLE_SIZE }];
            let w = vk::WriteDescriptorSet::default().dst_set(s);
            let mut ws: Vec<_> = (0..3).filter(|&i| entra[i] != nulo).map(|i| w.dst_binding(i as u32).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).image_info(&e[i])).collect();
            ws.push(w.dst_binding(3).descriptor_type(vk::DescriptorType::STORAGE_IMAGE).image_info(&z));
            ws.push(w.dst_binding(4).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(&conta));
            let k = Constantes { inv: inv.map(|x| 1. / x as f32), grade: grade.map(|x| x as i32), modo };
            // SAFETY: os conjuntos estão livres; o que cada shader lê foi escrito.
            unsafe {
                d.update_descriptor_sets(&ws, &[]);
                d.cmd_bind_pipeline(c, vk::PipelineBindPoint::COMPUTE, self.pipes[pipe]);
                d.cmd_bind_descriptor_sets(c, vk::PipelineBindPoint::COMPUTE, self.layout, 0, &[s], &[]);
                d.cmd_push_constants(c, self.layout, vk::ShaderStageFlags::COMPUTE, 0, std::slice::from_raw_parts((&raw const k).cast(), size_of::<Constantes>()));
                d.cmd_dispatch(c, grade[0].div_ceil(8), grade[1].div_ceil(8), 1);
                let m = [vk::MemoryBarrier2::default().src_stage_mask(S::COMPUTE_SHADER).src_access_mask(A::SHADER_WRITE).dst_stage_mask(S::ALL_COMMANDS | S::HOST).dst_access_mask(A::MEMORY_READ | A::MEMORY_WRITE | A::HOST_READ)];
                d.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().memory_barriers(&m));
            }
        };
        self.vez ^= 1;
        let (novo, velho) = (&self.v_brilhos[self.vez], &self.v_brilhos[self.vez ^ 1]);
        for k in 0..NIVEIS {
            let g = t(&self.brilhos[0], k);
            let de = if k == 0 { self.v_quadros[agora] } else { novo[k as usize - 1] };
            passo(0, [de, nulo, nulo], novo[k as usize], g, g, i32::from(k == 0));
        }
        if !std::mem::replace(&mut self.tem_antes, true) {
            return false;
        }
        for k in (0..NIVEIS as usize).rev() {
            let (topo, i) = (k + 1 == NIVEIS as usize, k as u32);
            let grosso = if topo { nulo } else { self.v_fluxo[k + 1] };
            passo(1, [velho[k], novo[k], grosso], self.v_fluxo[k], t(&self.brilhos[0], i), t(&self.fluxo, i), if topo { 1 } else if k == 0 { 2 } else { 0 });
        }
        // SAFETY: a conta anterior terminou.
        unsafe { self.conta.dados.cast::<[u32; 2]>().write_volatile([0; 2]) };
        let g = t(&self.novo, 0);
        passo(2, [self.v_quadros[antes], self.v_quadros[agora], self.v_fluxo[0]], self.v_novo, g, g, 0);
        true
    }
    /// Quanto os dois quadros discordam depois do movimento, de 0 a 1. Um corte
    /// de cena fica alto: ali não há meio que preste.
    pub fn discorda(&self) -> f32 {
        // SAFETY: a conta terminou.
        let [e, n] = unsafe { self.conta.dados.cast::<[u32; 2]>().read_volatile() };
        e as f32 / 1000. / n.max(1) as f32
    }
    /// # Safety
    /// A placa não usa mais nada daqui.
    pub unsafe fn solta(self, b: &Base, m: &Memoria) {
        let d = &b.dev;
        // SAFETY: a de quem chama.
        unsafe {
            self.v_quadros.iter().chain(&self.v_brilhos[0]).chain(&self.v_brilhos[1]).chain(&self.v_fluxo).chain([&self.v_novo]).for_each(|&v| d.destroy_image_view(v, None));
            self.pipes.iter().for_each(|&p| d.destroy_pipeline(p, None));
            d.destroy_descriptor_pool(self.pool, None);
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_descriptor_set_layout(self.forma, None);
            d.destroy_sampler(self.amostra, None);
            d.destroy_buffer(self.conta.buffer, None);
            d.free_memory(self.conta.memoria, None);
            self.quadros.into_iter().chain(self.brilhos).chain([self.novo, self.fluxo]).for_each(|i| b.solta_imagem(m, i));
        }
    }
}
