// Limita os quadros que a página desenha por segundo. Entre um e outro o navegador para de verdade, em
// vez de acordar a cada atualização do monitor. `limit` 0 devolve o ritmo normal; com `ready`, fica instalado mesmo assim,
// à espera de um limite.
((key, limit, ready) => {
  const g = globalThis;
  // Quem já está instalado responde ao aviso, que a página não tem como adivinhar, e muda o próprio limite.
  if (!g.dispatchEvent(new CustomEvent(key, { cancelable: true, detail: limit }))) return;
  if ((!limit && !ready) || typeof g.requestAnimationFrame !== 'function') return;
  const request = g.requestAnimationFrame, cancel = g.cancelAnimationFrame;
  const scheduler = g.scheduler, wait = g.setTimeout;
  // Um temporizador comum gastaria os números que a página vê nos dela.
  const later = scheduler?.postTask ? (f, delay) => { scheduler.postTask(f, { delay }); } : (f, delay) => { wait.call(g, f, delay); };
  const MONITOR = 17; // o maior intervalo entre atualizações nos monitores comuns, em ms
  let queue = new Map(), running = new Map(), armed = false, frame = 0, due = 0, turn = 0;
  // Os números seguem de onde o navegador estava: os pedidos feitos antes continuam podendo ser cancelados.
  let last = request.call(g, () => {});
  cancel.call(g, last);
  const arm = (now) => {
    armed = true;
    const mine = ++turn, rest = limit ? due - now - MONITOR : 0;
    const draw = () => { if (mine === turn) frame = request.call(g, run); };
    if (rest > 4) later(draw, rest); else draw();
  };
  const run = (now) => {
    if (limit && now < due - 2) return arm(now);
    armed = false;
    const step = limit ? 1000 / limit : 0;
    // O monitor quase nunca é múltiplo do limite: o atraso de um quadro é compensado no seguinte.
    due = Math.max(due + step, now + step - MONITOR);
    [running, queue] = [queue, new Map()];
    for (const [id, f] of running) {
      running.delete(id);
      try { f(now); } catch (e) { g.reportError ? g.reportError(e) : later(() => { throw e; }, 0); }
    }
  };
  const wrap = (name, apply) => {
    const d = Object.getOwnPropertyDescriptor(g, name);
    Object.defineProperty(g, name, { ...d, value: new Proxy(d.value, { apply }) });
  };
  wrap('requestAnimationFrame', (t, self, a) => {
    if (typeof a[0] !== 'function' || (!limit && !armed)) return Reflect.apply(t, self, a);
    queue.set(++last, a[0]);
    if (!armed) arm(g.performance.now());
    return last;
  });
  wrap('cancelAnimationFrame', (t, self, a) => {
    const id = Number(a[0]);
    if (queue.delete(id) || running.delete(id) || (armed && id === frame)) return;
    return Reflect.apply(t, self, a);
  });
  g.addEventListener(key, (e) => {
    e.stopImmediatePropagation();
    e.preventDefault();
    [limit, due] = [e.detail, 0];
  }, true);
  // Uma espera que vence bem na hora em que a página sai se perde no Firefox, e a animação voltaria parada do histórico.
  g.addEventListener('pageshow', (e) => {
    if (!e.persisted || !armed) return;
    cancel.call(g, frame);
    arm(g.performance.now());
  }, true);
})(__KEY__, __LIMIT__, __READY__);
