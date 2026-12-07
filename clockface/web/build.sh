#!/usr/bin/env bash
# Build the real clockface for browsers with no WebAssembly (Samsung Tizen 4.0):
# wasm32 (MVP features, std rebuilt) -> wasm-bindgen (bundler) -> wasm2js -> esbuild ES2017 IIFE.
# Output: web/out/index.html + web/out/clockface.tv.js (no .wasm).
# Needs: nightly with rust-src, wasm-bindgen CLI matching Cargo.lock, binaryen (wasm-opt, wasm2js), node/npx.
# Env: NIGHTLY (toolchain), WASM_BINDGEN, BINARYEN_BIN, FEATURES (web or web-thin; default web-thin).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
crate="$(dirname "$here")"
NIGHTLY="${NIGHTLY:-nightly}"
WASM_BINDGEN="${WASM_BINDGEN:-wasm-bindgen}"
BIN="${BINARYEN_BIN:-}"; [ -n "$BIN" ] && BIN="$BIN/"
out="$here/out"; tmp="$here/out/tmp"
rm -rf "$out"; mkdir -p "$tmp"
cd "$crate"
RUSTFLAGS="-C target-cpu=mvp" CARGO_TARGET_DIR="$crate/target/web-mvp" \
  cargo +"$NIGHTLY" build -Z build-std=std,panic_abort --lib --release \
  --target wasm32-unknown-unknown --no-default-features --features "${FEATURES:-web-thin}"
"$WASM_BINDGEN" --target bundler --out-dir "$tmp" "$crate/target/web-mvp/wasm32-unknown-unknown/release/clockface.wasm"
# wasm2js grows memory by swapping the ArrayBuffer without detaching the old
# one, so wasm-bindgen's "byteLength === 0" cache check never fires.
sed -i -e 's/\.byteLength === 0)/.buffer !== wasm.memory.buffer)/g' \
  -e 's/cachedDataViewMemory0\.buffer\.detached === true || (cachedDataViewMemory0\.buffer\.detached === undefined \&\& cachedDataViewMemory0\.buffer !== wasm\.memory\.buffer)/cachedDataViewMemory0.buffer !== wasm.memory.buffer/' \
  "$tmp/clockface_bg.js"
if grep -q 'byteLength === 0\|detached' "$tmp/clockface_bg.js"; then echo "memory-view patch incomplete" >&2; exit 1; fi
"${BIN}wasm-opt" "$tmp/clockface_bg.wasm" --signext-lowering -O2 -o "$tmp/low.wasm"
"${BIN}wasm2js" "$tmp/low.wasm" -O2 -o "$tmp/clockface_bg.wasm.js"
cat > "$tmp/entry.js" <<'JS'
import * as wasm from "./clockface_bg.wasm.js";
import { __wbg_set_wasm, start_clockface } from "./clockface_bg.js";
__wbg_set_wasm(wasm);
if (wasm.__wbindgen_start) wasm.__wbindgen_start();
window.start_clockface = start_clockface;
window.CLOCKFACE_THIN = CLOCKFACE_THIN;
window.CF_WASM_BYTES = function () { return wasm.memory.buffer.byteLength; };
JS
npx --yes esbuild "$tmp/entry.js" --bundle --format=iife --target=es2017 --minify --define:CLOCKFACE_THIN=$([ "${FEATURES:-web-thin}" = web-thin ] && echo true || echo false) --log-level=error --outfile="$out/clockface.tv.js"
cp "$here/index.html" "$here/polyfill.js" "$here/video.js" "$out/"
rm -rf "$tmp"
ls -la "$out"
