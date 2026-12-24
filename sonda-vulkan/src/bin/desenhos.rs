//! Custo de gravar 6 mil desenhos: D3D12 (vkd3d-proton) x Vulkan com ponteiros,
//! no mesmo dispositivo. Por desenho: 6 endereços, 2 tabelas, 16 constantes.
#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    unsafe { win::rodar() }
}

#[cfg(windows)]
mod win {
    use ash::vk::{self, Handle};
    use std::ffi::c_void;
    use std::time::Instant;
    use windows::Win32::Graphics::{Direct3D::*, Direct3D12::*, Dxgi::Common::*};
    use windows::core::{GUID, HRESULT, IUnknown, Interface};

    const INTEROP: GUID = GUID::from_u128(0x39da4e09_bd1c_4198_9fae_86bbe3be41fd);
    const N: usize = 6000;
    const RODADAS: usize = 120;
    const ENTRADAS: u32 = 9;

    unsafe fn metodo(obj: *mut c_void, slot: usize) -> *const c_void {
        unsafe { *(*(obj as *const *const *const c_void)).add(slot) }
    }

    unsafe fn buffer(d: &ID3D12Device, tam: u64) -> (ID3D12Resource, u64, *mut u8) {
        unsafe {
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: tam,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let mut r: Option<ID3D12Resource> = None;
            d.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_GENERIC_READ, None, &mut r).unwrap();
            let r = r.unwrap();
            let mut p = std::ptr::null_mut();
            r.Map(0, None, Some(&mut p)).unwrap();
            let va = r.GetGPUVirtualAddress();
            (r, va, p as *mut u8)
        }
    }

    fn mostra(nome: &str, mut v: Vec<f64>) -> f64 {
        v.sort_by(f64::total_cmp);
        let (a, m, b) = (v[v.len() / 10], v[v.len() / 2], v[v.len() * 9 / 10]);
        println!("{nome:<44} {m:6.3} ms [{a:.3}; {b:.3}]  {:5.0} ns por desenho", m * 1e6 / N as f64);
        m
    }

    pub unsafe fn rodar() {
        unsafe {
            let mut d: Option<ID3D12Device> = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut d).unwrap();
            let d = d.unwrap();
            let q: ID3D12CommandQueue = d.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
            let fence: ID3D12Fence = d.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let (dados, va, _) = buffer(&d, 1 << 20);
            let (_t, tab_va, tab) = buffer(&d, 1 << 20);
            for i in 0..(1usize << 17) {
                *(tab as *mut u64).add(i) = va + (i as u64 % 1000) * 256;
            }
            // D3D12
            let codigo: &[u8] = include_bytes!("../../shaders/desenho.dxil");
            let root: ID3D12RootSignature = d.CreateRootSignature(0, codigo).unwrap();
            let pso = |cull| {
                let mut p = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    VS: D3D12_SHADER_BYTECODE { pShaderBytecode: codigo.as_ptr().cast(), BytecodeLength: codigo.len() },
                    SampleMask: u32::MAX,
                    PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    ..Default::default()
                };
                p.RasterizerState.FillMode = D3D12_FILL_MODE_SOLID;
                p.RasterizerState.CullMode = cull;
                d.CreateGraphicsPipelineState::<ID3D12PipelineState>(&p).unwrap()
            };
            let psos = [pso(D3D12_CULL_MODE_NONE), pso(D3D12_CULL_MODE_BACK)];
            let heap = |n, flags| -> ID3D12DescriptorHeap {
                d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: n, Flags: flags, NodeMask: 0 }).unwrap()
            };
            let fonte = heap(4096, D3D12_DESCRIPTOR_HEAP_FLAG_NONE);
            let visivel = heap((N * 32) as u32, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE);
            let passo = d.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            let (de, para) = (fonte.GetCPUDescriptorHandleForHeapStart().ptr, visivel.GetCPUDescriptorHandleForHeapStart().ptr);
            let na_placa = visivel.GetGPUDescriptorHandleForHeapStart().ptr;
            let vista = |i: usize| D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_SRV { FirstElement: (i as u64 % 1000) * 64, NumElements: 64, StructureByteStride: 0, Flags: D3D12_BUFFER_SRV_FLAG_RAW },
                },
            };
            for i in 0..4096 {
                d.CreateShaderResourceView(&dados, Some(&vista(i)), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: de + i * passo as usize });
            }
            for i in 0..N * 32 {
                d.CreateShaderResourceView(&dados, Some(&vista(i)), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: para + i * passo as usize });
            }
            let al: ID3D12CommandAllocator = d.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let l: ID3D12GraphicsCommandList = d.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &al, None).unwrap();
            l.Close().unwrap();
            let mut marca = 0u64;
            let mut grava = |tabelas: bool| {
                al.Reset().unwrap();
                l.Reset(&al, None).unwrap();
                let t = Instant::now();
                l.SetDescriptorHeaps(&[Some(visivel.clone())]);
                l.SetGraphicsRootSignature(&root);
                l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                l.RSSetViewports(&[D3D12_VIEWPORT { Width: 64.0, Height: 64.0, MaxDepth: 1.0, ..Default::default() }]);
                l.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 0, top: 0, right: 64, bottom: 64 }]);
                for i in 0..N {
                    if i % 4 == 0 {
                        l.SetPipelineState(&psos[i / 4 % 2]);
                    }
                    let c = [i as u32; 16];
                    l.SetGraphicsRoot32BitConstants(0, 16, c.as_ptr().cast(), 0);
                    for r in 0..6 {
                        l.SetGraphicsRootShaderResourceView(1 + r, va + ((i as u64 + u64::from(r)) % 1000) * 256);
                    }
                    for k in 0..2 {
                        let base = i * 32 + k * 16;
                        if tabelas {
                            for e in 0..ENTRADAS as usize {
                                d.CopyDescriptorsSimple(
                                    1,
                                    D3D12_CPU_DESCRIPTOR_HANDLE { ptr: para + (base + e) * passo as usize },
                                    D3D12_CPU_DESCRIPTOR_HANDLE { ptr: de + ((i * 7 + e * 13) % 4096) * passo as usize },
                                    D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                                );
                            }
                        }
                        l.SetGraphicsRootDescriptorTable(7 + k as u32, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: na_placa + base as u64 * u64::from(passo) });
                    }
                    l.DrawInstanced(3, 1, 0, 0);
                }
                l.Close().unwrap();
                let ms = t.elapsed().as_secs_f64() * 1e3;
                q.ExecuteCommandLists(&[Some(l.cast().unwrap())]);
                marca += 1;
                q.Signal(&fence, marca).unwrap();
                while fence.GetCompletedValue() < marca {
                    std::thread::yield_now();
                }
                ms
            };

            // Vulkan, no mesmo dispositivo
            let unk: IUnknown = d.cast().unwrap();
            let mut it = std::ptr::null_mut();
            unk.query(&INTEROP, &mut it).unwrap();
            let handles: extern "system" fn(*mut c_void, *mut u64, *mut u64, *mut u64) -> HRESULT = std::mem::transmute(metodo(it, 7));
            let (mut vi, mut vp, mut vd) = (0, 0, 0);
            handles(it, &mut vi, &mut vp, &mut vd).unwrap();
            let qinfo: extern "system" fn(*mut c_void, *mut c_void, *mut u64, *mut u32) -> HRESULT = std::mem::transmute(metodo(it, 8));
            let (mut vq, mut fam) = (0, 0);
            qinfo(it, q.as_raw(), &mut vq, &mut fam).unwrap();
            let entry = ash::Entry::load().unwrap();
            let inst = ash::Instance::load(entry.static_fn(), vk::Instance::from_raw(vi));
            let dev = ash::Device::load(inst.fp_v1_0(), vk::Device::from_raw(vd));
            let words: Vec<u32> = include_bytes!("../../shaders/desenho.spv").chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            let m = dev.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None).unwrap();
            let pr = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::VERTEX).size(128)];
            let lay = dev.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&pr), None).unwrap();
            let st = [vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(m).name(c"main")];
            let (vin, ia, vps, ms) = (
                vk::PipelineVertexInputStateCreateInfo::default(),
                vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST),
                vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1),
                vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1),
            );
            let din = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
            let din = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&din);
            let vpso = |cull| {
                let rs = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0).cull_mode(cull);
                let mut alvo = vk::PipelineRenderingCreateInfo::default();
                let ci = vk::GraphicsPipelineCreateInfo::default()
                    .stages(&st).vertex_input_state(&vin).input_assembly_state(&ia).viewport_state(&vps)
                    .multisample_state(&ms).rasterization_state(&rs).dynamic_state(&din).layout(lay).push_next(&mut alvo);
                dev.create_graphics_pipelines(vk::PipelineCache::null(), &[ci], None).unwrap()[0]
            };
            let vpsos = [vpso(vk::CullModeFlags::NONE), vpso(vk::CullModeFlags::BACK)];
            let pool = dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(fam), None).unwrap();
            let cmd = dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
            let vf = dev.create_fence(&vk::FenceCreateInfo::default(), None).unwrap();
            let vulkan = || {
                dev.reset_command_pool(pool, vk::CommandPoolResetFlags::empty()).unwrap();
                let t = Instant::now();
                dev.begin_command_buffer(cmd, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).unwrap();
                let area = vk::Rect2D { offset: vk::Offset2D::default(), extent: vk::Extent2D { width: 64, height: 64 } };
                dev.cmd_begin_rendering(cmd, &vk::RenderingInfo::default().render_area(area).layer_count(1));
                dev.cmd_set_viewport(cmd, 0, &[vk::Viewport { width: 64.0, height: 64.0, max_depth: 1.0, ..Default::default() }]);
                dev.cmd_set_scissor(cmd, 0, &[area]);
                for i in 0..N {
                    if i % 4 == 0 {
                        dev.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, vpsos[i / 4 % 2]);
                    }
                    let mut p = [0u64; 16];
                    p[..8].fill(i as u64 | (i as u64) << 32);
                    for r in 0..6 {
                        p[8 + r] = va + ((i + r) as u64 % 1000) * 256;
                    }
                    // As tabelas já estão na memória, como o console deixa: só o endereço.
                    p[14] = tab_va + (i as u64 * 16 % 100_000) * 8;
                    p[15] = tab_va + (i as u64 * 16 % 90_000) * 8;
                    let bytes = std::slice::from_raw_parts(p.as_ptr().cast::<u8>(), 128);
                    dev.cmd_push_constants(cmd, lay, vk::ShaderStageFlags::VERTEX, 0, bytes);
                    dev.cmd_draw(cmd, 3, 1, 0, 0);
                }
                dev.cmd_end_rendering(cmd);
                dev.end_command_buffer(cmd).unwrap();
                let ms = t.elapsed().as_secs_f64() * 1e3;
                dev.queue_submit(vk::Queue::from_raw(vq), &[vk::SubmitInfo::default().command_buffers(&[cmd])], vf).unwrap();
                dev.wait_for_fences(&[vf], true, 2_000_000_000).unwrap();
                dev.reset_fences(&[vf]).unwrap();
                ms
            };
            let mut v = [Vec::new(), Vec::new(), Vec::new()];
            for i in 0..RODADAS + 20 {
                let r = [grava(false), grava(true), vulkan()];
                if i >= 20 {
                    for (v, r) in v.iter_mut().zip(r) {
                        v.push(r);
                    }
                }
            }
            d.GetDeviceRemovedReason().unwrap();
            let [a, b, c] = v;
            let a = mostra("D3D12, tabelas ja prontas", a);
            let b = mostra("D3D12, copiando 2 x 9 descritores", b);
            let c = mostra("Vulkan, ponteiros", c);
            println!("economia por quadro, somando todas as threads: {:.2} ms sem as copias, {:.2} ms com elas", a - c, b - c);
        }
    }
}
