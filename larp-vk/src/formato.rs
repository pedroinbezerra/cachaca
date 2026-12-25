//! Os formatos do jogo (números da DXGI) nos do Vulkan.
use ash::vk::{Format as F, ImageAspectFlags as A};

/// O formato de um recurso ou de uma view. `profundidade` escolhe, nos sem
/// tipo, o formato de um alvo de profundidade.
pub fn formato(dxgi: u32, profundidade: bool) -> Option<F> {
    Some(match dxgi {
        39 if profundidade => F::D32_SFLOAT,
        53 if profundidade => F::D16_UNORM,
        1 | 2 => F::R32G32B32A32_SFLOAT,
        3 => F::R32G32B32A32_UINT,
        4 => F::R32G32B32A32_SINT,
        5 | 6 => F::R32G32B32_SFLOAT,
        7 => F::R32G32B32_UINT,
        8 => F::R32G32B32_SINT,
        9 | 10 => F::R16G16B16A16_SFLOAT,
        11 => F::R16G16B16A16_UNORM,
        12 => F::R16G16B16A16_UINT,
        13 => F::R16G16B16A16_SNORM,
        14 => F::R16G16B16A16_SINT,
        15 | 16 => F::R32G32_SFLOAT,
        17 => F::R32G32_UINT,
        18 => F::R32G32_SINT,
        19..=22 => F::D32_SFLOAT_S8_UINT,
        23 | 24 => F::A2B10G10R10_UNORM_PACK32,
        25 => F::A2B10G10R10_UINT_PACK32,
        26 => F::B10G11R11_UFLOAT_PACK32,
        27 | 28 => F::R8G8B8A8_UNORM,
        29 => F::R8G8B8A8_SRGB,
        30 => F::R8G8B8A8_UINT,
        31 => F::R8G8B8A8_SNORM,
        32 => F::R8G8B8A8_SINT,
        33 | 34 => F::R16G16_SFLOAT,
        35 => F::R16G16_UNORM,
        36 => F::R16G16_UINT,
        37 => F::R16G16_SNORM,
        38 => F::R16G16_SINT,
        40 => F::D32_SFLOAT,
        39 | 41 => F::R32_SFLOAT,
        42 => F::R32_UINT,
        43 => F::R32_SINT,
        44..=47 => F::D24_UNORM_S8_UINT,
        48 | 49 => F::R8G8_UNORM,
        50 => F::R8G8_UINT,
        51 => F::R8G8_SNORM,
        52 => F::R8G8_SINT,
        55 => F::D16_UNORM,
        53 | 54 => F::R16_SFLOAT,
        56 => F::R16_UNORM,
        57 => F::R16_UINT,
        58 => F::R16_SNORM,
        59 => F::R16_SINT,
        60 | 61 => F::R8_UNORM,
        62 => F::R8_UINT,
        63 => F::R8_SNORM,
        64 => F::R8_SINT,
        65 => F::A8_UNORM_KHR,
        67 => F::E5B9G9R9_UFLOAT_PACK32,
        70 | 71 => F::BC1_RGBA_UNORM_BLOCK,
        72 => F::BC1_RGBA_SRGB_BLOCK,
        73 | 74 => F::BC2_UNORM_BLOCK,
        75 => F::BC2_SRGB_BLOCK,
        76 | 77 => F::BC3_UNORM_BLOCK,
        78 => F::BC3_SRGB_BLOCK,
        79 | 80 => F::BC4_UNORM_BLOCK,
        81 => F::BC4_SNORM_BLOCK,
        82 | 83 => F::BC5_UNORM_BLOCK,
        84 => F::BC5_SNORM_BLOCK,
        85 => F::R5G6B5_UNORM_PACK16,
        86 => F::A1R5G5B5_UNORM_PACK16,
        // Os X8 leem alfa 1 pela ordem da view (`ordem`).
        87 | 88 | 90 | 92 => F::B8G8R8A8_UNORM,
        91 | 93 => F::B8G8R8A8_SRGB,
        94 | 95 => F::BC6H_UFLOAT_BLOCK,
        96 => F::BC6H_SFLOAT_BLOCK,
        97 | 98 => F::BC7_UNORM_BLOCK,
        99 => F::BC7_SRGB_BLOCK,
        115 => F::A4R4G4B4_UNORM_PACK16,
        _ => return None,
    })
}

/// Bytes de um elemento (ou bloco) e o lado do bloco.
pub fn elemento(f: F) -> (u32, u32) {
    match f {
        F::BC1_RGBA_UNORM_BLOCK | F::BC1_RGBA_SRGB_BLOCK | F::BC4_UNORM_BLOCK | F::BC4_SNORM_BLOCK => (8, 4),
        f if comprimido(f) => (16, 4),
        F::R32G32B32A32_SFLOAT | F::R32G32B32A32_UINT | F::R32G32B32A32_SINT => (16, 1),
        F::R32G32B32_SFLOAT | F::R32G32B32_UINT | F::R32G32B32_SINT => (12, 1),
        F::R16G16B16A16_SFLOAT | F::R16G16B16A16_UNORM | F::R16G16B16A16_UINT | F::R16G16B16A16_SNORM
        | F::R16G16B16A16_SINT | F::R32G32_SFLOAT | F::R32G32_UINT | F::R32G32_SINT => (8, 1),
        F::R8G8_UNORM | F::R8G8_UINT | F::R8G8_SNORM | F::R8G8_SINT | F::R16_SFLOAT | F::R16_UNORM
        | F::R16_UINT | F::R16_SNORM | F::R16_SINT | F::D16_UNORM | F::R5G6B5_UNORM_PACK16 | F::A1R5G5B5_UNORM_PACK16
        | F::A4R4G4B4_UNORM_PACK16 => (2, 1),
        F::A8_UNORM_KHR | F::R8_UNORM | F::R8_UINT | F::R8_SNORM | F::R8_SINT => (1, 1),
        _ => (4, 1),
    }
}

pub fn comprimido(f: F) -> bool {
    (F::BC1_RGB_UNORM_BLOCK.as_raw()..=F::BC7_SRGB_BLOCK.as_raw()).contains(&f.as_raw())
}

/// As partes de uma imagem desse formato.
pub fn partes(f: F) -> A {
    match f {
        F::D32_SFLOAT | F::D16_UNORM => A::DEPTH,
        F::D32_SFLOAT_S8_UINT | F::D24_UNORM_S8_UINT => A::DEPTH | A::STENCIL,
        _ => A::COLOR,
    }
}

/// A parte que uma view de leitura vê: os formatos X..G8 leem o estêncil.
pub fn parte_lida(dxgi: u32, f: F) -> A {
    if matches!(dxgi, 22 | 47) { A::STENCIL } else { partes(f) & (A::COLOR | A::DEPTH) }
}

/// De onde vem cada componente que o jogo espera, quando o Vulkan os guarda
/// em outro lugar: alfa sozinho, X8 e o estêncil, que lá fica no verde.
pub fn ordem(dxgi: u32, f: F) -> [ash::vk::ComponentSwizzle; 4] {
    use ash::vk::ComponentSwizzle as C;
    match dxgi {
        65 if f != F::A8_UNORM_KHR => [C::ZERO, C::ZERO, C::ZERO, C::R],
        88 | 92 | 93 => [C::R, C::G, C::B, C::ONE],
        22 | 47 => [C::ZERO, C::R, C::ZERO, C::ZERO],
        _ => [C::R, C::G, C::B, C::A],
    }
}

/// Os formatos em que uma imagem `dxgi` pode ser vista: com a lista, AMD e Intel
/// mantêm a compressão da imagem. Uma sem tipo aceita a família inteira; uma com
/// tipo, ela mesma e o par sRGB.
pub fn vistas(dxgi: u32) -> &'static [F] {
    static TODAS: std::sync::LazyLock<Vec<Vec<F>>> = std::sync::LazyLock::new(|| (0..=115).map(monta_vistas).collect());
    TODAS.get(dxgi as usize).map_or(&[], |v| v)
}
fn monta_vistas(dxgi: u32) -> Vec<F> {
    const FAMILIAS: [(u32, u32); 20] = [(1, 4), (5, 8), (9, 14), (15, 18), (23, 25), (27, 32), (33, 38), (39, 43), (48, 52), (53, 59), (60, 65), (70, 72), (73, 75), (76, 78), (79, 81), (82, 84), (87, 93), (94, 96), (97, 99), (26, 26)];
    // 42 e 67: a placa não escreve em 67, e o jogo escreve pelos inteiros.
    const PARES: [(u32, u32); 8] = [(42, 67), (28, 29), (71, 72), (74, 75), (77, 78), (87, 91), (88, 93), (98, 99)];
    let sem_tipo = matches!(dxgi, 1 | 5 | 9 | 15 | 23 | 27 | 33 | 39 | 48 | 53 | 60 | 70 | 73 | 76 | 79 | 82 | 90 | 92 | 94 | 97);
    let mut v: Vec<F> = match FAMILIAS.iter().find(|f| sem_tipo && (f.0..=f.1).contains(&dxgi)) {
        // 40, 55 e 89 não são vistas de cor.
        Some(&(a, b)) => (a..=b).filter(|d| !matches!(d, 40 | 55 | 89)).filter_map(|d| formato(d, false)).collect(),
        None => PARES.iter().find(|p| p.0 == dxgi || p.1 == dxgi).map_or(vec![dxgi], |p| vec![p.0, p.1]).into_iter().filter_map(|d| formato(d, false)).collect(),
    };
    v.sort_unstable_by_key(|f| f.as_raw());
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toda_vista_tem_o_tamanho_da_imagem() {
        for d in (1..=115).filter(|d| formato(*d, false).is_some_and(|f| partes(f) == A::COLOR)) {
            let (f, v) = (formato(d, false).unwrap(), vistas(d));
            assert!(v.contains(&f), "{d}");
            assert!(v.iter().all(|x| elemento(*x) == elemento(f)), "{d}: {v:?}");
        }
        assert_eq!(vistas(28), [F::R8G8B8A8_UNORM, F::R8G8B8A8_SRGB]);
        assert_eq!(vistas(27).len(), 5);
    }
}
