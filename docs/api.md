# Local API and AI assistants

Colmeia can be driven by your own programs, through a local HTTP API, and by AI assistants, through MCP or the console.
Both are off until you turn them on in **API and settings**, and both only answer on this computer.

## HTTP API

Turn it on in **API and settings > API**. Every call carries `Authorization: Bearer <token>`. Account passwords,
two-factor keys and proxy passwords never leave through it, except one typed inside a script step, which shows up in
`GET /scripts`. Anything that deletes needs **Allow deleting**, including a `PATCH` that makes a profile clear its data
when it closes. Profiles go to the trash.

| Method and path | Body | Response |
| --- | --- | --- |
| `GET /status` | | version |
| `GET /profiles`, `GET /profiles/{id}` | filters in the list's address: `?query=`, `group=`, `status=`, `tag=`, `open=true` | profiles |
| `POST /profiles` | `{"profile": {"name": "Shop"}, "count": 3}` | the profiles created |
| `PATCH /profiles/{id}` | only the fields that change, also inside `account` and `fingerprint`: `{"notes": "ok", "tags": ["us"], "account": {"username": "anna"}}` | profile |
| `DELETE /profiles/{id}` | | goes to the trash |
| `POST /profiles/{id}/open` | optional: `{"headless": true, "light": true, "acceptCountry": true, "password": "…"}`; `light` uses the light engine, and `acceptCountry` opens it even if the proxy's country changed | `ws`, `debugPort` and `pid`; in Firefox, without `ws` |
| `POST /profiles/{id}/close` | | |
| `POST /profiles/open` | `{"profileIds": ["…"]}`, the options above and `arrange`, with the fields of `/windows/arrange` | the result of each one |
| `POST /profiles/close` | `{"profileIds": ["…"]}` | |
| `POST /profiles/{id}/navigate` | `{"url": "site.com", "newTab": true}` | |
| `GET /profiles/{id}/cookies` | `?format=netscape` returns `cookies.txt` instead of JSON | cookies |
| `POST /profiles/{id}/cookies` | `{"cookies": […]}`, or `{"cookies": "text", "site": "site.com"}` with the text in any format the app accepts; only `name=value` needs `site` | `count` |
| `GET`, `POST` on `/groups`, `/statuses` and `/proxies` | `POST /proxies`: `{"lines": "host:port:user:password"}`, one proxy per line | the list, or what was saved |
| `DELETE /groups/{id}`, `/statuses/{id}`, `/proxies/{id}` | | |
| `POST /proxies/{id}/check` | | IP and country |
| `POST /proxies/{id}/change-ip` | | new IP and country |
| `GET /running` | | open profiles and their tabs |
| `POST /windows/arrange` | `{"mode": "grid", "columns": 0, "gap": 6, "monitors": []}`; `profileIds` limits it to some profiles | windows moved |
| `POST /windows/hide` | `{"profileIds": ["…"], "hidden": true}`; without profiles, hides them all and cuts the sound | |
| `GET`, `POST`, `DELETE /sync`; `POST /sync/pause` | `POST /sync`: `{"master": "…", "followers": ["…"]}` | `GET`: sync state; `pause`: `paused` |
| `GET /scripts` | | scripts |
| `POST /scripts/{id}/run` | `{"profileIds": ["…"], "atOnce": 3, "closeAfter": true, "headless": true, "light": true, "dataFile": "C:\\data.xlsx", "dataMode": "all"}` | `runId` |
| `GET /runs`, `GET /runs/{id}`, `POST /runs/{id}/cancel` | | runs and extracted data |
| `GET /usage?days=7` | | data usage by profile, site and day |

### Playwright and Puppeteer

The `ws` returned by `open`, in the Chromium engines, goes straight into your library. The page you get already has the
profile's proxy, logins and fingerprint.

```js
import { chromium } from 'playwright';

const api = 'http://127.0.0.1:35420';
const headers = { Authorization: `Bearer ${process.env.COLMEIA_TOKEN}` };

const profiles = await fetch(`${api}/profiles`, { headers }).then((r) => r.json());
const { ws } = await fetch(`${api}/profiles/${profiles[0].id}/open`, { method: 'POST', headers }).then((r) => r.json());

const browser = await chromium.connectOverCDP(ws);
const page = await browser.contexts()[0].newPage();
await page.goto('https://example.com');
```

In Puppeteer, use `puppeteer.connect({ browserWSEndpoint: ws })`. Selenium connects through `debugPort`.

### Telling another program

The address you choose in **API and settings** receives a `POST` when a profile opens or closes, with `event`,
`profileId`, `name`, `group`, `tags`, `debugPort` and `ws`.

## AI assistants

Everything is in **API and settings > AI assistants**. There are three levels: **View only**, **View and organize** and
**Everything**. Moving a profile to the trash also needs **Allow deleting**. The assistant reads the pages that are open,
and a malicious page can try to give it orders: use the lowest level that does the job.

- **In the console, with a subscription.** For people who have a plan (Claude, ChatGPT, Google or GitHub Copilot) and not
  an API key. **Open in console** starts the assistant's official program, which you install yourself, already connected
  to the profiles. You log in there, and the app never sees it. Claude Code was tested with the real program; the others
  follow each one's documentation and were tested only with stand-ins.
- **Through a configuration file.** For Claude Desktop and others that start a server by command. `colmeia-console.exe`,
  next to the app, answers. The file does not carry the token.
- **By commands.** `colmeia-console.exe list_profiles open=true` serves scripts and any assistant that can use the
  terminal. Without arguments, it lists the commands that are allowed.
- **By address.** `http://127.0.0.1:<port>/mcp`, with a token of its own, different from the API's.

An assistant can also do one step of a script by itself, with nobody watching: see
[Asking the AI](scripts.md#asking-the-ai). That step does not depend on the levels above, nor on the assistants being
turned on; it has locks of its own.

`colmeia-console.exe` finds the app through `console.bin`, encrypted for the Windows user, and the assistants open in the
`assistente` folder. Both are in the data folder.
