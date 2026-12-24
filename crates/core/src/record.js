// Observa o que a pessoa faz na janela para escrever um roteiro. Roda num mundo isolado que os
// sites não enxergam. Senhas e números de cartão nunca saem da página.
(find, pick) => {
  if (globalThis.__colmeiaRec) return;
  globalThis.__colmeiaRec = true;
  const { selector, secret } = pick(find);
  const top = window === window.top;
  // A posição deste quadro em cada nível, de fora para dentro. O app a transforma em seletor.
  const frame = () => {
    const path = [];
    for (let w = window; w !== w.parent; w = w.parent) {
      let i = 0;
      while (i < w.parent.length && w.parent[i] !== w) i++;
      path.unshift(i);
    }
    return path;
  };
  const send = (o) => { try { colmeiaRec(JSON.stringify(top ? o : { ...o, f: frame() })); } catch {} };
  const on = (type, fn) => addEventListener(type, (e) => { if (e.isTrusted) fn(e, e.composedPath()[0] ?? e.target); }, { capture: true, passive: true });
  const closest = (e, wanted) => { for (; e?.closest; e = e.getRootNode().host) { const c = e.closest(wanted); if (c) return c; } return null; };
  const editable = (e) => e.isContentEditable || e.tagName === 'TEXTAREA'
    || (e.tagName === 'INPUT' && !/^(button|submit|reset|checkbox|radio|file|image|range|color|hidden)$/.test(e.type));
  // Mostrar a senha troca o tipo do campo; ele continua sendo de senha.
  const passwords = new WeakSet();
  const learn = (e) => {
    for (const root of e?.composedPath().filter((n) => n.querySelectorAll) ?? [document]) root.querySelectorAll('input[type=password]').forEach((f) => passwords.add(f));
  };
  const hidden = (f) => secret(f) ?? (passwords.has(f) ? 'senha' : null);
  if (document.readyState !== 'loading') learn();
  on('pointerdown', learn);
  on('keydown', learn);
  // O navegador baixa um link com `download` do próprio site ali mesmo: esse segue como clique.
  const opens = (e) => { const a = closest(e, 'a[href],area[href]'); return !!a && !(a.hasAttribute('download') && a.origin === location.origin); };
  let entered = 0;
  let labelled = null;
  on('click', (e, real) => {
    if (e.button !== 0 || real.nodeType !== 1) return;
    // Abre o link em outra aba, e é ela que vira passo.
    if ((e.ctrlKey || e.shiftKey || e.metaKey) && opens(real)) return send({ t: 'link' });
    const target = closest(real, 'a,button,input,select,textarea,label,summary,option,[role=button],[role=link],[role=menuitem],[role=option],[role=tab],[role=checkbox],[role=switch],[onclick]') || real;
    // O navegador repete o clique do rótulo no campo dele, e o Enter vira clique no botão do formulário.
    if (e.detail === 0 && Date.now() - entered < 1000) return;
    if (labelled && labelled.control === target && Date.now() - labelled.at < 200) return;
    if (target.tagName === 'LABEL' && target.control) labelled = { control: target.control, at: Date.now() };
    const field = target.tagName === 'LABEL' ? target.control : target;
    if (field && (editable(field) || /^(SELECT|OPTION)$/.test(field.tagName) || field.type === 'file')) return;
    send({ t: 'click', s: selector(target) });
  });
  on('auxclick', (e, real) => { if (e.button === 1 && opens(real)) send({ t: 'link' }); });
  // Num campo dentro de um componente, "change" não chega aqui; "input" chega.
  on('input', (e, f) => {
    if (f.nodeType !== 1) return;
    if (f.isContentEditable) while (f.parentElement?.isContentEditable) f = f.parentElement;
    const secret = hidden(f);
    if (f.tagName === 'SELECT') send({ t: 'select', s: selector(f), ...(secret ? { hidden: secret } : { v: f.selectedOptions[0]?.text?.trim() || f.value }) });
    else if (f.type === 'file') { if (f.files.length) send({ t: 'upload', s: selector(f), v: f.files[0].name }); }
    else if (editable(f) || /^(range|color)$/.test(f.type)) send({ t: 'type', s: selector(f), ...(secret ? { hidden: secret } : { v: f.isContentEditable ? f.innerText : f.value }) });
  });
  on('keydown', (e, f) => {
    if (e.isComposing || !/^(Enter|Escape|ArrowUp|ArrowDown)$/.test(e.key) || !editable(f)) return;
    // As setas escolhem numa lista de sugestões; em textos de várias linhas só movem o cursor.
    if (e.key.startsWith('Arrow') && (f.tagName !== 'INPUT' || /^(number|date|time|datetime-local|month|week)$/.test(f.type))) return;
    if (e.key === 'Enter') {
      // Em textos de várias linhas o Enter já faz parte do que foi digitado.
      if (e.target.tagName === 'TEXTAREA' && !e.ctrlKey) return;
      entered = Date.now();
    }
    send({ t: 'press', k: e.key });
  });
  if (!top) return;
  // O Chromium acende por um instante a aba que saiu da frente, para fotografar a miniatura dela.
  document.addEventListener('visibilitychange', () => { if (!document.hidden) setTimeout(() => { if (!document.hidden) send({ t: 'show' }); }, 150); });
  // Só a rolagem que a pessoa fez: a página também rola sozinha, por exemplo ao focar um campo.
  let from = null;
  let byHand = 0;
  let quiet = 0;
  const hand = (e) => { if (e.type !== 'keydown' || /^(Page|Home|End| |Arrow)/.test(e.key)) byHand = Date.now(); };
  on('wheel', hand);
  on('touchmove', hand);
  on('keydown', (e, f) => { if (!editable(f)) hand(e); });
  on('pointermove', (e) => { if (e.buttons && e.clientX >= document.documentElement.clientWidth) hand(e); });
  on('pointerdown', (e) => { if (e.clientX >= document.documentElement.clientWidth) hand(e); });
  let before = scrollY;
  const flush = () => {
    clearTimeout(quiet);
    if (from === null) return;
    const y = Math.round(scrollY - from);
    from = null;
    if (Math.abs(y) > 20) send({ t: 'scroll', y, h: innerHeight });
  };
  on('pointerdown', flush); // a rolagem vem antes do clique que ela permitiu
  on('scroll', (e) => {
    if (e.target !== document) return;
    if (from === null && Date.now() - byHand < 500) from = before;
    before = scrollY;
    if (from === null) return;
    clearTimeout(quiet);
    quiet = setTimeout(flush, 500);
  });
}
