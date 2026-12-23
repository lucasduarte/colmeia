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
            Threading::CREATE_NEW_CONSOLE,
        },
    },
};

pub const PROGRAM: &str = "colmeia-console.exe";
/// Como o `colmeia-console` acha o app: a porta e o token, cifrados para este usuário do Windows.
const LINK: &str = "console.bin";
/// A pasta em que os assistentes trabalham, longe dos dados do app e dos projetos da pessoa.
const ROOM: &str = "assistente";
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
        Some(s) => secret::write_file(&file, &serde_json::to_vec(&Link { port: s.api_port, token: s.mcp_token.clone() })?),
        None if file.exists() => Ok(std::fs::remove_file(file)?),
        None => Ok(()),
    }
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
    to.write_all(head.as_bytes())?;
    to.write_all(b"\r\n")?;
    to.write_all(&body)?;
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
}

/// Onde os instaladores comuns deixam os programas, para quando o `PATH` do app é anterior à instalação.
const USUAL: [(&str, &str); 2] = [("APPDATA", "npm"), ("LOCALAPPDATA", "Microsoft/WinGet/Links")];
// O Gemini CLI ficou de fora: desde junho de 2026 ele não aceita mais o login de contas pessoais do Google.
const ASSISTANTS: [Assistant; 4] = [
    Assistant {
        id: "claude", name: "Claude Code", program: "claude", plan: k!("Claude Pro ou Max"), place: Some(("USERPROFILE", ".local/bin")),
        keys: &["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"], site: "https://code.claude.com/docs/en/setup",
    },
    Assistant {
        id: "codex", name: "Codex", program: "codex", plan: k!("ChatGPT Plus, Pro ou Business"), place: Some(("LOCALAPPDATA", "Programs/OpenAI/Codex/bin")),
        keys: &["OPENAI_API_KEY", "CODEX_API_KEY"], site: "https://developers.openai.com/codex/cli",
    },
    Assistant {
        id: "antigravity", name: "Antigravity CLI", program: "agy", plan: k!("Conta Google, com ou sem Google AI Pro"), place: Some(("LOCALAPPDATA", "agy/bin")),
        keys: &[], site: "https://antigravity.google/docs/cli/install",
    },
    Assistant {
        id: "copilot", name: "GitHub Copilot CLI", program: "copilot", plan: "GitHub Copilot", place: None,
        keys: &[], site: "https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli",
    },
];

#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub id: &'static str,
    pub name: &'static str,
    pub plan: String,
    pub site: &'static str,
    pub installed: bool,
}

fn assistant(id: &str) -> Result<&'static Assistant> {
    ASSISTANTS.iter().find(|a| a.id == id).with_context(|| t!("assistente desconhecido: {id}"))
}

pub fn assistants() -> Vec<Found> {
    ASSISTANTS.iter().map(|a| Found { id: a.id, name: a.name, plan: lang::say(a.plan), site: a.site, installed: locate(a).is_some() }).collect()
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
}
