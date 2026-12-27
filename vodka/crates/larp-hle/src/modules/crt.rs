//! The C runtime's memory routines the title imports, in AVX2.
//!
//! Wine's own copy 16 bytes a store and align and finish with single string
//! instructions, which modern processors run in microcode; the title calls
//! them from every one of its threads. These answer for any size and overlap
//! (`memcpy` is `memmove`, as in Microsoft's runtime), touch no byte outside
//! the ranges asked for, and use only the registers a Windows x64 call may
//! change. Without AVX2, or with `VODKA_MEMORIA_RAPIDA=0`, the host's are used.

use super::HleModule;
use crate::registry::HleExport;

core::arch::global_asm!(
    ".section .text,\"xr\"",
    ".p2align 5",
    ".globl vodka_memmove",
    ".def vodka_memmove; .scl 2; .type 32; .endef",
    "vodka_memmove:",
    "mov rax, rcx",
    "cmp r8, 16",
    "jbe 20f",
    "cmp r8, 32",
    "jbe 16f",
    "cmp r8, 64",
    "jbe 15f",
    "vmovdqu ymm4, [rdx]",
    "vmovdqu ymm5, [rdx + r8 - 32]",
    "cmp r8, 128",
    "jbe 14f",
    // The destination begins inside the source: from the end down.
    "mov r9, rcx",
    "sub r9, rdx",
    "cmp r9, r8",
    "jb 6f",
    // Up, stores aligned; the first and last 32 bytes, read above, go last.
    "lea r10, [rcx + r8 - 32]",
    "mov r11, rcx",
    "neg r11",
    "and r11, 31",
    "add rdx, r11",
    "add r11, rcx",
    "2:",
    "lea r9, [r11 + 128]",
    "cmp r9, r10",
    "ja 3f",
    "vmovdqu ymm0, [rdx]",
    "vmovdqu ymm1, [rdx + 32]",
    "vmovdqu ymm2, [rdx + 64]",
    "vmovdqu ymm3, [rdx + 96]",
    "vmovdqa [r11], ymm0",
    "vmovdqa [r11 + 32], ymm1",
    "vmovdqa [r11 + 64], ymm2",
    "vmovdqa [r11 + 96], ymm3",
    "add rdx, 128",
    "mov r11, r9",
    "jmp 2b",
    "3:",
    "cmp r11, r10",
    "jae 5f",
    "vmovdqu ymm0, [rdx]",
    "vmovdqa [r11], ymm0",
    "add rdx, 32",
    "add r11, 32",
    "jmp 3b",
    // Down; `rdx` is the source's distance from the destination.
    "6:",
    "sub rdx, rcx",
    "lea r10, [rcx + r8 - 32]",
    "lea r11, [rcx + r8]",
    "and r11, -32",
    "7:",
    "lea r9, [r11 - 128]",
    "cmp r9, rcx",
    "jb 8f",
    "vmovdqu ymm0, [r9 + rdx]",
    "vmovdqu ymm1, [r9 + rdx + 32]",
    "vmovdqu ymm2, [r9 + rdx + 64]",
    "vmovdqu ymm3, [r9 + rdx + 96]",
    "vmovdqa [r9 + 96], ymm3",
    "vmovdqa [r9 + 64], ymm2",
    "vmovdqa [r9 + 32], ymm1",
    "vmovdqa [r9], ymm0",
    "mov r11, r9",
    "jmp 7b",
    "8:",
    "lea r9, [r11 - 32]",
    "cmp r9, rcx",
    "jbe 5f",
    "vmovdqu ymm0, [r9 + rdx]",
    "vmovdqa [r9], ymm0",
    "mov r11, r9",
    "jmp 8b",
    "5:",
    "vmovdqu [r10], ymm5",
    "vmovdqu [rax], ymm4",
    "vzeroupper",
    "ret",
    // 65 to 128.
    "14:",
    "vmovdqu ymm0, [rdx + 32]",
    "vmovdqu ymm1, [rdx + r8 - 64]",
    "vmovdqu [rcx], ymm4",
    "vmovdqu [rcx + 32], ymm0",
    "vmovdqu [rcx + r8 - 64], ymm1",
    "vmovdqu [rcx + r8 - 32], ymm5",
    "vzeroupper",
    "ret",
    // 33 to 64.
    "15:",
    "vmovdqu ymm0, [rdx]",
    "vmovdqu ymm1, [rdx + r8 - 32]",
    "vmovdqu [rcx], ymm0",
    "vmovdqu [rcx + r8 - 32], ymm1",
    "vzeroupper",
    "ret",
    // 17 to 32.
    "16:",
    "movdqu xmm0, [rdx]",
    "movdqu xmm1, [rdx + r8 - 16]",
    "movdqu [rcx], xmm0",
    "movdqu [rcx + r8 - 16], xmm1",
    "ret",
    "20:",
    "cmp r8, 8",
    "jb 21f",
    "mov r9, [rdx]",
    "mov r10, [rdx + r8 - 8]",
    "mov [rcx], r9",
    "mov [rcx + r8 - 8], r10",
    "ret",
    "21:",
    "cmp r8, 4",
    "jb 22f",
    "mov r9d, [rdx]",
    "mov r10d, [rdx + r8 - 4]",
    "mov [rcx], r9d",
    "mov [rcx + r8 - 4], r10d",
    "ret",
    // 1 to 3: the first, the middle and the last.
    "22:",
    "test r8, r8",
    "jz 23f",
    "mov r11, r8",
    "shr r11, 1",
    "movzx r9d, byte ptr [rdx]",
    "movzx r10d, byte ptr [rdx + r8 - 1]",
    "movzx edx, byte ptr [rdx + r11]",
    "mov [rcx + r11], dl",
    "mov [rcx + r8 - 1], r10b",
    "mov [rcx], r9b",
    "23:",
    "ret",
    ".p2align 5",
    ".globl vodka_memset",
    ".def vodka_memset; .scl 2; .type 32; .endef",
    "vodka_memset:",
    "mov rax, rcx",
    "movzx edx, dl",
    "movabs r9, 0x0101010101010101",
    "imul r9, rdx",
    "cmp r8, 16",
    "jbe 40f",
    "vmovq xmm0, r9",
    "vpbroadcastq ymm0, xmm0",
    "cmp r8, 32",
    "jbe 36f",
    "vmovdqu [rcx], ymm0",
    "vmovdqu [rcx + r8 - 32], ymm0",
    "cmp r8, 64",
    "jbe 35f",
    // What lies between them, stores aligned.
    "lea r10, [rcx + r8 - 32]",
    "lea r11, [rcx + 32]",
    "and r11, -32",
    "32:",
    "lea r9, [r11 + 128]",
    "cmp r9, r10",
    "ja 33f",
    "vmovdqa [r11], ymm0",
    "vmovdqa [r11 + 32], ymm0",
    "vmovdqa [r11 + 64], ymm0",
    "vmovdqa [r11 + 96], ymm0",
    "mov r11, r9",
    "jmp 32b",
    "33:",
    "cmp r11, r10",
    "jae 35f",
    "vmovdqa [r11], ymm0",
    "add r11, 32",
    "jmp 33b",
    "35:",
    "vzeroupper",
    "ret",
    "36:",
    "vmovdqu [rcx], xmm0",
    "vmovdqu [rcx + r8 - 16], xmm0",
    "vzeroupper",
    "ret",
    "40:",
    "cmp r8, 8",
    "jb 41f",
    "mov [rcx], r9",
    "mov [rcx + r8 - 8], r9",
    "ret",
    "41:",
    "cmp r8, 4",
    "jb 42f",
    "mov [rcx], r9d",
    "mov [rcx + r8 - 4], r9d",
    "ret",
    "42:",
    "test r8, r8",
    "jz 43f",
    "mov r11, r8",
    "shr r11, 1",
    "mov [rcx], dl",
    "mov [rcx + r11], dl",
    "mov [rcx + r8 - 1], dl",
    "43:",
    "ret",
);

unsafe extern "system" {
    fn vodka_memmove(to: *mut u8, from: *const u8, len: usize) -> *mut u8;
    fn vodka_memset(to: *mut u8, byte: i32, len: usize) -> *mut u8;
}

pub(crate) fn module() -> HleModule {
    let on = std::arch::is_x86_feature_detected!("avx2");
    let export = |name, address| HleExport { name, address };
    let copy = vodka_memmove as *const () as usize;
    HleModule {
        name: "crt",
        dlls: &["vcruntime140.dll"],
        exports: if on {
            vec![export("memcpy", copy), export("memmove", copy), export("memset", vodka_memset as *const () as usize)]
        } else {
            Vec::new()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LENS: std::ops::Range<usize> = 0..700;

    fn noise(n: usize) -> Vec<u8> {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    #[test]
    fn copies_every_length_and_alignment_and_nothing_else() {
        let from = noise(900);
        for len in LENS.chain([4096, 4097, 70_001]) {
            let big = noise(len + 200);
            let from = if len < 700 { &from } else { &big };
            for (a, b) in (0..33).map(|i| (i, i * 7 % 33)) {
                let mut to = vec![0xA5u8; len + 100];
                // SAFETY: both ranges lie in their vectors.
                let r = unsafe { vodka_memmove(to.as_mut_ptr().add(b), from.as_ptr().add(a), len) };
                assert_eq!(r, unsafe { to.as_mut_ptr().add(b) });
                assert!(to[b..b + len] == from[a..a + len], "{len} {a} {b}");
                assert!(to[..b].iter().chain(&to[b + len..]).all(|&x| x == 0xA5), "{len} {a} {b}");
            }
        }
    }

    #[test]
    fn moves_over_itself_either_way() {
        let first = noise(1600);
        for len in LENS {
            for by in [0, 1, 3, 8, 15, 16, 17, 31, 32, 33, 64, 100, 127, 128, 129, 300] {
                for (a, b) in [(40, 40 + by), (40 + by, 40)] {
                    let (mut ours, mut theirs) = (first.clone(), first.clone());
                    theirs.copy_within(a..a + len, b);
                    let p = ours.as_mut_ptr();
                    // SAFETY: both ranges lie in the vector.
                    unsafe { vodka_memmove(p.add(b), p.add(a), len) };
                    assert!(ours == theirs, "{len} {a} {b}");
                }
            }
        }
    }

    #[test]
    fn fills_every_length_and_nothing_else() {
        for len in LENS {
            for at in 0..33 {
                let mut to = vec![0xA5u8; len + 100];
                // SAFETY: the range lies in the vector. Only the low byte counts.
                let r = unsafe { vodka_memset(to.as_mut_ptr().add(at), 0x137, len) };
                assert_eq!(r, unsafe { to.as_mut_ptr().add(at) });
                assert!(to[at..at + len].iter().all(|&x| x == 0x37), "{len} {at}");
                assert!(to[..at].iter().chain(&to[at + len..]).all(|&x| x == 0xA5), "{len} {at}");
            }
        }
    }

    #[test]
    #[ignore = "a measurement"]
    fn against_the_hosts() {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
        type Copy = unsafe extern "system" fn(*mut u8, *const u8, usize) -> *mut u8;
        // SAFETY: the host's runtime, whose memcpy has this signature.
        let host: Copy = unsafe { std::mem::transmute(GetProcAddress(LoadLibraryA(c"ucrtbase.dll".as_ptr().cast()), c"memcpy".as_ptr().cast())) };
        let (from, mut to) = (noise(70_000), vec![0u8; 70_000]);
        for len in [5, 12, 24, 48, 100, 200, 500, 1500, 5000, 60_000] {
            let mut time = |f: Copy| {
                let n = 40_000_000 / (len + 60);
                let t = std::time::Instant::now();
                for i in 0..n {
                    // SAFETY: within both vectors.
                    unsafe { f(to.as_mut_ptr().add(i & 31), from.as_ptr().add(i * 5 & 31), len) };
                }
                t.elapsed().as_nanos() as f64 / n as f64
            };
            println!("{len} bytes: host {:.1} ns, ours {:.1} ns", time(host), time(vodka_memmove));
        }
    }
}
