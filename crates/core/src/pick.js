// Descreve um elemento por um seletor que o localizador dos roteiros resolve de volta para ele.
// `find` é o próprio localizador: nada é devolvido sem conferir com ele. `memo` é dele, para nomear muitos de uma vez.
(find, memo) => {
  const clean = (s) => (s || '').replace(/\s+/g, ' ').trim();
  const visible = (e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0 && getComputedStyle(e).visibility !== 'hidden'; };
  const search = (selector) => { try { return find(selector, memo); } catch { return []; } };
  const hits = (selector) => selector.includes('>>') ? [] : search(selector);
  const only = (selector, e) => { const all = hits(selector); return all.length === 1 && all[0] === e; };
  // Ids gerados a cada visita, como ":r1:" ou "input-48213", não servem para a próxima.
  const stable = (id) => id && !/\d{3,}|^:|:$|[0-9a-f]{8,}/i.test(id) && id.length < 60;
  const frame = (e) => /^I?FRAME$/.test(e.tagName);
  // Num roteiro, `{{senha}}` seria trocado pela senha do perfil e entregue à página que se deu esse nome.
  const slot = (s) => s.includes('{{');
  const attribute = (e, name) => {
    const v = e.getAttribute(name);
    if (v && slot(v)) return null;
    // O atalho escrito na dica, como "Buscar [Alt+Shift+F]", muda com o navegador e com a hora.
    if (name === 'title' && (e.accessKey || /[\[(][^\])]*[\])]$/.test(v))) return null;
    return v && v.length < 80 && !/[\n]/.test(v) && (!frame(e) || stable(v)) ? `${e.tagName.toLowerCase()}[${name}=${JSON.stringify(v)}]` : null;
  };
  /** O elemento com id próprio mais perto, por fora. */
  const areaOf = (e) => {
    for (let at = e.parentElement; at; at = at.parentElement) {
      const id = stable(at.id) && `#${CSS.escape(at.id)}`;
      if (id && only(id, at)) return id;
    }
    return null;
  };
  const path = (e) => {
    const parts = [];
    for (let at = e; at && at.nodeType === 1; at = at.parentElement) {
      if (at !== e && stable(at.id) && only(`#${CSS.escape(at.id)}`, at)) { parts.unshift(`#${CSS.escape(at.id)}`); break; }
      const tag = at.tagName.toLowerCase();
      const twins = at.parentNode ? [...at.parentNode.children].filter((c) => c.tagName === at.tagName) : [at];
      parts.unshift(twins.length > 1 ? `${tag}:nth-of-type(${twins.indexOf(at) + 1})` : tag);
      const short = parts.join(' > ');
      if (parts.length > 1 && only(short, e)) return short;
    }
    // Dentro de um componente, o caminho começa nele e pode servir a mais de um elemento.
    const host = e.getRootNode().host;
    const full = (host ? `${selector(host)} >> ` : '') + parts.join(' > ');
    const at = host ? search(full).indexOf(e) : 0;
    return at > 0 ? `${full} >> ${at + 1}` : full;
  };
  const text = (e) => clean(/^(submit|button|reset)$/.test(e.type) && e.tagName === 'INPUT' ? e.value : e.innerText ?? e.textContent);
  const selector = (e) => {
    if (stable(e.id) && only(`#${CSS.escape(e.id)}`, e)) return `#${CSS.escape(e.id)}`;
    for (const name of ['data-testid', 'data-test', 'data-test-id', 'data-cy', 'data-qa', 'name', 'aria-label', 'placeholder', 'title']) {
      const s = attribute(e, name);
      if (s && only(s, e)) return s;
    }
    // O mesmo nome em duas áreas da página: vale o da área.
    const area = areaOf(e);
    for (const name of area ? ['name', 'aria-label', 'placeholder'] : []) {
      const s = attribute(e, name);
      if (s && only(`${area} ${s}`, e)) return `${area} ${s}`;
    }
    if (frame(e)) {
      // Os parâmetros do endereço mudam a cada visita; o site e o caminho, quase nunca.
      const src = /^https?:\/\/[^?#"]+/.exec(e.src)?.[0];
      const s = src && `${e.tagName.toLowerCase()}[src^=${JSON.stringify(src)}]`;
      return s && only(s, e) ? s : path(e);
    }
    const t = text(e);
    if (!slot(t) && (t && t.length <= 40 && !t.includes('>>') && !/^(INPUT|TEXTAREA|SELECT)$/.test(e.tagName) || (e.tagName === 'INPUT' && t && t.length <= 40))) {
      // O localizador devolve o elemento mais interno; clicar nele é clicar no botão que o contém.
      // Vale o primeiro visível, como na hora de clicar.
      const first = hits(`texto=${t}`).find(visible);
      if (first && (first === e || e.contains(first))) return `texto=${t}`;
    }
    return path(e);
  };
  const role = (e) => {
    const tag = e.tagName.toLowerCase();
    if (tag === 'a') return 'link';
    if (tag === 'input') return e.type || 'text';
    return e.getAttribute('role') || tag;
  };
  const label = (e) => clean(e.getAttribute('aria-label') || (e.labels && e.labels[0] && e.labels[0].innerText) || text(e) || e.placeholder || e.title || e.name || e.id).slice(0, 100);
  /** O que se pode clicar ou preencher. */
  const usable = 'a[href],button,input:not([type=hidden]),select,textarea,summary,[contenteditable=""],[contenteditable=true],[role=button],[role=link],[role=menuitem],[role=tab],[role=checkbox],[role=switch],[role=combobox]';
  /** De que site é o documento para o navegador: um quadro isolado (`sandbox`) não é de nenhum, embora o endereço seja. A página troca este valor, então só
      vale lido de um mundo à parte. */
  const site = () => self.origin;
  /** O nome da variável que entra no lugar do que não pode sair da página. */
  const secret = (e) => {
    const auto = (e.autocomplete || '').toLowerCase();
    const card = /cc-(number|csc|exp-month|exp-year|exp)\b/.exec(auto);
    if (card) return { number: 'cartao', csc: 'cvv', exp: 'validade', 'exp-month': 'mes_validade', 'exp-year': 'ano_validade' }[card[1]];
    if (auto.includes('one-time-code')) return 'codigo';
    if (e.type === 'password' || /(current|new)-password/.test(auto)) return 'senha';
    // O disfarce passa de quem está por fora para tudo o que há dentro, até para um quadro.
    const mask = (/^(INPUT|TEXTAREA)$/.test(e.tagName) || e.isContentEditable) && getComputedStyle(e).webkitTextSecurity;
    return mask && mask !== 'none' ? 'senha' : null;
  };
  /** O que já foi campo de senha continua sendo: o botão de mostrar a senha só troca o tipo dele. Só para o mundo à parte: na página, a lista a denunciaria. */
  const veiled = (e) => {
    const all = (globalThis.colmeiaVeiled ??= new WeakSet());
    if (secret(e) === 'senha') all.add(e);
    return all.has(e);
  };
  return { selector, visible, role, label, clean, secret, veiled, usable, site };
}
