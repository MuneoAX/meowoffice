<p align="center">
  <img src="assets/readme/logo.png" alt="" width="88">
</p>
<h1 align="center">Meowffice · 고양이사무실</h1>
<p align="center"><b>AI 고양이 직원들이 일하는 데스크톱 사무실</b></p>
<p align="center">
  <a href="README.md">English</a> | <b>한국어</b> | <a href="README.ja.md">日本語</a>
</p>
<p align="center">
  <a href="https://github.com/MuneoAX/meowoffice/releases/latest"><img src="https://badgen.net/github/release/MuneoAX/meowoffice?label=release&color=8b6dff&cache=3600" alt="Latest release"></a>
  <a href="https://github.com/MuneoAX/meowoffice/releases"><img src="https://badgen.net/github/assets-dl/MuneoAX/meowoffice?label=latest%20downloads&color=5b8cff&cache=3600" alt="Downloads"></a>
  <img src="https://img.shields.io/badge/Windows%20%7C%20macOS-555?logo=tauri&logoColor=white" alt="Windows | macOS">
  <a href="https://github.com/MuneoAX/meowoffice"><img src="https://badgen.net/github/stars/MuneoAX/meowoffice?icon=github&label=stars&color=555&cache=3600" alt="GitHub stars"></a>
</p>

AI 고양이 직원들이 일하는 데스크톱 사무실입니다. Claude Code · Codex(ChatGPT) · Antigravity 세션이 **고양이 직원**으로 출근합니다.
3D 사무실에서 고양이들이 일하고, 팀 채팅방에 모여 회의하고 **회의록**을 남기며, 사무실 안에서 바로 대화할 수 있습니다.
권한·질문·검토가 필요하면 **결재**를 받으러 오거나 **알림 카드**를 띄우고, 시계 옆 트레이에서 각 서비스의 **사용량 한도**도 보여 줍니다.

Windows 10/11 · macOS (Rust + Tauri v2, 바닐라 HTML·CSS·JS, Babylon.js)

<p align="center">
  <img src="assets/readme/demo-ko.gif" alt="Meowffice 시연: AI 세션이 고양이 직원으로 일하는 3D 사무실" width="860">
</p>

<!-- download:start — 버전은 scripts/release.mjs 가 릴리스 때 바꾼다 -->
### ⬇ 최신 버전 v0.6.49 다운로드

| OS | 받을 파일 |
|---|---|
| Windows 10/11 | [Meowffice_0.6.49_x64-setup.exe](https://github.com/MuneoAX/meowoffice/releases/download/v0.6.49/Meowffice_0.6.49_x64-setup.exe) |
| macOS (Intel·Apple Silicon) | [Meowffice_0.6.49_universal.dmg](https://github.com/MuneoAX/meowoffice/releases/download/v0.6.49/Meowffice_0.6.49_universal.dmg) |

다른 버전은 [전체 릴리스](https://github.com/MuneoAX/meowoffice/releases), 설치 방법·주의사항은 [설치](#설치) 를 보세요.
<!-- download:end -->

> **비공식 앱입니다.** Anthropic, OpenAI, Google 과 제휴하거나 승인받지 않았습니다.
> Claude, ChatGPT, Codex, Gemini, Antigravity 는 각 회사의 상표이며, 이 앱은 어떤 서비스의 사용량인지 표시하는 데에만 이름과 로고를 씁니다.

---

## 주요 기능

- **고양이 사무실**: 세션마다 고양이 한 마리가 출근해 일하고, 결재(권한 승인)를 받으러 오고, 간식을 받으면 레벨이 오릅니다. 날씨·계절이 실제 위치를 따라갑니다. 결재함·간식·고양이 소리·화질·알림·도움말은 위쪽 **☰ 메뉴**에 있고, 아래 상태 바의 **오류 제보** 단추로 문제를 바로 알릴 수 있습니다
- **상시 세션 고양이**: 사무실에 늘 있는 고양이를 최대 10마리까지 불러와 포지션(일반사무·홍보·기획·디자인·기술지원·재무·인사·법무·관리)을 정하면, 포지션에 맞는 스킬 프리셋으로 일합니다. **예약 업무**를 걸어 두면 정한 시각에 알아서 실행합니다(앱이 켜져 있을 때). 그때그때 생겼다 사라지는 세션은 **임시 세션 고양이**로 출근합니다
- **팀 회의·회의록**: **팀 채팅방**에 고양이 2~6마리(Claude Code · Codex · Antigravity 를 섞어도 됨)가 회의실로 모여 한 방에서 차례로 답하고, 뒤에 답하는 고양이는 앞 고양이의 답을 봅니다. **회의록** 단추를 누르면 참가자 한 명이 서기가 되어 대화를 요약·논의 내용·결정 사항·할 일·남은 쟁점으로 정리해 파일로 저장합니다. 결정 사항은 결정마다 접히는 **결정 카드**(아코디언)로 보여 주며, 고른 것과 버린 선택지·버린 이유가 접힌 채로도 보이고 펼치면 후보를 낸 사람과 다시 볼 조건이 보입니다
- **대화**: 사무실 안에서 Claude Code · Codex · Antigravity 세션과 1:1 대화(설치된 CLI 를 그대로 사용). 작업 폴더를 고르지 않으면 내 문서 폴더에서 시작합니다. CLI 설치·로그인·연동이 안 돼 있으면 **설치 → 로그인 → 연동** 중 지금 할 단계의 단추 하나만 보여 주고, 누르면 각 서비스의 공식 설치 명령이나 로그인을 바로 실행합니다
- **알림·결재**: 응답 완료·입력 대기·검토 대기 카드, 권한 요청을 카드에서 수락/거절(선택 기능)
- **사용량**: 사무실 아래 상태 바에 Claude · ChatGPT · Antigravity 사용률이 늘 한눈에 보이고, AI 아이콘 둘레에 한도를 쓴 만큼 링이 차오릅니다. **현황** 단추를 누르면 5시간·주간 한도, 모델별 토큰 사용량(이 PC 의 로그 기준), 초기화까지 남은 시간을 자세히 봅니다. Antigravity 주간 한도도 보여 줍니다(IDE 없이 CLI 만 써도 됨). 트레이에서도 볼 수 있습니다
- **언어**: 한국어·영어·일본어(시스템 언어를 따르고, 설정에서 바꿀 수 있음)

<table>
<tr>
<td width="50%"><img src="assets/readme/office-ko.png" alt="고양이 사무실"><br><sub><b>고양이 사무실</b></sub></td>
<td width="50%"><img src="assets/readme/usage-ko.png" alt="사용량 상세"><br><sub><b>사용량 상세</b></sub></td>
</tr>
<tr>
<td colspan="2" align="center"><img src="assets/readme/notify-ko.png" alt="알림 카드" width="380"><br><sub><b>알림 카드</b></sub></td>
</tr>
</table>

## 설치

[최신 릴리스](https://github.com/MuneoAX/meowoffice/releases/latest) 에서 받습니다(이전 버전: [전체 릴리스](https://github.com/MuneoAX/meowoffice/releases)).

- Windows: `*-setup.exe` (코드 서명이 없어 SmartScreen 이 뜨면 "추가 정보 → 실행")
- macOS: `*.dmg` (공증이 없어 처음 열면 막힙니다. 한 번 열어 본 뒤 **시스템 설정 › 개인정보 보호 및 보안** 아래쪽의 **그래도 열기**. macOS 14 이하는 Finder 에서 우클릭 → 열기도 됩니다)

사용량을 보려면 각 서비스 CLI 에 **자기 계정으로 로그인**돼 있어야 합니다(Claude Code: `claude` → `/login`, Codex: `codex login`).
앱 자체 계정은 없습니다. CLI 가 없거나 로그인이 안 돼 있으면 새 대화 창의 **설치 → 로그인 → 연동** 단추로 차례로 진행할 수 있습니다. 업데이트는 앱이 알아서 설치합니다.

### 지우기

1. 먼저 앱 **설정 › AI 서비스** 의 Claude · ChatGPT · Antigravity 에서 켜 둔 연동 스위치를 모두 끕니다. 연동은 `~/.claude/settings.json`, `~/.codex/hooks.json`, `~/.gemini/config/hooks.json` 에 이 앱의 훅을 적어 두며, 끄면 이 앱의 항목만 지웁니다. 앱만 지우면 훅이 남아 해당 CLI 가 없는 앱을 부릅니다.
2. 앱에서 Antigravity 와 대화한 적이 있으면 `~/.gemini/config/hooks.json`(Windows 는 `%USERPROFILE%\.gemini\config\hooks.json`)에서 `"meowffice-chat"` 항목도 직접 지웁니다. 이 항목은 연동 스위치와 따로 등록되어 스위치를 꺼도 남습니다.
3. 트레이(macOS 는 메뉴 막대) 아이콘 › **종료** 로 앱을 끈 뒤, 앱과 자동 시작 항목, 데이터 폴더(설정·로그·대화 기록·회의록)를 지웁니다.

macOS:

```sh
launchctl bootout gui/$(id -u)/co.kr.muneo.usage-tray 2>/dev/null
rm -rf /Applications/Meowffice.app \
  ~/Library/LaunchAgents/co.kr.muneo.usage-tray.plist \
  ~/Library/"Application Support"/co.kr.muneo.muneo-claude-usage-tray \
  ~/Library/Caches/co.kr.muneo.usage-tray \
  ~/Library/WebKit/co.kr.muneo.usage-tray
```

Windows: **설정 › 앱 › 설치된 앱** 에서 Meowffice 를 제거한 뒤, PowerShell 에서 나머지를 지웁니다.

```powershell
Remove-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Run -Name muneo-claude-usage-tray -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue `
  "$env:APPDATA\muneo\muneo-claude-usage-tray", `
  "$env:LOCALAPPDATA\muneo\muneo-claude-usage-tray", `
  "$env:LOCALAPPDATA\co.kr.muneo.usage-tray"
```

## 개인정보

- 사용량은 이 PC 에 로그인된 각 CLI 의 정보를 읽어서 그 서비스에서만 조회합니다. 로그인 정보를 다른 곳으로 보내지 않습니다.
- 문제 제보용 로그는 설정 › 정보 › 로그 [보내기]를 직접 눌렀을 때만 보내집니다.

## 주의: 비공식 API

사용량 조회에 쓰는 `api.anthropic.com/api/oauth/*`, `/v1/sessions`, `chatgpt.com/backend-api/wham/usage` 는
각 CLI 가 내부적으로 쓰는 **공개되지 않은 주소**입니다.
Antigravity 한도는 이 PC 에서 도는 Antigravity 언어 서버의 내부 호출(`GetUserStatus`, `RetrieveUserQuotaSummary`)을 읽고, 그것이 없으면 `agy usage --json` 결과를 읽습니다.

- 예고 없이 바뀌어 사용량 표시가 깨질 수 있습니다.
- 서비스 약관상 허용되는지 보장하지 않습니다. 계정 제한의 위험은 사용자에게 있습니다.
- 이 앱은 토큰을 직접 갱신(refresh)하지 않고, 각 CLI 의 설정 폴더에 토큰을 쓰지 않습니다. Claude 로그인 토큰이 만료돼 있으면 `claude auth status` 를 한 번 실행해 CLI 가 스스로 갱신하게 하고, 그래도 로그아웃 상태일 때만 로그인을 안내합니다. 사용량·세션 조회 외의 요청은 보내지 않습니다.
- Codex·Antigravity 는 설정에서 끌 수 있습니다.

## 위험할 수 있는 선택 기능

| 기능 | 하는 일 | 위험 |
|---|---|---|
| Claude Code 연동(권한 요청·작업 완료) | **기본 켬**(0.6.16 부터, Claude Code 가 있으면 첫 시작 때 한 번 켜짐 — 꺼져 있으면 작업 완료 간식·알림이 안 생겨서). `~/.claude/settings.json` 에 HTTP 훅을 추가(수정 전 백업). 권한 요청을 카드로 받음. 설정에서 끄면 그대로 유지 | 훅은 `127.0.0.1` 전용이고 무작위 토큰으로 검증 |
| **자동 수락 모드** | 기본 꺼짐. 권한 요청을 **묻지 않고 바로 수락** | AI 의 파일 수정·명령 실행이 확인 없이 실행됩니다. 프롬프트 주입도 그대로 실행될 수 있어, 켤 때 확인 창을 띄웁니다 |
| Codex·Antigravity 훅 | 각 앱 설정에 훅 추가(Codex 기본 꺼짐, Antigravity 기본 켬) | Claude Code 연동과 같음 |
| Antigravity 대화 결재 훅(`meowffice-chat`) | 앱에서 Antigravity 와 대화하면 `~/.gemini/config/hooks.json` 에 전역 훅 항목 `meowffice-chat` 을 추가. 화면 없이 도는 agy 는 아무것도 묻지 않아서, 이 훅이 도구 호출마다 앱에 물어 대화의 승인 방식대로 처리(훅을 걸 수 없으면 대화를 시작하지 않음). 위 연동 스위치와 따로 등록되어 스위치를 꺼도 남음 | agy 를 실행할 때와 모든 도구 호출 전에 실행되지만, 앱이 띄운 대화(환경변수 `MEOWFFICE_AGY_CHAT` 이 있을 때)에서만 동작합니다. 터미널 등에서 직접 쓰는 agy 에는 셸을 한 번 거치는 아주 짧은 지연만 생깁니다 |

## 빌드

```sh
npm ci
npm run dev                        # 개발 실행 (식별자를 바꿔 띄워 설치본과 따로 뜸)
npm run build                      # 설치 파일 (src-tauri/target/release/bundle/)
```

- 필요: Rust(stable), Node.js 20+, Windows 는 WebView2(11 기본 내장), macOS 는 Xcode Command Line Tools
- `ui/notify.html`, `ui/office/index.html` 은 브라우저로 직접 열면 데모 데이터로 미리 볼 수 있습니다
- 3D 원본(.blend, 원본 glb)은 용량 때문에 공개 저장소에 넣지 않았습니다. 앱이 쓰는 최적화본은 `ui/office/models/` 에 있습니다
- 번역은 `ui/i18n/`(기준 언어 `ko`). `node scripts/i18n-check.mjs` 가 빠진 키·남은 하드코딩 문구를 알려 줍니다

태그(`v*`)를 올리면 GitHub Actions 가 Windows·macOS 설치 파일을 만들고, 업데이트 서명을 확인한 뒤 릴리스를 게시합니다(`.github/workflows/release.yml`).

## 문의

버그·제안은 [Issues](https://github.com/MuneoAX/meowoffice/issues) 에 남겨 주세요. 앱 안에서는 사무실 아래 상태 바의 **오류 제보** 단추나 설정 › 정보 › 로그 [보내기]로 로그를 함께 보낼 수 있습니다.

## 라이선스

- 앱: 개인 무료 사용 허락([LICENSE](LICENSE)) © 2026 [Muneo AI Co., Ltd.](https://muneo.co.kr/) (주식회사 문어AI)
- 3D 모델·소리 등 외부 자산: 각 출처의 라이선스(대부분 CC0) — [assets/licenses/](assets/licenses/)
- 고양이 3D 모델(v2): 자체 시안을 바탕으로 `scripts/build-cat-v2.mjs` 가 메시·뼈대·무늬를 식으로 만들고 Blender 로 검수함
- Special thanks: 고양이 캐릭터 디자인 — [@yoonbang.ai](https://www.threads.com/@yoonbang.ai)
- 번들된 Babylon.js: Apache-2.0 — [ui/vendor/babylon/license.md](ui/vendor/babylon/license.md)
- 번들된 Noto Sans JP(일본어 화면 글꼴): SIL OFL 1.1 — [ui/vendor/noto-sans-jp/LICENSE](ui/vendor/noto-sans-jp/LICENSE)
- 서비스 이름·로고: 각 회사의 상표 — [NOTICE.md](NOTICE.md)
