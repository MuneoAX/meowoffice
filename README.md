<p align="center">
  <img src="assets/readme/logo.png" alt="" width="88">
</p>
<h1 align="center">Meowffice</h1>
<p align="center"><b>A desktop office where AI cat employees work.</b></p>
<p align="center">
  <b>English</b> | <a href="README.ko.md">한국어</a> | <a href="README.ja.md">日本語</a>
</p>
<p align="center">
  <a href="https://github.com/MuneoAX/meowoffice/releases/latest"><img src="https://badgen.net/github/release/MuneoAX/meowoffice?label=release&color=8b6dff&cache=3600" alt="Latest release"></a>
  <a href="https://github.com/MuneoAX/meowoffice/releases"><img src="https://badgen.net/github/assets-dl/MuneoAX/meowoffice?label=latest%20downloads&color=5b8cff&cache=3600" alt="Downloads"></a>
  <img src="https://img.shields.io/badge/Windows%20%7C%20macOS-555?logo=tauri&logoColor=white" alt="Windows | macOS">
  <a href="https://github.com/MuneoAX/meowoffice"><img src="https://badgen.net/github/stars/MuneoAX/meowoffice?icon=github&label=stars&color=555&cache=3600" alt="GitHub stars"></a>
</p>

A desktop office where AI cat employees work. Claude Code · Codex (ChatGPT) · Antigravity sessions clock in as **cat employees**.
In the 3D office the cats get to work, gather in the team chat room for meetings that leave **minutes**, and you can talk to them right inside the office.
When a session needs a permission, an answer, or a review, its cat brings you an **approval** or Meowffice pops up an **alert card**, and the tray next to your clock shows each service's **usage limits**.

Windows 10/11 · macOS (Rust + Tauri v2, vanilla HTML·CSS·JS, Babylon.js)

<p align="center">
  <img src="assets/readme/demo-en.gif" alt="Meowffice demo: AI sessions working as cats in a 3D office" width="860">
</p>

<!-- download:start — scripts/release.mjs updates the version on each release -->
### ⬇ Download the latest version v0.6.53

| OS | File |
|---|---|
| Windows 10/11 | [Meowffice_0.6.53_x64-setup.exe](https://github.com/MuneoAX/meowoffice/releases/download/v0.6.53/Meowffice_0.6.53_x64-setup.exe) |
| macOS (Intel · Apple Silicon) | [Meowffice_0.6.53_universal.dmg](https://github.com/MuneoAX/meowoffice/releases/download/v0.6.53/Meowffice_0.6.53_universal.dmg) |

Other versions: [all releases](https://github.com/MuneoAX/meowoffice/releases). See [Install](#install) for setup notes.
<!-- download:end -->

> **This is an unofficial app.** It is not affiliated with or endorsed by Anthropic, OpenAI, or Google.
> Claude, ChatGPT, Codex, Gemini, and Antigravity are trademarks of their respective owners; this app uses their names and logos only to show which service a usage figure belongs to.

---

## Features

- **Cat office**: one cat clocks in per session — it works, brings approvals (permission requests) to you, and levels up when you give it treats. Weather and seasons follow your real location. Approvals, treats, cat sounds, graphics, alerts, and help live in the **☰ menu** at the top, and the **Report a problem** button on the status bar at the bottom lets you report an issue right away
- **Always-on session cats**: call in up to 10 cats that stay in the office and give each a position (General Office · PR & Marketing · Planning · Design · Tech Support · Finance · HR · Legal · Management); they work with a skill preset that fits the position. Set up **scheduled jobs** and they run them on time by themselves (while the app is running). Sessions that come and go clock in as **temporary session cats**
- **Team meetings · minutes**: in a **team chat room**, 2 to 6 cats (Claude Code · Codex · Antigravity can be mixed) gather in a meeting room and answer in turn in one room; each cat sees the answers before it. Press **Minutes** and one participant acts as the note-taker, summarizing the conversation into summary, discussion, decisions, to-dos, and open issues, saved as a file. Decisions show as collapsible **decision cards** (accordion): what was chosen, the rejected options, and why they were rejected are visible even when collapsed; expand to see who proposed each option and when to revisit it
- **Chat**: 1:1 chats with Claude Code · Codex · Antigravity sessions inside the office (uses the CLIs you already have installed). If you don't pick a working folder, it starts in your Documents folder. If a CLI is not installed, signed in, or linked yet, it shows one button for the current step of **Install → Sign in → Link**, which runs that service's official install command or sign-in right away
- **Alerts · approvals**: cards for finished replies, waiting for input, and waiting for review; accept/deny permission requests right from the card (optional)
- **Usage**: the status bar at the bottom of the office always shows Claude · ChatGPT · Antigravity usage at a glance, and a ring fills around each AI icon as you use up the limit. Press **Overview** for 5-hour and weekly limits, per-model token usage (from this PC's logs), and time until reset. Antigravity's weekly limit is shown too (even with just the CLI, no IDE). Also available from the tray
- **Languages**: Korean, English, and Japanese (follows your system language; change it in Settings)

<table>
<tr>
<td width="50%"><img src="assets/readme/office-en.png" alt="Cat office"><br><sub><b>Cat office</b></sub></td>
<td width="50%"><img src="assets/readme/usage-en.png" alt="Usage details"><br><sub><b>Usage details</b></sub></td>
</tr>
<tr>
<td colspan="2" align="center"><img src="assets/readme/notify-en.png" alt="Alert cards" width="380"><br><sub><b>Alert cards</b></sub></td>
</tr>
</table>

## Install

Download from the [latest release](https://github.com/MuneoAX/meowoffice/releases/latest) ([all releases](https://github.com/MuneoAX/meowoffice/releases)).

- Windows: `*-setup.exe` (not code-signed — if SmartScreen appears, click "More info → Run anyway")
- macOS: `*.dmg` (not notarized, so the first launch is blocked — try opening it once, then click **Open Anyway** at the bottom of **System Settings › Privacy & Security**. On macOS 14 and earlier, right-click → Open in Finder also works)

To see usage, each service's CLI must be **signed in with your own account** (Claude Code: `claude` → `/login`, Codex: `codex login`).
The app has no account of its own. If a CLI is missing or not signed in, the **Install → Sign in → Link** buttons in the new chat window walk you through it step by step. Updates install automatically from the app.

### Uninstall

1. First turn off every integration switch you turned on under the app's **Settings › AI services** (Claude, ChatGPT, Antigravity). They write this app's hooks into `~/.claude/settings.json`, `~/.codex/hooks.json` and `~/.gemini/config/hooks.json`, and turning them off removes only this app's entries. If you just delete the app, the hooks stay and those CLIs keep calling an app that is gone.
2. If you have chatted with Antigravity in the app, also delete the `"meowffice-chat"` entry from `~/.gemini/config/hooks.json` (on Windows, `%USERPROFILE%\.gemini\config\hooks.json`) by hand. It is registered separately from the integration switch, so it stays even when the switch is off.
3. Quit from the tray (menu bar on macOS) icon › **Quit**, then delete the app, the login item and the data folders (settings, logs, chat history, and minutes).

macOS:

```sh
launchctl bootout gui/$(id -u)/co.kr.muneo.usage-tray 2>/dev/null
rm -rf /Applications/Meowffice.app \
  ~/Library/LaunchAgents/co.kr.muneo.usage-tray.plist \
  ~/Library/"Application Support"/co.kr.muneo.muneo-claude-usage-tray \
  ~/Library/Caches/co.kr.muneo.usage-tray \
  ~/Library/WebKit/co.kr.muneo.usage-tray
```

Windows: uninstall Meowffice from **Settings › Apps › Installed apps**, then delete the rest in PowerShell.

```powershell
Remove-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Run -Name muneo-claude-usage-tray -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue `
  "$env:APPDATA\muneo\muneo-claude-usage-tray", `
  "$env:LOCALAPPDATA\muneo\muneo-claude-usage-tray", `
  "$env:LOCALAPPDATA\co.kr.muneo.usage-tray"
```

## Privacy

- Usage is read from the CLIs signed in on this PC and requested only from that service. Your sign-in data is never sent anywhere else.
- Diagnostic logs are sent only when you press Settings › About › Logs [Send] yourself.

## Caution: unofficial APIs

The addresses used to read usage — `api.anthropic.com/api/oauth/*`, `/v1/sessions`, `chatgpt.com/backend-api/wham/usage` —
are **undocumented endpoints** that each CLI uses internally.
Antigravity limits are read from internal calls (`GetUserStatus`, `RetrieveUserQuotaSummary`) to the Antigravity language server running on this PC, or from `agy usage --json` when it isn't running.

- They may change without notice and break the usage display.
- There is no guarantee they are allowed under each service's terms. Any risk of account restrictions is yours.
- This app does not refresh tokens itself and never writes tokens into the CLIs' config folders. When the Claude sign-in token has expired it runs `claude auth status` once so the CLI refreshes it, and asks you to sign in only if you are still signed out. It sends no requests other than usage and session lookups.
- Codex and Antigravity can be turned off in Settings.

## Optional features that may be risky

| Feature | What it does | Risk |
|---|---|---|
| Claude Code integration (permission requests · finished tasks) | **On by default** (from 0.6.16, turned on once at first launch if Claude Code is installed — without it, finished tasks give no treats or alerts). Adds an HTTP hook to `~/.claude/settings.json` (backed up first) and receives permission requests as cards. Stays off once you turn it off in Settings | The hook only listens on `127.0.0.1` and is verified with a random token |
| **Auto-accept mode** | Off by default. **Accepts permission requests immediately without asking** | The AI's file edits and commands run without confirmation. Prompt injections run too, so a confirmation dialog appears when you turn it on |
| Codex · Antigravity hooks | Adds hooks to each app's settings (Codex off by default, Antigravity on by default) | Same as the Claude Code integration |
| Antigravity chat approval hook (`meowffice-chat`) | When you chat with Antigravity in the app, adds a global hook entry `meowffice-chat` to `~/.gemini/config/hooks.json`. Headless agy asks nothing, so this hook asks the app before every tool call and follows the chat's approval mode (if the hook can't be set, the chat doesn't start). It is registered separately from the integration switch above, so it stays even when the switch is off | Runs when agy starts and before every tool call, but only acts in chats the app started (when the `MEOWFFICE_AGY_CHAT` environment variable is set). agy you run yourself, e.g. in a terminal, only gets a very short delay from one extra shell call |

## Build

```sh
npm ci
npm run dev                        # dev run (uses a separate identifier, so it runs alongside an installed copy)
npm run build                      # installers (src-tauri/target/release/bundle/)
```

- Requirements: Rust (stable), Node.js 20+, WebView2 on Windows (built into Windows 11), Xcode Command Line Tools on macOS
- Open `ui/notify.html` or `ui/office/index.html` directly in a browser to preview with demo data
- 3D sources (.blend, original glb) are not in the public repo because of their size. The optimized models the app uses are in `ui/office/models/`
- Translations live in `ui/i18n/` (`ko` is the base language). `node scripts/i18n-check.mjs` reports missing keys and leftover hard-coded text

Pushing a tag (`v*`) makes GitHub Actions build the Windows and macOS installers, verify the update signatures, and publish the release (`.github/workflows/release.yml`).

## Contact

Please report bugs and ideas in [Issues](https://github.com/MuneoAX/meowoffice/issues). In the app, the **Report a problem** button on the office's bottom status bar or Settings › About › Logs [Send] lets you attach your logs.

## License

- App: free for personal use ([LICENSE](LICENSE)) © 2026 [Muneo AI Co., Ltd.](https://muneo.co.kr/)
- 3D models, sounds, and other third-party assets: each source's license (mostly CC0) — [assets/licenses/](assets/licenses/)
- Cat 3D models (v2): built from our own concept art by `scripts/build-cat-v2.mjs`, which generates the mesh, skeleton and coat patterns from formulas, then checked in Blender
- Special thanks: cat character design — [@yoonbang.ai](https://www.threads.com/@yoonbang.ai)
- Bundled Babylon.js: Apache-2.0 — [ui/vendor/babylon/license.md](ui/vendor/babylon/license.md)
- Bundled Noto Sans JP (Japanese UI font): SIL OFL 1.1 — [ui/vendor/noto-sans-jp/LICENSE](ui/vendor/noto-sans-jp/LICENSE)
- Service names and logos: trademarks of their owners — [NOTICE.md](NOTICE.md)
