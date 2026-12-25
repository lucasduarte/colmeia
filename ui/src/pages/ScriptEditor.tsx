import { open } from '@tauri-apps/plugin-dialog';
import { ArrowDown, ArrowUp, FolderOpen, Plus, SlidersHorizontal, Timer, X } from 'lucide-react';
import { Fragment, useEffect, useState, type ReactNode } from 'react';
import { plural, t } from '../lang';
import { rich } from '../rich';
import { become, blocksOf, byText, canBecome, COMPARE, count, gaps, GROUPS, inside, KEYS, loose, make, move, names, paced, pause, pauses, pauseTime, retimed, slot, summary, tight, withIds } from '../steps';
import { lostEngine } from '../pending';
import { call, useApp } from '../store';
import type { Condition, Found, Script, Step } from '../types';
import { Button, Confirm, Dialog, Field, IconButton, NumberInput, Toggle, useLeave } from '../ui';

const focus = (uid: number | undefined, what: string) => setTimeout(() => {
  const el = document.querySelector<HTMLElement>(`[data-step="${uid}"] > .step ${what}`);
  el?.focus();
  if (el instanceof HTMLInputElement) el.select();
});

export function ScriptEditor({ script, onClose }: { script: Script; onClose: () => void }) {
  const { data, attempt } = useApp();
  const [name, setName] = useState(script.name);
  const [limit, setLimit] = useState(script.limitMinutes);
  const [first] = useState(() => withIds(script.steps));
  const [steps, setSteps] = useState(first);
  const [pacing, setPacing] = useState(false);
  const [removing, setRemoving] = useState<{ step: Step; remove: () => void } | null>(null);
  // Um roteiro novo que já chega com passos, gravado ou pronto, também se perderia ao fechar.
  const changed = (!script.id && count(first) > 1) || steps !== first || name !== script.name || limit !== script.limitMinutes;
  const [close, leaving] = useLeave(changed, t('O que você mudou neste roteiro ainda não foi salvo.'), onClose);
  const submit = async () => { if (await attempt(() => call('save_script', { script: { ...script, name: name.trim(), limitMinutes: limit, steps } }), t('Roteiro salvo'))) onClose(); };
  const shift = (uid: number, dir: -1 | 1) => {
    const next = move(steps, uid, dir);
    if (!next) return;
    setSteps(next);
    focus(uid, dir < 0 ? '[data-up]' : '[data-down]');
  };
  const own = names(steps);
  const holes = gaps(steps, data.scripts);
  return (
    <Dialog size="editor" title={script.id ? t('Editar roteiro') : t('Novo roteiro')} onClose={close} footer={<>{holes.length > 0 && <span className="note clip" title={holes.join('\n')}>{holes.length > 1 ? t('Incompleto; {gap} (e mais {more})', { gap: holes[0], more: holes.length - 1 }) : t('Incompleto; {gap}', { gap: holes[0] })}</span>}<span className="grow" /><Button onClick={close}>{t('Cancelar')}</Button><Button kind="primary" disabled={!name.trim() || !steps.length} onClick={submit}>{t('Salvar roteiro')}</Button></>}>
      <div className="cols name-limit">
        <Field label={t('Nome')}><input value={name} onChange={(e) => setName(e.target.value)} /></Field>
        <Field label={t('Tempo máximo por perfil')}><span className="inline"><NumberInput whole min={0} value={limit} onChange={setLimit} />{limit ? t('minutos') : t('sem limite')}</span></Field>
      </div>
      <Steps steps={steps} first={1} prefix="" self={script.id} time={pauseTime(steps)}
        extra={(loose(steps) > 0 || pauses(steps) > 0) && <><span className="grow" /><Button kind="ghost" icon={<Timer size={15} />} onClick={() => setPacing(true)}>{t('Pausa entre todos os passos')}</Button></>}
        onChange={setSteps} shift={shift} ask={(step, remove) => (blocksOf(step).some((b) => inside(step, b).length) ? setRemoving({ step, remove }) : remove())} />
      <details className="help">
        <summary>{t('Variáveis e seletores')}</summary>
        <dl>
          <dt>{t('Em qualquer campo')}</dt><dd>{['perfil', 'indice', 'notas', 'usuario', 'senha', 'chave2fa', 'url', 'titulo', 'data', 'hora'].map((x) => <Fragment key={x}><code>{slot(x)}</code>{' '}</Fragment>)}<code>{slot('aleatorio', ':1-100')}</code> <code>{slot('sorteio', `:${t('Oi')}|${t('Olá')}`)}</code></dd>
          <dt>{t('Numa repetição')}</dt><dd>{rich('<code>{{volta}}</code> é o número da volta, <code>{{elemento}}</code> o elemento da vez e <code>{{item}}</code> o item da vez. <code>{{elemento}} h2</code> pega o título de dentro dele.')}</dd>
          <dt>{t('Da planilha')}</dt><dd>{rich('Cada coluna vira uma variável: a coluna Email é <code>{{email}}</code>. O arquivo é escolhido ao executar.')}</dd>
          {own.length > 0 && <><dt>{t('Deste roteiro')}</dt><dd>{own.map((n) => <code key={n}>{`{{${n}}}`}</code>)}</dd></>}
          <dt>{t('Seletores')}</dt><dd>{rich('CSS, como <code>#email</code>; pelo texto, {text}; ou <code>xpath=//button</code>. Para procurar dentro de outro, <code>.produto >> 2 >> h2</code> pega o título do segundo produto.', { text: <code>{byText(t('Entrar'))}</code> })}</dd>
          <dt>{t('No JavaScript')}</dt><dd>{rich('Use <code>vars.email</code> no lugar das chaves.')}</dd>
        </dl>
      </details>
      {removing && <Confirm title={t('Remover o bloco?')} action={t('Remover bloco')} onClose={() => setRemoving(null)} onConfirm={removing.remove}><p>{plural(count([removing.step]) - 1, 'Os {n} passos de dentro também saem.', 'Os {n} passos de dentro também saem.')}</p></Confirm>}
      {pacing && <Pacing time={pauseTime(steps)} places={loose(steps)} there={pauses(steps)} onClose={() => setPacing(false)} onSave={(a, b, all) => setSteps(paced(all ? retimed(steps, a, b) : steps, a, b))} />}
      {leaving}
    </Dialog>
  );
}

/** O mesmo intervalo em todo o roteiro, de uma vez. */
function Pacing({ time, places, there, onSave, onClose }: { time: [number, number]; /** Intervalos sem pausa e pausas que já existem. */ places: number; there: number; onSave: (minMs: number, maxMs: number, all: boolean) => void; onClose: () => void }) {
  const [from, setFrom] = useState(time[0] / 1000);
  const [to, setTo] = useState(time[1] / 1000);
  const [all, setAll] = useState(places === 0);
  const save = () => { onSave(ms(from), Math.max(ms(from), ms(to)), all); onClose(); };
  const total = places + (all ? there : 0);
  return (
    <Dialog title={t('Pausa entre todos os passos')} onClose={onClose} footer={<><Button onClick={onClose}>{t('Cancelar')}</Button><Button kind="primary" disabled={!total || !(from > 0 || to > 0)} onClick={save}>{all ? plural(total, 'Aplicar a {n} pausa', 'Aplicar a {n} pausas') : plural(total, 'Colocar {n} pausa', 'Colocar {n} pausas')}</Button></>}>
      <div className="cols">
        <Field label={t('De (segundos)')}><NumberInput min={0} step={0.5} value={from} onChange={setFrom} /></Field>
        <Field label={t('Até (segundos)')}><NumberInput min={0} step={0.5} value={to} onChange={setTo} /></Field>
      </div>
      {there > 0 && <Toggle label={there === 1 ? t('Mudar também a pausa que já existe') : plural(there, 'Mudar também a {n} pausa que já existe', 'Mudar também as {n} pausas que já existem')} checked={all} onChange={setAll} />}
      <p className="note">{t('Cada pausa sorteia um tempo entre os dois. Os passos de dentro dos blocos também recebem, e uma repetição ganha uma pausa entre uma volta e outra.')}</p>
    </Dialog>
  );
}

interface ListProps {
  steps: Step[]; prefix: string; first: number; self: string;
  /** Duração das pausas novas. */
  time: [number, number];
  extra?: ReactNode;
  onChange: (s: Step[]) => void; shift: (uid: number, dir: -1 | 1) => void; ask: (s: Step, remove: () => void) => void;
}

function Steps({ steps, prefix, first, extra, onChange, ...rest }: ListProps) {
  const put = (s: Step, at: number, what: string) => { onChange([...steps.slice(0, at), s, ...steps.slice(at)]); focus(s.uid, what); };
  const add = (at = steps.length) => put(make('click'), at, 'select');
  const wait = (at = steps.length) => put(pause(...rest.time), at, 'input');
  return (
    <>
      {steps.length > 0 && <ol className="steps">{steps.map((s, i) => (
        <Item key={s.uid} step={s} place={`${prefix}${first + i}`} {...rest}
          edges={[!prefix && i === 0, !prefix && i === steps.length - 1]}
          onChange={(x) => onChange(steps.map((y, j) => (j === i ? x : y)))}
          gap={i > 0 && <div className="gap">
            {tight(steps, i) && <button type="button" title={t('Colocar uma pausa antes do passo {place}', { place: `${prefix}${first + i}` })} onClick={() => wait(i)}><Timer size={13} aria-hidden />{t('Pausa')}</button>}
            <button type="button" title={t('Colocar um passo antes do {place}', { place: `${prefix}${first + i}` })} onClick={() => add(i)}><Plus size={13} aria-hidden />{t('Passo')}</button>
          </div>}
          onRemove={() => rest.ask(s, () => onChange(steps.filter((_, j) => j !== i)))} />
      ))}</ol>}
      <div className="row adding">
        <Button kind={prefix ? 'ghost' : 'plain'} icon={<Plus size={15} />} onClick={() => add()}>{prefix ? t('Adicionar passo aqui') : t('Adicionar passo')}</Button>
        {steps.length > 0 && steps[steps.length - 1].type !== 'wait' && <Button kind="ghost" icon={<Timer size={15} />} onClick={() => wait()}>{prefix ? t('Adicionar pausa aqui') : t('Adicionar pausa')}</Button>}
        {extra}
      </div>
    </>
  );
}

function Item({ step: s, place, edges, gap, onChange, onRemove, ...rest }: { step: Step; place: string; edges: [boolean, boolean]; gap: ReactNode; onChange: (s: Step) => void; onRemove: () => void } & Pick<ListProps, 'self' | 'time' | 'shift' | 'ask'>) {
  const [more, setMore] = useState(false);
  const blocks = blocksOf(s);
  return (
    <li data-step={s.uid}>
      {gap}
      <div className="step">
        <span className="place">{place}</span>
        <select aria-label={t('Passo {place}', { place })} title={summary(s)[0]} value={s.type} onChange={(e) => onChange(become(s, e.target.value as Step['type']))}>
          {GROUPS.map((g) => <optgroup key={g.label} label={g.label}>{Object.entries(g.steps).filter(([k]) => canBecome(s, k as Step['type'])).map(([k, v]) => <option key={k} value={k}>{v.label}</option>)}</optgroup>)}
        </select>
        <div className="args"><Fields step={s} self={rest.self} onChange={onChange} /></div>
        <IconButton label={t('Mais opções')} aria-expanded={more} aria-pressed={customized(s)} onClick={() => setMore(!more)}><SlidersHorizontal size={15} /></IconButton>
        <IconButton label={t('Subir')} data-up disabled={edges[0]} onClick={() => rest.shift(s.uid!, -1)}><ArrowUp size={15} /></IconButton>
        <IconButton label={t('Descer')} data-down disabled={edges[1]} onClick={() => rest.shift(s.uid!, 1)}><ArrowDown size={15} /></IconButton>
        <IconButton label={t('Remover passo')} onClick={onRemove}><X size={15} /></IconButton>
      </div>
      {more && <div className="extra"><Extra step={s} onChange={onChange} /><label className="check"><input type="checkbox" checked={!!s.optional} onChange={(e) => onChange({ ...s, optional: e.target.checked })} /> {t('Se falhar, continuar no próximo passo')}</label></div>}
      {blocks.map((b) => (
        <div key={b} className="nest">
          {blocks.length > 1 && <b>{b === 'steps' ? t('Então') : t('Senão')}</b>}
          <Steps {...rest} steps={inside(s, b)} prefix={`${place}.`} first={b === 'steps' ? 1 : inside(s, 'steps').length + 1} onChange={(x) => onChange({ ...s, [b]: x } as Step)} />
        </div>
      ))}
    </li>
  );
}

const customized = (s: Step) => !!s.optional || (s.type === 'type' && (s.clear || s.delayMs > 0)) || (s.type === 'extract' && (!!s.attribute || !!s.pattern || s.all)) || (s.type === 'ask' && (!!s.sites || !!s.assistant || !!s.model || s.max !== 30 || s.minutes !== 5));

const text = (label: string, value: string, set: (v: string) => void) => <input key={label} aria-label={label} placeholder={label} spellCheck={false} value={value} onChange={(e) => set(e.target.value)} />;
const number = (label: string, value: number, set: (v: number) => void, step = 0.5) => <label key={label} className="inline"><NumberInput step={step} min={step < 1 ? 0 : undefined} value={value} onChange={set} />{label}</label>;
const check = (label: string, value: boolean, set: (v: boolean) => void) => <label key={label} className="check"><input type="checkbox" checked={value} onChange={(e) => set(e.target.checked)} /> {label}</label>;
const ms = (seconds: number) => Math.max(0, Math.round(seconds * 1000));

function Fields({ step: s, self, onChange }: { step: Step; self: string; onChange: (s: Step) => void }) {
  const { data } = useApp();
  const selector = 'selector' in s && text(t('Seletor'), s.selector, (v) => onChange({ ...s, selector: v }));
  switch (s.type) {
    case 'goto': return text(t('site.com/pagina'), s.url, (url) => onChange({ ...s, url }));
    case 'openTab': return text(t('Endereço (vazio abre em branco)'), s.url, (url) => onChange({ ...s, url }));
    case 'switchTab': return text(t('Número da aba ou parte do título'), s.target, (target) => onChange({ ...s, target }));
    case 'closeTab': return text(t('Número ou título (vazio fecha a atual)'), s.target ?? '', (target) => onChange({ ...s, target }));
    case 'waitFor': return <>{selector}{number(t('s no máximo'), s.timeoutMs / 1000, (v) => onChange({ ...s, timeoutMs: ms(v) }))}</>;
    case 'wait': return <>{number(t('a'), s.minMs / 1000, (v) => onChange({ ...s, minMs: ms(v), maxMs: Math.max(ms(v), s.maxMs) }))}{number(t('segundos'), s.maxMs / 1000, (v) => onChange({ ...s, maxMs: ms(v) }))}</>;
    case 'scroll': return number('px', s.y, (y) => onChange({ ...s, y }), 100);
    case 'screenshot': return <span className="dim">{t('Salva uma imagem na pasta de resultados')}</span>;
    case 'click': case 'hover': return selector;
    case 'type': return <>{selector}{text(t('Texto'), s.text, (v) => onChange({ ...s, text: v }))}</>;
    case 'select': return <>{selector}{text(t('Opção (texto ou valor)'), s.value, (value) => onChange({ ...s, value }))}</>;
    case 'press': return <select aria-label={t('Tecla')} value={s.key} onChange={(e) => onChange({ ...s, key: e.target.value })}>{KEYS.map((k) => <option key={k}>{k}</option>)}</select>;
    case 'upload': return <>{selector}{text(t('Caminho do arquivo'), s.path, (path) => onChange({ ...s, path }))}<IconButton label={t('Escolher arquivo')} onClick={async () => { const f = await open(); if (typeof f === 'string') onChange({ ...s, path: f }); }}><FolderOpen size={15} /></IconButton></>;
    case 'extract': return <>{selector}{text(t('Guardar como'), s.name, (name) => onChange({ ...s, name }))}</>;
    case 'setVar': return <>{text(t('Nome da variável'), s.name, (name) => onChange({ ...s, name }))}<textarea aria-label={t('Valor')} rows={1} className="auto" spellCheck={false} placeholder={t('Valor; uma linha por item, se for uma lista')} value={s.value} onChange={(e) => onChange({ ...s, value: e.target.value })} /></>;
    case 'totp': return <>{text(t('Chave ou {{coluna}}'), s.secret, (secret) => onChange({ ...s, secret }))}{text(t('Guardar como'), s.name, (name) => onChange({ ...s, name }))}</>;
    case 'saveRow': return <>{text(t('Nome do arquivo'), s.file, (file) => onChange({ ...s, file }))}<textarea aria-label={t('Colunas')} rows={3} spellCheck={false} placeholder={`${t('Produto')} = ${slot('produto')}\n${t('Preço')} = ${slot('preco')}`} value={s.columns} onChange={(e) => onChange({ ...s, columns: e.target.value })} /></>;
    case 'eval': return <><textarea aria-label={t('Código')} rows={3} className="mono" spellCheck={false} value={s.code} onChange={(e) => onChange({ ...s, code: e.target.value })} />{text(t('Guardar retorno como'), s.name, (name) => onChange({ ...s, name }))}</>;
    case 'ask': return <Ask step={s} onChange={onChange} />;
    case 'if': return <If value={s.condition} onChange={(condition) => onChange({ ...s, condition })} />;
    case 'while': return <><If value={s.condition} onChange={(condition) => onChange({ ...s, condition })} />{number(t('voltas no máximo'), s.max, (v) => onChange({ ...s, max: Math.max(1, Math.round(v)) }), 1)}</>;
    case 'repeat': return <>{text(t('Quantas vezes'), s.times, (times) => onChange({ ...s, times }))}<span className="dim">{t('vezes')}</span></>;
    case 'forElements': return selector;
    case 'forItems': return text(t('Nome da lista'), s.list, (list) => onChange({ ...s, list }));
    case 'break': case 'continue': return null;
    case 'runScript': return (
      <select aria-label={t('Roteiro')} value={s.scriptId} onChange={(e) => onChange({ ...s, scriptId: e.target.value })}>
        <option value="" disabled>{t('Escolha o roteiro')}</option>
        {lostEngine(data.scripts, s.scriptId) && <option value={s.scriptId}>{t('Roteiro apagado##o da lista')}</option>}
        {data.scripts.filter((x) => x.id !== self).map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}
      </select>
    );
    case 'stop': return <>{text(t('Mensagem (opcional)'), s.message, (message) => onChange({ ...s, message }))}{check(t('como falha'), s.error, (error) => onChange({ ...s, error }))}</>;
  }
}

function Extra({ step: s, onChange }: { step: Step; onChange: (s: Step) => void }) {
  if (s.type === 'type') return <>{check(t('Apagar o que já está no campo'), s.clear, (clear) => onChange({ ...s, clear }))}{number(t('ms entre as teclas'), s.delayMs, (v) => onChange({ ...s, delayMs: Math.max(0, Math.round(v)) }), 10)}</>;
  if (s.type === 'ask') return <AskExtra step={s} onChange={onChange} />;
  if (s.type === 'extract') {
    return (
      <>
        <Field label={t('Atributo')} hint={t('Vazio lê o texto. Para links, href.')}><input spellCheck={false} value={s.attribute} onChange={(e) => onChange({ ...s, attribute: e.target.value })} /></Field>
        <Field label={t('Só o trecho que combina com')} hint={rich('Expressão regular, como {example}', { example: <code>\d+</code> })}><input className="mono" spellCheck={false} value={s.pattern} onChange={(e) => onChange({ ...s, pattern: e.target.value })} /></Field>
        {check(t('Todos os elementos, como lista'), s.all, (all) => onChange({ ...s, all }))}
      </>
    );
  }
  return null;
}

interface AskProps { step: Step & { type: 'ask' }; onChange: (s: Step) => void }

/** Os assistentes que trabalham sozinhos; `null` até o núcleo responder. */
function useAlone(): Found[] | null {
  const [all, setAll] = useState<Found[] | null>(null);
  useEffect(() => {
    // Sem `attempt`, que apagaria da tela um erro que a pessoa ainda não leu: aqui ninguém pediu nada.
    const look = () => call<{ list: Found[] }>('assistants').then((r) => setAll(r.list.filter((a) => a.alone)), () => {});
    look();
    // A pessoa pode ter ido instalar um e voltado.
    window.addEventListener('focus', look);
    return () => window.removeEventListener('focus', look);
  }, []);
  return all;
}

function Ask({ step: s, onChange }: AskProps) {
  const all = useAlone();
  const who = all?.find((a) => a.installed && (!s.assistant || a.id === s.assistant));
  return (
    <>
      <textarea aria-label={t('Pedido')} rows={3} placeholder={t('O que a IA deve fazer nesta aba, com as suas palavras')} value={s.request} onChange={(e) => onChange({ ...s, request: e.target.value })} />
      {text(t('Guardar a resposta como (opcional)'), s.name, (name) => onChange({ ...s, name }))}
      {who && <span className="note">{t('O texto da página e dos campos dela vai para o serviço do {name}, na sua conta. A senha do perfil nunca vai.', { name: who.name })}</span>}
      {all && !who && <span className="note warn">{t('Nenhum assistente que trabalhe sozinho está instalado. Veja em API e ajustes > Assistentes de IA.')}</span>}
    </>
  );
}

/** Onde ela pode agir, quem faz e até quanto. */
function AskExtra({ step: s, onChange }: AskProps) {
  const all = useAlone() ?? [];
  const whole = (v: number, most: number) => Math.min(most, Math.max(1, Math.round(v)));
  return (
    <>
      <Field label={t('Sites permitidos')} hint={t('Separados por vírgula, cada um com os subdomínios. Vazio, só o site da página aberta.')}><input spellCheck={false} placeholder={t('site.com')} value={s.sites} onChange={(e) => onChange({ ...s, sites: e.target.value })} /></Field>
      <Field label={t('Assistente')}>
        <select value={s.assistant} onChange={(e) => onChange({ ...s, assistant: e.target.value })}>
          <option value="">{t('O primeiro instalado')}</option>
          {all.map((a) => <option key={a.id} value={a.id}>{a.name}{!a.installed && ` · ${t('não instalado')}`}</option>)}
        </select>
      </Field>
      <Field label={t('Modelo##da IA')} hint={t('Vazio usa o Sonnet. Também aceita haiku, que gasta menos, e opus.')}><input spellCheck={false} placeholder="sonnet" value={s.model} onChange={(e) => onChange({ ...s, model: e.target.value })} /></Field>
      {number(t('ações no máximo'), s.max, (v) => onChange({ ...s, max: whole(v, 500) }), 1)}
      {number(t('minutos no máximo'), s.minutes, (v) => onChange({ ...s, minutes: whole(v, 240) }), 1)}
    </>
  );
}

function If({ value: c, onChange }: { value: Condition; onChange: (c: Condition) => void }) {
  const change = (test: Condition['test']) => onChange(test === 'compare' ? { test, left: '', op: 'equals', right: '' } : { test, selector: 'selector' in c ? c.selector : '' });
  return (
    <>
      <select aria-label={t('Condição')} className="fit" value={c.test} onChange={(e) => change(e.target.value as Condition['test'])}>
        <option value="exists">{t('existir')}</option><option value="missing">{t('não existir')}</option><option value="compare">{t('o valor')}</option>
      </select>
      {c.test !== 'compare' ? text(t('Seletor'), c.selector, (selector) => onChange({ ...c, selector })) : (
        <>
          {text(t('{{variavel}}'), c.left, (left) => onChange({ ...c, left }))}
          <select aria-label={t('Comparação')} className="fit" value={c.op} onChange={(e) => onChange({ ...c, op: e.target.value as typeof c.op })}>{Object.entries(COMPARE).map(([k, v]) => <option key={k} value={k}>{v}</option>)}</select>
          {c.op !== 'empty' && c.op !== 'filled' && text(t('Valor'), c.right, (right) => onChange({ ...c, right }))}
        </>
      )}
    </>
  );
}
