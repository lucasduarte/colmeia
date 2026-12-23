//! A Colmeia no console: por comandos, ou como ponte para um assistente de IA.

use anyhow::Result;
use colmeia_core::{bail, console, lang, plain, store::Store, t};
use std::{io::BufRead, path::PathBuf, process::ExitCode};

fn help() -> String {
    t!("A Colmeia no console. O app precisa estar aberto, com os assistentes ligados em API e ajustes.

  colmeia-console                          mostra esta ajuda e os comandos liberados
  colmeia-console <comando> campo=valor    executa um comando; listas vão separadas por vírgula
  colmeia-console mcp                      ponte para assistentes de IA (servidor MCP por entrada e saída)

Exemplo:
  colmeia-console list_profiles group=Lojas open=true

Opções:
  --dados <pasta>    a pasta de dados do app, se não for a de sempre
")
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut dir = colmeia_core::data_dir();
    // Depois de `--` vem o pedido da pessoa, que pode conter qualquer coisa.
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    if let Some(i) = args[..end].iter().position(|a| a == "--dados") {
        let taken: Vec<String> = args.splice(i..(i + 2).min(end), []).collect();
        let Some(folder) = taken.get(1) else {
            lang::set(Store::language(&dir));
            eprintln!("{}", t!("diga a pasta depois de --dados"));
            return ExitCode::FAILURE;
        };
        dir = PathBuf::from(folder);
    }
    lang::set(Store::language(&dir));
    let hosting = args.first().is_some_and(|a| a == "abrir");
    match run(&dir, &args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", plain::reason(&e));
            if hosting {
                // A janela fecharia antes de a pessoa ler.
                eprintln!("\n{}", t!("Aperte Enter para fechar."));
                let _ = std::io::stdin().lock().read_line(&mut String::new());
            }
            ExitCode::FAILURE
        }
    }
}

fn run(dir: &std::path::Path, args: &[String]) -> Result<()> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        [] | ["ajuda" | "help" | "--help" | "-h"] => {
            println!("{}", help());
            match console::commands(dir) {
                Ok(list) => println!("{}\n{list}", t!("Comandos liberados agora:")),
                Err(e) => println!("{}", t!("Os comandos aparecem aqui quando o app está aberto: {e:#}.")),
            }
        }
        ["mcp"] => console::bridge(dir)?,
        ["abrir", id] => console::host(dir, id, "")?,
        ["abrir", id, "--", request] => console::host(dir, id, request)?,
        ["abrir" | "mcp", ..] => bail!("argumentos a mais"),
        [name, ..] => println!("{}", console::command(dir, name, &args[1..])?),
    }
    Ok(())
}
