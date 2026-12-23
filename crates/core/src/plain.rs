//! Os motivos que o Windows dá, na língua do app. Ele os escreve na do sistema, que pode ser outra.

use crate::{lang, t};
use regex::Regex;
use std::sync::LazyLock;

/// O erro inteiro, como a pessoa lê.
pub fn reason(e: &anyhow::Error) -> String {
    plain(&lang::chain(e))
}

/// Troca o motivo que vem antes de cada "(os error N)" conhecido, ou de cada "(0x8007XXXX)", que é como o crate `windows`
/// escreve o mesmo código.
pub fn plain(text: &str) -> String {
    static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" \((?:os error ([0-9]+)|0x8007([0-9A-Fa-f]{4}))\)").unwrap());
    let (mut out, mut last) = (String::new(), 0);
    for c in MARK.captures_iter(text) {
        let whole = c.get(0).unwrap();
        let before = &text[last..whole.start()];
        let code = c.get(1).map_or_else(|| u32::from_str_radix(&c[2], 16).ok(), |n| n.as_str().parse().ok());
        match code.and_then(known) {
            Some(why) => {
                let from = [": ", "："].iter().filter_map(|m| Some(before.rfind(m)? + m.len())).max().unwrap_or(0);
                out.push_str(&before[..from]);
                out.push_str(&why);
            }
            None => out.push_str(&text[last..whole.end()]),
        }
        last = whole.end();
    }
    out + &text[last..]
}

fn known(code: u32) -> Option<String> {
    Some(match code {
        2 | 3 => t!("não existe mais"),
        5 | 1314 => t!("o Windows negou o acesso"),
        19 => t!("o disco está protegido contra gravação"),
        21 => t!("o disco não está pronto"),
        23 | 1117 => t!("o disco deu erro ao ler ou gravar"),
        32 | 33 => t!("o arquivo está em uso por outro programa"),
        39 | 112 => t!("o disco está cheio"),
        53 | 64 | 67 => t!("a pasta de rede não foi encontrada"),
        80 | 183 => t!("já existe um com esse nome"),
        123 => t!("o nome tem algo que o Windows não aceita"),
        145 => t!("a pasta não está vazia"),
        206 => t!("o caminho é longo demais"),
        225 | 226 => t!("o antivírus bloqueou o arquivo"),
        740 => t!("precisa de permissão de administrador"),
        10048 => t!("a porta já está em uso por outro programa"),
        10013 => t!("o Windows não deixou usar a rede"),
        10050 | 10051 | 10065 => t!("sem caminho até lá pela rede"),
        10053 | 10054 => t!("a conexão caiu"),
        10060 => t!("demorou demais para responder"),
        10061 => t!("conexão recusada"),
        11001..=11004 => t!("o endereço não foi encontrado"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[test]
    fn motivos_do_windows_em_portugues() {
        let os = |n| Err::<(), _>(std::io::Error::from_raw_os_error(n));
        assert_eq!(reason(&os(10061).context("o proxy não respondeu").unwrap_err()), "o proxy não respondeu: conexão recusada");
        assert_eq!(reason(&os(5).context(r"abrir C:\a\b").context("backup").unwrap_err()), r"backup: abrir C:\a\b: o Windows negou o acesso");
        let win = windows::core::Error::from_hresult(windows::core::HRESULT(0x80070005_u32 as i32));
        assert_eq!(reason(&anyhow::Error::from(win).context("registrar a Colmeia no Windows")), "registrar a Colmeia no Windows: o Windows negou o acesso");
        assert_eq!(plain("copiar: Nope. (0x80070020): Nope. (os error 5)"), "copiar: o arquivo está em uso por outro programa: o Windows negou o acesso");
        assert_eq!(plain("The system is odd. (os error 112); depois: Nope. (os error 5)"), "o disco está cheio; depois: o Windows negou o acesso");
        for same in ["sem código", "raro: Odd. (os error 9999)", "aberto (os error 5", "raro: Odd. (0x8007FFFE)", "de outra família: Access is denied. (0x80040005)"] {
            assert_eq!(plain(same), same);
        }
    }
}
