import { readdirSync, readFileSync } from 'node:fs';

const TEXT = String.raw`'(?:\\.|[^'\\])*'|"(?:\\.|[^"\\])*"`;
const said = (literal: string): string => new Function(`return ${literal}`)();

/** O que vem depois do primeiro valor de uma chamada, a partir do que está logo depois do parêntese. */
function second(code: string): string {
  let depth = 0;
  for (let i = 0; i < code.length; i++) {
    const c = code[i];
    if (c === "'" || c === '"' || c === '`') { for (i++; code[i] !== c; i++) if (code[i] === '\\') i++; } else if ('([{'.includes(c)) depth++; else if (')]}'.includes(c)) depth--; else if (c === ',' && !depth) return code.slice(i + 1);
  }
  throw new Error(`falta o texto: ${code.slice(0, 60)}`);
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
