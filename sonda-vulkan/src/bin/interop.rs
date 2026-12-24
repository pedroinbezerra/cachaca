//! Sonda de convivência: um dispositivo D3D12 (vkd3d-proton) e Vulkan direto
//! no MESMO VkDevice. Se funciona, dá para migrar o vodka um passe por vez.

#[cfg(not(windows))]
fn main() {
    eprintln!("só roda dentro do Proton");
}

#[cfg(windows)]
fn main() {
    unsafe { win::rodar() }
}

#[cfg(windows)]
mod win {
    use ash::vk::{self, Handle};
    use std::ffi::{CStr, c_char, c_void};
    use windows::Win32::Graphics::{Direct3D::*, Direct3D12::*, Dxgi::Common::*};
    use windows::core::{GUID, HRESULT, IUnknown, Interface};

    const INTEROP: GUID = GUID::from_u128(0x39da4e09_bd1c_4198_9fae_86bbe3be41fd);
    const INTEROP1: GUID = GUID::from_u128(0x902d8115_59eb_4406_9518_fe00f991ee65);
    const SPV: &[u8] = include_bytes!("../../shaders/ponteiro.spv");

    /// Endereço do método `slot` da vtable do objeto.
    unsafe fn metodo(obj: *mut c_void, slot: usize) -> *const c_void {
        unsafe { *(*(obj as *const *const *const c_void)).add(slot) }
    }

    /// Buffer D3D12 visível pela CPU e gravável pela GPU: (recurso, endereço de GPU, ponteiro).
    unsafe fn buffer(d: &ID3D12Device, tam: u64) -> (ID3D12Resource, u64, *mut u8) {
        unsafe {
            let heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_CUSTOM,
                CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
                MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
                ..Default::default()
            };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: tam,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                ..Default::default()
            };
            let mut r: Option<ID3D12Resource> = None;
            d.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut r).unwrap();
            let r = r.unwrap();
            let mut p = std::ptr::null_mut();
            r.Map(0, None, Some(&mut p)).unwrap();
            let va = r.GetGPUVirtualAddress();
            (r, va, p as *mut u8)
        }
    }

    pub unsafe fn rodar() {
        unsafe {
            let mut d: Option<ID3D12Device> = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut d).unwrap();
            let d = d.unwrap();
            let unk: IUnknown = d.cast().unwrap();
            let mut it = std::ptr::null_mut();
            let hr = unk.query(&INTEROP, &mut it);
            println!("1. Interface de interop: {hr:?}");
            if it.is_null() {
                return;
            }
            let mut it1 = std::ptr::null_mut();
            println!("   versao 1 (gravar Vulkan dentro de uma lista D3D12): {:?}", unk.query(&INTEROP1, &mut it1));

            let exts: extern "system" fn(*mut c_void, *mut u32, *mut *const c_char) -> HRESULT = std::mem::transmute(metodo(it, 5));
            let mut n = 0;
            println!("2. Extensoes ligadas no dispositivo do vkd3d-proton: {:?}", exts(it, &mut n, std::ptr::null_mut()));
            let mut nomes = vec![std::ptr::null(); n as usize];
            let _ = exts(it, &mut n, nomes.as_mut_ptr());
            let nomes: Vec<String> = nomes.iter().map(|p| CStr::from_ptr(*p).to_string_lossy().into_owned()).collect();
            for e in ["VK_EXT_descriptor_buffer", "VK_EXT_descriptor_heap", "VK_EXT_external_memory_host", "VK_EXT_memory_decompression", "VK_EXT_mesh_shader", "VK_KHR_ray_query"] {
                println!("   {e}: {}", if nomes.iter().any(|x| x == e) { "ligada" } else { "desligada" });
            }

            let handles: extern "system" fn(*mut c_void, *mut u64, *mut u64, *mut u64) -> HRESULT = std::mem::transmute(metodo(it, 7));
            let (mut vi, mut vp, mut vd) = (0, 0, 0);
            handles(it, &mut vi, &mut vp, &mut vd).unwrap();
            let entry = ash::Entry::load().unwrap();
            let inst = ash::Instance::load(entry.static_fn(), vk::Instance::from_raw(vi));
            let dev = ash::Device::load(inst.fp_v1_0(), vk::Device::from_raw(vd));
            let props = inst.get_physical_device_properties(vk::PhysicalDevice::from_raw(vp));
            println!("3. Mesmo VkDevice obtido: {}", CStr::from_ptr(props.device_name.as_ptr()).to_string_lossy());

            let q: ID3D12CommandQueue = d.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
            let qinfo: extern "system" fn(*mut c_void, *mut c_void, *mut u64, *mut u32) -> HRESULT = std::mem::transmute(metodo(it, 8));
            let (mut vq, mut fam) = (0, 0);
            qinfo(it, q.as_raw(), &mut vq, &mut fam).unwrap();
            let vq = vk::Queue::from_raw(vq);

            // Memória criada pelo D3D12; endereços do D3D12 usados como ponteiros no Vulkan.
            let (_a, dados_va, dados) = buffer(&d, 1 << 20);
            let (_b, tab_va, tab) = buffer(&d, 1 << 16);
            let (_c, out_va, out) = buffer(&d, 1 << 16);
            for i in 0..64usize {
                *(dados.add(i * 4096) as *mut u32) = 0xD312_0000 | i as u32;
                *(tab as *mut u64).add(i) = (i * 4096) as u64;
            }
            let words: Vec<u32> = SPV.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            let m = dev.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None).unwrap();
            let pr = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::COMPUTE).size(28)];
            let l = dev.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&pr), None).unwrap();
            let st = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(m).name(c"main");
            let p = dev.create_compute_pipelines(vk::PipelineCache::null(), &[vk::ComputePipelineCreateInfo::default().stage(st).layout(l)], None).unwrap()[0];
            let pool = dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(fam), None).unwrap();
            let cmd = dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
            let mut push = Vec::new();
            for v in [dados_va, tab_va, out_va] {
                push.extend_from_slice(&v.to_le_bytes());
            }
            push.extend_from_slice(&64u32.to_le_bytes());
            dev.begin_command_buffer(cmd, &vk::CommandBufferBeginInfo::default()).unwrap();
            dev.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, p);
            dev.cmd_push_constants(cmd, l, vk::ShaderStageFlags::COMPUTE, 0, &push);
            dev.cmd_dispatch(cmd, 1, 1, 1);
            dev.end_command_buffer(cmd).unwrap();

            let trava: extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = std::mem::transmute(metodo(it, 11));
            let solta: extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = std::mem::transmute(metodo(it, 12));
            trava(it, q.as_raw()).unwrap();
            let cmds = [cmd];
            let r = dev.queue_submit(vq, &[vk::SubmitInfo::default().command_buffers(&cmds)], vk::Fence::null());
            let w = dev.queue_wait_idle(vq);
            solta(it, q.as_raw()).unwrap();
            let certos = (0..64usize).filter(|&i| *(out as *const u32).add(i) == 0xD312_0000 | i as u32).count();
            println!("4. Vulkan lendo e escrevendo memoria do D3D12 por ponteiro, na mesma fila: {certos}/64 ({r:?}, {w:?})");
        }
    }
}
