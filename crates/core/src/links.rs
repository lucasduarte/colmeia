//! Registro da Colmeia como navegador do Windows, para receber os links dos outros programas.
//!
//! O app só se apresenta ao Windows; quem escolhe o navegador padrão é a pessoa, nas Configurações.

use crate::{ensure, t};
use anyhow::{Context, Result};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::ERROR_FILE_NOT_FOUND,
        System::Registry::*,
        UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST},
    },
};

const NAME: &str = "Colmeia";
const CLASS: &str = "ColmeiaURL";
/// Página das Configurações já aberta na Colmeia.
pub const SETTINGS_PAGE: &str = "ms-settings:defaultapps?registeredAppUser=Colmeia";

fn entries(exe: &str) -> Vec<(String, &'static str, String)> {
    let app = format!(r"Clients\StartMenuInternet\{NAME}");
    let open = format!("\"{exe}\" \"%1\"");
    let icon = format!("{exe},0");
    let mut all = vec![
        (app.clone(), "", NAME.to_string()),
        (format!(r"{app}\DefaultIcon"), "", icon.clone()),
        (format!(r"{app}\shell\open\command"), "", format!("\"{exe}\"")),
        (format!(r"{app}\Capabilities"), "ApplicationName", NAME.into()),
        (format!(r"{app}\Capabilities"), "ApplicationDescription", t!("Escolhe em qual perfil abrir cada link")),
        (format!(r"{app}\Capabilities"), "ApplicationIcon", icon.clone()),
        (format!(r"{app}\Capabilities\StartMenu"), "StartMenuInternet", NAME.into()),
        (format!(r"Classes\{CLASS}"), "", t!("Link da Colmeia")),
        (format!(r"Classes\{CLASS}"), "URL Protocol", String::new()),
        (format!(r"Classes\{CLASS}\DefaultIcon"), "", icon),
        (format!(r"Classes\{CLASS}\shell\open\command"), "", open),
        ("RegisteredApplications".into(), NAME, format!(r"Software\{app}\Capabilities")),
    ];
    all.extend(["http", "https"].map(|p| (format!(r"{app}\Capabilities\URLAssociations"), p, CLASS.to_string())));
    all
}

pub fn register(exe: &str) -> Result<()> {
    write_all("Software", exe).context(t!("registrar a Colmeia no Windows"))?;
    // SAFETY: só avisa o Windows que as associações mudaram.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    Ok(())
}

/// A língua do app mudou: a descrição, que o Windows guarda pronta, muda junto. Regravar não mexe no navegador padrão.
pub fn translate(exe: &str) -> Result<()> {
    if is_registered(exe) { register(exe) } else { Ok(()) }
}

pub fn unregister() -> Result<()> {
    remove_all("Software")?;
    // SAFETY: só avisa o Windows que as associações mudaram.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    Ok(())
}

/// Atualizar desinstala a versão de antes, que apaga o registro: quem o tinha pedido volta a tê-lo. Um que aponta para
/// outro executável fica como está, para uma versão de teste não tomar o lugar da instalada. Devolve se é para continuar assim.
pub fn repair(wanted: bool, exe: &str) -> Result<bool> {
    if repair_in("Software", wanted, exe).context(t!("registrar a Colmeia de novo como navegador do Windows"))? {
        // SAFETY: só avisa o Windows que as associações mudaram.
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }
    Ok(wanted || is_registered(exe))
}

fn repair_in(root: &str, wanted: bool, exe: &str) -> Result<bool> {
    let lost = wanted && read(root, &format!(r"Classes\{CLASS}\shell\open\command")).is_none();
    if lost {
        write_all(root, exe)?;
    }
    Ok(lost)
}

/// Registrada apontando para este executável.
pub fn is_registered(exe: &str) -> bool {
    read("Software", &format!(r"Classes\{CLASS}\shell\open\command")).is_some_and(|c| c.starts_with(&format!("\"{exe}\"")))
}

/// Os links http e https vêm para cá.
pub fn is_default() -> bool {
    let choice = |p: &str| read_named("Software", &format!(r"Microsoft\Windows\Shell\Associations\UrlAssociations\{p}\UserChoice"), "ProgId");
    ["http", "https"].iter().all(|p| choice(p).as_deref() == Some(CLASS))
}

fn write_all(root: &str, exe: &str) -> Result<()> {
    for (key, name, value) in entries(exe) {
        let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
        let bytes = (wide.len() * 2) as u32;
        // SAFETY: `wide` termina em zero e vive durante a chamada.
        unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(format!(r"{root}\{key}")), &HSTRING::from(name), REG_SZ.0, Some(wide.as_ptr() as _), bytes).ok()?;
        }
    }
    Ok(())
}

fn remove_all(root: &str) -> Result<()> {
    for key in [format!(r"{root}\Clients\StartMenuInternet\{NAME}"), format!(r"{root}\Classes\{CLASS}")] {
        // SAFETY: apaga só chaves com o nome da Colmeia.
        let r = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) };
        if r != ERROR_FILE_NOT_FOUND {
            r.ok()?;
        }
    }
    // SAFETY: apaga só o valor com o nome da Colmeia.
    let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(format!(r"{root}\RegisteredApplications")), &HSTRING::from(NAME)) };
    if r != ERROR_FILE_NOT_FOUND {
        r.ok()?;
    }
    Ok(())
}

fn read(root: &str, key: &str) -> Option<String> {
    read_named(root, key, "")
}

fn read_named(root: &str, key: &str, name: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = size_of_val(&buf) as u32;
    let name = HSTRING::from(name);
    let name = if name.is_empty() { PCWSTR::null() } else { PCWSTR(name.as_ptr()) };
    // SAFETY: `size` traz o tamanho do buffer, que vive durante a chamada.
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(format!(r"{root}\{key}")), name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut size)) };
    r.is_ok().then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]))
}

/// Abre uma página das Configurações do Windows.
pub fn show_settings(page: &str) -> Result<()> {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    // SAFETY: os textos vivem durante a chamada.
    let r = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(page), None, None, SW_SHOWNORMAL) };
    ensure!(r.0 as usize > 32, "não foi possível abrir as Configurações do Windows");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Usa uma chave só do teste, longe das associações de verdade.
    #[test]
    fn registra_e_apaga() {
        let root = format!(r"Software\ColmeiaTeste-{}", crate::model::new_id());
        write_all(&root, r"C:\Program Files\Colmeia\colmeia.exe").unwrap();
        assert_eq!(read(&root, r"Classes\ColmeiaURL\shell\open\command").unwrap(), r#""C:\Program Files\Colmeia\colmeia.exe" "%1""#);
        assert_eq!(read_named(&root, r"Clients\StartMenuInternet\Colmeia\Capabilities\URLAssociations", "https").unwrap(), "ColmeiaURL");
        remove_all(&root).unwrap();
        assert!(read(&root, r"Classes\ColmeiaURL\shell\open\command").is_none() && read_named(&root, "RegisteredApplications", "Colmeia").is_none());
        remove_all(&root).unwrap();
        // SAFETY: a chave foi criada por este teste.
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(root)).ok().unwrap() };
    }

    #[test]
    fn volta_a_se_registrar_depois_de_atualizar() {
        let root = format!(r"Software\ColmeiaTeste-{}", crate::model::new_id());
        let command = || read(&root, r"Classes\ColmeiaURL\shell\open\command");
        write_all(&root, r"C:\Colmeia\colmeia.exe").unwrap();
        assert!(!repair_in(&root, true, r"D:\teste\colmeia.exe").unwrap(), "tomou o lugar da instalada");
        assert_eq!(command().unwrap(), r#""C:\Colmeia\colmeia.exe" "%1""#);
        remove_all(&root).unwrap(); // o que o desinstalador da versão de antes faz
        assert!(!repair_in(&root, false, r"C:\Colmeia\colmeia.exe").unwrap() && command().is_none(), "registrou sem a pessoa pedir");
        assert!(repair_in(&root, true, r"C:\Colmeia\colmeia.exe").unwrap());
        assert_eq!(command().unwrap(), r#""C:\Colmeia\colmeia.exe" "%1""#);
        assert_eq!(read_named(&root, "RegisteredApplications", "Colmeia").unwrap(), r"Software\Clients\StartMenuInternet\Colmeia\Capabilities");
        // SAFETY: a chave foi criada por este teste.
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(root)).ok().unwrap() };
    }

    /// Sem isto, a Colmeia desinstalada continuava na lista de navegadores do Windows, apontando para o que não existe.
    #[test]
    fn o_desinstalador_tira_tudo_o_que_o_registro_poe() {
        let nsh = include_str!("../../../src-tauri/instalador.nsh");
        let hook = nsh.split_once("!macro NSIS_HOOK_POSTUNINSTALL").unwrap().1.split_once("!macroend").unwrap().0;
        let found = |line: &str| regex::Regex::new(&format!(r"(?m)^\s*{line}\s*$")).unwrap().captures_iter(hook).map(|c| c.iter().skip(1).flatten().map(|g| g.as_str().to_string()).collect::<Vec<_>>()).collect::<Vec<_>>();
        let keys = found(r#"DeleteRegKey HKCU "([^"]+)""#);
        let values = found(r#"DeleteRegValue HKCU "([^"]+)" "([^"]+)""#);
        assert!(!keys.is_empty() && !values.is_empty(), "o arquivo não foi lido");
        assert!(keys.iter().all(|k| k[0].contains(NAME)), "apagaria chaves de outros programas: {keys:?}");
        for (key, name, _) in entries("x.exe") {
            let key = format!(r"Software\{key}");
            let gone = keys.iter().any(|k| key == k[0] || key.starts_with(&format!(r"{}\", k[0]))) || values.contains(&vec![key.clone(), name.to_string()]);
            assert!(gone, "ficaria para trás: {key} {name}");
        }
    }
}
