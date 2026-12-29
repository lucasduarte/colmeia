/** As línguas do app: o nome de cada uma nela mesma e o formato de datas e números. */
export const LANGS = {
  en: ['English', 'en-US'], pt: ['Português', 'pt-BR'], es: ['Español', 'es'], fr: ['Français', 'fr'],
  de: ['Deutsch', 'de'], ru: ['Русский', 'ru'], zh: ['简体中文', 'zh-CN'],
} as const;
export type Lang = keyof typeof LANGS;

type Entry = string | Partial<Record<Intl.LDMLPluralRule, string>>;
export type Words = Record<string, Entry>;
type Vars = Record<string, string | number>;

// O código está em português, e as frases dele são as chaves das outras línguas: sem tradução, aparece o português.
let current: Lang = 'pt';
let words: Words = {};
let rules = new Intl.PluralRules('pt-BR');

/** Vale para o que for carregado depois: por isso trocar de língua recarrega a tela. */
export function setLang(lang: Lang, dictionary: Words = {}) {
  current = lang;
  words = dictionary;
  rules = new Intl.PluralRules(locale());
}
export const lang = () => current;
export const locale = () => LANGS[current][1];
/** Nomes separados como a língua separa. */
export const list = (items: readonly string[]) => items.join(current === 'zh' ? '、' : ', ');
/** O ponto de uma frase montada aqui, fora dos dicionários. */
export const stop = () => (current === 'zh' ? '。' : '.');
/** Entre duas frases inteiras: em chinês, o ponto já ocupa o espaço. */
export const gap = () => (current === 'zh' ? '' : ' ');
export const sentences = (...all: (string | false | null | undefined)[]) => all.filter(Boolean).join(gap());
/** Os dois-pontos, fora das frases dos dicionários. */
export const colon = () => (current === 'fr' ? '\u00a0: ' : current === 'zh' ? '：' : ': ');
/** Nomes que a pessoa separou por vírgula, também com a pontuação de quem escreve em chinês. */
export const split = (text: string) => text.split(/[,，、；]/).map((x) => x.trim()).filter(Boolean);
/** Os erros do núcleo começam em minúscula, porque também entram no meio de outras frases. */
export const capital = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);
/** Para buscar sem se importar com acentos e maiúsculas. */
export const plain = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();
/** Os dias da semana na ordem da língua; 0 é o domingo. */
export const week = () => (current === 'pt' || current === 'en' ? [0, 1, 2, 3, 4, 5, 6] : [1, 2, 3, 4, 5, 6, 0]);
/** "21:00" como a língua escreve. */
export function clock(time: string) {
  const [hour, minute] = time.split(':').map(Number);
  return new Date(2026, 0, 1, hour, minute).toLocaleTimeString(locale(), { timeStyle: 'short' });
}
/** A hora junto de uma data, como a `clock` a escreve: "9:05" em inglês e espanhol, "09:05" nas outras. */
export const hourStyle = () => (current === 'en' || current === 'es' ? 'numeric' : '2-digit');

const fill = (text: string, vars: Vars) => text.replace(/\{(\w+)\}/g, (all, k) => (k in vars ? String(vars[k]) : all));
/** Só para quem monta a frase de outro jeito, como a `rich`. O que vem depois de `##` separa dois sentidos da mesma frase e não aparece. */
export const find = (text: string) => { const w = words[text]; return typeof w === 'string' ? w : text.split('##')[0]; };

/** A frase na língua escolhida, com os `{nomes}` trocados pelos valores. Só recebe texto escrito ali mesmo: o teste confere as traduções por ele. */
export const t = (text: string, vars: Vars = {}) => fill(find(text), vars);

/** Uma contagem. Sem `{n}` na frase, o número vem antes dela. */
export function plural(n: number, one: string, many: string, vars: Vars = {}): string {
  const entry = words[`${one}|${many}`];
  const found = entry && typeof entry !== 'string' ? entry[rules.select(n)] ?? entry.other : undefined;
  const text = found ?? (n === 1 ? one : many);
  return fill(text.includes('{n}') ? text : `{n} ${text}`, { ...vars, n });
}
