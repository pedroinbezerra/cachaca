//! As descrições de raios do jogo nas nossas.
use crate::comum::placa;
use larp_vk::{formato::formato, raios::Geometria};
use ash::vk;
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::{DXGI_FORMAT_R16_UINT, DXGI_FORMAT_UNKNOWN}};

/// # Safety
/// Os ponteiros da descrição são válidos.
pub unsafe fn geometrias(i: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS) -> (Vec<Geometria>, u32) {
    let (n, op) = (i.NumDescs, i.Flags.0 as u32);
    // SAFETY: a de quem chama; o tipo e o arranjo escolhem a parte da união.
    unsafe {
        if i.Type == D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL {
            return (vec![Geometria::Instancias { em: i.Anonymous.InstanceDescs, n }], op);
        }
        let g = (0..n as usize).map(|k| {
            let d = if i.DescsLayout == D3D12_ELEMENTS_LAYOUT_ARRAY { i.Anonymous.pGeometryDescs.add(k) } else { *i.Anonymous.ppGeometryDescs.add(k) };
            let d = &*d;
            let (opaca, uma_vez) = (d.Flags.0 & D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE.0 != 0, d.Flags.0 & D3D12_RAYTRACING_GEOMETRY_FLAG_NO_DUPLICATE_ANYHIT_INVOCATION.0 != 0);
            if d.Type != D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES {
                let a = d.Anonymous.AABBs;
                return Geometria::Caixas { em: a.AABBs.StartAddress, passo: a.AABBs.StrideInBytes, n: a.AABBCount as u32, opaca, uma_vez };
            }
            let t = d.Anonymous.Triangles;
            Geometria::Triangulos {
                vertices: t.VertexBuffer.StartAddress, passo: t.VertexBuffer.StrideInBytes, n: t.VertexCount,
                formato: formato(t.VertexFormat.0 as u32, false).unwrap_or(vk::Format::R32G32B32_SFLOAT),
                indices: t.IndexBuffer, ni: t.IndexCount,
                // É o formato que diz se há índices: ao medir, o jogo não precisa dar os endereços.
                tipo: match t.IndexFormat {
                    DXGI_FORMAT_UNKNOWN => vk::IndexType::NONE_KHR,
                    DXGI_FORMAT_R16_UINT => vk::IndexType::UINT16,
                    _ => vk::IndexType::UINT32,
                },
                matriz: t.Transform3x4,
                opaca, uma_vez,
            }
        }).collect();
        (g, op)
    }
}

/// # Safety
/// Como `geometrias`.
pub unsafe fn tamanhos(i: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS) -> D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO {
    // SAFETY: a de quem chama.
    let (g, op) = unsafe { geometrias(i) };
    let t = placa().base.tamanhos(&g, op);
    let c = |n: u64| n.next_multiple_of(256);
    D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO { ResultDataMaxSizeInBytes: c(t.estrutura), ScratchDataSizeInBytes: c(t.rascunho), UpdateScratchDataSizeInBytes: c(t.rascunho_atualizar) }
}
