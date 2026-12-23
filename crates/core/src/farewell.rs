//! O Windows sendo desligado, a pessoa saindo da conta ou o instalador fechando o app: os navegadores fecham e os perfis
//! com senha são cifrados antes de o processo acabar.
//!
//! A tao encerra o processo assim que uma janela oculta dela recebe WM_ENDSESSION, e essa pode ser a primeira a receber.
//! Por isso a espera entra na frente em todas as janelas da thread principal, e não só na do app.

use crate::t;
use std::{
    cell::{Cell, RefCell},
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};
use windows::{
    core::{BOOL, HSTRING},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, TRUE, WPARAM},
        System::{
            Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy},
            Threading::GetCurrentThreadId,
        },
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                DispatchMessageW, EnumThreadWindows, MsgWaitForMultipleObjectsEx, PeekMessageW, TranslateMessage, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT,
                WM_ENDSESSION, WM_NCDESTROY, WM_QUERYENDSESSION,
            },
        },
    },
};

/// Um navegador travado não segura o desligamento para sempre.
const LIMIT: Duration = Duration::from_secs(120);
const ID: usize = 1;

type Start = Box<dyn FnOnce() -> Receiver<()>>;

thread_local! {
    static START: RefCell<Option<Start>> = const { RefCell::new(None) };
    static WAITING: Cell<bool> = const { Cell::new(false) };
}

/// `start` começa a saída em outra thread e devolve o canal que avisa quando ela acabou. Só vale chamada na thread dona
/// de `window`, depois de criadas as outras janelas dela.
pub fn watch(window: isize, start: impl FnOnce() -> Receiver<()> + 'static) {
    START.set(Some(Box::new(start)));
    // SAFETY: a chamada é síncrona.
    let _ = unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(each), LPARAM(window)) };
}

unsafe extern "system" fn each(hwnd: HWND, main: LPARAM) -> BOOL {
    // SAFETY: a janela é desta thread, como a subclasse exige.
    let _ = unsafe { SetWindowSubclass(hwnd, Some(on_message), ID, main.0 as usize) };
    TRUE
}

unsafe extern "system" fn on_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _: usize, main: usize) -> LRESULT {
    let main = HWND(main as _);
    // SAFETY: `hwnd` e `main` são janelas desta thread.
    unsafe {
        match msg {
            // Outro programa ainda pode cancelar: por enquanto só fica pedido o tempo, e nada fecha.
            WM_QUERYENDSESSION => {
                let _ = ShutdownBlockReasonCreate(main, &HSTRING::from(t!("Fechando os navegadores e cifrando os perfis com senha")));
                return LRESULT(1);
            }
            WM_ENDSESSION => {
                // Chegou a outra janela durante a espera, e a tao encerraria o processo no meio.
                if WAITING.get() {
                    return LRESULT(0);
                }
                let start = if wparam.0 != 0 { START.take() } else { None };
                if let Some(start) = start {
                    WAITING.set(true);
                    wait(&start());
                    WAITING.set(false);
                }
                let _ = ShutdownBlockReasonDestroy(main);
            }
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(hwnd, Some(on_message), ID);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

/// Continua atendendo as janelas: devolver as do modo jogos depende desta thread. Uma mensagem por vez, para uma enxurrada
/// delas não passar do limite.
fn wait(done: &Receiver<()>) {
    let started = Instant::now();
    while started.elapsed() < LIMIT && matches!(done.try_recv(), Err(TryRecvError::Empty)) {
        // SAFETY: `msg` vive durante a leitura e a entrega.
        unsafe {
            let _ = MsgWaitForMultipleObjectsEx(None, 50, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut msg = MSG::default();
            if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc, Arc,
    };
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, SendMessageW, WM_NULL, WS_POPUP};

    #[test]
    fn desligar_espera_a_saida_terminar() {
        // SAFETY: as janelas nunca aparecem, são desta thread e ela mesma as destrói.
        let new = || unsafe { CreateWindowExW(Default::default(), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, None, None) }.unwrap();
        let (main, other) = (new(), new());
        // SAFETY: as duas janelas existem até o fim do teste.
        let send = |to: HWND, msg: u32, wparam: usize| unsafe { SendMessageW(to, msg, Some(WPARAM(wparam)), None) }.0;
        let ended = Arc::new(AtomicBool::new(false));
        let (end, target) = (ended.clone(), main.0 as isize);
        watch(target, move || {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                // Como no modo jogos: a saída só anda se esta janela responder.
                // SAFETY: a janela existe até o fim do teste.
                unsafe { SendMessageW(HWND(target as _), WM_NULL, None, None) };
                std::thread::sleep(Duration::from_millis(100));
                end.store(true, SeqCst);
                let _ = tx.send(());
            });
            rx
        });

        assert_eq!(send(main, WM_QUERYENDSESSION, 0), 1);
        send(main, WM_ENDSESSION, 0);
        assert!(!ended.load(SeqCst), "o desligamento foi cancelado, e nada devia fechar");
        // A primeira a receber pode ser outra janela da mesma thread.
        assert_eq!(send(other, WM_QUERYENDSESSION, 0), 1);
        send(other, WM_ENDSESSION, 1);
        assert!(ended.load(SeqCst), "respondeu ao Windows antes de a saída terminar");
        send(main, WM_ENDSESSION, 1);
        for w in [main, other] {
            // SAFETY: criadas por esta thread, logo acima.
            unsafe { DestroyWindow(w) }.unwrap();
        }
    }
}
