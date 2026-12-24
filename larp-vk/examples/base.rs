//! Liga a base, lê um buffer e um CBV pelas tabelas num compute e confere.
#[cfg(not(windows))]
fn main() {}
#[cfg(windows)]
fn main() {
    use ash::vk;
    use larp_vk::{Base, shader::converte};
    unsafe {
        let b = Base::nova(1 << 20, 2048).expect("base");
        let p = b.inst.get_physical_device_properties(b.fis);
        println!("placa: {} | filas {:?} | passo da tabela: recursos {} B, samplers {} B", p.device_name_as_c_str().unwrap().to_string_lossy(), b.familias, b.passo[0], b.passo[1]);
        println!("tabela de 1 milhao de posicoes: {} MB; limite da placa: {} MB", (b.passo[0] << 20) >> 20, b.tamanhos.max_resource_descriptor_buffer_range >> 20);
        let rebar = vk::MemoryPropertyFlags::DEVICE_LOCAL | vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let ram = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let tab = b.buffer(b.passo[0] << 20, vk::BufferUsageFlags::RESOURCE_DESCRIPTOR_BUFFER_EXT, rebar).unwrap();
        let sam = b.buffer(b.passo[1] * 2048, vk::BufferUsageFlags::SAMPLER_DESCRIPTOR_BUFFER_EXT, rebar).unwrap();
        let dados = b.buffer(1 << 20, vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::UNIFORM_BUFFER, ram).unwrap();
        for i in 0..4096usize {
            dados.dados.cast::<u32>().add(i).write(i as u32 * 7 + 3);
        }
        // Posições espalhadas pela tabela: 1000 buffers de leitura, 1 CBV, 1 de escrita.
        let faixa = |o: u64, n: u64| vk::DescriptorAddressInfoEXT::default().address(dados.endereco + o).range(n);
        for i in 0..1000u64 {
            let f = faixa(i * 16, 16);
            b.escreve(tab.dados, i * 1048 + 5, vk::DescriptorType::STORAGE_BUFFER, vk::DescriptorDataEXT { p_storage_buffer: &f });
        }
        let f = faixa(256, 256);
        b.escreve(tab.dados, 9, vk::DescriptorType::UNIFORM_BUFFER, vk::DescriptorDataEXT { p_uniform_buffer: &f });
        let f = faixa(1 << 19, 1 << 16);
        b.escreve(tab.dados, 1_048_000, vk::DescriptorType::STORAGE_BUFFER, vk::DescriptorDataEXT { p_storage_buffer: &f });
        let raiz = larp_vk::raiz::Raiz::nova(vec![(0, larp_vk::raiz::Param::Constantes { reg: 0, espaco: 0, palavras: 4 })], vec![]).unwrap();
        let spv = converte(include_bytes!("tabela.dxil"), &raiz, &[]).expect("convertido");
        let m = b.dev.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&spv), None).unwrap();
        let pr = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::ALL).size(16)];
        let lay = b.dev.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&b.conjuntos).push_constant_ranges(&pr), None).unwrap();
        let st = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(m).name(c"main");
        let ci = vk::ComputePipelineCreateInfo::default().stage(st).layout(lay).flags(vk::PipelineCreateFlags::DESCRIPTOR_BUFFER_EXT);
        let pso = b.dev.create_compute_pipelines(vk::PipelineCache::null(), &[ci], None).unwrap()[0];
        let pool = b.dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(b.familias[0]), None).unwrap();
        let c = b.dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
        b.dev.begin_command_buffer(c, &vk::CommandBufferBeginInfo::default()).unwrap();
        b.db.cmd_bind_descriptor_buffers(c, &[
            vk::DescriptorBufferBindingInfoEXT::default().address(tab.endereco).usage(vk::BufferUsageFlags::RESOURCE_DESCRIPTOR_BUFFER_EXT | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS),
            vk::DescriptorBufferBindingInfoEXT::default().address(sam.endereco).usage(vk::BufferUsageFlags::SAMPLER_DESCRIPTOR_BUFFER_EXT | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS),
        ]);
        b.db.cmd_set_descriptor_buffer_offsets(c, vk::PipelineBindPoint::COMPUTE, lay, 0, &[0, 1], &[0, 0]);
        b.dev.cmd_bind_pipeline(c, vk::PipelineBindPoint::COMPUTE, pso);
        let k: [u32; 4] = [5, 1048, 9, 1_048_000];
        b.dev.cmd_push_constants(c, lay, vk::ShaderStageFlags::ALL, 0, std::slice::from_raw_parts(k.as_ptr().cast(), 16));
        b.dev.cmd_dispatch(c, 1000, 1, 1);
        b.dev.end_command_buffer(c).unwrap();
        let fe = b.dev.create_fence(&vk::FenceCreateInfo::default(), None).unwrap();
        b.dev.queue_submit(b.filas[0], &[vk::SubmitInfo::default().command_buffers(&[c])], fe).unwrap();
        b.dev.wait_for_fences(&[fe], true, 5_000_000_000).unwrap();
        let saida = dados.dados.add(1 << 19).cast::<u32>();
        let certos = (0..1000u32).filter(|&i| saida.add(i as usize).read() == (i * 4 * 7 + 3) + ((64 + i % 64) * 7 + 3)).count();
        println!("lidos pelas tabelas: {certos}/1000");
        std::process::exit(i32::from(certos != 1000));
    }
}
