//! As barreiras do jogo em esperas. Como nenhuma imagem muda de disposição,
//! sobra só quem espera quem, e que escritas precisam aparecer.
use crate::{comum::*, criador};
use ash::vk::{self, AccessFlags2 as A, PipelineStageFlags2 as S};
use larp_vk::{formato::partes, lista::{Lista, Ponta}};
use windows::Win32::Graphics::Direct3D12::*;

const fn s(v: &[S]) -> S {
    let (mut r, mut i) = (0, 0);
    while i < v.len() {
        r |= v[i].as_raw();
        i += 1;
    }
    S::from_raw(r)
}
const fn a(v: &[A]) -> A {
    let (mut r, mut i) = (0, 0);
    while i < v.len() {
        r |= v[i].as_raw();
        i += 1;
    }
    A::from_raw(r)
}
const SHADERS: S = s(&[S::PRE_RASTERIZATION_SHADERS, S::FRAGMENT_SHADER, S::COMPUTE_SHADER]);
const FUNDO: S = s(&[S::EARLY_FRAGMENT_TESTS, S::LATE_FRAGMENT_TESTS]);
const FUNDO_RW: A = a(&[A::DEPTH_STENCIL_ATTACHMENT_READ, A::DEPTH_STENCIL_ATTACHMENT_WRITE]);
const COR_RW: A = a(&[A::COLOR_ATTACHMENT_READ, A::COLOR_ATTACHMENT_WRITE]);
const RAIOS: S = S::ACCELERATION_STRUCTURE_BUILD_KHR;
const RAIOS_RW: A = a(&[A::ACCELERATION_STRUCTURE_READ_KHR, A::ACCELERATION_STRUCTURE_WRITE_KHR]);
/// Um CBV por endereço é lido como storage: as duas leituras andam juntas.
const LE: A = a(&[A::SHADER_READ, A::UNIFORM_READ]);
const LE_ESCREVE: A = a(&[A::SHADER_READ, A::SHADER_WRITE]);
pub const TUDO: Ponta = (S::ALL_COMMANDS, a(&[A::MEMORY_READ, A::MEMORY_WRITE]));
pub const COPIA_ESCREVE: Ponta = (S::ALL_TRANSFER, A::TRANSFER_WRITE);
pub const RAIOS_ESCREVE: Ponta = (RAIOS, A::ACCELERATION_STRUCTURE_WRITE_KHR);
pub const RAIOS_LE: Ponta = (RAIOS, A::ACCELERATION_STRUCTURE_READ_KHR);

/// Que estágios fazem cada acesso.
const FAZEM: [(A, S); 11] = [
    (A::INDIRECT_COMMAND_READ, S::DRAW_INDIRECT),
    (A::INDEX_READ, S::INDEX_INPUT),
    (A::VERTEX_ATTRIBUTE_READ, S::VERTEX_ATTRIBUTE_INPUT),
    (A::UNIFORM_READ, SHADERS),
    (A::SHADER_READ, s(&[SHADERS, RAIOS])),
    (A::SHADER_WRITE, SHADERS),
    (COR_RW, S::COLOR_ATTACHMENT_OUTPUT),
    (FUNDO_RW, FUNDO),
    (a(&[A::TRANSFER_READ, A::TRANSFER_WRITE]), s(&[S::ALL_TRANSFER, S::CLEAR])),
    (A::ACCELERATION_STRUCTURE_READ_KHR, s(&[SHADERS, RAIOS])),
    (A::ACCELERATION_STRUCTURE_WRITE_KHR, RAIOS),
];
/// Os estágios que cada fila tem.
const DA_FILA: [S; 3] = [
    S::from_raw(u64::MAX),
    s(&[S::ALL_COMMANDS, S::COMPUTE_SHADER, S::DRAW_INDIRECT, S::ALL_TRANSFER, S::CLEAR, RAIOS]),
    s(&[S::ALL_COMMANDS, S::ALL_TRANSFER]),
];

/// Tira o que a fila não tem e os acessos que os estágios não fazem.
fn cabe((s, a): Ponta, qual: usize) -> Ponta {
    if s.contains(S::ALL_COMMANDS) {
        return (S::ALL_COMMANDS, a);
    }
    let t = s & DA_FILA[qual];
    if t.is_empty() && !s.is_empty() {
        return TUDO;
    }
    let grafico = if t.contains(S::ALL_GRAPHICS) { s_grafico() } else { S::NONE };
    let a = FAZEM.iter().filter(|f| !(t | grafico).intersects(f.1)).fold(a, |a, f| a & !f.0);
    (t, a)
}
const fn s_grafico() -> S {
    s(&[S::DRAW_INDIRECT, S::INDEX_INPUT, S::VERTEX_ATTRIBUTE_INPUT, S::PRE_RASTERIZATION_SHADERS, S::FRAGMENT_SHADER, S::COLOR_ATTACHMENT_OUTPUT, FUNDO])
}
/// Cada tabela, por bit: todas as entradas são de um bit só.
const fn por_bit<T: Copy>(t: &[(u32, T)], zero: T) -> [T; 32] {
    let (mut r, mut i) = ([zero; 32], 0);
    while i < t.len() {
        assert!(t[i].0.is_power_of_two());
        r[t[i].0.trailing_zeros() as usize] = t[i].1;
        i += 1;
    }
    r
}
static ESTADO_DO_BIT: [Ponta; 32] = por_bit(&ESTADOS, (S::NONE, A::NONE));
static ESTAGIO_DO_BIT: [S; 32] = por_bit(&ESTAGIOS, S::NONE);
static ACESSO_DO_BIT: [A; 32] = por_bit(&ACESSOS, A::NONE);
fn junta<T: Copy>(tabela: &[T; 32], mut bits: u32, soma: impl Fn(T, T) -> T, zero: T) -> T {
    let mut r = zero;
    while bits != 0 {
        r = soma(r, tabela[bits.trailing_zeros() as usize]);
        bits &= bits - 1;
    }
    r
}

/// Os estados antigos. O comum aceita qualquer uso.
const ESTADOS: [(u32, Ponta); 14] = [
    (0x1, (s(&[S::VERTEX_ATTRIBUTE_INPUT, SHADERS]), a(&[A::VERTEX_ATTRIBUTE_READ, LE]))),
    (0x2, (S::INDEX_INPUT, A::INDEX_READ)),
    (0x4, (S::COLOR_ATTACHMENT_OUTPUT, COR_RW)),
    // Também é o estado do rascunho das estruturas de raios.
    (0x8, (s(&[SHADERS, S::CLEAR, RAIOS]), a(&[LE_ESCREVE, A::TRANSFER_WRITE, RAIOS_RW]))),
    (0x10, (FUNDO, FUNDO_RW)),
    (0x20, (FUNDO, A::DEPTH_STENCIL_ATTACHMENT_READ)),
    (0x40, (s(&[S::PRE_RASTERIZATION_SHADERS, S::COMPUTE_SHADER, RAIOS]), LE)),
    (0x80, (S::FRAGMENT_SHADER, LE)),
    (0x200, (S::DRAW_INDIRECT, A::INDIRECT_COMMAND_READ)),
    (0x400, (S::ALL_TRANSFER, A::TRANSFER_WRITE)),
    (0x800, (S::ALL_TRANSFER, A::TRANSFER_READ)),
    (0x1000, (s(&[S::ALL_TRANSFER, FUNDO]), a(&[A::TRANSFER_WRITE, FUNDO_RW]))),
    (0x2000, (s(&[S::ALL_TRANSFER, FUNDO]), a(&[A::TRANSFER_READ, FUNDO_RW]))),
    (0x40_0000, (s(&[SHADERS, RAIOS]), RAIOS_RW)),
];
fn estado(e: u32, imagem: bool) -> Ponta {
    if e == 0 {
        return TUDO;
    }
    let mut p = junta(&ESTADO_DO_BIT, e, |x: Ponta, y| (x.0 | y.0, x.1 | y.1), (S::NONE, A::NONE));
    if imagem {
        p = (p.0 & !RAIOS, p.1 & !RAIOS_RW);
    }
    if p.0.is_empty() { TUDO } else { p }
}

const ESTAGIOS: [(u32, S); 18] = [
    (0x1, S::ALL_COMMANDS),
    (0x2, S::ALL_GRAPHICS),
    (0x4, S::INDEX_INPUT),
    (0x8, s(&[S::VERTEX_ATTRIBUTE_INPUT, S::PRE_RASTERIZATION_SHADERS])),
    (0x10, S::FRAGMENT_SHADER),
    (0x20, FUNDO),
    (0x40, S::COLOR_ATTACHMENT_OUTPUT),
    (0x80, S::COMPUTE_SHADER),
    (0x100, S::COMPUTE_SHADER),
    (0x200, S::ALL_TRANSFER),
    (0x400, s(&[S::ALL_TRANSFER, FUNDO])),
    (0x800, S::DRAW_INDIRECT),
    (0x1000, SHADERS),
    (0x2000, s(&[S::PRE_RASTERIZATION_SHADERS, S::COMPUTE_SHADER])),
    (0x4000, RAIOS),
    (0x8000, s(&[S::CLEAR, S::COMPUTE_SHADER])),
    (0x80_0000, RAIOS),
    (0x100_0000, RAIOS),
];
const ACESSOS: [(u32, A); 15] = [
    (0x1, A::VERTEX_ATTRIBUTE_READ),
    (0x2, LE),
    (0x4, A::INDEX_READ),
    (0x8, COR_RW),
    (0x10, a(&[LE_ESCREVE, A::TRANSFER_WRITE, RAIOS_RW])),
    (0x20, FUNDO_RW),
    (0x40, A::DEPTH_STENCIL_ATTACHMENT_READ),
    (0x80, LE),
    (0x200, A::INDIRECT_COMMAND_READ),
    (0x400, A::TRANSFER_WRITE),
    (0x800, A::TRANSFER_READ),
    (0x1000, a(&[A::TRANSFER_WRITE, FUNDO_RW])),
    (0x2000, a(&[A::TRANSFER_READ, FUNDO_RW])),
    (0x4000, A::ACCELERATION_STRUCTURE_READ_KHR),
    (0x8000, RAIOS_RW),
];
const PARTIDA: u32 = 0x8000_0000;
const SEM_ACESSO: u32 = 0x8000_0000;
fn ponta(sinc: u32, acesso: u32) -> Ponta {
    // A segunda metade de uma espera partida não diz quem espera: todos.
    let s = if sinc & PARTIDA != 0 { S::ALL_COMMANDS } else { junta(&ESTAGIO_DO_BIT, sinc, |x, y| x | y, S::NONE) };
    let a = match acesso {
        0 => TUDO.1,
        SEM_ACESSO => A::NONE,
        _ => junta(&ACESSO_DO_BIT, acesso, |x, y| x | y, A::NONE),
    };
    (s, a)
}

/// A imagem inteira de um recurso, se ele é uma.
fn inteira(r: &Recurso) -> Option<(vk::Image, vk::ImageSubresourceRange)> {
    let (i, f) = match &r.corpo {
        Corpo::Imagem(i) => (i.imagem, i.formato),
        Corpo::DaTela(i, f) => (*i, *f),
        Corpo::Buffer { .. } => return None,
    };
    Some((i, vk::ImageSubresourceRange { aspect_mask: partes(f), level_count: vk::REMAINING_MIP_LEVELS, layer_count: vk::REMAINING_ARRAY_LAYERS, ..Default::default() }))
}

/// # Safety
/// As barreiras são válidas e os recursos vivem.
pub unsafe fn antigas(l: &mut Lista, qual: usize, v: &[D3D12_RESOURCE_BARRIER]) {
    for b in v {
        // A primeira metade de uma partida não espera nada ainda.
        if b.Flags == D3D12_RESOURCE_BARRIER_FLAG_BEGIN_ONLY {
            continue;
        }
        // SAFETY: a de quem chama; o tipo diz o que a união guarda.
        unsafe {
            match b.Type {
                D3D12_RESOURCE_BARRIER_TYPE_TRANSITION => {
                    let t = &*b.Anonymous.Transition;
                    let imagem = t.pResource.as_ref().is_some_and(|r| !matches!(criador::recurso(r).corpo, Corpo::Buffer { .. }));
                    let (de, para) = (estado(t.StateBefore.0 as u32, imagem), estado(t.StateAfter.0 as u32, imagem));
                    l.barreira(cabe(de, qual), cabe(para, qual));
                }
                D3D12_RESOURCE_BARRIER_TYPE_UAV => {
                    let r = &(*b.Anonymous.UAV).pResource;
                    let imagem = r.as_ref().is_some_and(|r| !matches!(criador::recurso(r).corpo, Corpo::Buffer { .. }));
                    let u = cabe(estado(0x8, imagem), qual);
                    // Estruturas de raios só têm esta barreira: consultas as leem.
                    let le = if imagem { A::NONE } else { A::ACCELERATION_STRUCTURE_READ_KHR };
                    l.barreira(u, (u.0, u.1 | le));
                }
                D3D12_RESOURCE_BARRIER_TYPE_ALIASING => {
                    let r = &(*b.Anonymous.Aliasing).pResourceAfter;
                    match r.as_ref().and_then(|r| inteira(criador::recurso(r))) {
                        Some((i, f)) => l.descarta(i, f, TUDO, TUDO),
                        None => l.barreira(TUDO, TUDO),
                    }
                }
                _ => {}
            }
        }
    }
}

/// # Safety
/// Os grupos são válidos e os recursos vivem.
pub unsafe fn novas(l: &mut Lista, qual: usize, v: &[D3D12_BARRIER_GROUP]) {
    let poe = |l: &mut Lista, sinc: [u32; 2], acesso: [u32; 2]| {
        // Quem não espera ninguém, ou é a primeira metade, não grava nada.
        if sinc[0] != 0 && sinc[1] != 0 && sinc[1] & PARTIDA == 0 {
            l.barreira(cabe(ponta(sinc[0], acesso[0]), qual), cabe(ponta(sinc[1], acesso[1]), qual));
        }
    };
    for g in v {
        let n = g.NumBarriers as usize;
        if n == 0 {
            continue;
        }
        // SAFETY: a de quem chama; o tipo diz o que a união guarda.
        unsafe {
            match g.Type {
                D3D12_BARRIER_TYPE_GLOBAL => {
                    for b in std::slice::from_raw_parts(g.Anonymous.pGlobalBarriers, n) {
                        poe(l, [b.SyncBefore.0 as u32, b.SyncAfter.0 as u32], [b.AccessBefore.0 as u32, b.AccessAfter.0 as u32]);
                    }
                }
                D3D12_BARRIER_TYPE_BUFFER => {
                    for b in std::slice::from_raw_parts(g.Anonymous.pBufferBarriers, n) {
                        poe(l, [b.SyncBefore.0 as u32, b.SyncAfter.0 as u32], [b.AccessBefore.0 as u32, b.AccessAfter.0 as u32]);
                    }
                }
                _ => {
                    for b in std::slice::from_raw_parts(g.Anonymous.pTextureBarriers, n) {
                        let (sinc, acesso) = ([b.SyncBefore.0 as u32, b.SyncAfter.0 as u32], [b.AccessBefore.0 as u32, b.AccessAfter.0 as u32]);
                        let some = b.LayoutBefore == D3D12_BARRIER_LAYOUT_UNDEFINED && b.LayoutAfter != D3D12_BARRIER_LAYOUT_UNDEFINED;
                        let r = b.pResource.as_ref().filter(|_| some).map(|r| criador::recurso(r)).and_then(|r| Some((inteira(r)?, r)));
                        let Some(((imagem, tudo), r)) = r else {
                            poe(l, sinc, acesso);
                            continue;
                        };
                        let para = if sinc[1] == 0 { TUDO } else { cabe(ponta(sinc[1], acesso[1]), qual) };
                        l.descarta(imagem, faixa(&b.Subresources, tudo, r), cabe(ponta(sinc[0], acesso[0]), qual), para);
                    }
                }
            }
        }
    }
}

fn faixa(f: &D3D12_BARRIER_SUBRESOURCE_RANGE, tudo: vk::ImageSubresourceRange, r: &Recurso) -> vk::ImageSubresourceRange {
    if f.NumMipLevels == 0 {
        if f.IndexOrFirstMipLevel == u32::MAX {
            return tudo;
        }
        let u = super::copias::Um::novo(r, f.IndexOrFirstMipLevel);
        return vk::ImageSubresourceRange { aspect_mask: u.parte, base_mip_level: u.mip, level_count: 1, base_array_layer: u.camada, layer_count: 1 };
    }
    let mut p = tudo.aspect_mask;
    if p.contains(vk::ImageAspectFlags::STENCIL) && f.NumPlanes == 1 {
        p = if f.FirstPlane == 0 { vk::ImageAspectFlags::DEPTH } else { vk::ImageAspectFlags::STENCIL };
    }
    let volume = r.desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    let (c, n) = if volume { (0, 1) } else { (f.FirstArraySlice, f.NumArraySlices.max(1)) };
    vk::ImageSubresourceRange { aspect_mask: p, base_mip_level: f.IndexOrFirstMipLevel, level_count: f.NumMipLevels, base_array_layer: c, layer_count: n }
}
