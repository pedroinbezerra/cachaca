//! Xbox Series shaders to host shaders.
//!
//! An Xbox Series shader is a standard DXBC container ([`dxbc`]). Its `DXIL`
//! part ([`dxil`]) may carry Xbox additions around the LLVM bitcode: an
//! `XDAT` table before it indexing blobs after it, among them `xbop`
//! (compiler options) and the zlib-compressed GFX10 code. The bitcode may use
//! console-only intrinsics, so the GFX10 code is translated in general.

pub mod bvh;
pub mod dxbc;
pub mod dxil;
pub mod emit;
pub mod gfx10;
pub mod io;
pub mod ir;
pub mod native;
pub mod resource;
pub mod spill;
pub mod structure;

pub use dxbc::{Container, FourCC, Part};
pub use dxil::{DxilProgram, ShaderKind, XboxExtras};
pub use native::{
    HwStage, NativeProgram, ResourceType, RootParam, RootType, UsedResource, native_programs,
};

// Adapted from hodenbaer's #1505 (bbc4959765855a2c1938f800e5d4c37eae6aa3af).
/// Pipeline workers catch translation panics and reuse the thread. Restore
/// each temporary mode on unwind too, before another shader can inherit it.
fn with_translation_setting<T: Copy + 'static, R>(
    key: &'static std::thread::LocalKey<std::cell::Cell<T>>,
    value: T,
    f: impl FnOnce() -> R,
) -> R {
    struct Restore<'a, T: Copy>(&'a std::cell::Cell<T>, T);
    impl<T: Copy> Drop for Restore<'_, T> {
        fn drop(&mut self) {
            self.0.set(self.1);
        }
    }

    key.with(|cell| {
        let _restore = Restore(cell, cell.replace(value));
        f()
    })
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ShaderError {
    #[error("not a DXBC container")]
    NotDxbc,
    #[error("malformed shader: {0}")]
    Malformed(&'static str),
    #[error("GFX10 code at {offset:#x}: {reason}")]
    Isa { offset: usize, reason: &'static str },
    /// Valid code the translator cannot handle yet: an opcode name or a construct.
    #[error("GFX10 code at {offset:#x}: {what} is not supported")]
    Unsupported { offset: usize, what: &'static str },
}

/// The switches the translation of a shader reads (`LARP_...`): part of
/// what a kept translation was made with. The screen effect options
/// (`LARP_DEPTH_OF_FIELD`, `LARP_VIGNETTE`, `LARP_DARK_EDGES` and their `F10`
/// rows) are not among them: the translator reads none of them, `larp-gpu`'s
/// `shader_cache` takes them from the settings and keys only the programs they change
/// ([`emit::with_postfx_strips`]). Both caches include the effective
/// [`emit::shader_opt`] mask directly, so `LARP_AMD_FAST_FP` changes their
/// keys through the raw override as well as the effective mask.
pub const SWITCHES: &[&str] = &[
    "LARP_ABI_WIDE_LOADS",
    "LARP_ADA_FEEDBACK",
    "LARP_BINDLESS_WIDE",
    "LARP_BOUNDED_ROOT_BYTES",
    "LARP_BUNDLE_TABLE_SRVS",
    "LARP_BVH_FENCES",
    "LARP_CLASSIFIER_UINT",
    "LARP_COHERENT_VIEWS",
    "LARP_EARLY_DEPTH_RECOVER",
    "LARP_EXACT_VIEW_ID",
    "LARP_EXEC_CLEANUP",
    "LARP_EXEC_EDGES",
    "LARP_F16_NATIVE",
    "LARP_FORWARD_RAW_LANES",
    "LARP_GFX_REG_OPT",
    "LARP_HALF_INDEX",
    "LARP_HEAP_FIRST_LANE",
    "LARP_HEAP_NONUNIFORM",
    "LARP_INPUT_CASTS",
    "LARP_INTERP_HIGH_HALF",
    "LARP_JOINED_TABLES",
    "LARP_JOIN_EDGES",
    "LARP_LIGHTING_GATES",
    "LARP_LOCAL_INPUTS",
    "LARP_LOCAL_LANE_READS",
    "LARP_LOOP_EXIT",
    "LARP_LOOP_LIGHTING_GATES",
    "LARP_LOOP_REPORT",
    "LARP_LOOP_SHAPE",
    "LARP_LOOP_SHAPE_DEMOTE",
    "LARP_LOOP_SHAPE_OFF",
    "LARP_MATERIAL_READS",
    "LARP_MESH_EDGE_FLAGS",
    "LARP_MESH_EXACT",
    "LARP_MESH_THREAD_BOUNDS",
    "LARP_NEXTGEN_CODEGEN",
    "LARP_NO_LIVE_QUADS",
    "LARP_PACKED_SHIFTS",
    "LARP_PAIRED_SHADOWS",
    "LARP_PINGPONG_EXCHANGE",
    "LARP_PIXEL_WAVE_SKIP",
    "LARP_PLAIN_INTS",
    "LARP_PROMOTED_CBV_SHIFT",
    "LARP_PROMOTE_BINDINGS",
    "LARP_PROMOTE_CBVS",
    "LARP_PROMOTE_SAMPLERS",
    "LARP_PROMOTE_SRVS",
    "LARP_PROMOTE_TABLE_SRVS",
    "LARP_PROMOTE_TABLE_UAVS",
    "LARP_REMATERIALIZE",
    "LARP_ROOT_BUDGET_GUARD",
    "LARP_SCHED_LOADS",
    "LARP_SHADER_LOOP_LIMIT",
    "LARP_SHADER_OPT",
    "LARP_SHADOW_CS_RELIEF",
    "LARP_STAGE_WEIGHTS",
    "LARP_UNIFIED_ABI_PLANNER",
    "LARP_UNIFORM_FIRST_LANE",
    "LARP_WAVE32_INTRINSICS",
    "LARP_WAVE_FAST_SKIP",
    "LARP_WAVE_UNIFORM_OPT",
];

/// Keep the paired-code allocator fallback and the three paired shadow routes
/// independently reversible via `LARP_PAIRED_SHADOWS=0` (adapted from
/// @frizzynero / nerofrizzy/Whiskey v0.1.1).
pub(crate) fn paired_shadows() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        !std::env::var("LARP_PAIRED_SHADOWS")
            .is_ok_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off"))
    })
}
