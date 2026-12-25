# Colmeia and AdsPower: what is missing and what to improve

Comparison made on December 21, 2026, using AdsPower's public documentation. Pages read: synchronizer,
single and bulk profile creation, templates, trash, cache, cookie robot, proxies, extensions, members,
logs, global settings, RPA, and part of the local API. The RPA guides on keyboard actions and page
actions, the marketplace, the cloud browser, and most of the individual API pages were not opened.
Anything done after the comparison is marked with ✔.

## Gaps, by priority

### 1. Biggest gain for people who already use the app

| Feature in AdsPower | In Colmeia today | Effort |
| --- | --- | --- |
| **RPA with logic:** repeat (times, elements, data, while), if/else, stop or skip on error, timeout, call another process | ✔ All of that, plus "Exit the loop" and "Skip to the next iteration" | Done |
| **RPA with data:** read Excel and TXT per profile, save to Excel and TXT, extract with regex, 2FA code | ✔ Reads Excel, ODS, CSV, and TXT; saves to Excel; regex; 2FA | Done |
| **Scheduled RPA:** once, daily, weekly, monthly, or every N minutes | ✔ Once, days of the week, monthly, or every N minutes | Done |
| **Reopen the last tabs** | ✔ Reopens all of them, with an option to turn it off per profile | Done |
| **Bulk creation from Excel or TXT**, with cookies, account, proxy, and notes | ✔ Excel, ODS, CSV, and TXT, with a preview before creating | Done |
| **Cookies in Netscape and `name=value` format** | ✔ Imports all three; exports JSON and Netscape | Done |

### 2. Synchronizer and proxy

| Feature in AdsPower | In Colmeia today | Effort |
| --- | --- | --- |
| Different text per window, in order or picked at random; random number per window | ✔ All four modes | Done |
| Delay between clicks and between keystrokes | ✔ Random within a range, per window | Done |
| Turn each type on and off (typing, clicking, scrolling, moving) and keyboard shortcuts | ✔ Clicks, scrolling, keyboard, addresses, and tabs; configurable shortcuts | Done |
| Match tabs, close the others, close the empty ones | ✔ Matches tabs and closes the others; closing only the empty ones is still missing | Done |
| IP change link (mobile proxy) | ✔ Button, API, and a confirmation if a profile is open | Done |
| Block opening if the proxy's country changed | ✔ Asks before opening; scripts stop at that profile | Done |
| SSH proxy, and IPv6 with a password in a list | HTTP, SOCKS5, and WireGuard; IPv6 only in the `username:password@[ip]:port` format | Medium |

### 3. Fingerprint

| Feature in AdsPower | In Colmeia today | Effort |
| --- | --- | --- |
| Its own Firefox engine (FlowerBrowser) | ✔ Firefox through Camoucat, downloaded by the app | Done |
| Changes made inside the engine (SunBrowser) | CPU, time zone, language, and location through the browser; in Chromium engines, canvas, audio, WebGL, and memory by script | Large |
| Simulated Android, iOS, macOS, and Linux | Only the real system | Large |
| Fonts, voices, media devices, rects, WebGPU, screen resolution | Not available | Medium, by script |
| Protection against local port scanning | Not available | Medium |
| Device name, MAC address, and TLS | Not available | Only with a custom engine |

### 4. Organization and integration

| Feature in AdsPower | In Colmeia today | Effort |
| --- | --- | --- |
| Profile templates (up to 5 per account) | Duplicate a profile's settings | Small |
| Accounts per profile, with 2FA | ✔ Account tab, used by scripts | Done |
| Extension tags and categories (up to 20 extensions each) | Groups; an extension for all profiles or per profile | Small |
| Clear cache, history, or cookies by type | Not available | Small |
| Address blocking | ✔ Ad and tracker lists, or a list of your own | Done |
| Default bookmarks | Not available | Small |
| API to edit and delete profiles, groups, proxies, and cookies; MCP server; windowless mode | ✔ All of that | Done |

### 5. Requires a server

Members and permissions, profile sharing, a log of the team's actions, cloud sync, and using the same
profile on several devices. This changes the nature of the app: today no profile data goes to a server. For
individual use, automatic backup to a Google Drive or OneDrive folder covers the cloud copy.

## Where Colmeia is already ahead

According to the documentation read:

- **Full backup.** AdsPower documents a local backup of the last 5 cache states, and the rest through its
  own cloud. Here, a single encrypted file holds everything and opens on any PC with the password.
- **Trash with no time limit.** There it is 30 days and requires a subscription.
- **Extensions and synchronizer in more engines.** There, both work only in SunBrowser; here, they work in
  Brave, Edge, Chromium, Firefox, and Chrome.
- **No profile limit.** The free plan there has 2.
- **API with no call limit.** There it ranges from 2 to 10 per second, depending on the number of profiles.

## Suggested order

Updated in [comparison-other-apps.md](comparison-other-apps.md), which combines these items with those from
17 other apps.

1. ✔ Reopening tabs, cookie formats, blocking on country change, and IP change link.
2. ✔ Scripts with loops, conditions, spreadsheets, and scheduling.
3. ✔ Text per window, delays, and shortcuts in the synchronizer.
4. ✔ Creating profiles in bulk from a spreadsheet.
5. ✔ Full API and MCP server.
6. ✔ Firefox through Camoucat (formerly Camoufox).

## Our own ideas

These do not come from the comparison; they were added to the list on December 21, 2026.

- ✔ **Keep tabs active.** The profile's tabs keep running while hidden behind another tab or with the
  window minimized, so an app or game can be left in use. Measured in Brave, Edge, and Chrome, with a
  page that draws nonstop:

  | Situation | Frames per second | Timers per second |
  | --- | --- | --- |
  | Visible tab | 75 | 62 |
  | Hidden, regular | 0 | 1, then 0 after 5 minutes |
  | Hidden, with emulated focus only | 1 to 2 | 62 |
  | Hidden, kept active (emulated focus and capture) | 75 | 62 |

  The last row stayed the same at 6 and a half minutes, after reloading, and after switching sites. Twelve
  idle tabs kept active did not noticeably increase CPU use. It was not measured over several hours, with
  the screen locked, or on battery. In Firefox, the hidden tab also keeps running, but a minimized window
  stops drawing.
- ✔ **Thumbnails of the open profiles.** On the Windows page, the Thumbnails view shows the open profiles
  by group, with an image of the tab in front and a list of the others.

## Sources

- <https://help.adspower.com/docs/synchronizer>, `/Bulk-Create`, `/creating_browser_profiles`,
  `/Profile-Templates`, `/trash`, `/Cache-Data`, `/Cookie-Robot`, `/proxy_list`, `/extensions`,
  `/Extension-Catalogue`, `/members`, `/action_logs`, `/global_settings`, `/rpa`
- <https://rpa-doc-en.adspower.com/>
- <https://localapi-doc-en.adspower.com/>, pages `Awy6Dg`, `Lb8pOg`, `Open-Browser-V2`, and `Rdw7Iu`
- <https://www.adspower.com/>
