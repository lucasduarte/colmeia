//! Os cliques na barra do navegador e nos balões dela, como o da tradução e os das extensões. Eles não chegam a página nenhuma,
//! então o sincronizador os acompanha pelo Windows: descobre em que botão foi, pela acessibilidade, e aperta o mesmo nas outras
//! janelas. Só os botões do mouse são acompanhados, e só enquanto o sincronizador está ligado.

use crate::{layout, t};
use anyhow::{Context, Result};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::mpsc::UnboundedSender;
use windows::{
    core::{w, Interface, BSTR},
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::Gdi::ScreenToClient,
        System::{
            DataExchange::GetClipboardSequenceNumber,
            Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED},
            Threading::GetCurrentThreadId,
        },
        UI::{
            Accessibility::*,
            HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            Input::{
                KeyboardAndMouse::{GetAsyncKeyState, GetDoubleClickTime, VK_CONTROL, VK_MENU, VK_SHIFT},
                GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RIDEV_INPUTSINK, RIDEV_REMOVE, RID_INPUT,
            },
            WindowsAndMessaging::*,
        },
    },
};

/// Quanto o mesmo botão pode demorar para aparecer nas outras janelas: o da tradução espera o navegador reconhecer a língua.
const APPEARS: Duration = Duration::from_millis(2500);
/// O das extensões já está na barra, ou o perfil não a tem.
const EXTENSION_APPEARS: Duration = Duration::from_millis(800);
/// Uma janela que não responde não pode segurar as outras.
const ANSWER_MS: u32 = 2000;
const WM_MOUSELEAVE: u32 = 0x02a3;
/// `STATE_SYSTEM_FOCUSABLE`.
const FOCUSABLE: u32 = 0x100000;
/// Segurar o botão de voltar abre a lista de páginas, e a página não volta.
const HOLD: Duration = Duration::from_millis(400);

/// Um passo do caminho da janela até um botão. O que está escrito muda com a língua de cada perfil; a montagem da janela, não.
#[derive(Debug, Clone, PartialEq)]
struct Step {
    class: String,
    id: String,
    name: String,
    /// Qual é entre os vizinhos do mesmo tipo, e quantos são.
    nth: usize,
    of: usize,
    /// O que está escrito nesses vizinhos, e o tipo de todos os que estão no mesmo lugar.
    others: Vec<String>,
    row: String,
}

/// Um botão do navegador.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Spot {
    steps: Vec<Step>,
    /// Está num balão ou menu, e não na janela.
    pub inside: bool,
    /// Podia receber o foco. O navegador guarda na janela botões que não mostra, e o que os denuncia é não poderem.
    focusable: bool,
    /// De que peças o balão é feito, e quantos menus estavam abertos.
    parts: Vec<String>,
    pub menus: usize,
}

/// O que também se faz sem a barra: o Firefox e uma janela escondida não têm como mostrá-la.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Walk {
    Back,
    Forward,
    Reload,
    /// O mesmo botão de recarregar, com a página ainda carregando.
    Stop,
}

/// Um balão ou menu do navegador, e as peças de que é feito.
#[derive(Debug, Clone)]
pub(crate) struct Bubble {
    pub window: isize,
    parts: Vec<String>,
}

/// Um clique na janela principal.
#[derive(Debug, Clone)]
pub(crate) enum Tap {
    /// O botão do mouse acaba de descer, e ainda não se sabe em quê.
    Touch,
    /// O botão do mouse desceu na janela, fora dos balões.
    Down(Option<Spot>),
    Click(Click),
    /// Nada mais vem deste clique.
    Done,
}

/// O tempo entre os dois cliques de um duplo, que a pessoa escolhe no Windows.
pub(crate) fn double_click() -> Duration {
    // SAFETY: só lê um ajuste.
    Duration::from_millis(unsafe { GetDoubleClickTime() }.into())
}

/// Um clique completo num botão que se repete.
#[derive(Debug, Clone)]
pub(crate) struct Click {
    pub spot: Spot,
    /// A janela do navegador e os balões que ela já tinha.
    pub window: isize,
    pub before: Vec<Bubble>,
    /// O número da área de transferência, que muda a cada cópia.
    clipboard: u32,
}

impl Click {
    #[cfg(test)]
    pub fn on(class: &str) -> Self {
        let step = Step { class: class.into(), id: String::new(), name: String::new(), nth: 0, of: 1, others: vec![], row: String::new() };
        Self { spot: Spot { steps: vec![step], inside: true, focusable: true, parts: vec![], menus: 1 }, window: 0, before: vec![], clipboard: clipboard() }
    }

    /// Se foi esse clique que copiou algo.
    pub fn has_copied(&self) -> bool {
        self.clipboard != clipboard()
    }
}

fn clipboard() -> u32 {
    // SAFETY: só lê um número.
    unsafe { GetClipboardSequenceNumber() }
}

impl Spot {
    /// O mesmo botão, ainda que o que está escrito nele tenha mudado.
    pub fn is_same(&self, o: &Spot) -> bool {
        let places = |s: &Spot| s.steps.iter().map(|s| (s.class.clone(), s.nth)).collect::<Vec<_>>();
        self.inside == o.inside && places(self) == places(o)
    }

    pub fn is_extension(&self) -> bool {
        self.steps.iter().any(|s| is_extension(&s.class))
    }

    /// O que está escrito na extensão em que se clicou.
    pub fn extension(&self) -> Option<&str> {
        self.steps.iter().find(|s| is_extension(&s.class)).map(|s| s.name.as_str())
    }

    /// O mesmo botão, com o nome que a extensão tem noutro perfil.
    pub fn renamed(mut self, name: &str) -> Self {
        self.steps.iter_mut().filter(|s| is_extension(&s.class)).for_each(|s| s.name = name.into());
        self
    }

    pub fn is_menu_item(&self) -> bool {
        self.steps.last().is_some_and(|s| s.class == "MenuItemView")
    }

    /// Voltar, avançar e recarregar.
    pub fn walk(&self) -> Option<Walk> {
        let last = self.steps.last()?;
        match last.class.as_str() {
            "ReloadButton" => Some(Walk::Reload),
            "BackForwardButton" if last.nth == 0 => Some(Walk::Back),
            "BackForwardButton" => Some(Walk::Forward),
            _ => None,
        }
    }
}

/// O que não se repete: as abas, o endereço e os favoritos já são repetidos de outro jeito; os botões da janela, o menu do
/// navegador e o da conta mexem com aquela janela só.
fn is_left_out(class: &str) -> bool {
    class.contains("TabStrip") || class.starts_with("OmniboxView") || ["WindowsCaptionButton", "BrowserCaptionButtonContainer", "BrowserAppMenuButton", "AvatarToolbarButton", "BookmarkBarView"].contains(&class)
}

/// Uma extensão entre outras: a ordem delas muda de um perfil para outro.
fn is_extension(class: &str) -> bool {
    ["ToolbarActionView", "ExtensionMenuItemView", "ExtensionsMenuItemView", "ExtensionsMenuEntryView"].contains(&class)
}

/// Brave e Edge põem o próprio nome na frente do que mudaram no Chromium.
fn plain_class(class: &str) -> &str {
    class.strip_prefix("Brave").or(class.strip_prefix("Edge")).filter(|c| c.starts_with(|c: char| c.is_ascii_uppercase())).unwrap_or(class)
}

/// Qual dos vizinhos do mesmo tipo, pelo código e pelo que está escrito, corresponde ao passo. `row`: o tipo de todos os vizinhos.
/// `twins`: os dois perfis têm as mesmas extensões.
fn pick(same: &[(&str, &str)], row: &str, s: &Step, twins: bool) -> Option<usize> {
    let in_place = (same.len() == s.of).then_some(s.nth);
    if in_place.is_some_and(|i| same[i].1 == s.name) {
        return in_place;
    }
    let named = same.iter().position(|(_, name)| !s.name.is_empty() && *name == s.name);
    let mut by_id = same.iter().enumerate().filter(|(_, (id, _))| !s.id.is_empty() && *id == s.id).map(|(i, _)| i);
    let by_id = by_id.next().filter(|_| by_id.next().is_none());
    // Em outra língua só resta o lugar, e ele não vale se algo mostra que ali é outro botão.
    let in_place = in_place.filter(|i| {
        let (id, name) = same[*i];
        let is_other = !name.is_empty() && s.others.iter().any(|o| o == name) || !id.is_empty() && !s.id.is_empty() && id != s.id;
        !is_other && (s.class != "MenuItemView" || row == s.row)
    });
    if is_extension(&s.class) {
        // Sem ter certeza, melhor nenhuma do que apertar a extensão errada.
        return named.or(in_place.filter(|_| twins));
    }
    named.or(by_id).or(in_place)
}

/// Quanto dois balões têm das mesmas peças, de 0 a 1.
fn alike(a: &[String], b: &[String]) -> f64 {
    let both = a.iter().filter(|x| b.contains(x)).count() as f64;
    both / (a.len() as f64 + b.len() as f64 - both).max(1.0)
}

/// Um elemento da janela, com o que interessa dele já lido.
struct Node {
    el: IUIAutomationElement,
    class: String,
    id: String,
    name: String,
    kind: UIA_CONTROLTYPE_ID,
    window: isize,
    at: RECT,
    focusable: bool,
}

impl Node {
    fn is_seen(&self) -> bool {
        self.at.right > self.at.left && self.at.bottom > self.at.top
    }

    fn is_button(&self) -> bool {
        [
            UIA_ButtonControlTypeId,
            UIA_CheckBoxControlTypeId,
            UIA_ComboBoxControlTypeId,
            UIA_HyperlinkControlTypeId,
            UIA_ListItemControlTypeId,
            UIA_MenuItemControlTypeId,
            UIA_RadioButtonControlTypeId,
            UIA_SplitButtonControlTypeId,
            UIA_TabItemControlTypeId,
        ]
        .contains(&self.kind)
    }
}

/// Desfaz o que `Eyes` mudou na thread. Fica no fim da estrutura: só depois de soltos os objetos.
struct Thread(DPI_AWARENESS_CONTEXT);
impl Drop for Thread {
    fn drop(&mut self) {
        // SAFETY: devolve a escala que a thread tinha e fecha o que `Eyes::open` abriu nela.
        unsafe {
            SetThreadDpiAwarenessContext(self.0);
            CoUninitialize();
        }
    }
}

/// Lê as janelas pela acessibilidade do Windows. Vale para uma thread só.
struct Eyes {
    uia: IUIAutomation,
    walker: IUIAutomationTreeWalker,
    any: IUIAutomationCondition,
    wanted: IUIAutomationCacheRequest,
    _thread: Thread,
}

impl Eyes {
    fn open() -> Result<Self> {
        // SAFETY: tudo o que é criado aqui é usado e solto nesta thread, antes de `Thread`.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            // Sem isto, numa tela com escala as posições não bateriam com as do Windows.
            let _thread = Thread(SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2));
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            if let Ok(u) = uia.cast::<IUIAutomation2>() {
                let _ = u.SetConnectionTimeout(ANSWER_MS);
                let _ = u.SetTransactionTimeout(ANSWER_MS);
            }
            let wanted = uia.CreateCacheRequest()?;
            for p in [UIA_ClassNamePropertyId, UIA_AutomationIdPropertyId, UIA_NamePropertyId, UIA_ControlTypePropertyId, UIA_NativeWindowHandlePropertyId, UIA_BoundingRectanglePropertyId, UIA_LegacyIAccessibleStatePropertyId] {
                wanted.AddProperty(p)?;
            }
            // Os botões escondidos também contam: é a posição entre todos que não muda.
            wanted.SetTreeFilter(&uia.RawViewCondition()?)?;
            Ok(Self { walker: uia.RawViewWalker()?, any: uia.CreateTrueCondition()?, wanted, uia, _thread })
        }
    }

    fn node(&self, el: IUIAutomationElement) -> Node {
        // SAFETY: só lê o que `wanted` já trouxe.
        unsafe {
            let text = |b: windows::core::Result<BSTR>| String::from_utf16_lossy(&b.unwrap_or_default());
            let class = text(el.CachedClassName());
            // O Edge põe na segunda linha se a extensão pode ver o site, o que muda de um para outro.
            let name = text(el.CachedName()).lines().next().unwrap_or("").to_string();
            Node {
                class: plain_class(&class).to_string(),
                id: text(el.CachedAutomationId()),
                name,
                kind: el.CachedControlType().unwrap_or_default(),
                window: el.CachedNativeWindowHandle().map_or(0, |h| h.0 as isize),
                at: el.CachedBoundingRectangle().unwrap_or_default(),
                focusable: el.GetCachedPropertyValue(UIA_LegacyIAccessibleStatePropertyId).ok().and_then(|v| u32::try_from(&v).ok()).is_some_and(|s| s & FOCUSABLE != 0),
                el,
            }
        }
    }

    fn window(&self, hwnd: isize) -> Option<Node> {
        // SAFETY: uma janela que sumiu só devolve erro.
        unsafe { self.uia.ElementFromHandleBuildCache(HWND(hwnd as _), &self.wanted) }.ok().map(|el| self.node(el))
    }

    fn children(&self, of: &Node) -> Vec<Node> {
        // SAFETY: `of` é desta thread.
        let Ok(list) = (unsafe { of.el.FindAllBuildCache(TreeScope_Children, &self.any, &self.wanted) }) else { return vec![] };
        // SAFETY: como acima.
        let all = (0..unsafe { list.Length() }.unwrap_or(0)).filter_map(|i| unsafe { list.GetElement(i) }.ok());
        all.map(|el| self.node(el)).map(|n| self.named(n)).collect()
    }

    /// A linha de uma extensão no menu delas não tem nome: vale o do botão que está dentro.
    fn named(&self, mut n: Node) -> Node {
        if n.name.is_empty() && is_extension(&n.class) {
            n.name = self.children(&n).into_iter().map(|c| c.name).find(|n| !n.is_empty()).unwrap_or_default();
        }
        n
    }

    /// O botão neste ponto da tela, pelo caminho desde a janela `root`.
    fn spot(&self, at: POINT, root: isize) -> Option<(Vec<Step>, bool)> {
        // SAFETY: os elementos são desta thread; um que sumiu só devolve erro.
        let mut at = unsafe { self.uia.ElementFromPointBuildCache(at, &self.wanted) }.ok().map(|el| self.node(el))?;
        let mut up = vec![];
        while at.window != root {
            if up.len() > 40 || is_left_out(&at.class) || at.kind == UIA_DocumentControlTypeId {
                return None;
            }
            // SAFETY: como acima.
            let above = unsafe { self.walker.GetParentElementBuildCache(&at.el, &self.wanted) }.ok().map(|el| self.node(el))?;
            up.push(std::mem::replace(&mut at, above));
        }
        // O texto ou o desenho de um botão está dentro dele. O meio de um painel não é onde se clicou.
        let from = up.iter().take(4).position(Node::is_button)?;
        let (mut steps, focusable) = (vec![], up[from].focusable);
        for n in up.into_iter().skip(from).rev() {
            let n = self.named(n);
            let all = self.children(&at);
            let row = row_of(&all);
            let same: Vec<_> = all.into_iter().filter(|c| c.class == n.class).collect();
            // SAFETY: como acima.
            let nth = same.iter().position(|c| unsafe { self.uia.CompareElements(&c.el, &n.el) }.is_ok_and(|x| x.as_bool()))?;
            steps.push(Step { class: n.class.clone(), id: n.id.clone(), name: n.name.clone(), nth, of: same.len(), others: same.into_iter().map(|c| c.name).collect(), row });
            at = n;
        }
        Some((steps, focusable))
    }

    /// O botão correspondente nesta janela, se está à vista.
    fn find(&self, root: isize, spot: &Spot, twins: bool) -> Option<Node> {
        let mut at = self.window(root)?;
        for s in &spot.steps {
            let all = self.children(&at);
            let row = row_of(&all);
            let mut same: Vec<_> = all.into_iter().filter(|c| c.class == s.class).collect();
            let i = pick(&same.iter().map(|n| (n.id.as_str(), n.name.as_str())).collect::<Vec<_>>(), &row, s, twins)?;
            at = same.swap_remove(i);
        }
        can_press(at.is_seen(), at.focusable, spot.focusable).then_some(at)
    }

    /// As peças de um balão, sem entrar numa página que esteja dentro dele.
    fn bubble(&self, window: isize) -> Bubble {
        let (mut parts, mut next) = (vec![], self.window(window).into_iter().collect::<Vec<_>>());
        while let Some(n) = next.pop().filter(|_| parts.len() < 80) {
            if n.kind != UIA_DocumentControlTypeId && !n.class.contains("RenderWidget") {
                next.extend(self.children(&n));
            }
            parts.push(n.class);
        }
        parts.retain(|p| !p.is_empty());
        Bubble { window, parts }
    }
}

/// O navegador guarda na janela botões que não mostra, ou que estão desligados. `wanted`: na principal ele podia receber o foco.
fn can_press(seen: bool, focusable: bool, wanted: bool) -> bool {
    seen && (focusable || !wanted)
}

/// Se o clique na principal fez alguma coisa: um botão de voltar desligado não volta.
fn acts(s: &Spot) -> bool {
    s.focusable || s.walk().is_none()
}

fn row_of(all: &[Node]) -> String {
    all.iter().map(|n| n.class.as_str()).collect::<Vec<_>>().join(" ")
}

fn styles(hwnd: isize) -> u32 {
    // SAFETY: uma janela que sumiu devolve zero.
    unsafe { GetWindowLongPtrW(HWND(hwnd as _), GWL_EXSTYLE) as u32 }
}

/// Os balões e menus à vista de uma janela do navegador, também os que saíram de dentro de outro. Ficam de fora as dicas que
/// aparecem ao parar o mouse e as janelas do Windows, como a de escolher arquivo.
pub fn bubbles(window: isize) -> Vec<isize> {
    let (mut all, mut last) = (vec![], vec![window]);
    while !last.is_empty() {
        let own = |h: &isize| styles(*h) & WS_EX_TRANSPARENT.0 == 0 && class_of(HWND(*h as _)).starts_with("Chrome_WidgetWin_");
        last = layout::owned_by(&last).into_iter().filter(|h| !all.contains(h) && own(h)).collect();
        all.extend(&last);
    }
    all
}

fn is_menu(hwnd: isize) -> bool {
    styles(hwnd) & WS_EX_NOACTIVATE.0 != 0
}

/// Se há um menu aberto neste navegador.
pub(crate) fn has_menu(pid: u32) -> bool {
    layout::windows_of(pid).into_iter().flat_map(bubbles).any(is_menu)
}

pub(crate) fn close(all: &[isize]) {
    for h in all {
        // Um menu prende o mouse e precisa soltá-lo; destruir a janela dele deixaria o navegador preso no menu.
        let msg = if is_menu(*h) { WM_CANCELMODE } else { WM_CLOSE };
        // SAFETY: só põe a mensagem na fila da janela.
        let _ = unsafe { PostMessageW(Some(HWND(*h as _)), msg, WPARAM(0), LPARAM(0)) };
    }
}

/// Fecha os menus e os balões de `mine`. O que o navegador abriu por conta própria, como um pedido de permissão, espera a pessoa.
#[doc(hidden)]
pub fn fold(window: isize, mine: &[isize]) {
    close(&bubbles(window).into_iter().filter(|h| is_menu(*h) || mine.contains(h)).collect::<Vec<_>>());
}

/// Fecha tudo. Para os testes.
#[doc(hidden)]
pub fn fold_all(window: isize) {
    close(&bubbles(window));
}

/// Faz com os balões o que o Windows faz quando a pessoa clica na janela: os que se fecham ao perder a vez se fecham, e um pedido de
/// permissão fica. `before`: os que a principal tinha. `mine`: os que o sincronizador abriu aqui. Espera saírem: um que ainda se
/// fecha levaria junto o próximo a abrir.
fn leave_bubbles(eyes: &Eyes, window: isize, before: &[Bubble], mine: &[isize]) {
    let there = bubbles(window);
    for h in &there {
        // SAFETY: só põe a mensagem na fila da janela.
        let _ = unsafe { PostMessageW(Some(HWND(*h as _)), WM_ACTIVATE, WPARAM(WA_INACTIVE as usize), LPARAM(0)) };
    }
    let mut going = there;
    for i in 0..20 {
        let now = bubbles(window);
        // Um que se abriu sozinho nunca teve a vez para perder.
        if i == 5 {
            going = now.iter().copied().filter(|h| goes(&eyes.bubble(*h), before, mine)).collect();
            close(&going);
        }
        if !going.iter().any(|h| now.contains(h)) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Se este balão, que não se fechou ao perder a vez, precisa sair: o que corresponde a um que a principal também fechou, ou um que
/// não pergunta nada.
fn goes(b: &Bubble, before: &[Bubble], mine: &[isize]) -> bool {
    let like: Vec<_> = before.iter().filter(|x| alike(&x.parts, &b.parts) > 0.6).collect();
    if like.iter().any(|x| layout::is_visible(x.window)) {
        return false;
    }
    !like.is_empty() || mine.contains(&b.window) || b.is_popup() || b.is_translate()
}

impl Bubble {
    /// O da tradução, que se abre sozinho. No Edge ele não diz o que é, mas é o único com uma lista de línguas.
    fn is_translate(&self) -> bool {
        let has = |p: &str| self.parts.iter().any(|x| x == p);
        has("TranslateBubbleView") || has("LocationBarBubbleDelegateView") && has("Combobox")
    }

    /// O balão de uma extensão.
    fn is_popup(&self) -> bool {
        self.parts.iter().any(|p| p == "ExtensionPopup")
    }
}

fn class_of(hwnd: HWND) -> String {
    let mut class = [0u16; 64];
    // SAFETY: `class` vive durante a chamada; uma janela que sumiu devolve zero.
    let n = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
    String::from_utf16_lossy(&class[..n])
}

/// O pedaço da janela em que uma página é desenhada.
fn is_page(hwnd: HWND) -> bool {
    class_of(hwnd).starts_with("Chrome_RenderWidgetHost")
}

/// Os balões de extensões abertos nesta janela.
pub(crate) fn popups(window: isize) -> Vec<isize> {
    let all = bubbles(window);
    let Some(eyes) = (!all.is_empty()).then(Eyes::open).and_then(|e| e.ok()) else { return vec![] };
    all.into_iter().filter(|h| eyes.bubble(*h).is_popup()).collect()
}

/// Aperta o mesmo botão nesta janela, sem trazê-la para a frente nem mexer no mouse da pessoa. `before`: os balões que a principal
/// tinha antes do clique. `mine`: os que o sincronizador abriu aqui. Devolve os que havia antes de apertar, ou `None` se o botão
/// não apareceu.
pub(crate) fn press(window: isize, spot: &Spot, twins: bool, before: &[Bubble], mine: &[isize]) -> Result<Option<Vec<isize>>> {
    let eyes = Eyes::open()?;
    if !spot.inside {
        leave_bubbles(&eyes, window, before, mine);
    }
    let (started, mut last) = (Instant::now(), None);
    let mut looks = 0;
    let (root, at) = loop {
        looks += 1;
        let now = roots(&eyes, window, spot).into_iter().find_map(|r| eyes.find(r, spot, twins).map(|n| (r, n.at)));
        // Um balão que se abre e uma barra que ganhou um botão ainda estão andando: só vale parado.
        if let Some(found) = now.filter(|n| last == Some(*n)) {
            break found;
        }
        last = now;
        // Com o computador ocupado, cada olhada demora.
        if looks > 3 && started.elapsed() > if spot.is_extension() && !spot.inside { EXTENSION_APPEARS } else { APPEARS } {
            // Na principal o menu já se fechou, e aqui ninguém mais o fecharia.
            if spot.menus > 0 {
                fold(window, &[]);
            }
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(if last.is_some() { 50 } else { 120 }));
    };
    let had = bubbles(window);
    click(root, POINT { x: (at.left + at.right) / 2, y: (at.top + at.bottom) / 2 })?;
    // O balão pede a vez, o Windows nega e deixa a janela piscando na barra de tarefas.
    thread::sleep(Duration::from_millis(250));
    let stop = FLASHWINFO { cbSize: size_of::<FLASHWINFO>() as u32, hwnd: HWND(window as _), dwFlags: FLASHW_STOP, ..Default::default() };
    // SAFETY: a estrutura vive durante a chamada.
    let _ = unsafe { FlashWindowEx(&stop) };
    Ok(Some(had))
}

/// Onde procurar o botão: na janela ou, da mais parecida para a menos, nos balões feitos das mesmas peças que o da principal.
fn roots(eyes: &Eyes, window: isize, spot: &Spot) -> Vec<isize> {
    if !spot.inside {
        return vec![window];
    }
    let all = bubbles(window);
    // Um submenu que não está aberto aqui: no menu de fora, o mesmo lugar é outro comando.
    if all.iter().filter(|h| is_menu(**h)).count() != spot.menus {
        return vec![];
    }
    let mut all: Vec<_> = all.into_iter().map(|h| (alike(&eyes.bubble(h).parts, &spot.parts), h)).filter(|(n, _)| *n > 0.5).collect();
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    all.into_iter().map(|(_, h)| h).collect()
}

fn click(window: isize, mut p: POINT) -> Result<()> {
    let hwnd = HWND(window as _);
    // SAFETY: `p` vive durante a chamada; o resto só põe mensagens na fila da janela.
    unsafe {
        ScreenToClient(hwnd, &mut p).ok()?;
        let at = LPARAM((((p.y as u32) << 16) | (p.x as u32 & 0xffff)) as isize);
        for (msg, buttons, wait) in [(WM_MOUSEMOVE, 0, 30), (WM_LBUTTONDOWN, 1, 50), (WM_LBUTTONUP, 0, 30)] {
            PostMessageW(Some(hwnd), msg, WPARAM(buttons), at)?;
            thread::sleep(Duration::from_millis(wait));
        }
        // Um menu já se fechou com o clique.
        let _ = PostMessageW(Some(hwnd), WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
    }
    Ok(())
}

/// Os botões à vista de um tipo, na janela e nos balões dela: o que está escrito e o meio. Para os testes.
#[doc(hidden)]
pub fn buttons_of(window: isize, class: &str) -> Vec<(String, i32, i32)> {
    let Ok(eyes) = Eyes::open() else { return vec![] };
    let windows: Vec<_> = [window].into_iter().chain(bubbles(window)).collect();
    let (mut found, mut next) = (vec![], windows.iter().filter_map(|w| eyes.window(*w)).collect::<Vec<_>>());
    while let Some(n) = next.pop() {
        if n.class == class && n.is_seen() {
            found.push((n.name.clone(), (n.at.left + n.at.right) / 2, (n.at.top + n.at.bottom) / 2));
        }
        if n.kind != UIA_DocumentControlTypeId && !n.class.contains("RenderWidget") {
            // Cada balão já entrou pela própria janela.
            next.extend(eyes.children(&n).into_iter().filter(|c| c.window == 0 || !windows.contains(&c.window)));
        }
    }
    found
}

/// Clica neste ponto da tela sem mexer no mouse da pessoa. `leave`: os balões abertos se fecham antes. Para os testes.
#[doc(hidden)]
pub fn click_at(x: i32, y: i32, leave: bool) {
    let Ok(eyes) = Eyes::open() else { return };
    let p = POINT { x, y };
    // SAFETY: só consulta as janelas.
    let window = unsafe { WindowFromPoint(p) }.0 as isize;
    if leave {
        leave_bubbles(&eyes, window, &[], &bubbles(window));
    }
    let _ = click(window, p);
}

/// O clique em curso.
#[derive(Default)]
pub(crate) struct Finger(Option<(POINT, Instant, Click)>);

/// Com Ctrl, Shift ou Alt o mesmo botão faz outra coisa, como abrir outra aba.
fn counts(spot: Option<Spot>, combined: bool) -> Option<Spot> {
    spot.filter(|_| !combined)
}

/// Arrastar não é clicar, nem segurar um botão que anda pelas páginas.
fn is_click(from: POINT, to: POINT, held: Duration, walks: bool) -> bool {
    (from.x - to.x).abs() < 12 && (from.y - to.y).abs() < 12 && (!walks || held < HOLD)
}

/// Os avisos de que o botão principal do mouse desceu e subiu. O Windows conta aqui o botão de verdade, sem a troca que um canhoto pode ter
/// pedido.
fn main_button(swapped: bool) -> (u32, u32) {
    if swapped { (RI_MOUSE_RIGHT_BUTTON_DOWN, RI_MOUSE_RIGHT_BUTTON_UP) } else { (RI_MOUSE_LEFT_BUTTON_DOWN, RI_MOUSE_LEFT_BUTTON_UP) }
}

/// Descobre em que se clicou na janela principal.
pub(crate) struct Ears {
    eyes: Eyes,
    pid: u32,
}

impl Ears {
    pub fn new(pid: u32) -> Result<Self> {
        Ok(Self { eyes: Eyes::open()?, pid })
    }

    /// Conta que o botão do mouse desceu neste ponto da tela. `busy` fica ligado até o `Done`, que quem lê `out` desliga.
    pub fn press(&self, finger: &mut Finger, x: i32, y: i32, out: &UnboundedSender<Tap>, busy: &AtomicBool) {
        busy.store(true, Relaxed);
        if self.is_here(x, y) {
            let _ = out.send(Tap::Touch);
        }
        let down = self.down(finger, x, y);
        down.into_iter().chain(finger.0.is_none().then_some(Tap::Done)).for_each(|t| drop(out.send(t)));
    }

    pub fn release(&self, finger: &mut Finger, x: i32, y: i32, out: &UnboundedSender<Tap>) {
        self.up(finger, x, y).into_iter().chain([Tap::Done]).for_each(|t| drop(out.send(t)));
    }

    /// Se este ponto da tela é da principal ou de um balão dela.
    fn is_here(&self, x: i32, y: i32) -> bool {
        // SAFETY: só consulta as janelas.
        let root = unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) };
        layout::process_of(root.0 as isize) == self.pid
    }

    /// O botão do mouse desceu. O caminho é visto já: ao soltar, um menu se fecha.
    fn down(&self, finger: &mut Finger, x: i32, y: i32) -> Option<Tap> {
        let at = POINT { x, y };
        let (spot, window, before, inside) = self.look(at)?;
        // SAFETY: só lê três teclas, na hora do clique.
        let combined = [VK_CONTROL, VK_SHIFT, VK_MENU].iter().any(|k| unsafe { GetAsyncKeyState(k.0.into()) } < 0);
        let spot = counts(spot, combined);
        finger.0 = spot.clone().map(|spot| (at, Instant::now(), Click { spot, window, before, clipboard: clipboard() }));
        (!inside).then_some(Tap::Down(spot))
    }

    fn up(&self, finger: &mut Finger, x: i32, y: i32) -> Option<Tap> {
        let (from, since, click) = finger.0.take()?;
        is_click(from, POINT { x, y }, since.elapsed(), click.spot.walk().is_some()).then_some(Tap::Click(click))
    }

    /// O botão, a janela do navegador, os balões que ela tem e se o ponto está num deles.
    fn look(&self, at: POINT) -> Option<(Option<Spot>, isize, Vec<Bubble>, bool)> {
        // SAFETY: só consulta as janelas.
        let (hit, root) = unsafe { (WindowFromPoint(at), GetAncestor(WindowFromPoint(at), GA_ROOT)) };
        // As janelas do próprio Windows, como a de escolher arquivo, não são repetidas.
        if layout::process_of(root.0 as isize) != self.pid || !class_of(root).starts_with("Chrome_WidgetWin_") {
            return None;
        }
        let root = root.0 as isize;
        let mut window = root;
        // SAFETY: como acima.
        while let Some(owner) = unsafe { GetWindow(HWND(window as _), GW_OWNER) }.ok().filter(|o| layout::process_of(o.0 as isize) == self.pid) {
            window = owner.0 as isize;
        }
        let inside = window != root;
        let before: Vec<_> = bubbles(window).into_iter().map(|h| self.eyes.bubble(h)).collect();
        // Olhar dentro de uma página faria o navegador montar a acessibilidade dela inteira, o que pesa.
        let spot = if is_page(hit) { None } else { self.eyes.spot(at, root) };
        let parts = before.iter().find(|b| b.window == root).map(|b| b.parts.clone()).unwrap_or_default();
        let menus = before.iter().filter(|b| is_menu(b.window)).count();
        let spot = spot.map(|(steps, focusable)| Spot { steps, inside, focusable, parts, menus });
        let spot = spot.filter(acts);
        // O navegador fecharia sozinho o balão da extensão, mas o deixa aberto enquanto o app o acompanha. Se foi no ícone de uma
        // extensão, quem o fecha é o próprio ícone.
        if !inside && !spot.as_ref().is_some_and(|s| s.steps.last().is_some_and(|l| is_extension(&l.class))) {
            close(&before.iter().filter(|b| b.is_popup()).map(|b| b.window).collect::<Vec<_>>());
        }
        Some((spot, window, before, inside))
    }
}

/// A janela que recebe os avisos do mouse.
static LISTENER: Mutex<isize> = Mutex::new(0);

/// Acompanha os cliques no computador enquanto existir, e conta só os da janela principal.
pub(crate) struct Watch(u32);

impl Watch {
    /// `busy`: ligado do botão descer até o clique ser entendido.
    pub fn start(pid: u32, out: UnboundedSender<Tap>, busy: Arc<AtomicBool>) -> Result<Self> {
        let (tx, rx) = std::sync::mpsc::channel();
        thread::Builder::new().name("barra".into()).spawn(move || {
            let ready = |hwnd| -> Result<Ears> {
                let mut last = LISTENER.lock().unwrap();
                register(RIDEV_INPUTSINK, hwnd)?;
                *last = hwnd.0 as isize;
                Ears::new(pid)
            };
            // SAFETY: a janela, invisível, é criada, usada e fechada nesta thread.
            unsafe {
                let hwnd = match CreateWindowExW(Default::default(), w!("STATIC"), None, Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) {
                    Ok(h) => h,
                    Err(e) => return drop(tx.send(Err(e.into()))),
                };
                match ready(hwnd) {
                    Ok(ears) => {
                        let _ = tx.send(Ok(GetCurrentThreadId()));
                        listen(&ears, &out, &busy);
                    }
                    Err(e) => drop(tx.send(Err(e))),
                }
                // Outro sincronizador pode já ter começado, e o registro é um só para o app inteiro.
                let last = LISTENER.lock().unwrap();
                if *last == hwnd.0 as isize {
                    let _ = register(RIDEV_REMOVE, HWND::default());
                }
                drop(last);
                let _ = DestroyWindow(hwnd);
            }
        })?;
        rx.recv().context(t!("não foi possível acompanhar a janela principal"))?.map(Self)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: só põe a mensagem na fila da thread; se ela já acabou, dá erro.
        let _ = unsafe { PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

/// Só o mouse: o teclado nunca é acompanhado fora das páginas.
fn register(flags: windows::Win32::UI::Input::RAWINPUTDEVICE_FLAGS, hwnd: HWND) -> Result<()> {
    let mouse = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: flags, hwndTarget: hwnd };
    // SAFETY: a estrutura vive durante a chamada.
    Ok(unsafe { RegisterRawInputDevices(&[mouse], size_of::<RAWINPUTDEVICE>() as u32) }?)
}

fn listen(ears: &Ears, out: &UnboundedSender<Tap>, busy: &AtomicBool) {
    let (mut msg, mut finger) = (MSG::default(), Finger::default());
    // SAFETY: `msg` vive durante o laço.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if msg.message == WM_INPUT {
            let buttons = buttons(HRAWINPUT(msg.lParam.0 as _));
            // SAFETY: só lê um ajuste.
            let (down, up) = main_button(unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0);
            if buttons & down != 0 {
                ears.press(&mut finger, msg.pt.x, msg.pt.y, out, busy);
            }
            if buttons & up != 0 {
                ears.release(&mut finger, msg.pt.x, msg.pt.y, out);
            }
        }
        // SAFETY: a janela é desta thread.
        unsafe { DispatchMessageW(&msg) };
    }
}

/// O que mudou nos botões do mouse neste aviso.
fn buttons(from: HRAWINPUT) -> u32 {
    let mut raw = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    // SAFETY: `raw` tem o tamanho informado, e registrado só o mouse, é a parte dele que vem preenchida.
    unsafe {
        let n = GetRawInputData(from, RID_INPUT, Some(&mut raw as *mut _ as _), &mut size, size_of::<RAWINPUTHEADER>() as u32);
        if n == u32::MAX || n == 0 {
            return 0;
        }
        u32::from(raw.data.mouse.Anonymous.Anonymous.usButtonFlags)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::GetRegisteredRawInputDevices;

    fn step(class: &str, id: &str, name: &str, nth: usize, of: usize) -> Step {
        Step { class: class.into(), id: id.into(), name: name.into(), nth, of, others: vec!["Bookmark".into()], row: "igual".into() }
    }

    fn at(same: &[(&str, &str)], s: &Step, twins: bool) -> Option<usize> {
        pick(same, "igual", s, twins)
    }

    /// Só conta os avisos do mouse de quem estiver usando o computador, sem guardar onde nem mandar nada: uma área de trabalho à
    /// parte não recebe o mouse, e só assim se vê que eles chegam.
    #[test]
    #[ignore = "precisa de alguém mexendo no mouse"]
    fn os_avisos_do_mouse_chegam() {
        let secs = std::env::var("SEGUNDOS").ok().and_then(|s| s.parse().ok()).unwrap_or(30);
        let (mut msg, mut moves, mut clicks) = (MSG::default(), 0, 0);
        // SAFETY: a janela, invisível, é criada, usada e fechada nesta thread, e `msg` vive durante o laço.
        unsafe {
            let hwnd = CreateWindowExW(Default::default(), w!("STATIC"), None, Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).unwrap();
            register(RIDEV_INPUTSINK, hwnd).unwrap();
            let end = Instant::now() + Duration::from_secs(secs);
            while Instant::now() < end && moves + clicks < 20 {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_INPUT {
                        let b = buttons(HRAWINPUT(msg.lParam.0 as _));
                        moves += u32::from(b == 0);
                        clicks += u32::from(b & RI_MOUSE_LEFT_BUTTON_DOWN != 0);
                    }
                    DispatchMessageW(&msg);
                }
                thread::sleep(Duration::from_millis(20));
            }
            register(RIDEV_REMOVE, HWND::default()).unwrap();
            let _ = DestroyWindow(hwnd);
        }
        println!("avisos: {moves} de movimento, {clicks} cliques");
        assert!(moves + clicks > 0, "o mouse ficou parado ou os avisos não chegam");
    }

    #[test]
    fn mesmo_botao_em_outra_janela() {
        // Outra língua: vale a posição.
        let translate = step("PageActionView", "", "Translate", 1, 3);
        assert_eq!(at(&[("", ""), ("", "Traduzir"), ("", "Favoritos")], &translate, false), Some(1));
        // Mesma língua e outra ordem: vale o nome.
        assert_eq!(at(&[("", ""), ("", "Bookmark"), ("", "Translate")], &translate, false), Some(2));
        // Faltando um: pelo nome ou pelo número, se só um o tem.
        assert_eq!(at(&[("", "Translate"), ("", "Bookmark")], &translate, false), Some(0));
        assert_eq!(at(&[("a", "Sair"), ("b", "Opções")], &step("ImageButton", "b", "Options", 2, 3), false), Some(1));
        assert_eq!(at(&[("a", "Sair"), ("a", "Opções")], &step("ImageButton", "a", "Options", 2, 3), false), None);
        assert_eq!(at(&[], &translate, false), None);
    }

    #[test]
    fn no_mesmo_lugar_pode_estar_outro_botao() {
        let translate = step("PageActionView", "7", "Translate", 0, 2);
        // Tem outro número, ou o nome de um vizinho do que se quer.
        assert_eq!(at(&[("8", "Zoom"), ("9", "Senhas")], &translate, false), None);
        assert_eq!(at(&[("", "Bookmark"), ("", "Senhas")], &translate, false), None);
        assert_eq!(at(&[("8", "Zoom"), ("7", "Traduzir")], &translate, false), Some(1));
        // Um menu com outros itens.
        let item = step("MenuItemView", "", "Reload", 1, 2);
        assert_eq!(pick(&[("", "Voltar"), ("", "Recarregar")], "igual", &item, false), Some(1));
        assert_eq!(pick(&[("", "Salvar"), ("", "Imprimir")], "outro", &item, false), None);
    }

    #[test]
    fn qual_balao() {
        let list = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let translate = list("TranslateBubbleView TabbedPane TabbedPaneTab TabbedPaneTab ImageButton");
        assert_eq!(alike(&translate, &translate), 1.0);
        assert!(alike(&translate, &list("TranslateBubbleView TabbedPane TabbedPaneTab TabbedPaneTab ImageButton Label")) > 0.8);
        assert!(alike(&translate, &list("PermissionPromptBubble Label MdTextButton MdTextButton ImageButton")) < 0.5);
        let b = |window, parts: &str| Bubble { window, parts: list(parts) };
        // Um pedido de permissão que só existe aqui espera a pessoa; o da tradução e o que o sincronizador abriu, não.
        let asks = b(7, "PermissionPromptBubble Label MdTextButton");
        assert!(!goes(&asks, &[], &[]) && goes(&asks, &[], &[7]) && goes(&b(7, "TranslateBubbleView Label"), &[], &[]));
        // Na principal ele também se fechou: o zero não é janela nenhuma.
        assert!(goes(&asks, &[b(0, "PermissionPromptBubble Label MdTextButton")], &[]));
    }

    #[test]
    fn nunca_a_extensao_errada() {
        let wallet = step("ToolbarActionView", "view_1009", "Carteira", 0, 2);
        assert_eq!(at(&[("view_1009", "Tradutor"), ("view_1009", "Carteira")], &wallet, false), Some(1));
        assert_eq!(at(&[("view_1009", "Tradutor"), ("view_1009", "Bloqueador")], &wallet, false), None);
        // As mesmas extensões, com o nome em outra língua.
        assert_eq!(at(&[("view_1009", "Wallet"), ("view_1009", "Translator")], &wallet, true), Some(0));
        assert_eq!(at(&[("view_1009", "Wallet")], &wallet, true), None);
        let spot = Spot { steps: vec![step("ToolbarView", "", "", 0, 1), wallet], inside: false, focusable: true, parts: vec![], menus: 0 };
        assert_eq!((spot.extension(), spot.clone().renamed("Wallet").extension()), (Some("Carteira"), Some("Wallet")));
    }

    #[test]
    fn o_que_fica_de_fora() {
        for class in ["HorizontalTabStripRegionViewOld", "TabStripControlButton", "OmniboxViewViews", "WindowsCaptionButton", "BrowserAppMenuButton", "AvatarToolbarButton", "BookmarkBarView"] {
            assert!(is_left_out(class) && is_left_out(plain_class(&format!("Brave{class}"))) && is_left_out(plain_class(&format!("Edge{class}"))), "{class}");
        }
        for class in ["ToolbarActionView", "PageActionView", "ExtensionsToolbarButton", "ReloadButton", "LocationIconView", "MenuItemView", "TabbedPaneTab"] {
            assert!(!is_left_out(class), "{class}");
        }
        assert_eq!((plain_class("EdgeToolbarView"), plain_class("BraveLocationBarView"), plain_class("Edgeless")), ("ToolbarView", "LocationBarView", "Edgeless"));
    }

    /// Segurar o botão de voltar abre a lista de páginas, arrastar muda uma aba de lugar, e com Ctrl a página abre noutra aba: nas outras
    /// janelas, tudo isso virava um clique comum.
    #[test]
    fn segurar_arrastar_ou_clicar_com_ctrl_nao_e_um_clique() {
        let click = |x, y, ms, walks| is_click(POINT { x: 100, y: 100 }, POINT { x: 100 + x, y: 100 + y }, Duration::from_millis(ms), walks);
        assert!(click(0, 0, 50, true) && click(11, -11, 399, true), "a mão treme");
        for (x, y) in [(12, 0), (-12, 0), (0, 12), (0, -12), (300, 5)] {
            assert!(!click(x, y, 50, false) && !click(x, y, 50, true), "arrastou {x},{y}");
        }
        assert!(!click(0, 0, 400, true) && click(0, 0, 5000, false), "só nos de voltar e avançar segurar faz outra coisa");
        let spot = Click::on("ReloadButton").spot;
        assert_eq!((counts(Some(spot.clone()), false), counts(Some(spot.clone()), true), counts(None, false)), (Some(spot), None, None));
        assert_eq!(main_button(false), (RI_MOUSE_LEFT_BUTTON_DOWN, RI_MOUSE_LEFT_BUTTON_UP));
        assert_eq!(main_button(true), (RI_MOUSE_RIGHT_BUTTON_DOWN, RI_MOUSE_RIGHT_BUTTON_UP), "o de um canhoto");
    }

    /// Ao trocar de janela principal, o antigo saía depois de o novo entrar e levava o registro dele: nenhum clique na barra se repetia.
    /// Só registra que quer ouvir, por um processo que não existe: nenhum clique da pessoa conta.
    #[test]
    fn o_sincronizador_antigo_nao_desliga_o_mouse_do_novo() {
        let start = || {
            let (tx, _) = tokio::sync::mpsc::unbounded_channel();
            Watch::start(u32::MAX, tx, Default::default()).unwrap()
        };
        /// A janela que recebe o mouse deste programa.
        fn listener() -> Option<isize> {
            let (mut all, mut n) = ([RAWINPUTDEVICE::default(); 8], 8);
            // SAFETY: `all` tem o tamanho informado.
            let found = unsafe { GetRegisteredRawInputDevices(Some(all.as_mut_ptr()), &mut n, size_of::<RAWINPUTDEVICE>() as u32) };
            all.iter().take(found as usize).find(|d| (d.usUsagePage, d.usUsage) == (1, 2)).map(|d| d.hwndTarget.0 as isize)
        }
        let ended = |hwnd: isize| {
            let started = Instant::now();
            // SAFETY: só pergunta se a janela ainda existe.
            while unsafe { IsWindow(Some(HWND(hwnd as _))) }.as_bool() {
                assert!(started.elapsed() < Duration::from_secs(5), "o escutador não terminou");
                thread::sleep(Duration::from_millis(2));
            }
        };
        let old = start();
        let first = listener().unwrap();
        let new = start();
        let second = listener().unwrap();
        assert_ne!(first, second);
        drop(old);
        ended(first);
        assert_eq!(listener(), Some(second), "o novo ficou sem o mouse");
        drop(new);
        ended(second);
        assert_eq!(listener(), None, "o mouse continuou sendo ouvido com o sincronizador desligado");
    }

    #[test]
    fn botao_escondido_ou_desligado_nao_e_apertado() {
        for (seen, focusable, wanted, ok) in [
            (true, true, true, true),
            // O navegador o guarda na janela, mas não o mostra, ou o deixou desligado.
            (true, false, true, false),
            (false, true, true, false),
            (false, false, true, false),
            // Na principal ele também não recebia o foco: não quer dizer nada.
            (true, false, false, true),
            (true, true, false, true),
            (false, true, false, false),
            (false, false, false, false),
        ] {
            assert_eq!(can_press(seen, focusable, wanted), ok, "{seen} {focusable} {wanted}");
        }
        let spot = |class: &str, focusable| Spot { focusable, ..Click::on(class).spot };
        assert!(!acts(&spot("BackForwardButton", false)) && !acts(&spot("ReloadButton", false)), "um botão de voltar desligado não volta");
        assert!(acts(&spot("BackForwardButton", true)) && acts(&spot("PageActionView", false)));
    }
}
