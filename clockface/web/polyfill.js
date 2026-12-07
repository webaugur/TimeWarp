/* Polyfills for the Tizen 4.0 web engine (Chromium 56): just what eframe and
   wasm-bindgen touch. Loaded before clockface.tv.js. */
(function (w) {
  if (typeof w.globalThis === "undefined") w.globalThis = w;
  if (!w.queueMicrotask) w.queueMicrotask = function (f) { Promise.resolve().then(f).catch(function (e) { setTimeout(function () { throw e; }); }); };
  function at(n) { n = Math.trunc(n) || 0; if (n < 0) n += this.length; return (n < 0 || n >= this.length) ? undefined : this[n]; }
  [Array, String].forEach(function (C) { if (!C.prototype.at) Object.defineProperty(C.prototype, "at", { value: at, writable: true, configurable: true }); });
  if (!Object.hasOwn) Object.hasOwn = function (o, k) { return Object.prototype.hasOwnProperty.call(o, k); };
  if (!w.ResizeObserver) {
    w.ResizeObserverEntry = function (t) {
      var r = t.getBoundingClientRect();
      this.target = t;
      this.contentRect = { x: 0, y: 0, top: 0, left: 0, width: r.width, height: r.height, right: r.width, bottom: r.height };
    };
    w.ResizeObserver = function (cb) {
      var self = this, els = [];
      function fire() { if (els.length) cb(els.map(function (e) { return new w.ResizeObserverEntry(e); }), self); }
      var last = "";
      function check() { var r = els[0] && els[0].getBoundingClientRect(); var k = r ? r.width + "x" + r.height : ""; if (k !== last) { last = k; fire(); } }
      this.observe = function (e) { if (els.indexOf(e) < 0) els.push(e); last = ""; setTimeout(check, 0); };
      setInterval(check, 1000);
      this.unobserve = function (e) { els = els.filter(function (x) { return x !== e; }); };
      this.disconnect = function () { els = []; };
      w.addEventListener("resize", check);
    };
  }
})(window);

/* WebGL1 without OES_element_index_uint (the TV's Mali-400): egui_glow draws
   with 32-bit indices, which such a context rejects with INVALID_ENUM, so
   nothing (the hands) is drawn. Narrow the index uploads to 16 bits and draw
   with UNSIGNED_SHORT. Only active when the extension is missing. */
(function (w) {
  var P = w.WebGLRenderingContext && w.WebGLRenderingContext.prototype;
  if (!P) return;
  var ELEM = 0x8893, UINT = 0x1405, USHORT = 0x1403;
  var bufferData = P.bufferData, drawElements = P.drawElements;
  function narrow(gl) {
    if (gl.__cfNarrow === undefined) gl.__cfNarrow = !gl.getSupportedExtensions().some(function (e) { return e === "OES_element_index_uint"; });
    return gl.__cfNarrow;
  }
  P.bufferData = function (target, data, usage) {
    if (target === ELEM && narrow(this) && data && data.byteLength !== undefined && typeof data !== "number") {
      var bytes = data.buffer ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength) : new Uint8Array(data);
      var n = bytes.byteLength >> 2, out = new Uint16Array(n), dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength), big = false;
      for (var i = 0; i < n; i++) { var v = dv.getUint32(i * 4, true); if (v > 65535) big = true; out[i] = v; }
      if (big && !this.__cfWarned) { this.__cfWarned = true; console.warn("clockface: mesh has more than 65536 vertices; WebGL1 without OES_element_index_uint cannot draw it"); }
      return bufferData.call(this, target, out, usage);
    }
    return bufferData.apply(this, arguments);
  };
  P.drawElements = function (mode, count, type, offset) {
    if (type === UINT && narrow(this)) return drawElements.call(this, mode, count, USHORT, offset / 2);
    return drawElements.apply(this, arguments);
  };
})(window);
