//! `entre <a.bgra> <b.bgra> <saida.bgra> <largura> <altura>`: grava o quadro do
//! meio e diz quanto tempo a placa levou.
use ash::vk::{self, AccessFlags2 as A, PipelineStageFlags2 as S};
use larp_vk::{Base, entre::Entre, memoria::Memoria};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (w, h): (u32, u32) = (a[4].parse().unwrap(), a[5].parse().unwrap());
    // SAFETY: tudo vive até o fim, e cada envio é esperado.
    unsafe {
        let b = Base::nova(1024, 64).unwrap();
        let m = Memoria::nova(b.dev.clone(), b.mem, 1 << 30);
        let n = u64::from(w * h * 4);
        let ram = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
        let ida = b.buffer(n * 2, vk::BufferUsageFlags::TRANSFER_SRC, ram).unwrap();
        let volta = b.buffer(n, vk::BufferUsageFlags::TRANSFER_DST, ram).unwrap();
        for i in 0..2 {
            let q = std::fs::read(&a[1 + i]).unwrap();
            assert_eq!(q.len() as u64, n);
            std::ptr::copy_nonoverlapping(q.as_ptr(), ida.dados.add(i * n as usize), n as usize);
        }
        let mut e = Entre::novo(&b, &m, 87, vk::Extent2D { width: w, height: h }).unwrap();
        println!("memória: {} MB", m.uso().usado >> 20);
        let pool = b.dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(b.familias[1]).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER), None).unwrap();
        let c = b.dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
        let hora = b.dev.create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(2), None).unwrap();
        let passo = b.inst.get_physical_device_properties(b.fis).limits.timestamp_period;
        let manda = |f: &mut dyn FnMut()| {
            b.dev.begin_command_buffer(c, &Default::default()).unwrap();
            f();
            b.dev.end_command_buffer(c).unwrap();
            b.dev.queue_submit(b.filas[1], &[vk::SubmitInfo::default().command_buffers(&[c])], vk::Fence::null()).unwrap();
            b.dev.queue_wait_idle(b.filas[1]).unwrap();
        };
        let r = |o| [vk::BufferImageCopy::default().buffer_offset(o).image_subresource(vk::ImageSubresourceLayers { aspect_mask: vk::ImageAspectFlags::COLOR, layer_count: 1, ..Default::default() }).image_extent(vk::Extent3D { width: w, height: h, depth: 1 })];
        manda(&mut || {
            e.prepara(&b, c);
            for i in 0..2 {
                b.prepara(c, &e.quadros[i]);
                b.dev.cmd_copy_buffer_to_image(c, ida.buffer, e.quadros[i].imagem, vk::ImageLayout::GENERAL, &r(i as u64 * n));
            }
        });
        manda(&mut || assert!(!e.grava(&b, c, 1, 0)));
        manda(&mut || {
            b.dev.cmd_reset_query_pool(c, hora, 0, 2);
            b.dev.cmd_write_timestamp2(c, S::ALL_COMMANDS, hora, 0);
            assert!(e.grava(&b, c, 0, 1));
            b.dev.cmd_write_timestamp2(c, S::ALL_COMMANDS, hora, 1);
        });
        let mut t = [0u64; 2];
        b.dev.get_query_pool_results(hora, 0, &mut t, vk::QueryResultFlags::TYPE_64).unwrap();
        println!("placa: {:.2} ms, discorda {:.4}", (t[1] - t[0]) as f64 * f64::from(passo) / 1e6, e.discorda());
        manda(&mut || {
            b.dev.cmd_copy_image_to_buffer(c, e.novo.imagem, vk::ImageLayout::GENERAL, volta.buffer, &r(0));
            let x = [vk::MemoryBarrier2::default().src_stage_mask(S::ALL_TRANSFER).src_access_mask(A::TRANSFER_WRITE).dst_stage_mask(S::HOST).dst_access_mask(A::HOST_READ)];
            b.dev.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().memory_barriers(&x));
        });
        std::fs::write(&a[3], std::slice::from_raw_parts(volta.dados, n as usize)).unwrap();
        e.solta(&b, &m);
        std::process::exit(0);
    }
}
