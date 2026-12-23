import { Fragment, type ReactNode } from 'react';
import { find } from './lang';

/** Como `t`, para uma frase com `<b>`, `<i>`, `<code>` ou `<kbd>` no meio, ou com elementos no lugar dos `{nomes}`. */
export function rich(text: string, vars: Record<string, ReactNode> = {}): ReactNode {
  const draw = (part: string): ReactNode[] => part.split(/(<(?:b|i|code|kbd)>.*?<\/(?:b|i|code|kbd)>|\{\w+\})/g).filter(Boolean).map((x, i) => {
    const tag = /^<(\w+)>(.*)<\/\1>$/s.exec(x);
    if (tag) { const Tag = tag[1] as 'b'; return <Tag key={i}>{draw(tag[2])}</Tag>; }
    const name = /^\{(\w+)\}$/.exec(x)?.[1];
    return <Fragment key={i}>{name && name in vars ? vars[name] : x}</Fragment>;
  });
  return draw(find(text));
}
