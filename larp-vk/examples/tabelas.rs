//! A placa acha os recursos de cada objeto de quatro jeitos: pela lista pronta
//! que a CPU monta hoje, ou direto nos registros de 32 bytes da tabela do jogo
//! (na memória da placa, com um mapa no caminho, ou na memória do PC).
use ash::vk::{self, AccessFlags2 as A, BufferUsageFlags as U, MemoryPropertyFlags as M, PipelineStageFlags2 as S};
use larp_vk::{Base, fila::*};
const N: u32 = 7000;
const ENTRADAS: u32 = 12;
const RECURSOS: u32 = 20000;
fn main() {
    // SAFETY: um teste só, com tudo vivo até o fim.
    unsafe {
        let b = Base::nova(1 << 20, 2048).unwrap();
        let vis = M::HOST_VISIBLE | M::HOST_COHERENT;
        let uso = U::STORAGE_BUFFER;
        let n = u64::from(N * ENTRADAS);
        // Três cópias: uma por volta, para nada chegar já no cache da placa.
        let lista = b.buffer(n * 4 * 2, uso, vis | M::DEVICE_LOCAL).unwrap();
        let placa = b.buffer(n * 32 * 2, uso, vis | M::DEVICE_LOCAL).unwrap();
        let pc = b.buffer(n * 32 * 2, uso, vis | M::HOST_CACHED).unwrap();
        let mapa = b.buffer(u64::from(RECURSOS) * 4, uso, vis | M::DEVICE_LOCAL).unwrap();
        let dados = b.buffer(u64::from(RECURSOS) * 64, uso, vis | M::DEVICE_LOCAL).unwrap();
        let sai = b.buffer(u64::from(N) * 16, uso, vis | M::HOST_CACHED).unwrap();
        for i in 0..RECURSOS {
            (mapa.dados as *mut u32).add(i as usize).write(i);
            for j in 0..16 { (dados.dados as *mut f32).add((i * 16 + j) as usize).write((i % 97) as f32); }
        }
        let mut x = 1u32;
        for i in 0..(n * 2) as usize {
            x ^= x << 13; x ^= x >> 17; x ^= x << 5;
            // Como no jogo, a maioria dos recursos se repete entre objetos.
            let r = if x & 3 != 0 { x >> 8 & 2047 } else { (x >> 8) % RECURSOS };
            (lista.dados as *mut u32).add(i).write(r);
            for t in [&placa, &pc] { (t.dados as *mut [u32; 8]).add(i).write([0x5649_4557, 1, 2, r, 0, 0, 0, 0]); }
        }
        let faixa = [vk::PushConstantRange { stage_flags: vk::ShaderStageFlags::COMPUTE, offset: 0, size: 36 }];
        let lay = b.dev.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&faixa), None).unwrap();
        let spv = ash::util::read_spv(&mut std::io::Cursor::new(include_bytes!("tabelas.spv"))).unwrap();
        let sh = b.dev.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&spv), None).unwrap();
        let faz = |v: [u32; 3]| {
            let e: Vec<_> = (0..3).map(|i| vk::SpecializationMapEntry { constant_id: i, offset: i * 4, size: 4 }).collect();
            let bytes = std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), 12);
            let esp = vk::SpecializationInfo::default().map_entries(&e).data(bytes);
            let est = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(sh).name(c"main").specialization_info(&esp);
            b.dev.create_compute_pipelines(vk::PipelineCache::null(), &[vk::ComputePipelineCreateInfo::default().stage(est).layout(lay)], None).unwrap()[0]
        };
        let casos = [
            ("lista pronta (hoje)", faz([1, 0, 0]), &lista, 4),
            ("tabela do jogo na placa", faz([8, 3, 0]), &placa, 32),
            ("tabela na placa + mapa", faz([8, 3, 1]), &placa, 32),
            ("tabela do jogo no PC", faz([8, 3, 0]), &pc, 32),
        ];
        let fila = Fila::nova(&b, 0);
        let pool = b.dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(fila.familia), None).unwrap();
        let ns = b.inst.get_physical_device_properties(b.fis).limits.timestamp_period;
        let cerca = Cerca::nova(&b, 0).unwrap();
        let mut melhor = [[Vec::new(), Vec::new(), Vec::new(), Vec::new()], [Vec::new(), Vec::new(), Vec::new(), Vec::new()]];
        for volta in 0..30u64 {
            let c = b.dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
            let q = b.dev.create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(16), None).unwrap();
            b.dev.reset_query_pool(q, 0, 16);
            b.dev.begin_command_buffer(c, &vk::CommandBufferBeginInfo::default()).unwrap();
            let tudo = [vk::MemoryBarrier2 { src_stage_mask: S::ALL_COMMANDS, src_access_mask: A::MEMORY_READ | A::MEMORY_WRITE, dst_stage_mask: S::ALL_COMMANDS, dst_access_mask: A::MEMORY_READ | A::MEMORY_WRITE, ..Default::default() }];
            for (g, grupos) in [1u32, 8].into_iter().enumerate() {
                for k in 0..4 {
                    // A ordem gira a cada volta.
                    let k = (k + volta as usize) % 4;
                    let (_, pipe, tab, cada) = &casos[k];
                    b.dev.cmd_bind_pipeline(c, vk::PipelineBindPoint::COMPUTE, *pipe);
                    b.dev.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().memory_barriers(&tudo));
                    b.dev.cmd_write_timestamp2(c, S::ALL_COMMANDS, q, (g * 8 + k * 2) as u32);
                    let de = tab.endereco + (volta & 1) * n * cada;
                    for i in 0..N {
                        let p: [u64; 5] = [de + u64::from(i * ENTRADAS) * cada, mapa.endereco, dados.endereco, sai.endereco, i.into()];
                        b.dev.cmd_push_constants(c, lay, vk::ShaderStageFlags::COMPUTE, 0, &std::slice::from_raw_parts(p.as_ptr().cast::<u8>(), 40)[..36]);
                        b.dev.cmd_dispatch(c, grupos, 1, 1);
                    }
                    b.dev.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().memory_barriers(&tudo));
                    b.dev.cmd_write_timestamp2(c, S::ALL_COMMANDS, q, (g * 8 + k * 2 + 1) as u32);
                }
            }
            b.dev.end_command_buffer(c).unwrap();
            fila.envia(&b, &[], &[c], &[(cerca.0, volta + 1)]).unwrap();
            assert!(cerca.espera(&b, volta + 1, 20_000_000_000).unwrap());
            let mut t = [0u64; 16];
            b.dev.get_query_pool_results(q, 0, &mut t, vk::QueryResultFlags::TYPE_64).unwrap();
            if volta >= 6 {
                for g in 0..2 { for k in 0..4 { melhor[g][k].push((t[g * 8 + k * 2 + 1] - t[g * 8 + k * 2]) as f32 * ns / 1e6); } }
            }
        }
        for (g, nome) in ["1 grupo por objeto", "8 grupos por objeto"].iter().enumerate() {
            println!("{nome} ({N} objetos, {ENTRADAS} recursos cada):");
            for k in 0..4 {
                let v = &mut melhor[g][k];
                v.sort_by(f32::total_cmp);
                println!("  {:26} {:.3} ms (de {:.3} a {:.3})", casos[k].0, v[v.len() / 2], v[2], v[v.len() - 3]);
            }
        }
        std::process::exit(0);
    }
}
