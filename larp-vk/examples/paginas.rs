//! Sonda: um programa Windows no Proton consegue juntar o próprio código em páginas de 2 MB (MADV_COLLAPSE)?
//! O Proton intercepta `syscall` feito de código Windows; de dentro da libc nativa ele passa. `Z:\proc\self` é o
//! wineserver: o pid certo é o do processo em cuja memória está o nosso número.
#[cfg(windows)]
mod sonda {
    use std::{arch::asm, fs, io::{Read, Seek, SeekFrom}, time::Instant};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(a: *mut u8, n: usize, t: u32, p: u32) -> *mut u8;
        fn VirtualProtect(a: *mut u8, n: usize, p: u32, o: *mut u32) -> i32;
    }
    fn faixa(l: &str) -> Option<(usize, usize)> {
        let (a, b) = l.split(' ').next()?.split_once('-')?;
        Some((usize::from_str_radix(a, 16).ok()?, usize::from_str_radix(b, 16).ok()?))
    }
    fn meu_pid() -> Option<u32> {
        let marca = Box::new([0x9e37_79b9_7f4a_7c15u64 ^ std::process::id() as u64, &raw const *Box::leak(Box::new(0u8)) as u64]);
        let onde = marca.as_ptr() as u64;
        for d in fs::read_dir(r"Z:\proc").ok()?.flatten() {
            let Ok(pid) = d.file_name().to_string_lossy().parse::<u32>() else { continue };
            let Ok(mut f) = fs::File::open(format!(r"Z:\proc\{pid}\mem")) else { continue };
            let mut b = [0u8; 16];
            if f.seek(SeekFrom::Start(onde)).is_ok() && f.read_exact(&mut b).is_ok() && b[..8] == marca[0].to_le_bytes() && b[8..] == marca[1].to_le_bytes() { return Some(pid); }
        }
        None
    }
    fn porta(pid: u32) -> Option<usize> {
        let maps = fs::read_to_string(format!(r"Z:\proc\{pid}\maps")).ok()?;
        for (a, b) in maps.lines().filter(|l| l.contains(" r-xp ") && l.contains("libc.so")).filter_map(faixa) {
            let s = unsafe { std::slice::from_raw_parts(a as *const u8, b - a) };
            if let Some(i) = s.windows(3).position(|w| w == [0x0f, 0x05, 0xc3]) { return Some(a + i); }
        }
        None
    }
    unsafe fn linux(g: usize, n: usize, a: usize, b: usize, c: usize) -> isize {
        let r: isize;
        unsafe { asm!("call {g}", g = in(reg) g, inlateout("rax") n as isize => r, in("rdi") a, in("rsi") b, in("rdx") c, out("rcx") _, out("r11") _) };
        r
    }
    fn grandes(pid: u32, a: usize) -> String {
        let s = fs::read_to_string(format!(r"Z:\proc\{pid}\smaps")).unwrap_or_default(); let (mut ok, mut o) = (false, String::new());
        for l in s.lines() {
            if let Some((x, y)) = faixa(l) { ok = a >= x && a < y; if ok { o += l; } }
            if ok && (l.starts_with("AnonHuge") || l.starts_with("Rss")) { o += " | "; o += l; }
        }
        o
    }
    pub fn main() {
        let t = Instant::now(); let pid = meu_pid(); println!("pid {pid:?} em {:?}", t.elapsed()); let Some(pid) = pid else { return };
        let g = porta(pid); println!("porta {g:x?}"); let Some(g) = g else { return };
        unsafe {
            println!("getpid {}", linux(g, 39, 0, 0, 0));
            let n = 16 << 20; let p = VirtualAlloc(std::ptr::null_mut(), n, 0x3000, 4);
            for i in (0..n).step_by(4096) { *p.add(i) = 0xc3; }
            let mut o = 0; println!("protege {}", VirtualProtect(p, n, 0x20, &mut o));
            let a = (p as usize + 0x1f_ffff) & !0x1f_ffff; let m = (p as usize + n - a) & !0x1f_ffff;
            let t = Instant::now(); let r = linux(g, 28, a, m, 25);
            println!("collapse {r} em {:?} para {} MB: {}", t.elapsed(), m >> 20, grandes(pid, a));
            let f: extern "system" fn() = std::mem::transmute(a); f(); println!("codigo executa");
            println!("proprio exe: {}", grandes(pid, main as *const () as usize));
        }
    }
}
fn main() { #[cfg(windows)] sonda::main(); }
