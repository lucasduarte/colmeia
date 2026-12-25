//! Organiza as janelas dos navegadores na tela usando a API do Windows.

use crate::ensure;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use windows::{
    core::{BOOL, HSTRING},
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, TRUE},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
            Gdi::{ClientToScreen, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW},
        },
        UI::WindowsAndMessaging::*,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    /// Largura e altura do pedaço em comum.
    pub(crate) fn overlap(&self, o: &Rect) -> (i32, i32) {
        ((self.x + self.w).min(o.x + o.w) - self.x.max(o.x), (self.y + self.h).min(o.y + o.h) - self.y.max(o.y))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Monitor {
    pub index: usize,
    pub primary: bool,
    pub work: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Grid,
    Cascade,
    /// Todas com o mesmo tamanho e posição: ideal para o sincronizador.
    Stack,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Arrange {
    pub mode: Mode,
    /// Monitores a usar; vazio usa o principal.
    pub monitors: Vec<usize>,
    /// 0 calcula sozinho.
    pub columns: usize,
    pub gap: i32,
}

/// Da esquerda para a direita, de cima para baixo.
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        // SAFETY: `out` é o ponteiro para o Vec abaixo, vivo durante a enumeração síncrona.
        unsafe {
            let list = &mut *(out.0 as *mut Vec<Monitor>);
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(m, &mut info as *mut _ as *mut MONITORINFO).as_bool() {
                let w = info.monitorInfo.rcWork;
                list.push(Monitor {
                    index: 0,
                    primary: info.monitorInfo.dwFlags & 1 != 0,
                    work: Rect { x: w.left, y: w.top, w: w.right - w.left, h: w.bottom - w.top },
                });
            }
        }
        TRUE
    }
    let mut list: Vec<Monitor> = vec![];
    // SAFETY: a chamada é síncrona e só usa `list` enquanto executa.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut list as *mut _ as isize));
    }
    list.sort_by_key(|m| (m.work.y / 400, m.work.x));
    for (i, m) in list.iter_mut().enumerate() {
        m.index = i;
    }
    list
}

/// De quem é a janela agora; 0 se ela não existe mais. O Windows reaproveita os números.
pub(crate) fn process_of(hwnd: isize) -> u32 {
    let mut pid = 0;
    // SAFETY: `pid` vive durante a chamada.
    unsafe { GetWindowThreadProcessId(HWND(hwnd as _), Some(&mut pid)) };
    pid
}

/// As janelas à vista que pertencem a estas, de qualquer processo: a de escolher arquivo, por exemplo.
pub fn owned_by(owners: &[isize]) -> Vec<isize> {
    unsafe extern "system" fn each(hwnd: HWND, out: LPARAM) -> BOOL {
        // SAFETY: `out` é o ponteiro para `search`, vivo durante a enumeração síncrona.
        unsafe {
            let (owners, found) = &mut *(out.0 as *mut (&[isize], Vec<isize>));
            if IsWindowVisible(hwnd).as_bool() && GetWindow(hwnd, GW_OWNER).is_ok_and(|o| owners.contains(&(o.0 as isize))) {
                found.push(hwnd.0 as isize);
            }
        }
        TRUE
    }
    let mut search = (owners, vec![]);
    if !owners.is_empty() {
        // SAFETY: a chamada é síncrona.
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut search as *mut _ as isize)) };
    }
    search.1
}

/// Janela principal de um navegador, pelo processo. O vídeo flutuante, que vive à frente de tudo, e as ferramentas de
/// desenvolvedor soltas só servem se não houver outra.
pub fn window_of(pid: u32) -> Option<isize> {
    let all = windows_of(pid);
    all.iter().find(|w| !is_accessory(**w)).or(all.first()).copied()
}

fn is_accessory(hwnd: isize) -> bool {
    let mut title = [0u16; 16];
    // SAFETY: `title` vive durante a leitura; de uma janela que sumiu, as duas chamadas devolvem zero.
    let (style, n) = unsafe { (GetWindowLongPtrW(HWND(hwnd as _), GWL_EXSTYLE), GetWindowTextW(HWND(hwnd as _), &mut title)) };
    style & WS_EX_TOPMOST.0 as isize != 0 || String::from_utf16_lossy(&title[..n as usize]).starts_with("DevTools")
}

/// Janelas de um navegador, da que está mais à frente para a de trás.
pub fn windows_of(pid: u32) -> Vec<isize> {
    search(&[pid], false)
}

/// As de vários navegadores, sem o vídeo flutuante nem as ferramentas de desenvolvedor.
pub(crate) fn main_windows_of(pids: &[u32]) -> Vec<isize> {
    search(pids, false).into_iter().filter(|w| !is_accessory(*w)).collect()
}

/// Também a janela em branco que o Firefox mostra enquanto carrega, ainda sem título.
pub(crate) fn starting_windows_of(pids: &[u32]) -> Vec<isize> {
    search(pids, true)
}

fn search(pids: &[u32], starting: bool) -> Vec<isize> {
    struct Search<'a> {
        starting: bool,
        pids: &'a [u32],
        found: Vec<isize>,
    }
    unsafe extern "system" fn each(hwnd: HWND, out: LPARAM) -> BOOL {
        // SAFETY: `out` é o ponteiro para `search`, vivo durante a enumeração síncrona.
        unsafe {
            let s = &mut *(out.0 as *mut Search);
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if !s.pids.contains(&pid) || !IsWindowVisible(hwnd).as_bool() {
                return TRUE;
            }
            // Um menu pertence a uma janela do próprio navegador; no modo jogos, a janela dele pertence à do app.
            if let Some(owner) = GetWindow(hwnd, GW_OWNER).ok().filter(|o| !o.is_invalid()) {
                let mut theirs = 0;
                GetWindowThreadProcessId(owner, Some(&mut theirs));
                if theirs == pid {
                    return TRUE;
                }
            }
            let mut class = [0u16; 64];
            let n = GetClassNameW(hwnd, &mut class) as usize;
            let class = String::from_utf16_lossy(&class[..n]);
            // Balões e menus do Chromium usam a mesma classe, mas não têm título.
            let titled = GetWindowTextLengthW(hwnd) > 0;
            if titled && class.starts_with("Chrome_WidgetWin_") || (titled || s.starting) && class == "MozillaWindowClass" {
                s.found.push(hwnd.0 as isize);
            }
        }
        TRUE
    }
    let mut search = Search { starting, pids, found: vec![] };
    // SAFETY: a chamada é síncrona.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut search as *mut _ as isize));
    }
    search.found
}

/// A janela inteira, com as bordas.
pub(crate) fn frame(hwnd: isize) -> Option<Rect> {
    let mut r = RECT::default();
    // SAFETY: `r` vive durante a chamada.
    unsafe { GetWindowRect(HWND(hwnd as _), &mut r).ok()? };
    Some(Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top })
}

/// A área visível de uma janela, ou a que ela terá quando deixar de estar maximizada ou minimizada.
pub(crate) fn resting_rect(hwnd: isize) -> Option<Rect> {
    if is_maximized(hwnd) || is_minimized(hwnd) { normal_frame(hwnd) } else { visible_rect(hwnd) }
}

pub fn is_maximized(hwnd: isize) -> bool {
    // SAFETY: só pergunta o estado da janela.
    unsafe { IsZoomed(HWND(hwnd as _)).as_bool() }
}

pub(crate) fn maximize(hwnd: isize) {
    // SAFETY: uma janela que sumiu só faz a chamada falhar.
    let _ = unsafe { ShowWindow(HWND(hwnd as _), SW_SHOWMAXIMIZED) };
}

/// Tira a janela da tela e da barra de tarefas. Devolve se ela estava minimizada.
pub(crate) fn conceal(hwnd: isize) -> bool {
    let minimized = is_minimized(hwnd);
    // SAFETY: idem.
    let _ = unsafe { ShowWindowAsync(HWND(hwnd as _), SW_HIDE) };
    minimized
}

pub(crate) fn reveal(hwnd: isize, minimized: bool) {
    // SAFETY: idem.
    let _ = unsafe { ShowWindowAsync(HWND(hwnd as _), if minimized { SW_SHOWMINNOACTIVE } else { SW_SHOWNA }) };
}

/// O tamanho que uma janela maximizada tem quando deixa de estar.
pub(crate) fn normal_frame(hwnd: isize) -> Option<Rect> {
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    // SAFETY: `p` vive durante a chamada e diz o próprio tamanho.
    unsafe { GetWindowPlacement(HWND(hwnd as _), &mut p).ok()? };
    let r = p.rcNormalPosition;
    Some(Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top })
}

/// O que a janela tem em volta da área útil: esquerda, em cima, direita e embaixo.
pub(crate) fn borders(hwnd: isize) -> (i32, i32, i32, i32) {
    let (mut at, mut inner) = (POINT::default(), RECT::default());
    // SAFETY: `at` e `inner` vivem durante as chamadas; uma janela que sumiu só as faz falhar.
    let seen = unsafe { ClientToScreen(HWND(hwnd as _), &mut at).as_bool() && GetClientRect(HWND(hwnd as _), &mut inner).is_ok() };
    match frame(hwnd) {
        Some(f) if seen => (at.x - f.x, at.y - f.y, f.x + f.w - at.x - inner.right, f.y + f.h - at.y - inner.bottom),
        _ => (0, 0, 0, 0),
    }
}

pub fn place(hwnd: isize, r: Rect) -> Result<()> {
    let hwnd = HWND(hwnd as _);
    // SAFETY: um HWND inválido só faz as chamadas falharem.
    unsafe {
        if IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(hwnd, None, r.x, r.y, r.w, r.h, flags)?;
        // O Windows inclui uma borda invisível na janela; compensa para não sobrar vão. A medida é
        // feita depois de mover porque a borda depende da escala do monitor de destino.
        let (mut outer, mut inner) = (RECT::default(), RECT::default());
        GetWindowRect(hwnd, &mut outer)?;
        if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut inner as *mut _ as _, size_of::<RECT>() as u32).is_ok() {
            let (l, t) = (inner.left - outer.left, inner.top - outer.top);
            let (rr, b) = (outer.right - inner.right, outer.bottom - inner.bottom);
            SetWindowPos(hwnd, None, r.x - l, r.y - t, r.w + l + rr, r.h + t + b, flags)?;
        }
    }
    Ok(())
}

/// Área visível da janela, sem a borda invisível.
pub fn visible_rect(hwnd: isize) -> Option<Rect> {
    let mut r = RECT::default();
    // SAFETY: `r` tem o tamanho informado.
    unsafe { DwmGetWindowAttribute(HWND(hwnd as _), DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, size_of::<RECT>() as u32).ok()? };
    Some(Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top })
}

pub fn minimize(hwnd: isize) {
    // SAFETY: um HWND inválido só faz a chamada falhar.
    unsafe { let _ = ShowWindow(HWND(hwnd as _), SW_MINIMIZE); }
}

pub(crate) fn is_visible(hwnd: isize) -> bool {
    // SAFETY: só pergunta o estado da janela.
    unsafe { IsWindowVisible(HWND(hwnd as _)).as_bool() }
}

pub fn is_minimized(hwnd: isize) -> bool {
    // SAFETY: um HWND inválido só faz a chamada devolver falso.
    unsafe { IsIconic(HWND(hwnd as _)).as_bool() }
}

/// Deixa o navegador trazer a própria janela para a frente. O Windows só aceita isso de quem já está nela.
pub fn allow_focus(pid: u32) {
    // SAFETY: a chamada não usa ponteiros.
    let _ = unsafe { AllowSetForegroundWindow(pid) };
}

/// Aviso do próprio Windows, para quando a interface do app não chegou a existir.
pub fn alert(text: &str) {
    // SAFETY: os dois textos vivem até a janela fechar.
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Colmeia"), MB_OK | MB_ICONERROR | MB_SETFOREGROUND) };
}

pub fn focus(hwnd: isize) {
    let hwnd = HWND(hwnd as _);
    // SAFETY: um HWND inválido só faz as chamadas falharem.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Calcula a posição de `count` janelas.
pub fn plan(count: usize, areas: &[Rect], a: &Arrange) -> Result<Vec<Rect>> {
    ensure!(!areas.is_empty(), "nenhum monitor selecionado");
    let mut out = Vec::with_capacity(count);
    // Divide as janelas entre os monitores, os primeiros recebendo a sobra.
    let (base, extra) = (count / areas.len(), count % areas.len());
    for (i, area) in areas.iter().enumerate() {
        let n = base + usize::from(i < extra);
        if n > 0 {
            out.extend(match a.mode {
                Mode::Grid => grid(n, *area, a.columns, a.gap.max(0)),
                Mode::Cascade => cascade(n, *area),
                Mode::Stack => vec![centered(*area, 0.7, 0.85); n],
            });
        }
    }
    Ok(out)
}

fn grid(n: usize, area: Rect, columns: usize, gap: i32) -> Vec<Rect> {
    let cols = if columns > 0 { columns.min(n) } else { best_columns(n, area) };
    let rows = n.div_ceil(cols);
    let w = (area.w - gap * (cols as i32 + 1)) / cols as i32;
    let h = (area.h - gap * (rows as i32 + 1)) / rows as i32;
    (0..n)
        .map(|i| {
            let (c, r) = ((i % cols) as i32, (i / cols) as i32);
            Rect { x: area.x + gap + c * (w + gap), y: area.y + gap + r * (h + gap), w, h }
        })
        .collect()
}

/// Escolhe as colunas que deixam cada janela mais próxima da proporção 4:3.
fn best_columns(n: usize, area: Rect) -> usize {
    (1..=n)
        .min_by_key(|&c| {
            let ratio = (f64::from(area.w) / c as f64) / (f64::from(area.h) / n.div_ceil(c) as f64);
            ((ratio / (4.0 / 3.0)).ln().abs() * 1e6) as i64
        })
        .unwrap_or(1)
}

fn cascade(n: usize, area: Rect) -> Vec<Rect> {
    let size = centered(area, 0.6, 0.7);
    // O passo encolhe quando há muitas janelas, para nenhuma sair da tela.
    let step = |free: i32| if n > 1 { (free / (n as i32 - 1)).min(36) } else { 0 };
    let (dx, dy) = (step(area.w - size.w), step(area.h - size.h));
    (0..n as i32).map(|i| Rect { x: area.x + i * dx, y: area.y + i * dy, ..size }).collect()
}

fn centered(a: Rect, fw: f64, fh: f64) -> Rect {
    let (w, h) = ((f64::from(a.w) * fw) as i32, (f64::from(a.h) * fh) as i32);
    Rect { x: a.x + (a.w - w) / 2, y: a.y + (a.h - h) / 2, w, h }
}

#[cfg(test)]
mod tests {
    use super::*;
    const M: Rect = Rect { x: -2560, y: 0, w: 2560, h: 1392 };

    /// A miniatura da tela Janelas faz a mesma conta: os números são os de `ui/test/arrange.test.ts`.
    #[test]
    fn colunas_da_grade() {
        let of = |w, h| [1, 2, 3, 4, 6, 9, 12].map(|n| best_columns(n, Rect { x: 0, y: 0, w, h }));
        assert_eq!((of(2560, 1392), of(1080, 1872)), ([1, 2, 2, 3, 3, 4, 4], [1, 1, 1, 1, 2, 2, 2]));
    }

    fn inside(r: &Rect, a: &Rect) -> bool {
        r.w > 0 && r.h > 0 && r.x >= a.x && r.y >= a.y && r.x + r.w <= a.x + a.w && r.y + r.h <= a.y + a.h
    }
    fn overlap(a: &Rect, b: &Rect) -> bool {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    }

    #[test]
    fn grade_cabe_na_tela_e_nao_sobrepoe() {
        for n in 1..=40 {
            let r = plan(n, &[M], &Arrange { gap: 6, ..Default::default() }).unwrap();
            assert_eq!(r.len(), n);
            assert!(r.iter().all(|x| inside(x, &M)), "{n}: {r:?}");
            for i in 0..n {
                assert!((i + 1..n).all(|j| !overlap(&r[i], &r[j])), "{n} janelas sobrepostas");
            }
        }
    }

    #[test]
    fn divide_entre_monitores() {
        let b = Rect { x: 0, ..M };
        let r = plan(5, &[M, b], &Arrange::default()).unwrap();
        assert_eq!(r.iter().filter(|x| inside(x, &M)).count(), 3);
        assert_eq!(r.iter().filter(|x| inside(x, &b)).count(), 2);
    }

    #[test]
    fn cascata_e_pilha_ficam_na_tela() {
        for mode in [Mode::Cascade, Mode::Stack] {
            for n in [1, 5, 60] {
                let r = plan(n, &[M], &Arrange { mode, ..Default::default() }).unwrap();
                assert!(r.len() == n && r.iter().all(|x| inside(x, &M)));
            }
        }
        assert!(plan(1, &[], &Arrange::default()).is_err());
    }

    /// Janelas de mentira, fora da tela, com a classe das do navegador. A última criada fica à frente.
    #[test]
    fn video_flutuante_nao_e_a_janela_principal() {
        use windows::{core::w, Win32::{Foundation::{LRESULT, WPARAM}, System::LibraryLoader::GetModuleHandleW}};
        unsafe extern "system" fn answer(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            // SAFETY: repassa o que o Windows mandou.
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        let class = w!("Chrome_WidgetWin_teste");
        // SAFETY: as janelas são criadas, consultadas e destruídas nesta mesma linha de execução.
        unsafe {
            let i = GetModuleHandleW(None).unwrap();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(answer), hInstance: i.into(), lpszClassName: class, ..Default::default() });
            let make = |title: &str, style: WINDOW_EX_STYLE| {
                let h = CreateWindowExW(style | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class, &HSTRING::from(title), WS_POPUP | WS_VISIBLE, -9000, -9000, 50, 50, None, None, Some(i.into()), None).unwrap();
                h.0 as isize
            };
            let me = std::process::id();
            let video = make("Vídeo flutuante", WS_EX_TOPMOST);
            assert_eq!(window_of(me), Some(video), "a única que há");
            let main = make("Site - Navegador", Default::default());
            let tools = make("DevTools - site.com", Default::default());
            assert_eq!(window_of(me), Some(main));
            let mut all = windows_of(me);
            all.sort_unstable();
            let mut want = vec![video, main, tools];
            want.sort_unstable();
            assert_eq!(all, want, "esconder tudo precisa alcançar todas");
            for h in want {
                DestroyWindow(HWND(h as _)).unwrap();
            }
        }
    }
}
