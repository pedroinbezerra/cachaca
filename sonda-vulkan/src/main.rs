//! Sonda do ponto 1: "Vulkan com ponteiros e descritores em memória".
//!
//! Testa, na GPU desta máquina e em Vulkan nativo, se dá para os ponteiros
//! do jogo valerem direto na memória, sem tabela de tradução e sem cópia:
//!
//! 1. Endereço fixo: a GPU aceita o MESMO endereço que o console usa?
//! 2. Janela esparsa: uma faixa enorme de endereços (como o espaço do console)
//!    em que só as páginas usadas têm memória; endereço = base + deslocamento.
//! 3. Ponteiro no shader: o shader lê a memória só com aritmética de ponteiro.
//! 4. Descritor em memória: o descritor é bytes num buffer comum e aponta
//!    para dentro da janela.
//! 5. Memória do jogo direto na GPU: a GPU lê, por ponteiro, a RAM em que a
//!    CPU escreveu (importada, sem cópia) e a VRAM mapeada na CPU (ReBAR).

use ash::vk;
use std::ffi::CStr;

const PONTEIRO_SPV: &[u8] = include_bytes!("../shaders/ponteiro.spv");
const DESCRITOR_SPV: &[u8] = include_bytes!("../shaders/descritor.spv");

/// Endereços de GPU do próprio jogo (o log do vodka mostrou 0xB_152A_0280).
const ENDERECOS_CONSOLE: [u64; 4] = [0xB_1520_0000, 0xB_0000_0000, 0x10_0000_0000, 0x1_0000_0000];
/// Tamanho da janela esparsa: 64 GB de endereços, quase nada de memória.
const JANELA: u64 = 64 << 30;

struct Gpu {
    /// Mantém a biblioteca do Vulkan carregada enquanto a sonda roda.
    _entry: ash::Entry,
    instance: ash::Instance,
    device: ash::Device,
    phys: vk::PhysicalDevice,
    queue: vk::Queue,
    pool: vk::CommandPool,
    mem_props: vk::PhysicalDeviceMemoryProperties,
    host_import: bool,
    min_host_align: u64,
}

struct Buf {
    address: u64,
    map: *mut u8,
}

fn spv(bytes: &[u8]) -> Vec<u32> {
    bytes.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

fn ok(cond: bool) -> &'static str {
    if cond { "OK" } else { "FALHOU" }
}

impl Gpu {
    fn tipo_memoria(&self, bits: u32, quer: vk::MemoryPropertyFlags) -> Option<u32> {
        (0..self.mem_props.memory_type_count).find(|&i| {
            bits & (1 << i) != 0 && self.mem_props.memory_types[i as usize].property_flags.contains(quer)
        })
    }

    fn endereco(&self, buffer: vk::Buffer) -> u64 {
        unsafe { self.device.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer)) }
    }

    /// Buffer com endereço de GPU e memória visível pela CPU (para dados de teste).
    unsafe fn buffer_cpu(&self, size: u64, usage: vk::BufferUsageFlags) -> Buf {
        unsafe {
            let usage = usage | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS | vk::BufferUsageFlags::STORAGE_BUFFER;
            let buffer = self.device.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage), None).unwrap();
            let req = self.device.get_buffer_memory_requirements(buffer);
            let quer = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let tipo = self.tipo_memoria(req.memory_type_bits, quer).unwrap();
            let mut flags = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
            let info = vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(tipo).push_next(&mut flags);
            let memory = self.device.allocate_memory(&info, None).unwrap();
            self.device.bind_buffer_memory(buffer, memory, 0).unwrap();
            let map = self.device.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()).unwrap() as *mut u8;
            std::ptr::write_bytes(map, 0, size as usize);
            Buf { address: self.endereco(buffer), map }
        }
    }

    unsafe fn executar(&self, gravar: impl FnOnce(vk::CommandBuffer)) {
        unsafe {
            let alloc = vk::CommandBufferAllocateInfo::default().command_pool(self.pool).command_buffer_count(1);
            let cmd = self.device.allocate_command_buffers(&alloc).unwrap()[0];
            let begin = vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            self.device.begin_command_buffer(cmd, &begin).unwrap();
            gravar(cmd);
            self.device.end_command_buffer(cmd).unwrap();
            let cmds = [cmd];
            self.device.queue_submit(self.queue, &[vk::SubmitInfo::default().command_buffers(&cmds)], vk::Fence::null()).unwrap();
            self.device.queue_wait_idle(self.queue).unwrap();
            self.device.free_command_buffers(self.pool, &cmds);
        }
    }
}

unsafe fn iniciar() -> Gpu {
    unsafe {
        let entry = ash::Entry::load().expect("Vulkan não encontrado");
        let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
        let instance = entry.create_instance(&vk::InstanceCreateInfo::default().application_info(&app), None).unwrap();
        let phys = instance
            .enumerate_physical_devices()
            .unwrap()
            .into_iter()
            .max_by_key(|&p| instance.get_physical_device_properties(p).device_type == vk::PhysicalDeviceType::DISCRETE_GPU)
            .unwrap();
        let props = instance.get_physical_device_properties(phys);
        let nome = CStr::from_ptr(props.device_name.as_ptr()).to_string_lossy();
        println!("GPU: {nome}\n");

        let familia = instance
            .get_physical_device_queue_family_properties(phys)
            .iter()
            .position(|f| f.queue_flags.contains(vk::QueueFlags::COMPUTE | vk::QueueFlags::SPARSE_BINDING))
            .expect("nenhuma fila com compute e sparse binding") as u32;

        let exts = instance.enumerate_device_extension_properties(phys).unwrap();
        let tem = |n: &CStr| exts.iter().any(|e| CStr::from_ptr(e.extension_name.as_ptr()) == n);
        let host_import = tem(ash::ext::external_memory_host::NAME);
        let mut nomes = vec![ash::ext::descriptor_buffer::NAME.as_ptr()];
        if host_import {
            nomes.push(ash::ext::external_memory_host::NAME.as_ptr());
        }

        let mut host_props = vk::PhysicalDeviceExternalMemoryHostPropertiesEXT::default();
        let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut host_props);
        instance.get_physical_device_properties2(phys, &mut p2);
        let min_host_align = host_props.min_imported_host_pointer_alignment.max(4096);

        let prioridade = [1.0];
        let filas = [vk::DeviceQueueCreateInfo::default().queue_family_index(familia).queue_priorities(&prioridade)];
        let base = vk::PhysicalDeviceFeatures::default().sparse_binding(true).sparse_residency_buffer(true).shader_int64(true);
        let mut v12 = vk::PhysicalDeviceVulkan12Features::default()
            .buffer_device_address(true)
            .buffer_device_address_capture_replay(true);
        let mut db = vk::PhysicalDeviceDescriptorBufferFeaturesEXT::default().descriptor_buffer(true);
        let info = vk::DeviceCreateInfo::default()
            .queue_create_infos(&filas)
            .enabled_extension_names(&nomes)
            .enabled_features(&base)
            .push_next(&mut v12)
            .push_next(&mut db);
        let device = instance.create_device(phys, &info, None).unwrap();
        let queue = device.get_device_queue(familia, 0);
        let pool_info = vk::CommandPoolCreateInfo::default()
            .queue_family_index(familia)
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
        let pool = device.create_command_pool(&pool_info, None).unwrap();
        let mem_props = instance.get_physical_device_memory_properties(phys);
        Gpu { _entry: entry, instance, device, phys, queue, pool, mem_props, host_import, min_host_align }
    }
}

/// Pipeline de compute; `flags` liga o modo descriptor buffer.
unsafe fn pipeline(
    g: &Gpu,
    code: &[u8],
    sets: &[vk::DescriptorSetLayout],
    push: u32,
    flags: vk::PipelineCreateFlags,
) -> (vk::Pipeline, vk::PipelineLayout) {
    unsafe {
        let words = spv(code);
        let module = g.device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None).unwrap();
        let ranges = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::COMPUTE).size(push)];
        let layout_info = vk::PipelineLayoutCreateInfo::default().set_layouts(sets).push_constant_ranges(&ranges);
        let layout = g.device.create_pipeline_layout(&layout_info, None).unwrap();
        let stage = vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::COMPUTE)
            .module(module)
            .name(c"main");
        let info = vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout).flags(flags);
        let pipe = g.device.create_compute_pipelines(vk::PipelineCache::null(), &[info], None).unwrap()[0];
        (pipe, layout)
    }
}

/// Roda o shader de ponteiro: para cada deslocamento, lê o `u32` em base + deslocamento.
unsafe fn ler_por_ponteiro(g: &Gpu, pipe: (vk::Pipeline, vk::PipelineLayout), base: u64, offs: &[u64]) -> Vec<u32> {
    unsafe {
        let tabela = g.buffer_cpu(8 * offs.len() as u64, vk::BufferUsageFlags::empty());
        let saida = g.buffer_cpu(4 * offs.len() as u64, vk::BufferUsageFlags::empty());
        std::ptr::copy_nonoverlapping(offs.as_ptr() as *const u8, tabela.map, 8 * offs.len());
        let mut push = Vec::with_capacity(28);
        push.extend_from_slice(&base.to_le_bytes());
        push.extend_from_slice(&tabela.address.to_le_bytes());
        push.extend_from_slice(&saida.address.to_le_bytes());
        push.extend_from_slice(&(offs.len() as u32).to_le_bytes());
        g.executar(|cmd| {
            g.device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, pipe.0);
            g.device.cmd_push_constants(cmd, pipe.1, vk::ShaderStageFlags::COMPUTE, 0, &push);
            g.device.cmd_dispatch(cmd, (offs.len() as u32).div_ceil(64), 1, 1);
        });
        std::slice::from_raw_parts(saida.map as *const u32, offs.len()).to_vec()
    }
}

unsafe fn teste_endereco_fixo(g: &Gpu) {
    println!("5. Endereço fixo (a GPU aceita o endereço exato do console?)");
    for &alvo in &ENDERECOS_CONSOLE {
        unsafe {
            let mut cap_buf = vk::BufferOpaqueCaptureAddressCreateInfo::default().opaque_capture_address(alvo);
            let info = vk::BufferCreateInfo::default()
                .size(64 << 20)
                .usage(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS | vk::BufferUsageFlags::STORAGE_BUFFER)
                .flags(vk::BufferCreateFlags::DEVICE_ADDRESS_CAPTURE_REPLAY)
                .push_next(&mut cap_buf);
            let buffer = match g.device.create_buffer(&info, None) {
                Ok(b) => b,
                Err(e) => {
                    println!("   {alvo:#014x}: recusado ao criar o buffer ({e:?})");
                    continue;
                }
            };
            let req = g.device.get_buffer_memory_requirements(buffer);
            let tipo = g.tipo_memoria(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL).unwrap();
            let mut flags = vk::MemoryAllocateFlagsInfo::default()
                .flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS | vk::MemoryAllocateFlags::DEVICE_ADDRESS_CAPTURE_REPLAY);
            let mut cap = vk::MemoryOpaqueCaptureAddressAllocateInfo::default().opaque_capture_address(alvo);
            let alloc = vk::MemoryAllocateInfo::default()
                .allocation_size(req.size)
                .memory_type_index(tipo)
                .push_next(&mut flags)
                .push_next(&mut cap);
            let resultado = match g.device.allocate_memory(&alloc, None) {
                Err(e) => format!("recusado na alocação ({e:?})"),
                Ok(mem) => match g.device.bind_buffer_memory(buffer, mem, 0) {
                    Err(e) => format!("recusado ao ligar ({e:?})"),
                    Ok(()) => {
                        let got = g.endereco(buffer);
                        if got == alvo { "ACEITO: mesmo endereço".into() } else { format!("deu outro endereço: {got:#x}") }
                    }
                },
            };
            println!("   {alvo:#014x}: {resultado}");
        }
    }
}

fn main() {
    unsafe {
        let g = iniciar();
        let ptr = pipeline(&g, PONTEIRO_SPV, &[], 28, vk::PipelineCreateFlags::empty());

        // ---------- 2. janela esparsa ----------
        println!("1. Janela esparsa de {} GB (endereço = base + deslocamento do console)", JANELA >> 30);
        let info = vk::BufferCreateInfo::default()
            .size(JANELA)
            .usage(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS | vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST)
            .flags(vk::BufferCreateFlags::SPARSE_BINDING | vk::BufferCreateFlags::SPARSE_RESIDENCY);
        let janela = g.device.create_buffer(&info, None).unwrap();
        let req = g.device.get_buffer_memory_requirements(janela);
        let pagina = req.alignment;
        let base = g.endereco(janela);
        // Páginas espalhadas em deslocamentos do console, mais 16 seguidas para o descritor.
        let espalhadas: Vec<u64> =
            [0, 0xB_1520_0000 % JANELA, 0x8_0000_0000, JANELA - pagina].iter().map(|o| o / pagina * pagina).collect();
        let seguidas: Vec<u64> = (0..16).map(|i| 0x2_0000_0000 + i * pagina).collect();
        let paginas: Vec<u64> = espalhadas.iter().chain(&seguidas).copied().collect();
        let tipo = g.tipo_memoria(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL).unwrap();
        let mut flags = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        let alloc = vk::MemoryAllocateInfo::default()
            .allocation_size(pagina * paginas.len() as u64)
            .memory_type_index(tipo)
            .push_next(&mut flags);
        let fisica = g.device.allocate_memory(&alloc, None).unwrap();
        let binds: Vec<_> = paginas
            .iter()
            .enumerate()
            .map(|(i, &o)| vk::SparseMemoryBind::default().resource_offset(o).size(pagina).memory(fisica).memory_offset(i as u64 * pagina))
            .collect();
        let buf_binds = [vk::SparseBufferMemoryBindInfo::default().buffer(janela).binds(&binds)];
        g.device.queue_bind_sparse(g.queue, &[vk::BindSparseInfo::default().buffer_binds(&buf_binds)], vk::Fence::null()).unwrap();
        g.device.queue_wait_idle(g.queue).unwrap();
        println!(
            "   base {base:#x}, páginas de {} KB: {} com memória ({} KB) em {} GB de endereços",
            pagina >> 10,
            paginas.len(),
            (pagina * paginas.len() as u64) >> 10,
            JANELA >> 30
        );
        let marca = |o: u64| 0xC000_0000u32 ^ (o >> 16) as u32;
        g.executar(|cmd| {
            for &o in &paginas {
                g.device.cmd_fill_buffer(cmd, janela, o, pagina, marca(o));
            }
        });
        println!("   páginas ligadas e preenchidas: OK");

        // ---------- 3. ponteiro no shader ----------
        println!("\n2. Shader lendo por ponteiro (base + deslocamento, sem descritor)");
        let offs: Vec<u64> = espalhadas.iter().map(|o| o + 0x40).collect();
        let lidos = ler_por_ponteiro(&g, ptr, base, &offs);
        for (o, v) in offs.iter().zip(&lidos) {
            println!("   +{o:#013x} -> {v:#010x} {}", ok(*v == marca(o / pagina * pagina)));
        }

        // ---------- 4. descritor em memória ----------
        println!("\n3. Descritor em memória (VK_EXT_descriptor_buffer) apontando para a janela");
        let dbx = ash::ext::descriptor_buffer::Device::new(&g.instance, &g.device);
        let mut dbp = vk::PhysicalDeviceDescriptorBufferPropertiesEXT::default();
        let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut dbp);
        g.instance.get_physical_device_properties2(g.phys, &mut p2);
        let dsize = dbp.storage_buffer_descriptor_size;
        let bindings = [0, 1].map(|b| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(b)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        });
        let set_info = vk::DescriptorSetLayoutCreateInfo::default()
            .bindings(&bindings)
            .flags(vk::DescriptorSetLayoutCreateFlags::DESCRIPTOR_BUFFER_EXT);
        let set_layout = g.device.create_descriptor_set_layout(&set_info, None).unwrap();
        let desc = pipeline(&g, DESCRITOR_SPV, &[set_layout], 8, vk::PipelineCreateFlags::DESCRIPTOR_BUFFER_EXT);
        let tam = dbx.get_descriptor_set_layout_size(set_layout);
        let descritores = g.buffer_cpu(tam.max(256), vk::BufferUsageFlags::RESOURCE_DESCRIPTOR_BUFFER_EXT);
        let saida = g.buffer_cpu(4 * 16, vk::BufferUsageFlags::empty());
        for (b, addr, range) in [(0, base + seguidas[0], 16 * pagina), (1, saida.address, 64)] {
            let info = vk::DescriptorAddressInfoEXT::default().address(addr).range(range);
            let get = vk::DescriptorGetInfoEXT::default()
                .ty(vk::DescriptorType::STORAGE_BUFFER)
                .data(vk::DescriptorDataEXT { p_storage_buffer: &info });
            let off = dbx.get_descriptor_set_layout_binding_offset(set_layout, b) as usize;
            dbx.get_descriptor(&get, std::slice::from_raw_parts_mut(descritores.map.add(off), dsize));
        }
        println!("   descritor de buffer = {dsize} bytes escritos direto na memória ({tam} bytes o conjunto)");
        let mut push = Vec::new();
        push.extend_from_slice(&((pagina / 4) as u32).to_le_bytes());
        push.extend_from_slice(&16u32.to_le_bytes());
        g.executar(|cmd| {
            let binfo = [vk::DescriptorBufferBindingInfoEXT::default()
                .address(descritores.address)
                .usage(vk::BufferUsageFlags::RESOURCE_DESCRIPTOR_BUFFER_EXT)];
            dbx.cmd_bind_descriptor_buffers(cmd, &binfo);
            dbx.cmd_set_descriptor_buffer_offsets(cmd, vk::PipelineBindPoint::COMPUTE, desc.1, 0, &[0], &[0]);
            g.device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, desc.0);
            g.device.cmd_push_constants(cmd, desc.1, vk::ShaderStageFlags::COMPUTE, 0, &push);
            g.device.cmd_dispatch(cmd, 1, 1, 1);
        });
        let lidos = std::slice::from_raw_parts(saida.map as *const u32, 16);
        let certos = seguidas.iter().zip(lidos).filter(|(o, v)| **v == marca(**o)).count();
        println!("   16 páginas lidas pelo descritor: {certos}/16 {}", ok(certos == 16));

        // ---------- 5. memória do jogo direto na GPU ----------
        println!("\n4. A GPU lendo por ponteiro a memória em que a CPU escreveu (sem cópia)");
        if g.host_import {
            println!("   a) RAM do programa importada: {}", teste_ram_importada(&g, ptr));
        } else {
            println!("   a) RAM do programa importada: extensão external_memory_host ausente");
        }
        println!("   b) VRAM mapeada na CPU (ReBAR): {}", teste_rebar(&g, ptr));

        // Por último: no driver da NVIDIA, a recusa deixa o dispositivo inutilizável.
        println!();
        teste_endereco_fixo(&g);
    }
}

/// RAM comum do programa (como a do jogo), entregue à GPU sem cópia.
unsafe fn teste_ram_importada(g: &Gpu, ptr: (vk::Pipeline, vk::PipelineLayout)) -> String {
    unsafe {
        let ext = ash::ext::external_memory_host::Device::new(&g.instance, &g.device);
        let tam = 16u64 << 20;
        let layout = std::alloc::Layout::from_size_align(tam as usize, g.min_host_align as usize).unwrap();
        let ram = std::alloc::alloc_zeroed(layout);
        let palavras = std::slice::from_raw_parts_mut(ram as *mut u32, (tam / 4) as usize);
        for (i, w) in palavras.iter_mut().enumerate().step_by(4096) {
            *w = 0xA000_0000 | i as u32;
        }
        let mut hp = vk::MemoryHostPointerPropertiesEXT::default();
        let r = (ext.fp().get_memory_host_pointer_properties_ext)(
            g.device.handle(),
            vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT,
            ram as *const _,
            &mut hp,
        );
        if r != vk::Result::SUCCESS {
            return format!("recusado ({r:?})");
        }
        let mut ext_buf =
            vk::ExternalMemoryBufferCreateInfo::default().handle_types(vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT);
        let info = vk::BufferCreateInfo::default()
            .size(tam)
            .usage(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS | vk::BufferUsageFlags::STORAGE_BUFFER)
            .push_next(&mut ext_buf);
        let buffer = g.device.create_buffer(&info, None).unwrap();
        let req = g.device.get_buffer_memory_requirements(buffer);
        let Some(tipo) = g.tipo_memoria(req.memory_type_bits & hp.memory_type_bits, vk::MemoryPropertyFlags::empty()) else {
            return "nenhum tipo de memória aceita a RAM importada".into();
        };
        let mut import = vk::ImportMemoryHostPointerInfoEXT::default()
            .handle_type(vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT)
            .host_pointer(ram as *mut _);
        let mut flags = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        let alloc = vk::MemoryAllocateInfo::default()
            .allocation_size(tam)
            .memory_type_index(tipo)
            .push_next(&mut import)
            .push_next(&mut flags);
        let mem = match g.device.allocate_memory(&alloc, None) {
            Ok(m) => m,
            Err(e) => return format!("importação recusada ({e:?})"),
        };
        g.device.bind_buffer_memory(buffer, mem, 0).unwrap();
        let addr = g.endereco(buffer);
        let offs: Vec<u64> = (0..8).map(|k| k * 4 * 4096 * 64).collect();
        let lidos = ler_por_ponteiro(g, ptr, addr, &offs);
        let certos = offs.iter().zip(&lidos).filter(|(o, v)| **v == 0xA000_0000 | (**o / 4) as u32).count();
        // A CPU muda a RAM; a GPU vê na hora, sem copiar nada.
        palavras[0] = 0xBEEF_0001;
        let depois = ler_por_ponteiro(g, ptr, addr, &[0])[0];
        format!(
            "{certos}/8 lidos {}; a CPU escreveu de novo e a GPU viu {depois:#x} {}",
            ok(certos == 8),
            ok(depois == 0xBEEF_0001)
        )
    }
}

/// VRAM que a CPU enxerga inteira (Resizable BAR): a CPU escreve, a GPU lê por ponteiro.
unsafe fn teste_rebar(g: &Gpu, ptr: (vk::Pipeline, vk::PipelineLayout)) -> String {
    unsafe {
        let f = vk::MemoryPropertyFlags::DEVICE_LOCAL | vk::MemoryPropertyFlags::HOST_VISIBLE;
        let heap_de = |i: u32| g.mem_props.memory_heaps[g.mem_props.memory_types[i as usize].heap_index as usize].size;
        let Some(tipo) = (0..g.mem_props.memory_type_count)
            .find(|&i| g.mem_props.memory_types[i as usize].property_flags.contains(f) && heap_de(i) > (1 << 30))
        else {
            return "sem ReBAR (só 256 MB da VRAM visíveis para a CPU)".into();
        };
        let info = vk::BufferCreateInfo::default()
            .size(16 << 20)
            .usage(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS | vk::BufferUsageFlags::STORAGE_BUFFER);
        let buffer = g.device.create_buffer(&info, None).unwrap();
        let req = g.device.get_buffer_memory_requirements(buffer);
        let mut flags = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        let alloc = vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(tipo).push_next(&mut flags);
        let mem = g.device.allocate_memory(&alloc, None).unwrap();
        g.device.bind_buffer_memory(buffer, mem, 0).unwrap();
        let map = g.device.map_memory(mem, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()).unwrap() as *mut u32;
        *map.add(1024) = 0x5EBA_0001;
        let v = ler_por_ponteiro(g, ptr, g.endereco(buffer), &[4096])[0];
        format!("{} GB visíveis; a CPU escreveu na VRAM e a GPU leu {v:#x} {}", heap_de(tipo) >> 30, ok(v == 0x5EBA_0001))
    }
}
