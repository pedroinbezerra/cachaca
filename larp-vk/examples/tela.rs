//! Abre uma janela por um instante, mostra 120 quadros e muda o tamanho no meio.
#[cfg(not(windows))]
fn main() {}
#[cfg(windows)]
fn main() {
    use ash::vk;
    use larp_vk::{Base, tela::{Tela, Vez}};
    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateWindowExA(e: u32, c: *const u8, n: *const u8, s: u32, x: i32, y: i32, w: i32, h: i32, p: isize, m: isize, i: isize, l: isize) -> isize;
        fn SetWindowPos(h: isize, a: isize, x: i32, y: i32, w: i32, hh: i32, f: u32) -> i32;
        fn PeekMessageA(m: *mut [u64; 8], h: isize, a: u32, b: u32, r: u32) -> i32;
        fn DispatchMessageA(m: *const [u64; 8]) -> isize;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleA(n: *const u8) -> isize;
    }
    unsafe {
        let b = Base::nova(1024, 64).unwrap();
        let modulo = GetModuleHandleA(std::ptr::null());
        let h = CreateWindowExA(0, c"STATIC".as_ptr().cast(), c"larp-vk".as_ptr().cast(), 0x9000_0000, 100, 100, 640, 360, 0, 0, modulo, 0);
        let mut t = Tela::da_janela(&b, h, modulo, vk::Extent2D { width: 640, height: 360 }, false).unwrap();
        println!("tela: {:?} {:?} {:?}, {} imagens", t.tamanho, t.formato.format, t.modo, t.imagens.len());
        let pool = b.dev.create_command_pool(&vk::CommandPoolCreateInfo::default().queue_family_index(b.familias[0]).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER), None).unwrap();
        let c = b.dev.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
        let f = b.dev.create_fence(&Default::default(), None).unwrap();
        let (mut ok, mut refeitas, t0) = (0, 0, std::time::Instant::now());
        while ok < 120 && t0.elapsed().as_secs() < 20 {
            let mut m = [0u64; 8];
            while PeekMessageA(&mut m, 0, 0, 0, 1) != 0 { DispatchMessageA(&m); }
            if ok == 60 && refeitas == 0 { SetWindowPos(h, 0, 100, 100, 800, 450, 0); refeitas = 1; t.refaz(&b, vk::Extent2D { width: 800, height: 450 }, false).unwrap(); println!("refeita: {:?}", t.tamanho); }
            let (i, pega, pronta) = match t.proxima().unwrap() {
                Vez::Imagem(i, p, q) => (i, p, q),
                Vez::Refazer => { refeitas += 1; t.refaz(&b, t.tamanho, false).unwrap(); continue }
            };
            b.dev.begin_command_buffer(c, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).unwrap();
            let r = vk::ImageSubresourceRange { aspect_mask: vk::ImageAspectFlags::COLOR, level_count: 1, layer_count: 1, ..Default::default() };
            let muda = |de, para| {
                let x = [vk::ImageMemoryBarrier2::default().image(t.imagens[i as usize]).subresource_range(r).old_layout(de).new_layout(para)
                    .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER).dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                    .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE).dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)];
                b.dev.cmd_pipeline_barrier2(c, &vk::DependencyInfo::default().image_memory_barriers(&x));
            };
            muda(vk::ImageLayout::UNDEFINED, vk::ImageLayout::GENERAL);
            b.dev.cmd_clear_color_image(c, t.imagens[i as usize], vk::ImageLayout::GENERAL, &vk::ClearColorValue { float32: [0.1, ok as f32 / 120., 0.4, 1.] }, &[r]);
            muda(vk::ImageLayout::GENERAL, vk::ImageLayout::PRESENT_SRC_KHR);
            b.dev.end_command_buffer(c).unwrap();
            b.dev.queue_submit(b.filas[0], &[vk::SubmitInfo::default().command_buffers(&[c]).wait_semaphores(&[pega]).wait_dst_stage_mask(&[vk::PipelineStageFlags::TRANSFER]).signal_semaphores(&[pronta])], f).unwrap();
            let certo = t.mostra(b.filas[0], i).unwrap();
            b.dev.wait_for_fences(&[f], true, u64::MAX).unwrap();
            b.dev.reset_fences(&[f]).unwrap();
            ok += 1;
            if !certo { refeitas += 1; t.refaz(&b, t.tamanho, false).unwrap(); }
        }
        println!("mostrados {ok}/120, refeita {refeitas}x, {:.0} ms", t0.elapsed().as_secs_f64() * 1e3);
        t.solta(&b);
        std::process::exit(i32::from(ok != 120));
    }
}
