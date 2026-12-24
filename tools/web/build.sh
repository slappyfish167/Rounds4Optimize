#!/usr/bin/env bash
# Build the browser version of Stackshot into dist/web (a static site: serve it over HTTPS).
#
#   tools/web/build.sh            build
#   tools/web/build.sh serve      build, then serve http://localhost:8080 (WebGPU works on localhost)
#
# Needs: rustup target add wasm32-unknown-unknown, and wasm-bindgen-cli matching the wasm-bindgen
# version in Cargo.lock:  cargo install wasm-bindgen-cli --version <that version> --locked
set -euo pipefail
cd "$(dirname "$0")/../.."

want=$(awk '/^name = "wasm-bindgen"$/ {getline; gsub(/[^0-9.]/, "", $0); print; exit}' Cargo.lock)
have=$(wasm-bindgen --version 2>/dev/null | awk '{print $2}' || true)
if [ "$want" != "$have" ]; then
    echo "wasm-bindgen-cli $want is required (found: ${have:-none}):" >&2
    echo "  cargo install wasm-bindgen-cli --version $want --locked" >&2
    exit 1
fi

cargo build --profile web --target wasm32-unknown-unknown -p stackshot

out=dist/web
rm -rf "$out"
mkdir -p "$out"
wasm-bindgen --target web --no-typescript --out-dir "$out" --out-name stackshot \
    target/wasm32-unknown-unknown/web/stackshot.wasm
cp tools/web/index.html tools/web/manifest.webmanifest tools/web/*.png "$out"/

# Optional: shrink the wasm further when binaryen is installed (WASM_OPT=0 to skip).
if [ "${WASM_OPT:-1}" = 1 ] && command -v wasm-opt >/dev/null; then
    wasm-opt -O2 --all-features -o "$out/stackshot_bg.wasm.opt" "$out/stackshot_bg.wasm" && mv "$out/stackshot_bg.wasm.opt" "$out/stackshot_bg.wasm"
fi
ls -l "$out"

if [ "${1:-}" = serve ]; then
    echo "serving http://localhost:8080 (open it on this machine; a phone needs HTTPS, see README)"
    cd "$out" && exec python3 -m http.server 8080
fi
