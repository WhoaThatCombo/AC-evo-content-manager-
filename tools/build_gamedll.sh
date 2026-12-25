#!/bin/bash
# tools/build_gamedll.sh : the part of ACECM that runs inside the game
# (gamedll/) -> tools/acecm_start.dll, which startpatch.rs carries. Without
# the folders of the PC it was built on; its tests first.
cd "$(dirname "$0")/../gamedll" || exit 1
home=$(cygpath -w "${CARGO_HOME:-$HOME/.cargo}"); here=$(cygpath -w "$PWD"); rust=$(cygpath -w "$(rustc --print sysroot)")
sep=$'\x1f'
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$home\\registry\\src=crates${sep}--remap-path-prefix=$here=gamedll${sep}--remap-path-prefix=$rust=rust"
cargo test --release || exit 1
cargo build --release || exit 1
dll="$(cygpath "${CARGO_TARGET_DIR:-target}")/release/acecm_start.dll"
me=$(cmd //c "echo %USERNAME%" | tr -d '\r')
[ "$(strings -n 5 "$dll" | grep -ic "users[\\/]$me")" = 0 ] || { echo "the account's name is in it"; exit 1; }
cp "$dll" ../tools/acecm_start.dll && ls -la ../tools/acecm_start.dll
