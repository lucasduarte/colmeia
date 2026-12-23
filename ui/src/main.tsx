import { invoke } from '@tauri-apps/api/core';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { LANGS, locale, setLang, type Lang, type Words } from './lang';
import './styles.css';

// A língua vem antes do resto: os textos das constantes são escolhidos quando os módulos carregam.
const words = import.meta.glob<Words>('./lang/*.json', { import: 'default' });
const told = await invoke<Lang>('language').catch((): Lang => 'en');
const chosen = told in LANGS ? told : 'en';
setLang(chosen, await words[`./lang/${chosen}.json`]?.());
document.documentElement.lang = locale();
const [{ App }, { AppProvider }] = await Promise.all([import('./App'), import('./store')]);

createRoot(document.getElementById('root')!).render(<StrictMode><AppProvider><App /></AppProvider></StrictMode>);
