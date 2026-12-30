// Roda na janela do Firefox, e não nas páginas, que não têm como percebê-lo. Conta ao app o que o
// protocolo não informa e faz o que ele não oferece. Os erros são códigos: quem os escreve para a pessoa é o app.
async (send, profile) => {
  if (window.colmeia) return;
  const { NavigableManager } = ChromeUtils.importESModule('chrome://remote/content/shared/NavigableManager.sys.mjs');
  const find = (id) => {
    const b = NavigableManager.getBrowserById(id);
    if (!b) throw new Error('tab-closed');
    return b;
  };
  const tell = (t, b, extra) => {
    const id = b && NavigableManager.getIdForBrowser(b);
    if (id) send(JSON.stringify({ t, id, ...extra }));
  };
  /** Avisos abertos pela página da aba. */
  const asking = (b) => (b.tabDialogBox?.getContentDialogManager()._dialogs ?? []).map((d) => d._frame.contentWindow);
  const bytes = (s) => unescape(encodeURIComponent(s));
  const text = (s) => { try { return decodeURIComponent(escape(s)); } catch { return s; } };

  /** Os que o Firefox guarda por site de terceiros ficam de fora: em outro navegador eles tomariam o lugar dos principais. */
  const ours = () => Services.cookies.cookies.filter(({ isPartitioned, originAttributes: o }) => (!o.partitionKey || isPartitioned) && !o.userContextId && !o.privateBrowsingId);

  const isKept = (b) => Object.hasOwn(b, 'docShellIsActive');
  const keep = (b, on) => {
    const { gBrowser } = b.ownerDocument.defaultView;
    // A troca de abas espera que a aba que saiu pare de desenhar, menos as desta lista.
    const spared = gBrowser._printPreviewBrowsers;
    if (on) {
      // Ninguém tira da lista a aba que fechou nem a que foi descarregada. Sem página, uma delas faria a troca falhar, e a de antes
      // continuaria na tela.
      if (!Object.hasOwn(spared, Symbol.iterator)) {
        spared[Symbol.iterator] = function* () {
          for (const x of this.values()) {
            const tab = gBrowser.getTabForBrowser(x);
            if (tab?.linkedPanel) yield x;
            else if (!tab) this.delete(x);
          }
        };
      }
      spared.add(b);
      gBrowser._switcher?.activateBrowserForPrintPreview(b);
      Object.defineProperty(b, 'docShellIsActive', {
        configurable: true,
        get: () => true,
        set() {
          if (!b.browsingContext) return;
          b.browsingContext.isActive = true;
          // Nas páginas internas, uma propriedade chama a outra sem parar.
          if (b.isRemoteBrowser) b.renderLayers = true;
        },
      });
      b.docShellIsActive = true;
    } else if (isKept(b)) {
      delete b.docShellIsActive;
      spared.delete(b);
      b.docShellIsActive = gBrowser.shouldActivateDocShell(b);
    }
  };

  window.colmeia = {
    /** O comando do protocolo tomaria a tela da pessoa e esperaria a aba anterior parar, o que uma aba ativa não faz. */
    open(url, background) {
      const all = [Services.wm.getMostRecentBrowserWindow(), ...Services.wm.getEnumerator('navigator:browser')];
      // Pop-ups não têm onde mostrar abas.
      const win = all.find((w) => w.toolbar.visible) ?? window;
      if (win.colmeia) win.colmeia.opening = true;
      try {
        const tab = win.gBrowser.addTab(url, { triggeringPrincipal: Services.scriptSecurityManager.getSystemPrincipal() });
        if (!background) win.gBrowser.selectedTab = tab;
        return NavigableManager.getIdForBrowser(tab.linkedBrowser);
      } finally {
        if (win.colmeia) win.colmeia.opening = false;
      }
    },
    show(id) {
      const b = find(id);
      const { gBrowser } = b.ownerDocument.defaultView;
      gBrowser.selectedTab = gBrowser.getTabForBrowser(b);
    },
    /** A janela do Windows em que a aba está. */
    handle(id) {
      const win = find(id).ownerDocument.defaultView;
      return win.docShell.treeOwner.QueryInterface(Ci.nsIInterfaceRequestor).getInterface(Ci.nsIBaseWindow).nativeHandle;
    },
    /** Uma página que pede a tela inteira fica só com o lugar dela na janela. */
    confine(on) {
      Services.prefs.setBoolPref('full-screen-api.ignore-widgets', on);
    },
    /** Com `on`, silencia a aba ou devolve o som. Diz como ela está. */
    mute(id, on) {
      const b = find(id);
      if (on !== null && b.audioMuted !== on) b.ownerDocument.defaultView.gBrowser.getTabForBrowser(b).toggleMuteAudio();
      return b.audioMuted;
    },
    /** Onde a página fica dentro da janela, em pixels da tela. */
    page(id) {
      const b = find(id), dpr = b.ownerDocument.defaultView.devicePixelRatio, r = b.getBoundingClientRect();
      return { x: r.x * dpr, y: r.y * dpr, w: r.width * dpr, h: r.height * dpr };
    },
    /** Dá uma janela própria à aba, sem recarregar a página. */
    detach(id) {
      const b = find(id);
      const { gBrowser } = b.ownerDocument.defaultView;
      if (gBrowser.tabs.length > 1) gBrowser.replaceTabWithWindow(gBrowser.getTabForBrowser(b));
    },
    front(id) {
      find(id).ownerDocument.defaultView.focus();
    },
    /** A aba segue ativa atrás das outras ou com a janela minimizada, sem que a página receba aviso. */
    awake(id, on) {
      const b = find(id);
      const win = b.ownerDocument.defaultView;
      keep(b, on);
      if (!on || win.gBrowser.selectedBrowser !== b) return;
      if (!Services.focus.activeWindow) Services.focus.activeWindow = win;
      // A barra de endereço começa com o cursor. Só quem já digitou algo nela não pode perdê-lo.
      if (win.gBrowser.userTypedValue === null) b.focus();
    },
    answer(id, accept) {
      const { ui } = asking(find(id)).at(-1)?.Dialog ?? {};
      if (!ui) throw new Error('no-dialog');
      ui[accept || ui.button1.hidden ? 'button0' : 'button1'].click();
    },
    clearCookies() {
      for (const c of ours()) Services.cookies.remove(c.host, c.name, c.path, c.originAttributes);
    },
    cookies() {
      return JSON.stringify(ours().map((c) => {
        const site = c.isPartitioned && /^\((\w+),([^,)]+)/.exec(c.originAttributes.partitionKey);
        return {
          name: text(c.name), value: text(c.value), domain: c.host, path: c.path, expires: c.isSession ? -1 : Math.round(c.expiry / 1000),
          size: c.name.length + c.value.length, httpOnly: c.isHttpOnly, secure: c.isSecure, session: c.isSession,
          sameSite: { [Ci.nsICookie.SAMESITE_STRICT]: 'Strict', [Ci.nsICookie.SAMESITE_LAX]: 'Lax', [Ci.nsICookie.SAMESITE_NONE]: 'None' }[c.sameSite],
          partitionKey: site ? { topLevelSite: `${site[1]}://${site[2]}`, hasCrossSiteAncestor: false } : undefined,
        };
      }));
    },
    setCookies(list) {
      for (const c of list) {
        const site = c.partitionKey?.topLevelSite;
        const sameSite = { Strict: Ci.nsICookie.SAMESITE_STRICT, Lax: Ci.nsICookie.SAMESITE_LAX, None: Ci.nsICookie.SAMESITE_NONE }[c.sameSite] ?? Ci.nsICookie.SAMESITE_UNSET;
        const r = Services.cookies.add(
          c.domain ?? new URL(c.url).hostname, c.path, bytes(c.name), bytes(c.value), c.secure, c.httpOnly, c.expires == null,
          Services.cookies.maybeCapExpiry(c.expires == null ? Date.now() + 864e5 : Math.round(c.expires * 1000)),
          site ? { partitionKey: ChromeUtils.getPartitionKeyFromURL(site, '', false) } : {}, sameSite,
          c.secure ? Ci.nsICookie.SCHEME_HTTPS : Ci.nsICookie.SCHEME_HTTP, !!site,
        );
        if (r.result !== Ci.nsICookieValidation.eOK) throw new Error(`cookie-refused: ${c.name} (${r.errorString})`);
      }
    },
  };

  await window.delayedStartupPromise;
  const { gBrowser } = window;
  const front = () => tell('front', gBrowser.selectedBrowser);
  gBrowser.tabContainer.addEventListener('TabSelect', front);
  window.addEventListener('activate', front);
  const hidden = ChromeUtils.importESModule('resource://gre/modules/PrivateBrowsingUtils.sys.mjs').PrivateBrowsingUtils.isWindowPrivate(window);
  const title = (b) => tell('title', b, { title: b.contentTitle, private: hidden });
  gBrowser.tabContainer.addEventListener('TabAttrModified', (e) => { if (e.detail.changed.includes('label')) title(e.target.linkedBrowser); });
  gBrowser.addTabsProgressListener({
    // Uma página que o Firefox guardou na memória volta sem que o protocolo avise. A espera deixa o aviso dele chegar primeiro.
    onLocationChange(b, progress) {
      if (progress.isTopLevel) setTimeout(() => { if (b.currentURI) tell('url', b, { url: b.currentURI.spec }); }, 150);
    },
    onStateChange(b, progress, request, flags) {
      const { STATE_STOP, STATE_IS_NETWORK } = Ci.nsIWebProgressListener;
      if (!progress.isTopLevel || !(flags & STATE_STOP) || !(flags & STATE_IS_NETWORK)) return;
      // Um carregamento interrompido por outro também para; só conta se nada começou em seguida.
      setTimeout(() => { if (!b.webProgress?.isLoadingDocument) tell('idle', b); }, 50);
    },
  });
  // Avisos seguidos ganham uma caixa para impedir os próximos, e desses o protocolo não fala.
  const asked = (dialog) => {
    const { promptType, text } = dialog.Dialog?.args ?? {};
    const b = /Check$/.test(promptType) && gBrowser.browsers.find((b) => asking(b).includes(dialog));
    if (b) tell('dialog', b, { type: promptType.slice(0, -5), message: text });
  };
  Services.obs.addObserver(asked, 'common-dialog-loaded');
  window.addEventListener('unload', () => Services.obs.removeObserver(asked, 'common-dialog-loaded'));
  // Endereço digitado ou favorito: quem pede é a janela. Num link, quem pede é a página.
  const watch = (b) => {
    for (const name of ['loadURI', 'fixupAndLoadURIString']) {
      const real = b[name];
      b[name] = (uri, options) => {
        if (!window.colmeia.opening && options?.triggeringPrincipal?.isSystemPrincipal && !/^about:/.test(uri?.spec ?? uri)) tell('asked', b);
        return real.call(b, uri, options);
      };
    }
  };
  gBrowser.browsers.forEach(watch);
  // Ao mudar de janela, a página troca de <browser> com a aba que a recebe, e o que valia para ela tem de ir junto. A janela nova
  // ainda não tem este agente, e por isso cada uma cuida dos dois lados.
  const were = new WeakMap();
  const sides = ({ originalTarget: b, detail: other }) => [[b, other], [other, b]];
  window.addEventListener('SwapDocShells', (e) => { for (const [b] of sides(e)) were.set(b, isKept(b)); }, true);
  window.addEventListener('EndSwapDocShells', (e) => {
    for (const [b, other] of sides(e)) if (isKept(b) !== !!were.get(other)) keep(b, !isKept(b));
  }, true);
  // Para o app, a aba descarregada fechou, e outra nasce quando ela volta: a que ele não quer mais ativa voltaria ativa.
  gBrowser.tabContainer.addEventListener('TabBrowserDiscarded', (e) => keep(e.target.linkedBrowser, false));
  gBrowser.tabContainer.addEventListener('TabOpen', (e) => watch(e.target.linkedBrowser));
  // A barra de endereço ficaria listrada, como a de um navegador em teste.
  gRemoteControl.updateVisualCue = () => {};
  document.documentElement.removeAttribute('remotecontrol');
  // O nome do perfil aparece na barra de tarefas e ao trocar de janela.
  document.documentElement.setAttribute('titlepreface', `${profile} — `);
  gBrowser.updateTitlebar();
  for (const b of gBrowser.browsers) title(b);
  front();
}
