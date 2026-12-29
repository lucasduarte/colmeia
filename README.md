<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/logo-dark.png">
    <img src="docs/brand/logo.png" alt="Colmeia: browser automation and management" width="380">
  </picture>
</p>

<p align="center">
  <b>Many separate browsers in one Windows app.</b><br>
  Each profile has its own logins, proxy, extensions and fingerprint. Open them side by side, control them together, automate them.
</p>

<p align="center">
  <a href="#what-it-does">Features</a> ·
  <a href="#install">Install</a> ·
  <a href="#first-steps">First steps</a> ·
  <a href="#automation">Automation</a> ·
  <a href="#data-and-security">Security</a> ·
  <a href="#documentation">Documentation</a>
</p>

https://github.com/user-attachments/assets/236a01c1-0947-49ce-8d0d-f480b65dd23d

<p align="center"><sub>Full tour: 8 min 33 s, English captions, no sound. <a href="docs/media/colmeia-demo.mp4?raw=true">Download it in higher quality</a> (22 MB).</sub></p>

<details>
<summary><b>Chapters</b></summary>

| Time | Chapter | What it shows |
| --- | --- | --- |
| 0:03 | Profiles | Create, organize and find them |
| 1:13 | Inside a profile | Startup, identity, account and location |
| 2:07 | Proxies | One address for each profile |
| 2:52 | Opening and arranging | Everything on screen, in its place |
| 3:28 | Windows | See and command all of them from one page |
| 4:23 | Extensions | Install once, choose who gets it |
| 4:38 | Synchronizer | Do it once, repeat it everywhere |
| 5:08 | Automation | Record, run, collect and schedule |
| 6:51 | Games | Play inside the app |
| 7:05 | Data usage | Where your proxy data goes |
| 7:16 | Engines | Which browser each profile uses |
| 7:25 | Backup | Everything in one encrypted file |
| 7:53 | Settings | Languages, shortcuts, API and assistants |
| 8:19 | Quick search | Everything a few keys away |

</details>

Colmeia ("beehive" in Portuguese) is a desktop app written in Rust with Tauri 2 and React. It uses the browsers you
already have, or downloads others, and runs each profile in a data folder of its own. There is no account, no server, no
profile limit and no subscription: everything stays on your computer.

The shop, people, proxies, addresses and games in the video and in the pictures are made up.

## What it does

<table>
  <tr>
    <td width="50%"><img src="docs/media/profiles.webp" alt="The profile list, with groups, status, tags and engines"><br><b>Profiles you can tell apart.</b> A color and an avatar for each one, groups, status, tags, notes and reminders.</td>
    <td width="50%"><img src="docs/media/grid.webp" alt="Four browser windows in a grid, each with its name plate"><br><b>Everything open at once.</b> Grid, cascade or stack, with the profile's name on every window.</td>
  </tr>
  <tr>
    <td><img src="docs/media/sync.webp" alt="The synchronizer repeating the same action in four windows"><br><b>Do it once, repeat it everywhere.</b> Clicks, typing, scrolling, tabs and even extensions.</td>
    <td><img src="docs/media/script.webp" alt="The script editor, with recorded steps and pauses"><br><b>Record it, then run it.</b> What you do in one profile becomes a script for all of them.</td>
  </tr>
  <tr>
    <td><img src="docs/media/check.webp" alt="The same page opened in two profiles, showing two different places and computers"><br><b>Two profiles, two places.</b> Time zone, language and location follow the proxy.</td>
    <td><img src="docs/media/games.webp" alt="Three games inside the app, one large and two stacked beside it"><br><b>Games inside the app.</b> Only the game, without the browser's bars, split the way you like.</td>
  </tr>
</table>

| Area | Features |
| --- | --- |
| **Engines** | Finds Chrome, Edge, Brave and Chromium; downloads Firefox (Camoucat), versions of Chrome for Testing and a light engine, with no window, for background tasks; accepts any other Chromium-based program |
| **Profiles** | Created one by one, in bulk or from a spreadsheet; groups, status, tags, favorites and filters; each one starts with a color no other has and a generated avatar, and you can change both; reminders; account with password and two-factor code; password per profile; disposable profiles; sets, which open several profiles with one click, each window in its place; trash; cookies in JSON, Netscape and `name=value` |
| **Opening** | Brings back the last tabs; its own downloads folder; muted, without images or without a window; extra browser options; ad blocking |
| **Proxies** | HTTP and SOCKS5 with a password, and WireGuard; paste a list, test it and share it among profiles; addresses that never use a proxy; IP change link; a warning when the country changes; data usage by profile, site and day |
| **Fingerprint** | Time zone, language and location from the proxy or set by hand; WebRTC; CPU, memory, WebGL, canvas, audio and user agent; random fingerprint for one profile or many, when you create them or later |
| **Windows** | Grid, cascade and stack on one or more monitors; open an address in all of them; synchronize mouse, keyboard and tabs, with pause and delay; type a different text in each window; thumbnails by group, or every tab side by side inside the app; unread counters; keep tabs active while off screen; eco mode, which limits the frames per second by profile or by tab, by hand or automatically; hide one profile, some or all, from the screen and from the taskbar |
| **Games** | The tabs you choose show up inside the app, without the browser's bars, with six ways to split the screen |
| **Sound** | Mute a profile or a tab, or leave a single tab with sound |
| **Extensions** | Chrome Web Store, Firefox's store, `.crx`, `.xpi`, `.zip` or a folder; for every profile or only the ones you choose |
| **Automation** | Script recorder and eight ready-made scripts; a step that hands a task to Claude Code, on the sites you allow; pauses between steps; loops, conditions, input and output spreadsheets, and two-factor codes; schedules; local HTTP API for Playwright, Puppeteer and Selenium; AI assistants from the console or through MCP |
| **Everyday use** | Quick search (Ctrl+K); pages on Ctrl+1 to Ctrl+0; shortcuts that work while a profile's window is in front, and one that hides everything from any program while a profile is open; tray icon; default browser, choosing the profile for each link; light and dark themes |
| **Languages** | The app and its installer speak English, Portuguese, Spanish, French, German, Russian and Chinese. The language that websites see is another setting, one per profile |
| **Backup** | One encrypted file with the entire app, made by hand or every day. In an empty app, everything comes back as it was; in an app already in use, it adds or replaces |

## Install

Download the installer from the [latest release](https://github.com/lucasduarte/colmeia/releases/latest) and run it.
Colmeia runs on Windows 10 and 11, 64-bit, and installs for your Windows user only, without administrator rights. It needs
[WebView2](https://developer.microsoft.com/microsoft-edge/webview2/), which Windows 11 already has and the installer
downloads if it is missing.

The installer is not signed, so Windows SmartScreen may warn you. If you downloaded it from the release page above, click
**More info** and then **Run anyway**; that page also has the file's SHA-256, to check it first. Updates are manual, and
the app does not tell you about new versions: run the new installer over the old one. Uninstalling removes the program and
keeps your data.

### Build it yourself

You need:

- [Rust](https://rustup.rs) with the MSVC toolchain
- [Node.js](https://nodejs.org) 20.19 or newer in the 20 line, or 22.12 and up

```powershell
git clone https://github.com/lucasduarte/colmeia.git
cd colmeia
npm install
npm run build
```

The installer comes out in `target/release/bundle/nsis`.

To work on the code, with the interface reloading as you save:

```powershell
npm run dev
```

## First steps

1. **Create a profile.** In **Profiles**, click **New profile**, give it a name and pick the engine. The color, the avatar
   and the fingerprint come ready. To choose the fingerprint yourself, use the **Location** and **Fingerprint** tabs.
2. **Give it a proxy, if you use one.** In **Proxies**, paste your provider's list. The app tests each one and shows its
   country. Then choose the proxy in the profile, or select several profiles and use **More… > Proxies…**.
3. **Open it** and log in as usual. The next time, the tabs and logins are still there.
4. **Open several together.** Select them and click **Open in a grid**. The **Windows** page arranges them, sends them all
   to the same address and turns on **Sync**.
5. **Make a backup.** In **Backup**, choose a password once and turn on the daily copy. Pick a folder synced by Google
   Drive, OneDrive or Dropbox to have a copy off the computer.

## Automation

Three ways, from no code to all code:

- **Scripts.** Click **Record** in **Automation**, use the browser, and what you do becomes steps you can edit. Scripts
  have loops, conditions, variables and spreadsheets, run in many profiles at once, with or without a window, and can be
  scheduled. A step can also [hand a task to Claude Code](docs/scripts.md#asking-the-ai) and save its answer. See the
  [scripts guide](docs/scripts.md).
- **Local API.** Create, open and close profiles from your own programs, and connect Playwright or Puppeteer to them:

  ```js
  const { ws } = await fetch(`${api}/profiles/${id}/open`, { method: 'POST', headers }).then((r) => r.json());
  const browser = await chromium.connectOverCDP(ws);
  ```

- **AI assistants.** Claude, and others that speak MCP, can list profiles, open pages and run scripts, at the access level
  you choose. It starts at **View only**.

Both are described in [Local API and AI assistants](docs/api.md), and both are off until you turn them on.

## Data and security

- **Your data stays with you.** Everything is in `%USERPROFILE%\Colmeia`. No account, no server, no telemetry. The exception
  is AI, if you use it: the pages it reads go to the assistant's service ([what goes](docs/security.md#what-goes-to-the-ai)).
- **Nothing from your own browsers enters the profiles.** The app uses only the program, with a separate data folder.
- **Secrets are encrypted** for your Windows user (DPAPI). A profile can have its own password, which encrypts its data on
  disk when it closes (AES-256-GCM, Argon2id). The backup is encrypted the same way, with a password of its own.
- **A proxy that fails does not leak.** The profile does not open, or its connections stop, instead of using your real IP.

The details, with what is *not* protected, are in [Data and security](docs/security.md).

## Known limits

No app of this kind is invisible, and this one does not claim to be. The main limits:

- In the Chromium engines, canvas, audio, WebGL and memory are changed by script. A site dedicated to detecting that can
  notice it.
- The operating system is always the real one: fonts and other signals say Windows.
- Changing engines carries the cookies, and with them most logins, but not the rest of the site data.
- Firefox runs through Camoucat, a beta version, and Playwright and Puppeteer do not connect to it.
- Schedules run only while the app is open. It can stay in the tray.

The full list, with measurements, is in [Known limits](docs/limits.md).

Use Colmeia with accounts that are yours or that you are allowed to manage, and follow the rules of each site.

## Documentation

| Document | What is in it |
| --- | --- |
| [Scripts](docs/scripts.md) | Steps, selectors, variables, spreadsheets and schedules |
| [Local API and AI assistants](docs/api.md) | Every call, Playwright and Puppeteer, MCP and the console |
| [Data and security](docs/security.md) | Where the data is, what is encrypted, how leaks are prevented |
| [Known limits](docs/limits.md) | What does not work, or works differently |
| [Comparison with AdsPower](docs/comparison-adspower.md) | Feature by feature, with sources |
| [Comparison with 17 other apps](docs/comparison-other-apps.md) | Which ideas came from where |
| [Brand](docs/brand) | Logo for light and dark backgrounds, and the icon |

## The code

| Folder | Contents |
| --- | --- |
| `crates/core` | All the logic: engines, profiles, proxies, fingerprint, windows, synchronizer, scripts, API, MCP and backup. It does not depend on the interface |
| `crates/textos` | The `t!` macro, which translates the core's messages |
| `src-tauri` | The window, the tray, the installer and the commands that connect the interface to the core |
| `ui` | The interface, in React and TypeScript |

**The code speaks Portuguese.** Comments are in Brazilian Portuguese, and so are the texts, which go inside `t(…)`,
`rich(…)` and `plural(…)` in the interface, and `t!`, `k!`, `bail!` and `ensure!` in the core. The sentence itself is
the key for the other six languages, in `ui/src/lang` for the interface and in `crates/core/lang` for the core. If you
change a sentence, change its key in the six dictionaries of that half too; the tests point out anything missing or
left over.

### Tests

```powershell
npm test
```

It runs the interface tests, the type check and the core tests in a little over a minute, without opening a browser. Run it
before every change you send. The interface tests need Node 22.18 or newer.

**Every bug fixed gets a test.** Write the test first, at the cheapest level that catches the bug, and see it fail. Then
fix the bug and see it pass. A comment in the test says what used to go wrong, so nobody removes it by mistake.

There are also tests with real browsers, which open windows and need Chrome, Edge and Brave installed. Those for Firefox use
the `camoucat.exe` that `CAMOUCAT` points to, `MOTOR=firefox` repeats in it the ones that work in any engine, and those for
the light engine use the `chrome-headless-shell.exe` that `LEVE` points to. Without these variables, the tests for these two
engines fail:

```powershell
cargo test -p colmeia-core --test real --test recursos --test roteiros -- --ignored --test-threads=1
```

A last group visits real websites. It needs the internet and can fail when a site changes. Run it only now and then:

```powershell
cargo test -p colmeia-core --test sites -- --ignored --test-threads=1
```

## Credits

- [Tauri](https://tauri.app), [React](https://react.dev) and [Lucide](https://lucide.dev) icons. The installer's texts are
  adapted from Tauri's own.
- [Camoucat](https://github.com/daijro/camoucat), the open project that adapts Firefox, downloaded only if you ask for it.
- [HaGeZi's DNS blocklists](https://github.com/hagezi/dns-blocklists) (GPL-3.0), downloaded only when you click **Download
  list**, and kept up to date after that.

Colmeia is not affiliated with Google, Microsoft, Brave, Mozilla, AdsPower or any other company mentioned here.

## License

This repository does not have a license yet. Until one is added, the code is here to be read, and all rights are reserved.
