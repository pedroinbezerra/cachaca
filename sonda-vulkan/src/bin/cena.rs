//! A mesma cena por D3D12, por Vulkan e misturando os dois na mesma lista.
#[cfg(windows)]
#[path = "../conversor.rs"]
mod conversor;

#[cfg(not(windows))]
fn main() {}
#[cfg(windows)]
fn main() {
    unsafe { win::rodar() }
}

#[cfg(windows)]
mod win {
    use super::conversor::converte;
    use ash::vk::{self, Handle};
    use std::ffi::c_void;
    use windows::Win32::Graphics::{Direct3D::*, Direct3D12::*, Dxgi::Common::*};
    use windows::core::{GUID, HRESULT, IUnknown, Interface};

    const INTEROP1: GUID = GUID::from_u128(0x902d8115_59eb_4406_9518_fe00f991ee65);
    const LADO: u32 = 256;
    const VS: &[u8] = include_bytes!("../../shaders/cena_vs.dxil");
    const PS: &[u8] = include_bytes!("../../shaders/cena_ps.dxil");
    unsafe fn metodo(o: *mut c_void, s: usize) -> *const c_void {
        unsafe { *(*(o as *const *const *const c_void)).add(s) }
    }
    unsafe fn recurso(d: &ID3D12Device, tipo: D3D12_HEAP_TYPE, desc: &D3D12_RESOURCE_DESC, st: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        unsafe {
            let mut r = None;
            d.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: tipo, ..Default::default() }, D3D12_HEAP_FLAG_NONE, desc, st, None, &mut r).unwrap();
            r.unwrap()
        }
    }
    fn buf(n: u64) -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: n, Height: 1, DepthOrArraySize: 1, MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ..Default::default()
        }
    }

    pub unsafe fn rodar() {
        unsafe {
            let mut d: Option<ID3D12Device> = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut d).unwrap();
            let d = d.unwrap();
            let q: ID3D12CommandQueue = d.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
            let fence: ID3D12Fence = d.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let up = recurso(&d, D3D12_HEAP_TYPE_UPLOAD, &buf(65536), D3D12_RESOURCE_STATE_GENERIC_READ);
            let mut p = std::ptr::null_mut();
            up.Map(0, None, Some(&mut p)).unwrap();
            p.cast::<[f32; 12]>().write([-1., -1., 1., -1., -1., 1., -1., 1., 1., -1., 1., 1.]);
            p.byte_add(256).cast::<[f32; 16]>().write([1., 0.2, 0.1, 1., 0.1, 1., 0.3, 1., 0.2, 0.3, 1., 1., 1., 1., 0.2, 1.]);
            let va = up.GetGPUVirtualAddress();
            let root: ID3D12RootSignature = d.CreateRootSignature(0, VS).unwrap();
            let code = |c: &'static [u8]| D3D12_SHADER_BYTECODE { pShaderBytecode: c.as_ptr().cast(), BytecodeLength: c.len() };
            let mut pd = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root), VS: code(VS), PS: code(PS), SampleMask: u32::MAX,
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE, NumRenderTargets: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, ..Default::default()
            };
            pd.RTVFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
            pd.BlendState.RenderTarget[0].RenderTargetWriteMask = 15;
            pd.RasterizerState.FillMode = D3D12_FILL_MODE_SOLID;
            pd.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
            let pso: ID3D12PipelineState = d.CreateGraphicsPipelineState(&pd).unwrap();

            let unk: IUnknown = d.cast().unwrap();
            let mut it = std::ptr::null_mut();
            unk.query(&INTEROP1, &mut it).unwrap();
            let handles: extern "system" fn(*mut c_void, *mut u64, *mut u64, *mut u64) -> HRESULT = std::mem::transmute(metodo(it, 7));
            let layout_de: extern "system" fn(*mut c_void, *mut c_void, i32, *mut i32) = std::mem::transmute(metodo(it, 9));
            let info: extern "system" fn(*mut c_void, *mut c_void, *mut u64, *mut u64, *mut i32) -> HRESULT = std::mem::transmute(metodo(it, 13));
            let begin: extern "system" fn(*mut c_void, *mut c_void, *mut u64) -> HRESULT = std::mem::transmute(metodo(it, 16));
            let end: extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = std::mem::transmute(metodo(it, 17));
            let (mut vi, mut vp, mut vd) = (0, 0, 0);
            handles(it, &mut vi, &mut vp, &mut vd).unwrap();
            let entry = ash::Entry::load().unwrap();
            let inst = ash::Instance::load(entry.static_fn(), vk::Instance::from_raw(vi));
            let dev = ash::Device::load(inst.fp_v1_0(), vk::Device::from_raw(vd));

            let raizes = [('t', 0, 1), ('b', 1, 1)];
            let modulo = |c: &[u8]| {
                let s = converte(c, &raizes, 8).expect("convertido");
                dev.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&s), None).unwrap()
            };
            let (mv, mp) = (modulo(VS), modulo(PS));
            let todos = vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT;
            let pr = [vk::PushConstantRange::default().stage_flags(todos).size(48)];
            let lay = dev.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&pr), None).unwrap();
            let st = [
                vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(mv).name(c"main"),
                vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(mp).name(c"main"),
            ];
            let vin = vk::PipelineVertexInputStateCreateInfo::default();
            let ia = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
            let vps = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
            let ms = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let rs = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.0);
            let ba = [vk::PipelineColorBlendAttachmentState::default().color_write_mask(vk::ColorComponentFlags::RGBA)];
            let bl = vk::PipelineColorBlendStateCreateInfo::default().attachments(&ba);
            let ds = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
            let dy = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&ds);
            let fm = [vk::Format::R8G8B8A8_UNORM];
            let mut alvo = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&fm);
            let ci = vk::GraphicsPipelineCreateInfo::default().stages(&st).vertex_input_state(&vin).input_assembly_state(&ia)
                .viewport_state(&vps).multisample_state(&ms).rasterization_state(&rs).color_blend_state(&bl).dynamic_state(&dy)
                .layout(lay).push_next(&mut alvo);
            let vpso = dev.create_graphics_pipelines(vk::PipelineCache::null(), &[ci], None).unwrap()[0];

            let mut td = buf(u64::from(LADO));
            td.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D;
            td.Height = LADO;
            td.Layout = D3D12_TEXTURE_LAYOUT_UNKNOWN;
            td.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
            td.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
            let rtvs: ID3D12DescriptorHeap = d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default() }).unwrap();
            let rtv = rtvs.GetCPUDescriptorHandleForHeapStart();
            let mut marca = 0;
            let mut cena = |quem: fn(u32) -> bool| -> Vec<u8> {
                let rt = recurso(&d, D3D12_HEAP_TYPE_DEFAULT, &td, D3D12_RESOURCE_STATE_RENDER_TARGET);
                let volta = recurso(&d, D3D12_HEAP_TYPE_READBACK, &buf(u64::from(LADO * LADO * 4)), D3D12_RESOURCE_STATE_COPY_DEST);
                d.CreateRenderTargetView(&rt, None, rtv);
                let (mut img, mut o, mut f, mut l) = (0, 0, 0, 0);
                info(it, rt.as_raw(), &mut img, &mut o, &mut f).unwrap();
                layout_de(it, rt.as_raw(), D3D12_RESOURCE_STATE_RENDER_TARGET.0, &mut l);
                let view = dev.create_image_view(&vk::ImageViewCreateInfo::default().image(vk::Image::from_raw(img)).view_type(vk::ImageViewType::TYPE_2D)
                    .format(fm[0]).subresource_range(vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 }), None).unwrap();
                let al: ID3D12CommandAllocator = d.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
                let c: ID3D12GraphicsCommandList = d.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &al, None).unwrap();
                c.ClearRenderTargetView(rtv, &[0.1, 0.1, 0.15, 1.0], None);
                c.OMSetRenderTargets(1, Some(&rtv), false, None);
                c.SetGraphicsRootSignature(&root);
                c.SetPipelineState(&pso);
                c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                c.RSSetViewports(&[D3D12_VIEWPORT { Width: LADO as f32, Height: LADO as f32, MaxDepth: 1.0, ..Default::default() }]);
                c.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 0, top: 0, right: LADO as i32, bottom: LADO as i32 }]);
                c.SetGraphicsRootShaderResourceView(1, va);
                c.SetGraphicsRootConstantBufferView(2, va + 256);
                for i in 0..40u32 {
                    let a = i as f32 * 0.7;
                    let k: [u32; 8] = [(a.cos() * i as f32 / 50.).to_bits(), (a.sin() * i as f32 / 50.).to_bits(), 0.22f32.to_bits(), 0.22f32.to_bits(), i, 1 + i % 5, 0, 0];
                    if !quem(i) {
                        c.SetGraphicsRoot32BitConstants(0, 8, k.as_ptr().cast(), 0);
                        c.DrawInstanced(6, 1, 0, 0);
                        continue;
                    }
                    let mut cb = 0;
                    begin(it, c.as_raw(), &mut cb).unwrap();
                    let cb = vk::CommandBuffer::from_raw(cb);
                    let barreira = [vk::MemoryBarrier::default().src_access_mask(vk::AccessFlags::MEMORY_WRITE).dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)];
                    let tudo = vk::PipelineStageFlags::ALL_COMMANDS;
                    dev.cmd_pipeline_barrier(cb, tudo, tudo, vk::DependencyFlags::empty(), &barreira, &[], &[]);
                    let at = [vk::RenderingAttachmentInfo::default().image_view(view).image_layout(vk::ImageLayout::from_raw(l)).load_op(vk::AttachmentLoadOp::LOAD).store_op(vk::AttachmentStoreOp::STORE)];
                    let area = vk::Rect2D { offset: vk::Offset2D::default(), extent: vk::Extent2D { width: LADO, height: LADO } };
                    dev.cmd_begin_rendering(cb, &vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&at));
                    dev.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, vpso);
                    // O y do D3D12 aponta para cima.
                    dev.cmd_set_viewport(cb, 0, &[vk::Viewport { x: 0., y: LADO as f32, width: LADO as f32, height: -(LADO as f32), min_depth: 0., max_depth: 1. }]);
                    dev.cmd_set_scissor(cb, 0, &[area]);
                    let mut b = [0u8; 48];
                    b[..8].copy_from_slice(&va.to_le_bytes());
                    b[8..16].copy_from_slice(&(va + 256).to_le_bytes());
                    for (n, w) in k.iter().enumerate() {
                        b[16 + n * 4..20 + n * 4].copy_from_slice(&w.to_le_bytes());
                    }
                    dev.cmd_push_constants(cb, lay, todos, 0, &b);
                    dev.cmd_draw(cb, 6, 1, 0, 0);
                    dev.cmd_end_rendering(cb);
                    dev.cmd_pipeline_barrier(cb, tudo, tudo, vk::DependencyFlags::empty(), &barreira, &[], &[]);
                    end(it, c.as_raw()).unwrap();
                }
                let mut t = D3D12_RESOURCE_BARRIER::default();
                t.Anonymous.Transition = std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    pResource: std::mem::transmute_copy(&rt), Subresource: 0, StateBefore: D3D12_RESOURCE_STATE_RENDER_TARGET, StateAfter: D3D12_RESOURCE_STATE_COPY_SOURCE,
                });
                c.ResourceBarrier(&[t]);
                let para = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&volta), Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: td.Format, Width: LADO, Height: LADO, Depth: 1, RowPitch: LADO * 4 } } },
                };
                let de = D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&rt), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 } };
                c.CopyTextureRegion(&para, 0, 0, 0, &de, None);
                c.Close().unwrap();
                q.ExecuteCommandLists(&[Some(c.cast().unwrap())]);
                marca += 1;
                q.Signal(&fence, marca).unwrap();
                while fence.GetCompletedValue() < marca {
                    d.GetDeviceRemovedReason().unwrap();
                    std::thread::yield_now();
                }
                dev.destroy_image_view(view, None);
                let mut p = std::ptr::null_mut();
                volta.Map(0, None, Some(&mut p)).unwrap();
                std::slice::from_raw_parts(p.cast::<u8>(), (LADO * LADO * 4) as usize).to_vec()
            };
            let a = cena(|_| false);
            let compara = |nome: &str, b: &[u8]| {
                let dif = a.iter().zip(b).filter(|(x, y)| x != y).count();
                let maior = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
                println!("{nome}: {dif} bytes diferentes de {}, maior diferenca {maior}", a.len());
            };
            compara("D3D12 de novo", &cena(|_| false));
            compara("so Vulkan", &cena(|_| true));
            compara("alternando a cada desenho", &cena(|i| i % 2 == 1));
            println!("cena: {} cores distintas", a.chunks(4).collect::<std::collections::HashSet<_>>().len());
            let mut ppm = format!("P6 {LADO} {LADO} 255\n").into_bytes();
            ppm.extend(a.chunks(4).flat_map(|c| &c[..3]));
            std::fs::write("cena.ppm", ppm).unwrap();
        }
    }
}
