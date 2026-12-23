// Procura elementos para os roteiros. Partes encadeadas com ">>" buscam dentro do resultado da
// anterior; um número escolhe a posição, a partir de 1. Componentes com DOM próprio aberto também são
// vistos. Quando uma parte acha um iframe e ainda há outras, devolve o iframe e, em `rest`, o que
// falta procurar dentro dele: quem chamou continua de lá. `memo` serve a várias buscas seguidas numa página
// que não muda entre elas.
(selector, memo = new Map()) => {
  const clean = (s) => (s || '').replace(/\s+/g, ' ').trim().toLowerCase();
  // O conteúdo comum vem antes do que está dentro de componentes.
  const layers = (root) => {
    if (memo.has(root)) return memo.get(root);
    const inner = root.shadowRoot ? layers(root.shadowRoot) : [];
    for (const e of root.querySelectorAll('*')) if (e.shadowRoot) inner.push(...layers(e.shadowRoot));
    memo.set(root, [root, ...inner]);
    return memo.get(root);
  };
  // O texto sem o que a página não mostra: scripts costumam repetir o conteúdo.
  const mute = /^(SCRIPT|STYLE|NOSCRIPT|TEMPLATE|HEAD)$/;
  const shown = (n) => n.nodeType === 3 ? n.data : n.nodeType === 8 || mute.test(n.tagName) ? '' : [...n.childNodes].map(shown).join('');
  const text = (e) => clean(e.querySelector('script,style,noscript,template') ? shown(e) : e.textContent);
  const byText = (root, wanted) => {
    const found = [];
    // Só desce por onde o texto existe e fica com o elemento mais interno.
    const walk = (e) => {
      if (mute.test(e.tagName) || !clean(e.textContent).includes(wanted)) return false;
      if ([...e.children].map(walk).some(Boolean)) return true;
      if (!text(e).includes(wanted)) return false;
      let at = e.nodeType === 11 ? e.host : e;
      // Com `display: contents` o elemento não ocupa lugar nenhum; quem aparece é o que o contém.
      while (at.parentElement && getComputedStyle(at).display === 'contents') at = at.parentElement;
      found.push(at);
      return true;
    };
    walk(root.documentElement ?? root);
    for (const e of root.querySelectorAll('input[type=submit],input[type=button],input[type=reset]')) if (clean(e.value).includes(wanted)) found.push(e);
    return found;
  };
  // "Entrar" prefere o botão "Entrar" a "Entrar com o Google".
  const exactFirst = (found, wanted) => {
    const exact = (e) => (e.tagName === 'INPUT' ? clean(e.value) : text(e)) === wanted;
    return [...found.filter(exact), ...found.filter((e) => !exact(e))];
  };
  const byPath = (root, path) => {
    // Dentro de outro elemento, um caminho que começa na raiz passa a começar nele.
    const own = root === document ? path : path.replace(/^(\(*)\//, '$1./');
    const r = document.evaluate(own, root, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null);
    return Array.from({ length: r.snapshotLength }, (_, i) => r.snapshotItem(i));
  };
  // "{{elemento}} h2", sem o ">>", também vale: a posição é seguida do que procurar dentro dela.
  const parts = selector.replace(/(>>\s*\d+)\s+(?=[^\s>])/g, '$1 >> ').replace(/(>>\s*\d+)\s*>(?!>)/g, '$1 >> :scope >').split('>>').map((p) => p.trim()).filter(Boolean);
  let roots = [document];
  for (const [i, part] of parts.entries()) {
    if (/^\d+$/.test(part)) {
      roots = roots.slice(part - 1, part);
      continue;
    }
    if (/^I?FRAME$/.test(roots[0]?.tagName)) return Object.assign([roots[0]], { rest: parts.slice(i).join(' >> ') });
    const wanted = /^(texto|text)=/.test(part) && clean(part.slice(part.indexOf('=') + 1));
    const query = wanted !== false ? (r) => exactFirst(layers(r).flatMap((l) => byText(l, wanted)), wanted)
      : part.startsWith('xpath=') ? (r) => byPath(r, part.slice(6))
        : (r) => layers(r).flatMap((l) => [...l.querySelectorAll(part)]);
    roots = [...new Set(roots.flatMap(query))];
  }
  return roots;
}
