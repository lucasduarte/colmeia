//! Assistentes de IA pelo console, com o login da assinatura da pessoa e sem chave de API.
//!
//! O app só abre o programa oficial de cada assistente e diz a ele como falar com a Colmeia, sem mexer na configuração
//! dele. O login é feito e guardado pelo próprio assistente: o app não o vê.
//!
//! Quem faz a ligação é o `colmeia-console`, que também serve a qualquer outro assistente, como ponte MCP ou por comandos.

use crate::{k, lang, mcp, model::{Access, Settings}, secret, vars, bail, ensure, t};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    ffi::OsString,
    fs::File,
    io::{BufRead, Read, Write},
    net::{SocketAddr, TcpStream},
    os::windows::{io::IntoRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use windows::{
    core::{BOOL, PCWSTR},
    Win32::{
        Foundation::HANDLE,
        System::{
            Console::{SetConsoleCtrlHandler, SetConsoleTitleW, SetStdHandle, CTRL_BREAK_EVENT, CTRL_C_EVENT, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
            Threading::{CREATE_NEW_CONSOLE, CREATE_NO_WINDOW},
        },
    },
};

pub const PROGRAM: &str = "colmeia-console.exe";
/// Como o `colmeia-console` acha o app: a porta e o token, cifrados para este usuário do Windows.
const LINK: &str = "console.bin";
/// A pasta em que os assistentes trabalham, longe dos dados do app e dos projetos da pessoa.
pub(crate) const ROOM: &str = "assistente";
/// O que o assistente que trabalha sozinho precisa saber, num arquivo da pasta dele.
pub(crate) const RULES: &str = "regras.txt";
fn closed() -> String {
    t!("a Colmeia não respondeu. Abra o app e ligue os assistentes em API e ajustes > Assistentes de IA")
}

#[derive(Serialize, Deserialize)]
struct Link {
    port: u16,
    token: String,
}

/// Grava ou apaga o caminho até o app, conforme os assistentes estejam ligados.
pub(crate) fn save_link(dir: &Path, s: Option<&Settings>) -> Result<()> {
    let file = dir.join(LINK);
    match s.filter(|s| s.mcp_enabled) {
        Some(s) => write_link(dir, s.api_port, &s.mcp_token),
        None if file.exists() => Ok(std::fs::remove_file(file)?),
        None => Ok(()),
    }
}

/// Deixa numa pasta o caminho até um servidor, para a ponte que for aberta com ela.
pub(crate) fn write_link(dir: &Path, port: u16, token: &str) -> Result<()> {
    secret::write_file(&dir.join(LINK), &serde_json::to_vec(&Link { port, token: token.into() })?)
}

#[derive(Debug)]
struct NoFolder;
impl std::fmt::Display for NoFolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&t!("diga a pasta depois de --dados"))
    }
}
impl std::error::Error for NoFolder {}

/// Tira `--dados <pasta>` dos argumentos. Depois de `--` vem o pedido da pessoa, que pode conter qualquer coisa.
pub fn data_dir_in(args: &mut Vec<String>) -> Result<Option<PathBuf>> {
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let Some(i) = args[..end].iter().position(|a| a == "--dados") else { return Ok(None) };
    let taken: Vec<String> = args.splice(i..(i + 2).min(end), []).collect();
    Ok(Some(taken.get(1).ok_or(NoFolder)?.into()))
}

// Conversa com o app ---------------------------------------------------------

/// Leva uma mensagem MCP ao app. Um aviso não tem resposta.
pub fn ask(dir: &Path, message: &Value) -> Result<Option<Value>> {
    // Relê a cada vez: a porta e o token podem mudar com o assistente aberto.
    let link: Link = secret::read_file(&dir.join(LINK)).ok().and_then(|b| serde_json::from_slice(&b).ok()).with_context(closed)?;
    let body = serde_json::to_vec(message)?;
    let mut head = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n",
        link.port, link.token, body.len(),
    );
    // A versão sem estado do protocolo repete nos cabeçalhos o que está no corpo.
    if let Some(version) = message["params"]["_meta"][mcp::VERSION_KEY].as_str() {
        for (key, value) in [("MCP-Protocol-Version", Some(version)), ("Mcp-Method", message["method"].as_str()), ("Mcp-Name", message["params"]["name"].as_str())] {
            if let Some(v) = value.filter(|v| v.bytes().all(|b| b.is_ascii_graphic())) {
                head += &format!("{key}: {v}\r\n");
            }
        }
    }
    let mut to = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], link.port)), Duration::from_secs(5)).ok().with_context(closed)?;
    let sent = [head.as_bytes(), b"\r\n", &body].iter().try_for_each(|part| to.write_all(part));
    sent.context(t!("a Colmeia fechou no meio do pedido"))?;
    let mut all = vec![];
    to.read_to_end(&mut all).context(t!("a Colmeia fechou no meio do pedido"))?;
    let at = all.windows(4).position(|w| w == b"\r\n\r\n").context(t!("a Colmeia fechou no meio do pedido"))?;
    let status: u16 = std::str::from_utf8(&all[..at])?.split(' ').nth(1).and_then(|s| s.parse().ok()).context(t!("resposta inválida"))?;
    let body = &all[at + 4..];
    match status {
        202 => Ok(None),
        401 | 404 if serde_json::from_slice::<Value>(body).map_or(true, |v| v["jsonrpc"].is_null()) => bail!("{}", closed()),
        _ => Ok(Some(serde_json::from_slice(body).context(t!("resposta inválida"))?)),
    }
}

/// Servidor MCP por entrada e saída, uma mensagem por linha, para assistentes que não aceitam um endereço local.
pub fn bridge(dir: &Path) -> Result<()> {
    // Quem encerra a ponte é o assistente, ao fechar a entrada; um Ctrl+C na janela dele o deixaria sem a Colmeia.
    // SAFETY: a função registrada vale enquanto o programa existir.
    let _ = unsafe { SetConsoleCtrlHandler(Some(stay), true) };
    let say = |v: &Value| {
        let mut out = std::io::stdout().lock();
        // Quem ouvia pode ter fechado; o fim da entrada encerra em seguida.
        let _ = writeln!(out, "{v}").and_then(|()| out.flush());
    };
    std::thread::scope(|all| {
        for line in std::io::stdin().lock().lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            // Abrir um perfil demora, e o assistente pode pedir outra coisa enquanto isso.
            all.spawn(move || {
                let fail = |id: &Value, code: i32, text: String| say(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": text}}));
                let Ok(message) = serde_json::from_str::<Value>(&line) else { return fail(&Value::Null, -32700, t!("JSON inválido")) };
                match ask(dir, &message) {
                    Ok(Some(answer)) => say(&answer),
                    Ok(None) => {}
                    Err(_) if message["id"].is_null() => {}
                    Err(e) => fail(&message["id"], -32000, crate::lang::chain(&e)),
                }
            });
        }
        Ok(())
    })
}

fn request(dir: &Path, method: &str, params: Value) -> Result<Value> {
    let mut answer = ask(dir, &json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))?.context(t!("resposta inválida"))?;
    if let Some(e) = answer["error"]["message"].as_str() {
        bail!("{e}");
    }
    Ok(answer["result"].take())
}

/// O que dá para pedir por comandos, no nível de acesso escolhido no app.
pub fn commands(dir: &Path) -> Result<String> {
    let list = request(dir, "tools/list", json!({}))?;
    let mut text = String::new();
    for t in list["tools"].as_array().into_iter().flatten() {
        text += &format!("  {}\n      {}\n", t["name"].as_str().unwrap_or(""), t["description"].as_str().unwrap_or(""));
        let schema = &t["inputSchema"];
        for (name, p) in schema["properties"].as_object().into_iter().flatten() {
            let must = schema["required"].as_array().is_some_and(|r| r.iter().any(|x| x == name.as_str()));
            text += &format!("      {name}=…  {}{}\n", p["description"].as_str().unwrap_or(""), if must { t!(" (obrigatório)") } else { String::new() });
        }
    }
    Ok(text)
}

/// Executa uma ferramenta com argumentos no formato `campo=valor`. Uma imagem é gravada na pasta atual.
pub fn command(dir: &Path, name: &str, args: &[String]) -> Result<String> {
    let list = request(dir, "tools/list", json!({}))?;
    let tool = list["tools"].as_array().into_iter().flatten().find(|t| t["name"] == name)
        .with_context(|| t!("comando desconhecido, ou acima do nível de acesso escolhido no app: {name}"))?;
    let given = arguments(&tool["inputSchema"]["properties"], args)?;
    let done = request(dir, "tools/call", json!({"name": name, "arguments": given}))?;
    let mut text = vec![];
    for c in done["content"].as_array().into_iter().flatten() {
        if let Some(data) = c["data"].as_str() {
            use base64::{engine::general_purpose::STANDARD, Engine as _};
            let file = std::env::current_dir()?.join(format!("captura-{}.jpg", chrono::Local::now().format("%Y%m%d-%H%M%S%3f")));
            std::fs::write(&file, STANDARD.decode(data)?)?;
            text.push(file.to_string_lossy().into_owned());
        } else {
            text.push(c["text"].as_str().unwrap_or("").to_string());
        }
    }
    let text = text.join("\n");
    ensure!(done["isError"] != true, "{text}");
    Ok(text)
}

fn arguments(known: &Value, args: &[String]) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    for a in args {
        let (key, value) = a.split_once('=').with_context(|| t!("use campo=valor: {a}"))?;
        let kind = known[key]["type"].as_str().with_context(|| t!("campo desconhecido: {key}"))?;
        out.insert(key.into(), match kind {
            "boolean" => json!(yes_or_no(value).with_context(|| t!("{key} aceita true ou false"))?),
            "integer" => json!(value.parse::<u64>().ok().with_context(|| t!("{key} aceita um número"))?),
            "array" => json!(value.split([',', '，', '、', '；']).map(str::trim).filter(|v| !v.is_empty()).collect::<Vec<_>>()),
            _ => json!(value),
        });
    }
    Ok(out)
}

/// `true` ou `false`, ou sim e não em qualquer língua do app.
fn yes_or_no(text: &str) -> Option<bool> {
    let said = vars::key(text);
    let is = |word| lang::spellings(word).any(|w| vars::key(w) == said);
    if said == "true" || said == "1" || is(k!("sim")) {
        Some(true)
    } else {
        (said == "false" || said == "0" || is(k!("não"))).then_some(false)
    }
}

// Assistentes ----------------------------------------------------------------

struct Assistant {
    id: &'static str,
    name: &'static str,
    /// O nome do arquivo do programa.
    program: &'static str,
    /// Os planos que dão acesso a ele sem chave de API.
    plan: &'static str,
    /// Onde o instalador próprio o deixa.
    place: Option<(&'static str, &'static str)>,
    /// Com uma destas variáveis, ele cobraria a API em vez de usar a assinatura.
    keys: &'static [&'static str],
    site: &'static str,
    /// Trabalha sem ninguém olhando e aceita ficar só com as ferramentas do app, sem os arquivos e o terminal da pessoa.
    alone: bool,
}

/// Onde os instaladores comuns deixam os programas, para quando o `PATH` do app é anterior à instalação.
const USUAL: [(&str, &str); 2] = [("APPDATA", "npm"), ("LOCALAPPDATA", "Microsoft/WinGet/Links")];
// O Gemini CLI ficou de fora: desde junho de 2026 ele não aceita mais o login de contas pessoais do Google.
const ASSISTANTS: [Assistant; 4] = [
    Assistant {
        id: "claude", name: "Claude Code", program: "claude", plan: k!("Claude Pro ou Max"), place: Some(("USERPROFILE", ".local/bin")),
        keys: &["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"], site: "https://code.claude.com/docs/en/setup", alone: true,
    },
    Assistant {
        id: "codex", name: "Codex", program: "codex", plan: k!("ChatGPT Plus, Pro ou Business"), place: Some(("LOCALAPPDATA", "Programs/OpenAI/Codex/bin")),
        keys: &["OPENAI_API_KEY", "CODEX_API_KEY"], site: "https://developers.openai.com/codex/cli", alone: false,
    },
    Assistant {
        id: "antigravity", name: "Antigravity CLI", program: "agy", plan: k!("Conta Google, com ou sem Google AI Pro"), place: Some(("LOCALAPPDATA", "agy/bin")),
        keys: &[], site: "https://antigravity.google/docs/cli/install", alone: false,
    },
    Assistant {
        id: "copilot", name: "GitHub Copilot CLI", program: "copilot", plan: "GitHub Copilot", place: None,
        keys: &[], site: "https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli", alone: false,
    },
];

#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub id: &'static str,
    pub name: &'static str,
    pub plan: String,
    pub site: &'static str,
    pub installed: bool,
    /// Serve ao passo "Pedir à IA".
    pub alone: bool,
}

fn assistant(id: &str) -> Result<&'static Assistant> {
    ASSISTANTS.iter().find(|a| a.id == id).with_context(|| t!("assistente desconhecido: {id}"))
}

pub fn assistants() -> Vec<Found> {
    ASSISTANTS.iter().map(|a| Found { id: a.id, name: a.name, plan: lang::say(a.plan), site: a.site, installed: locate(a).is_some(), alone: a.alone }).collect()
}

fn locate(a: &Assistant) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let usual = a.place.iter().chain(&USUAL).filter_map(|(var, rest)| Some(PathBuf::from(std::env::var_os(var)?).join(rest)));
    // O npm também deixa um arquivo sem extensão, que não é um programa do Windows.
    std::env::split_paths(&path).chain(usual).filter(|d| d.is_absolute()).flat_map(|d| ["exe", "cmd"].map(|e| d.join(a.program).with_extension(e))).find(|f| f.is_file())
}

/// O programa de console, ao lado do app.
pub fn program() -> Result<PathBuf> {
    let file = std::env::current_exe()?.with_file_name(PROGRAM);
    ensure!(file.is_file(), "falta o arquivo {PROGRAM} na pasta do app; instale de novo");
    Ok(file)
}

/// Abre a janela de console de um assistente, já ligado ao app, com o primeiro pedido se houver um.
pub fn open(dir: &Path, id: &str, request: &str) -> Result<()> {
    let a = assistant(id)?;
    ensure!(locate(a).is_some(), "o {} não está instalado neste computador", a.name);
    // Os que vêm pelo npm são arquivos .cmd, que não recebem quebras de linha.
    let request = request.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut run = Command::new(program()?);
    run.args(["abrir", id]).arg("--dados").arg(dir);
    if !request.is_empty() {
        run.args(["--", &request]);
    }
    run.creation_flags(CREATE_NEW_CONSOLE.0).spawn().context(t!("o console não abriu"))?;
    Ok(())
}

/// Roda dentro da janela de console: passa a vez ao assistente e só fala se ele não abrir.
pub fn host(dir: &Path, id: &str, request: &str) -> Result<()> {
    let a = assistant(id)?;
    let title: Vec<u16> = (t!("{} na Colmeia", a.name) + "\0").encode_utf16().collect();
    // SAFETY: o texto termina em zero e vive durante a chamada; a função registrada e os arquivos do console valem
    // enquanto o programa existir.
    unsafe {
        let _ = SetConsoleTitleW(PCWSTR(title.as_ptr()));
        // Quem abriu o app pode ter desligado o Ctrl+C, e isso passa de programa em programa.
        let _ = SetConsoleCtrlHandler(None, false);
        let _ = SetConsoleCtrlHandler(Some(stay), true);
        // Aberto num terminal, o app passaria adiante a entrada e a saída de lá, e não as desta janela.
        for (which, name) in [(STD_INPUT_HANDLE, "CONIN$"), (STD_OUTPUT_HANDLE, "CONOUT$"), (STD_ERROR_HANDLE, "CONOUT$")] {
            if let Ok(f) = File::options().read(true).write(true).open(name) {
                let _ = SetStdHandle(which, HANDLE(f.into_raw_handle()));
            }
        }
    }
    let file = locate(a).with_context(|| t!("o {} não está instalado neste computador", a.name))?;
    let room = dir.join(ROOM).join(id);
    std::fs::create_dir_all(&room)?;
    let mut run = Command::new(&file);
    run.args(session(a, dir, &room, &program()?, request)?).current_dir(&room);
    for k in a.keys {
        run.env_remove(k);
    }
    let start = Instant::now();
    let end = run.status().with_context(|| t!("o {} não abriu", a.name))?;
    // Quem falha logo ao abrir deixou uma explicação na tela. Depois de uma conversa, qualquer código é só a saída.
    ensure!(end.success() || start.elapsed() > Duration::from_secs(10), "o {} fechou com o código {}", a.name, end.code().unwrap_or(-1));
    Ok(())
}

// Sozinho --------------------------------------------------------------------

/// O nome do servidor na configuração do assistente. As ferramentas chegam a ele como `mcp__colmeia__click`.
const SERVER: &str = "colmeia";

/// Um assistente que faz uma tarefa e termina, sem janela e sem perguntas.
#[derive(Clone)]
pub(crate) struct Alone {
    a: &'static Assistant,
    file: PathBuf,
    /// O `colmeia-console`, por onde ele chega às ferramentas.
    bridge: PathBuf,
}

/// O assistente pedido, ou o primeiro instalado que serve.
pub(crate) fn alone(id: &str) -> Result<Alone> {
    let (a, file) = if id.trim().is_empty() {
        let mut usable = ASSISTANTS.iter().filter(|a| a.alone);
        usable.find_map(|a| Some((a, locate(a)?))).with_context(|| t!("nenhum assistente que trabalhe sozinho está instalado. Veja em API e ajustes > Assistentes de IA"))?
    } else {
        let a = assistant(id.trim())?;
        ensure!(a.alone, "o {} não serve para este passo: não dá para deixá-lo sem os seus arquivos e o terminal", a.name);
        (a, locate(a).with_context(|| t!("o {} não está instalado neste computador", a.name))?)
    };
    Ok(Alone { a, file, bridge: program()? })
}

/// Antes desta versão, uma ferramenta que o Claude Code ligasse depois de abrir escapava das travas.
const OLDEST: [u32; 3] = [2, 1, 295];

/// `2.1.301` em números. O que não se entende conta como antigo.
fn version(text: &str) -> [u32; 3] {
    let mut parts = text.split(['.', '-', ' ']).map(|n| n.parse().unwrap_or(0));
    std::array::from_fn(|_| parts.next().unwrap_or(0))
}

/// O que se ouviu do assistente até agora.
#[derive(Default)]
pub(crate) struct Heard {
    /// Se ele só tem as ferramentas do app. `None` enquanto não disse quais tem.
    pub ready: Option<Result<(), String>>,
    /// A resposta dele, ou o motivo de ter parado.
    last: String,
    /// O fim do que saiu fora da conversa, como os erros da linha de comando.
    noise: Vec<u8>,
}

impl Heard {
    pub(crate) fn complain(&mut self, bytes: &[u8]) {
        self.noise.extend(bytes);
        let extra = self.noise.len().saturating_sub(8_000);
        self.noise.drain(..extra);
    }
}

impl Alone {
    /// O Claude Code no lugar indicado.
    #[cfg(test)]
    pub(crate) fn at(file: PathBuf, bridge: PathBuf) -> Self {
        Self { a: &ASSISTANTS[0], file, bridge }
    }

    pub(crate) fn name(&self) -> &'static str {
        self.a.name
    }

    /// O comando que faz uma tarefa, recebida pela entrada, só com as ferramentas do servidor que atende na pasta `room`.
    ///
    /// As variáveis do ambiente vão como estão: quem configurou uma chave de API no Windows usa a chave, como em qualquer outro uso do
    /// programa.
    pub(crate) fn command(&self, room: &Path, model: &str) -> Result<Command> {
        let mut server = server(&self.bridge, room, Path::new(""));
        let mut run = Command::new(&self.file);
        run.creation_flags(CREATE_NO_WINDOW.0);
        match self.a.id {
            "claude" => {
                server["type"] = json!("stdio");
                server["timeout"] = json!(600_000);
                server["alwaysLoad"] = json!(true);
                let (config, settings) = (room.join("mcp.json"), room.join("settings.json"));
                std::fs::write(&config, serde_json::to_vec_pretty(&json!({"mcpServers": {SERVER: server}}))?)?;
                std::fs::write(&settings, json!({"disableAllHooks": true}).to_string())?;
                run.args(["-p", "--input-format", "text", "--output-format", "stream-json", "--verbose", "--no-session-persistence"]);
                // Nenhuma ferramenta de fábrica, nenhum outro servidor e nada da configuração da pessoa. Cada trava repete a outra: num
                // arquivo .cmd, o texto vazio depois de `--tools` poderia se perder.
                run.args(["--restricted", "--strict-mcp-config", "--setting-sources", "local", "--tools", ""]);
                run.args(["--disallowedTools", "Bash,PowerShell,Monitor,Read,Edit,Write,NotebookEdit,Glob,Grep,WebFetch,WebSearch,Agent,Skill,Artifact"]);
                run.args(["--disable-slash-commands", "--no-chrome", "--permission-mode", "dontAsk", "--permission-prompts", "none"]);
                run.args(["--allowedTools", &format!("mcp__{SERVER}__*"), "--model", if model.is_empty() { "sonnet" } else { model }]);
                run.arg("--system-prompt-file").arg(room.join(RULES)).arg("--mcp-config").arg(config).arg("--settings").arg(settings);
                run.env_remove("CLAUDE_CODE_PLUGIN_DIRS");
                for (key, value) in [
                    ("CLAUDE_CODE_RESTRICTED", "1"), ("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1"), ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
                    ("ENABLE_CLAUDEAI_MCP_SERVERS", "false"), ("CLAUDE_CODE_DISABLE_ARTIFACT", "1"), ("DISABLE_AUTOUPDATER", "1"),
                    // Um `@arquivo` no pedido poria o arquivo na conversa sem usar ferramenta nenhuma. O primeiro nome é das versões novas.
                    ("CLAUDE_CODE_DISABLE_FILE_MENTIONS", "1"), ("CLAUDE_CODE_DISABLE_ATTACHMENTS", "1"),
                ] {
                    run.env(key, value);
                }
            }
            _ => bail!("ainda não sei ligar o {}", self.a.name),
        }
        Ok(run)
    }

    /// Uma linha da conversa do assistente.
    pub(crate) fn hear(&self, line: &str, heard: &mut Heard) {
        let Ok(said) = serde_json::from_str::<Value>(line) else { return heard.complain(line.as_bytes()) };
        if said["type"] == "system" && said["subtype"] == "init" {
            let ours = format!("mcp__{SERVER}__");
            let extra: Vec<&str> = said["tools"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|t| !t.starts_with(&ours) && *t != "EndConversation").collect();
            let linked = said["mcp_servers"].as_array().into_iter().flatten().any(|s| s["name"] == SERVER && s["status"] != "failed");
            heard.ready = Some(match (said["tools"].is_array(), extra.is_empty()) {
                (true, _) if version(said["claude_code_version"].as_str().unwrap_or_default()) < OLDEST => Err(self.outdated()),
                (true, true) if !linked => Err(t!("o {} não conseguiu se ligar à Colmeia", self.a.name)),
                (true, true) => Ok(()),
                // Uma versão nova pode ter uma ferramenta que as travas não conhecem.
                (true, false) => Err(t!("o {} abriu com ferramentas além das do app ({}), e a tarefa não começou", self.a.name, lang::list(&extra))),
                (false, _) => Err(t!("o assistente não disse que ferramentas tem")),
            });
        } else if said["type"] == "result" {
            heard.last = said["result"].as_str().or(said["subtype"].as_str()).unwrap_or_default().into();
        }
    }

    fn outdated(&self) -> String {
        t!("a versão instalada do {} é antiga para este passo; atualize-o", self.a.name)
    }

    /// Por que ele parou antes de dizer que terminou.
    pub(crate) fn why(&self, heard: &Heard, code: Option<i32>) -> anyhow::Error {
        if let Some(Err(why)) = &heard.ready {
            return anyhow::anyhow!("{why}");
        }
        let noise = String::from_utf8_lossy(&heard.noise);
        let last = if heard.last.trim().is_empty() { noise.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or_default() } else { heard.last.trim() };
        let (said, name) = (last.to_lowercase(), self.a.name);
        let any = |words: &[&str]| words.iter().any(|w| said.contains(w));
        let last: String = last.chars().take(300).collect();
        anyhow::anyhow!(if any(&["not logged in", "/login", "failed to authenticate", "authentication_failed"]) {
            t!("o {name} está sem login neste computador. Abra-o em API e ajustes > Assistentes de IA e entre na sua conta")
        } else if any(&["unknown option", "unexpected argument"]) {
            self.outdated()
        } else if any(&["hit your", "usage limit", "rate limit"]) {
            t!("o limite de uso do {name} acabou: {last}")
        } else if last.is_empty() {
            t!("o {} fechou com o código {}", name, code.unwrap_or(-1))
        } else {
            t!("o {name} parou antes de terminar: {last}")
        })
    }
}

/// Ctrl+C é do assistente: encerrar este programa deixaria os dois disputando o teclado com o console.
unsafe extern "system" fn stay(event: u32) -> BOOL {
    BOOL::from(event == CTRL_C_EVENT || event == CTRL_BREAK_EVENT)
}

/// O que cadastrar num assistente para ele chegar ao app.
pub fn server(program: &Path, dir: &Path, usual: &Path) -> Value {
    let mut args = vec!["mcp".to_string()];
    if dir != usual {
        args.extend(["--dados".into(), dir.to_string_lossy().into_owned()]);
    }
    json!({"command": program, "args": args})
}

/// Os argumentos que ligam o assistente à Colmeia só nesta sessão. Ver, abrir e organizar não pedem confirmação a cada
/// vez: o nível já foi escolhido no app. Clicar, digitar, executar e apagar seguem as perguntas do assistente.
fn session(a: &Assistant, dir: &Path, room: &Path, program: &Path, request: &str) -> Result<Vec<OsString>> {
    let mut server = server(program, dir, Path::new(""));
    let calm = mcp::names(Access::Write);
    let save = |file: PathBuf, server: &Value| -> Result<PathBuf> {
        std::fs::create_dir_all(file.parent().unwrap())?;
        std::fs::write(&file, serde_json::to_vec_pretty(&json!({"mcpServers": {"colmeia": server}}))?)?;
        Ok(file)
    };
    let mut args: Vec<OsString> = vec![];
    let first: Vec<OsString> = match a.id {
        "claude" => {
            args.extend(["--mcp-config".into(), save(room.join("mcp.json"), &server)?.into()]);
            args.extend(["--allowedTools".into(), calm.iter().map(|t| format!("mcp__colmeia__{t}")).collect::<Vec<_>>().join(",").into()]);
            vec!["--".into(), request.into()]
        }
        "codex" => {
            let list: Vec<String> = server["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(toml).collect();
            let mut sets = vec![format!("command={}", toml(&program.to_string_lossy())), format!("args=[{}]", list.join(",")), "tool_timeout_sec=600".into()];
            sets.extend(calm.iter().map(|t| format!("tools.{t}.approval_mode='approve'")));
            args.extend(sets.into_iter().flat_map(|s| ["-c".into(), format!("mcp_servers.colmeia.{s}").into()]));
            vec!["--".into(), request.into()]
        }
        // Não aceita um servidor só da sessão, mas lê o da pasta em que trabalha. Como não diz se as permissões da
        // sessão se somam às da pessoa ou as trocam, ele pergunta a cada ação.
        "antigravity" => {
            save(room.join(".agents/mcp_config.json"), &server)?;
            vec![format!("--prompt-interactive={request}").into()]
        }
        "copilot" => {
            server["type"] = json!("local");
            server["tools"] = json!(["*"]);
            let mut file = OsString::from("--additional-mcp-config=@");
            file.push(save(room.join("mcp.json"), &server)?);
            args.extend([file, format!("--allow-tool={}", calm.iter().map(|t| format!("colmeia({t})")).collect::<Vec<_>>().join(",")).into()]);
            vec![format!("--interactive={request}").into()]
        }
        _ => bail!("ainda não sei ligar o {}", a.name),
    };
    if !request.is_empty() {
        args.extend(first);
    }
    Ok(args)
}

/// Um texto em TOML. Entre aspas simples as barras dos caminhos ficam como estão.
fn toml(text: &str) -> String {
    if text.contains('\'') { json!(text).to_string() } else { format!("'{text}'") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::{app, block, Temp};
    use std::{net::TcpListener, sync::Arc, thread::JoinHandle};

    /// Um app de mentira, que atende um pedido só. Devolve a porta e os cabeçalhos que chegaram.
    fn fake(reply: &str) -> (u16, JoinHandle<String>) {
        let (l, reply) = (TcpListener::bind("127.0.0.1:0").unwrap(), reply.to_string());
        let port = l.local_addr().unwrap().port();
        (port, std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let (mut all, mut buf) = (vec![], [0; 1024]);
            loop {
                let n = s.read(&mut buf).unwrap();
                assert!(n > 0, "o pedido chegou pela metade");
                all.extend(&buf[..n]);
                let Some(at) = all.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                let head = String::from_utf8(all[..at].to_vec()).unwrap();
                let body: usize = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")?.parse().ok()).unwrap();
                // Fechar antes de ler tudo derrubaria a conexão no lugar de encerrá-la.
                if all.len() >= at + 4 + body {
                    s.write_all(reply.as_bytes()).unwrap();
                    return head;
                }
            }
        }))
    }

    #[test]
    fn argumentos_viram_o_tipo_do_campo() {
        let known = json!({"open": {"type": "boolean"}, "profileIds": {"type": "array"}, "limit": {"type": "integer"}, "code": {"type": "string"}});
        let read = |a: &[&str]| arguments(&known, &a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(Value::Object(read(&["open=sim", "profileIds=a, b,", "limit=3", "code=return 1 == 1"]).unwrap()), json!({"open": true, "profileIds": ["a", "b"], "limit": 3, "code": "return 1 == 1"}));
        for (yes, no) in [("true", "0"), ("Sim", "nao"), ("yes", "no"), ("sí", "NON"), ("ja", "nein"), ("да", "нет"), ("是", "否")] {
            assert_eq!([yes, no].map(|v| read(&[&format!("open={v}")]).unwrap()["open"].clone()), [json!(true), json!(false)], "{yes}, {no}");
        }
        assert_eq!(read(&["profileIds=a，b、 c；d"]).unwrap()["profileIds"], json!(["a", "b", "c", "d"]));
        for bad in ["open", "open=talvez", "limit=-1", "nada=1"] {
            assert!(read(&[bad]).is_err(), "{bad}");
        }
    }

    #[test]
    fn o_token_nao_aparece_na_ligacao() {
        let dir = std::env::temp_dir().join(format!("colmeia-console-{}", uuid::Uuid::new_v4()));
        let s = Settings { mcp_enabled: true, api_port: 1, mcp_token: "segredo-do-token".into(), ..Default::default() };
        save_link(&dir, Some(&s)).unwrap();
        assert!(!String::from_utf8_lossy(&std::fs::read(dir.join(LINK)).unwrap()).contains("segredo"));
        for a in &ASSISTANTS {
            let args = session(a, &dir, &dir, Path::new("C:/app/colmeia-console.exe"), "--olá \"tudo\"").unwrap();
            let last = args.last().unwrap().to_string_lossy().into_owned();
            assert!(last.ends_with("--olá \"tudo\"") && (last.contains('=') || args[args.len() - 2] == "--"), "{}: o pedido poderia ser lido como opção", a.id);
            assert!(!args.iter().any(|x| x.to_string_lossy().contains("segredo")));
        }
        save_link(&dir, Some(&Settings { mcp_enabled: false, ..s })).unwrap();
        assert!(!dir.join(LINK).exists(), "o caminho ficou depois de desligar");
        assert!(format!("{:#}", ask(&dir, &json!({})).unwrap_err()).starts_with(&closed()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Liberada aqui, uma ferramenta roda sem a pessoa ver. Uma nova precisa entrar numa das duas listas.
    #[test]
    fn so_ver_abrir_e_organizar_dispensam_a_pergunta() {
        const FREE: [&str; 12] = [
            "list_profiles", "list_tabs", "read_page", "page_elements", "screenshot", "list_scripts", "list_runs", "open_profile", "close_profile", "navigate",
            "create_profiles", "update_profile",
        ];
        const ASK: [&str; 7] = ["click", "type_text", "press_key", "select_option", "run_javascript", "run_script", "trash_profile"];
        let (mut listed, mut known) = ([&FREE[..], &ASK[..]].concat(), mcp::names(Access::Full));
        known.push("trash_profile");
        (listed.sort(), known.sort());
        assert_eq!(listed, known);
        let dir = Temp::new();
        for a in &ASSISTANTS {
            let args = session(a, &dir.0, &dir.0.join(a.id), Path::new("C:/app/colmeia-console.exe"), "oi").unwrap();
            let args: Vec<String> = args.iter().map(|x| x.to_string_lossy().replace(&*dir.0.to_string_lossy(), "")).collect();
            let each = |form: fn(&str) -> String| FREE.map(form).to_vec();
            match a.id {
                "claude" => assert_eq!(args[2..], ["--allowedTools", &each(|t| format!("mcp__colmeia__{t}")).join(","), "--", "oi"]),
                "codex" => {
                    let free: Vec<_> = args.iter().filter(|x| x.contains("approv")).cloned().collect();
                    assert_eq!(free, each(|t| format!("mcp_servers.colmeia.tools.{t}.approval_mode='approve'")));
                }
                "copilot" => assert_eq!(args[1..], [format!("--allow-tool={}", each(|t| format!("colmeia({t})")).join(",")), "--interactive=oi".into()]),
                "antigravity" => {
                    let file: Value = serde_json::from_slice(&std::fs::read(dir.0.join(a.id).join(".agents/mcp_config.json")).unwrap()).unwrap();
                    assert_eq!(file["mcpServers"]["colmeia"].as_object().unwrap().keys().collect::<Vec<_>>(), ["args", "command"]);
                    assert_eq!(args, ["--prompt-interactive=oi"]);
                }
                other => panic!("diga aqui como {other} libera uma ferramenta"),
            }
            assert!(!ASK.iter().any(|t| args.iter().any(|x| x.contains(t))), "{}: {args:?}", a.id);
        }
    }

    #[test]
    fn a_ponte_dos_assistentes_diz_o_que_houve() {
        let dir = Temp::new();
        let link = |port: u16| save_link(&dir.0, Some(&Settings { mcp_enabled: true, api_port: port, mcp_token: "tk".into(), ..Default::default() })).unwrap();
        // Cada caso troca a porta nos ajustes, e o pedido seguinte já vai para a nova.
        let say = |reply: &str, message: &Value| {
            let (port, got) = fake(reply);
            link(port);
            let answer = ask(&dir.0, message).map_err(|e| lang::chain(&e));
            // Se ele não chegou a ligar para a porta nova, o app de mentira esperaria para sempre.
            let _ = TcpStream::connect(("127.0.0.1", port));
            (answer, got.join().unwrap())
        };
        let plain = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
        let answer = json!({"jsonrpc": "2.0", "id": 1, "result": {}});
        let rpc = |status: &str| format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\r\n{answer}");
        let gone = |text: String| assert!(text.contains("fechou no meio do pedido"), "{text}");

        let (got, head) = say(&rpc("200 OK"), &plain);
        assert_eq!(got.unwrap().as_ref(), Some(&answer));
        assert!(head.starts_with("POST /mcp ") && head.contains("Authorization: Bearer tk\r\n") && !head.to_lowercase().contains("mcp-"), "{head}");
        assert_eq!(say("HTTP/1.1 202 Accepted\r\n\r\n", &plain).0.unwrap(), None);
        assert_eq!(say(&rpc("404 Not Found"), &plain).0.unwrap().as_ref(), Some(&answer), "um método desconhecido também é resposta");
        // O token mudou, ou quem atende na porta é outro programa.
        for other in ["HTTP/1.1 401 Unauthorized\r\n\r\n{\"error\":\"x\"}", "HTTP/1.1 404 Not Found\r\n\r\n"] {
            assert_eq!(say(other, &plain).0.unwrap_err(), closed(), "{other}");
        }
        gone(say("", &plain).0.unwrap_err());
        gone(say("HTTP/1.1 200 OK\r\nContent-Ty", &plain).0.unwrap_err());
        assert!(say("HTTP/1.1 200 OK\r\n\r\n{\"jsonrpc\"", &plain).0.unwrap_err().starts_with("resposta inválida"));
        // Fechou sem nem ler o pedido, que não cabe inteiro no caminho.
        let shut = TcpListener::bind("127.0.0.1:0").unwrap();
        link(shut.local_addr().unwrap().port());
        let closing = std::thread::spawn(move || drop(shut.accept().unwrap()));
        gone(lang::chain(&ask(&dir.0, &json!({"x": "a".repeat(30_000_000)})).unwrap_err()));
        closing.join().unwrap();
        // Na porta 0 nunca há ninguém, e a recusa vem na hora.
        link(0);
        assert_eq!(lang::chain(&ask(&dir.0, &plain).unwrap_err()), closed());

        let call = |name: &str| json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "_meta": {mcp::VERSION_KEY: "2026-07-28"}}});
        let (_, head) = say(&rpc("200 OK"), &call("list_tabs"));
        for line in ["MCP-Protocol-Version: 2026-07-28", "Mcp-Method: tools/call", "Mcp-Name: list_tabs"] {
            assert!(head.lines().any(|l| l == line), "falta {line}: {head}");
        }
        let (_, head) = say(&rpc("200 OK"), &call("x\r\nX-Outro: 1"));
        assert!(head.contains("Mcp-Method: tools/call") && !head.contains("Mcp-Name") && !head.contains("X-Outro"), "um nome virou cabeçalho: {head}");
    }

    #[test]
    fn o_console_conversa_com_o_app_de_verdade() {
        let (dir, app) = app();
        block(async {
            // Outro programa pode pegar a porta entre a escolha e o uso.
            let mut on = false;
            for _ in 0..5 {
                let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
                on = on || app.change_settings(&json!({"mcpEnabled": true, "apiPort": port, "mcpAccess": "write"})).await.is_ok();
            }
            assert!(on, "a API não subiu");
            let home: Arc<Path> = dir.0.as_path().into();
            let list = async || { let d = home.clone(); tokio::task::spawn_blocking(move || commands(&d)).await.unwrap() };
            let run = async |name: &'static str, args: &'static [&'static str]| {
                let d = home.clone();
                tokio::task::spawn_blocking(move || command(&d, name, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>())).await.unwrap()
            };
            let say = async |message: Value| { let d = home.clone(); tokio::task::spawn_blocking(move || ask(&d, &message)).await.unwrap().unwrap() };

            let text = list().await.unwrap();
            assert!(text.contains("  create_profiles\n") && text.contains("name=…") && !text.contains("run_javascript"), "{text}");
            run("create_profiles", &["name=Loja", "count=2"]).await.unwrap();
            assert_eq!(app.store.all_profiles().unwrap().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Loja 1", "Loja 2"]);
            assert!(run("click", &["selector=a"]).await.unwrap_err().to_string().contains("acima do nível de acesso"));

            let meta = json!({mcp::VERSION_KEY: "2026-07-28"});
            for params in [json!({"_meta": meta}), json!({"_meta": meta, "name": "list_profiles", "arguments": {}})] {
                let method = if params["name"].is_null() { "tools/list" } else { "tools/call" };
                let got = say(json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params})).await.unwrap();
                assert!(got["error"].is_null() && got["id"] == 7 && got["result"]["resultType"] == "complete", "{method}: {got}");
            }
            assert_eq!(say(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await, None);

            let token = app.store.settings().unwrap().mcp_token;
            assert_ne!(app.change_settings(&json!({"mcpToken": ""})).await.unwrap().mcp_token, token);
            assert!(run("list_profiles", &[]).await.unwrap().contains("Loja 2"), "parou com o token novo");
            app.change_settings(&json!({"mcpEnabled": false})).await.unwrap();
            assert!(list().await.unwrap_err().to_string().contains("a Colmeia não respondeu"));
        });
    }

    #[test]
    fn caminho_com_apostrofo_chega_inteiro_ao_codex() {
        let odd = r"C:\Users\D'Ana\Colmeia";
        let text = toml(odd);
        assert_eq!(text, r#""C:\\Users\\D'Ana\\Colmeia""#);
        assert_eq!(serde_json::from_str::<String>(&text).unwrap(), odd);
        assert_eq!(toml(r"C:\Users\Ana\Colmeia"), r"'C:\Users\Ana\Colmeia'");
    }

    #[test]
    fn a_pasta_de_dados_sai_dos_argumentos_sem_tocar_no_pedido() {
        let read = |args: &[&str]| {
            let mut left: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            let dir = data_dir_in(&mut left);
            (dir.map(|d| d.map(|d| d.to_string_lossy().into_owned())).map_err(|e| e.to_string()), left)
        };
        let ok = |dir: Option<&str>, left: &[&str]| (Ok(dir.map(String::from)), left.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        assert_eq!(read(&["mcp", "--dados", r"D:\x"]), ok(Some(r"D:\x"), &["mcp"]));
        assert_eq!(read(&["--dados", "x", "abrir", "claude"]), ok(Some("x"), &["abrir", "claude"]));
        assert_eq!(read(&["abrir", "claude", "--dados", "x", "--", "apague --dados", "--dados", "y"]), ok(Some("x"), &["abrir", "claude", "--", "apague --dados", "--dados", "y"]));
        assert_eq!(read(&["abrir", "claude", "--", "--dados", "y"]), ok(None, &["abrir", "claude", "--", "--dados", "y"]));
        assert_eq!(read(&[]), ok(None, &[]));
        for none in [&["mcp", "--dados"][..], &["abrir", "claude", "--dados", "--", "oi"]] {
            assert_eq!(read(none).0.unwrap_err(), "diga a pasta depois de --dados", "{none:?}");
        }
    }
}
