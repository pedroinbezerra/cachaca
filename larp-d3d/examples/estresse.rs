//! Repete, sem o jogo, o que ele faz com as filas enquanto a memória entra e
//! sai: `estresse <segundos> <trocas por quadro> [preparo] [quadros por
//! segundo na tela]`. Com VODKA_QUADROS=1 a tela usa o gerador. Sai com 3 se
//! a placa parar.
#[cfg(not(windows))]
fn main() {}
#[cfg(windows)]
fn main() {
    // SAFETY: um teste: todas as descrições estão completas.
    std::process::exit(unsafe { teste::roda() });
}
#[cfg(windows)]
#[allow(clippy::missing_safety_doc, clippy::undocumented_unsafe_blocks)]
mod teste {
    use larp_d3d::{criador, tela::cria_tela};
    use std::{sync::{Arc, Mutex, atomic::{AtomicU64, Ordering::SeqCst}}, time::{Duration, Instant}};
    use windows::{Win32::{Foundation::{HANDLE, HWND}, Graphics::{Direct3D12::*, Dxgi::{Common::*, *}}, UI::WindowsAndMessaging::*}, core::{Interface, w}};

    const LADRILHO: u64 = 1 << 16;
    /// Cada buffer reservado, em ladrilhos; e os do heap de cada um.
    const RESERVA: u32 = 16384;
    const HEAP: u32 = 2048;
    const BUFFERS: usize = 6;
    const ANEL: usize = 14;

    fn tipo(i: usize) -> D3D12_COMMAND_LIST_TYPE {
        [D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_COMMAND_LIST_TYPE_COPY][i]
    }
    fn desc(n: u64) -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: n, Height: 1, DepthOrArraySize: 1, MipLevels: 1, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, ..Default::default() }
    }
    const PLACA: D3D12_HEAP_PROPERTIES = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN, MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN, CreationNodeMask: 0, VisibleNodeMask: 0 };
    unsafe fn novo(d: &ID3D12Device, n: u64) -> ID3D12Resource {
        let mut r = None;
        unsafe { d.CreateCommittedResource(&PLACA, D3D12_HEAP_FLAG_NONE, &desc(n), D3D12_RESOURCE_STATE_COMMON, None, &mut r) }.unwrap();
        r.unwrap()
    }
    type Par = (ID3D12CommandAllocator, ID3D12GraphicsCommandList);
    unsafe fn par(d: &ID3D12Device, i: usize) -> Par {
        unsafe {
            let a: ID3D12CommandAllocator = d.CreateCommandAllocator(tipo(i)).unwrap();
            let l: ID3D12GraphicsCommandList = d.CreateCommandList(0, tipo(i), &a, None).unwrap();
            l.Close().unwrap();
            (a, l)
        }
    }

    pub unsafe fn roda() -> i32 {
        unsafe {
            let a: Vec<String> = std::env::args().collect();
            let num = |i: usize, p: u64| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(p);
            let (segundos, trocas, preparo, ritmo) = (num(1, 40), num(2, 32) as u32, num(3, 1) != 0, num(4, 0));
            let d: ID3D12Device = criador::cria_dispositivo().unwrap();
            let q: Vec<ID3D12CommandQueue> = (0..3).map(|i| d.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: tipo(i), ..Default::default() }).unwrap()).collect();
            let c: Vec<ID3D12Fence> = (0..5).map(|_| d.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap()).collect();
            let (fonte, destino) = (novo(&d, 64 << 20), novo(&d, 64 << 20));
            let reservados: Vec<(ID3D12Resource, ID3D12Heap)> = (0..BUFFERS).map(|_| {
                let (mut r, mut h) = (None, None);
                d.CreateReservedResource(&desc(u64::from(RESERVA) * LADRILHO), D3D12_RESOURCE_STATE_COMMON, None, &mut r).unwrap();
                d.CreateHeap(&D3D12_HEAP_DESC { SizeInBytes: u64::from(HEAP) * LADRILHO, Properties: PLACA, Alignment: 0, Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS }, &mut h).unwrap();
                (r.unwrap(), h.unwrap())
            }).collect();
            let tela = (ritmo != 0).then(|| {
                let j = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("estresse"), WS_POPUP | WS_VISIBLE, 0, 0, 1280, 720, None, None, None, None).unwrap();
                let x = DXGI_SWAP_CHAIN_DESC1 { Width: 1280, Height: 720, Format: DXGI_FORMAT_R8G8B8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, ..Default::default() };
                cria_tela(&q[0], HWND(j.0), &x).unwrap()
            });
            let mut mostrou = Instant::now();
            let anel: Vec<[Par; 3]> = (0..ANEL).map(|_| std::array::from_fn(|i| par(&d, i))).collect();
            // Uma segunda thread também entrega na fila gráfica, atrás da de cálculo.
            let ordem = Arc::new(Mutex::new(()));
            let quadro = Arc::new(AtomicU64::new(0));
            {
                let (d, q, c, ordem, quadro) = (d.clone(), q.clone(), c.clone(), ordem.clone(), quadro.clone());
                struct Leva<T>(T);
                unsafe impl<T> Send for Leva<T> {}
                let leva = Leva((d, q, c));
                std::thread::spawn(move || {
                    let leva = leva;
                    let (d, q, c) = &leva.0;
                    let (alto, baixo) = (novo(d, 1 << 20), novo(d, 1 << 20));
                    let (mut v, mut visto) = (0u64, 0);
                    let p = par(d, 0);
                    loop {
                        let n = quadro.load(SeqCst);
                        if n == visto { std::thread::yield_now(); continue; }
                        visto = n;
                        c[4].SetEventOnCompletion(v, HANDLE::default()).ok();
                        if c[4].GetCompletedValue() == u64::MAX { return; }
                        p.0.Reset().unwrap();
                        p.1.Reset(&p.0, None).unwrap();
                        p.1.CopyResource(&alto, &baixo);
                        p.1.Close().unwrap();
                        let _o = ordem.lock().unwrap();
                        q[0].Wait(&c[1], n).unwrap();
                        q[0].ExecuteCommandLists(&[Some(p.1.cast().unwrap())]);
                        v += 1;
                        q[0].Signal(&c[4], v).unwrap();
                    }
                });
            }
            let mut s = 0x9e37_79b9_7f4a_7c15u64;
            let mut sorte = move |n: u32| { s ^= s << 13; s ^= s >> 7; s ^= s << 17; (s % u64::from(n)) as u32 };
            // Onde cada pedaço de 16 ladrilhos do heap está ligado agora.
            let mut onde = vec![vec![u32::MAX; HEAP as usize / 16]; BUFFERS];
            let (t0, mut dito, mut n) = (Instant::now(), Instant::now(), 0u64);
            let mut soltos: std::collections::VecDeque<(u64, ID3D12Resource)> = Default::default();
            while t0.elapsed().as_secs() < segundos {
                n += 1;
                let l = &anel[n as usize % ANEL];
                // O anel cheio: espera a placa, com prazo.
                let (velho, t) = (n.saturating_sub(ANEL as u64), Instant::now());
                while c[0].GetCompletedValue() < velho || c[1].GetCompletedValue() < velho || c[2].GetCompletedValue() < velho {
                    if t.elapsed() > Duration::from_secs(4) {
                        println!("TRAVOU no quadro {n} aos {:.1} s: cercas {:?}", t0.elapsed().as_secs_f64(), c.iter().map(|c| c.GetCompletedValue()).collect::<Vec<_>>());
                        std::process::exit(3);
                    }
                    std::thread::yield_now();
                }
                if c[0].GetCompletedValue() == u64::MAX {
                    println!("PERDIDA no quadro {n} aos {:.1} s", t0.elapsed().as_secs_f64());
                    return 3;
                }
                while soltos.pop_front_if(|x| x.0 <= velho).is_some() {}
                for (a, l) in l { a.Reset().unwrap(); l.Reset(a, None).unwrap(); }
                if preparo {
                    let r = novo(&d, 1 << 20);
                    l[1].1.CopyBufferRegion(&r, 0, &fonte, 0, 1 << 20);
                    soltos.push_back((n, r));
                }
                for k in 0..4u64 { l[0].1.CopyBufferRegion(&destino, 0, &fonte, k << 16, 32 << 20); }
                l[1].1.CopyBufferRegion(&destino, 48 << 20, &fonte, 0, 8 << 20);
                l[2].1.CopyBufferRegion(&destino, 40 << 20, &fonte, 0, 4 << 20);
                for l in l { l.1.Close().unwrap(); }
                let o = ordem.lock().unwrap();
                // Cópias, atrás das trocas do quadro anterior.
                q[2].Wait(&c[3], 2 * (n - 1)).unwrap();
                q[2].ExecuteCommandLists(&[Some(l[2].1.cast().unwrap())]);
                q[2].Signal(&c[2], n).unwrap();
                // Tira e põe memória na gráfica, atrás das outras duas filas.
                q[0].Wait(&c[2], n).unwrap();
                q[0].Wait(&c[1], n - 1).unwrap();
                let mut novas = Vec::new();
                for tira in [true, false] {
                    for b in 0..BUFFERS {
                        let (r, h) = &reservados[b];
                        let mut v: Vec<(u32, u32)> = Vec::new();
                        if tira {
                            for _ in 0..trocas / BUFFERS as u32 {
                                let k = sorte(HEAP / 16);
                                let em = std::mem::replace(&mut onde[b][k as usize], u32::MAX);
                                if em != u32::MAX { v.push((em, 0)); }
                                novas.push((b, k));
                            }
                        } else {
                            for &(_, k) in novas.iter().filter(|x| x.0 == b) {
                                if onde[b][k as usize] != u32::MAX { continue; }
                                let em = sorte(RESERVA / 16) * 16;
                                if onde[b].contains(&em) { continue; }
                                onde[b][k as usize] = em;
                                v.push((em, k * 16));
                            }
                        }
                        if v.is_empty() { continue; }
                        let de: Vec<_> = v.iter().map(|x| D3D12_TILED_RESOURCE_COORDINATE { X: x.0, ..Default::default() }).collect();
                        let tam = vec![D3D12_TILE_REGION_SIZE { NumTiles: 16, ..Default::default() }; v.len()];
                        let f = vec![if tira { D3D12_TILE_RANGE_FLAG_NULL } else { D3D12_TILE_RANGE_FLAG_NONE }; v.len()];
                        let em: Vec<u32> = v.iter().map(|x| x.1).collect();
                        let k = vec![16u32; v.len()];
                        q[0].UpdateTileMappings(r, v.len() as u32, Some(de.as_ptr()), Some(tam.as_ptr()), if tira { None } else { Some(h) }, v.len() as u32, Some(f.as_ptr()), Some(em.as_ptr()), Some(k.as_ptr()), D3D12_TILE_MAPPING_FLAG_NONE);
                    }
                    q[0].Signal(&c[3], 2 * n - u64::from(tira)).unwrap();
                }
                q[0].ExecuteCommandLists(&[Some(l[0].1.cast().unwrap())]);
                q[0].Signal(&c[0], n).unwrap();
                q[1].Wait(&c[0], n).unwrap();
                q[1].ExecuteCommandLists(&[Some(l[1].1.cast().unwrap())]);
                q[1].Signal(&c[1], n).unwrap();
                drop(o);
                quadro.store(n, SeqCst);
                if let Some(t) = &tela && mostrou.elapsed().as_micros() as u64 * ritmo >= 1_000_000 {
                    mostrou = Instant::now();
                    let mut m = MSG::default();
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); }
                    let x = t.Present(0, DXGI_PRESENT(0));
                    if x.0 < 0 { println!("PERDIDA na tela, quadro {n} aos {:.1} s: {x:?}", t0.elapsed().as_secs_f64()); return 3; }
                }
                if dito.elapsed().as_secs() >= 10 {
                    println!("{:.0} s: {n} quadros", t0.elapsed().as_secs_f64());
                    dito = Instant::now();
                }
            }
            // A placa termina antes de os recursos saírem; a segunda thread para.
            let _o = ordem.lock().unwrap();
            for (q, c) in q.iter().zip([10u64, 11, 12]) {
                let f: ID3D12Fence = d.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
                q.Signal(&f, c).unwrap();
                f.SetEventOnCompletion(c, HANDLE::default()).unwrap();
            }
            println!("inteiro: {n} quadros em {segundos} s, {trocas} trocas por quadro, preparo {preparo}, tela {ritmo}");
            std::process::exit(0)
        }
    }
}
