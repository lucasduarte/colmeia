// O que os roteiros fazem com um elemento já encontrado. `all` é a lista do localizador. `{wait: motivo}`
// pede para tentar de novo e, se o tempo acabar, vira a mensagem de erro. O motivo é um código: a frase está em `automation.rs`.
(all) => {
  const visible = (e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0 && getComputedStyle(e).visibility !== 'hidden'; };
  const inside = (outer, e) => { for (; e; e = e.assignedSlot ?? e.parentNode ?? e.host) if (e === outer) return true; return false; };
  const changed = (e) => { for (const t of ['input', 'change']) e.dispatchEvent(new Event(t, { bubbles: true, composed: true })); };
  const show = (e) => e.scrollIntoView({ block: 'center', behavior: 'instant' });
  // Pelo protótipo: uma imagem chamada "activeElement" ou "elementFromPoint" toma o lugar do que é do documento.
  const focused = () => Reflect.get(Document.prototype, 'activeElement', document);
  const under = (x, y) => {
    let hit = Document.prototype.elementFromPoint.call(document, x, y);
    for (let next = hit; next?.shadowRoot;) {
      next = next.shadowRoot.elementFromPoint(x, y);
      if (!next || next === hit) break;
      hit = next;
    }
    return hit;
  };
  // Um link quebrado em duas linhas não ocupa o centro do retângulo inteiro.
  const middle = (e) => {
    const r = [...e.getClientRects()].find((r) => r.width > 1 && r.height > 1) ?? e.getBoundingClientRect();
    return [r.x + r.width / 2, r.y + r.height / 2];
  };
  const low = (s) => s.trim().toLowerCase();
  /** "25/12/2026", "25.12.2026", "12/25/2026" ou "2026-12-25" como o campo guarda. A ordem é a da língua do app, mas um número maior que 12 só pode ser o dia. */
  const dated = (text, type, monthFirst) => {
    const m = /^(?:(\d{4})-(\d\d)-(\d\d)|(\d\d?)([/.])(\d\d?)\5(\d{4}))(?:[ T](\d\d:\d\d))?/.exec(text);
    if (!m) return '';
    const [, year, month, day, a, , b, end, time = '00:00'] = m;
    const [y, mm, dd] = year ? [year, month, day] : (monthFirst ? a <= 12 : b > 12) ? [end, a, b] : [end, b, a];
    const two = (n) => n.padStart(2, '0');
    return `${y}-${two(mm)}${type === 'month' ? '' : `-${two(dd)}`}${type === 'datetime-local' ? `T${time}` : ''}`;
  };
  return {
    any: () => all.some(visible),
    exists: () => all.length > 0,
    show() {
      const e = all.find(visible);
      if (!e) return null;
      show(e);
      return true;
    },
    /** Onde tocar, e o que está no caminho. */
    aim() {
      const e = all.find(visible);
      if (!e) return null;
      show(e);
      const [x, y] = middle(e), hit = under(x, y);
      const clear = !hit || inside(e, hit) || inside(hit, e) || [...(e.labels ?? [])].some((l) => inside(l, hit));
      const name = clear ? null : hit.tagName.toLowerCase() + (hit.id ? `#${hit.id}` : hit.classList[0] ? `.${hit.classList[0]}` : '');
      return { x, y, off: e.matches(':disabled'), under: name };
    },
    /** Leva para o elemento um clique que cairia em `x` e `y`, porque aqui a página pode estar arrumada de outro jeito.
        `rx` e `ry`: em que parte do elemento foi o clique original. */
    land(x, y, rx, ry) {
      const e = all.find(visible);
      if (!e) return null;
      if (inside(e, under(x, y))) return { x, y };
      const spot = () => { const r = e.getBoundingClientRect(); return [r.x + r.width * rx, r.y + r.height * ry]; };
      let at = spot(), rolled = false;
      if (at[0] < 0 || at[1] < 0 || at[0] >= innerWidth || at[1] >= innerHeight) {
        show(e);
        at = spot();
        rolled = true;
      }
      if (!inside(e, under(...at))) at = middle(e);
      return { x: at[0], y: at[1], rolled };
    },
    /** Prepara o campo para receber as teclas. `limpo`: o que for digitado será tudo o que ele tem. Datas e cores não se digitam: recebem o valor inteiro. */
    focus(clear, text, monthFirst) {
      const found = all.find(visible);
      if (!found) return null;
      show(found);
      let e = (found.tagName === 'LABEL' && found.control) || found;
      while (e.isContentEditable && e.parentElement?.isContentEditable) e = e.parentElement;
      if (e.matches(':disabled')) return { wait: 'desativado' };
      if (e.tagName === 'INPUT' && /^(date|time|datetime-local|month|week|color|range)$/.test(e.type)) {
        e.focus();
        e.value = text;
        if (text && !e.value) e.value = dated(text, e.type, monthFirst);
        if (text && !e.value) return { error: 'nao-serve', value: text };
        changed(e);
        return 'pronto';
      }
      e.focus();
      let at = focused();
      while (at?.shadowRoot?.activeElement) at = at.shadowRoot.activeElement;
      if (!inside(e, at)) return { wait: 'nao-digita' };
      if (e.readOnly) return { wait: 'so-leitura' };
      if (e.isContentEditable) {
        getSelection().selectAllChildren(found);
        if (!clear) getSelection().collapseToEnd();
      } else if (clear) {
        e.select?.();
      } else {
        try { e.setSelectionRange(e.value.length, e.value.length); } catch {}
      }
      return clear || e.value === '' ? 'limpo' : 'digitar';
    },
    /** Algumas páginas trocam o campo por outro quando ele recebe o foco, e as primeiras letras se perdem. Só acusa a perda
        clara: um campo com máscara, com limite ou que separa etiquetas também não fica igual ao que foi digitado. */
    typed(text) {
      const found = all.find(visible), e = (found?.tagName === 'LABEL' && found.control) || found;
      if (!e) return null;
      if (!/^(INPUT|TEXTAREA)$/.test(e.tagName) || (e.maxLength > 0 && e.maxLength < text.length)) return 'certo';
      const bare = (s) => s.toLowerCase().replace(/[^\p{L}\p{N}]/gu, ''), left = e.value;
      if (bare(left) === bare(text)) return 'certo';
      const eaten = left && text.endsWith(left) && /^[\p{L}\p{N}]+$/u.test(text.slice(0, -left.length));
      const adrift = focused() === document.body && text.startsWith(left) && !text.includes('\n');
      return eaten || adrift ? 'perdeu' : 'certo';
    },
    choose(v, close) {
      const e = all[0];
      if (!e) return null;
      if (close) e.blur();
      if (e.tagName !== 'SELECT') return { error: 'nao-e-lista' };
      const o = [...e.options];
      const hit = o.find((o) => o.value === v) ?? o.find((o) => low(o.text) === low(v)) ?? o.find((o) => low(o.text).includes(low(v)));
      // As cidades de um estado, por exemplo, chegam depois da lista.
      if (!hit) return { wait: 'sem-opcao', value: v };
      if (!hit.selected) {
        hit.selected = true;
        changed(e);
      }
      return true;
    },
    read(attribute) {
      const value = (e) => attribute === 'href' || attribute === 'src' ? e[attribute]
        : attribute ? e.getAttribute(attribute)
          : /^(INPUT|TEXTAREA|SELECT)$/.test(e.tagName) ? e.value : e.innerText ?? e.textContent;
      return all.map((e) => String(value(e) ?? '').trim());
    },
  };
}
