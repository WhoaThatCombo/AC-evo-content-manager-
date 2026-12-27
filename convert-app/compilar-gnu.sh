#!/usr/bin/env bash
# Compila ac-a-evo.exe desde Linux con mingw-w64. En Windows basta con `cargo build --release`.
#
# intel_tex_2 trae sus bibliotecas ya compiladas solo para MSVC. Las de BC sirven tal cual; la de ASTC
# depende del C++ de Microsoft, y como el conversor no usa ASTC se cambia por funciones vacías.
set -euo pipefail
cd "$(dirname "$0")"

target=x86_64-pc-windows-gnu
out="${CARGO_TARGET_DIR:-$PWD/target}/ispc-gnu"
mkdir -p "$out"
cargo fetch --locked --target "$target"
source=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/intel_tex_2-0.4.0/src/ispc | head -1)
for name in kernel kernel_astc; do
    cp "$source/${name}x86_64-pc-windows-msvc.lib" "$out/lib${name}$target.a"
done
for name in GetProfile_astc_fast GetProfile_astc_alpha_fast GetProfile_astc_alpha_slow CompressBlocksASTC pack_block_c; do
    echo "void $name(void) { __builtin_trap(); }"
done > "$out/astc.c"
x86_64-w64-mingw32-gcc -O2 -c "$out/astc.c" -o "$out/astc.o"
# La sonda de pila de MSVC hace lo mismo que la de mingw: toca las páginas que pide rax y no cambia nada más.
printf '.globl __chkstk\n__chkstk: jmp ___chkstk_ms\n.globl _fltused\n.data\n_fltused: .long 0\n' > "$out/pila.s"
x86_64-w64-mingw32-gcc -c "$out/pila.s" -o "$out/pila.o"
x86_64-w64-mingw32-ar rs "$out/libkernel$target.a" "$out/pila.o"
rm -f "$out/libispc_texcomp_astc$target.a"
x86_64-w64-mingw32-ar rcs "$out/libispc_texcomp_astc$target.a" "$out/astc.o"
# Antes que la dinámica en el orden de búsqueda: el .exe no debe pedir libstdc++-6.dll.
for lib in libstdc++.a libwinpthread.a; do
    cp "$(x86_64-w64-mingw32-g++ -print-file-name=$lib)" "$out/"
done

export RUSTFLAGS="-Lnative=$out -Clink-arg=-static -Clink-arg=-Wl,--no-insert-timestamp --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$(dirname "$PWD")=/src"
cargo "${1:-build}" --release --locked --target "$target" "${@:2}"
