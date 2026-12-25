# Colmeia and 17 other apps: the ideas worth having

Research done on December 21, 2026 across 17 apps, almost all of it on their official sites and manuals. It
complements the [comparison with AdsPower](comparison-adspower.md): what was already noted there only appears
here when the research changed its priority. Items marked ✔ were built after the research.

The features are the ones the makers themselves describe; no app was installed or tested. Effort is an
estimate.

## New ideas that work without a server

### Everyday use

| Feature | Who has it | In Colmeia today | Effort |
| --- | --- | --- | --- |
| **Profile status** with a name and color (active, warming up, blocked), tags, favorites, and filters in the list | Donut, Dolphin, Octo, Multilogin | ✔ All of it, with filters and in bulk | Small |
| **Paste by typing:** the copied text goes in key by key, from a shortcut or menu | Dolphin, Incogniton, Octo | ✔ Ctrl+Alt+V, configurable | Small |
| **Disposable profile:** deletes everything when it closes | Donut, Octo | ✔ Deletes the data or the entire profile when it closes | Small |
| **Unread counter** per app | Wavebox | ✔ From the number in the tab titles | Small |
| **Separate downloads per profile** | CloakBrowser Manager | ✔ One folder per profile, or the one you choose | Small |
| **Launch options per profile**, such as opening muted | Octo, CloakBrowser Manager | ✔ Muted, no images, no window, and extra options | Small |
| **Reminders per profile**, with a date and a notification | Octo | ✔ With repeat and snooze | Small |
| **Quick search for actions (Ctrl+K)** and shortcuts | Donut, Octo | ✔ | Small |
| **Default browser:** when you click a link in another program, choose which profile opens it | Donut | ✔ Asks for the profile or follows the site's rule | Medium |
| **Password per profile**, with the data encrypted on disk | Donut, Octo | ✔ Encrypts the data when the profile closes | Medium |

### Automation

| Feature | Who has it | In Colmeia today | Effort |
| --- | --- | --- | --- |
| **Record actions and generate the script**, editable afterwards | Hidemyacc, Donut | ✔ Also inside an `iframe` | Medium |
| **Ready-made scripts** to copy and adapt | Nstbrowser, BitBrowser | ✔ Eight of them | Small |
| **MCP server:** Claude, Cursor, and others control the app | Dolphin, GoLogin, MoreLogin, MultiZen, Donut | ✔ 19 tools, three access levels | Medium |
| **Ask for the task in plain text** and have the AI carry it out | GoLogin, MoreLogin | ✔ Through MCP or the console, with the assistant you already use, or as a step of a script, with Claude Code | Comes with MCP |
| **Call an address when a profile opens** | Donut | ✔ And when it closes | Small |

MCP was fifth in the previous order. It moved up because it appears in at least five of the apps reviewed.
Dolphin brings a good security idea: three access levels (read only, read and change, everything), and
deleting requires a separate permission, off by default.

### Windows and active tabs

| Feature | Who has it | In Colmeia today | Effort |
| --- | --- | --- | --- |
| **Pause the synchronizer**, take a profile out and put it back without starting over; a notice when one falls out of step | Donut | ✔ And matches the tabs | Small |
| **Rules by address** for what sleeps and what stays active | Wavebox | ✔ | Small |
| **Automatic power saving** when memory or battery is low | Wavebox | ✔ Battery and memory, configurable | Small |

### Network

| Feature | Who has it | In Colmeia today | Effort |
| --- | --- | --- | --- |
| **Data usage per profile and per site**, live and in the history | Donut | ✔ With a proxy or WireGuard | Small |
| **Don't load images** (or only skip those above a size limit) to save paid proxy data | Octo | ✔ All images; no size limit option | Small |
| **Blocklists** for ads and trackers, with exceptions | Donut | ✔ Three levels, your own list, and exceptions | Medium |
| **VPN per profile** (WireGuard and others) | Donut, Octo | ✔ WireGuard, without installing anything in Windows | Large |

Blocking also applies to profiles without a proxy; data usage measurement does not.

## What we don't recommend

- **Automatically importing profiles from Chrome, Edge, or another app on the computer** (Donut, Dolphin,
  Hidemyacc). It goes against the rule that nothing from the machine enters the profiles.
- **Cloud phones, cloud browsers, teams, and syncing** (Multilogin, GoLogin, MoreLogin, Incogniton). They
  require a server and a monthly fee.
- **Proxy store** (Octo, Incogniton, Hidemyacc). That is reselling, not a feature.

## The most similar one: Donut Browser

It is also built in Rust with Tauri 2 and React, and it is open source. It is the best reference to follow.

- Its license is AGPL-3.0. The ideas can be used; copying the code would require distributing Colmeia under
  the same license.
- Its engine is Wayfern, a Chromium build of its own, closed source.
- These are paid there: the synchronizer, opening profiles through the API, MCP, and recorded and scheduled
  scripts. In Colmeia, the synchronizer, the API, MCP, and recorded and scheduled scripts work without a plan.

## Where Colmeia is already ahead

- **Trash with no time limit.** In Dolphin it is 48 hours; in Donut, 30 days.
- **Taking profiles to another computer.** Octo charges per export and leaves the extensions out. Here, the
  backup of the selected profiles comes out as one encrypted file, at no cost.
- **Live thumbnails of all open profiles** and **tabs kept active in the background.** Neither was found in
  the pages read.

## Suggested order

This combines this research with what was left from the comparison with AdsPower. **All done.** Firefox is a
178 MB download and takes up 400 MB: the app leaves out the fonts from the official package, which takes up
1.75 GB installed.

1. **Everyday package:** status, tags, and favorites with filters; paste by typing; disposable profile;
   downloads per profile; opening muted; unread counter.
2. **Script recorder**, with some ready-made scripts.
3. **Full API and local MCP**, with the three access levels.
4. **Synchronizer:** text per window, delays, shortcuts, pausing, and taking a profile out.
5. **Create profiles from a spreadsheet.**
6. **Proxy savings:** data usage, images, and blocklists.
7. **Larger projects:** password per profile, WireGuard, and Firefox through Camoucat (formerly Camoufox).

## Sources and limits

Official pages read on December 21, 2026:

- Donut Browser: [code](https://github.com/donutbrowser/donutbrowser),
  [manual](https://donutbrowser.com/docs), [profiles](https://donutbrowser.com/docs/profiles),
  [private profiles](https://donutbrowser.com/docs/private-profiles),
  [scripts](https://donutbrowser.com/docs/agent), [synchronizer](https://donutbrowser.com/docs/synchronizer),
  [proxies](https://donutbrowser.com/docs/proxies), [MCP](https://donutbrowser.com/docs/mcp)
- Octo Browser: [profile settings](https://docs.octobrowser.net/en/profiles/browser-profile-settings/),
  [editing and reminders](https://docs.octobrowser.net/en/profiles/edit-profiles/),
  [list](https://docs.octobrowser.net/en/profiles/profiles-page/),
  [shortcuts](https://docs.octobrowser.net/en/profiles/hot-keys/),
  [export](https://docs.octobrowser.net/en/profiles/export-import-octo-browser-profile/),
  [one-time profile](https://docs.octobrowser.net/en/api/one-time-profile/),
  [version 2.9](https://blog.octobrowser.net/octo-browser-2-9-reducing-traffic-usage)
- Dolphin{anty}: [site](https://dolphin-anty.com/),
  [pasting and cookie robot](https://dolphin-anty.com/blog/en/smart-paste-and-cookie-robot-in-dolphin-anty/),
  [statuses and tags](https://docs.dolphin-anty.com/en/working-with-profiles/creating-statuses-tags-notes-in-dolphin-anty.md),
  [MCP](https://docs.dolphin-anty.com/en/api/dolphin-mcp.md)
- Multilogin: [release notes](https://multilogin.com/release-notes/),
  [new interface](https://multilogin.com/blog/multilogin-x-redesign-antidetect-browser-update/)
- GoLogin: [features](https://gologin.com/features/), [assistant](https://gologin.com/assistant-ai/),
  [MCP](https://gologin.com/mcp/)
- MoreLogin: [site](https://www.morelogin.com/), [AI automation](https://www.morelogin.com/ai-automation)
- Incogniton: [features](https://incogniton.com/features/),
  [paste by typing](https://incogniton.com/features/paste-as-human-typing/)
- Hidemyacc: [manual](https://docs.hidemyacc.com/),
  [recording](https://docs.hidemyacc.com/6.4.-record-real-action.md)
- Nstbrowser: [ready-made scripts](https://docs.nstbrowser.io/guide/rpa/marketplace.html)
- BitBrowser: [RPA](https://www.bitbrowser.net/rpa)
- CloakBrowser Manager: [code](https://github.com/CloakHQ/CloakBrowser-Manager)
- MultiZen: [code](https://github.com/multizenteam/multizen-browser)
- Wavebox: [features](https://wavebox.io/features/), [sleeping tabs](https://hub.wavebox.io/sleep-performance/)

Also consulted, without adding anything to the list: Undetectable (the features page did not open and the
home page came back cut off), Kameleo (aimed at developers), Ghost Browser (several accounts in tabs of the
same window, a different model), and ShardBrowser (only a copy on SourceForge).
The full manuals of MoreLogin, BitBrowser, and GoLogin were not read; they may have features that do not
appear here.
