//! Duas instâncias de um quadrado: constrói, compacta e consulta raios antes e
//! depois. A resposta passa por um buffer esparso; as estruturas, não: o Vulkan
//! não as aceita ali.
#[cfg(not(windows))]
fn main() {}
#[cfg(windows)]
fn main() {
    use ash::vk::{self, AccessFlags2 as A, BufferUsageFlags as U, MemoryPropertyFlags as M, PipelineStageFlags2 as S};
    use larp_vk::{Base, esparsa::PEDACO, fila::*, lista::*, memoria::*, raios::*, raiz::*, shader::converte};
        unsafe {
        let b = Base::nova(1024, 64).unwrap();
        let mem = Memoria::nova(b.dev.clone(), b.mem, 1 << 30);
        let ram = M::HOST_VISIBLE | M::HOST_COHERENT;
        let h = [U::RESOURCE_DESCRIPTOR_BUFFER_EXT, U::SAMPLER_DESCRIPTOR_BUFFER_EXT].map(|u| b.buffer(1 << 16, u, ram).unwrap());
        let est = U::ACCELERATION_STRUCTURE_STORAGE_KHR;
        let d = b.buffer(1 << 16, U::STORAGE_BUFFER | U::TRANSFER_DST | U::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR, ram).unwrap();
        let ras = b.buffer(4 << 20, U::STORAGE_BUFFER, M::DEVICE_LOCAL).unwrap();
        d.dados.cast::<[[f32; 3]; 4]>().write([[-1., -1., 0.], [1., -1., 0.], [-1., 1., 0.], [1., 1., 0.]]);
        d.dados.add(256).cast::<[u16; 6]>().write([0, 1, 2, 2, 1, 3]);
        let tri = [Geometria::Triangulos { vertices: d.endereco, passo: 12, formato: vk::Format::R32G32B32_SFLOAT, n: 4, indices: d.endereco + 256, tipo: vk::IndexType::UINT16, ni: 6, matriz: 0, opaca: true, uma_vez: false }];
        let ins = [Geometria::Instancias { em: d.endereco + 512, n: 2 }];
        let (tb, tt) = (b.tamanhos(&tri, 2 | 4), b.tamanhos(&ins, 4));
        // Tudo num buffer esparso de 1 GB, com só 1 MB de memória, longe do começo.
        let (es, end_es) = b.esparso(1 << 30, U::STORAGE_BUFFER | U::TRANSFER_SRC).unwrap();
        let eb = b.buffer(1 << 20, est, M::DEVICE_LOCAL).unwrap().buffer;
        let nec = b.dev.get_buffer_memory_requirements(es);
        let p = mem.pega(b.tipo_mem(nec.memory_type_bits, M::DEVICE_LOCAL).unwrap(), Classe::Buffer, 1 << 20, PEDACO, 0.5).unwrap();
        let (fila, cerca) = (Fila::nova(&b, 0), Cerca::nova(&b, 0).unwrap());
        let em = 700 << 20;
        fila.liga(&b, &[(es, vec![(em, 1 << 20, Some((p.memoria, p.inicio)))])], &[], &[(cerca.0, 1)]).unwrap();
        let (baixo, _) = b.estrutura(eb, 0, tb.estrutura, false).unwrap();
        let (menor, end_menor) = b.estrutura(eb, (512 << 10), tb.estrutura, false).unwrap();
        let (par, end_par) = b.estrutura(eb, 768 << 10, tb.estrutura, false).unwrap();
        let (topo, end_topo) = b.estrutura(eb, (256 << 10), tt.estrutura, true).unwrap();
        let end_baixo = b.raios.get_acceleration_structure_device_address(&vk::AccelerationStructureDeviceAddressInfoKHR::default().acceleration_structure(baixo));
        let poe = |onde: u64| for (i, (x, z)) in [(-0.5f32, 0f32), (0.5, 2.)].into_iter().enumerate() {
            let q = d.dados.add(512 + i * 64);
            q.cast::<[f32; 12]>().write([0.4, 0., 0., x, 0., 0.4, 0., 0., 0., 0., 1., z]);
            q.add(48).cast::<[u32; 2]>().write([(i as u32 + 1) | 0xff << 24, 0]);
            q.add(56).cast::<u64>().write(onde);
        };
        poe(end_baixo);
        // A segunda instância usa a estrutura feita no mesmo comando.
        d.dados.add(512 + 64 + 56).cast::<u64>().write(end_par);
        let r = solta(Raiz::nova(vec![(TODOS, Param::Endereco { classe: 't', reg: 0, espaco: 0 }), (TODOS, Param::Endereco { classe: 'u', reg: 0, espaco: 0 })], vec![]).unwrap());
        let lay = r.layout(&b).unwrap();
        let cs = b.compute(larp_vk::binario::Origem::Compila, &converte(include_bytes!("raios.dxil"), &r, &[]).expect("conversão"), lay).unwrap();
        let q = b.dev.create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR).query_count(2), None).unwrap();
        let pool = b.dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(fila.familia).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER), None).unwrap();
        let c = b.dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
        let tudo = (S::ALL_COMMANDS, A::MEMORY_READ | A::MEMORY_WRITE);
        let lanca = |l: &mut Lista, para: u64| {
            l.barreira(tudo, tudo);
            l.raiz(true, r, lay);
            l.pipeline(true, cs);
            l.endereco(true, 0, end_topo);
            l.endereco(true, 1, end_es + em + para);
            l.computa(8, 8, 1);
            l.barreira(tudo, tudo);
            let (dev, c) = l.crua();
            dev.cmd_copy_buffer(c, es, d.buffer, &[vk::BufferCopy { src_offset: em + para, dst_offset: para, size: 16384 }]);
        };
        let mut l = Lista::abre(&b, c, [h[0].endereco, h[1].endereco]).unwrap();
        l.crua().0.cmd_reset_query_pool(c, q, 0, 1);
        l.constroi(&tri, 2 | 4, baixo, None, ras.endereco, None);
        l.constroi(&tri, 2 | 4, par, None, ras.endereco + (1 << 20), Some(Medida { consultas: q, i: 1, para: d.buffer, em: 60_000 }));
        l.barreira(tudo, tudo);
        l.tamanho_compacto(baixo, q, 0);
        l.constroi(&ins, 4, topo, None, ras.endereco + (2 << 20), None);
        lanca(&mut l, 4096);
        fila.envia(&b, &[(cerca.0, 1)], &[l.fecha().unwrap()], &[(cerca.0, 2)]).unwrap();
        assert!(cerca.espera(&b, 2, 5_000_000_000).unwrap());
        let mut n = [0u64];
        b.dev.get_query_pool_results(q, 0, &mut n, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT).unwrap();
        let junto = d.dados.add(60_000).cast::<u64>().read();
        // A mesma cena, agora com a cópia compactada.
        poe(end_menor);
        let mut l = Lista::abre(&b, c, [h[0].endereco, h[1].endereco]).unwrap();
        l.copia_estrutura(baixo, menor, true);
        l.barreira(tudo, tudo);
        l.constroi(&ins, 4, topo, None, ras.endereco + (2 << 20), None);
        lanca(&mut l, 4096 + 16384);
        fila.envia(&b, &[], &[l.fecha().unwrap()], &[(cerca.0, 3)]).unwrap();
        assert!(cerca.espera(&b, 3, 5_000_000_000).unwrap());
        let mut erros = [0; 2];
        for (k, e) in erros.iter_mut().enumerate() { for i in 0..4096usize {
            let (x, y) = (((i % 64) as f32 + 0.5) / 32. - 1., ((i / 64) as f32 + 0.5) / 32. - 1.);
            let quer = if y.abs() >= 0.4 { 0 } else if (x + 0.5).abs() < 0.4 { 1 << 16 | 50 } else if (x - 0.5).abs() < 0.4 { 2 << 16 | 70 } else { 0 };
            *e += u32::from(d.dados.add(4096 + k * 16384).cast::<u32>().add(i).read() != quer);
        }}
        println!("raios: {erros:?} errados de 4096; estrutura {} -> {} bytes, no mesmo comando {junto}; 1 GB de enderecos com 1 MB de memoria", tb.estrutura, n[0]);
        [baixo, menor, par, topo].into_iter().for_each(|a| b.raios.destroy_acceleration_structure(a, None));
        fila.liga(&b, &[(es, vec![(em, 1 << 20, None)])], &[], &[(cerca.0, 4)]).unwrap();
        assert!(cerca.espera(&b, 4, 5_000_000_000).unwrap());
        b.dev.destroy_buffer(es, None);
        mem.solta(p);
        std::process::exit(i32::from(erros != [0, 0] || junto != n[0] || n[0] == 0 || n[0] > tb.estrutura));
    }
}

/// A assinatura vive até o fim, como no jogo.
fn solta<T>(x: T) -> &'static T {
    Box::leak(Box::new(x))
}
