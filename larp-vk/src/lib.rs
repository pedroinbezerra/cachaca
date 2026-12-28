//! A base do jogo em Vulkan, sem D3D12: um dispositivo nosso, memória com
//! endereço, e as duas tabelas do console (recursos e samplers) como
//! descritores escritos direto na memória da placa.
pub mod dlss;
pub mod formato;
pub mod imagem;
pub mod esparsa;
pub mod fila;
pub mod lista;
pub mod memoria;
pub mod binario;
pub mod entre;
pub mod enxuga;
pub mod falha;
pub mod zstd;
pub mod pipeline;
pub mod raios;
pub mod raiz;
pub mod relogio;
pub mod tela;
#[cfg(windows)]
pub mod shader;

use ash::{ext, khr, vk};
use std::ffi::CStr;

pub type R<T> = Result<T, Box<dyn std::error::Error>>;

/// Os tipos que uma posição da tabela de recursos pode ter.
pub const TIPOS: [vk::DescriptorType; 7] = [
    vk::DescriptorType::SAMPLED_IMAGE,
    vk::DescriptorType::STORAGE_IMAGE,
    vk::DescriptorType::UNIFORM_TEXEL_BUFFER,
    vk::DescriptorType::STORAGE_TEXEL_BUFFER,
    vk::DescriptorType::UNIFORM_BUFFER,
    vk::DescriptorType::STORAGE_BUFFER,
    vk::DescriptorType::ACCELERATION_STRUCTURE_KHR,
];

const PRECISAS: &[&CStr] = &[
    khr::swapchain::NAME,
    khr::maintenance5::NAME,
    ext::descriptor_buffer::NAME,
    ext::mutable_descriptor_type::NAME,
    khr::acceleration_structure::NAME,
    khr::deferred_host_operations::NAME,
    khr::ray_query::NAME,
    khr::ray_tracing_pipeline::NAME,
    ext::mesh_shader::NAME,
    ext::memory_budget::NAME,
    ext::memory_priority::NAME,
    khr::fragment_shader_barycentric::NAME,
    ext::robustness2::NAME,
    ext::depth_clip_enable::NAME,
];
/// Ligadas quando a placa tem: pipelines que não usam todos os alvos, o
/// relógio da CPU ao lado do da placa, HDR, cópias entre cor e profundidade, o
/// menor detalhe de uma view e instâncias que repetem um dado.
const OPCIONAIS: [&CStr; 11] = [ext::dynamic_rendering_unused_attachments::NAME, ext::calibrated_timestamps::NAME, ext::hdr_metadata::NAME, c"VK_KHR_maintenance8", c"VK_KHR_compute_shader_derivatives", c"VK_NV_compute_shader_derivatives", binario::NOME, ext::image_view_min_lod::NAME, khr::vertex_attribute_divisor::NAME, ash::nv::raw_access_chains::NAME, khr::push_descriptor::NAME];
/// `VkPhysicalDeviceMaintenance8FeaturesKHR`, que o ash ainda não tem.
#[repr(C)]
struct Manutencao8 {
    tipo: i32,
    p_next: *mut std::ffi::c_void,
    liga: vk::Bool32,
}

pub struct Base {
    pub entry: ash::Entry,
    pub inst: ash::Instance,
    pub fis: vk::PhysicalDevice,
    pub dev: ash::Device,
    pub db: ext::descriptor_buffer::Device,
    pub malha: ext::mesh_shader::Device,
    pub raios: khr::acceleration_structure::Device,
    pub mem: vk::PhysicalDeviceMemoryProperties,
    /// Famílias: gráfica, computação e cópia.
    pub familias: [u32; 3],
    pub filas: [vk::Queue; 3],
    /// Uma fila de computação só do gerador de quadros, com ele ligado.
    pub fila_extra: Option<vk::Queue>,
    /// Uma segunda fila gráfica, que ninguém aqui usa: o MangoHud desenha na
    /// última que o programa cria. Na do jogo ele esperaria o quadro seguinte,
    /// que espera por nós.
    pub fila_medidor: bool,
    pub tamanhos: vk::PhysicalDeviceDescriptorBufferPropertiesEXT<'static>,
    pub conjuntos: [vk::DescriptorSetLayout; 2],
    /// Bytes por posição: recursos e samplers.
    pub passo: [u64; 2],
    pub relogio: Option<ext::calibrated_timestamps::Device>,
    pub brilho: Option<ext::hdr_metadata::Device>,
    /// Copia direto entre uma imagem de cor e uma de profundidade.
    pub copia_fundo: bool,
    /// Uma view pode limitar o detalhe que mostra.
    pub menor_mip: bool,
    /// Um dado por instância pode valer para várias (ou para todas).
    pub repete_instancia: bool,
    /// Blocos de constantes como descritores na própria lista (só NVIDIA).
    pub empurra: Option<khr::push_descriptor::Device>,
    pub medidas: imagem::Medidas,
    pub(crate) diag: Option<falha::Diag>,
    pub(crate) binario: Option<binario::Funcoes>,
}

/// O gerador de quadros foi pedido (`VODKA_QUADROS=1`).
pub fn quer_quadros() -> bool {
    std::env::var("VODKA_QUADROS").is_ok_and(|v| v.trim() == "1")
}

impl Base {
    /// # Safety
    /// O carregador do Vulkan é o do sistema.
    pub unsafe fn nova(recursos: u32, samplers: u32) -> R<Base> {
        unsafe {
            let entry = ash::Entry::load()?;
            let app = vk::ApplicationInfo::default().application_name(c"larp").api_version(vk::API_VERSION_1_3);
            let mut de_inst = vec![khr::surface::NAME.as_ptr()];
            if cfg!(windows) {
                de_inst.push(khr::win32_surface::NAME.as_ptr());
            }
            let cores = ext::swapchain_colorspace::NAME;
            let [quer_inst, quer_dev] = dlss::extensoes();
            let tem_inst = entry.enumerate_instance_extension_properties(None)?;
            if tem_inst.iter().any(|e| e.extension_name_as_c_str() == Ok(cores)) {
                de_inst.push(cores.as_ptr());
            }
            de_inst.extend(dlss::que_faltam(quer_inst, &tem_inst, &de_inst));
            let inst = entry.create_instance(&vk::InstanceCreateInfo::default().application_info(&app).enabled_extension_names(&de_inst), None)?;
            let fis = inst
                .enumerate_physical_devices()?
                .into_iter()
                .max_by_key(|&f| inst.get_physical_device_properties(f).device_type == vk::PhysicalDeviceType::DISCRETE_GPU)
                .ok_or("sem placa Vulkan")?;
            let tem = inst.enumerate_device_extension_properties(fis)?;
            let falta: Vec<_> = PRECISAS.iter().filter(|n| !tem.iter().any(|e| e.extension_name_as_c_str() == Ok(**n))).collect();
            if !falta.is_empty() {
                return Err(format!("a placa não tem {falta:?}").into());
            }
            let fam = inst.get_physical_device_queue_family_properties(fis);
            let acha = |quer, evita| fam.iter().position(|f| f.queue_flags.contains(quer) && !f.queue_flags.intersects(evita)).map(|i| i as u32);
            use vk::QueueFlags as Q;
            let g = acha(Q::GRAPHICS | Q::COMPUTE, Q::empty()).ok_or("sem fila gráfica")?;
            let familias = [g, acha(Q::COMPUTE, Q::GRAPHICS).unwrap_or(g), acha(Q::TRANSFER, Q::GRAPHICS | Q::COMPUTE).unwrap_or(g)];
            let mut unicas = familias.to_vec();
            unicas.sort_unstable();
            unicas.dedup();
            let duas = quer_quadros() && familias[1] != g && fam[familias[1] as usize].queue_count > 1;
            let filas: Vec<_> = unicas.iter().map(|&f| vk::DeviceQueueCreateInfo::default().queue_family_index(f).queue_priorities(&[1.0, 1.0][..if duas && fam[f as usize].queue_count > 1 && f != familias[2] { 2 } else { 1 }])).collect();
            let fila_medidor = duas && fam[g as usize].queue_count > 1;

            // Tudo o que a placa oferece nessas partes, sem o que só serve a depuração.
            let mut v11 = vk::PhysicalDeviceVulkan11Features::default();
            let mut v12 = vk::PhysicalDeviceVulkan12Features::default();
            let mut v13 = vk::PhysicalDeviceVulkan13Features::default();
            let mut db = vk::PhysicalDeviceDescriptorBufferFeaturesEXT::default();
            let mut mu = vk::PhysicalDeviceMutableDescriptorTypeFeaturesEXT::default();
            let mut ac = vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default();
            let mut rq = vk::PhysicalDeviceRayQueryFeaturesKHR::default();
            let mut rt = vk::PhysicalDeviceRayTracingPipelineFeaturesKHR::default();
            let mut me = vk::PhysicalDeviceMeshShaderFeaturesEXT::default();
            let mut ba = vk::PhysicalDeviceFragmentShaderBarycentricFeaturesKHR::default();
            let mut ro = vk::PhysicalDeviceRobustness2FeaturesEXT::default();
            let mut m5 = vk::PhysicalDeviceMaintenance5FeaturesKHR::default();
            let mut dc = vk::PhysicalDeviceDepthClipEnableFeaturesEXT::default();
            let mut f = vk::PhysicalDeviceFeatures2::default()
                .push_next(&mut v11).push_next(&mut v12).push_next(&mut v13).push_next(&mut db).push_next(&mut mu)
                .push_next(&mut ac).push_next(&mut rq).push_next(&mut rt).push_next(&mut me).push_next(&mut ba).push_next(&mut ro).push_next(&mut dc).push_next(&mut m5);
            inst.get_physical_device_features2(fis, &mut f);
            // A corrente continua valendo por ponteiro: os blocos vivem até o fim.
            let (mut basicas, corrente) = (f.features, f.p_next);
            basicas.robust_buffer_access = 0;
            // Escritas que o compilador não pode descartar: quem as lê é o driver, pela corrente.
            let desliga = |b: *mut vk::Bool32| b.write_volatile(0);
            desliga(&raw mut v12.buffer_device_address_capture_replay);
            desliga(&raw mut v12.buffer_device_address_multi_device);
            desliga(&raw mut db.descriptor_buffer_capture_replay);
            desliga(&raw mut ac.acceleration_structure_capture_replay);
            desliga(&raw mut rt.ray_tracing_pipeline_shader_group_handle_capture_replay);
            desliga(&raw mut rt.ray_tracing_pipeline_shader_group_handle_capture_replay_mixed);
            desliga(&raw mut me.primitive_fragment_shading_rate_mesh_shader);
            desliga(&raw mut me.multiview_mesh_shader);
            desliga(&raw mut ro.robust_buffer_access2);
            desliga(&raw mut ro.robust_image_access2);
            for (nome, ligado) in [
                ("descriptor_buffer", db.descriptor_buffer), ("mutable_descriptor", mu.mutable_descriptor_type),
                ("null_descriptor", ro.null_descriptor), ("mesh_shader", me.mesh_shader), ("ray_query", rq.ray_query),
                ("dynamic_rendering", v13.dynamic_rendering), ("timeline", v12.timeline_semaphore),
                ("endereços", v12.buffer_device_address), ("esparsa", basicas.sparse_residency_buffer),
            ] {
                if ligado == 0 {
                    return Err(format!("a placa não tem {nome}").into());
                }
            }
            let extra = OPCIONAIS.map(|n| tem.iter().any(|e| e.extension_name_as_c_str() == Ok(n)));
            let mut nomes: Vec<_> = PRECISAS.iter().chain(OPCIONAIS.iter().zip(extra).filter(|x| x.1).map(|x| x.0)).map(|n| n.as_ptr()).chain(falha::pasta().iter().flat_map(|_| [ash::nv::device_diagnostic_checkpoints::NAME.as_ptr(), ext::device_fault::NAME.as_ptr()])).collect();
            nomes.extend(dlss::que_faltam(quer_dev, &tem, &nomes));
            // O mesmo tipo nas duas extensões; os shaders do jogo derivam em linha.
            let mut derivadas = vk::PhysicalDeviceComputeShaderDerivativesFeaturesNV::default().compute_derivative_group_linear(true).compute_derivative_group_quads(true);
            let mut sobra = vk::PhysicalDeviceDynamicRenderingUnusedAttachmentsFeaturesEXT::default().dynamic_rendering_unused_attachments(true);
            let mut oito = Manutencao8 { tipo: 1_000_574_000, p_next: corrente, liga: 1 };
            let corrente = if extra[3] { (&raw mut oito).cast() } else { corrente };
            sobra.p_next = corrente;
            let corrente = if extra[0] { (&raw mut sobra).cast() } else { corrente };
            derivadas.p_next = corrente;
            let corrente = if extra[4] || extra[5] { (&raw mut derivadas).cast() } else { corrente };
            let mut pb = binario::Recurso::novo(corrente);
            let corrente = if extra[6] { (&raw mut pb).cast() } else { corrente };
            let mut menor = vk::PhysicalDeviceImageViewMinLodFeaturesEXT::default().min_lod(true);
            menor.p_next = corrente;
            let corrente = if extra[7] { (&raw mut menor).cast() } else { corrente };
            let mut repete = vk::PhysicalDeviceVertexAttributeDivisorFeaturesKHR::default().vertex_attribute_instance_rate_divisor(true).vertex_attribute_instance_rate_zero_divisor(true);
            repete.p_next = corrente;
            let corrente = if extra[8] { (&raw mut repete).cast() } else { corrente };
            let mut cru = vk::PhysicalDeviceRawAccessChainsFeaturesNV::default().shader_raw_access_chains(true);
            cru.p_next = corrente;
            let corrente = if extra[9] { (&raw mut cru).cast() } else { corrente };
            // Com a VRAM cheia, o driver tira primeiro o que pedimos com menos prioridade.
            let mut antes = vk::PhysicalDeviceMemoryPriorityFeaturesEXT::default().memory_priority(true);
            antes.p_next = corrente;
            let corrente = (&raw mut antes).cast();
            let mut fa = vk::PhysicalDeviceFaultFeaturesEXT::default().device_fault(true);
            fa.p_next = corrente;
            let corrente = if falha::pasta().is_some() { (&raw mut fa).cast() } else { corrente };
            let mut info = vk::DeviceCreateInfo::default().queue_create_infos(&filas).enabled_extension_names(&nomes);
            let mut dois = vk::PhysicalDeviceFeatures2 { features: basicas, p_next: corrente, ..Default::default() };
            info.p_next = (&raw mut dois).cast();
            // Quem guarda somos nós. O cache interno da NVIDIA, depois de umas
            // centenas de pipelines, passa a comprimir com um dicionário que
            // ela mesma recusa em outro processo.
            let sem_interno = binario::Recurso { tipo: binario::SEM_CACHE_INTERNO, p_next: info.p_next.cast_mut(), liga: 1 };
            if extra[6] {
                info.p_next = (&raw const sem_interno).cast();
            }
            let dev = inst.create_device(fis, &info, None)?;
            #[cfg(windows)]
            if extra[9] {
                shader::liga_cru();
            }
            let fila = |i: usize| dev.get_device_queue(familias[i], 0);
            let fila_extra = duas.then(|| dev.get_device_queue(familias[1], 1));

            let mut tamanhos = vk::PhysicalDeviceDescriptorBufferPropertiesEXT::default();
            inst.get_physical_device_properties2(fis, &mut vk::PhysicalDeviceProperties2::default().push_next(&mut tamanhos));
            tamanhos.p_next = std::ptr::null_mut();
            let empurra = extra[10] && db.descriptor_buffer_push_descriptors != 0 && tamanhos.bufferless_push_descriptors != 0 && inst.get_physical_device_properties(fis).vendor_id == 0x10de;
            let conjunto = |tipo, n| -> R<_> {
                let b = [vk::DescriptorSetLayoutBinding::default().descriptor_type(tipo).descriptor_count(n).stage_flags(vk::ShaderStageFlags::ALL)];
                let lista = [vk::MutableDescriptorTypeListEXT::default().descriptor_types(&TIPOS)];
                let mut m = vk::MutableDescriptorTypeCreateInfoEXT::default().mutable_descriptor_type_lists(&lista);
                // Um heap pode ser menor que a tabela inteira.
                let varia = [vk::DescriptorBindingFlags::VARIABLE_DESCRIPTOR_COUNT];
                let mut v = vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&varia);
                let mut i = vk::DescriptorSetLayoutCreateInfo::default().bindings(&b).flags(vk::DescriptorSetLayoutCreateFlags::DESCRIPTOR_BUFFER_EXT).push_next(&mut v);
                if tipo == vk::DescriptorType::MUTABLE_EXT {
                    i = i.push_next(&mut m);
                }
                Ok(dev.create_descriptor_set_layout(&i, None)?)
            };
            let conjuntos = [conjunto(vk::DescriptorType::MUTABLE_EXT, recursos)?, conjunto(vk::DescriptorType::SAMPLER, samplers)?];
            let ext_db = ext::descriptor_buffer::Device::new(&inst, &dev);
            let passo = [
                ext_db.get_descriptor_set_layout_size(conjuntos[0]) / u64::from(recursos),
                ext_db.get_descriptor_set_layout_size(conjuntos[1]) / u64::from(samplers),
            ];
            let mem = inst.get_physical_device_memory_properties(fis);
            Ok(Base { medidas: Default::default(), fila_extra, fila_medidor, raios: khr::acceleration_structure::Device::new(&inst, &dev), malha: ext::mesh_shader::Device::new(&inst, &dev), relogio: extra[1].then(|| ext::calibrated_timestamps::Device::new(&inst, &dev)), brilho: extra[2].then(|| ext::hdr_metadata::Device::new(&inst, &dev)), copia_fundo: extra[3], menor_mip: extra[7], repete_instancia: extra[8], empurra: empurra.then(|| khr::push_descriptor::Device::new(&inst, &dev)), diag: falha::pasta().map(|_| falha::Diag { marca: ash::nv::device_diagnostic_checkpoints::Device::new(&inst, &dev), falha: ext::device_fault::Device::new(&inst, &dev) }), binario: if extra[6] { binario::Funcoes::carrega(&inst, &dev) } else { None }, familias, filas: [fila(0), fila(1), fila(2)], db: ext_db, mem, tamanhos, conjuntos, passo, entry, inst, fis, dev })
        }
    }

    pub fn tipo_mem(&self, bits: u32, quer: vk::MemoryPropertyFlags) -> R<u32> {
        let t = &self.mem.memory_types[..self.mem.memory_type_count as usize];
        t.iter().enumerate().position(|(i, t)| bits & 1 << i != 0 && t.property_flags.contains(quer)).map(|i| i as u32).ok_or_else(|| "sem esse tipo de memória".into())
    }

    /// Um buffer com endereço; `quer` com HOST_VISIBLE vem mapeado.
    /// # Safety
    /// Quem chama libera depois do último uso na placa.
    pub unsafe fn buffer(&self, tamanho: u64, uso: vk::BufferUsageFlags, quer: vk::MemoryPropertyFlags) -> R<Buffer> {
        unsafe {
            let uso = uso | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS;
            let buffer = self.dev.create_buffer(&vk::BufferCreateInfo::default().size(tamanho).usage(uso), None)?;
            let n = self.dev.get_buffer_memory_requirements(buffer);
            let mut f = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
            let i = vk::MemoryAllocateInfo::default().allocation_size(n.size).memory_type_index(self.tipo_mem(n.memory_type_bits, quer)?).push_next(&mut f);
            let memoria = self.dev.allocate_memory(&i, None)?;
            FORA_DA_CONTA.fetch_add(n.size, std::sync::atomic::Ordering::Relaxed);
            self.dev.bind_buffer_memory(buffer, memoria, 0)?;
            let dados = if quer.contains(vk::MemoryPropertyFlags::HOST_VISIBLE) {
                self.dev.map_memory(memoria, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())?.cast()
            } else {
                std::ptr::null_mut()
            };
            let endereco = self.dev.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(buffer));
            Ok(Buffer { buffer, memoria, endereco, dados, tamanho })
        }
    }

    /// Escreve um descritor na posição `i` da tabela mapeada em `tabela`.
    /// # Safety
    /// A posição não está em uso pela placa; o recurso vive enquanto estiver lá.
    pub unsafe fn escreve(&self, tabela: *mut u8, i: u64, tipo: vk::DescriptorType, dado: vk::DescriptorDataEXT) {
        use vk::DescriptorType as T;
        let t = &self.tamanhos;
        let n = match tipo {
            T::SAMPLED_IMAGE => t.sampled_image_descriptor_size,
            T::STORAGE_IMAGE => t.storage_image_descriptor_size,
            T::UNIFORM_TEXEL_BUFFER => t.uniform_texel_buffer_descriptor_size,
            T::STORAGE_TEXEL_BUFFER => t.storage_texel_buffer_descriptor_size,
            T::UNIFORM_BUFFER => t.uniform_buffer_descriptor_size,
            T::STORAGE_BUFFER => t.storage_buffer_descriptor_size,
            T::ACCELERATION_STRUCTURE_KHR => t.acceleration_structure_descriptor_size,
            T::SAMPLER => t.sampler_descriptor_size,
            _ => unreachable!("tipo fora da tabela"),
        };
        let passo = self.passo[usize::from(tipo == T::SAMPLER)];
        unsafe {
            let onde = std::slice::from_raw_parts_mut(tabela.add((i * passo) as usize), n);
            self.db.get_descriptor(&vk::DescriptorGetInfoEXT { ty: tipo, data: dado, ..Default::default() }, onde);
        }
    }
}

pub struct Buffer {
    pub buffer: vk::Buffer,
    pub memoria: vk::DeviceMemory,
    pub endereco: u64,
    pub dados: *mut u8,
    pub tamanho: u64,
}

/// Bytes pedidos por `Base::buffer`, que não passam por `Memoria` (só soma).
pub static FORA_DA_CONTA: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
