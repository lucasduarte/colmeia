//! Tipos compartilhados entre o banco, o lançador, a API local e a interface.

use crate::lang::Lang;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub group_id: Option<String>,
    /// Id de um motor detectado ou cadastrado; `None` usa o motor padrão das configurações.
    pub engine_id: Option<String>,
    pub proxy_id: Option<String>,
    pub start_urls: Vec<String>,
    /// Reabre as abas da última vez. As páginas iniciais ficam para quando não houver nenhuma.
    pub reopen_tabs: bool,
    /// Abas escondidas ou minimizadas continuam rodando como se estivessem na tela.
    pub keep_alive: bool,
    /// Só estes sites ficam ativos. Vazio vale para todas as abas.
    pub keep_alive_sites: Vec<String>,
    /// Gasta menos: as páginas desenham no máximo `eco_fps` quadros por segundo.
    pub eco: bool,
    pub eco_fps: u32,
    pub notes: String,
    pub status_id: Option<String>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub reminder: Option<Reminder>,
    pub account: Account,
    pub cleanup: Cleanup,
    /// Abre sem som.
    pub mute: bool,
    pub block_images: bool,
    /// Usa a lista de bloqueio escolhida nas configurações.
    pub block_ads: bool,
    /// Vazio usa a pasta `downloads` do próprio perfil.
    pub download_dir: Option<String>,
    /// Opções extras de linha de comando do navegador.
    pub launch_args: Vec<String>,
    /// Preenchido quando o perfil tem senha; os dados ficam cifrados no disco.
    pub lock: Option<Lock>,
    /// Vazia ao criar pede uma que nenhum outro perfil tenha.
    pub color: String,
    /// Número de que sai o desenho do avatar. 0, o dos perfis de antes, usa o id.
    pub avatar: u32,
    /// Ordem manual na lista e na grade de janelas.
    pub position: i64,
    pub fingerprint: Fingerprint,
    /// Extensões próprias deste perfil, além das marcadas como "todos os perfis".
    pub extension_ids: Vec<String>,
    /// Extensões globais que este perfil não deve carregar.
    pub excluded_extension_ids: Vec<String>,
    pub created_at: String,
    pub last_opened_at: Option<String>,
    /// País de saída do proxy na última abertura, para perceber quando ele muda.
    pub last_country: Option<String>,
    /// Ligado ao restaurar um backup: a próxima abertura reinjeta os cookies salvos.
    pub restore_cookies: bool,
    /// Motor que gravou a cópia dos cookies. Outro motor começa recebendo essa cópia.
    pub cookies_from: Option<EngineKind>,
    /// Id desse motor. Dois do mesmo tipo dividem a pasta de dados, mas um pode não ler os cookies do outro.
    pub cookies_engine: Option<String>,
    /// Preenchido quando o perfil está na lixeira.
    pub deleted_at: Option<String>,
    /// Este perfil é a cópia de um perfil de um navegador deste computador, feita por uma versão anterior do app.
    pub local: Option<Local>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Local {
    pub browser: EngineKind,
    /// Pasta do perfil no navegador.
    pub source: String,
    /// Nome dele lá.
    pub label: String,
    /// Pasta da cópia. Fica fora do backup oficial.
    pub place: String,
}

impl Profile {
    /// Quadros por segundo no modo eco; 0 é sem limite.
    pub fn eco_limit(&self) -> u32 {
        if self.eco { self.eco_fps.clamp(1, crate::eco::MAX_FPS) } else { 0 }
    }
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            group_id: None,
            engine_id: None,
            proxy_id: None,
            start_urls: vec![],
            reopen_tabs: true,
            keep_alive: false,
            keep_alive_sites: vec![],
            eco: false,
            eco_fps: 30,
            notes: String::new(),
            status_id: None,
            tags: vec![],
            favorite: false,
            reminder: None,
            account: Account::default(),
            cleanup: Cleanup::Keep,
            mute: false,
            block_images: false,
            block_ads: false,
            download_dir: None,
            launch_args: vec![],
            lock: None,
            color: String::new(),
            avatar: 0,
            position: 0,
            fingerprint: Fingerprint::default(),
            extension_ids: vec![],
            excluded_extension_ids: vec![],
            created_at: now(),
            last_opened_at: None,
            last_country: None,
            restore_cookies: false,
            cookies_from: None,
            cookies_engine: None,
            deleted_at: None,
            local: None,
        }
    }
}

/// O que sobra depois que o navegador fecha. Em ordem, do que apaga menos para o que apaga mais.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "lowercase")]
pub enum Cleanup {
    #[default]
    Keep,
    /// Apaga cookies, histórico e downloads; a configuração do perfil fica.
    Data,
    /// Apaga o perfil inteiro.
    Profile,
}

/// Conta usada no perfil. Nos roteiros, vira `{{usuario}}`, `{{senha}}` e `{{chave2fa}}`.
#[derive(Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Account {
    pub username: String,
    pub password: String,
    /// Chave do aplicativo autenticador.
    pub totp: String,
}
impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Account({})", self.username)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Reminder {
    /// Horário local, como `2026-12-31T09:00`.
    pub at: String,
    pub text: String,
    /// Ao concluir, marca o próximo para tantos dias depois. 0 não repete.
    pub every_days: u32,
    /// O aviso já foi mostrado; fica pendente até a pessoa concluir.
    pub notified: bool,
    /// Adiado: avisa de novo nesta hora, sem mudar a data das repetições.
    pub again_at: Option<String>,
}

/// Chave que cifra os dados do perfil, guardada dentro de outra que só a senha abre.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Lock {
    pub salt: String,
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Status {
    pub id: String,
    pub name: String,
    pub color: String,
    pub position: i64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Segue o IP de saída do proxy.
    #[default]
    Proxy,
    /// Usa o valor real do computador.
    System,
    /// Usa o valor preenchido no perfil.
    Custom,
}

/// De onde sai a identidade de um perfil novo. Fuso, idioma, localização e WebRTC vêm sempre do modelo.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum NewIdentity {
    /// Núcleos, memória e semente sorteados; a placa de vídeo continua a do modelo.
    #[default]
    Auto,
    /// Tudo sorteado, também a placa de vídeo.
    Random,
    /// A do modelo, como a pessoa a viu. Em vários de uma vez, a semente é a única diferença entre eles.
    Given,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum WebRtc {
    /// Só trafega pelo proxy; não revela o IP real.
    #[default]
    Proxy,
    Real,
    /// Remove a API da página.
    Disabled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Fingerprint {
    /// Semente do ruído: fixa por perfil, para o resultado não mudar entre visitas.
    pub seed: u32,
    pub user_agent: Option<String>,
    pub timezone_source: Source,
    pub timezone: Option<String>,
    pub language_source: Source,
    pub languages: Vec<String>,
    pub geo_source: Source,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub webrtc: WebRtc,
    pub cpu_cores: Option<u32>,
    pub memory_gb: Option<u32>,
    pub webgl_vendor: Option<String>,
    pub webgl_renderer: Option<String>,
    pub canvas_noise: bool,
    pub audio_noise: bool,
}

impl Default for Fingerprint {
    fn default() -> Self {
        Self {
            seed: 0,
            user_agent: None,
            timezone_source: Source::Proxy,
            timezone: None,
            language_source: Source::Proxy,
            languages: vec![],
            geo_source: Source::Proxy,
            latitude: None,
            longitude: None,
            webrtc: WebRtc::Proxy,
            cpu_cores: None,
            memory_gb: None,
            webgl_vendor: None,
            webgl_renderer: None,
            canvas_noise: false,
            audio_noise: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub color: String,
    pub position: i64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProxyKind {
    #[default]
    Http,
    Socks5,
    /// VPN ligada só aos navegadores que a usam. O arquivo de configuração inteiro fica em `password`.
    Wireguard,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Proxy {
    pub id: String,
    pub name: String,
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    /// Endereço do fornecedor que troca o IP de um proxy móvel.
    pub change_url: String,
    pub last_check: Option<ProxyCheck>,
}
impl Proxy {
    /// Mesmo servidor e mesmas credenciais: a saída não muda.
    pub fn same_exit(&self, o: &Proxy) -> bool {
        (self.kind, &self.host, self.port, &self.username, &self.password) == (o.kind, &o.host, o.port, &o.username, &o.password)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ProxyCheck {
    pub ok: bool,
    pub ip: String,
    pub country: String,
    pub country_code: String,
    pub city: String,
    pub timezone: String,
    pub latitude: f64,
    pub longitude: f64,
    pub latency_ms: u64,
    pub error: String,
    pub checked_at: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum EngineKind {
    #[default]
    Chrome,
    Edge,
    Brave,
    Chromium,
    /// Só o Camoucat: o Firefox comum se declara automatizado para os sites.
    Firefox,
    /// O Chrome sem janela do Google (`chrome-headless-shell`), só para tarefas.
    Light,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Engine {
    pub id: String,
    pub name: String,
    pub kind: EngineKind,
    pub path: String,
    pub version: String,
    /// "system" (detectado), "downloaded" (baixado pelo app) ou "custom" (apontado pelo usuário).
    pub origin: String,
}

impl Engine {
    /// O Chrome oficial ignora `--load-extension`; os demais aceitam.
    pub fn loads_extensions_by_flag(&self) -> bool {
        !matches!(self.kind, EngineKind::Chrome | EngineKind::Firefox)
    }
}

/// Como a pessoa deixou as telas do app.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Look {
    /// Aba da página Janelas.
    pub windows: String,
    /// No painel lado a lado: todas as abas, ou só a da frente de cada perfil.
    pub wall_all: bool,
    pub wall_size: String,
    /// No modo jogos: a divisão da tela, e a parte do jogo grande nas que têm um.
    pub games: String,
    pub games_share: u32,
}

impl Default for Look {
    fn default() -> Self {
        Self { windows: "list".into(), wall_all: true, wall_size: "fit".into(), games: "grid".into(), games_share: 70 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub store_id: Option<String>,
    /// Feita para o Firefox de um jeito que os outros recusam.
    pub firefox_only: bool,
    /// Carregada em todos os perfis, menos nos que a excluírem.
    pub all_profiles: bool,
    /// Tem permissão para mandar a navegação por outro caminho. Num perfil com proxy, só entra se a pessoa escolher.
    pub controls_proxy: bool,
    pub added_at: String,
    /// Muda a cada instalação, mesmo com a versão igual, para os perfis receberem os arquivos novos.
    pub stamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Script {
    pub id: String,
    pub name: String,
    pub steps: Vec<Step>,
    /// Tempo máximo por perfil, em minutos. 0 não limita.
    pub limit_minutes: u32,
    /// Últimas escolhas da tela de execução.
    pub options: RunOptions,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct RunOptions {
    pub profile_ids: Vec<String>,
    /// Quantos perfis ao mesmo tempo.
    pub at_once: usize,
    /// Fecha no fim os navegadores que o roteiro abriu.
    pub close_after: bool,
    /// Abre sem janela os navegadores que ainda estiverem fechados.
    pub headless: bool,
    /// No motor leve, que nunca tem janela.
    pub light: bool,
    /// Planilha ou texto com uma linha de dados por perfil ou por tarefa.
    pub data_file: Option<String>,
    pub data_mode: DataMode,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self { profile_ids: vec![], at_once: 1, close_after: false, headless: false, light: false, data_file: None, data_mode: DataMode::One }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum DataMode {
    /// Cada perfil usa uma linha.
    #[default]
    One,
    /// As linhas são repartidas entre os perfis até acabarem.
    All,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    #[serde(flatten)]
    pub action: Action,
    /// Se falhar, anota e segue para o próximo passo.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
}

impl From<Action> for Step {
    fn from(action: Action) -> Self {
        Self { action, optional: false }
    }
}

/// Os textos aceitam `{{variável}}`. Seletores são CSS, `texto=Entrar` (ou `text=`) ou `xpath=//a`, e podem ser
/// encadeados com `>>`; um número escolhe a posição: `.produto >> 3 >> h2`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Action {
    // Página
    Goto { url: String },
    OpenTab { url: String },
    /// Número da aba na janela, parte do título ou do endereço, `#2` para a segunda aba do roteiro ou `#p1` para a primeira que um
    /// site abriu. A aba em que o roteiro começa é a `#1`, e as que já estavam abertas não contam.
    SwitchTab { target: String },
    /// O mesmo que em `SwitchTab`; vazio fecha a atual.
    CloseTab { #[serde(default, skip_serializing_if = "String::is_empty")] target: String },
    WaitFor { selector: String, #[serde(default = "default_timeout")] timeout_ms: u64 },
    Wait { min_ms: u64, max_ms: u64 },
    Scroll { y: f64 },
    Screenshot,
    // Elementos
    Click { selector: String },
    Hover { selector: String },
    Type {
        selector: String,
        text: String,
        #[serde(default)]
        clear: bool,
        /// Pausa média entre as teclas; varia para mais e para menos.
        #[serde(default)]
        delay_ms: u64,
    },
    Select { selector: String, value: String },
    Press { key: String },
    Upload { selector: String, path: String },
    /// Um assistente de IA cumpre o pedido na aba do roteiro, sozinho.
    Ask {
        request: String,
        /// Os únicos em que ele pode agir. Vazio vale só o da página em que a aba está.
        #[serde(default)]
        sites: String,
        /// Onde fica o que ele responder.
        #[serde(default)]
        name: String,
        /// Vazio usa o primeiro instalado.
        #[serde(default)]
        assistant: String,
        /// Vazio usa o do assistente.
        #[serde(default)]
        model: String,
        /// Quantas ações ele pode fazer: abrir, clicar, digitar.
        #[serde(default = "default_actions")]
        max: u32,
        #[serde(default = "default_minutes")]
        minutes: u32,
    },
    // Dados
    Extract {
        selector: String,
        name: String,
        /// Vazio lê o texto; senão, o atributo indicado, como `href`.
        #[serde(default)]
        attribute: String,
        /// Expressão regular. Com grupo, guarda o primeiro grupo.
        #[serde(default)]
        pattern: String,
        /// Todos os elementos, como lista, em vez do primeiro.
        #[serde(default)]
        all: bool,
    },
    SetVar { name: String, value: String },
    Totp { secret: String, name: String },
    /// Uma coluna por linha, no formato `Coluna = {{valor}}`.
    SaveRow { file: String, columns: String },
    Eval { code: String, #[serde(default)] name: String },
    // Fluxo
    If { condition: Condition, #[serde(default)] steps: Vec<Step>, #[serde(default)] otherwise: Vec<Step> },
    Repeat { times: String, #[serde(default)] steps: Vec<Step> },
    While { condition: Condition, max: u32, #[serde(default)] steps: Vec<Step> },
    /// Uma volta por elemento; `{{elemento}}` é o seletor do elemento da vez.
    ForElements { selector: String, #[serde(default)] steps: Vec<Step> },
    /// Uma volta por item de uma lista extraída; `{{item}}` é o item da vez.
    ForItems { list: String, #[serde(default)] steps: Vec<Step> },
    /// Sai da repetição.
    Break,
    /// Pula para a próxima volta.
    Continue,
    RunScript { script_id: String },
    Stop { #[serde(default)] error: bool, #[serde(default)] message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "test", rename_all = "camelCase")]
pub enum Condition {
    Exists { selector: String },
    Missing { selector: String },
    Compare { left: String, op: Compare, #[serde(default)] right: String },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Compare {
    Equals,
    Differs,
    Contains,
    Lacks,
    Greater,
    Less,
    Empty,
    Filled,
    Matches,
}

fn default_timeout() -> u64 {
    15_000
}
fn default_actions() -> u32 {
    30
}
fn default_minutes() -> u32 {
    5
}

/// Perfis que abrem juntos, cada janela no seu lugar.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Kit {
    pub id: String,
    pub name: String,
    pub seats: Vec<Seat>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Seat {
    pub profile_id: String,
    /// Vazio quando a janela nunca foi vista aberta: o navegador escolhe.
    pub spot: Option<crate::layout::Rect>,
    pub maximized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Schedule {
    pub id: String,
    pub script_id: String,
    pub enabled: bool,
    pub when: When,
    pub options: RunOptions,
    /// Se o app estava fechado na hora, executa assim que abrir.
    pub catch_up: bool,
    pub next_run_at: Option<String>,
    /// Minutos entre o relógio do computador e o UTC quando `next_run_at` foi calculado. Sem isso, a hora marcada não acompanha uma troca de fuso.
    pub zone_minutes: Option<i32>,
    pub last_run_at: Option<String>,
    pub last_run_id: Option<String>,
    /// Por que a última vez não rodou. Vazio quando rodou.
    pub last_problem: String,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            id: String::new(), script_id: String::new(), enabled: true, when: When::Daily { time: "09:00".into(), days: vec![] },
            options: RunOptions::default(), catch_up: false, next_run_at: None, zone_minutes: None, last_run_at: None, last_run_id: None, last_problem: String::new(),
        }
    }
}

/// Horários no fuso do computador.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum When {
    /// `2026-12-31T09:00`
    Once { at: String },
    /// `days`: 0 é domingo; vazio vale para todos os dias.
    Daily { time: String, #[serde(default)] days: Vec<u32> },
    /// Em meses curtos, o dia 31 vira o último dia.
    Monthly { day: u32, time: String },
    Every { minutes: u32 },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// A dos textos do app. A que os sites veem é de cada perfil.
    pub language: Lang,
    pub default_engine_id: Option<String>,
    pub api_enabled: bool,
    pub api_port: u16,
    pub api_token: String,
    pub backup_dir: String,
    /// 0 desliga o backup automático.
    pub backup_every_hours: u32,
    pub backup_keep: u32,
    pub backup_password: String,
    /// Leva também os arquivos que os perfis baixaram.
    pub backup_downloads: bool,
    pub look: Look,
    /// Onde ficam os dados dos perfis; vazio é a pasta do app. Só muda por `place::change`.
    pub profiles_dir: String,
    pub last_backup_at: Option<String>,
    pub window_gap: i32,
    /// Não abre sem confirmação um perfil cujo proxy passou a sair por outro país.
    pub guard_country: bool,
    /// Mostra o nome, a cor e o avatar do perfil no alto da janela do navegador.
    pub name_plate: bool,
    /// No Brave com proxy, não baixa os componentes dele, uns 40 MB em cada perfil novo.
    pub brave_saves_proxy: bool,
    /// Fechar a janela deixa o app na bandeja, com navegadores e agendamentos funcionando. Já teve outro nome, quando
    /// começava desligado: o valor antigo não conta.
    pub close_to_tray: bool,
    /// A pessoa já foi avisada de que ele continua lá.
    pub tray_told: bool,
    /// Endereço chamado quando um perfil abre ou fecha.
    pub hook_url: String,
    pub hotkeys: Hotkeys,
    /// Suspende o modo ativo com o computador na bateria.
    pub alive_saves_battery: bool,
    /// Suspende o modo ativo com menos memória livre do que isto, em MB. 0 não suspende.
    pub alive_min_free_mb: u32,
    /// Quem está fora da frente desenha no máximo `auto_eco_fps` quadros por segundo.
    pub auto_eco: bool,
    pub auto_eco_fps: u32,
    pub sync: SyncOptions,
    /// Perfil que abre os links de cada site vindos de outros programas.
    pub link_rules: Vec<LinkRule>,
    /// A pessoa pôs a Colmeia na lista de navegadores do Windows. Atualizar a tira de lá, e o app se põe de volta.
    pub browser_registered: bool,
    pub block_level: BlockLevel,
    /// Sites que as listas de bloqueio nunca bloqueiam.
    pub block_exceptions: Vec<String>,
    /// Endereços que nunca usam proxy, em nenhum perfil.
    pub direct_sites: Vec<String>,
    pub mcp_enabled: bool,
    pub mcp_token: String,
    pub mcp_access: Access,
    /// Deixa a API e o MCP mandarem perfis para a lixeira e apagarem grupos e proxies.
    pub remote_delete: bool,
}

/// Atalhos que valem com um navegador da Colmeia na frente. Vazio desliga.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Hotkeys {
    pub paste: String,
    pub pause_sync: String,
    pub arrange: String,
    /// Vale em qualquer programa enquanto houver perfil aberto.
    pub hide: String,
}
impl Default for Hotkeys {
    fn default() -> Self {
        Self { paste: "Ctrl+Alt+V".into(), pause_sync: "Ctrl+Alt+P".into(), arrange: "Ctrl+Alt+G".into(), hide: "Ctrl+Alt+H".into() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LinkRule {
    pub site: String,
    pub profile_id: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum BlockLevel {
    #[default]
    Light,
    Normal,
    Pro,
    /// Arquivo escolhido pela pessoa.
    Custom,
}

/// O que um assistente ligado pelo MCP pode fazer. Cada nível inclui o anterior.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    #[default]
    Read,
    Write,
    Full,
}

impl Settings {
    /// 0 com o eco automático desligado.
    pub fn auto_eco_limit(&self) -> u32 {
        if self.auto_eco { self.auto_eco_fps.clamp(1, crate::eco::MAX_FPS) } else { 0 }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Lang::default(),
            default_engine_id: None,
            api_enabled: false,
            // Abaixo de 49152: o Windows reserva blocos acima disso para Hyper-V e WSL.
            api_port: 35420,
            api_token: String::new(),
            backup_dir: String::new(),
            backup_every_hours: 0,
            backup_keep: 7,
            backup_password: String::new(),
            backup_downloads: true,
            look: Look::default(),
            profiles_dir: String::new(),
            last_backup_at: None,
            window_gap: 6,
            guard_country: true,
            name_plate: true,
            brave_saves_proxy: false,
            close_to_tray: true,
            tray_told: false,
            hook_url: String::new(),
            hotkeys: Hotkeys::default(),
            alive_saves_battery: false,
            alive_min_free_mb: 0,
            auto_eco: false,
            auto_eco_fps: 5,
            sync: SyncOptions::default(),
            link_rules: vec![],
            browser_registered: false,
            block_level: BlockLevel::default(),
            block_exceptions: vec![],
            direct_sites: vec![],
            mcp_enabled: false,
            mcp_token: String::new(),
            mcp_access: Access::default(),
            remote_delete: false,
        }
    }
}

/// O que o sincronizador repete, e com quanto atraso em cada janela.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SyncOptions {
    pub mouse: bool,
    pub scroll: bool,
    pub keyboard: bool,
    pub urls: bool,
    pub tabs: bool,
    /// Antes de cada clique, tecla ou endereço, sorteado entre os dois.
    pub delay_min_ms: u64,
    pub delay_max_ms: u64,
}
impl Default for SyncOptions {
    fn default() -> Self {
        Self { mouse: true, scroll: true, keyboard: true, urls: true, tabs: true, delay_min_ms: 0, delay_max_ms: 0 }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub sites: Vec<Traffic>,
    pub days: Vec<Traffic>,
}

/// `key` é o perfil ou o dia.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Traffic {
    pub key: String,
    pub site: String,
    pub up: u64,
    pub down: u64,
}

/// Evento enviado para a interface.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppEvent {
    pub kind: String,
    pub payload: Value,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::DeserializeOwned;
    use serde_json::json;

    /// Se tudo que está em `text` continua em `got`, onde podem aparecer campos novos.
    fn kept(text: &Value, got: &Value) -> bool {
        match (text, got) {
            (Value::Object(a), Value::Object(b)) => a.iter().all(|(k, v)| b.get(k).is_some_and(|x| kept(v, x))),
            (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| kept(x, y)),
            (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
            _ => text == got,
        }
    }
    fn same<T: DeserializeOwned + Serialize>(text: &Value) -> T {
        let read: T = serde_json::from_value(text.clone()).unwrap_or_else(|e| panic!("não abre mais: {text}: {e}"));
        assert!(kept(text, &json!(read)), "perdeu algo: {text} virou {}", json!(read));
        read
    }
    /// Os nomes que o tipo aceita, tirados do erro que ele dá: um novo aparece aqui sozinho.
    fn names<T: DeserializeOwned>(wrong: Value) -> Vec<String> {
        let text = serde_json::from_value::<T>(wrong).err().unwrap().to_string();
        let mut all: Vec<String> = text.split('`').skip(3).step_by(2).map(String::from).collect();
        all.sort();
        all
    }
    fn sorted<'a>(all: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let mut all: Vec<String> = all.into_iter().map(String::from).collect();
        all.sort();
        all
    }

    /// Quem já usava o app também passa a fechar para a bandeja, sem perder os outros ajustes.
    #[test]
    fn ajustes_antigos_fecham_para_a_bandeja() {
        let s: Settings = serde_json::from_str(r#"{"keepInTray": false, "windowGap": 21}"#).unwrap();
        assert!(s.close_to_tray && !s.tray_told && s.window_gap == 21);
        let off: Settings = serde_json::from_str(r#"{"closeToTray": false}"#).unwrap();
        assert!(!off.close_to_tray);
    }

    /// Os textos são os que versões anteriores gravaram, e ficam escritos à mão: não os corrija para o teste passar. Um campo novo
    /// precisa de `#[serde(default)]`, e uma ação nova, de um exemplo.
    #[test]
    fn roteiros_salvos_por_versoes_anteriores_continuam_abrindo() {
        let (inner, exists) = (json!([{"type": "press", "key": "Enter"}]), json!({"test": "exists", "selector": "a"}));
        // O que cada uma tem desde sempre, e o que se pode acrescentar.
        let actions = [
            (json!({"type": "goto", "url": "loja.com"}), json!({})),
            (json!({"type": "openTab", "url": "loja.com"}), json!({})),
            (json!({"type": "switchTab", "target": "#2"}), json!({})),
            (json!({"type": "closeTab"}), json!({"target": "#p1"})),
            (json!({"type": "waitFor", "selector": "a"}), json!({"timeoutMs": 700})),
            (json!({"type": "wait", "minMs": 1, "maxMs": 2}), json!({})),
            (json!({"type": "scroll", "y": 600}), json!({})),
            (json!({"type": "screenshot"}), json!({})),
            (json!({"type": "click", "selector": "a"}), json!({})),
            (json!({"type": "hover", "selector": "a"}), json!({})),
            (json!({"type": "type", "selector": "a", "text": "{{senha}}"}), json!({"clear": true, "delayMs": 90})),
            (json!({"type": "select", "selector": "a", "value": "b"}), json!({})),
            (json!({"type": "press", "key": "Enter"}), json!({})),
            (json!({"type": "upload", "selector": "a", "path": "C:\\a.png"}), json!({})),
            (json!({"type": "extract", "selector": "a", "name": "n"}), json!({"attribute": "href", "pattern": "x", "all": true})),
            (json!({"type": "setVar", "name": "n", "value": "v"}), json!({})),
            (json!({"type": "totp", "secret": "{{chave2fa}}", "name": "n"}), json!({})),
            (json!({"type": "saveRow", "file": "f", "columns": "A = 1"}), json!({})),
            (json!({"type": "eval", "code": "return 1"}), json!({"name": "n"})),
            (json!({"type": "if", "condition": exists}), json!({"steps": inner, "otherwise": inner})),
            (json!({"type": "repeat", "times": "3"}), json!({"steps": inner})),
            (json!({"type": "while", "condition": exists, "max": 5}), json!({"steps": inner})),
            (json!({"type": "forElements", "selector": "a"}), json!({"steps": inner})),
            (json!({"type": "forItems", "list": "l"}), json!({"steps": inner})),
            (json!({"type": "break"}), json!({})),
            (json!({"type": "continue"}), json!({})),
            (json!({"type": "runScript", "scriptId": "s"}), json!({})),
            (json!({"type": "stop"}), json!({"error": true, "message": "m"})),
            (json!({"type": "ask", "request": "r"}), json!({"sites": "loja.com", "name": "n", "assistant": "claude", "model": "opus", "max": 9, "minutes": 2})),
        ];
        assert_eq!(sorted(actions.iter().map(|(a, _)| a["type"].as_str().unwrap())), names::<Action>(json!({"type": "?"})));
        let full: Vec<Value> = actions.iter().map(|(least, more)| {
            same::<Step>(least);
            let mut all = least.clone();
            all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            all["optional"] = json!(true);
            all
        }).collect();
        let script: Script = same(&json!({"id": "r", "name": "R", "steps": full, "limitMinutes": 9, "updatedAt": "2026-01-01T00:00:00Z"}));
        assert!(script.steps.len() == 29 && script.steps.iter().all(|s| s.optional));
        assert_eq!(same::<Action>(&actions[4].0), Action::WaitFor { selector: "a".into(), timeout_ms: 15_000 });

        let ops = ["equals", "differs", "contains", "lacks", "greater", "less", "empty", "filled", "matches"];
        assert_eq!(sorted(ops), names::<Compare>(json!("?")));
        for op in ops {
            same::<Condition>(&json!({"test": "compare", "left": "a", "op": op}));
            same::<Condition>(&json!({"test": "compare", "left": "a", "op": op, "right": "b"}));
        }
        let tests = [exists, json!({"test": "missing", "selector": "a"})];
        tests.iter().for_each(|c| { same::<Condition>(c); });
        assert_eq!(names::<Condition>(json!({"test": "?"})), ["compare", "exists", "missing"]);

        let whens = [json!({"type": "once", "at": "2026-12-31T09:00"}), json!({"type": "daily", "time": "09:00"}), json!({"type": "monthly", "day": 31, "time": "09:00"}), json!({"type": "every", "minutes": 30})];
        for when in &whens {
            same::<Schedule>(&json!({"id": "a", "scriptId": "r", "when": when}));
        }
        same::<When>(&json!({"type": "daily", "time": "09:00", "days": [1, 3]}));
        assert_eq!(sorted(whens.iter().map(|w| w["type"].as_str().unwrap())), names::<When>(json!({"type": "?"})));
    }

    /// Já esteve na faixa que o Windows reserva para o Hyper-V e o WSL, e em alguns computadores a API não subia.
    #[test]
    fn a_porta_padrao_fica_fora_das_que_o_windows_reserva() {
        let port = Settings::default().api_port;
        assert!((1024..49152).contains(&port), "{port}");
        assert!(!(20_000..35_000).contains(&port), "{port} pode ser sorteada para um navegador, em session::free_port");
    }
}
