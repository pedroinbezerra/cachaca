//! Pipelines, com os estados nos números que o jogo usa.
use crate::binario::{Corrente, Origem};
use crate::{Base, R, formato::{formato, partes}};
use ash::vk;

#[derive(Clone, Copy, Debug, Default)]
pub struct Mistura {
    pub liga: bool,
    /// Origem, destino e operação: cor, depois alfa.
    pub cor: [u32; 3],
    pub alfa: [u32; 3],
    pub canais: u32,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Face {
    /// Falha, falha de profundidade, passa e a comparação.
    pub ops: [u32; 4],
    pub le: u32,
    pub escreve: u32,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Profundidade {
    pub liga: bool,
    pub escreve: bool,
    pub compara: u32,
    pub limites: bool,
    pub estencil: bool,
    pub faces: [Face; 2],
}
#[derive(Clone, Copy, Debug)]
pub struct Raster {
    pub linhas: bool,
    pub corte: u32,
    pub frente_anti: bool,
    pub desvio: [f32; 3],
    pub recorta: bool,
}
pub struct Grafico<'a> {
    /// Vértice ou malha, e pixel, já convertidos.
    pub estagios: &'a [(vk::ShaderStageFlags, &'a [u32])],
    pub layout: vk::PipelineLayout,
    pub alvos: &'a [u32],
    pub fundo: u32,
    pub mistura: &'a [Mistura],
    pub alfa_cobre: bool,
    pub profundidade: Profundidade,
    pub raster: Raster,
    pub amostras: u32,
    pub mascara: u32,
    pub topologia: vk::PrimitiveTopology,
    pub atributos: &'a [vk::VertexInputAttributeDescription],
    pub buffers: &'a [vk::VertexInputBindingDescription],
    /// Os buffers em que um dado não vale para uma instância só.
    pub repete: &'a [vk::VertexInputBindingDivisorDescriptionKHR],
}

fn fator(n: u32) -> vk::BlendFactor {
    use vk::BlendFactor as B;
    match n {
        1 => B::ZERO,
        3 => B::SRC_COLOR,
        4 => B::ONE_MINUS_SRC_COLOR,
        5 => B::SRC_ALPHA,
        6 => B::ONE_MINUS_SRC_ALPHA,
        7 => B::DST_ALPHA,
        8 => B::ONE_MINUS_DST_ALPHA,
        9 => B::DST_COLOR,
        10 => B::ONE_MINUS_DST_COLOR,
        11 => B::SRC_ALPHA_SATURATE,
        14 => B::CONSTANT_COLOR,
        15 => B::ONE_MINUS_CONSTANT_COLOR,
        16 => B::SRC1_COLOR,
        17 => B::ONE_MINUS_SRC1_COLOR,
        18 => B::SRC1_ALPHA,
        19 => B::ONE_MINUS_SRC1_ALPHA,
        20 => B::CONSTANT_ALPHA,
        21 => B::ONE_MINUS_CONSTANT_ALPHA,
        _ => B::ONE,
    }
}
// Estes seguem a mesma ordem nas duas APIs, a partir de 1 na do jogo.
fn compara(n: u32) -> vk::CompareOp {
    vk::CompareOp::from_raw(n.clamp(1, 8) as i32 - 1)
}
fn face(f: Face) -> vk::StencilOpState {
    let op = |n: u32| vk::StencilOp::from_raw(n.clamp(1, 8) as i32 - 1);
    vk::StencilOpState { fail_op: op(f.ops[0]), depth_fail_op: op(f.ops[1]), pass_op: op(f.ops[2]), compare_op: compara(f.ops[3]), compare_mask: f.le, write_mask: f.escreve, reference: 0 }
}

impl Base {
    /// # Safety
    /// O SPIR-V é válido e combina com o layout.
    pub unsafe fn compute(&self, origem: Origem, spv: &[u32], layout: vk::PipelineLayout) -> R<vk::Pipeline> {
        // SAFETY: a de quem chama.
        unsafe { self.compute_onda(origem, spv, layout, 0) }
    }
    /// `onda`: o tamanho de grupo que o shader exige, ou zero.
    /// # Safety
    /// Como `compute`.
    pub unsafe fn compute_onda(&self, origem: Origem, spv: &[u32], layout: vk::PipelineLayout, onda: u32) -> R<vk::Pipeline> {
        let mut m = vk::ShaderModuleCreateInfo::default().code(spv);
        let mut o = vk::PipelineShaderStageRequiredSubgroupSizeCreateInfo::default().required_subgroup_size(onda);
        let mut e = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).name(c"main");
        if !spv.is_empty() {
            e = e.push_next(&mut m);
        }
        if onda != 0 {
            e = e.push_next(&mut o);
        }
        let mut c = Corrente::nova(origem);
        let mut i = [vk::ComputePipelineCreateInfo::default().stage(e).layout(layout)];
        i[0].p_next = c.liga(i[0].p_next);
        // SAFETY: a de quem chama. O módulo embutido vem com maintenance5.
        unsafe { self.dev.create_compute_pipelines(vk::PipelineCache::null(), &i, None).map(|p| p[0]).map_err(|e| e.1.into()) }
    }

    /// # Safety
    /// O SPIR-V é válido e combina com o layout.
    pub unsafe fn grafico(&self, origem: Origem, g: &Grafico) -> R<vk::Pipeline> {
        use vk::DynamicState as D;
        let mut mods: Vec<_> = g.estagios.iter().map(|(_, s)| vk::ShaderModuleCreateInfo::default().code(s)).collect();
        let estagios: Vec<_> = g.estagios.iter().zip(&mut mods).map(|((e, s), m)| {
            let i = vk::PipelineShaderStageCreateInfo::default().stage(*e).name(c"main");
            if s.is_empty() { i } else { i.push_next(m) }
        }).collect();
        let malha = g.estagios.iter().any(|e| e.0 == vk::ShaderStageFlags::MESH_EXT);
        let entrada = vk::PipelineVertexInputStateCreateInfo::default().vertex_attribute_descriptions(g.atributos).vertex_binding_descriptions(g.buffers);
        let mut repete = vk::PipelineVertexInputDivisorStateCreateInfoKHR::default().vertex_binding_divisors(g.repete);
        let entrada = if g.repete.is_empty() || !self.repete_instancia { entrada } else { entrada.push_next(&mut repete) };
        let monta = vk::PipelineInputAssemblyStateCreateInfo::default().topology(g.topologia);
        // Todo pixel fica entre os limites do viewport; o corte é à parte.
        let mut corta = vk::PipelineRasterizationDepthClipStateCreateInfoEXT::default().depth_clip_enable(g.raster.recorta);
        let raster = vk::PipelineRasterizationStateCreateInfo::default()
            .depth_clamp_enable(true)
            .polygon_mode(if g.raster.linhas { vk::PolygonMode::LINE } else { vk::PolygonMode::FILL })
            .cull_mode(vk::CullModeFlags::from_raw(g.raster.corte.clamp(1, 3) - 1))
            .front_face(if g.raster.frente_anti { vk::FrontFace::COUNTER_CLOCKWISE } else { vk::FrontFace::CLOCKWISE })
            .depth_bias_enable(g.raster.desvio != [0.; 3])
            .depth_bias_constant_factor(g.raster.desvio[0])
            .depth_bias_clamp(g.raster.desvio[1])
            .depth_bias_slope_factor(g.raster.desvio[2])
            .line_width(1.0)
            .push_next(&mut corta);
        let mascara = [g.mascara];
        let amostras = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::from_raw(g.amostras.max(1))).sample_mask(&mascara).alpha_to_coverage_enable(g.alfa_cobre);
        let p = g.profundidade;
        let fundo = vk::PipelineDepthStencilStateCreateInfo::default()
            .depth_test_enable(p.liga)
            .depth_write_enable(p.liga && p.escreve)
            .depth_compare_op(compara(p.compara))
            .depth_bounds_test_enable(p.limites)
            .stencil_test_enable(p.estencil)
            .front(face(p.faces[0]))
            .back(face(p.faces[1]));
        let mistura: Vec<_> = (0..g.alvos.len()).map(|i| {
            let m = g.mistura.get(i).copied().unwrap_or(Mistura { canais: 15, ..Default::default() });
            let op = |n: u32| vk::BlendOp::from_raw(n.clamp(1, 5) as i32 - 1);
            vk::PipelineColorBlendAttachmentState { blend_enable: m.liga.into(), src_color_blend_factor: fator(m.cor[0]), dst_color_blend_factor: fator(m.cor[1]), color_blend_op: op(m.cor[2]), src_alpha_blend_factor: fator(m.alfa[0]), dst_alpha_blend_factor: fator(m.alfa[1]), alpha_blend_op: op(m.alfa[2]), color_write_mask: vk::ColorComponentFlags::from_raw(m.canais & 15) }
        }).collect();
        let cor = vk::PipelineColorBlendStateCreateInfo::default().attachments(&mistura);
        let mut din = vec![D::VIEWPORT_WITH_COUNT, D::SCISSOR_WITH_COUNT, D::BLEND_CONSTANTS, D::STENCIL_REFERENCE, D::DEPTH_BOUNDS];
        if !malha {
            din.extend([D::PRIMITIVE_TOPOLOGY, D::PRIMITIVE_RESTART_ENABLE]);
            if !g.buffers.is_empty() {
                // O passo dos vértices vem com o buffer: cmd_bind_vertex_buffers2.
                din.push(D::VERTEX_INPUT_BINDING_STRIDE);
            }
        }
        let din = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&din);
        let vista = vk::PipelineViewportStateCreateInfo::default();
        let nada = vk::Format::UNDEFINED;
        let alvos: Vec<_> = g.alvos.iter().map(|&f| formato(f, false).unwrap_or(nada)).collect();
        let f = formato(g.fundo, true).unwrap_or(nada);
        let tem = |a| if f != nada && partes(f).contains(a) { f } else { nada };
        let mut render = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&alvos).depth_attachment_format(tem(vk::ImageAspectFlags::DEPTH)).stencil_attachment_format(tem(vk::ImageAspectFlags::STENCIL));
        let mut i = vk::GraphicsPipelineCreateInfo::default()
            .stages(&estagios)
            .viewport_state(&vista)
            .rasterization_state(&raster)
            .multisample_state(&amostras)
            .depth_stencil_state(&fundo)
            .color_blend_state(&cor)
            .dynamic_state(&din)
            .layout(g.layout)
            .push_next(&mut render);
        if !malha {
            i = i.vertex_input_state(&entrada).input_assembly_state(&monta);
        }
        let mut c = Corrente::nova(origem);
        i.p_next = c.liga(i.p_next);
        // SAFETY: a de quem chama.
        unsafe { self.dev.create_graphics_pipelines(vk::PipelineCache::null(), &[i], None).map(|p| p[0]).map_err(|e| e.1.into()) }
    }
}
