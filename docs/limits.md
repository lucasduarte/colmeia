# Known limits

What Colmeia cannot do, does differently, or does only in part. All of it was measured or tested, and is written down so
that nobody finds out the hard way.

## Engines

- **Firefox only through Camoucat**, an open project that adapts Firefox. Mozilla's own build declares itself automated to
  websites and is not accepted. What changes compared to the Chromium engines:
  - its interface is in English, the version is a beta, and it only moves forward when the app does;
  - time zone, language, location and CPU cores are changed inside the browser itself; memory, graphics card, canvas and
    audio cannot be set per profile, and a user agent from another browser is ignored;
  - with **Keep tabs active**, a minimized window stops drawing, although sound, network and timers go on. A window behind
    the others draws normally;
  - Playwright and Puppeteer do not connect to it (`open` returns no `ws`). The rest of the API, the scripts, the recorder,
    the synchronizer and MCP work;
  - some extensions from the Chrome Web Store are refused: the profile opens without them, and the app says so.
- **The light engine shows no window** and loads no extensions. It is for scripts, schedules and profiles in the
  background. Only the cookies go back and forth; the rest of the data stays separate.
- **Changing engines carries only the cookies.** `localStorage` and the rest stay in the previous engine's folder.
- **A new Brave profile downloads about 40 MB by itself**, through the proxy. **Use less proxy data in Brave**, in API and
  settings, avoids that download in profiles with a proxy and is off by default. In exchange, Brave's own blocker lists and
  the security lists that come the same way, such as revoked certificates, are not updated; the app's own ad blocking still
  works. In Chrome, the app already turns off 40 MB of suggestion models. Edge and Firefox download 1.5 MB or less.

## Fingerprint

- **Canvas, audio, WebGL and memory are changed by script** in the Chromium engines, not inside them. That tells the
  profiles apart, but a site dedicated to detecting changes can notice them.
- **No engine declares itself automated to websites**, with or without a window, and the app refuses to open a browser that
  does. That does not make it invisible: without a window, the screen shows up as 800 × 600, and the light engine has no
  plugins and no graphics card, which an attentive site notices. Some ask for confirmation or refuse. A browser of another
  brand that you pointed to, such as Vivaldi or Opera, shows up without a window as Google Chrome, in the version of its
  Chromium.
- **The operating system is the real one.** You can change the user agent, but fonts and other signals still say Windows.
- **With the processor at its limit, a tab that the browser opens by itself can start with the computer's fingerprint**:
  with Ctrl+click, through an extension, or when reopening a closed one, and only if the site answers within a few
  milliseconds. Tabs opened by the app, ordinary links and navigation do not have this. It was measured with every core
  busy, and with the browser at low priority (about 1 tab in 1,600 in Edge). At normal priority and with cores to spare,
  it did not happen in 4,920 tabs. An extension that opens a page each time the browser starts can see the computer's
  fingerprint even without that, because the page is born before the app takes over the tabs.
- **The time zone can still slip for a few milliseconds** in the Chromium engines, when tabs share a process: those opened
  by one another on the same site, or those with the same frames (ads, videos). If the one behind closes or changes site by
  itself, the other sees the computer's time zone until the app puts the profile's back (3 to 15 ms, measured). Closing or
  navigating from the app, or in a tab that has been in front for about two seconds, does not cause it (up to 0.2 ms, which
  can also happen when switching tabs).

## Windows and tabs

- **Keeping tabs active uses the processor.** A hidden game uses as much as it does on screen, in every profile. You can
  limit it to some sites and pause it on battery or when memory is low. The option does not keep the computer from
  sleeping, and everything stops while it sleeps.
- **Eco mode limits what the page draws by itself**, such as games and dashboards. Videos and animations made only with CSS
  keep their own pace, and in Firefox so do games that draw in a worker. The limit is applied by script: a site dedicated
  to detecting changes can notice it. The limit on a single tab lasts only while it is open. Automatic eco mode may ask for
  a reload in pages that were already open when it was turned on.
- **A hidden profile stops drawing**, like a minimized window, unless it is in **Keep active**. The sound goes on; only
  **Hide everything** cuts it. Closed and opened again, it comes back into view.
- **The avatar, name and color appear at the top of the browser window**, next to the minimize and close buttons. It is a
  small plate of the app over the window, which sites do not see and clicks go through. With many tabs only the avatar is
  left; with no room at all, it disappears. You can turn it off in API and settings.
- **To mute tabs, the app loads a small extension**, "Colmeia sound", in the Chromium engines. It appears among the
  browser's extensions only while something is muted, and for a moment when opening a profile with pinned tabs, which come
  back pinned (except in Edge, which does not keep them).
- **In games mode, a second tab of the same profile** reloads, because it gets a window of its own. With the app minimized,
  games stop drawing unless the profile is in **Keep active**.

## Synchronizer

- **It aims at the same element** in each window, even if it is somewhere else on the page. If the other window does not
  have the element, the click goes to the same position.
- Clicks on the browser's own buttons (back, reload, translate), on extensions, on their popups and in the right-click menu
  are repeated too. The button is found by name or, in another language, by its place; if the other window does not have
  it, nothing is clicked there. Copy, cut and paste from the menu stay in the main window only, and the pasted text reaches
  the others.
- Left out: the three-dot menu, the account, the bookmarks and the tab strip. Of the browser's own buttons and menus, a
  Firefox window follows only back, forward and reload. When Firefox is the main window, clicks on its own buttons, menus
  and extensions are not repeated in the others. What you do on the pages is repeated in both cases.
- **Going back or forward with the keyboard** is repeated only when it leads to another address you typed. To take every
  window back, use the browser's buttons or the page's right-click menu.
- A tab opened by a link and closed in the main window closes by itself in the others in about 10 seconds. If it is a
  separate window, such as a login one, it stays, the app says so, and **Match tabs** closes it.

## Automation

- **Schedules need the app open.** Closing the window with the X leaves it in the tray, with everything working; to end it,
  use **Quit** on the icon next to the clock. You can turn that off in API and settings.
- **Check the recorded selectors** before running on many profiles: sites that change the names of their elements on each
  visit need adjusting.
- **Components with a closed DOM of their own are left out** of scripts and the recorder. Frames (`iframe`), even from other
  sites, and open components work. In Firefox, a click can miss inside a frame from another site that the page shows
  smaller or larger than its real size.
- **In Firefox, "Run JavaScript" opens only one tab by itself.** From the second `window.open` on, the browser blocks it
  until something on the page is clicked. Use "Open tab" or click the link instead.
- **"Ask the AI" works only with Claude Code**, version 2.1.295 or later. It was tested with the real program, version
  2.1.301, talking to a stand-in for Anthropic's service, and not with a real subscription, so how well each model does a
  task was not measured.
- **Anthropic's terms do not say clearly whether another program may start Claude Code by itself with a subscription.** They
  describe that use for scripts, and also restrict what other products can do with a plan. Heavy or scheduled use on many
  profiles is at your own risk; check the terms of your plan first.
- **The AI reads the text of the page itself, not the text inside frames.** In the frames of allowed sites it sees only the
  buttons, links and fields.
- **The AI does not solve captchas or human checks.** It is told to stop and say so, and the step fails.
- **Inside the allowed sites, the AI can click anything**, with whatever accounts are logged in, and dialogs such as "Are you
  sure?" are accepted. It is told not to buy, send or delete unless you asked for it, but that is an instruction, not a
  lock.

## Proxies and data usage

- **WireGuard carries only TCP**, which is what pages use. One `[Peer]` per configuration. Profiles with the same
  configuration share the same tunnel.
- **Usage is measured only with a proxy or WireGuard.** The other profiles leave through the computer's connection, with the
  Windows proxy if there is one.
- **The addresses that never use a proxy see your real IP**, in every profile. That goes for what a site loads from those
  addresses, not for what they fetch from others. The list is on the Proxies page and changes at once, even with profiles
  open.
- **An extension that can change the proxy** does not go by itself into profiles with a proxy: only into the ones you choose
  one by one.

## Backup

- A backup made with profiles open carries the logins, but says in which ones a file in use may have been left out.
- Automatic backups carry the computer's name in the file name, and each computer deletes only its own.
- Downloaded engines do not go into the file: they are downloaded again. Spreadsheets and downloads kept outside the app's
  folder are left out too.
- Backups made before the version with sets and the light engine do not have the settings, the engines, the usage or the
  results. They restore the rest; make a new one.
- **Local profiles come only from older versions.** The app does not read the browsers installed on the computer. A copy
  brought in by an older version still opens, always in the browser it came from, without syncing, and stays out of the
  backup.
