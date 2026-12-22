<p align="right"><a href="README.md">Русский</a> · <b>English</b></p>

<p align="center"><img src="docs/screens/icon.png" width="96" alt=""></p>

<h1 align="center">Hivo Threads</h1>

<p align="center"><b>All your Threads accounts in one window.</b><br>
Up to 30 accounts, each with its own sign-in and its own proxy or WireGuard.</p>

<p align="center"><a href="https://github.com/chvdbhcx-del/hivo-threads/releases/latest/download/HivoThreads-setup.exe"><b>Download for Windows</b></a></p>

<p align="center"><img src="docs/screens/desktop-main.png" width="100%" alt="Hivo Threads on Windows: the account strip on the left, the Threads feed on the right"></p>

<p align="center"><img src="docs/screens/desktop-welcome.png" width="100%" alt="The welcome screen on the first start"></p>

<p align="center"><img src="docs/screens/grid-desktop-main.png" width="100%" alt="A new account with a proxy, proxies and WireGuard, the exit pool, the dark theme"></p>

<sub>Screenshots are from demo mode: accounts, posts and proxy addresses are made up, and the feed is a drawing. The app shows the real site there. The interface is in Russian.</sub>

## Download

Windows 10/11 x64: [HivoThreads-setup.exe](https://github.com/chvdbhcx-del/hivo-threads/releases/latest/download/HivoThreads-setup.exe). The installer is not signed: if SmartScreen warns, choose "More info", then "Run anyway". It installs for the current user, no administrator rights needed. The app finds new versions itself and installs them with one click (0.1.0 has to be updated by hand once).

## What it adds to Threads

- **All accounts in one window**: a strip with colours, initials and counters. `Ctrl+K` jumps to an account by name.
- **Separate sign-ins**: every account has its own cookies and storage, and stays signed in after a restart.
- **Groups, sleep mode, notifications with quiet hours, a password lock, a backup file**, dark theme, tray.
- **A proxy for the app or for any account**, even before the first sign-in: SOCKS5 or HTTP with a login (`socks5://login:password@host:port`, `http://login:password@host:port`, `host:port:login:password`), or a WireGuard `.conf`.
- **An exit pool**: load many WireGuard configs or proxies, and each account gets its own exit and changes it every few days.
- **If a proxy fails, the account stays offline** instead of going out from your own address.

<p align="center"><img src="docs/screens/grid-desktop-accounts.png" width="100%" alt="Settings, groups, quick switch, sleep mode, quiet hours, lock"></p>

## Limits

- An unofficial client, not affiliated with Meta. It shows the web version of Threads, and changes to the site may break features until they are fixed.
- A proxy does not guarantee that Threads or Instagram will not ask to confirm a sign-in or restrict an account.
- Counters and notifications come from the page title: if the site puts no number there, there are none.
- Links in posts open in your regular browser, which does not use the account's proxy. The check for a new version also goes out directly.
- The app tells you about a new version, but you download and run the installer yourself.
- Windows only.

## The Hivo family

<table><tr>
<td align="center" width="20%"><a href="https://github.com/chvdbhcx-del/hivogram-builds"><img src="docs/brand/hivogram.png" width="72" alt="Hivogram"><br><b>Hivogram</b></a><br><sub>client for Telegram</sub></td>
<td align="center" width="20%"><a href="https://github.com/chvdbhcx-del/gemspaceallinone"><img src="docs/brand/hovi.png" width="72" alt="Hivo Space"><br><b>Hivo Space</b></a><br><sub>client for GemSpace</sub></td>
<td align="center" width="20%"><a href="https://github.com/chvdbhcx-del/maxpatcher"><img src="docs/brand/hivomax.png" width="72" alt="Hivo Max"><br><b>Hivo Max</b></a><br><sub>client for Max</sub></td>
<td align="center" width="20%"><a href="https://github.com/chvdbhcx-del/whatsaihelper"><img src="docs/brand/hivowa.png" width="72" alt="Hivo WA"><br><b>Hivo WA</b></a><br><sub>client for WhatsApp</sub></td>
<td align="center" width="20%"><a href="#"><img src="docs/brand/hivothreads.png" width="72" alt="Hivo Threads"><br><b>Hivo Threads</b></a><br><sub>client for Threads · <b>this one</b></sub></td>
</tr></table>

## License

No license has been chosen yet. Threads and Instagram are trademarks of Meta.
