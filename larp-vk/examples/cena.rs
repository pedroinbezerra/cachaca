//! Vértices por endereço, textura por tabela, sampler fixo, mistura,
//! profundidade, malha indireta e computação, numa imagem que se confere na mão.
#[cfg(not(windows))]
fn main() {}
#[cfg(windows)]
fn main() {
    use ash::vk::{self, AccessFlags2 as A, BufferUsageFlags as U, DescriptorType as T, ImageUsageFlags as I, MemoryPropertyFlags as M, PipelineStageFlags2 as S, ShaderStageFlags as E};
    use larp_vk::{Base, fila::*, imagem::*, lista::*, memoria::Memoria, pipeline::*, raiz::*, shader::converte};
        unsafe {
        let b = Base::nova(1 << 20, 2048).unwrap();
        let m = Memoria::nova(b.dev.clone(), b.mem, 1 << 30);
        let ram = M::HOST_VISIBLE | M::HOST_COHERENT;
        let tab = b.buffer(b.passo[0] << 20, U::RESOURCE_DESCRIPTOR_BUFFER_EXT, ram | M::DEVICE_LOCAL).unwrap();
        let sam = b.buffer(b.passo[1] * 2048, U::SAMPLER_DESCRIPTOR_BUFFER_EXT, ram | M::DEVICE_LOCAL).unwrap();
        let dados = b.buffer(1 << 16, U::STORAGE_BUFFER | U::INDIRECT_BUFFER | U::INDEX_BUFFER | U::TRANSFER_SRC, ram).unwrap();
        dados.dados.cast::<[f32; 8]>().write([0., 0., 1., 0., 0., 1., 1., 1.]);
        dados.dados.add(64).cast::<[u16; 6]>().write([0, 2, 1, 1, 2, 3]);
        dados.dados.add(128).cast::<[u32; 4]>().write([2, 1, 1, 0]);
        dados.dados.add(144).cast::<u32>().write(1);
        let fixo = Fixo { estagio: PS, reg: 0, espaco: 0, desc: vk::SamplerCreateInfo::default() };
        let raiz = solta(Raiz::nova(vec![
            (VS, Param::Constantes { reg: 0, espaco: 0, palavras: 5 }),
            (VS, Param::Endereco { classe: 't', reg: 0, espaco: 1 }),
            (PS, Param::Tabela(vec![Faixa { classe: 't', reg: 3, espaco: 2, quantos: 2, inicio: 1 }])),
            (PS, Param::Constantes { reg: 0, espaco: 0, palavras: 5 }),
        ], vec![fixo]).unwrap());
        let lay = raiz.layout(&b).unwrap();
        let rc = solta(Raiz::nova(vec![(TODOS, Param::Constantes { reg: 0, espaco: 0, palavras: 1 }), (TODOS, Param::Endereco { classe: 'u', reg: 0, espaco: 0 })], vec![]).unwrap());
        let layc = rc.layout(&b).unwrap();
        let conv = |d: &[u8], r: &Raiz| converte(d, r, &[]).expect("conversão");
        let (vs, ps, ms) = (conv(include_bytes!("cena.vs.dxil"), &raiz), conv(include_bytes!("cena.ps.dxil"), &raiz), conv(include_bytes!("cena.ms.dxil"), &raiz));
        let cs = b.compute(larp_vk::binario::Origem::Compila, &conv(include_bytes!("cena.cs.dxil"), &rc), layc).unwrap();
        let mist = [Mistura { liga: true, cor: [5, 6, 1], alfa: [2, 1, 1], canais: 15 }];
        let faz = |e: &[(E, &[u32])]| b.grafico(larp_vk::binario::Origem::Compila, &Grafico {
            estagios: e, layout: lay, alvos: &[28], fundo: 40, mistura: &mist, alfa_cobre: false,
            profundidade: Profundidade { liga: true, escreve: true, compara: 2, ..Default::default() },
            raster: Raster { linhas: false, corte: 3, frente_anti: false, desvio: [0.; 3], recorta: true },
            amostras: 1, mascara: !0, topologia: vk::PrimitiveTopology::TRIANGLE_LIST, atributos: &[], buffers: &[], repete: &[],
        }).unwrap();
        let (pv, pm) = (faz(&[(E::VERTEX, &vs), (E::FRAGMENT, &ps)]), faz(&[(E::MESH_EXT, &ms), (E::FRAGMENT, &ps)]));
        let base = Pedido { dxgi: 28, dim: Dim::D2, largura: 64, altura: 64, fundo: 1, mips: 1, amostras: 1, alvo: true, profundidade: false, escrita: false };
        let cor = b.imagem(&m, base).unwrap();
        let prof = b.imagem(&m, Pedido { dxgi: 39, alvo: false, profundidade: true, ..base }).unwrap();
        let tex = [0, 1].map(|_| b.imagem(&m, Pedido { largura: 4, altura: 4, alvo: false, ..base }).unwrap());
        let ve = |i: &Imagem, f, u| b.view(i, f, vk::ImageViewType::TYPE_2D, u, (0, 1), (0, 1), vk::ComponentMapping::default()).unwrap();
        let (vc, vp) = (ve(&cor, 28, I::COLOR_ATTACHMENT), ve(&prof, 40, I::DEPTH_STENCIL_ATTACHMENT));
        // A tabela começa em 700: as texturas em 701 e 702; o alvo lido em 9.
        for (i, img) in [(701, &tex[0]), (702, &tex[1]), (9, &cor)] {
            let d = vk::DescriptorImageInfo::default().image_view(ve(img, 28, I::SAMPLED)).image_layout(vk::ImageLayout::GENERAL);
            b.escreve(tab.dados, i, T::SAMPLED_IMAGE, vk::DescriptorDataEXT { p_sampled_image: &d });
        }
        let fila = Fila::nova(&b, 0);
        let pool = b.dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(fila.familia), None).unwrap();
        let c = b.dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
        let mut l = Lista::abre(&b, c, [tab.endereco, sam.endereco]).unwrap();
        [&cor, &prof, &tex[0], &tex[1]].into_iter().for_each(|i| b.prepara(c, i));
        let r = |a| [vk::ImageSubresourceRange { aspect_mask: a, level_count: 1, layer_count: 1, ..Default::default() }];
        let (d, cc) = l.crua();
        for (i, x) in [(&cor, [0f32; 4]), (&tex[0], [0., 1., 0., 1.]), (&tex[1], [0., 0., 1., 1.])] {
            d.cmd_clear_color_image(cc, i.imagem, vk::ImageLayout::GENERAL, &vk::ClearColorValue { float32: x }, &r(vk::ImageAspectFlags::COLOR));
        }
        d.cmd_clear_depth_stencil_image(cc, prof.imagem, vk::ImageLayout::GENERAL, &vk::ClearDepthStencilValue { depth: 1., stencil: 0 }, &r(vk::ImageAspectFlags::DEPTH));
        let tudo = (S::ALL_COMMANDS, A::MEMORY_READ | A::MEMORY_WRITE);
        l.barreira(tudo, tudo);
        let ext = vk::Extent2D { width: 64, height: 64 };
        l.alvos(Alvos { cores: [vc, N, N, N, N, N, N, N], quantos: 1, fundo: vp, estencil: false, tamanho: ext });
        const N: vk::ImageView = vk::ImageView::null();
        l.vistas(&[vk::Viewport { x: 0., y: 0., width: 64., height: 64., min_depth: 0., max_depth: 1. }]);
        l.recortes(&[ext.into()]);
        l.topologia(vk::PrimitiveTopology::TRIANGLE_LIST, false);
        l.raiz(false, raiz, lay);
        l.pipeline(false, pv);
        l.indices(dados.buffer, 64, vk::IndexType::UINT16);
        l.endereco(false, 1, dados.endereco);
        l.tabela(false, 2, 700);
        let mut ret = |l: &mut Lista, rect: [f32; 4], z: f32, cor: [f32; 4], qual: u32| {
            l.constantes(false, 0, 0, &[rect[0], rect[1], rect[2], rect[3], z].map(f32::to_bits));
            l.constantes(false, 3, 0, &[cor[0].to_bits(), cor[1].to_bits(), cor[2].to_bits(), cor[3].to_bits(), qual]);
            l.desenha_indices(6, 1, 0, 0, 0);
        };
        ret(&mut l, [-1., -1., 1., 1.], 0.5, [1.; 4], 0); // tudo verde
        ret(&mut l, [-1., -1., 0., 1.], 0.25, [1., 1., 1., 0.5], 1); // metade esquerda, azul por cima
        ret(&mut l, [-1., -1., 1., 1.], 0.75, [1.; 4], 1); // atrás: não aparece
        l.pipeline(false, pm);
        l.constantes(false, 3, 0, &[1f32.to_bits(); 4]);
        l.malha_indireta((dados.buffer, 128), Some((dados.buffer, 144)), 4, 12); // quadrante de cima à direita, azul
        l.barreira(tudo, tudo);
        l.raiz(true, rc, layc);
        l.pipeline(true, cs);
        l.constantes(true, 0, 0, &[9]);
        l.endereco(true, 1, dados.endereco + 4096);
        l.computa(8, 8, 1);
        let c = l.fecha().unwrap();
        let cerca = Cerca::nova(&b, 5).unwrap();
        fila.envia(&b, &[(cerca.0, 6)], &[c], &[(cerca.0, 7)]).unwrap();
        assert!(!cerca.espera(&b, 7, 20_000_000).unwrap(), "a lista devia esperar a cerca");
        cerca.sinaliza(&b, 6).unwrap();
        assert!(cerca.espera(&b, 7, 5_000_000_000).unwrap() && cerca.valor(&b) == 7);
        let px = |x: usize, y: usize| dados.dados.add(4096).cast::<u32>().add(y * 64 + x).read();
        let mut erros = 0;
        for y in 0..64 { for x in 0..64 {
            let v = px(x, y).to_le_bytes();
            let q: [u8; 4] = match (x < 32, y < 32) { (true, _) => [0, 128, 128, 128], (false, true) => [0, 0, 255, 255], _ => [0, 255, 0, 255] };
            erros += usize::from(v.iter().zip(q).any(|(a, b)| a.abs_diff(b) > 1));
        }}
        println!("cena: {erros} pixels errados de 4096; amostras {:x} {:x} {:x}", px(5, 5), px(50, 5), px(50, 50));
        std::process::exit(i32::from(erros != 0));
    }
}

/// A assinatura vive até o fim, como no jogo.
fn solta<T>(x: T) -> &'static T {
    Box::leak(Box::new(x))
}
