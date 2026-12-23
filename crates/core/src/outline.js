// Elementos com que se pode interagir, para um assistente escolher onde clicar ou digitar.
(find, pick, limit) => {
  const { selector, visible, role, label, secret } = pick(find, new Map());
  const all = find('a[href],button,input:not([type=hidden]),select,textarea,summary,[contenteditable=""],[contenteditable=true],[role=button],[role=link],[role=menuitem],[role=tab],[role=checkbox],[role=switch],[role=combobox]').filter(visible);
  const big = (e) => { const r = e.getBoundingClientRect(); return r.width > 30 && r.height > 15; };
  return {
    total: all.length,
    elements: all.slice(0, limit).map((e) => ({
      selector: selector(e), role: role(e), text: label(e),
      ...(!secret(e) && typeof e.value === 'string' && e.value && !/^(submit|button|reset)$/.test(e.type) ? { value: e.value.slice(0, 100) } : {}),
      ...(e.type === 'checkbox' || e.type === 'radio' ? { checked: e.checked } : {}),
      ...(e.disabled ? { disabled: true } : {}),
      ...(e.tagName === 'SELECT' ? { options: [...e.options].slice(0, 30).map((o) => o.text.trim()) } : {}),
    })),
    frames: find('iframe,frame').filter((e) => visible(e) && big(e)).map(selector),
  };
}
