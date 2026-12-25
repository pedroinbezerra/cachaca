//! O código do jogo e o nosso em páginas de 2 MB.
//!
//! O código quente do jogo ocupa quase duas mil páginas de 4 KB, muito além
//! do que o processador guarda à mão: as threads do jogo passavam 9% dos
//! ciclos paradas só traduzindo endereços de código. Em páginas de 2 MB são
//! umas dezesseis. Vale só para o código, já inteiro na RAM: não gasta mais
//! memória e não mexe nas páginas dos dados.
//!
//! O pedido é o `MADV_COLLAPSE` do Linux, que não depende do ajuste de huge
//! pages do sistema. O Proton intercepta o `syscall` feito de código
//! Windows, então ele é chamado de dentro da libc nativa. `Z:\proc\self` é o
//! wineserver: o nosso pid é o do processo em cuja memória está o nosso
//! número. Fora do Linux, ou se algo faltar, nada muda.
//! `VODKA_CODIGO_GRANDE=0` desliga.

use std::fs;
use std::io::{Read, Seek, SeekFrom};

const PAGINA: usize = 2 << 20;
const MADVISE: usize = 28;
const COLLAPSE: usize = 25;

/// As páginas de 2 MB que cabem inteiras na faixa.
fn inteiras(base: usize, len: usize) -> Option<(usize, usize)> {
    let a = base.checked_add(PAGINA - 1)? & !(PAGINA - 1);
    let b = base.checked_add(len)? & !(PAGINA - 1);
    (b > a).then(|| (a, b - a))
}

fn faixa(linha: &str) -> Option<(usize, usize)> {
    let (a, b) = linha.split(' ').next()?.split_once('-')?;
    Some((usize::from_str_radix(a, 16).ok()?, usize::from_str_radix(b, 16).ok()?))
}

fn meu_pid() -> Option<u32> {
    let mut marca = Box::new([0u64; 2]);
    let onde = marca.as_ptr() as u64;
    *marca = [0x9e37_79b9_7f4a_7c15 ^ onde, u64::from(std::process::id()) << 32 | 0x5eed];
    // Quem lê é o sistema, pelo endereço: o número tem de estar mesmo na memória.
    std::hint::black_box(&mut marca);
    for d in fs::read_dir(r"Z:\proc").ok()?.flatten() {
        let Ok(pid) = d.file_name().to_string_lossy().parse::<u32>() else { continue };
        let Ok(mut f) = fs::File::open(format!(r"Z:\proc\{pid}\mem")) else { continue };
        let mut lido = [0u8; 16];
        if f.seek(SeekFrom::Start(onde)).is_ok()
            && f.read_exact(&mut lido).is_ok()
            && lido[..8] == marca[0].to_le_bytes()
            && lido[8..] == marca[1].to_le_bytes()
        {
            return Some(pid);
        }
    }
    None
}

/// Um `syscall; ret` da libc nativa deste processo.
fn porta(mapas: &str) -> Option<usize> {
    mapas.lines().filter(|l| l.contains(" r-xp ") && l.contains("/libc.so")).filter_map(faixa).find_map(|(a, b)| {
        // SAFETY: a faixa está mapeada com leitura neste processo, e a libc nunca é desmapeada.
        let codigo = unsafe { std::slice::from_raw_parts(a as *const u8, b - a) };
        codigo.windows(3).position(|w| w == [0x0f, 0x05, 0xc3]).map(|i| a + i)
    })
}

/// # Safety
/// `porta` é um `syscall; ret`, e a chamada é válida para o Linux.
unsafe fn linux(porta: usize, numero: usize, a: usize, b: usize, c: usize) -> isize {
    let r: isize;
    // SAFETY: a chamada só muda rax, rcx e r11.
    unsafe {
        std::arch::asm!("call {p}", p = in(reg) porta, inlateout("rax") numero as isize => r,
            in("rdi") a, in("rsi") b, in("rdx") c, out("rcx") _, out("r11") _);
    }
    r
}

/// As seções de código de um módulo já mapeado.
///
/// # Safety
/// `base` é a base de um módulo mapeado pelo Windows.
unsafe fn codigo(base: usize) -> Vec<(usize, usize)> {
    // SAFETY: os cabeçalhos de um módulo mapeado são legíveis.
    unsafe {
        let u32_em = |a: usize| (a as *const u32).read_unaligned();
        let u16_em = |a: usize| (a as *const u16).read_unaligned();
        let pe = base + u32_em(base + 0x3c) as usize;
        let secoes = pe + 24 + u16_em(pe + 20) as usize;
        (0..u16_em(pe + 6) as usize)
            .map(|i| secoes + i * 40)
            .filter(|s| u32_em(s + 36) & 0x2000_0000 != 0)
            .map(|s| (base + u32_em(s + 12) as usize, u32_em(s + 8) as usize))
            .collect()
    }
}

/// Junta em páginas de 2 MB o código dos módulos, antes de o jogo começar.
///
/// # Safety
/// Cada base é a de um módulo mapeado pelo Windows que não é descarregado durante a chamada.
pub unsafe fn juntar_codigo(modulos: &[(&str, usize)]) {
    if std::env::var("VODKA_CODIGO_GRANDE").is_ok_and(|v| v.trim() == "0") {
        tracing::info!("codigo em paginas de 2 MB: desligado");
        return;
    }
    let Some(porta) = meu_pid().and_then(|p| fs::read_to_string(format!(r"Z:\proc\{p}\maps")).ok()).and_then(|m| porta(&m))
    else {
        tracing::info!("codigo em paginas de 2 MB: sem acesso ao Linux, fica como esta");
        return;
    };
    for &(nome, base) in modulos {
        let antes = std::time::Instant::now();
        let (mut juntas, mut recusadas, mut erro) = (0, 0, 0);
        // SAFETY: garantido por quem chama.
        for (a, len) in unsafe { codigo(base) }.into_iter().filter_map(|(a, l)| inteiras(a, l)) {
            // Uma de cada vez: uma recusa não perde as outras.
            for p in (a..a + len).step_by(PAGINA) {
                // SAFETY: a faixa está mapeada; juntar não muda conteúdo nem permissão.
                match unsafe { linux(porta, MADVISE, p, PAGINA, COLLAPSE) } {
                    0 => juntas += 1,
                    e => (recusadas, erro) = (recusadas + 1, e),
                }
            }
        }
        tracing::info!(nome, juntas, recusadas, erro, ms = antes.elapsed().as_secs_f32() * 1e3, "codigo em paginas de 2 MB");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn so_paginas_inteiras() {
        assert_eq!(inteiras(0x1000, PAGINA), None);
        assert_eq!(inteiras(0x1000, 2 * PAGINA), Some((PAGINA, PAGINA)));
        assert_eq!(inteiras(PAGINA, 3 * PAGINA + 5), Some((PAGINA, 3 * PAGINA)));
        assert_eq!(inteiras(usize::MAX - 5, 3), None);
    }

    #[test]
    fn le_uma_linha_do_mapa() {
        assert_eq!(faixa("7b618e828000-7b618e9c0000 r-xp 00028000 103:02 1 /libc.so.6"), Some((0x7b61_8e82_8000, 0x7b61_8e9c_0000)));
        assert_eq!(faixa("Rss: 4 kB"), None);
    }
}
