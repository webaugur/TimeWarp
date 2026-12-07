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
  /* Per-frame upload churn. egui_glow re-specifies both the vertex and the index
     buffer with bufferData(STREAM_DRAW) for every mesh of every frame, and the
     index shim added three fresh typed arrays per index upload. The TV app
     dies after a roughly fixed number of frames while the JS heap stays flat.
     This change was tried as a fix and did NOT stop the death (see issue 83),
     but it removes the per-call allocations, so it is kept. Allocate each
     GL buffer once at a capacity and update it in place with bufferSubData,
     and reuse one 16-bit staging array. */
  var scratch = new Uint16Array(1 << 14);
  var bb = P.bindBuffer, caps = typeof WeakMap === "function" ? new WeakMap() : null, bound = {};
  if (caps) {
    P.bindBuffer = function (target, buf) { bound[target] = buf; return bb.call(this, target, buf); };
  }
  function capOf(target) { var b = bound[target]; return b && caps ? (caps.get(b) || 0) : 0; }
  function setCap(target, n) { var b = bound[target]; if (b && caps) caps.set(b, n); }
  function round(n) { var c = 4096; while (c < n) c *= 2; return c; }
  P.bufferData = function (target, data, usage) {
    if (caps && data && typeof data !== "number" && data.byteLength !== undefined && (target === ELEM || target === 0x8892)) {
      if (target === ELEM && narrow(this)) {
        var n = data.byteLength >> 2, big = false, v, k;
        if (scratch.length < n) scratch = new Uint16Array(round(n));
        if (data.BYTES_PER_ELEMENT === 4) {
          for (var i = 0; i < n; i++) { v = data[i]; if (v > 65535) big = true; scratch[i] = v; }
        } else {
          for (var j = 0; j < n; j++) { k = j * 4; v = (data[k] | (data[k + 1] << 8) | (data[k + 2] << 16) | (data[k + 3] << 24)) >>> 0; if (v > 65535) big = true; scratch[j] = v; }
        }
        if (big && !this.__cfWarned) { this.__cfWarned = true; console.warn("clockface: mesh has more than 65536 vertices; WebGL1 without OES_element_index_uint cannot draw it"); }
        // WebGL1 bufferSubData takes no length, so upload the whole staging array and size the GL buffer to it.
        var sbytes = scratch.byteLength;
        if (capOf(target) < sbytes) { bufferData.call(this, target, sbytes, usage); setCap(target, sbytes); }
        this.bufferSubData(target, 0, scratch);
        return;
      }
      var len = data.byteLength;
      if (capOf(target) < len) { bufferData.call(this, target, round(len), usage); setCap(target, round(len)); }
      this.bufferSubData(target, 0, data);
      return;
    }
    return bufferData.apply(this, arguments);
  };
  P.drawElements = function (mode, count, type, offset) {
    if (type === UINT && narrow(this)) return drawElements.call(this, mode, count, USHORT, offset / 2);
    return drawElements.apply(this, arguments);
  };
})(window);
