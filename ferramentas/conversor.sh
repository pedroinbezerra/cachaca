#!/bin/bash
# Compila o conversor de shaders (dxil-spirv) como biblioteca Windows, em dxil-spirv/build-win.
# Precisa de cmake, clang-cl, lld-link e do SDK que o cargo-xwin baixa na primeira compilação do larp-pe:
#   cargo xwin build --target x86_64-pc-windows-msvc -p larp-pe   (dentro de vodka/)
set -e
R="$(cd "$(dirname "$0")/.." && pwd)"; X="${XWIN_CACHE_DIR:-$HOME/.cache/cargo-xwin}/xwin"
acha(){ local n; for n in "$@"; do command -v "$n" && return; done; echo "falta: $1" >&2; return 1; }
CL=$(acha clang-cl clang-cl-21 clang-cl-20 clang-cl-19); LD=$(acha lld-link lld-link-21 lld-link-20 lld-link-19)
AR=$(acha llvm-lib llvm-lib-21 llvm-lib-20 llvm-lib-19); MT=$(acha llvm-mt llvm-mt-21 llvm-mt-20 llvm-mt-19)
[ -d "$X/crt/include" ] || { echo "falta o SDK do cargo-xwin em $X"; exit 1; }
B="$R/dxil-spirv/build-win"; mkdir -p "$B"
cat > "$B/win.cmake" <<FIM
set(CMAKE_SYSTEM_NAME Windows)
set(CMAKE_SYSTEM_PROCESSOR AMD64)
set(CMAKE_C_COMPILER $CL)
set(CMAKE_CXX_COMPILER $CL)
set(CMAKE_C_COMPILER_TARGET x86_64-pc-windows-msvc)
set(CMAKE_CXX_COMPILER_TARGET x86_64-pc-windows-msvc)
set(CMAKE_LINKER $LD)
set(CMAKE_AR $AR)
set(CMAKE_MT $MT)
set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)
set(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreaded)
set(I "/imsvc $X/crt/include /imsvc $X/sdk/include/ucrt /imsvc $X/sdk/include/um /imsvc $X/sdk/include/shared")
set(CMAKE_C_FLAGS_INIT "\${I} /clang:-march=x86-64-v3 -Wno-everything -DNOMINMAX -DWIN32_LEAN_AND_MEAN")
set(CMAKE_CXX_FLAGS_INIT "\${I} /clang:-march=x86-64-v3 -Wno-everything -DNOMINMAX -DWIN32_LEAN_AND_MEAN /EHsc")
FIM
cmake -S "$R/dxil-spirv" -B "$B" -DCMAKE_TOOLCHAIN_FILE="$B/win.cmake" -DCMAKE_BUILD_TYPE=Release -DCMAKE_POLICY_DEFAULT_CMP0091=NEW \
  -DDXIL_SPIRV_CLI=OFF -DDXIL_SPIRV_NATIVE_LLVM=OFF
cmake --build "$B" -j"$(nproc)" --target dxil-spirv-c-static
