#!/usr/bin/env sh
# Builds the browser shell into web/: the engine as an ES module (web/pkg) and the default
# tileset (web/assets). Serve web/ with any static server, e.g. `python3 -m http.server -d web`.
set -eu
cd "$(dirname "$0")/../.."
cargo build --release --locked -p mpe-wasm --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir web/pkg target/wasm32-unknown-unknown/release/mpe_wasm.wasm
mkdir -p web/assets
cp assets/tilesets/default.mptiles web/assets/default.mptiles
echo "built web/ (serve it over http; module workers and service workers need a server)"
