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
    static PID: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *PID.get_or_init(|| {
        let pid = procura_pid();
        if pid.is_none() {
            // Quem abre os arquivos é o serviço do Wine: aberto por outro programa que ainda roda, ele não vê este.
            tracing::warn!("o processo nao se achou na lista do sistema: sem paginas de 2 MB e sem a geometria na placa");
        }
        pid
    })
}

fn procura_pid() -> Option<u32> {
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

/// [`porta`] deste processo, lida uma vez: a libc não muda de lugar.
fn porta_libc() -> Option<usize> {
    static PORTA: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *PORTA.get_or_init(|| porta(&fs::read_to_string(format!(r"Z:\proc\{}\maps", meu_pid()?)).ok()?))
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
    let Some(porta) = porta_libc() else {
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

const GRANDE: usize = 14;

/// O jogo pediu esta memória em páginas de 2 MB: o Linux passa a dá-las já na primeira escrita, sem ninguém ter de
/// juntar depois (`VODKA_GRANDES_JA=1`). No console é assim que elas são. Gasta mais RAM onde o jogo não usa a página
/// inteira.
pub fn pedir_grandes(base: usize, len: usize) {
    static PORTA: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    let Some((a, inteiro)) = inteiras(base, len) else { return };
    let porta = *PORTA.get_or_init(|| {
        if !std::env::var("VODKA_GRANDES_JA").is_ok_and(|v| v.trim() == "1") {
            return None;
        }
        porta_libc()
    });
    let Some(porta) = porta else { return };
    // SAFETY: a faixa acabou de ser reservada; o pedido não muda conteúdo nem permissão.
    let r = unsafe { linux(porta, MADVISE, a, inteiro, GRANDE) };
    tracing::info!(mb = inteiro >> 20, r, "memoria pedida pelo jogo em paginas de 2 MB");
}

/// O mapeamento de `len` bytes em `de` passa a ser em `para`, no lugar do que havia ali. O lugar antigo fica reservado
/// e vazio: quem o mapeou ainda pode desfazê-lo sem acertar a memória de outro.
pub fn mudar_de_lugar(de: usize, para: usize, len: usize) -> bool {
    muda(de, para, len, 0)
}

/// Como [`mudar_de_lugar`], mas o lugar antigo passa a ser RAM comum, zerada.
pub fn trocar_por_ram(de: usize, para: usize, len: usize) -> bool {
    muda(de, para, len, 3)
}

/// `acesso`: as permissões do que fica no lugar antigo (0 nenhuma, 3 leitura e escrita).
fn muda(de: usize, para: usize, len: usize, acesso: usize) -> bool {
    const MMAP: usize = 9;
    const MREMAP: usize = 25;
    let Some(porta) = porta_libc() else {
        return false;
    };
    let chama = |numero: usize, a: [usize; 6]| -> isize {
        let r: isize;
        // SAFETY: `porta` é um `syscall; ret` da libc; a chamada só muda rax, rcx e r11, e as faixas são de quem chama.
        unsafe {
            std::arch::asm!("call {p}", p = in(reg) porta, inlateout("rax") numero as isize => r, in("rdi") a[0],
                in("rsi") a[1], in("rdx") a[2], in("r10") a[3], in("r8") a[4], in("r9") a[5], out("rcx") _, out("r11") _);
        }
        r
    };
    // MAYMOVE | FIXED.
    let r = chama(MREMAP, [de, len, len, 3, para, 0]);
    if r != para as isize {
        tracing::warn!(r, "o mapeamento nao mudou de lugar");
        return false;
    }
    // PRIVATE | ANONYMOUS | NORESERVE | FIXED_NOREPLACE.
    let r = chama(MMAP, [de, len, acesso, 0x10_4022, usize::MAX, 0]);
    if r != de as isize {
        tracing::warn!(r, "o lugar antigo do mapeamento nao ficou reservado");
        if acesso != 0 {
            // Quem chamou ainda usa este endereço: volta o que havia.
            chama(MREMAP, [para, len, len, 3, de, 0]);
            return false;
        }
    }
    true
}

const PREENCHE: usize = 23;
/// Páginas de 4 KB numa de 2 MB.
const PEDACOS: usize = PAGINA >> 12;
/// O mínimo já na RAM para uma janela com buracos valer a pena.
const QUASE_CHEIA: usize = PEDACOS * 3 / 4;
/// O que os buracos preenchidos podem gastar ao todo, em páginas de 4 KB.
const FOLGA: usize = (64 << 20) >> 12;

/// As janelas de 2 MB dentro de uma só área de dados anônima, com leitura e escrita.
fn janelas(mapas: &str) -> impl Iterator<Item = usize> + '_ {
    mapas
        .lines()
        .filter(|l| {
            let mut c = l.split_ascii_whitespace();
            c.nth(1) == Some("rw-p") && c.nth(2) == Some("0") && c.next().is_none()
        })
        .filter_map(faixa)
        .filter_map(|(a, b)| inteiras(a, b - a))
        .flat_map(|(a, len)| (a..a + len).step_by(PAGINA))
}

/// Junta em páginas de 2 MB os dados que o jogo já preencheu, aos poucos, enquanto ele roda
/// (`VODKA_DADOS_GRANDES=1`). As threads do jogo passavam 9% dos ciclos procurando endereços de dados.
///
/// Ficam de fora as janelas em que `vigiada` diz sim: as que são copiadas à placa por partes escritas. Numa
/// página grande, uma escrita marcaria os 2 MB, e a cópia cresceria.
pub fn juntar_dados(vigiada: fn(usize) -> bool, consultadas: fn() -> u32) {
    if std::env::var("VODKA_DADOS_GRANDES").is_ok_and(|v| v.trim() == "1") {
        let r = std::thread::Builder::new().name("vodka-paginas".into()).spawn(move || rodadas(vigiada, consultadas));
        if let Err(erro) = r {
            tracing::info!(%erro, "dados em paginas de 2 MB: sem thread, ficam como estao");
        }
    }
}

fn rodadas(vigiada: fn(usize) -> bool, consultadas: fn() -> u32) {
    use std::{collections::{HashMap, HashSet}, thread::sleep, time::Duration};
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
    // SAFETY: a própria thread.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST) };
    let Some(pid) = meu_pid() else { return };
    let mapas = || fs::read_to_string(format!(r"Z:\proc\{pid}\maps"));
    let Some(porta) = mapas().ok().and_then(|m| porta(&m)) else { return };
    let Ok(mut presentes) = fs::File::open(format!(r"Z:\proc\{pid}\pagemap")) else { return };
    // Quantas vezes o Linux recusou cada uma: insistir faz ele remexer a RAM à toa.
    let (mut feitas, mut negadas, mut folga) = (HashSet::new(), HashMap::<usize, u8>::new(), FOLGA);
    // Sem blocos de 2 MB livres, o Linux remexe a RAM a cada pedido e recusa: depois de tantas recusas seguidas
    // a rodada acaba, e a próxima demora o dobro.
    const SEGUIDAS: u32 = 16;
    let mut pausa = 1;
    sleep(Duration::from_secs(25));
    for rodada in 0u32.. {
        // O jogo devolve e pede memória de novo: de tempos em tempos, tudo é visto outra vez.
        if rodada % 16 == 15 {
            feitas.clear();
            negadas.clear();
        }
        let antes = std::time::Instant::now();
        let Ok(mapa) = mapas() else { return };
        let (mut juntas, mut recusadas, mut puladas, mut erro, mut seguidas) = (0, 0, 0, 0, 0);
        for p in janelas(&mapa) {
            if feitas.contains(&p) || negadas.get(&p).is_some_and(|&n| n > 1) {
                continue;
            }
            if vigiada(p) {
                puladas += 1;
                continue;
            }
            let mut lido = [0u8; PEDACOS * 8];
            if presentes.seek(SeekFrom::Start((p >> 12) as u64 * 8)).is_err() || presentes.read_exact(&mut lido).is_err() {
                continue;
            }
            let cheios = lido.chunks_exact(8).filter(|e| e[7] & 0x80 != 0).count();
            let buracos = PEDACOS - cheios;
            if cheios < QUASE_CHEIA || buracos > folga {
                continue;
            }
            // SAFETY: preencher só dá páginas zeradas ao que ainda não tem nenhuma, e juntar não muda conteúdo
            // nem permissão; se a área mudou desde a leitura do mapa, o Linux recusa.
            let r = unsafe {
                match linux(porta, MADVISE, p, PAGINA, PREENCHE) {
                    0 => linux(porta, MADVISE, p, PAGINA, COLLAPSE),
                    e => e,
                }
            };
            if r == 0 {
                (juntas, folga) = (juntas + 1, folga - buracos);
                feitas.insert(p);
                seguidas = 0;
            } else {
                (recusadas, erro) = (recusadas + 1, r);
                *negadas.entry(p).or_default() += 1;
                seguidas += 1;
                if seguidas == SEGUIDAS {
                    break;
                }
            }
            // Cada uma segura a memória do processo por um instante: nunca em rajada.
            sleep(Duration::from_millis(2));
        }
        if juntas + recusadas != 0 {
            let ms = antes.elapsed().as_secs_f32() * 1e3;
            let gastos_mb = (FOLGA - folga) >> 8;
            tracing::info!(juntas, recusadas, erro, puladas, consultadas = consultadas(), gastos_mb, ms, "dados em paginas de 2 MB");
        }
        // Quase tudo se junta nas primeiras; depois só o que o jogo pedir de novo.
        pausa = if seguidas == SEGUIDAS { (pausa * 2).min(16) } else { 1 };
        sleep(Duration::from_secs(if rodada < 4 { 20 } else { 60 } * pausa));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pagina_trocada_por_ram_volta_com_o_que_tinha() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc};
        const N: usize = 4096;
        // SAFETY: duas reservas novas, usadas só aqui.
        unsafe {
            let aqui = VirtualAlloc(std::ptr::null(), 3 * N, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE).cast::<u8>();
            let lado = VirtualAlloc(std::ptr::null(), 3 * N, MEM_RESERVE, PAGE_NOACCESS).cast::<u8>();
            assert!(!aqui.is_null() && !lado.is_null());
            aqui.write_bytes(7, 3 * N);
            let (meio, ao_lado) = (aqui.add(N), lado.add(N));
            assert!(trocar_por_ram(meio as usize, ao_lado as usize, N));
            assert_eq!((aqui.add(N - 1).read(), meio.read(), aqui.add(2 * N).read()), (7, 0, 7));
            assert_eq!(ao_lado.read(), 7);
            meio.write(9);
            ao_lado.write(8);
            assert_eq!((meio.read(), ao_lado.read()), (9, 8));
            assert!(mudar_de_lugar(ao_lado as usize, meio as usize, N));
            assert_eq!((meio.read(), meio.add(1).read()), (8, 7));
            // E de novo, no mesmo lugar.
            assert!(trocar_por_ram(meio as usize, ao_lado as usize, N));
            assert_eq!((meio.read(), ao_lado.read()), (0, 8));
        }
    }

    #[test]
    fn so_paginas_inteiras() {
        assert_eq!(inteiras(0x1000, PAGINA), None);
        assert_eq!(inteiras(0x1000, 2 * PAGINA), Some((PAGINA, PAGINA)));
        assert_eq!(inteiras(PAGINA, 3 * PAGINA + 5), Some((PAGINA, 3 * PAGINA)));
        assert_eq!(inteiras(usize::MAX - 5, 3), None);
    }

    #[test]
    fn so_dados_anonimos_de_uma_area() {
        let m = "00400000-00900000 rw-p 00000000 00:00 0 \n00a00000-00e00000 r--p 00000000 00:00 0 \n\
                 01000000-01200000 rw-p 00000000 00:00 0                          [heap]\n\
                 01400000-01600000 rw-s 00000000 00:01 7 /memfd:x\n01601000-01a00000 rw-p 00000000 00:00 0\n";
        assert_eq!(janelas(m).collect::<Vec<_>>(), [0x40_0000, 0x60_0000, 0x180_0000]);
    }

    #[test]
    fn le_uma_linha_do_mapa() {
        assert_eq!(faixa("7b618e828000-7b618e9c0000 r-xp 00028000 103:02 1 /libc.so.6"), Some((0x7b61_8e82_8000, 0x7b61_8e9c_0000)));
        assert_eq!(faixa("Rss: 4 kB"), None);
    }
}
