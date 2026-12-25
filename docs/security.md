# Data and security

Everything Colmeia keeps stays on your computer. There is no account, no server and no telemetry. The network is used to
open the pages you ask for, to test your proxies, and to download the engines, extensions and block lists you choose. The
proxy test asks `ipwho.is` (or `ip-api.com`, if that one does not answer) for the exit address and its place, through the
proxy itself. If you set them up, it also calls your provider's IP change link and the address you gave in **Notify another
program**. The **Ask the AI** step and the assistants you connect send what they read to their own service: see
[What goes to the AI](#what-goes-to-the-ai). After restoring a backup, it downloads the engines that were in it and are
missing. The browsers also make requests of their own, as they do outside Colmeia.

## Where things are

The data lives in `%USERPROFILE%\Colmeia`. The `COLMEIA_DADOS` environment variable changes that.

| Path | Contents |
| --- | --- |
| `colmeia.db` | Profiles, groups, proxies, scripts, schedules and settings |
| `profiles/<id>/data-<engine>` | Browser data, one folder per engine family |
| `profiles/<id>/cookies.bin` | Copy of the cookies that follows engine changes and backups |
| `profiles/<id>/tabs.bin` | Last open tabs |
| `profiles/<id>/downloads` | The profile's downloads, unless you choose another folder |
| `profiles/<id>/sealed.bin` | Data of a profile with a password, while it is closed |
| `blocklists` | Ad lists, downloaded or your own |
| `extensions`, `engines` | Extension library and downloaded engines |
| `backups`, `results` | Backups and script results |
| `perfis-locais` | Local copies brought in by an older version, outside the backup |
| `som` | The small extension that mutes and pins tabs |
| `assistente`, `console.bin` | The folder where assistants open, and what `colmeia-console.exe` needs to find the app. Each **Ask the AI** step uses a folder of its own in there, deleted at the end or, if the app was closed in the middle, by a later run of the step |

The `profiles` folder can live somewhere else, such as a second disk: **API and settings > Profiles folder**. Do not use a
folder synced to the cloud; that is what the backup is for.

## What is encrypted

- **Secrets, for your Windows user.** Account passwords, two-factor keys, proxy passwords, IP change links, WireGuard
  configurations, the backup password, tokens, `cookies.bin` and `tabs.bin` are encrypted with DPAPI and only open under
  the same Windows user. In the Chromium engines, the browser protects its own logins the same way: copying the folder to
  another computer does **not** bring them along, so use the backup. Firefox keeps its cookies and saved passwords without
  that protection: whoever copies the folder of a Firefox profile can use its logins, unless the profile has a password.
- **Password per profile.** When the profile closes, its cookies, logins, history and the downloads in its own folder are
  encrypted with AES-256-GCM and a random key, which is itself encrypted with a key derived from the password by Argon2id.
  Downloads saved to another folder you chose are not encrypted. While it is open, the data is in the clear on disk. The
  password **cannot be recovered**, and the backup carries the data still encrypted by it. The Account tab is not part of
  this protection: it uses only DPAPI.
- **Backup.** AES-256-GCM, with a key derived from the password by Argon2id. Without the password it does not open.

What is **not** encrypted:

- The rest of `colmeia.db`: profile names, notes, tags, start pages, account usernames, proxy addresses and their
  usernames, scripts, and the address in **Notify another program**.
- Data usage: the sites each profile with a proxy visited, by day, for up to a year, even when the profile has a password.
- The history, site data and downloads of a profile without a password.
- A password typed inside a script step stays in `colmeia.db` and shows up in `GET /scripts`. Use `{{password}}`, from the
  Account tab, or a spreadsheet. The recorder already makes that swap.
- Input spreadsheets are read from where they are and do not go into the backup. Output ones stay in `results`.

Scripts, schedules and assistants cannot open a profile with a password: open it in the app first. The API opens it if it
receives the password.

## What goes to the AI

An assistant that you open in the console or connect through MCP sends what it reads (pages, screenshots, the names and
notes of the profiles) to its own service. In a script, only the **Ask the AI** step sends anything, and only while it
runs. It goes to the service of the assistant, which for Claude Code is Anthropic:

- your request, with the values of the variables written in it;
- the address, the title and the text of the page, the names of its buttons, links, fields and options, and what is written
  in the fields;
- what Claude Code adds by itself: the path of its folder, which contains your Windows user name, the Windows version, the
  date and an identifier of the installation.

What is written in password fields is left out, and so is what is in card and code fields, as long as the site marks
them as such or gives them one of the usual names. That list of names covers the languages of the app and can miss some.
The profile's password and two-factor key, and the card number of a script, are also searched for in the text of the
page and in the address, and replaced before it leaves. A password with fewer than 4 characters is not replaced in the
text. Everything else on the page goes, so do not use the step on pages with information you would not share with that
service.

A page can contain text written to give orders to the AI. The locks do not depend on the AI ignoring it:

- the assistant opens without its own tools for files, terminal and web, and the app checks the list of tools it reports
  before answering its first request;
- it works in the script's tab, only on the allowed sites. If the profile was already open, that is the tab in front, and
  with no allowed sites written, the site open there is the allowed one: see [where it starts](scripts.md#asking-the-ai).
  Frames from other sites are not shown to it. For a frame, the path of an allowed site is not checked, only the site;
- a link or a form that leads outside is refused before the click or the Enter key. If the page leaves by other means, such
  as its own code, the app goes back, but whatever that code sent has already gone;
- it cannot run JavaScript, upload files, or use other profiles or tabs that are not the script's.

What the locks do not cover: inside the allowed sites, a page can still talk the AI into a wrong click, or into typing
something it read somewhere else in the same task. Any allowed site that shows a password field can receive the password of a
request that uses it. Allow only the sites the task needs, and prefer a profile without important accounts.

## Isolation from your own browsers

- **Nothing from the installed browsers enters the profiles.** The app uses only the program, with a data folder of its own
  per profile.
- These are blocked: Edge signing in with the Windows account, its sync, importing Internet Explorer history, sending the
  Windows account to Microsoft login pages, and extensions that other programs register in Windows. Because of that, an
  Edge profile cannot be synced with a Microsoft account.
- The exception is company policies (`HKLM\Software\Policies`), which apply to the whole browser and cannot be ignored.

## Proxies and leaks

- A profile with a proxy does not open if the proxy does not answer. If the proxy drops during use, connections fail
  instead of leaving through your real IP. The full test is valid for 10 minutes: within that time, opening another profile
  only checks that the proxy answers, not the password or the country.
- The proxy looks up site names. The browser's secure DNS is off in these profiles: it would not be used, but the browser
  tests it outside the proxy. In voice and video calls (WebRTC) the browser would look names up on its own, and the app
  prevents that. With WebRTC set to **Normal**, calls can leave outside the proxy, so a site can see your real IP, and those
  lookups leave through your computer again. Keep **Proxy only** in profiles with a proxy: it is the default.
- To use a VPN extension in a profile with a proxy, install it from the **Extensions** page and choose it for that profile.
  The browser has to find its server, and only in that profile does the app leave name lookups on. If you install it from
  the store, inside the browser, the app does not know about it, and no site opens while the VPN is on.
- Casting to TVs and Chromecast is off in every profile: to find those devices, the browser would ask for them on your home
  network, outside the proxy.
- If the browser restarts by itself, through a button in its own settings, the app closes it and says so: it would come
  back without the profile's fingerprint. Open the profile again from Colmeia.

## Downloads made by the app

- Ad blocking uses the [HaGeZi](https://github.com/hagezi/dns-blocklists) lists (GPL-3.0). They do not come with the app:
  they are downloaded when you click **Download list** and renewed every three days. In a profile without a proxy, blocking
  follows the Windows proxy but not a configuration script: in that case the profile opens without it, and the app says so.
  In a list of your own, rules that only hide parts of the page are ignored.
- Firefox is downloaded from the project's GitHub page when you click **Download Firefox**, and the app installs it only if
  the content is exactly what was tested. It writes the program's path and opening times to the Windows registry
  (`HKCU\Software\Camoucat`), and nothing about the profiles. The app removes those entries when you remove the engine.

## Worth knowing

- When Windows shuts down, you sign out, or you install over it, the app closes the browsers and encrypts the profiles
  with a password before leaving, but Windows waits only so long. If the app is forced to stop, the browsers close with it,
  and the data of a password-protected profile that was open stays in the clear on disk until Colmeia opens again.
- While a profile is open, programs on this computer can connect to its debugging port. That is how automation works; do
  not run programs you do not trust.
