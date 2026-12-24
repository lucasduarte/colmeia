// Roda só na janela principal, num mundo isolado que os sites não enxergam.
(find, pick) => {
  if (globalThis.__colmeiaOn) return;
  globalThis.__colmeiaOn = true;
  const top = window === window.top;
  const send = (o) => { try { colmeiaSync(JSON.stringify(o)); } catch {} };
  const mods = (e) => (e.altKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.metaKey ? 4 : 0) | (e.shiftKey ? 8 : 0);
  // Dentro de um iframe as coordenadas são relativas a ele; a posição na tela resolve isso no app.
  const mouse = (t, e, extra) => send({
    t, sx: e.screenX, sy: e.screenY, m: mods(e), b: e.button, n: e.detail, bs: e.buttons,
    ...(top ? { x: e.clientX, y: e.clientY, w: innerWidth, h: innerHeight } : {}), ...extra,
  });
  const on = (type, fn) => addEventListener(type, (e) => { if (e.isTrusted) fn(e); }, { capture: true, passive: true });
  let last = 0;
  on('mousemove', (e) => { const now = Date.now(); if (now - last > 40) { last = now; mouse('move', e); } });
  const { selector } = pick(find);
  const path = () => {
    const at = [];
    for (let w = window; w !== w.parent; w = w.parent) {
      let i = 0;
      while (i < w.parent.length && w.parent[i] !== w) i++;
      at.unshift(i);
    }
    return at;
  };
  // Nas outras janelas o botão pode estar em outro lugar: além da posição, vai qual é ele.
  const touched = 'a,button,input,select,textarea,label,summary,option,[contenteditable=""],[contenteditable=true],[onclick],[tabindex],[role=button],[role=link],[role=menuitem],[role=tab],[role=checkbox],[role=switch],[role=option],[role=radio]';
  on('mousedown', (e) => {
    const el = e.composedPath().find((x) => x.nodeType === 1 && x.matches(touched));
    const r = el?.getBoundingClientRect();
    mouse('down', e, r?.width && r.height ? { f: path(), s: selector(el), rx: (e.clientX - r.x) / r.width, ry: (e.clientY - r.y) / r.height } : {});
  });
  // Abre outra aba sem contar quem a abriu, e nas outras janelas quem a abre é o clique repetido.
  const opens = (e) => (e.button === 1 || e.ctrlKey || e.metaKey || e.shiftKey) && e.composedPath().some((x) => x.nodeType === 1 && x.matches('a[href],area[href]') && !(x.hasAttribute('download') && x.origin === location.origin));
  // O aviso vai antes do clique, para chegar antes da aba. Se o site cancelar o clique, ou ele nem acontecer, o aviso é desfeito.
  const link = (e) => {
    if (e.button === 2 || !opens(e)) return {};
    let click;
    const see = (c) => { click = c; };
    ['click', 'auxclick'].forEach((t) => addEventListener(t, see, { capture: true, passive: true }));
    setTimeout(() => {
      ['click', 'auxclick'].forEach((t) => removeEventListener(t, see, { capture: true }));
      if (!click || click.defaultPrevented) send({ t: 'nolink' });
    }, 100);
    return { l: 1 };
  };
  on('mouseup', (e) => mouse('up', e, link(e)));
  on('wheel', (e) => mouse('wheel', e, { dx: e.deltaX, dy: e.deltaY }));
  const printable = (e) => e.key.length === 1 && (!(e.ctrlKey || e.altKey || e.metaKey) || e.getModifierState('AltGraph'));
  const key = (t, e) => send({ t, k: e.key, c: e.code, v: e.keyCode, m: mods(e), ...(t === 'key' && e.key === 'Enter' ? link(e) : {}) });
  on('keydown', (e) => {
    // Letras vão pelo keypress, já com o acento composto; colar vai pelo evento paste.
    if (e.isComposing || e.key === 'Dead' || printable(e)) return;
    // Copiar é só da principal: a área de transferência é uma para todas as janelas.
    if (e.ctrlKey && ['v', 'c'].includes(e.key.toLowerCase()) || e.key === 'Insert' && (e.ctrlKey || e.shiftKey)) return;
    key('key', e);
  });
  on('keyup', (e) => { if (!e.isComposing && e.key !== 'Dead' && !printable(e)) key('keyup', e); });
  on('keypress', (e) => { if (e.key.length === 1 && e.key >= ' ' && !e.ctrlKey) send({ t: 'text', s: e.key }); });
  on('compositionend', (e) => { if (e.data) send({ t: 'text', s: e.data }); });
  on('paste', (e) => send({ t: 'paste', s: e.clipboardData?.getData('text/plain') || '' }));
  on('cut', () => send({ t: 'cut' }));
  on('input', (e) => {
    const f = e.composedPath()[0];
    if (f?.tagName !== 'SELECT') return;
    send({ t: 'select', f: path(), s: selector(f), v: f.value });
  });
  // O Chromium acende por um instante a aba que saiu da frente, para fotografar a miniatura dela.
  if (top) document.addEventListener('visibilitychange', () => { if (!document.hidden) setTimeout(() => { if (!document.hidden) send({ t: 'show' }); }, 150); });
}
