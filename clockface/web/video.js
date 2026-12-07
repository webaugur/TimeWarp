/* Video window for the landscape TV layout (issue #76). ES5: the Tizen 4 web engine is old.
 *
 * Off unless the Pi API reports a clip (/api/v1/video, from CLOCKFACE_VIDEO) or the page gets ?video=URL.
 * ?video=off forces it off. ?key=green|#rrggbb|off overrides the chroma key (?keyforce=1 skips the readback check), ?keyfps=N caps the keyer,
 * ?keyscale=0.5 sets the keyer's resolution, ?keylo=/?keyhi= set its soft edge.
 *
 * Layers, back to front: #backdrop (the scene picture, /api/v1/backdrop.png) < #vid (HTML5 video, the
 * browser's own compositing; on the TV the hardware video plane) < #key (WebGL1 chroma-keyed copy of the
 * video, only when a key is set) < #plate (/api/v1/plate.png?window=1, transparent in the middle) < #c
 * (the hands). The video covers the whole screen; the opaque side boards and frame hide all but the
 * middle window.
 */
(function () {
  function log(p) { try { if (window.LOGF) LOGF(p); } catch (e) {} }
  function abs(u) { return /^https?:/.test(u) ? u : window.API + u; }
  function cover(vw, vh, W, H) {
    var s = Math.max(W / vw, H / vh), w = vw * s, h = vh * s;
    return { left: (W - w) / 2, top: (H - h) / 2, width: w, height: h };
  }
  function place(el, box, W, H) {
    var r = devicePixelRatio || 1;
    el.style.left = box.left / r + "px"; el.style.top = box.top / r + "px";
    el.style.width = box.width / r + "px"; el.style.height = box.height / r + "px";
  }
  function hex(h) {
    h = String(h || "").replace("#", "");
    if (h === "green") h = "00ff00"; if (h === "blue") h = "0000ff";
    if (!/^[0-9a-fA-F]{6}$/.test(h)) return null;
    return [parseInt(h.substr(0, 2), 16) / 255, parseInt(h.substr(2, 2), 16) / 255, parseInt(h.substr(4, 2), 16) / 255];
  }

  /* Mean 0-255 level of a 32x18 copy of the current video frame, or -1 on error. */
  function readback(v) {
    try {
      var pc = document.createElement("canvas"); pc.width = 32; pc.height = 18;
      var px = pc.getContext("2d"); px.drawImage(v, 0, 0, 32, 18);
      var d = px.getImageData(0, 0, 32, 18).data, sum = 0;
      for (var i = 0; i < d.length; i += 4) sum += d[i] + d[i + 1] + d[i + 2];
      return sum / (d.length / 4) / 3;
    } catch (e) { return -1; }
  }

  var VS = "attribute vec2 p;varying vec2 uv;void main(){uv=vec2(p.x*0.5+0.5,0.5-p.y*0.5);gl_Position=vec4(p,0.0,1.0);}";
  /* Key on chroma (Cb,Cr): how far the pixel's chroma points along the key's, minus how far it strays
     sideways. Gray and skin tones stay; any shade of the key hue goes. Spill: the key channel is pulled
     toward the other two on the soft edge. Output is premultiplied. */
  var FS = "precision mediump float;varying vec2 uv;uniform sampler2D t;uniform vec2 kd;uniform vec2 th;uniform vec3 kc;" +
    "vec2 cc(vec3 c){return vec2(-0.169*c.r-0.331*c.g+0.5*c.b,0.5*c.r-0.419*c.g-0.081*c.b);}" +
    "void main(){vec4 c=texture2D(t,uv);vec2 q=cc(c.rgb);float along=dot(q,kd);float side=abs(q.x*kd.y-q.y*kd.x);" +
    "float a=1.0-smoothstep(th.x,th.y,along-0.5*side);vec3 o=c.rgb;" +
    "if(kc.g>=kc.r&&kc.g>=kc.b){o.g=mix(min(o.g,max(o.r,o.b)),o.g,a);}" +
    "else if(kc.b>=kc.r){o.b=mix(min(o.b,max(o.r,o.g)),o.b,a);}" +
    "gl_FragColor=vec4(o*a,a);}";

  function keyer(v, key, q) {
    var c = document.getElementById("key");
    var attrs = { alpha: true, premultipliedAlpha: true, antialias: false, depth: false, stencil: false };
    var gl = c.getContext("webgl", attrs) || c.getContext("experimental-webgl", attrs);
    if (!gl) { log("?event=video_key_error&msg=nowebgl"); return null; }
    function sh(type, src) {
      var s = gl.createShader(type); gl.shaderSource(s, src); gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) log("?event=video_key_error&msg=" + encodeURIComponent(gl.getShaderInfoLog(s)));
      return s;
    }
    var pr = gl.createProgram();
    gl.attachShader(pr, sh(gl.VERTEX_SHADER, VS)); gl.attachShader(pr, sh(gl.FRAGMENT_SHADER, FS));
    gl.linkProgram(pr); gl.useProgram(pr);
    var b = gl.createBuffer(); gl.bindBuffer(gl.ARRAY_BUFFER, b);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    var lp = gl.getAttribLocation(pr, "p"); gl.enableVertexAttribArray(lp); gl.vertexAttribPointer(lp, 2, gl.FLOAT, false, 0, 0);
    var tex = gl.createTexture(); gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    var k = key, kq = [-0.169 * k[0] - 0.331 * k[1] + 0.5 * k[2], 0.5 * k[0] - 0.419 * k[1] - 0.081 * k[2]];
    var kl = Math.sqrt(kq[0] * kq[0] + kq[1] * kq[1]) || 1;
    gl.uniform2f(gl.getUniformLocation(pr, "kd"), kq[0] / kl, kq[1] / kl);
    gl.uniform2f(gl.getUniformLocation(pr, "th"), +(q.keylo || 0.06), +(q.keyhi || 0.14));
    gl.uniform3f(gl.getUniformLocation(pr, "kc"), k[0], k[1], k[2]);
    gl.uniform1i(gl.getUniformLocation(pr, "t"), 0);
    var fps = +(q.keyfps || (window.tizen ? 10 : 30)), scale = +(q.keyscale || (window.tizen ? 0.5 : 1));
    var raf = window.CF_RAF0 || function (f) { return setTimeout(f, 16); };
    var st = { frames: 0, ms: 0, last: 0, lastTime: -1, sized: false };
    function tick() {
      raf(tick);
      var now = Date.now();
      if (now - st.last < 1000 / fps - 2) return;
      if (v.readyState < 2 || v.currentTime === st.lastTime) return;
      st.last = now; st.lastTime = v.currentTime;
      if (!st.sized) {
        st.sized = true;
        c.width = Math.max(2, Math.round(v.videoWidth * scale)); c.height = Math.max(2, Math.round(v.videoHeight * scale));
        gl.viewport(0, 0, c.width, c.height);
      }
      var t0 = performance.now();
      try { gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, v); }
      catch (e) { log("?event=video_key_error&msg=" + encodeURIComponent(String(e))); return; }
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      st.ms += performance.now() - t0; st.frames++;
    }
    raf(tick);
    return st;
  }

  function start(cfg, q) {
    window.CF_WINDOW = true;
    var s = window.CF_SIZE(), W = s[0], H = s[1];
    var bd = document.getElementById("backdrop");
    bd.src = window.API + "/api/v1/backdrop.png?w=" + W + "&h=" + H;
    bd.style.display = "block";
    var v = document.getElementById("vid"), c = document.getElementById("key");
    v.muted = true; v.defaultMuted = true; v.loop = cfg.loop !== false; v.autoplay = true;
    v.setAttribute("muted", ""); v.setAttribute("playsinline", ""); v.preload = "auto";
    v.style.display = "block";
    var key = cfg.key ? hex(cfg.key) : null, ks = null, t0 = Date.now();
    v.addEventListener("loadedmetadata", function () {
      var box = cover(v.videoWidth || 16, v.videoHeight || 9, W, H);
      place(v, box, W, H); place(c, box, W, H);
      log("?event=video_meta&vw=" + v.videoWidth + "&vh=" + v.videoHeight + "&dur=" + Math.round(v.duration) + "&ms=" + (Date.now() - t0));
    });
    v.addEventListener("playing", function () { log("?event=video_playing&ms=" + (Date.now() - t0)); });
    v.addEventListener("error", function () { var e = v.error || {}; log("?event=video_error&code=" + e.code + "&msg=" + encodeURIComponent(e.message || "")); });
    v.src = abs(cfg.url);
    var p = v.play(); if (p && p.catch) p.catch(function (e) { log("?event=video_play_error&msg=" + encodeURIComponent(String(e))); });
    if (key) {
      /* Key only when the page can read the decoded frames. The Samsung TV plays <video> on a hardware
         plane under the web page; it reads back black, and a keyer would cover the video with black.
         There the clip is shown unkeyed (the browser still composites it under the transparent plate). */
      var tries = 0;
      var probe = function () {
        var l = readback(v);
        if (l > 0.5 || q.keyforce) {
          ks = keyer(v, key, q);
          if (ks) { window.CF_VIDEO.key = ks; c.style.display = "block"; v.style.opacity = "0"; log("?event=video_key_on&luma=" + l); }
        } else if (++tries < 6) setTimeout(probe, 1500);
        else log("?event=video_key_unavailable&reason=readback_black");
      };
      v.addEventListener("playing", function () { setTimeout(probe, 1000); });
    }
    var lastDecoded = 0, lastKey = 0, lastAt = Date.now();
    setInterval(function () {
      var now = Date.now(), dt = (now - lastAt) / 1000, dec = v.webkitDecodedFrameCount, drop = v.webkitDroppedFrameCount;
      if (v.getVideoPlaybackQuality) { var pq = v.getVideoPlaybackQuality(); dec = pq.totalVideoFrames; drop = pq.droppedVideoFrames; }
      var vfps = dec !== undefined ? ((dec - lastDecoded) / dt).toFixed(1) : "na";
      var kfps = ks ? ((ks.frames - lastKey) / dt).toFixed(1) : "off";
      var kms = ks && ks.frames > lastKey ? (ks.ms / ks.frames).toFixed(1) : "na";
      lastDecoded = dec || 0; lastKey = ks ? ks.frames : 0; lastAt = now;
      /* Can the page read the decoded frames? (A hardware video plane reads back black, and then neither
         the snapshot nor the chroma key can see the video.) */
      var luma = readback(v); luma = luma < 0 ? "err" : luma.toFixed(1);
      log("?event=video_stats&t=" + v.currentTime.toFixed(1) + "&paused=" + v.paused + "&rs=" + v.readyState + "&video_fps=" + vfps +
        "&decoded=" + dec + "&dropped=" + drop + "&readback_luma=" + luma + "&key_fps=" + kfps + "&key_ms=" + kms);
    }, 10000);
    window.CF_VIDEO = { cfg: cfg, video: v, key: ks };
  }

  /* Called by the page before the first plate request, so that request already asks for the window. */
  window.CF_VIDEO_READY = function (go) {
    var q = window.q || {}, done = false;
    function fin() { if (!done) { done = true; go(); } }
    var opt = function (cfg) { if (q.key) cfg.key = q.key === "off" ? null : q.key; if (q.loop) cfg.loop = q.loop !== "0"; return cfg; };
    if (q.video === "off" || q.video === "0") { fin(); return; }
    try {
      if (q.video) { start(opt({ url: q.video, key: null, loop: true }), q); fin(); return; }
      setTimeout(fin, 4000);
      fetch(window.API + "/api/v1/video").then(function (r) { return r.json(); }).then(function (c) {
        if (!done && c && c.url) start(opt(c), q);
        fin();
      }).catch(function (e) { log("?event=video_cfg_error&msg=" + encodeURIComponent(String(e))); fin(); });
    } catch (e) { log("?event=video_error&msg=" + encodeURIComponent(String(e))); fin(); }
  };
})();
