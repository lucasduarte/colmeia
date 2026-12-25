import { readdirSync, readFileSync } from 'node:fs';

const TEXT = String.raw`'(?:\\.|[^'\\])*'|"(?:\\.|[^"\\])*"`;
const said = (literal: string): string => new Function(`return ${literal}`)();

/** Onde acaba o que começa em `from`: numa vírgula, num ponto e vírgula ou no fecha que não é dele. Textos e comentários são pulados inteiros. */
export function stretch(code: string, from: number): number {
  let depth = 0;
  for (let i = from; i < code.length; i++) {
    const c = code[i];
    if (c === "'" || c === '"' || c === '`') {
      for (i++; i < code.length && code[i] !== c; i++) if (code[i] === '\\') i++; else if (c === '`' && code.startsWith('${', i)) i = stretch(code, i + 2);
    } else if (code.startsWith('/*', i)) i = code.indexOf('*/', i) + 1;
    else if (code.startsWith('//', i)) i = code.indexOf('\n', i);
    else if ('([{'.includes(c)) depth++;
    else if (')]}'.includes(c)) { if (!depth--) return i; } else if ((c === ',' || c === ';') && !depth) return i;
  }
  throw new Error(`não acaba: ${code.slice(from, from + 60)}`);
}

/** As partes de uma chamada, de um objeto ou de um tipo, a partir do que está logo depois do abre. */
export function pieces(code: string, from: number): string[] {
  const all: string[] = [];
  for (let at = from; ;) {
    const end = stretch(code, at), piece = code.slice(at, end).replace(/\/\*[\s\S]*?\*\/|^\s*\/\/.*$/gm, '').trim();
    if (piece) all.push(piece);
    if (!/[,;]/.test(code[end])) return all;
    at = end + 1;
  }
}

/** O que vem depois do primeiro valor de uma chamada, a partir do que está logo depois do parêntese. */
function second(code: string): string {
  const end = stretch(code, 0);
  if (code[end] !== ',') throw new Error(`falta o texto: ${code.slice(0, 60)}`);
  return code.slice(end + 1);
}

/** As frases que o código passa a `t`, `rich` e `plural`, e os trechos em que o texto não está escrito ali mesmo. */
export function keysOf(code: string) {
  const keys: string[] = [], bad: string[] = [];
  for (const m of code.matchAll(/(?<![\w.$])(t|rich|plural)\(/g)) {
    const from = m.index + m[0].length, near = code.slice(m.index, m.index + 90).split('\n')[0];
    if (/function $|const $/.test(code.slice(Math.max(0, m.index - 9), m.index))) continue;
    const found = new RegExp(m[1] === 'plural' ? `^\\s*(${TEXT})\\s*,\\s*(${TEXT})\\s*[,)]` : `^\\s*(${TEXT})\\s*[,)]`).exec(m[1] === 'plural' ? second(code.slice(from)) : code.slice(from));
    if (found) keys.push(found.slice(1).map(said).join('|')); else bad.push(near);
  }
  return { keys, bad };
}

const SRC = new URL('../src/', import.meta.url);
/** O código das telas, por arquivo, sem os dicionários e o módulo que os usa. */
export const sources = () => readdirSync(SRC, { recursive: true, encoding: 'utf8' }).filter((f) => /\.tsx?$/.test(f) && !/^(lang\.ts|rich\.tsx)$/.test(f))
  .map((f) => ({ file: f.replaceAll('\\', '/'), code: readFileSync(new URL(f.replaceAll('\\', '/'), SRC), 'utf8') }));

/** Um arquivo do repositório. */
export const read = (path: string) => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');

// O núcleo, lido como texto: `cargo` não entra nestes testes.
export const camel = (name: string) => name.replace(/_(\w)/g, (_, c) => c.toUpperCase());
const bare = (rust: string) => rust.replace(/\/\/.*|#\[[^\]]*\]/g, '');

/** Os campos que cada struct manda para a tela, com o nome que ela vê. */
export const structs = (rust: string): [name: string, fields: string[]][] =>
  [...rust.matchAll(/#\[derive\(([^)]*)\)\]\s*((?:#\[[^\n]*\]\s*)*)pub struct (\w+) \{\n([\s\S]*?)\n\}/g)].filter((m) => m[1].includes('Serialize')).map(([, , how, name, body]) => [name,
    [...body.matchAll(/((?:\s*(?:#\[[^\n]*\]|\/\/[^\n]*))*)\s*pub (\w+):/g)].filter((m) => !/serde\(skip[,)]/.test(m[1])).map((m) => (how.includes('camelCase') ? camel(m[2]) : m[2]))]);

/** As variantes de um enum, com os campos de cada uma. */
export function variants(rust: string, name: string): Record<string, string[]> {
  const body = new RegExp(`pub enum ${name} \\{\\n([\\s\\S]*?)\\n\\}`).exec(rust)?.[1];
  if (!body) throw new Error(`não achei o enum ${name}`);
  return Object.fromEntries(pieces(`${bare(body)}}`, 0).map((v) => [v[0].toLowerCase() + /^\w+/.exec(v)![0].slice(1), [...v.matchAll(/(\w+):(?!:)/g)].map((m) => camel(m[1]))]));
}
