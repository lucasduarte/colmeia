// Elementos com que se pode interagir, para um assistente escolher onde clicar ou digitar.
(find, pick, limit) => {
  const { selector, visible, role, label, secret, veiled, usable, site } = pick(find, new Map());
  const all = find(usable).filter(visible);
  const big = (e) => { const r = e.getBoundingClientRect(); return r.width > 30 && r.height > 15; };
  // Muitos sites não dizem ao navegador que o campo é de cartão ou de código. Restam o nome dele e o próprio número, que tem um dígito de conferência.
  // `cardNumber`, `card_number` e "Card number" são o mesmo nome.
  const spoken = (s) => (s || '').replace(/([a-z\d])([A-Z])/g, '$1 $2').replace(/[^\p{L}\p{N}]+/gu, ' ');
  const named = new RegExp([
    '(?<!dis|post)card ?(num|no\\b|nr\\b|code|exp|csc|verif|secur)|\\bcc ?(num|no\\b|exp)|cvv|cvc|\\bcsc\\b',
    '(security|verification|verify|confirmation|sms|login|tfa|factor|digit|recovery|backup|access|auth[a-z]*) ?code|passcode|one ?time ?(code|pass)|otp\\b|\\botp|(\\b|[a-z])2fa(\\b| ?code)|\\bmfa\\b',
    'n[uú]mero ?(do |de |del |de la )?(cart[aã]o|tarjeta)|(cart[aã]o|tarjeta) ?(num|n[uú]m|val|exp)|c[oó]d(igo)? ?(de |do |por )?(segur|verif|confirm|autentic|acc?es[so]|recuper|sms)',
    'num[eé]ro ?(de |de la )?carte|carte bancaire|cryptogramme|code ?(de |d )?(s[eé]curit|v[eé]rif|confirm|authentif)',
    'kartennummer|(sicherheits|einmal|verifizierungs)code|best(ä|ae?)tigungscode|pr(ü|ue?)f(nummer|ziffer)',
    'номер карты|код (подтв|безоп|провер|из (смс|sms|письма|приложения))|(проверочный|одноразовый) (код|пароль)', '卡号|卡號|[验驗][证證][码碼]|校[验驗][码碼]|安全[码碼]|[动動][态態](密?[码碼])',
  ].join('|'), 'i');
  // Curto demais para procurar no meio de outros nomes.
  const bare = /^(code|c[oó]digo|otp|pin)$/i;
  const card = (v) => {
    const digits = v.replace(/[ .-]/g, '');
    // Outros números, como o IMEI de um celular e o registro de uma empresa francesa, têm o mesmo dígito, mas não estes começos.
    if (!/^(4\d{12}(\d{3}){0,2}|[256]\d{15}|35\d{14}|3[47]\d{13}|3[0689]\d{12}|6\d{18})$/.test(digits)) return false;
    return [...digits].reverse().reduce((sum, d, i) => sum + (i % 2 ? (d * 2 > 9 ? d * 2 - 9 : d * 2) : +d), 0) % 10 === 0;
  };
  const kept = (e) => veiled(e) || secret(e) || (/^(INPUT|TEXTAREA)$/.test(e.tagName) && !/^(checkbox|radio)$/.test(e.type) && (named.test([e.name, e.id, label(e)].map(spoken).join(' | ')) || [e.name, e.id, label(e)].some((n) => bare.test(n)) || card(e.value)));
  const written = (e) => typeof e.value === 'string' && e.value && !/^(submit|button|reset)$/.test(e.type);
  return {
    origin: site(),
    total: all.length,
    elements: all.slice(0, limit).map((e) => ({
      selector: selector(e), role: role(e), text: label(e),
      // Do que fica guardado, só se diz que foi preenchido: sem isso, o assistente digitaria de novo.
      ...(!written(e) ? {} : kept(e) ? { filled: true } : { value: e.value.slice(0, 100) }),
      ...(e.type === 'checkbox' || e.type === 'radio' ? { checked: e.checked } : {}),
      ...(e.disabled ? { disabled: true } : {}),
      ...(e.tagName === 'SELECT' ? { options: [...e.options].slice(0, 30).map((o) => o.text.trim()) } : {}),
    })),
    frames: find('iframe,frame').filter((e) => visible(e) && big(e)).map(selector),
  };
}
