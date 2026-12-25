//! Quanto custa, na placa, cada troca entre um desenho e outro.
#[cfg(not(windows))]
fn main() {}
#[cfg(windows)]
fn main() {
    use ash::vk::{self, AccessFlags2 as A, BufferUsageFlags as U, ImageUsageFlags as I, MemoryPropertyFlags as M, PipelineStageFlags2 as S, ShaderStageFlags as E};
    use larp_vk::{Base, fila::*, imagem::*, lista::*, memoria::Memoria, pipeline::*, raiz::*, shader::converte};
    use std::sync::{Arc, OnceLock};
    static BUF: OnceLock<(vk::Buffer, u64)> = OnceLock::new();
    const NULA: vk::ImageView = vk::ImageView::null();
    unsafe {
        let b = Base::nova(1 << 20, 2048).unwrap();
        let m = Memoria::nova(b.dev.clone(), b.mem, 1 << 30);
        let ram = M::HOST_VISIBLE | M::HOST_COHERENT | M::DEVICE_LOCAL;
        let tab = b.buffer(b.passo[0] << 20, U::RESOURCE_DESCRIPTOR_BUFFER_EXT, ram).unwrap();
        let sam = b.buffer(b.passo[1] * 2048, U::SAMPLER_DESCRIPTOR_BUFFER_EXT, ram).unwrap();
        let dados = b.buffer(1 << 20, U::STORAGE_BUFFER | U::UNIFORM_BUFFER, ram).unwrap();
        dados.dados.write_bytes(0, 1 << 20);
        let _ = BUF.set((dados.buffer, dados.endereco));
        empurra_constantes(&b, |e| BUF.get().and_then(|x| e.checked_sub(x.1).filter(|o| *o < 1 << 20).map(|o| (x.0, o, (1 << 20) - o))));
        let blocos = |n: u32| (0..n).map(|i| (TODOS, Param::Endereco { classe: 'b', reg: 1 + i, espaco: 0 }));
        let faz_raiz = || solta(Raiz::nova(std::iter::once((TODOS, Param::Constantes { reg: 0, espaco: 0, palavras: 4 })).chain(blocos(3)).collect(), vec![]).unwrap());
        let r = faz_raiz();
        let lay = r.layout(&b).unwrap();
        let ps = [include_bytes!("desenhos.a.dxil").as_slice(), include_bytes!("desenhos.b.dxil"), include_bytes!("desenhos.c.dxil")].map(|d| {
            let s = converte(d, &r, &[]).expect("conversão");
            b.grafico(larp_vk::binario::Origem::Compila, &Grafico {
                estagios: &[(E::MESH_EXT, &s)], layout: lay, alvos: &[], fundo: 40, mistura: &[], alfa_cobre: false,
                profundidade: Profundidade { liga: true, escreve: true, compara: 2, ..Default::default() },
                raster: Raster { linhas: false, corte: 3, frente_anti: false, desvio: [0.; 3], recorta: true }, repete: &[],
                amostras: 1, mascara: !0, topologia: vk::PrimitiveTopology::TRIANGLE_LIST, atributos: &[], buffers: &[],
            }).unwrap()
        });
        let prof = b.imagem(&m, Pedido { dxgi: 39, dim: Dim::D2, largura: 64, altura: 64, fundo: 1, mips: 1, amostras: 1, alvo: false, profundidade: true, escrita: false }).unwrap();
        let vp = b.view(&prof, 40, vk::ImageViewType::TYPE_2D, I::DEPTH_STENCIL_ATTACHMENT, (0, 1), (0, 1), vk::ComponentMapping::default()).unwrap();
        let fila = Fila::nova(&b, 0);
        let pool = b.dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(fila.familia), None).unwrap();
        let ns = b.inst.get_physical_device_properties(b.fis).limits.timestamp_period;
        let nomes = ["nada muda", "constantes", "1 bloco", "3 blocos", "constantes+3 blocos", "troca de pipeline", "troca+constantes+3 blocos", "tabelas de novo", "recorte de novo", "200 grupos", "200 grupos, saídas que ninguém lê"];
        const N: u32 = 8000;
        let cerca = Cerca::nova(&b, 0).unwrap();
        for volta in 0..3u64 {
            let c = b.dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
            let q = b.dev.create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(32), None).unwrap();
            b.dev.reset_query_pool(q, 0, 32);
            let mut l = Lista::abre(&b, c, [tab.endereco, sam.endereco]).unwrap();
            if volta == 0 { b.prepara(c, &prof); }
            let ext = vk::Extent2D { width: 64, height: 64 };
            l.alvos(Alvos { cores: [NULA; 8], quantos: 0, fundo: vp, estencil: false, tamanho: ext });
            let vista = vk::Viewport { x: 0., y: 0., width: 64., height: 64., min_depth: 0., max_depth: 1. };
            l.vistas(&[vista]);
            l.recortes(&[ext.into()]);
            l.raiz(false, r, lay);
            l.pipeline(false, ps[0]);
            l.constantes(false, 0, 0, &[0; 4]);
            (1..4).for_each(|k| l.endereco(false, k, dados.endereco));
            let tudo = (S::ALL_COMMANDS, A::MEMORY_READ | A::MEMORY_WRITE);
            for (caso, _) in nomes.iter().enumerate() {
                l.pipeline(false, ps[if caso == 10 { 2 } else { 0 }]);
                l.barreira(tudo, tudo);
                l.malha(1, 1, 1);
                l.barreira(tudo, tudo);
                l.malha(1, 1, 1);
                b.dev.cmd_write_timestamp2(c, S::ALL_COMMANDS, q, 2 * caso as u32);
                for i in 1..=N {
                    let e = dados.endereco + u64::from(i % 1000) * 256;
                    if matches!(caso, 1 | 4 | 6) { l.constantes(false, 0, 2, &[i]); }
                    if caso == 2 { l.endereco(false, 1, e); }
                    if matches!(caso, 3 | 4 | 6) { (1..4).for_each(|k| l.endereco(false, k, e + 256 * u64::from(k))); }
                    if matches!(caso, 5 | 6) { l.pipeline(false, ps[(i & 1) as usize]); }
                    if caso == 7 { b.db.cmd_set_descriptor_buffer_offsets(c, vk::PipelineBindPoint::GRAPHICS, lay, 0, &[0, 1], &[0, 0]); }
                    if caso == 8 { b.dev.cmd_set_scissor_with_count(c, &[vk::Rect2D { offset: vk::Offset2D { x: (i & 1) as i32, y: 0 }, extent: vk::Extent2D { width: 32, height: 32 } }]); }
                    l.malha(if caso >= 9 { 200 } else { 1 }, 1, 1);
                }
                b.dev.cmd_write_timestamp2(c, S::ALL_COMMANDS, q, 2 * caso as u32 + 1);
            }
            let c = l.fecha().unwrap();
            fila.envia(&b, &[], &[c], &[(cerca.0, volta + 1)]).unwrap();
            assert!(cerca.espera(&b, volta + 1, 20_000_000_000).unwrap());
            let mut t = [0u64; 22];
            b.dev.get_query_pool_results(q, 0, &mut t, vk::QueryResultFlags::TYPE_64).unwrap();
            for (i, n) in nomes.iter().enumerate() {
                println!("{volta} {n:28} {:7.1} ns por desenho", (t[2 * i + 1] - t[2 * i]) as f32 * ns / N as f32);
            }
        }
        std::process::exit(0);
    }
}

/// A assinatura vive até o fim, como no jogo.
fn solta<T>(x: T) -> &'static T {
    Box::leak(Box::new(x))
}
