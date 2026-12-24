//! DXIL -> SPIR-V pelo dxil-spirv. Push constants: os endereços dos root
//! descriptors (8 bytes cada, na ordem dada), depois as constantes.
use std::ffi::c_void;

#[repr(C)]
struct D3d {
    stage: i32, kind: i32, resource_index: u32, space: u32, reg: u32, range: u32, align: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Vk {
    set: u32, binding: u32, root: u32, heap_offset: u32, use_heap: u8, tipo: i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Cbv {
    vulkan: Vk, push: u8,
}
#[repr(C)]
struct Spirv {
    data: *const u32, size: usize,
}
#[repr(C)]
struct Opcao {
    tipo: i32, a: u8, b: u8,
}
const BDA: i32 = 3;
type P = *mut c_void;
unsafe extern "C" {
    fn dxil_spv_parse_dxil_blob(d: *const u8, n: usize, b: *mut P) -> i32;
    fn dxil_spv_parsed_blob_free(b: P);
    fn dxil_spv_create_converter(b: P, c: *mut P) -> i32;
    fn dxil_spv_converter_free(c: P);
    fn dxil_spv_converter_set_srv_remapper(c: P, f: unsafe extern "C" fn(P, *const D3d, *mut Vk) -> u8, u: P);
    fn dxil_spv_converter_set_cbv_remapper(c: P, f: unsafe extern "C" fn(P, *const D3d, *mut Cbv) -> u8, u: P);
    fn dxil_spv_converter_set_root_constant_word_count(c: P, n: u32);
    fn dxil_spv_converter_set_root_descriptor_count(c: P, n: u32);
    fn dxil_spv_converter_add_option(c: P, o: *const Opcao) -> i32;
    fn dxil_spv_converter_run(c: P) -> i32;
    fn dxil_spv_converter_get_compiled_spirv(c: P, s: *mut Spirv) -> i32;
}

/// Um root descriptor: classe ('t' ou 'b'), registrador, espaço.
pub type Raiz = (char, u32, u32);

unsafe extern "C" fn srv(u: P, d: *const D3d, v: *mut Vk) -> u8 {
    unsafe {
        let (raizes, d) = (&*u.cast::<&[Raiz]>(), &*d);
        let Some(i) = raizes.iter().position(|r| *r == ('t', d.reg, d.space)) else { return 0 };
        *v = Vk { root: i as u32, tipo: BDA, ..Default::default() };
        1
    }
}
unsafe extern "C" fn cbv(u: P, d: *const D3d, v: *mut Cbv) -> u8 {
    unsafe {
        let (raizes, d) = (&*u.cast::<&[Raiz]>(), &*d);
        // O primeiro campo de `vulkan` é também o deslocamento da push constant.
        *v = if let Some(i) = raizes.iter().position(|r| *r == ('b', d.reg, d.space)) {
            Cbv { vulkan: Vk { root: i as u32, tipo: BDA, ..Default::default() }, push: 0 }
        } else if (d.reg, d.space) == (0, 0) {
            Cbv { vulkan: Vk::default(), push: 1 }
        } else {
            return 0;
        };
        1
    }
}

pub fn converte(dxil: &[u8], raizes: &[Raiz], palavras: u32) -> Result<Vec<u32>, i32> {
    let ok = |r| if r == 0 { Ok(()) } else { Err(r) };
    // SAFETY: a interface C do dxil-spirv; `u` vive até o fim de `run`.
    unsafe {
        let mut u: &[Raiz] = raizes;
        let u: P = (&raw mut u).cast();
        let (mut b, mut c) = (std::ptr::null_mut(), std::ptr::null_mut());
        ok(dxil_spv_parse_dxil_blob(dxil.as_ptr(), dxil.len(), &mut b))?;
        let r = (|| {
            ok(dxil_spv_create_converter(b, &mut c))?;
            dxil_spv_converter_set_srv_remapper(c, srv, u);
            dxil_spv_converter_set_cbv_remapper(c, cbv, u);
            dxil_spv_converter_set_root_constant_word_count(c, palavras);
            dxil_spv_converter_set_root_descriptor_count(c, raizes.len() as u32);
            for tipo in [1, 7] {
                ok(dxil_spv_converter_add_option(c, &Opcao { tipo, a: 1, b: 0 }))?;
            }
            ok(dxil_spv_converter_run(c))?;
            let mut s = Spirv { data: std::ptr::null(), size: 0 };
            ok(dxil_spv_converter_get_compiled_spirv(c, &mut s))?;
            Ok(std::slice::from_raw_parts(s.data, s.size / 4).to_vec())
        })();
        if !c.is_null() {
            dxil_spv_converter_free(c);
        }
        dxil_spv_parsed_blob_free(b);
        r
    }
}
