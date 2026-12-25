import { t } from './lang.ts';
import { byText, nameOf, slot } from './steps.ts';
import type { Step } from './types';

interface Template { name: string; about: string; steps: Step[] }

const wait = (minMs: number, maxMs: number): Step => ({ type: 'wait', minMs, maxMs });
const USER = 'input[type=email], input[autocomplete~=username], input[name*=user i], input[name*=email i], input[name*=login i]';
const CODE = 'input[autocomplete=one-time-code], input[name*=otp i], input[name*=code i], input[name*=totp i]';

/** Pontos de partida: cada um abre no editor, pronto para ajustar ao site. */
export const TEMPLATES: Template[] = [
  {
    name: t('Entrar na conta'), about: t('Usa o usuário, a senha e a chave de dois fatores da aba Conta de cada perfil.'),
    steps: [
      { type: 'goto', url: t('site.com/login') },
      { type: 'type', selector: USER, text: slot('usuario'), clear: true, delayMs: 60 },
      { type: 'if', condition: { test: 'missing', selector: 'input[type=password]' }, steps: [{ type: 'press', key: 'Enter' }], otherwise: [] },
      { type: 'type', selector: 'input[type=password]', text: slot('senha'), clear: true, delayMs: 60 },
      { type: 'press', key: 'Enter' },
      wait(3000, 5000),
      { type: 'if', condition: { test: 'exists', selector: CODE }, otherwise: [], steps: [
        { type: 'totp', secret: slot('chave2fa'), name: nameOf('codigo') },
        { type: 'type', selector: CODE, text: slot('codigo'), clear: true, delayMs: 60 },
        { type: 'press', key: 'Enter' },
      ] },
    ],
  },
  {
    name: t('Conferir quais contas estão logadas'), about: t('Monta uma planilha com o perfil e a situação de cada um.'),
    steps: [
      { type: 'goto', url: t('site.com') },
      wait(2000, 3000),
      { type: 'setVar', name: nameOf('situacao'), value: t('precisa entrar') },
      { type: 'if', condition: { test: 'missing', selector: byText(t('Entrar')) }, steps: [{ type: 'setVar', name: nameOf('situacao'), value: t('logada') }], otherwise: [] },
      { type: 'saveRow', file: t('contas'), columns: `${t('Perfil')} = ${slot('perfil')}\n${t('Situação')} = ${slot('situacao')}\n${t('Conferido')} = ${slot('data')} ${slot('hora')}` },
    ],
  },
  {
    name: t('Visitar uma lista de sites'), about: t('Abre cada site, rola a página e espera um tempo diferente em cada um.'),
    steps: [
      { type: 'setVar', name: 'sites', value: 'wikipedia.org\nexample.com' },
      { type: 'forItems', list: 'sites', steps: [
        { type: 'goto', url: '{{item}}', optional: true },
        { type: 'repeat', times: slot('aleatorio', ':2-5'), steps: [{ type: 'scroll', y: 500 }, wait(1500, 6000)] },
      ] },
    ],
  },
  {
    name: t('Resumir as novidades de vários sites'), about: t('A IA lê cada site da lista, como site.com, e guarda um resumo na planilha. Precisa do Claude Code neste computador.'),
    steps: [
      { type: 'setVar', name: 'sites', value: 'example.com\nexample.org' },
      { type: 'forItems', list: 'sites', steps: [
        { type: 'goto', url: '{{item}}', optional: true },
        { type: 'ask', request: t('Leia esta página e resuma em até três frases o que há de mais importante nela. Não entre em outras páginas.'), sites: '{{item}}', name: nameOf('resumo'), assistant: '', model: '', max: 10, minutes: 5, optional: true },
        { type: 'saveRow', file: t('resumos'), columns: `${t('Site')} = {{item}}\n${t('Resumo')} = ${slot('resumo')}\n${t('Conferido')} = ${slot('data')} ${slot('hora')}` },
      ] },
    ],
  },
  {
    name: t('Coletar uma lista de produtos'), about: t('Lê nome, preço e link de cada item e passa por todas as páginas.'),
    steps: [
      { type: 'goto', url: t('site.com/produtos') },
      { type: 'waitFor', selector: t('.produto'), timeoutMs: 15000 },
      { type: 'repeat', times: '50', steps: [
        { type: 'forElements', selector: t('.produto'), steps: [
          { type: 'extract', selector: `${slot('elemento')} >> h2`, name: nameOf('nome'), attribute: '', pattern: '', all: false },
          { type: 'extract', selector: `${slot('elemento')} >> ${t('.preco')}`, name: nameOf('preco'), attribute: '', pattern: '', all: false, optional: true },
          { type: 'extract', selector: `${slot('elemento')} >> a`, name: 'link', attribute: 'href', pattern: '', all: false, optional: true },
          { type: 'saveRow', file: t('produtos'), columns: `${t('Nome')} = ${slot('nome')}\n${t('Preço')} = ${slot('preco')}\n${t('Link')} = {{link}}` },
        ] },
        { type: 'if', condition: { test: 'missing', selector: byText(t('Próxima##link do site')) }, steps: [{ type: 'break' }], otherwise: [] },
        { type: 'click', selector: byText(t('Próxima##link do site')) },
        wait(1500, 3000),
      ] },
    ],
  },
  {
    name: t('Preencher um formulário com a planilha'), about: t('Uma linha por envio. Ao executar, escolha a planilha e “Todas as linhas”.'),
    steps: [
      { type: 'goto', url: t('site.com/cadastro') },
      { type: 'type', selector: t('#nome'), text: slot('nome'), clear: true, delayMs: 40 },
      { type: 'type', selector: '#email', text: '{{email}}', clear: true, delayMs: 40 },
      { type: 'click', selector: 'button[type=submit]' },
      wait(2000, 3000),
      { type: 'screenshot' },
    ],
  },
  {
    name: t('Vigiar um valor na página'), about: t('Encerra com falha, e avisa, quando o valor cai abaixo do limite. Bom para agendar.'),
    steps: [
      { type: 'goto', url: t('site.com/produto') },
      { type: 'extract', selector: t('.preco'), name: nameOf('valor'), attribute: '', pattern: '', all: false },
      { type: 'saveRow', file: t('valores'), columns: `${t('Quando')} = ${slot('data')} ${slot('hora')}\n${t('Valor')} = ${slot('valor')}` },
      { type: 'if', condition: { test: 'compare', left: slot('valor'), op: 'less', right: '100' }, steps: [{ type: 'stop', error: true, message: t('O valor caiu para {{valor}}') }], otherwise: [] },
    ],
  },
  {
    name: t('Fotografar um site em cada perfil'), about: t('Salva uma imagem da tela por perfil, útil para comparar o que cada um vê.'),
    steps: [{ type: 'goto', url: t('site.com') }, wait(3000, 4000), { type: 'screenshot' }],
  },
];
