//! compila <proton|nosso> <a.dxil>...: quanto cada shader de computação leva
//! para virar pipeline, um de cada vez. Rodar com os caches desligados.
#[cfg(not(windows))]
fn main() {}
#[cfg(windows)]
fn main() {
    use windows::Win32::Graphics::{Direct3D::*, Direct3D12::*};
    let a: Vec<String> = std::env::args().skip(1).collect();
    // SAFETY: os bytes vivem até o fim de cada criação.
    unsafe {
        let d: ID3D12Device = if a[0] == "nosso" {
            larp_d3d::criador::cria_dispositivo().unwrap()
        } else {
            let mut d = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut d).unwrap();
            d.unwrap()
        };
        for f in &a[1..] {
            let b = std::fs::read(f).unwrap();
            // "<ms>-COMPUTE-<assinatura>.dxil", com "<assinatura>.raiz" ao lado.
            let nome = f.rsplit(['/', '\\']).next().unwrap();
            let raiz = std::fs::read(format!("{}{}.raiz", &f[..f.len() - nome.len()], &nome[nome.len() - 21..nome.len() - 5])).unwrap();
            let t = std::time::Instant::now();
            let r = d.CreateRootSignature::<ID3D12RootSignature>(0, &raiz);
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC { pRootSignature: std::mem::ManuallyDrop::new(r.ok()), CS: D3D12_SHADER_BYTECODE { pShaderBytecode: b.as_ptr().cast(), BytecodeLength: b.len() }, ..Default::default() };
            let p = d.CreateComputePipelineState::<ID3D12PipelineState>(&desc);
            let ms = t.elapsed().as_millis();
            // De novo, a partir do guardado.
            let blob = p.as_ref().ok().map(|p| p.GetCachedBlob().unwrap());
            let (mut n, mut de_novo) = (0, 0);
            if let Some(g) = &blob {
                n = g.GetBufferSize();
                let t = std::time::Instant::now();
                let mut desc = desc.clone();
                desc.CachedPSO = D3D12_CACHED_PIPELINE_STATE { pCachedBlob: g.GetBufferPointer(), CachedBlobSizeInBytes: n };
                d.CreateComputePipelineState::<ID3D12PipelineState>(&desc).unwrap();
                de_novo = t.elapsed().as_millis();
            }
            println!("{} {} {:?} {} ms; guardado {} KB, de novo {} ms", a[0], nome, p.as_ref().map(|_| ()).map_err(|e| e.message()), ms, n >> 10, de_novo);
        }
    }
}
