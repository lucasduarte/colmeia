// Executado antes de qualquer script da página, do iframe ou do worker. `cfg` é preenchido pelo app.
((cfg) => {
  const g = globalThis;
  // Proxy sobre a função nativa: mantém nome, aridade e toString originais.
  const wrap = (obj, name, apply) => {
    const d = obj && Object.getOwnPropertyDescriptor(obj, name);
    if (d && typeof d.value === 'function') Object.defineProperty(obj, name, { ...d, value: new Proxy(d.value, { apply }) });
  };
  const getter = (obj, name, value) => {
    const d = obj && Object.getOwnPropertyDescriptor(obj, name);
    if (d && d.get) Object.defineProperty(obj, name, { ...d, get: new Proxy(d.get, { apply: (t, self, a) => (Reflect.apply(t, self, a), value) }) });
  };
  const nav = (g.Navigator || g.WorkerNavigator || {}).prototype;
  if (cfg.memoryGb) getter(nav, 'deviceMemory', cfg.memoryGb);

  if (cfg.webglVendor || cfg.webglRenderer) {
    for (const C of [g.WebGLRenderingContext, g.WebGL2RenderingContext]) {
      wrap(C && C.prototype, 'getParameter', (t, self, a) => {
        const real = Reflect.apply(t, self, a);
        if (real === null) return real; // extensão de depuração não habilitada pela página
        if (a[0] === 37445 && cfg.webglVendor) return cfg.webglVendor;
        if (a[0] === 37446 && cfg.webglRenderer) return cfg.webglRenderer;
        return real;
      });
    }
  }

  // Ruído determinístico: mesma semente e mesma imagem geram sempre o mesmo resultado.
  const hash = (n) => {
    n = Math.imul(n ^ cfg.seed, 0x9e3779b1);
    n = Math.imul(n ^ (n >>> 15), 0x85ebca6b);
    return (n ^ (n >>> 13)) >>> 0;
  };

  if (cfg.canvasNoise) {
    const C2D = g.CanvasRenderingContext2D, O2D = g.OffscreenCanvasRenderingContext2D;
    const readers = new Map([C2D, O2D].filter(Boolean).map((C) => [C, C.prototype.getImageData]));
    const perturb = (img) => {
      const d = img.data;
      for (let i = 0; i < d.length; i += 4) {
        const h = hash(i);
        // Só 1 em 32 pixels, só 1 bit, e nunca em áreas transparentes.
        if (d[i + 3] === 255 && h % 32 === 0) d[i + ((h >>> 8) % 3)] ^= 1;
      }
      return img;
    };
    for (const C of readers.keys()) wrap(C.prototype, 'getImageData', (t, self, a) => perturb(Reflect.apply(t, self, a)));
    const noisy = (src) => {
      const { width: w, height: h } = src;
      if (!w || !h || w * h > 4e6) return src;
      try {
        const off = g.document && !(g.OffscreenCanvas && src instanceof g.OffscreenCanvas);
        const copy = off ? g.document.createElement('canvas') : new g.OffscreenCanvas(w, h);
        copy.width = w; copy.height = h;
        const ctx = copy.getContext('2d');
        ctx.drawImage(src, 0, 0);
        ctx.putImageData(perturb(Reflect.apply(readers.get(ctx.constructor), ctx, [0, 0, w, h])), 0, 0);
        return copy;
      } catch { return src; }
    };
    const H = g.HTMLCanvasElement && g.HTMLCanvasElement.prototype;
    for (const m of ['toDataURL', 'toBlob']) wrap(H, m, (t, self, a) => Reflect.apply(t, noisy(self), a));
    wrap(g.OffscreenCanvas && g.OffscreenCanvas.prototype, 'convertToBlob', (t, self, a) => Reflect.apply(t, noisy(self), a));
  }

  if (cfg.audioNoise && g.AudioBuffer) {
    const done = new WeakSet();
    const shake = (arr) => { for (let i = 0; i < arr.length; i += 97) arr[i] += ((hash(i) % 2001) - 1000) * 1e-10; };
    wrap(g.AudioBuffer.prototype, 'getChannelData', (t, self, a) => {
      const arr = Reflect.apply(t, self, a);
      if (!done.has(arr)) { done.add(arr); shake(arr); }
      return arr;
    });
    wrap(g.AnalyserNode && g.AnalyserNode.prototype, 'getFloatFrequencyData', (t, self, a) => { Reflect.apply(t, self, a); shake(a[0]); });
  }

  if (cfg.noWebrtc) for (const n of ['RTCPeerConnection', 'webkitRTCPeerConnection', 'RTCDataChannel']) delete g[n];
})(__CFG__);
