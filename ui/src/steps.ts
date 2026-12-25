import { lang, plain, t } from './lang.ts';
import type { Condition, Run, Step } from './types';

type Kind = Step['type'];
type Block = 'steps' | 'otherwise';
type Of<T extends Kind> = Step & { type: T };

const EXISTS: Condition = { test: 'exists', selector: '' };

/** O nome que as outras línguas mostram de cada variável. O núcleo aceita os dois nomes das prontas, com o app em qualquer língua: um roteiro continua valendo depois da troca. */
const ENGLISH: Record<string, string> = {
  perfil: 'profile', nome: 'name', notas: 'notes', usuario: 'username', senha: 'password', chave2fa: 'key2fa', indice: 'index', linha: 'row', volta: 'iteration', elemento: 'element', texto: 'text',
  titulo: 'title', data: 'date', hora: 'time', aleatorio: 'random', sorteio: 'pick', resultado: 'result', codigo: 'code',
  // As dos exemplos.
  preco: 'price', valor: 'value', situacao: 'status', produto: 'product', resumo: 'summary',
};
export const nameOf = (variable: string) => (lang() === 'pt' ? variable : ENGLISH[variable] ?? variable);
/** A variável como se escreve num campo; `args` vem depois do nome, como em `{{aleatorio:1-100}}`. */
/** O seletor pelo texto. O núcleo aceita os dois prefixos em qualquer língua. */
export const byText = (text: string) => `${lang() === 'pt' ? 'texto' : 'text'}=${text}`;
export const slot = (variable: string, args = '') => `{{${nameOf(variable)}${args}}}`;

export const GROUPS: { label: string; steps: Partial<{ [T in Kind]: { label: string; make: () => Of<T> } }> }[] = [
  { label: t('Página'), steps: {
    goto: { label: t('Abrir endereço'), make: () => ({ type: 'goto', url: '' }) },
    waitFor: { label: t('Esperar elemento'), make: () => ({ type: 'waitFor', selector: '', timeoutMs: 15000 }) },
    wait: { label: t('Pausar'), make: () => ({ type: 'wait', minMs: 1000, maxMs: 3000 }) },
    scroll: { label: t('Rolar a página'), make: () => ({ type: 'scroll', y: 600 }) },
    screenshot: { label: t('Capturar tela'), make: () => ({ type: 'screenshot' }) },
    openTab: { label: t('Abrir aba'), make: () => ({ type: 'openTab', url: '' }) },
    switchTab: { label: t('Ir para a aba'), make: () => ({ type: 'switchTab', target: '' }) },
    closeTab: { label: t('Fechar a aba'), make: () => ({ type: 'closeTab' }) },
  } },
  { label: t('Elementos'), steps: {
    click: { label: t('Clicar'), make: () => ({ type: 'click', selector: '' }) },
    type: { label: t('Digitar'), make: () => ({ type: 'type', selector: '', text: '', clear: false, delayMs: 0 }) },
    press: { label: t('Apertar tecla'), make: () => ({ type: 'press', key: 'Enter' }) },
    select: { label: t('Escolher na lista'), make: () => ({ type: 'select', selector: '', value: '' }) },
    hover: { label: t('Passar o mouse'), make: () => ({ type: 'hover', selector: '' }) },
    upload: { label: t('Enviar arquivo'), make: () => ({ type: 'upload', selector: '', path: '' }) },
  } },
  { label: t('Dados'), steps: {
    extract: { label: t('Extrair dado'), make: () => ({ type: 'extract', selector: '', name: '', attribute: '', pattern: '', all: false }) },
    saveRow: { label: t('Salvar na planilha'), make: () => ({ type: 'saveRow', file: t('resultado'), columns: '' }) },
    setVar: { label: t('Definir variável'), make: () => ({ type: 'setVar', name: '', value: '' }) },
    totp: { label: t('Gerar código 2FA'), make: () => ({ type: 'totp', secret: '', name: nameOf('codigo') }) },
    eval: { label: t('Executar JavaScript'), make: () => ({ type: 'eval', code: 'return document.title', name: '' }) },
  } },
  { label: t('IA'), steps: {
    ask: { label: t('Pedir à IA'), make: () => ({ type: 'ask', request: '', sites: '', name: '', assistant: '', model: '', max: 30, minutes: 5 }) },
  } },
  { label: t('Decisões e repetições'), steps: {
    if: { label: t('Se'), make: () => ({ type: 'if', condition: EXISTS, steps: [], otherwise: [] }) },
    repeat: { label: t('Repetir'), make: () => ({ type: 'repeat', times: '3', steps: [] }) },
    while: { label: t('Repetir enquanto'), make: () => ({ type: 'while', condition: EXISTS, max: 100, steps: [] }) },
    forElements: { label: t('Para cada elemento'), make: () => ({ type: 'forElements', selector: '', steps: [] }) },
    forItems: { label: t('Para cada item da lista'), make: () => ({ type: 'forItems', list: '', steps: [] }) },
    break: { label: t('Sair da repetição'), make: () => ({ type: 'break' }) },
    continue: { label: t('Pular para a próxima volta'), make: () => ({ type: 'continue' }) },
    runScript: { label: t('Executar outro roteiro'), make: () => ({ type: 'runScript', scriptId: '' }) },
    stop: { label: t('Encerrar'), make: () => ({ type: 'stop', error: false, message: '' }) },
  } },
];

/** As teclas de `press` em `automation.rs`. */
export const KEYS = ['Enter', 'Tab', 'Escape', 'Backspace', 'Delete', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'PageUp', 'PageDown', 'Home', 'End'];
export const COMPARE = { equals: t('é igual a'), differs: t('é diferente de'), contains: t('contém'), lacks: t('não contém'), greater: t('é maior que'), less: t('é menor que'), empty: t('está vazio'), filled: t('não está vazio'), matches: t('combina com a expressão') };

const STATUS = { waiting: t('na fila'), running: t('rodando'), done: t('concluído'), error: t('falhou'), cancelled: t('cancelado'), skipped: t('sem linha na planilha') };
/** Em que ponto do roteiro um perfil está. Sem passo, ele ainda abre. */
export const standing = (p: Pick<Run['profiles'][number], 'status' | 'step' | 'row' | 'rows'>) => (p.status === 'running' ? (!p.step ? t('abrindo…') : p.rows > 1 ? t('linha {row} de {rows}, passo {step}', { row: p.row, rows: p.rows, step: p.step }) : t('passo {step}', { step: p.step })) : STATUS[p.status]);

// O `uid` dá a cada passo uma identidade na tela; o núcleo o ignora.
let last = 0;
export const withIds = (steps: Step[]): Step[] => steps.map((s) => blocksOf(s).reduce((x, b) => ({ ...x, [b]: withIds(inside(x, b)) }), { ...s, uid: ++last }));

const template = (type: Kind) => GROUPS.map((g) => g.steps[type]).find(Boolean)!;
export const make = (type: Kind): Step => ({ ...template(type).make(), uid: ++last });

/** Um passo comum pode ficar colado a outro; uma pausa ao lado de outra não acrescenta nada. */
export const tight = (steps: Step[], i: number) => i > 0 && i < steps.length && steps[i - 1].type !== 'wait' && steps[i].type !== 'wait';

/** Numa repetição, o último passo cola no primeiro da volta seguinte. */
const loops = (s: Step) => ['repeat', 'while', 'forElements', 'forItems'].includes(s.type);
const tightEnd = (steps: Step[]) => steps.length > 0 && steps[0].type !== 'wait' && !['wait', 'break', 'continue', 'stop'].includes(steps[steps.length - 1].type);

/** Põe uma pausa em cada intervalo que ainda não tem, inclusive dentro dos blocos e entre as voltas de uma repetição. */
export const paced = (steps: Step[], minMs: number, maxMs: number): Step[] => steps.flatMap((s, i) => {
  const full = blocksOf(s).reduce<Step>((x, b) => ({ ...x, [b]: [...paced(inside(x, b), minMs, maxMs), ...(loops(s) && tightEnd(inside(x, b)) ? [pause(minMs, maxMs)] : [])] }), s);
  return tight(steps, i) ? [pause(minMs, maxMs), full] : [full];
});
/** As pausas que já existem, com outro tempo. */
export const retimed = (steps: Step[], minMs: number, maxMs: number): Step[] => steps.map((s) => (s.type === 'wait' ? { ...s, minMs, maxMs } : blocksOf(s).reduce<Step>((x, b) => ({ ...x, [b]: retimed(inside(x, b), minMs, maxMs) }), s)));
export const pauses = (steps: Step[]): number => steps.reduce((n, s) => n + Number(s.type === 'wait') + blocksOf(s).reduce((m, b) => m + pauses(inside(s, b)), 0), 0);
export const pause = (minMs: number, maxMs: number): Step => ({ type: 'wait', minMs, maxMs, uid: ++last });
/** Intervalos ainda sem pausa. */
export const loose = (steps: Step[]): number => steps.reduce((n, s, i) => n + Number(tight(steps, i)) + blocksOf(s).reduce((m, b) => m + loose(inside(s, b)) + Number(loops(s) && tightEnd(inside(s, b))), 0), 0);
/** O tempo da pausa mais nova: quem coloca várias costuma querer a mesma. */
export const pauseTime = (steps: Step[]): [number, number] => {
  const all = (list: Step[]): (Step & { type: 'wait' })[] => list.flatMap((s) => [...(s.type === 'wait' ? [s] : []), ...blocksOf(s).flatMap((b) => all(inside(s, b)))]);
  const newest = all(steps).sort((a, b) => b.uid! - a.uid!)[0];
  return newest ? [newest.minMs, newest.maxMs] : [1000, 3000];
};

export const blocksOf = (s: Step): Block[] => (['steps', 'otherwise'] as const).filter((b) => b in s);
export const inside = (s: Step, b: Block): Step[] => (s as unknown as Record<Block, Step[]>)[b];
export const count = (steps: Step[]): number => steps.reduce((n, s) => n + 1 + blocksOf(s).reduce((m, b) => m + count(inside(s, b)), 0), 0);

/** Trocar o tipo não pode sumir com os passos de dentro. */
export const canBecome = (s: Step, type: Kind) => blocksOf(s).every((b) => !inside(s, b).length || b in template(type).make());
export function become(s: Step, type: Kind): Step {
  const next = { ...make(type), uid: s.uid, optional: s.optional };
  return blocksOf(s).filter((b) => b in next).reduce<Step>((x, b) => ({ ...x, [b]: inside(s, b) }), next);
}

interface Place { list: Step[]; index: number; parent?: Place & { block: Block } }
function find(list: Step[], uid: number, parent?: Place['parent']): Place | undefined {
  for (const [index, s] of list.entries()) {
    if (s.uid === uid) return { list, index, parent };
    for (const block of blocksOf(s)) {
      const hit = find(inside(s, block), uid, { list, index, parent, block });
      if (hit) return hit;
    }
  }
}

/** Sobe ou desce um passo, entrando e saindo dos blocos pelo caminho. Sem para onde ir, devolve `null`. */
export function move(steps: Step[], uid: number, dir: -1 | 1): Step[] | null {
  const root = structuredClone(steps);
  const { list, index, parent } = find(root, uid)!;
  const [step] = list.splice(index, 1);
  const enter = (into: Step[]) => (dir < 0 ? into.push(step) : into.unshift(step));
  const neighbor = list[dir < 0 ? index - 1 : index];
  if (neighbor) {
    const blocks = blocksOf(neighbor);
    if (blocks.length) enter(inside(neighbor, dir < 0 ? blocks[blocks.length - 1] : blocks[0]));
    else list.splice(index + dir, 0, step);
  } else if (parent) {
    const owner = parent.list[parent.index];
    const blocks = blocksOf(owner);
    const next = blocks[blocks.indexOf(parent.block) + dir];
    if (next) enter(inside(owner, next));
    else parent.list.splice(parent.index + (dir > 0 ? 1 : 0), 0, step);
  } else return null;
  return root;
}

/** Nome do passo e o dado principal, para listas curtas. */
export function summary(s: Step): [string, string] {
  const label = template(s.type).label;
  switch (s.type) {
    case 'goto': case 'openTab': return [label, s.url];
    case 'type': return [label, t('{text} em {selector}', { text: s.text, selector: s.selector })];
    case 'select': return [label, t('{text} em {selector}', { text: s.value, selector: s.selector })];
    case 'press': return [label, s.key];
    case 'scroll': return [label, `${s.y} px`];
    case 'ask': return [label, s.request];
    case 'wait': return [label, t('{min} a {max} s', { min: s.minMs / 1000, max: s.maxMs / 1000 })];
    case 'switchTab': case 'closeTab': return [label, s.target ?? ''];
    default: return [label, 'selector' in s ? s.selector : ''];
  }
}

const blank = (text: string) => !text.trim();
/** O que o núcleo recusa num pedido à IA, nos dois nomes. */
const WITHHELD = ['chave2fa', 'key2fa', 'cartao', 'card', 'cvv'];
/** O que falta preencher para o passo poder rodar, numa frase com o número dele. Com a lista de roteiros, um que chama outro já apagado também conta. */
export function missing(s: Step, place: string, scripts?: { id: string }[]): string | null {
  if ('selector' in s && blank(s.selector)) return t('passo {place}: falta o seletor', { place });
  switch (s.type) {
    case 'goto': return blank(s.url) ? t('passo {place}: falta o endereço', { place }) : null;
    case 'switchTab': return blank(s.target) ? t('passo {place}: falta a aba', { place }) : null;
    case 'upload': return blank(s.path) ? t('passo {place}: falta o arquivo', { place }) : null;
    // Um dado extraído sem nome fica como "resultado".
    case 'setVar': return blank(s.name) ? t('passo {place}: falta o nome da variável', { place }) : null;
    case 'totp': return blank(s.secret) ? t('passo {place}: falta a chave', { place }) : blank(s.name) ? t('passo {place}: falta o nome da variável', { place }) : null;
    case 'saveRow': return blank(s.columns) ? t('passo {place}: faltam as colunas', { place }) : null;
    case 'ask': {
      const slot = s.request.match(/\{\{[^{}]+\}\}/g)?.find((x) => WITHHELD.includes(plain(x.slice(2, -2)).trim()));
      return blank(s.request) ? t('passo {place}: falta o pedido', { place }) : slot ? t('passo {place}: {slot} não pode ir para a IA', { place, slot }) : null;
    }
    case 'repeat': return blank(s.times) ? t('passo {place}: falta quantas vezes', { place }) : null;
    case 'forItems': return blank(s.list) ? t('passo {place}: falta o nome da lista', { place }) : null;
    case 'runScript': return blank(s.scriptId) || (scripts && !scripts.some((x) => x.id === s.scriptId)) ? t('passo {place}: falta o roteiro', { place }) : null;
    case 'if': case 'while': return s.condition.test === 'compare' ? (blank(s.condition.left) && ['greater', 'less'].includes(s.condition.op) ? t('passo {place}: falta o valor a comparar', { place }) : null) : blank(s.condition.selector) ? t('passo {place}: falta o seletor', { place }) : null;
    default: return null;
  }
}
/** Os passos incompletos, com o número que cada um tem na tela. Um que pode falhar não impede o roteiro de rodar. */
export const gaps = (steps: Step[], scripts?: { id: string }[], prefix = '', first = 1): string[] => steps.flatMap((s, i) => {
  const place = `${prefix}${first + i}`, what = s.optional ? null : missing(s, place, scripts);
  return [...(what ? [what] : []), ...blocksOf(s).flatMap((b) => gaps(inside(s, b), scripts, `${place}.`, b === 'steps' ? 1 : inside(s, 'steps').length + 1))];
});

/** Este roteiro chama o outro em algum passo. */
export const calls = (steps: Step[], id: string): boolean => steps.some((s) => (s.type === 'runScript' && s.scriptId === id) || blocksOf(s).some((b) => calls(inside(s, b), id)));

/** Variáveis que o próprio roteiro cria. */
export const names = (steps: Step[]): string[] => [...new Set(steps.flatMap((s) => [
  ...('name' in s && s.name.trim() ? [s.name.trim()] : []),
  ...blocksOf(s).flatMap((b) => names(inside(s, b))),
]))];
