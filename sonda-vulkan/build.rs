fn main() {
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    let r = format!("{}/../dxil-spirv/build-win", std::env::var("CARGO_MANIFEST_DIR").unwrap());
    for d in ["", "/bc", "/third_party"] {
        println!("cargo:rustc-link-search=native={r}{d}");
    }
    for l in ["dxil-spirv-c-static", "dxil-converter", "llvm-bc", "spirv-module", "dxil-utils", "dxil-debug", "bc-decoder", "dxbc-spirv", "glslang-spirv-builder"] {
        println!("cargo:rustc-link-lib=static={l}");
    }
    println!("cargo:rustc-link-lib=libcpmt");
}
