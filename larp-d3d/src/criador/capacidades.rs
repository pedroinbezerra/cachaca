//! O que a placa sabe fazer, como o jogo pergunta. Tudo sai do Vulkan; o que
//! não existe aqui responde não.
use super::{objeto::erro, recurso::{planos, tipos_de_imagem}};
use crate::comum::placa;
use ash::vk;
use larp_vk::{formato::{formato, partes}, imagem::{Dim, Pedido}, memoria::Lugar};
use std::ffi::c_void;
use std::sync::OnceLock;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Graphics::{Direct3D::*, Direct3D12::*};
use windows::core::Result;

struct Placa {
    f: vk::PhysicalDeviceFeatures,
    v12: [bool; 3],
    dezesseis: bool,
    onda: [u32; 2],
    integrada: bool,
    raios: bool,
    bari: bool,
    solto: bool,
    copia_marca: bool,
    amostras: vk::SampleCountFlags,
}
fn sabe() -> &'static Placa {
    static P: OnceLock<Placa> = OnceLock::new();
    P.get_or_init(|| {
        let b = &placa().base;
        let mut v11 = vk::PhysicalDeviceVulkan11Features::default();
        let mut v12 = vk::PhysicalDeviceVulkan12Features::default();
        let mut rq = vk::PhysicalDeviceRayQueryFeaturesKHR::default();
        let mut ba = vk::PhysicalDeviceFragmentShaderBarycentricFeaturesKHR::default();
        let mut ta = vk::PhysicalDeviceSubgroupSizeControlProperties::default();
        let mut esparsa = vk::PhysicalDeviceProperties2::default().push_next(&mut ta);
        // SAFETY: só pergunta.
        let (f, p, q) = unsafe {
            let mut f = vk::PhysicalDeviceFeatures2::default().push_next(&mut v11).push_next(&mut v12).push_next(&mut rq).push_next(&mut ba);
            b.inst.get_physical_device_features2(b.fis, &mut f);
            b.inst.get_physical_device_properties2(b.fis, &mut esparsa);
            (f.features, esparsa.properties, b.inst.get_physical_device_queue_family_properties(b.fis))
        };
        let l = p.limits;
        Placa {
            f, onda: [ta.min_subgroup_size, ta.max_subgroup_size],
            v12: [v12.shader_buffer_int64_atomics != 0, v12.shader_shared_int64_atomics != 0, v12.shader_output_viewport_index & v12.shader_output_layer != 0],
            dezesseis: v12.shader_float16 != 0 && f.shader_int16 != 0 && v11.storage_buffer16_bit_access != 0,
            integrada: p.device_type == vk::PhysicalDeviceType::INTEGRATED_GPU,
            raios: rq.ray_query != 0, bari: ba.fragment_shader_barycentric != 0,
            solto: p.sparse_properties.residency_non_resident_strict != 0,
            copia_marca: q[b.familias[2] as usize].timestamp_valid_bits != 0,
            amostras: l.framebuffer_color_sample_counts & l.framebuffer_depth_sample_counts & l.sampled_image_color_sample_counts,
        }
    })
}

/// Se a CPU escreve direto em toda a memória da placa.
fn sobe_direto() -> bool {
    placa().memoria.sobe_direto()
}
/// Buffers, alvos e texturas cabem num heap só.
fn heap_misto() -> bool {
    placa().memoria.tipo(tipos_de_imagem(), Lugar::Placa).is_some_and(|t| placa().base.mem.memory_types[t as usize].property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL))
}
fn ladrilhos() -> D3D12_TILED_RESOURCES_TIER {
    let p = sabe();
    if p.f.sparse_residency_image2_d == 0 || p.f.sparse_residency_aliased == 0 || !p.solto || p.f.shader_resource_min_lod == 0 {
        D3D12_TILED_RESOURCES_TIER_1
    } else if p.f.sparse_residency_image3_d == 0 {
        D3D12_TILED_RESOURCES_TIER_2
    } else {
        D3D12_TILED_RESOURCES_TIER_3
    }
}

/// O que o formato aguenta, nas duas máscaras do jogo.
fn do_formato(dxgi: u32) -> Option<(i32, i32)> {
    use vk::FormatFeatureFlags2 as F;
    let b = &placa().base;
    let fundo = matches!(dxgi, 20 | 40 | 45 | 55);
    let f = formato(dxgi, fundo)?;
    let mut tres = vk::FormatProperties3::default();
    let mut dois = vk::FormatProperties2::default().push_next(&mut tres);
    // SAFETY: só pergunta.
    unsafe { b.inst.get_physical_device_format_properties2(b.fis, f, &mut dois) };
    let (o, u) = (tres.optimal_tiling_features, tres.buffer_features);
    if o.is_empty() && u.is_empty() {
        return None;
    }
    let (tem, no_buffer) = (|x| o.contains(x), |x| u.contains(x));
    let cor = partes(f) == vk::ImageAspectFlags::COLOR;
    let escreve = cor && (tem(F::STORAGE_IMAGE) || no_buffer(F::STORAGE_TEXEL_BUFFER));
    let le = tem(F::STORAGE_READ_WITHOUT_FORMAT) || no_buffer(F::STORAGE_READ_WITHOUT_FORMAT);
    let varias = sabe().amostras.contains(vk::SampleCountFlags::TYPE_4) && tem(F::COLOR_ATTACHMENT);
    let (mut a, mut c) = (0, 0);
    let mut poe = |quer: bool, x: D3D12_FORMAT_SUPPORT1| a |= if quer { x.0 } else { 0 };
    let amostra = tem(F::SAMPLED_IMAGE) && !fundo;
    poe(no_buffer(F::UNIFORM_TEXEL_BUFFER) || dxgi == 0, D3D12_FORMAT_SUPPORT1_BUFFER);
    poe(no_buffer(F::VERTEX_BUFFER), D3D12_FORMAT_SUPPORT1_IA_VERTEX_BUFFER);
    poe(matches!(dxgi, 42 | 57), D3D12_FORMAT_SUPPORT1_IA_INDEX_BUFFER);
    poe(tem(F::SAMPLED_IMAGE), D3D12_FORMAT_SUPPORT1_TEXTURE1D | D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_TEXTURECUBE | D3D12_FORMAT_SUPPORT1_MIP | D3D12_FORMAT_SUPPORT1_CAST_WITHIN_BIT_LAYOUT);
    poe(amostra && cor, D3D12_FORMAT_SUPPORT1_TEXTURE3D);
    poe(amostra, D3D12_FORMAT_SUPPORT1_SHADER_LOAD | D3D12_FORMAT_SUPPORT1_SHADER_GATHER);
    poe(amostra && tem(F::SAMPLED_IMAGE_FILTER_LINEAR), D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE);
    poe(matches!(dxgi, 21 | 41 | 46 | 56), D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE_COMPARISON | D3D12_FORMAT_SUPPORT1_SHADER_GATHER_COMPARISON);
    poe(tem(F::COLOR_ATTACHMENT), D3D12_FORMAT_SUPPORT1_RENDER_TARGET);
    poe(tem(F::COLOR_ATTACHMENT_BLEND), D3D12_FORMAT_SUPPORT1_BLENDABLE);
    poe(varias, D3D12_FORMAT_SUPPORT1_MULTISAMPLE_RENDERTARGET | D3D12_FORMAT_SUPPORT1_MULTISAMPLE_RESOLVE | D3D12_FORMAT_SUPPORT1_MULTISAMPLE_LOAD);
    poe(fundo && tem(F::DEPTH_STENCIL_ATTACHMENT), D3D12_FORMAT_SUPPORT1_DEPTH_STENCIL | D3D12_FORMAT_SUPPORT1_MULTISAMPLE_RENDERTARGET);
    poe(escreve, D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW);
    poe(matches!(dxgi, 10 | 24 | 28 | 29 | 87 | 91), D3D12_FORMAT_SUPPORT1_DISPLAY | D3D12_FORMAT_SUPPORT1_BACK_BUFFER_CAST);
    let mut poe2 = |quer: bool, x: i32| c |= if quer { x } else { 0 };
    poe2(escreve, D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE.0);
    poe2(escreve && le, D3D12_FORMAT_SUPPORT2_UAV_TYPED_LOAD.0);
    // As operações inteiras: soma, bits, troca com comparação, troca, menor e maior.
    poe2(tem(F::STORAGE_IMAGE_ATOMIC), 0x3f);
    let p = Pedido { dxgi, dim: Dim::D2, largura: 1024, altura: 1024, fundo: 1, mips: 1, amostras: 1, alvo: false, profundidade: fundo, escrita: false };
    use vk::ImageCreateFlags as C;
    poe2(b.mede(&p, C::SPARSE_BINDING | C::SPARSE_RESIDENCY | C::SPARSE_ALIASED).is_ok(), D3D12_FORMAT_SUPPORT2_TILED.0);
    Some((a, c))
}

/// # Safety
/// `d` aponta para `n` bytes da estrutura que `f` pede.
pub unsafe fn responde(f: D3D12_FEATURE, d: *mut c_void, n: u32) -> Result<()> {
    // O tamanho tem de ser o da estrutura.
    macro_rules! dado {
        ($t:ty) => {{
            if d.is_null() || n as usize != size_of::<$t>() {
                return Err(E_INVALIDARG.into());
            }
            // SAFETY: a de quem chama, com o tamanho conferido.
            unsafe { &mut *d.cast::<$t>() }
        }};
    }
    let p = sabe();
    match f {
        D3D12_FEATURE_D3D12_OPTIONS => {
            *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS) = D3D12_FEATURE_DATA_D3D12_OPTIONS {
                DoublePrecisionFloatShaderOps: (p.f.shader_float64 != 0).into(),
                TiledResourcesTier: ladrilhos(),
                ResourceBindingTier: D3D12_RESOURCE_BINDING_TIER_3,
                TypedUAVLoadAdditionalFormats: (p.f.shader_storage_image_read_without_format != 0).into(),
                MaxGPUVirtualAddressBitsPerResource: 40,
                VPAndRTArrayIndexFromAnyShaderFeedingRasterizerSupportedWithoutGSEmulation: p.v12[2].into(),
                ResourceHeapTier: if heap_misto() { D3D12_RESOURCE_HEAP_TIER_2 } else { D3D12_RESOURCE_HEAP_TIER_1 },
                ..Default::default()
            };
        }
        D3D12_FEATURE_D3D12_OPTIONS1 => {
            *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS1) = D3D12_FEATURE_DATA_D3D12_OPTIONS1 { WaveOps: true.into(), WaveLaneCountMin: p.onda[0], WaveLaneCountMax: p.onda[1], TotalLaneCount: p.onda[1] * 128, ExpandedComputeResourceStates: true.into(), Int64ShaderOps: (p.f.shader_int64 != 0).into() };
        }
        D3D12_FEATURE_D3D12_OPTIONS2 => *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS2) = D3D12_FEATURE_DATA_D3D12_OPTIONS2 { DepthBoundsTestSupported: (p.f.depth_bounds != 0).into(), ..Default::default() },
        D3D12_FEATURE_D3D12_OPTIONS3 => {
            *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS3) = D3D12_FEATURE_DATA_D3D12_OPTIONS3 { CopyQueueTimestampQueriesSupported: p.copia_marca.into(), CastingFullyTypedFormatSupported: true.into(), WriteBufferImmediateSupportFlags: D3D12_COMMAND_LIST_SUPPORT_FLAG_DIRECT | D3D12_COMMAND_LIST_SUPPORT_FLAG_COMPUTE | D3D12_COMMAND_LIST_SUPPORT_FLAG_COPY, BarycentricsSupported: p.bari.into(), ..Default::default() };
        }
        D3D12_FEATURE_D3D12_OPTIONS4 => *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS4) = D3D12_FEATURE_DATA_D3D12_OPTIONS4 { Native16BitShaderOpsSupported: p.dezesseis.into(), ..Default::default() },
        // Só consultas de raio: não há pipelines de raios (`CreateStateObject`).
        D3D12_FEATURE_D3D12_OPTIONS5 => *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS5) = D3D12_FEATURE_DATA_D3D12_OPTIONS5 { SRVOnlyTiledResourceTier3: (ladrilhos().0 >= 3).into(), RaytracingTier: if p.raios { D3D12_RAYTRACING_TIER_1_1 } else { D3D12_RAYTRACING_TIER_NOT_SUPPORTED }, ..Default::default() },
        D3D12_FEATURE_D3D12_OPTIONS6 => *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS6) = Default::default(),
        D3D12_FEATURE_D3D12_OPTIONS7 => *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS7) = D3D12_FEATURE_DATA_D3D12_OPTIONS7 { MeshShaderTier: D3D12_MESH_SHADER_TIER_1, ..Default::default() },
        D3D12_FEATURE_D3D12_OPTIONS8 => *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS8) = D3D12_FEATURE_DATA_D3D12_OPTIONS8 { UnalignedBlockTexturesSupported: true.into() },
        D3D12_FEATURE_D3D12_OPTIONS9 => *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS9) = D3D12_FEATURE_DATA_D3D12_OPTIONS9 { AtomicInt64OnGroupSharedSupported: p.v12[1].into(), ..Default::default() },
        D3D12_FEATURE_D3D12_OPTIONS10 => *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS10) = Default::default(),
        D3D12_FEATURE_D3D12_OPTIONS11 => *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS11) = D3D12_FEATURE_DATA_D3D12_OPTIONS11 { AtomicInt64OnDescriptorHeapResourceSupported: p.v12[0].into() },
        D3D12_FEATURE_D3D12_OPTIONS12 => *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS12) = D3D12_FEATURE_DATA_D3D12_OPTIONS12 { MSPrimitivesPipelineStatisticIncludesCulledPrimitives: D3D12_TRI_STATE_UNKNOWN, EnhancedBarriersSupported: true.into(), RelaxedFormatCastingSupported: true.into() },
        D3D12_FEATURE_D3D12_OPTIONS13 => *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS13) = D3D12_FEATURE_DATA_D3D12_OPTIONS13 { InvertedViewportHeightFlipsYSupported: true.into(), InvertedViewportDepthFlipsZSupported: true.into(), AlphaBlendFactorSupported: true.into(), ..Default::default() },
        D3D12_FEATURE_D3D12_OPTIONS14 => *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS14) = Default::default(),
        D3D12_FEATURE_D3D12_OPTIONS15 => *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS15) = Default::default(),
        D3D12_FEATURE_D3D12_OPTIONS16 => *dado!(D3D12_FEATURE_DATA_D3D12_OPTIONS16) = D3D12_FEATURE_DATA_D3D12_OPTIONS16 { GPUUploadHeapSupported: sobe_direto().into(), ..Default::default() },
        D3D12_FEATURE_ARCHITECTURE => {
            let a = dado!(D3D12_FEATURE_DATA_ARCHITECTURE);
            *a = D3D12_FEATURE_DATA_ARCHITECTURE { NodeIndex: a.NodeIndex, UMA: p.integrada.into(), CacheCoherentUMA: p.integrada.into(), ..Default::default() };
        }
        D3D12_FEATURE_ARCHITECTURE1 => {
            let a = dado!(D3D12_FEATURE_DATA_ARCHITECTURE1);
            *a = D3D12_FEATURE_DATA_ARCHITECTURE1 { NodeIndex: a.NodeIndex, UMA: p.integrada.into(), CacheCoherentUMA: p.integrada.into(), ..Default::default() };
        }
        D3D12_FEATURE_FEATURE_LEVELS => {
            let l = dado!(D3D12_FEATURE_DATA_FEATURE_LEVELS);
            // SAFETY: a lista do jogo.
            let pedidos = if l.pFeatureLevelsRequested.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(l.pFeatureLevelsRequested, l.NumFeatureLevels as usize) } };
            l.MaxSupportedFeatureLevel = pedidos.iter().copied().filter(|x| x.0 <= D3D_FEATURE_LEVEL_12_1.0).max_by_key(|x| x.0).ok_or(windows::core::Error::from(E_INVALIDARG))?;
        }
        D3D12_FEATURE_FORMAT_SUPPORT => {
            let x = dado!(D3D12_FEATURE_DATA_FORMAT_SUPPORT);
            (x.Support1, x.Support2) = Default::default();
            // Sem formato: um buffer cru ou estruturado.
            let (a, b) = if x.Format.0 == 0 { (D3D12_FORMAT_SUPPORT1_BUFFER.0, 0) } else { do_formato(x.Format.0 as u32).ok_or_else(|| erro("formato sem suporte"))? };
            (x.Support1, x.Support2) = (D3D12_FORMAT_SUPPORT1(a), D3D12_FORMAT_SUPPORT2(b));
        }
        D3D12_FEATURE_FORMAT_INFO => {
            let x = dado!(D3D12_FEATURE_DATA_FORMAT_INFO);
            if x.Format.0 != 0 && formato(x.Format.0 as u32, false).is_none() {
                return Err(E_INVALIDARG.into());
            }
            x.PlaneCount = planos(x.Format.0 as u32) as u8;
        }
        D3D12_FEATURE_MULTISAMPLE_QUALITY_LEVELS => {
            let x = dado!(D3D12_FEATURE_DATA_MULTISAMPLE_QUALITY_LEVELS);
            let ha = x.SampleCount == 1 || (x.SampleCount.is_power_of_two() && p.amostras.contains(vk::SampleCountFlags::from_raw(x.SampleCount)));
            x.NumQualityLevels = u32::from(ha && formato(x.Format.0 as u32, false).is_some());
        }
        D3D12_FEATURE_SHADER_MODEL => {
            let x = dado!(D3D12_FEATURE_DATA_SHADER_MODEL);
            x.HighestShaderModel = D3D_SHADER_MODEL(x.HighestShaderModel.0.min(D3D_SHADER_MODEL_6_6.0));
        }
        D3D12_FEATURE_ROOT_SIGNATURE => {
            let x = dado!(D3D12_FEATURE_DATA_ROOT_SIGNATURE);
            x.HighestVersion = D3D_ROOT_SIGNATURE_VERSION(x.HighestVersion.0.min(D3D_ROOT_SIGNATURE_VERSION_1_1.0));
        }
        D3D12_FEATURE_GPU_VIRTUAL_ADDRESS_SUPPORT => *dado!(D3D12_FEATURE_DATA_GPU_VIRTUAL_ADDRESS_SUPPORT) = D3D12_FEATURE_DATA_GPU_VIRTUAL_ADDRESS_SUPPORT { MaxGPUVirtualAddressBitsPerResource: 40, MaxGPUVirtualAddressBitsPerProcess: 40 },
        D3D12_FEATURE_SHADER_CACHE => dado!(D3D12_FEATURE_DATA_SHADER_CACHE).SupportFlags = D3D12_SHADER_CACHE_SUPPORT_SINGLE_PSO,
        D3D12_FEATURE_COMMAND_QUEUE_PRIORITY => dado!(D3D12_FEATURE_DATA_COMMAND_QUEUE_PRIORITY).PriorityForTypeIsSupported = false.into(),
        D3D12_FEATURE_EXISTING_HEAPS => dado!(D3D12_FEATURE_DATA_EXISTING_HEAPS).Supported = false.into(),
        _ => return Err(E_INVALIDARG.into()),
    }
    Ok(())
}
