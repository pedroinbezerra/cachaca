//! Prova o DLSS sem o jogo: `VODKA_DLSS=<nível> VODKA_DLSS_PASTA=<pasta> dlss`.
//! Amplia um quadro liso e confere a cor e o tempo da placa.
use ash::vk;
use larp_vk::{Base, dlss::*, imagem::{Dim, Pedido}, lista::Lista, memoria::Memoria};

/// O Proton pode perder a saída do programa: `PROVA_SAIDA` a repete num arquivo.
macro_rules! diz {
    ($($a:tt)*) => {{
        let t = format!($($a)*);
        eprintln!("{t}");
        if let Some(f) = std::env::var_os("PROVA_SAIDA") {
            use std::io::Write;
            let _ = writeln!(std::fs::OpenOptions::new().create(true).append(true).open(f).unwrap(), "{t}");
        }
    }};
}
fn main() {
    // SAFETY: um teste: tudo vive até o fim.
    unsafe {
        let b: &'static Base = Box::leak(Box::new(Base::nova(1024, 64).unwrap()));
        let Some(nivel) = pedido() else { return diz!("sem pedido") };
        if let Err(e) = prepara(b) {
            diz!("não ligou: {e}");
            std::process::exit(2);
        }
        let saida = [1920u32, 1080];
        let desenho = nivel.desenho(saida.map(|x| x as i32)).map(|x| x as u32);
        let m = Memoria::nova(b.dev.clone(), b.mem, 1 << 30);
        let faz = |dxgi, t: [u32; 2], escrita| b.imagem(&m, Pedido { dxgi, dim: Dim::D2, largura: t[0], altura: t[1], fundo: 1, mips: 1, amostras: 1, alvo: false, profundidade: false, escrita }).unwrap();
        let (cor, fundo, vetores, fim) = (faz(10, desenho, false), faz(41, desenho, false), faz(34, desenho, false), faz(10, saida, true));
        let pool = b.dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(b.familias[0]).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER), None).unwrap();
        let c = b.dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
        let q = b.dev.create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(2), None).unwrap();
        let volta = b.buffer(u64::from(saida[0] * saida[1]) * 8, vk::BufferUsageFlags::TRANSFER_DST, vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT).unwrap();
        let faixa = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
        let ve = |i: &larp_vk::imagem::Imagem, escreve| {
            let uso = if escreve { vk::ImageUsageFlags::STORAGE } else { vk::ImageUsageFlags::SAMPLED };
            Imagem { view: b.view(i, i.pedido.dxgi, vk::ImageViewType::TYPE_2D, uso, (0, 1), (0, 1), Default::default()).unwrap(), imagem: i.imagem, faixa, formato: i.formato, tamanho: [i.pedido.largura, i.pedido.altura], escreve }
        };
        let (vc, vf, vv, vs) = (ve(&cor, false), ve(&fundo, false), ve(&vetores, false), ve(&fim, true));
        let molde = Molde { desenho, saida, nivel, hdr: true, vetores_na_saida: false, vetores_tremem: false, fundo_invertido: true, exposicao_sozinha: true };
        let mut l = Lista::nova(b);
        let (mut d, mut tempos) = (None, Vec::new());
        for n in 0..60 {
            l.comeca(c, true, vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT).unwrap();
            b.dev.cmd_reset_query_pool(c, q, 0, 2);
            if n == 0 {
                [&cor, &fundo, &vetores, &fim].iter().for_each(|i| b.prepara(c, i));
                for (i, v) in [(&cor, [0.5, 0.25, 0.125, 1.]), (&fundo, [0.5, 0., 0., 0.]), (&vetores, [0.; 4])] {
                    b.dev.cmd_clear_color_image(c, i.imagem, vk::ImageLayout::GENERAL, &vk::ClearColorValue { float32: v }, &[faixa]);
                }
                d = Some(Dlss::novo(&mut l, molde).unwrap_or_else(|e| { diz!("não criou: {e}"); std::process::exit(3) }));
            }
            l.hora(q, 0);
            let quadro = Quadro { cor: vc, fundo: vf, vetores: vv, exposicao: None, saida: vs, tremor: [0.; 2], escala: [1.; 2], desenho, ms: 16., pre_exposicao: 1., recomeca: n == 0 };
            if let Err(e) = d.as_ref().unwrap().amplia(&mut l, &quadro) {
                diz!("não ampliou: {e}");
                std::process::exit(4);
            }
            l.hora(q, 1);
            if n == 59 {
                let (dev, c) = l.crua();
                dev.cmd_copy_image_to_buffer(c, fim.imagem, vk::ImageLayout::GENERAL, volta.buffer, &[vk::BufferImageCopy { image_subresource: vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, mip_level: 0, base_array_layer: 0, layer_count: 1 }, image_extent: vk::Extent3D { width: saida[0], height: saida[1], depth: 1 }, ..Default::default() }]);
            }
            l.termina().unwrap();
            b.dev.queue_submit(b.filas[0], &[vk::SubmitInfo::default().command_buffers(&[c])], vk::Fence::null()).unwrap();
            b.dev.queue_wait_idle(b.filas[0]).unwrap();
            let mut t = [0u64; 2];
            b.dev.get_query_pool_results(q, 0, &mut t, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT).unwrap();
            tempos.push(t[1] - t[0]);
        }
        tempos.sort_unstable();
        // Meia precisão: 0,5 = 3800, 0,25 = 3400, 0,125 = 3000.
        let p = std::slice::from_raw_parts(volta.dados.cast::<[u16; 4]>(), (saida[0] * saida[1]) as usize);
        let certos = p.iter().filter(|p| p[0].abs_diff(0x3800) < 32 && p[1].abs_diff(0x3400) < 32 && p[2].abs_diff(0x3000) < 32).count();
        diz!("{nivel:?} {desenho:?} -> {saida:?}: {:.2} ms, cor certa em {:.1}% (meio {:04x?})", tempos[30] as f64 * f64::from(b.inst.get_physical_device_properties(b.fis).limits.timestamp_period) / 1e6, 100. * certos as f64 / p.len() as f64, p[p.len() / 2 + 960]);
        drop(d);
    }
}
