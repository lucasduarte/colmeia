// Confere um elemento antes de a IA mexer nele: se ainda é o que ela viu (`want`) e para onde ele leva. `hit` é o que um seletor, o
// cursor ou um ponto da página achou; sem ele, só se diz de que site é o documento.
(hit, find, pick, want) => {
  const { role, label, secret, veiled, usable, site } = pick(find, new Map());
  if (!hit) return { origin: site(), idle: true };
  const is = (x, names) => names.test(x.localName);
  // Um campo chamado "action", "parentNode" ou "getAttribute" tomaria o lugar do que é do formulário.
  const own = (x, name) => Element.prototype.getAttribute.call(x, name);
  const outer = (x) => (x instanceof Element && Reflect.get(Element.prototype, 'assignedSlot', x)) || Reflect.get(Node.prototype, 'parentNode', x) || (x instanceof ShadowRoot ? x.host : null);
  /** O mais perto que combina, por fora, inclusive de dentro de um componente. */
  const up = (x, css) => { for (; x; x = outer(x)) if (x instanceof Element && Element.prototype.matches.call(x, css)) return x; return null; };
  // Um botão dentro de um link: o seletor pelo texto acha o de dentro, e o que ela viu pode ser o de fora.
  const near = up(hit, usable) ?? hit;
  let e = near;
  for (let x = near; want && x; x = up(outer(x), usable)) if (role(x) === want.role && label(x) === want.text) { e = x; break; }
  const full = (at) => { try { return new URL(at, document.baseURI).href; } catch { return 'invalid:'; } };
  // Para onde leva se vê do mais interno: é nele que o clique cai.
  const link = up(hit, 'a,area'), to = link && (own(link, 'href') ?? own(link, 'xlink:href'));
  const kind = (b) => (/^(submit|image)$/.test(b?.type ?? '') ? 'sends' : /^(button|reset)$/.test(b?.type ?? '') ? 'idle' : null);
  const box = up(hit, 'button,input,select,textarea') ?? up(hit, 'label')?.control;
  const form = box?.form ?? null;
  // Fora de um botão, o Enter aperta o primeiro que envia o formulário. O endereço de um botão manda mais que o do formulário.
  const first = () => [...Reflect.get(Node.prototype, 'getRootNode', form).call(form).querySelectorAll('button,input')].find((b) => b.form === form && kind(b) === 'sends');
  const by = form && (kind(box) ? box : first());
  const action = form && kind(box) !== 'idle' ? (by && own(by, 'formaction')) || own(form, 'action') : null;
  const what = secret(e);
  veiled(e);
  return {
    origin: site(), role: role(e), text: label(e),
    // Alguns sites chamam a senha de código para o navegador não a guardar.
    password: is(e, /^(input|textarea)$/i) && (what === 'senha' || (what === 'codigo' && e.type === 'password')),
    // Sem endereço, o formulário fica no próprio documento.
    link: to == null ? null : full(to), form: action ? full(action) : null, sends: kind(box) === 'sends',
    // Do que tem o cursor ou recebe o clique: outro documento, ninguém, ou algo que não pode esconder um quadro.
    frame: is(hit, /^(i?frame|object|embed|fencedframe)$/i), idle: is(hit, /^(html|body)$/i) && !hit.isContentEditable,
    // Aqui um espaço não se escreve: aperta.
    presses: !!up(hit, 'button,summary') || is(hit, /^(a|area|select)$/i) || (is(hit, /^input$/i) && /^(button|checkbox|file|image|radio|reset|submit)$/.test(hit.type)),
    solid: is(hit, /^(input|textarea|select|button|a)$/i),
  };
}
