use ash::vk; use std::time::Instant;
struct Buf { b: vk::Buffer, map: *mut u8, va: u64 }
fn med(mut v: Vec<f64>) -> f64 { v.sort_by(f64::total_cmp); v[v.len() / 2] }
fn main() { unsafe {
    let f = std::fs::read(std::env::args().nth(1).unwrap()).unwrap();
    let u = |a: usize| u32::from_le_bytes(f[a..a + 4].try_into().unwrap()) as usize;
    let (mut a, mut all) = (4, vec![]);
    for _ in 0..u(0) { let (s, d) = (u(a), u(a + 4)); all.push((&f[a + 8..a + 8 + s], d)); a += 8 + s; }
    let e = ash::Entry::load().unwrap(); let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
    let ins = e.create_instance(&vk::InstanceCreateInfo::default().application_info(&app), None).unwrap();
    let ph = ins.enumerate_physical_devices().unwrap().into_iter().max_by_key(|&p| ins.get_physical_device_properties(p).device_type == vk::PhysicalDeviceType::DISCRETE_GPU).unwrap();
    let period = ins.get_physical_device_properties(ph).limits.timestamp_period as f64;
    let mp = ins.get_physical_device_memory_properties(ph);
    let q = [vk::DeviceQueueCreateInfo::default().queue_family_index(0).queue_priorities(&[1.0])];
    let base = vk::PhysicalDeviceFeatures::default().shader_int64(true).shader_int16(true);
    let mut v11 = vk::PhysicalDeviceVulkan11Features::default().storage_buffer16_bit_access(true);
    let mut v12 = vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true).shader_int8(true).storage_buffer8_bit_access(true);
    let d = ins.create_device(ph, &vk::DeviceCreateInfo::default().queue_create_infos(&q).enabled_features(&base).push_next(&mut v11).push_next(&mut v12), None).unwrap();
    let queue = d.get_device_queue(0, 0);
    let pool = d.create_command_pool(&vk::CommandPoolCreateInfo::default().flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER), None).unwrap();
    let cb = d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1)).unwrap()[0];
    let qp = d.create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(3), None).unwrap();
    type M = vk::MemoryPropertyFlags;
    let buf = |size: u64, want: M| {
        let b = d.create_buffer(&vk::BufferCreateInfo::default().size(size).usage(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS | vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST), None).unwrap();
        let r = d.get_buffer_memory_requirements(b);
        let t = (0..mp.memory_type_count).find(|&i| r.memory_type_bits & (1 << i) != 0 && mp.memory_types[i as usize].property_flags.contains(want)).unwrap();
        let mut fl = vk::MemoryAllocateFlagsInfo::default().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
        let m = d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(r.size).memory_type_index(t).push_next(&mut fl), None).unwrap();
        d.bind_buffer_memory(b, m, 0).unwrap();
        let map = if want.contains(M::HOST_VISIBLE) { d.map_memory(m, 0, vk::WHOLE_SIZE, Default::default()).unwrap() as *mut u8 } else { std::ptr::null_mut() };
        Buf { b, map, va: d.get_buffer_device_address(&vk::BufferDeviceAddressInfo::default().buffer(b)) }
    };
    let vram = M::DEVICE_LOCAL | M::HOST_VISIBLE | M::HOST_COHERENT; let ram = M::HOST_VISIBLE | M::HOST_COHERENT | M::HOST_CACHED;
    let (src, dst, back) = (buf(80 << 20, vram), buf(256 << 20, M::DEVICE_LOCAL), buf(256 << 20, ram));
    let (jobs, tmp, st) = (buf(1 << 20, vram), buf(4096 * 2 * 2048, M::DEVICE_LOCAL), buf(1 << 16, ram));
    let code = ash::util::read_spv(&mut std::io::Cursor::new(include_bytes!("../inflate.spv"))).unwrap();
    let sm = d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&code), None).unwrap();
    let pr = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::COMPUTE).size(48)];
    let lay = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&pr), None).unwrap();
    let stage = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(sm).name(c"main");
    let pipe = d.create_compute_pipelines(vk::PipelineCache::null(), &[vk::ComputePipelineCreateInfo::default().stage(stage).layout(lay)], None).unwrap()[0];
    println!("{:>8} {:>8} | {:>9} {:>9} | {:>9} {:>11} | iguais", "pedidos", "MB", "CPU 1", "CPU 2 thr", "placa", "placa total");
    for n in [1usize, 8, 32, 128, 512, 2048] {
        let set = &all[..n.min(all.len())]; let mut off = vec![]; let mut o = 0; for &(_, l) in set { off.push(o); o += l.next_multiple_of(16); }
        let mut cpu = vec![0u8; o]; let mut dec = larp_deflate::Decompressor::new().unwrap();
        let (mut t1, mut t2, mut g, mut w) = (vec![], vec![], vec![], vec![]);
        for _ in 0..9 {
            let t = Instant::now(); for (i, &(c, l)) in set.iter().enumerate() { assert_eq!(dec.zlib(c, &mut cpu[off[i]..off[i] + l]).unwrap(), l); } t1.push(t.elapsed().as_secs_f64() * 1e3);
            let mut parts = vec![]; let mut rest = &mut cpu[..]; for &(_, l) in set { let (x, y) = rest.split_at_mut(l.next_multiple_of(16)); parts.push(x); rest = y; }
            let work = std::sync::Mutex::new(set.iter().zip(parts)); let t = Instant::now();
            std::thread::scope(|s| for _ in 0..2 { s.spawn(|| { let mut dec = larp_deflate::Decompressor::new().unwrap(); loop { let j = work.lock().unwrap().next(); let Some((&(c, l), x)) = j else { break }; dec.zlib(c, &mut x[..l]).unwrap(); } }); });
            t2.push(t.elapsed().as_secs_f64() * 1e3);
        }
        let mut out = vec![0u8; o]; let mut same = true;
        for _ in 0..15 {
            std::ptr::write_bytes(st.map, 0, 4 * set.len()); let t = Instant::now(); let mut at = 0usize;
            for (i, &(c, l)) in set.iter().enumerate() {
                std::ptr::copy_nonoverlapping(c.as_ptr(), src.map.add(at), c.len());
                (jobs.map as *mut [u32; 4]).add(i).write([at as u32, off[i] as u32, c.len() as u32, l as u32]); at += c.len().next_multiple_of(16);
            }
            d.begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default()).unwrap(); d.cmd_reset_query_pool(cb, qp, 0, 3);
            d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::COMPUTE, pipe);
            let mut push = [0u8; 48]; for (k, v) in [jobs.va, src.va, dst.va, tmp.va, st.va, set.len() as u64].iter().enumerate() { push[k * 8..k * 8 + 8].copy_from_slice(&v.to_le_bytes()); }
            d.cmd_push_constants(cb, lay, vk::ShaderStageFlags::COMPUTE, 0, &push);
            d.cmd_write_timestamp(cb, vk::PipelineStageFlags::ALL_COMMANDS, qp, 0); d.cmd_dispatch(cb, set.len().div_ceil(32) as u32, 1, 1);
                        let mb = [vk::MemoryBarrier::default().src_access_mask(vk::AccessFlags::SHADER_WRITE).dst_access_mask(vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::HOST_READ)];
            d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::COMPUTE_SHADER, vk::PipelineStageFlags::TRANSFER | vk::PipelineStageFlags::HOST, Default::default(), &mb, &[], &[]);
            d.cmd_write_timestamp(cb, vk::PipelineStageFlags::ALL_COMMANDS, qp, 1);
            d.cmd_copy_buffer(cb, dst.b, back.b, &[vk::BufferCopy::default().size(o as u64)]);
            let hb = [vk::MemoryBarrier::default().src_access_mask(vk::AccessFlags::TRANSFER_WRITE).dst_access_mask(vk::AccessFlags::HOST_READ)];
            d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::HOST, Default::default(), &hb, &[], &[]);
            d.end_command_buffer(cb).unwrap(); let c = [cb];
            d.queue_submit(queue, &[vk::SubmitInfo::default().command_buffers(&c)], vk::Fence::null()).unwrap(); d.queue_wait_idle(queue).unwrap();
            std::ptr::copy_nonoverlapping(back.map, out.as_mut_ptr(), o); w.push(t.elapsed().as_secs_f64() * 1e3);
            let mut ts = [0u64; 2]; d.get_query_pool_results(qp, 0, &mut ts, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT).unwrap(); g.push((ts[1] - ts[0]) as f64 * period / 1e6);
        }
        for (i, &(_, l)) in set.iter().enumerate() { same &= *(st.map as *const u32).add(i) as usize == l && out[off[i]..off[i] + l] == cpu[off[i]..off[i] + l]; }
        println!("{:>8} {:>8.2} | {:>6.2} ms {:>6.2} ms | {:>6.2} ms {:>8.2} ms | {}", set.len(), set.iter().map(|x| x.1).sum::<usize>() as f64 / 1048576.0, med(t1), med(t2), med(g), med(w), same);
    }
} }
