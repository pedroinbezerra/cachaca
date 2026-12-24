//! binario <n> [pasta]: compila n shaders quase iguais e diz quando o driver
//! passa a usar dicionário; com pasta, guarda ou relê.
use ash::vk;
use larp_vk::{Base, binario::{Origem, Parte}};
fn spv(k: u32) -> Vec<u32> {
    include_bytes!("mini.spv").as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).map(|w| if w == 0x1234_5678 { k.wrapping_mul(2_654_435_761) | 1 } else { w }).collect()
}
fn layout(b: &Base) -> vk::PipelineLayout {
    let p = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::ALL).size(8)];
    unsafe { b.dev.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&b.conjuntos).push_constant_ranges(&p), None).unwrap() }
}
/// (partes de cada um, índice do primeiro com dicionário)
fn compila(b: &Base, de: u32, n: u32) -> (Vec<Vec<Parte>>, Option<u32>) {
    let l = layout(b);
    let mut primeiro = None;
    let v = (de..de + n).map(|k| unsafe {
        let p = b.compute(Origem::Captura, &spv(k), l).unwrap();
        let r = b.binarios(p).unwrap();
        b.dev.destroy_pipeline(p, None);
        if primeiro.is_none() && r.iter().any(|p| p.solto) { primeiro = Some(k - de); }
        r
    }).collect();
    (v, primeiro)
}
fn rele(b: &Base, v: &[Vec<Parte>]) -> [u32; 4] {
    let l = layout(b);
    let mut c = [0; 4];
    for r in v {
        let com = r.iter().any(|p| p.solto || p.dados[4..].starts_with(&[0x28, 0xb5, 0x2f, 0xfd, 0xa0]));
        let ok = b.prontos(r).and_then(|p| unsafe { b.compute(Origem::Prontos(&p), &[], l) }).map(|p| unsafe { b.dev.destroy_pipeline(p, None) }).is_ok();
        c[usize::from(com) * 2 + usize::from(!ok)] += 1;
    }
    c
}
fn grava(f: &str, v: &[Vec<Parte>]) {
    let mut o = Vec::new();
    let mut n = |o: &mut Vec<u8>, x: usize| o.extend((x as u32).to_le_bytes());
    n(&mut o, v.len());
    for r in v {
        n(&mut o, r.len());
        for p in r { for b in [&p.chave, &p.dados] { n(&mut o, b.len()); o.extend(b); } }
    }
    std::fs::write(f, o).unwrap();
}
fn le(f: &str) -> Vec<Vec<Parte>> {
    let b = std::fs::read(f).unwrap();
    let mut i = 0;
    let mut n = || { i += 4; u32::from_le_bytes(b[i - 4..i].try_into().unwrap()) as usize };
    // Uma leitura simples: os tamanhos e os bytes se alternam.
    let total = n();
    let mut em = 4;
    let mut pega = |n: usize| { em += n; b[em - n..em].to_vec() };
    let num = |v: Vec<u8>| u32::from_le_bytes(v.try_into().unwrap()) as usize;
    (0..total).map(|_| { let k = num(pega(4)); (0..k).map(|_| { let c = num(pega(4)); let chave = pega(c); let d = num(pega(4)); Parte { chave, dados: pega(d), solto: false } }).collect() }).collect()
}
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    // SAFETY: um dispositivo por processo, solto no fim dele.
    let b = unsafe { Base::nova(1 << 20, 2048) }.unwrap();
    if a[0] == "grava" {
        let n: u32 = a[1].parse().unwrap();
        let t = std::time::Instant::now();
        let v: Vec<_> = std::thread::scope(|s| {
            let h: Vec<_> = (0..10).map(|k| { let b = &b; s.spawn(move || compila(b, k * 1_000_000, n / 10)) }).collect();
            h.into_iter().map(|h| h.join().unwrap()).collect()
        });
        println!("{n} em {} ms; primeiro com dicionário por thread: {:?}", t.elapsed().as_millis(), v.iter().map(|x| x.1).collect::<Vec<_>>());
        let v: Vec<_> = v.into_iter().flat_map(|x| x.0).collect();
        println!("  relido no mesmo processo [sem ok, sem recusado, com ok, com recusado]: {:?}", rele(&b, &v));
        let com: Vec<_> = v.iter().filter(|r| r.iter().any(|p| p.solto)).take(100).cloned().collect();
        grava(&a[2], &[&v[..100], &com].concat());
    } else {
        println!("  outro processo, {}: {:?}", a[1], rele(&b, &le(&a[1])));
    }
}
