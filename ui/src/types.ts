import type { Lang } from './lang';

export type Source = 'proxy' | 'system' | 'custom';

/** De onde sai a identidade de um perfil novo: sorteada menos a placa de vídeo, toda sorteada ou a que está na tela. */
export type NewIdentity = 'auto' | 'random' | 'given';

export interface Fingerprint {
  seed: number;
  userAgent: string | null;
  timezoneSource: Source;
  timezone: string | null;
  languageSource: Source;
  languages: string[];
  geoSource: Source;
  latitude: number | null;
  longitude: number | null;
  webrtc: 'proxy' | 'real' | 'disabled';
  cpuCores: number | null;
  memoryGb: number | null;
  webglVendor: string | null;
  webglRenderer: string | null;
  canvasNoise: boolean;
  audioNoise: boolean;
}

export type Cleanup = 'keep' | 'data' | 'profile';
export interface Reminder { at: string; text: string; everyDays: number; notified: boolean; againAt: string | null }
export interface Account { username: string; password: string; totp: string }

/** De onde veio um perfil local, copiado por uma versão anterior. */
export interface Local { browser: 'chrome' | 'edge' | 'brave' | 'chromium'; label: string }

export interface Profile {
  id: string;
  name: string;
  groupId: string | null;
  engineId: string | null;
  proxyId: string | null;
  startUrls: string[];
  reopenTabs: boolean;
  keepAlive: boolean;
  /** Vazio vale para todas as abas. */
  keepAliveSites: string[];
  local: Local | null;
  /** Modo eco: as páginas desenham no máximo `ecoFps` quadros por segundo. */
  eco: boolean;
  ecoFps: number;
  statusId: string | null;
  tags: string[];
  favorite: boolean;
  reminder: Reminder | null;
  account: Account;
  cleanup: Cleanup;
  mute: boolean;
  blockImages: boolean;
  blockAds: boolean;
  downloadDir: string | null;
  launchArgs: string[];
  /** Preenchido quando o perfil tem senha. */
  lock: object | null;
  notes: string;
  color: string;
  /** Número de que sai o desenho; 0 usa o id. */
  avatar: number;
  position: number;
  fingerprint: Fingerprint;
  extensionIds: string[];
  excludedExtensionIds: string[];
  createdAt: string;
  lastOpenedAt: string | null;
  lastCountry: string | null;
  restoreCookies: boolean;
  deletedAt: string | null;
}

/** Miniatura da aba que está na frente. */
export interface Photo { profileId: string; targetId: string; front: boolean; image: string | null }

export interface Group { id: string; name: string; color: string; position: number }
export type Status = Group;

export interface ProxyCheck {
  ok: boolean; ip: string; country: string; countryCode: string; city: string; timezone: string;
  latencyMs: number; error: string; checkedAt: string;
}
export interface Proxy {
  id: string; name: string; kind: 'http' | 'socks5' | 'wireguard'; host: string; port: number;
  username: string; password: string; changeUrl: string; lastCheck: ProxyCheck | null;
}

export interface Engine {
  id: string; name: string; kind: 'chrome' | 'edge' | 'brave' | 'chromium' | 'firefox' | 'light';
  path: string; version: string; origin: 'system' | 'downloaded' | 'custom';
}

export interface Extension {
  id: string; name: string; version: string; description: string;
  storeId: string | null; firefoxOnly: boolean; allProfiles: boolean; addedAt: string;
  /** Pode mandar a navegação por outro caminho; num perfil com proxy, só entra se escolhida. */
  controlsProxy: boolean;
  /** Muda a cada instalação. */
  stamp: string;
}

export type Condition =
  | { test: 'exists' | 'missing'; selector: string }
  | { test: 'compare'; left: string; op: 'equals' | 'differs' | 'contains' | 'lacks' | 'greater' | 'less' | 'empty' | 'filled' | 'matches'; right: string };

export type Step = (
  | { type: 'goto' | 'openTab'; url: string }
  | { type: 'switchTab'; target: string }
  | { type: 'closeTab'; target?: string }
  | { type: 'screenshot' | 'break' | 'continue' }
  | { type: 'waitFor'; selector: string; timeoutMs: number }
  | { type: 'wait'; minMs: number; maxMs: number }
  | { type: 'scroll'; y: number }
  | { type: 'click' | 'hover'; selector: string }
  | { type: 'type'; selector: string; text: string; clear: boolean; delayMs: number }
  | { type: 'select'; selector: string; value: string }
  | { type: 'press'; key: string }
  | { type: 'upload'; selector: string; path: string }
  | { type: 'extract'; selector: string; name: string; attribute: string; pattern: string; all: boolean }
  | { type: 'setVar'; name: string; value: string }
  | { type: 'totp'; secret: string; name: string }
  | { type: 'saveRow'; file: string; columns: string }
  | { type: 'eval'; code: string; name: string }
  | { type: 'ask'; request: string; /** Vazio é só o da página aberta. */ sites: string; name: string; /** Vazio é o primeiro instalado. */ assistant: string; model: string; max: number; minutes: number }
  | { type: 'if'; condition: Condition; steps: Step[]; otherwise: Step[] }
  | { type: 'repeat'; times: string; steps: Step[] }
  | { type: 'while'; condition: Condition; max: number; steps: Step[] }
  | { type: 'forElements'; selector: string; steps: Step[] }
  | { type: 'forItems'; list: string; steps: Step[] }
  | { type: 'runScript'; scriptId: string }
  | { type: 'stop'; error: boolean; message: string }
) & { optional?: boolean; uid?: number };

export interface RunOptions { profileIds: string[]; atOnce: number; closeAfter: boolean; headless: boolean; light: boolean; dataFile: string | null; dataMode: 'one' | 'all' }

export interface Script { id: string; name: string; steps: Step[]; limitMinutes: number; options: RunOptions; updatedAt: string }

export type When =
  | { type: 'once'; at: string }
  | { type: 'daily'; time: string; days: number[] }
  | { type: 'monthly'; day: number; time: string }
  | { type: 'every'; minutes: number };

export interface Schedule {
  id: string; scriptId: string; enabled: boolean; when: When; options: RunOptions; catchUp: boolean;
  nextRunAt: string | null; lastRunAt: string | null; lastRunId: string | null; lastProblem: string;
}

export interface Run {
  id: string; scriptName: string; scheduled: boolean; assistant: boolean; startedAt: string; finishedAt: string | null; cancelled: boolean; resultsDir: string; problem: string;
  profiles: {
    profileId: string; name: string; status: 'waiting' | 'running' | 'done' | 'error' | 'cancelled' | 'skipped';
    step: string; row: number; rows: number; saved: number; message: string; log: string[]; /** O que a IA fez, na ordem. */ did: string[]; data: Record<string, unknown>;
  }[];
}

export interface Settings {
  language: Lang;
  defaultEngineId: string | null; apiEnabled: boolean; apiPort: number; apiToken: string;
  backupDir: string; backupEveryHours: number; backupKeep: number; backupPassword: string;
  lastBackupAt: string | null; windowGap: number; guardCountry: boolean; namePlate: boolean; braveSavesProxy: boolean; closeToTray: boolean;
  hookUrl: string;
  /** Limita a `autoEcoFps` os navegadores que não estão na frente. */
  autoEco: boolean; autoEcoFps: number;
  backupDownloads: boolean;
  look: { windows: string; wallAll: boolean; wallSize: string; /** Divisão da tela no modo jogos. */ games: string; /** Parte do jogo grande, em %. */ gamesShare: number };
  hotkeys: { paste: string; pauseSync: string; arrange: string; hide: string };
  aliveSavesBattery: boolean;
  /** Em MB; 0 não suspende. */
  aliveMinFreeMb: number;
  sync: SyncOptions;
  linkRules: { site: string; profileId: string }[];
  blockLevel: 'light' | 'normal' | 'pro' | 'custom';
  blockExceptions: string[];
  /** Endereços que nunca usam proxy. */
  directSites: string[];
  mcpEnabled: boolean; mcpToken: string; mcpAccess: 'read' | 'write' | 'full';
  remoteDelete: boolean;
}

export interface SyncOptions { mouse: boolean; scroll: boolean; keyboard: boolean; urls: boolean; tabs: boolean; delayMinMs: number; delayMaxMs: number }

/** `key` é o perfil ou o dia. */
export interface Traffic { key: string; site: string; up: number; down: number }
export interface Usage { sites: Traffic[]; days: Traffic[] }

/** Um assistente de IA que o app conhece. `alone`: trabalha sozinho, no passo "Pedir à IA". */
export interface Found { id: string; name: string; plan: string; installed: boolean; alone: boolean }

export interface Recording { profileId: string; steps: Step[]; notes: string[]; live: boolean }

/** Perfis que abrem juntos, cada janela no seu lugar. */
export interface Kit { id: string; name: string; seats: { profileId: string; spot: { x: number; y: number; w: number; h: number } | null; maximized: boolean }[] }

export interface Data {
  profiles: Profile[]; groups: Group[]; statuses: Status[]; proxies: Proxy[]; extensions: Extension[];
  scripts: Script[]; schedules: Schedule[]; kits: Kit[]; engines: Engine[]; light: Engine | null; /** Ids dos que faltam neste computador. */ missingEngines: string[]; settings: Settings; dataDir: string; profilesDir: string; /** Falso com o disco dos perfis desconectado. */ profilesReady: boolean; /** A API responde agora; ligada nos ajustes, ela pode não ter conseguido a porta. */ apiUp: boolean; ownProfilesDir: boolean;
}

export interface Running { profileId: string; pid: number; debugPort: number; ws?: string; startedAt: string; headless: boolean; /** Só as janelas deste perfil estão escondidas. */ hidden: boolean; pages: { targetId: string; url: string; title: string; /** Limite de quadros só desta aba; 0 é sem eco. */ ownEco: number | null; /** Limite que vale agora. */ eco: number; /** O limite de agora vem do eco automático. */ resting: boolean; /** Sem som, pela escolha feita no app. */ muted: boolean }[] }
export interface Sessions {
  running: Running[];
  opening: string[];
  /** Já fecharam, mas os dados ainda estão sendo cifrados ou apagados. */
  closing: string[];
  sync: { master: string; followers: string[]; paused: boolean; out: string[]; lost: Record<string, string> } | null;
  alivePaused: 'bateria' | 'memória' | null;
  /** Links de outros programas à espera da escolha do perfil. */
  links: string[];
  /** Jogos dentro do app. `covered`: outra aba se abriu por cima. */
  games: { profileId: string; targetId: string; covered: boolean }[];
  /** O app está escondido na bandeja. */
  tray: boolean;
  /** A única aba com som. */
  solo: string | null;
  /** O atalho de esconder tudo está valendo. */
  hidden: boolean;
}

export interface Monitor { index: number; primary: boolean; work: { x: number; y: number; w: number; h: number } }
export interface Arrange { mode: 'grid' | 'cascade' | 'stack'; monitors: number[]; columns: number; gap: number }
export interface Outcome { profileId: string; ok: boolean; error: string; countryChanged: boolean; locked: boolean; /** A pessoa mandou fechar antes de ele abrir. */ gaveUp: boolean }
