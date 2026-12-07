# clockface on the web / Samsung Tizen TV (spike, issue #67, #68)

The real clockface crate, compiled to wasm32 and converted to plain JavaScript
with binaryen `wasm2js`, for browsers without WebAssembly (Samsung UN32M4500,
Tizen 4.0, WebGL1 on Mali-400).

* `web-thin` (default): the page shows `/api/v1/plate.png` (the static plate
  rasterized natively by the clockface API host, refreshed each minute) under a
  transparent canvas; the wasm draws only the live hands with the same
  `roman::paint_hands` the Pi uses. The full `web` build rasterizes the plate
  in JS too, which takes minutes on the TV CPU and gets the app killed.
* `polyfill.js`: ResizeObserver, queueMicrotask, Array.at, and 16-bit index
  narrowing for WebGL1 contexts without `OES_element_index_uint` (the Mali-400
  has none; egui_glow draws with 32-bit indices, so without it nothing draws).

Build: `NIGHTLY=nightly WASM_BINDGEN=... BINARYEN_BIN=... web/build.sh`
(nightly + rust-src, wasm-bindgen CLI matching Cargo.lock, binaryen, npx).
API host: `clockface --api-only --api-bind 0.0.0.0:8090 --no-audio`.
TV: `web/tizen/package.sh` (app id `TWClockRst.ClockfaceRust`).
Remote launch: `curl -X POST http://10.0.0.31:8001/api/v2/applications/TWClockRst.ClockfaceRust`.
Page params: `api=`, `log=`, `gl=webgl1`, `snap=1`, `nowasm=1`, `noplate=1`,
`video=URL|off`, `key=green|#rrggbb|off`, `keyfps=N`, `keyscale=0.5`, `keylo=`, `keyhi=`.

Landscape video window (issue #76, `web/video.js`): on a wide screen the boards
sit in the side margins and, when the Pi has `CLOCKFACE_VIDEO` set (or the page
gets `?video=`), the page asks for `plate.png?window=1`, whose middle (behind
and below the dial) is transparent. Layers, back to front: `#backdrop`
(`/api/v1/backdrop.png`), `#vid` (HTML5 video, the browser's own compositing),
`#key` (WebGL1 chroma key, only with `CLOCKFACE_VIDEO_KEY` or `?key=`),
`#plate`, `#c` (hands). Clips are runtime assets in
`/usr/local/share/clockface/video/` on the Pi, served at `/api/v1/video.mp4`
with byte ranges; never commit them.
