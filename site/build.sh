#!/bin/sh
# Builds the showroom's wasm module into site/pkg.
# Needs: rust target wasm32-unknown-unknown, wasm-bindgen-cli matching
# rust/Cargo.lock, and (optionally) wasm-opt from binaryen.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../rust"
cargo build --release --target wasm32-unknown-unknown -p flipctl-showroom
wasm-bindgen --target web --no-typescript --out-dir "$here/pkg" \
  target/wasm32-unknown-unknown/release/flipctl_showroom.wasm
if command -v wasm-opt >/dev/null; then
  wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int \
    -o "$here/pkg/flipctl_showroom_bg.wasm" "$here/pkg/flipctl_showroom_bg.wasm"
fi
ls -l "$here/pkg"
