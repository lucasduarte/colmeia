//! A plaquinha com o avatar, o nome e a cor do perfil no alto de cada janela de navegador. É uma janela nossa por cima da dele, que os
//! cliques atravessam: nada é posto dentro do navegador, e os sites não têm como vê-la. Fica só no espaço livre da barra de título, ao
//! lado dos botões de minimizar e fechar, e encolhe quando as abas chegam perto.

use crate::{
    avatar,
    layout::{self, Rect},
    palette::{self, mix, Rgb},
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering::AcqRel},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::{Dwm::*, Gdi::*},
        System::Threading::GetCurrentThreadId,
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
            HiDpi::{GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            WindowsAndMessaging::*,
        },
    },
};

pub const CLASS: PCWSTR = w!("ColmeiaPlaquinha");
/// Medidas numa tela sem ampliação.
const HEIGHT: f32 = 24.0;
const FACE: f32 = 20.0;
const TEXT_MAX: f32 = 150.0;
const TEXT_MIN: f32 = 28.0;
/// Do alto da janela até um ponto que é sempre da barra de título.
const MIDDLE: f32 = 20.0;
/// Se ninguém responder onde os botões da janela começam.
const BUTTONS: f32 = 138.0;
const GAP: f32 = 6.0;
/// De quanto em quanto se mede o lugar livre.
const STEP: f32 = 6.0;
/// Novidades nos perfis chegam às dezenas enquanto as páginas carregam.
const SETTLE_MS: u32 = 200;
const LOOK_AGAIN_MS: u32 = 1000;
/// Uma janela que não responde não segura as outras: desiste na primeira pergunta e só volta a tentar depois.
const ANSWER_MS: u32 = 60;
const QUIET: Duration = Duration::from_millis(1500);

const WOKEN: u32 = WM_APP;
const MOVED: u32 = WM_APP + 1;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Who {
    pub pid: u32,
    pub name: String,
    pub color: String,
    pub avatar: u32,
}

/// Quem cuida das plaquinhas, numa thread só dela.
pub(crate) struct Plates {
    thread: u32,
    woken: Arc<AtomicBool>,
}

impl Plates {
    /// `ask` diz quem está aberto; nada quer dizer que o app acabou.
    pub fn start(ask: impl Fn() -> Option<Vec<Who>> + Send + 'static) -> Option<Self> {
        let woken = Arc::new(AtomicBool::new(false));
        let (ready, started) = mpsc::channel();
        let seen = woken.clone();
        thread::Builder::new().name("plaquinhas".into()).spawn(move || run(&ask, &seen, &ready)).ok()?;
        Some(Self { thread: started.recv().ok()?, woken })
    }

    /// Alguém abriu, fechou ou mudou de nome.
    pub fn wake(&self) {
        if !self.woken.swap(true, AcqRel) {
            // SAFETY: só põe a mensagem na fila da thread; se ela acabou, falha.
            let _ = unsafe { PostThreadMessageW(self.thread, WOKEN, WPARAM(0), LPARAM(0)) };
        }
    }
}

thread_local! {
    /// As janelas que se mexeram desde a última olhada.
    static STIRRED: RefCell<HashSet<isize>> = RefCell::default();
}

unsafe extern "system" fn stirred(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, child: i32, _: u32, _: u32) {
    if object != OBJID_WINDOW.0 || child != 0 {
        return;
    }
    // Um balão ou a janela de escolher arquivo traz a dona junto para a frente.
    // SAFETY: só consulta; de uma janela que sumiu, volta nada.
    let hwnd = if event == EVENT_SYSTEM_FOREGROUND { unsafe { GetAncestor(hwnd, GA_ROOTOWNER) } } else { hwnd };
    let first = STIRRED.with_borrow_mut(|s| { let first = s.is_empty(); s.insert(hwnd.0 as isize); first });
    if first {
        // SAFETY: é a própria thread.
        let _ = unsafe { PostThreadMessageW(GetCurrentThreadId(), MOVED, WPARAM(0), LPARAM(0)) };
    }
}

fn hook(first: u32, last: u32, pid: u32) -> HWINEVENTHOOK {
    // SAFETY: `stirred` segue a assinatura pedida e roda nesta thread, que lê as mensagens.
    unsafe { SetWinEventHook(first, last, None, Some(stirred), pid, 0, WINEVENT_OUTOFCONTEXT) }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: o Windows chama com argumentos válidos.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// Os avisos do Windows sobre um navegador, enquanto ele está aberto.
struct Watch(Vec<HWINEVENTHOOK>);

impl Watch {
    fn new(pid: u32) -> Self {
        Self(vec![hook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, pid), hook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, pid), hook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND, pid)])
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: cada um foi criado nesta thread e é solto uma vez.
        self.0.iter().filter(|h| !h.is_invalid()).for_each(|h| { let _ = unsafe { UnhookWinEvent(*h) }; });
    }
}

/// Uma plaquinha e a janela que ela acompanha.
struct Plate {
    hwnd: HWND,
    who: Who,
    /// O tamanho da janela e a escala da tela em que o lugar foi medido.
    measured: Option<(i32, i32, u32)>,
    corner: Corner,
    room: Room,
    /// Quando o navegador deixou de responder.
    quiet: Option<Instant>,
    /// O que está desenhado: a largura do texto, a escala e o tamanho.
    drawn: Option<(i32, u32, SIZE)>,
    shown: bool,
}

impl Drop for Plate {
    fn drop(&mut self) {
        // SAFETY: a janela é desta thread.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

/// Os botões de minimizar e fechar. Só mudam com o tamanho da janela.
#[derive(Clone, Copy, Default)]
struct Corner {
    /// Onde começam, contado da direita.
    buttons: i32,
    /// O meio deles, contado de cima.
    middle: i32,
}

/// O lugar que a barra de título deixa.
#[derive(Clone, Copy, Default)]
struct Room {
    /// Onde acaba o último botão antes dele, contado da direita.
    buttons: i32,
    /// Quanto há de livre, sem o vão. Nada se nem o vão está livre.
    free: Option<i32>,
}

/// O que há neste ponto da janela, segundo ela mesma.
fn hit(window: isize, x: i32, y: i32) -> Option<u32> {
    let (at, mut out) = (LPARAM((((y as u32) << 16) | (x as u32 & 0xffff)) as isize), 0);
    // SAFETY: `out` vive durante a chamada, que desiste de uma janela travada.
    let ok = unsafe { SendMessageTimeoutW(HWND(window as _), WM_NCHITTEST, WPARAM(0), at, SMTO_ABORTIFHUNG, ANSWER_MS, Some(&mut out)) };
    (ok.0 != 0).then_some(out as u32)
}

/// `None` se ela não respondeu.
fn is_free(window: isize, x: i32, y: i32) -> Option<bool> {
    hit(window, x, y).map(|h| h == HTCAPTION)
}

fn corner(window: isize, r: Rect, scale: f32) -> Option<Corner> {
    let (right, y, px) = (r.x + r.w, (MIDDLE * scale) as i32, |v: f32| (v * scale).round() as i32);
    let button = |x: i32, y: i32| hit(window, right - x, r.y + y).map(|h| matches!(h, HTMINBUTTON | HTMAXBUTTON | HTCLOSE | HTHELP));
    // Eles têm a altura da barra, que muda de um navegador para outro.
    let mut middle = px(MIDDLE);
    for h in (px(MIDDLE)..px(60.0)).step_by(px(2.0).max(1) as usize) {
        if !button(px(20.0), h)? {
            break;
        }
        middle = (h + px(2.0)) / 2;
    }
    let mut edge = 0;
    // O vão entre dois botões não acaba a procura.
    for x in (4..px(220.0)).step_by(px(12.0).max(1) as usize) {
        if button(x, y)? {
            edge = x;
        } else if edge > 0 && x > edge + px(24.0) {
            break;
        }
    }
    if edge == 0 {
        return Some(Corner { buttons: px(BUTTONS), middle });
    }
    while button(edge + 1, y)? {
        edge += 1;
    }
    Some(Corner { buttons: edge, middle })
}

/// Mede o lugar livre. `want` é o máximo que interessa.
fn room(window: isize, r: Rect, scale: f32, corner: i32, want: i32) -> Option<Room> {
    let (right, y, px) = (r.x + r.w, r.y + (MIDDLE * scale) as i32, |v: f32| (v * scale).round() as i32);
    let step = px(STEP).max(1);
    // O Brave e o Firefox têm ali do lado o botão que lista as abas.
    let mut start = corner + px(GAP);
    while !is_free(window, right - start, y)? {
        start += step;
        if start > corner + px(GAP + 60.0) {
            return Some(Room { buttons: corner, free: None });
        }
    }
    let mut free = 0;
    while free < want && start + free + step < r.w && is_free(window, right - start - free - step, y)? {
        free += step;
    }
    Some(Room { buttons: start - px(GAP), free: Some(free) })
}

/// Se a janela está à vista com a barra de título: num vídeo ou jogo em tela cheia, não há barra.
fn has_title(window: isize) -> bool {
    let hwnd = HWND(window as _);
    let (mut cloaked, mut cut) = (0u32, RECT::default());
    // SAFETY: as variáveis vivem durante as chamadas, que só consultam a janela.
    unsafe {
        // Em outra área de trabalho virtual.
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        layout::is_visible(window)
            && !layout::is_minimized(window)
            && cloaked == 0
            && style & WS_CAPTION.0 == WS_CAPTION.0
            // No modo jogos ela é nossa; ao sair dele, um instante sem parte nenhuma à vista.
            && !GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid())
            && GetWindowRgnBox(hwnd, &mut cut) != NULLREGION
    }
}

/// A parte da janela que se vê: a maximizada passa um pouco da tela.
fn seen(window: isize) -> Option<Rect> {
    let r = layout::visible_rect(window)?;
    if !layout::is_maximized(window) {
        return Some(r);
    }
    let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: `m` vive durante a chamada e diz o próprio tamanho.
    unsafe { GetMonitorInfoW(MonitorFromWindow(HWND(window as _), MONITOR_DEFAULTTONEAREST), &mut m) }.ok().ok()?;
    let w = m.rcWork;
    let (x, y) = (r.x.max(w.left), r.y.max(w.top));
    Some(Rect { x, y, w: (r.x + r.w).min(w.right) - x, h: (r.y + r.h).min(w.bottom) - y })
}

impl Plate {
    fn new(who: Who) -> Option<Self> {
        let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        // SAFETY: a classe foi registrada por esta thread antes.
        let hwnd = unsafe { CreateWindowExW(style, CLASS, None, WS_POPUP, 0, 0, 1, 1, None, None, None, None) }.ok()?;
        Some(Self { hwnd, who, measured: None, corner: Corner::default(), room: Room::default(), quiet: None, drawn: None, shown: false })
    }

    /// Vai para junto da janela. `look`: confere também se as abas ainda deixam lugar.
    fn follow(&mut self, window: isize, look: bool) {
        // SAFETY: só pergunta a escala; de uma janela que sumiu, volta zero.
        let dpi = unsafe { GetDpiForWindow(HWND(window as _)) };
        let Some(r) = seen(window).filter(|_| dpi > 0 && has_title(window)) else { return self.hide() };
        let scale = dpi as f32 / 96.0;
        let px = |v: f32| (v * scale).round() as i32;
        let text = self.text_width(dpi);
        let alone = px(HEIGHT);
        let full = |text: i32| px(2.0 + FACE + 5.0) + text + px(9.0);
        let want = full(text);
        if self.quiet.is_none_or(|t| t.elapsed() >= QUIET) {
            self.quiet = self.measure(window, r, dpi, want, look).is_none().then(Instant::now);
        }
        // Sem resposta, vale a medida de antes.
        let (Some(_), Some(free)) = (self.measured, self.room.free) else { return self.hide() };
        let width = if free >= want { text } else { free - full(0) };
        // Sozinho, o avatar cabe até sem o vão.
        let named = width >= text.min(px(TEXT_MIN));
        let gap = if named { px(GAP) } else { (free + px(GAP) - alone).min(px(GAP)) };
        if gap < 0 {
            return self.hide();
        }
        let width = if named { width } else { 0 };
        if self.drawn.is_none_or(|(w, d, _)| (w, d) != (width, dpi)) {
            let size = SIZE { cx: if width > 0 { full(width) } else { alone }, cy: alone };
            self.drawn = draw(self.hwnd, &self.who, size, width, scale).then_some((width, dpi, size));
        }
        let Some((_, _, size)) = self.drawn else { return self.hide() };
        let (x, y) = (r.x + r.w - self.room.buttons - gap - size.cx, r.y + self.corner.middle - size.cy / 2);
        // Logo acima da janela dela: um menu ou outro programa por cima dela também fica por cima da plaquinha.
        // SAFETY: as janelas só são consultadas e a nossa, posicionada.
        unsafe {
            let above = GetWindow(HWND(window as _), GW_HWNDPREV).ok().filter(|h| !h.is_invalid());
            let keep = if above == Some(self.hwnd) { SWP_NOZORDER } else { Default::default() };
            let _ = SetWindowPos(self.hwnd, Some(above.unwrap_or(HWND_TOP)), x, y, 0, 0, keep | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER);
        }
        self.shown = true;
    }

    /// Mede o lugar, se algo mudou. Nada quer dizer que o navegador não respondeu.
    fn measure(&mut self, window: isize, r: Rect, dpi: u32, want: i32, look: bool) -> Option<()> {
        let (scale, size) = (dpi as f32 / 96.0, Some((r.w, r.h, dpi)));
        if self.measured != size {
            self.corner = corner(window, r, scale)?;
        } else if !look || self.fits(window, r, scale, want)? {
            return Some(());
        }
        self.room = room(window, r, scale, self.corner.buttons, want + (GAP * scale) as i32)?;
        self.measured = size;
        Some(())
    }

    /// Alguns pontos bastam para saber que nada mudou: com lugar de sobra, continua livre; no aperto, a beirada é a mesma.
    fn fits(&self, window: isize, r: Rect, scale: f32, want: i32) -> Option<bool> {
        let Some(free) = self.room.free else { return Some(false) };
        let px = |v: f32| (v * scale).round() as i32;
        let (right, y) = (r.x + r.w - self.room.buttons - px(GAP), r.y + (MIDDLE * scale) as i32);
        for x in [0, free / 2, free] {
            if !is_free(window, right - x, y)? {
                return Some(false);
            }
        }
        Some(free >= want || !is_free(window, right - free - px(STEP).max(1), y)?)
    }

    fn hide(&mut self) {
        if std::mem::take(&mut self.shown) {
            // SAFETY: a janela é desta thread.
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
    }

    fn text_width(&self, dpi: u32) -> i32 {
        let scale = dpi as f32 / 96.0;
        let size = with_font(scale, |dc| {
            let (text, mut size) = (HSTRING::from(self.who.name.as_str()), SIZE::default());
            // SAFETY: `size` vive durante a chamada.
            let _ = unsafe { GetTextExtentPoint32W(dc, &text, &mut size) };
            size.cx
        });
        size.unwrap_or(0).min((TEXT_MAX * scale) as i32)
    }
}

/// Um desenho na memória com a letra da plaquinha escolhida.
fn with_font<T>(scale: f32, f: impl FnOnce(HDC) -> T) -> Option<T> {
    // SAFETY: a letra volta à de antes e é apagada junto com o desenho, uma vez só.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let font = CreateFontW(-(12.0 * scale).round() as i32, 0, 0, 0, FW_SEMIBOLD.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, w!("Segoe UI"));
        if dc.is_invalid() || font.is_invalid() {
            return None;
        }
        let old = SelectObject(dc, font.into());
        let out = f(dc);
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(dc);
        Some(out)
    }
}

/// Desenha a plaquinha inteira. `text` é a largura do nome; zero mostra só o avatar.
fn draw(hwnd: HWND, who: &Who, size: SIZE, text: i32, scale: f32) -> bool {
    let color = palette::parse(&who.color).unwrap_or([224, 165, 38]);
    let (w, h) = (size.cx as usize, size.cy as usize);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: size.cx, biHeight: -size.cy, biPlanes: 1, biBitCount: 32, ..Default::default() },
        ..Default::default()
    };
    with_font(scale, |dc| {
        let mut bits = std::ptr::null_mut();
        // SAFETY: a imagem tem `w * h` pontos de 32 bits, e só é lida e escrita entre a criação e o fim deste bloco.
        unsafe {
            let Ok(image) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else { return false };
            let old = SelectObject(dc, image.into());
            // O Windows não escreve a opacidade: o nome sai em branco no preto, e o tom de cinza diz quanto de tinta vai em cada ponto.
            if text > 0 {
                SetTextColor(dc, COLORREF(0x00ff_ffff));
                SetBkMode(dc, TRANSPARENT);
                let (mut name, left) = (who.name.encode_utf16().collect::<Vec<_>>(), ((2.0 + FACE + 5.0) * scale).round() as i32);
                let mut at = RECT { left, top: 0, right: left + text + 1, bottom: size.cy };
                DrawTextW(dc, &mut name, &mut at, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
            }
            let _ = GdiFlush();
            paint(std::slice::from_raw_parts_mut(bits as *mut [u8; 4], w * h), w, color, who.avatar, scale, text > 0);
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
            let ok = UpdateLayeredWindow(hwnd, None, None, Some(&size), Some(dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA).is_ok();
            SelectObject(dc, old);
            let _ = DeleteObject(image.into());
            ok
        }
    })
    .unwrap_or(false)
}

/// Junta o fundo, o avatar e o nome, que já está em `px` em tons de cinza. Com o nome, o fundo é da cor do perfil.
fn paint(px: &mut [[u8; 4]], w: usize, color: Rgb, seed: u32, scale: f32, named: bool) {
    let h = px.len() / w;
    let ink = avatar::ink_over(color);
    let side = if named { (FACE * scale).round() as usize } else { h };
    let inset = (h - side) / 2;
    let face = avatar::pixels(&avatar::draw(seed, color, if named { mix(color, ink, 0.18) } else { color }), side);
    let over = |under: [f32; 4], top: [f32; 4]| std::array::from_fn(|i| top[i] + under[i] * (1.0 - top[3]));
    let paint = |c: Rgb, much: f32| [c[0] as f32 / 255.0 * much, c[1] as f32 / 255.0 * much, c[2] as f32 / 255.0 * much, much];
    let round = h as f32 / 2.0;
    for (i, p) in px.iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        let mut now = [0.0; 4];
        if named {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let far = (fx - fx.clamp(round, w as f32 - round)).hypot(fy - round) - round;
            now = over(paint(color, (0.5 - far).clamp(0.0, 1.0)), paint(ink, p[1] as f32 / 255.0));
        }
        if (inset..inset + side).contains(&x) && (inset..inset + side).contains(&y) {
            now = over(now, face[(y - inset) * side + x - inset]);
        }
        let [r, g, b, a] = now.map(|v| (v * 255.0).round() as u8);
        *p = [b, g, r, a];
    }
}

/// As plaquinhas, pela janela que cada uma acompanha.
#[derive(Default)]
struct Wall {
    people: Vec<Who>,
    plates: HashMap<isize, Plate>,
    watches: HashMap<u32, Watch>,
    /// Qualquer janela que vem à frente, de qualquer programa: a do navegador passa por cima da plaquinha dela. E as que somem e
    /// voltam ao trocar de área de trabalho.
    front: Option<Watch>,
}

impl Wall {
    fn meet(&mut self, people: Vec<Who>) {
        self.watches.retain(|pid, _| people.iter().any(|w| w.pid == *pid));
        for w in &people {
            self.watches.entry(w.pid).or_insert_with(|| Watch::new(w.pid));
        }
        if people.is_empty() {
            self.front = None;
        } else if self.front.is_none() {
            self.front = Some(Watch(vec![hook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0), hook(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, 0)]));
        }
        // Uma aba que mudou de título também acorda: as janelas são olhadas a cada segundo de qualquer jeito.
        if self.people != people {
            self.people = people;
            self.look();
        }
    }

    /// Passa por todas as janelas: as que se abriram, as que se foram e as que mudaram sem avisar.
    fn look(&mut self) {
        let pids: Vec<u32> = self.people.iter().map(|w| w.pid).collect();
        let windows: Vec<isize> = if pids.is_empty() { vec![] } else { layout::main_windows_of(&pids) };
        self.plates.retain(|w, _| windows.contains(w));
        for window in windows {
            let pid = layout::process_of(window);
            let Some(who) = self.people.iter().find(|w| w.pid == pid) else { continue };
            // Com outro nome ou outra cor, desenha de novo.
            if self.plates.get(&window).is_none_or(|p| p.who != *who) {
                let Some(new) = Plate::new(who.clone()) else { continue };
                self.plates.insert(window, new);
            }
            if let Some(p) = self.plates.get_mut(&window) {
                p.follow(window, true);
            }
        }
    }

    /// Só as que se mexeram.
    fn stir(&mut self, windows: HashSet<isize>) {
        for w in windows {
            match self.plates.get_mut(&w) {
                Some(p) if layout::process_of(w) == p.who.pid => p.follow(w, false),
                // Fechou, e o número já não é dela.
                _ => drop(self.plates.remove(&w)),
            }
        }
    }
}

fn run(ask: &dyn Fn() -> Option<Vec<Who>>, woken: &AtomicBool, ready: &mpsc::Sender<u32>) {
    let mut msg = MSG::default();
    // SAFETY: a classe, as janelas e os relógios são desta thread, e `msg` vive durante o laço.
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Na segunda vez ela já existe, e tanto faz.
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: CLASS, ..Default::default() });
        // A fila de mensagens nasce aqui.
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let _ = ready.send(GetCurrentThreadId());
        let (mut wall, mut settle, mut again) = (Wall::default(), 0, 0);
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            match msg.message {
                WOKEN if msg.hwnd.is_invalid() => settle = SetTimer(None, settle, SETTLE_MS, None),
                MOVED if msg.hwnd.is_invalid() => wall.stir(STIRRED.take()),
                WM_TIMER if msg.hwnd.is_invalid() && msg.wParam.0 == settle => {
                    let _ = KillTimer(None, settle);
                    settle = 0;
                    // Antes de perguntar: o que mudar daqui em diante acorda de novo.
                    woken.store(false, std::sync::atomic::Ordering::Release);
                    let Some(people) = ask() else { break };
                    wall.meet(people);
                    match (wall.people.is_empty(), again) {
                        (true, 0) | (false, 1..) => {}
                        (true, _) => { let _ = KillTimer(None, again); again = 0 }
                        (false, _) => again = SetTimer(None, 0, LOOK_AGAIN_MS, None),
                    }
                }
                WM_TIMER if msg.hwnd.is_invalid() && msg.wParam.0 == again => wall.look(),
                _ => { DispatchMessageW(&msg); }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plaquinha_e_pintada_por_inteiro() {
        let (w, h) = (90, 24);
        let mut px = vec![[0u8; 4]; w * h];
        // O nome, em branco no preto.
        px[12 * w + 60] = [255, 255, 255, 0];
        paint(&mut px, w, [40, 60, 200], 5, 1.0, true);
        assert_eq!((px[0][3], px[w * h - 1][3]), (0, 0), "os cantos são redondos");
        assert_eq!((px[12 * w + 50], px[12 * w + 60]), ([200, 60, 40, 255], [255, 255, 255, 255]), "o fundo é da cor do perfil, e o nome se lê");
        assert!(px.iter().all(|p| p[..3].iter().all(|c| *c <= p[3])), "a cor não passa da opacidade");
        let mut alone = vec![[0u8; 4]; 24 * 24];
        paint(&mut alone, 24, [40, 60, 200], 5, 1.0, false);
        assert!(alone[0][3] == 0 && alone[12 * 24 + 12][3] == 255);
    }

    /// As janelas são do próprio teste, fora da tela, e não tomam a vez de ninguém.
    #[test]
    fn so_ha_plaquinha_onde_ha_barra_de_titulo() {
        // SAFETY: as janelas são criadas, consultadas e destruídas nesta mesma thread.
        unsafe {
            let make = |style: WINDOW_STYLE, owner: Option<HWND>| CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("STATIC"), w!("teste"), style, -9000, -9000, 300, 200, owner, None, None, None).unwrap();
            let title = WS_CAPTION | WS_SYSMENU | WS_VISIBLE;
            let (plain, video, hidden) = (make(title, None), make(WS_POPUP | WS_VISIBLE, None), make(WS_CAPTION | WS_SYSMENU, None));
            let (owned, cut) = (make(WS_POPUP | title, Some(plain)), make(title, None));
            let has = |h: HWND| has_title(h.0 as isize);
            assert!(has(plain));
            assert!(!has(video), "um vídeo em tela cheia não tem barra");
            assert!(!has(hidden) && !has(owned));
            assert!(has(cut));
            SetWindowRgn(cut, Some(CreateRectRgn(0, 0, 0, 0)), false);
            assert!(!has(cut), "ao sair do modo jogos, nada dela está à vista");
            SetWindowRgn(cut, Some(CreateRectRgn(0, 0, 50, 50)), false);
            assert!(has(cut));
            SetWindowRgn(cut, None, false);
            assert!(has(cut));
            for h in [owned, plain, video, hidden, cut] {
                DestroyWindow(h).unwrap();
            }
            assert!(!has(plain), "ela já fechou");
        }
    }
}
