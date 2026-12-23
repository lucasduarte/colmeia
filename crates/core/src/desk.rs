//! O que o app usa do Windows: área de transferência, atalhos globais, bateria, memória e disco.

use crate::{bail, ensure, model::Hotkeys, t};
use anyhow::{Context, Result};
use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::{core::HSTRING, Win32::{
    Foundation::HGLOBAL,
    Storage::FileSystem::GetDiskFreeSpaceExW,
    System::{
        DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        Ole::CF_UNICODETEXT,
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    },
    UI::{
        Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT},
        WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId, MsgWaitForMultipleObjects, PeekMessageW, MSG, PM_REMOVE, QS_ALLINPUT, WM_HOTKEY,
        },
    },
}};

pub fn clipboard_text() -> Result<String> {
    // SAFETY: a área fica aberta só durante a cópia, e o bloco lido é travado pelo tempo da leitura.
    unsafe {
        // Outro programa pode estar usando neste instante.
        let started = Instant::now();
        while let Err(e) = OpenClipboard(None) {
            if started.elapsed() > Duration::from_millis(500) {
                return Err(e).context(t!("a área de transferência está em uso por outro programa"));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let text = (|| {
            let block = HGLOBAL(GetClipboardData(CF_UNICODETEXT.0.into()).ok()?.0);
            let data = GlobalLock(block) as *const u16;
            if data.is_null() {
                return None;
            }
            let all = std::slice::from_raw_parts(data, GlobalSize(block) / 2);
            let text = String::from_utf16_lossy(all.split(|c| *c == 0).next().unwrap_or_default());
            let _ = GlobalUnlock(block);
            Some(text)
        })();
        let _ = CloseClipboard();
        text.filter(|t| !t.is_empty()).context(t!("não há texto copiado"))
    }
}

/// Processo dono da janela que está na frente.
pub fn foreground_pid() -> u32 {
    let mut pid = 0;
    // SAFETY: `pid` vive durante a chamada; uma janela que sumiu deixa o valor em zero.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid
}

pub fn on_battery() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    // SAFETY: `s` vive durante a chamada.
    unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.ACLineStatus == 0
}

/// Bytes livres no disco de uma pasta. Sem resposta, não atrapalha: quem grava descobre o erro.
pub fn free_disk(dir: &Path) -> u64 {
    let mut free = 0;
    // SAFETY: o texto termina em zero e, como `free`, vive durante a chamada.
    match unsafe { GetDiskFreeSpaceExW(&HSTRING::from(dir), Some(&mut free), None, None) } {
        Ok(()) => free,
        Err(_) => u64::MAX,
    }
}

pub fn free_memory_mb() -> u64 {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: `m` traz o próprio tamanho e vive durante a chamada.
    match unsafe { GlobalMemoryStatusEx(&mut m) } {
        Ok(()) => m.ullAvailPhys >> 20,
        Err(_) => u64::MAX,
    }
}

// Atalhos --------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shortcut {
    Paste,
    PauseSync,
    Arrange,
    Hide,
}

/// `Ctrl+Alt+V` → modificadores e tecla do Windows.
fn combo(text: &str) -> Result<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = HOT_KEY_MODIFIERS(0);
    let mut key = None;
    for part in text.split('+').map(|p| p.trim().to_uppercase()) {
        match part.as_str() {
            "CTRL" => mods |= MOD_CONTROL,
            "ALT" => mods |= MOD_ALT,
            "SHIFT" => mods |= MOD_SHIFT,
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => key = Some(u32::from(k.as_bytes()[0])),
            k => match k.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
                Some(n @ 1..=12) => key = Some(0x6F + n),
                _ => bail!("atalho inválido: {text}"),
            },
        }
    }
    let key = key.with_context(|| t!("falta a tecla no atalho {text}"))?;
    // Só com Shift, ou sem nada, o atalho engoliria uma tecla comum.
    if key < 0x70 && (mods & (MOD_CONTROL | MOD_ALT)).0 == 0 {
        bail!("o atalho {text} precisa de Ctrl ou Alt");
    }
    Ok((mods, key))
}

pub fn check_hotkeys(h: &Hotkeys, before: &Hotkeys) -> Result<()> {
    let all = [(&h.paste, &before.paste), (&h.pause_sync, &before.pause_sync), (&h.arrange, &before.arrange), (&h.hide, &before.hide)];
    let mut used = vec![];
    for (new, old) in all.into_iter().filter(|(new, _)| !new.is_empty()) {
        let c = combo(new)?;
        ensure!(!used.contains(&c), "dois atalhos iguais");
        // Um que uma versão anterior aceitava não pode impedir a troca dos outros.
        if new != old {
            // Copiar, colar e trocar de janela são de todos os programas, e o de esconder tudo vale em qualquer um deles.
            let several = [MOD_CONTROL, MOD_ALT, MOD_SHIFT].iter().filter(|m| c.0.contains(**m)).count() > 1;
            ensure!(several || c.1 >= 0x70, "{new}: com letra ou número, o atalho precisa de duas teclas antes dela, como Ctrl+Alt ou Ctrl+Shift");
            ensure!(c != (MOD_ALT, 0x73), "Alt+F4 é do Windows; escolha outro atalho");
        }
        used.push(c);
    }
    Ok(())
}

/// Os atalhos só ficam registrados enquanto `ours` aceitar o programa que está na frente: nos
/// outros, a mesma combinação continua sendo deles. O de esconder tudo tem resposta própria, a segunda.
/// `busy` recebe, uma vez só, cada combinação que outro programa já pegou; ela é tentada de novo até ficar livre.
/// Fechar o canal encerra a tarefa.
pub fn listen(
    settings: mpsc::Receiver<Hotkeys>, ours: impl Fn(u32) -> (bool, bool) + Send + 'static, fire: impl Fn(Shortcut) + Send + 'static,
    busy: impl Fn(&str) + Send + 'static,
) {
    std::thread::spawn(move || {
        const ACTIONS: [Shortcut; 4] = [Shortcut::Paste, Shortcut::PauseSync, Shortcut::Arrange, Shortcut::Hide];
        let mut keys = Hotkeys::default();
        let mut on = [false; 4];
        let mut refused: [Option<Instant>; 4] = [None; 4];
        let mut told: Vec<String> = vec![];
        // SAFETY: registro, espera e leitura de mensagens acontecem todos nesta mesma thread.
        let unregister = |i: usize| unsafe { let _ = UnregisterHotKey(None, i as i32); };
        loop {
            match settings.try_recv() {
                Ok(new) => {
                    (0..on.len()).filter(|i| std::mem::take(&mut on[*i])).for_each(unregister);
                    keys = new;
                    refused = [None; 4];
                    told.retain(|t| [&keys.paste, &keys.pause_sync, &keys.arrange, &keys.hide].contains(&t));
                }
                Err(mpsc::TryRecvError::Disconnected) => return (0..on.len()).for_each(unregister),
                Err(mpsc::TryRecvError::Empty) => {}
            }
            let (common, hide) = ours(foreground_pid());
            for (i, text) in [&keys.paste, &keys.pause_sync, &keys.arrange, &keys.hide].into_iter().enumerate() {
                let want = if matches!(ACTIONS[i], Shortcut::Hide) { hide } else { common };
                if !want {
                    refused[i] = None;
                    if std::mem::take(&mut on[i]) {
                        unregister(i);
                    }
                } else if !on[i] && !text.is_empty() && refused[i].is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
                    let Ok((mods, key)) = combo(text) else { continue };
                    // SAFETY: sem janela, o aviso chega à fila desta thread.
                    let done = unsafe { RegisterHotKey(None, i as i32, mods | MOD_NOREPEAT, key) };
                    on[i] = done.is_ok();
                    if let Err(e) = done {
                        refused[i] = Some(Instant::now());
                        if !told.contains(text) {
                            tracing::debug!("atalho {text}: {e}");
                            told.push(text.clone());
                            busy(text);
                        }
                    }
                }
            }
            // SAFETY: `msg` vive durante a leitura.
            unsafe {
                MsgWaitForMultipleObjects(None, false, 200, QS_ALLINPUT);
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_HOTKEY {
                        if let Some(a) = ACTIONS.get(msg.wParam.0) {
                            fire(*a);
                        }
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atalhos() {
        assert_eq!(combo("Ctrl+Alt+V").unwrap(), (MOD_CONTROL | MOD_ALT, 0x56));
        assert_eq!(combo("shift + f12").unwrap(), (MOD_SHIFT, 0x7B));
        assert!(["V", "Shift+V", "Ctrl+Alt", "Ctrl+F13", "Ctrl+Ç", ""].iter().all(|t| combo(t).is_err()));
        let before = Hotkeys::default();
        assert!(check_hotkeys(&before, &before).is_ok());
        assert!(check_hotkeys(&Hotkeys { arrange: "alt+ctrl+v".into(), ..Default::default() }, &before).is_err(), "repetido");
        let old = Hotkeys { paste: "Ctrl+B".into(), hide: "Ctrl+H".into(), ..Default::default() };
        let paste = |t: &str| check_hotkeys(&Hotkeys { paste: t.into(), ..old.clone() }, &old).is_ok();
        assert!(paste("Ctrl+Alt+V") && paste("") && !paste("Ctrl+J"), "um atalho antigo prendeu os outros");
        let hide = |t: &str| check_hotkeys(&Hotkeys { hide: t.into(), ..Default::default() }, &before).is_ok();
        assert!(["Ctrl+C", "Ctrl+V", "Alt+1", "Alt+F4"].iter().all(|t| !hide(t)) && ["Ctrl+Shift+C", "Ctrl+Alt+1", "F9", "Ctrl+F4"].iter().all(|t| hide(t)));
        assert!(check_hotkeys(&Hotkeys { paste: String::new(), pause_sync: String::new(), arrange: String::new(), hide: String::new() }, &before).is_ok());
    }

    /// Não aperta tecla nenhuma: esta linha de execução faz o papel do outro programa, que segura a combinação e depois a solta.
    #[test]
    fn atalho_ocupado_avisa_uma_vez_e_e_pego_quando_sobra() {
        let text = "Ctrl+Alt+Shift+F11";
        let (mods, key) = combo(text).unwrap();
        // SAFETY: o registro e a liberação acontecem nesta mesma linha de execução.
        let take = || unsafe { RegisterHotKey(None, 77, mods | MOD_NOREPEAT, key) };
        let release = || unsafe { UnregisterHotKey(None, 77) };
        take().unwrap();
        let (tx, rx) = mpsc::channel();
        let (told, heard) = mpsc::channel();
        tx.send(Hotkeys { paste: String::new(), pause_sync: String::new(), arrange: String::new(), hide: text.into() }).unwrap();
        listen(rx, |_| (true, true), |_| {}, move |t| drop(told.send(t.to_string())));
        assert_eq!(heard.recv_timeout(Duration::from_secs(5)).unwrap(), text, "o atalho vazio não é um atalho ocupado");
        assert!(heard.recv_timeout(Duration::from_millis(1600)).is_err(), "avisou de novo a cada tentativa");
        release().unwrap();
        let started = Instant::now();
        while take().is_ok() {
            release().unwrap();
            assert!(started.elapsed() < Duration::from_secs(8), "o atalho ficou livre e não foi pego");
            std::thread::sleep(Duration::from_millis(100));
        }
        drop(tx);
    }

    /// Aperta teclas de verdade, por isso usa combinações que nenhum programa costuma usar.
    #[test]
    #[ignore]
    fn atalhos_no_windows() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        use std::sync::Arc;
        use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY};
        let press = |keys: &[u16]| {
            let event = |k: u16, up: bool| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(k), dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, ..Default::default() } },
            };
            let all: Vec<_> = keys.iter().map(|k| event(*k, false)).chain(keys.iter().rev().map(|k| event(*k, true))).collect();
            assert_eq!(unsafe { SendInput(&all, size_of::<INPUT>() as i32) } as usize, all.len());
        };
        let combo = |f: u16| [0x11, 0x12, 0x10, 0x6F + f]; // Ctrl, Alt, Shift e a tecla F
        let keys = |a: &str, b: &str, c: &str| Hotkeys { paste: a.into(), pause_sync: b.into(), arrange: c.into(), hide: String::new() };
        let (tx, rx) = mpsc::channel();
        let (fired, seen) = mpsc::channel();
        let front = Arc::new(AtomicBool::new(true));
        tx.send(keys("Ctrl+Alt+Shift+F9", "Ctrl+Alt+Shift+F10", "")).unwrap();
        let ours = front.clone();
        listen(rx, move |_| (ours.load(Relaxed), true), move |s| fired.send(format!("{s:?}")).unwrap(), |text| panic!("{text} está em uso"));
        let wait = || seen.recv_timeout(Duration::from_millis(1500)).ok();
        std::thread::sleep(Duration::from_millis(500));
        press(&combo(9));
        assert_eq!(wait().as_deref(), Some("Paste"));
        press(&combo(10));
        assert_eq!(wait().as_deref(), Some("PauseSync"));
        // Trocar nos ajustes vale na hora, e o antigo deixa de valer.
        tx.send(keys("", "", "Ctrl+Alt+Shift+F9")).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        press(&combo(9));
        assert_eq!(wait().as_deref(), Some("Arrange"));
        // Com outro programa na frente, a combinação volta a ser dele.
        front.store(false, Relaxed);
        std::thread::sleep(Duration::from_millis(600));
        press(&combo(9));
        assert_eq!(wait(), None);
        // O de esconder tudo é justamente para quando outro programa está na frente.
        tx.send(Hotkeys { hide: "Ctrl+Alt+Shift+F9".into(), ..keys("", "", "") }).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        press(&combo(9));
        assert_eq!(wait().as_deref(), Some("Hide"));
    }

    #[test]
    #[ignore]
    fn le_a_area_de_transferencia() {
        // O conteúdo é da pessoa: só o tamanho interessa.
        let read = clipboard_text().map(|t| t.chars().count()).map_err(|e| e.to_string());
        assert!(!matches!(&read, Err(e) if e != "não há texto copiado"), "{read:?}");
    }
}
