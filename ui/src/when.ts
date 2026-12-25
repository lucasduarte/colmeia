// Quando um agendamento roda: o que a tela monta e como o descreve.
import { clock, hourStyle, lang, list, locale, plural, t, week } from './lang.ts';
import type { Schedule, When } from './types';

/** 0 é o domingo, como no núcleo. */
export const DAYS = [t('Dom'), t('Seg'), t('Ter'), t('Qua'), t('Qui'), t('Sex'), t('Sáb')];
const pad = (n: number) => String(n).padStart(2, '0');
const inOneHour = (now: number) => { const d = new Date(now + 3600e3); return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:00`; };

/** Em espanhol, uma hora é no singular: "a la 1:00". */
const oneOClock = (text: string) => (lang() === 'es' ? text.replace(/\ba las (0?1:)/, 'a la $1') : text);

export function describe(w: When): string {
  switch (w.type) {
    case 'once': return oneOClock(t('Uma vez, em {date}', { date: new Date(w.at).toLocaleString(locale(), { day: 'numeric', month: 'long', hour: hourStyle(), minute: '2-digit' }) }));
    case 'daily': return oneOClock(!w.days.length || w.days.length === 7 ? t('Todo dia às {time}', { time: clock(w.time) }) : t('{days} às {time}', { days: list(week().filter((d) => w.days.includes(d)).map((d) => DAYS[d])), time: clock(w.time) }));
    case 'monthly': return oneOClock(t('Todo dia {day} do mês às {time}', { day: lang() === 'fr' && w.day === 1 ? '1er' : w.day, time: clock(w.time) }));
    case 'every': return w.minutes === 1 ? t('A cada minuto') : w.minutes % 60 ? plural(w.minutes, 'A cada {n} minuto', 'A cada {n} minutos') : w.minutes === 60 ? t('A cada hora') : plural(w.minutes / 60, 'A cada {n} hora', 'A cada {n} horas');
  }
}

/** O horário de antes em outro tipo de agendamento: a hora continua, e o resto começa do começo. */
export function turned(when: When, type: When['type'], now = Date.now()): When {
  const time = 'time' in when ? when.time : '09:00';
  return type === 'once' ? { type, at: inOneHour(now) } : type === 'daily' ? { type, time, days: [] } : type === 'monthly' ? { type, day: 1, time } : { type, minutes: 60 };
}

/** Editar não liga o que estava desligado. Um agendamento de uma vez só se desliga depois de rodar; dar outra data a ele é pedir de novo. */
export function staysOn(before: Pick<Schedule, 'enabled' | 'when'> | undefined, after: When) {
  const again = after.type === 'once' && JSON.stringify(after) !== JSON.stringify(before?.when);
  return !before || before.enabled || again;
}
