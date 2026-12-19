<p align="center">
  <img src="assets/readme/logo.png" alt="" width="88">
</p>
<h1 align="center">Meowffice</h1>
<p align="center"><b>AI ネコ社員たちが働くデスクトップオフィス</b></p>
<p align="center">
  <a href="README.md">English</a> | <a href="README.ko.md">한국어</a> | <b>日本語</b>
</p>
<p align="center">
  <a href="https://github.com/MuneoAX/meowoffice/releases/latest"><img src="https://badgen.net/github/release/MuneoAX/meowoffice?label=release&color=8b6dff&cache=3600" alt="Latest release"></a>
  <a href="https://github.com/MuneoAX/meowoffice/releases"><img src="https://badgen.net/github/assets-dl/MuneoAX/meowoffice?label=latest%20downloads&color=5b8cff&cache=3600" alt="Downloads"></a>
  <img src="https://img.shields.io/badge/Windows%20%7C%20macOS-555?logo=tauri&logoColor=white" alt="Windows | macOS">
  <a href="https://github.com/MuneoAX/meowoffice"><img src="https://badgen.net/github/stars/MuneoAX/meowoffice?icon=github&label=stars&color=555&cache=3600" alt="GitHub stars"></a>
</p>

AI ネコ社員たちが働くデスクトップオフィスです。Claude Code · Codex (ChatGPT) · Antigravity のセッションが **ネコの社員** として出勤します。
3D オフィスでネコたちが働き、チームチャットルームに集まって会議をして **議事録** を残し、オフィスの中でそのまま会話もできます。
権限・回答・レビューが必要になると **決裁** を持ってきたり **通知カード** をポップアップしたりし、時計の横のトレイには各サービスの **使用量の上限** も表示します。

Windows 10/11 · macOS (Rust + Tauri v2、素の HTML·CSS·JS、Babylon.js)

<p align="center">
  <img src="assets/readme/demo-ja.gif" alt="Meowffice のデモ: AI セッションがネコの社員として働く 3D オフィス" width="860">
</p>

<!-- download:start — scripts/release.mjs updates the version on each release -->
### ⬇ 最新バージョン v0.6.52 をダウンロード

| OS | ファイル |
|---|---|
| Windows 10/11 | [Meowffice_0.6.52_x64-setup.exe](https://github.com/MuneoAX/meowoffice/releases/download/v0.6.52/Meowffice_0.6.52_x64-setup.exe) |
| macOS (Intel · Apple Silicon) | [Meowffice_0.6.52_universal.dmg](https://github.com/MuneoAX/meowoffice/releases/download/v0.6.52/Meowffice_0.6.52_universal.dmg) |

他のバージョンは [すべてのリリース](https://github.com/MuneoAX/meowoffice/releases) から。セットアップの注意点は [インストール](#インストール) をご覧ください。
<!-- download:end -->

> **これは非公式アプリです。** Anthropic、OpenAI、Google とは提携しておらず、承認も受けていません。
> Claude、ChatGPT、Codex、Gemini、Antigravity はそれぞれの所有者の商標であり、このアプリは使用量がどのサービスのものかを示すためだけに名称とロゴを使用しています。

---

## 主な機能

- **ネコのオフィス**: セッションごとにネコが 1 匹出勤して働き、決裁 (権限リクエスト) を持ってきて、おやつをあげるとレベルアップします。天気と季節は実際の現在地に合わせて変わります。承認待ち・おやつ・猫の鳴き声・画質・通知・ヘルプは上部の **☰ メニュー** にあり、下部ステータスバーの **不具合を報告** ボタンから問題をすぐに知らせられます
- **常駐セッション猫**: オフィスにずっといるネコを最大 10 匹まで呼び、ポジション (一般事務・広報・企画・デザイン・技術サポート・財務・人事・法務・管理) を決めると、ポジションに合ったスキルプリセットで働きます。**予約業務** を設定しておくと、決めた時刻に自動で実行します (アプリが起動しているとき)。その都度生まれて消えるセッションは **一時セッション猫** として出勤します
- **チーム会議・議事録**: **チームチャットルーム** にネコ 2〜6 匹 (Claude Code · Codex · Antigravity を混ぜても OK) が会議室に集まり、1 つの部屋で順番に答えます。後から答えるネコは前のネコの答えを見ています。**議事録** ボタンを押すと参加者の 1 人が書記になり、会話を要約・議論の内容・決定事項・やること・残った論点にまとめてファイルに保存します。決定事項は決定ごとに折りたためる **決定カード** (アコーディオン) で表示され、選んだもの・見送った選択肢・見送った理由は折りたたんだままでも見え、開くと候補を出した人と再検討の条件が見えます
- **チャット**: オフィス内で Claude Code · Codex · Antigravity のセッションと 1:1 で会話できます (インストール済みの CLI をそのまま利用)。作業フォルダーを選ばなければ「ドキュメント」フォルダーから始めます。CLI のインストール・ログイン・連携がまだなら **インストール → ログイン → 連携** のうち今やるステップのボタンだけを表示し、押すと各サービスの公式インストールコマンドやログインをすぐに実行します
- **通知・決裁**: 返信の完了・入力待ち・レビュー待ちのカード。権限リクエストはカードからそのまま許可/拒否できます (任意)
- **使用量**: オフィス下部のステータスバーに Claude · ChatGPT · Antigravity の使用率がいつでもひと目で表示され、AI アイコンの周りに上限の使用分だけリングが満ちます。**概況** ボタンで 5 時間・週間の上限、モデル別のトークン使用量 (この PC のログに基づく)、リセットまでの残り時間を詳しく確認できます。Antigravity の週間上限も表示します (IDE なしで CLI だけでも OK)。トレイからも見られます
- **言語**: 韓国語・英語・日本語 (システムの言語に合わせます。設定で変更できます)

<table>
<tr>
<td width="50%"><img src="assets/readme/office-ja.png" alt="ネコのオフィス"><br><sub><b>ネコのオフィス</b></sub></td>
<td width="50%"><img src="assets/readme/usage-ja.png" alt="使用量の詳細"><br><sub><b>使用量の詳細</b></sub></td>
</tr>
<tr>
<td colspan="2" align="center"><img src="assets/readme/notify-ja.png" alt="通知カード" width="380"><br><sub><b>通知カード</b></sub></td>
</tr>
</table>

## インストール

[最新リリース](https://github.com/MuneoAX/meowoffice/releases/latest) ([すべてのリリース](https://github.com/MuneoAX/meowoffice/releases)) からダウンロードしてください。

- Windows: `*-setup.exe` (コード署名なし。SmartScreen が表示されたら「詳細情報 → 実行」をクリック)
- macOS: `*.dmg` (公証なし。初回は起動がブロックされるので、一度開いてから **システム設定 › プライバシーとセキュリティ** 下部の **このまま開く**。macOS 14 以前は Finder で右クリック → 開く でも可)

使用量を表示するには、各サービスの CLI に **ご自身のアカウントでサインイン** している必要があります (Claude Code: `claude` → `/login`、Codex: `codex login`)。
このアプリ自体のアカウントはありません。CLI がない、またはログインしていない場合は、新しい会話ウィンドウの **インストール → ログイン → 連携** ボタンで順番に進められます。アップデートはアプリから自動でインストールされます。

### アンインストール

1. まずアプリの **設定 › AI サービス** の Claude・ChatGPT・Antigravity でオンにした連携スイッチをすべてオフにします。連携は `~/.claude/settings.json`、`~/.codex/hooks.json`、`~/.gemini/config/hooks.json` にこのアプリのフックを書き込み、オフにするとこのアプリの項目だけを削除します。アプリだけを削除するとフックが残り、各 CLI が存在しないアプリを呼び出し続けます。
2. アプリで Antigravity と会話したことがあれば、`~/.gemini/config/hooks.json` (Windows では `%USERPROFILE%\.gemini\config\hooks.json`) の `"meowffice-chat"` 項目も手動で削除します。この項目は連携スイッチとは別に登録されるため、スイッチをオフにしても残ります。
3. トレイ (macOS ではメニューバー) のアイコン › **終了** でアプリを終了してから、アプリ・自動起動の項目・データフォルダー (設定・ログ・会話の記録・議事録) を削除します。

macOS:

```sh
launchctl bootout gui/$(id -u)/co.kr.muneo.usage-tray 2>/dev/null
rm -rf /Applications/Meowffice.app \
  ~/Library/LaunchAgents/co.kr.muneo.usage-tray.plist \
  ~/Library/"Application Support"/co.kr.muneo.muneo-claude-usage-tray \
  ~/Library/Caches/co.kr.muneo.usage-tray \
  ~/Library/WebKit/co.kr.muneo.usage-tray
```

Windows: **設定 › アプリ › インストールされているアプリ** から Meowffice をアンインストールしてから、PowerShell で残りを削除します。

```powershell
Remove-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Run -Name muneo-claude-usage-tray -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force -ErrorAction SilentlyContinue `
  "$env:APPDATA\muneo\muneo-claude-usage-tray", `
  "$env:LOCALAPPDATA\muneo\muneo-claude-usage-tray", `
  "$env:LOCALAPPDATA\co.kr.muneo.usage-tray"
```

## プライバシー

- 使用量は、この PC でサインイン済みの CLI から読み取り、そのサービスにだけリクエストします。サインイン情報がほかの場所へ送られることはありません。
- 診断ログは、設定 → 情報 → ログ [送信] を **ご自身で押したときだけ** 送信されます。

## 注意: 非公式 API

使用量の取得に使うアドレス (`api.anthropic.com/api/oauth/*`、`/v1/sessions`、`chatgpt.com/backend-api/wham/usage`) は、各 CLI が内部で使っている **ドキュメント化されていないエンドポイント** です。
Antigravity の上限は、この PC で動いている Antigravity 言語サーバーの内部呼び出し (`GetUserStatus`、`RetrieveUserQuotaSummary`) から、それがなければ `agy usage --json` の結果から読み取ります。

- 予告なく変更され、使用量の表示が動かなくなる可能性があります。
- 各サービスの利用規約で許可されている保証はありません。アカウント制限などのリスクはご自身の責任となります。
- このアプリはトークンを自分では更新せず、CLI の設定フォルダーにトークンを書き込むこともありません。Claude のサインイントークンが期限切れのときは `claude auth status` を一度実行して CLI 自身に更新させ、それでもサインアウト状態のときだけサインインを案内します。使用量とセッションの照会以外のリクエストは送りません。
- Codex と Antigravity は設定でオフにできます。

## リスクのある可能性がある任意機能

| 機能 | 内容 | リスク |
|---|---|---|
| Claude Code 連携 (権限リクエスト・作業完了) | **初期状態でオン** (0.6.16 から。Claude Code があれば初回起動時に一度オンになります — オフのままだと作業完了のおやつ・通知が出ないため)。`~/.claude/settings.json` に HTTP フックを追加し (事前にバックアップ)、権限リクエストをカードとして受け取ります。設定でオフにすればそのままです | フックは `127.0.0.1` でのみ待ち受け、ランダムなトークンで検証します |
| **自動許可モード** | 初期状態でオフ。**権限リクエストを確認なしですぐに許可します** | AI によるファイル編集やコマンドが確認なしで実行されます。プロンプトインジェクションも実行されるため、オンにするときは確認ダイアログが表示されます |
| Codex · Antigravity のフック | 各アプリの設定にフックを追加します (Codex は初期状態でオフ、Antigravity はオン) | Claude Code 連携と同じです |
| Antigravity 会話の決裁フック (`meowffice-chat`) | アプリで Antigravity と会話すると、`~/.gemini/config/hooks.json` にグローバルなフック項目 `meowffice-chat` を追加します。画面なしで動く agy は何も確認しないため、このフックがツール呼び出しのたびにアプリに問い合わせ、会話の承認方法どおりに処理します (フックを設定できなければ会話を始めません)。上の連携スイッチとは別に登録されるため、スイッチをオフにしても残ります | agy の起動時とすべてのツール呼び出しの前に実行されますが、動作するのはアプリが始めた会話 (環境変数 `MEOWFFICE_AGY_CHAT` があるとき) だけです。ターミナルなどで直接使う agy には、シェルを 1 回経由するごく短い遅延が出るだけです |

## ビルド

```sh
npm ci
npm run dev                        # 開発実行 (識別子を変えて起動するので、インストール版とは別に起動)
npm run build                      # インストーラー (src-tauri/target/release/bundle/)
```

- 必要なもの: Rust (stable)、Node.js 20 以上、Windows では WebView2 (Windows 11 は標準搭載)、macOS では Xcode Command Line Tools
- `ui/notify.html`、`ui/office/index.html` をブラウザーで直接開くと、デモデータでプレビューできます
- 3D のソース (.blend、元の glb) は大きいため公開リポジトリには含めていません。アプリが使う最適化済みモデルは `ui/office/models/` にあります
- 翻訳は `ui/i18n/` にあります (`ko` が基準言語)。`node scripts/i18n-check.mjs` で不足しているキーや、残っているハードコードの文字列を確認できます

タグ (`v*`) を push すると、GitHub Actions が Windows と macOS のインストーラーをビルドし、アップデート署名を検証してリリースを公開します (`.github/workflows/release.yml`)。

## お問い合わせ

不具合やご提案は [Issues](https://github.com/MuneoAX/meowoffice/issues) までお寄せください。アプリ内では、オフィス下部ステータスバーの **不具合を報告** ボタン、または設定 → 情報 → ログ [送信] でログを添付できます。

## ライセンス

- アプリ: 個人利用は無料 ([LICENSE](LICENSE)) © 2026 [Muneo AI Co., Ltd.](https://muneo.co.kr/)
- 3D モデル、サウンドなどのサードパーティ素材: 各提供元のライセンス (ほとんどが CC0) — [assets/licenses/](assets/licenses/)
- ネコの 3D モデル (v2): オリジナルのコンセプトアートをもとに `scripts/build-cat-v2.mjs` がメッシュ・骨格・柄を数式で生成し、Blender で検品
- Special thanks: ネコのキャラクターデザイン — [@yoonbang.ai](https://www.threads.com/@yoonbang.ai)
- 同梱の Babylon.js: Apache-2.0 — [ui/vendor/babylon/license.md](ui/vendor/babylon/license.md)
- 同梱の Noto Sans JP (日本語 UI フォント): SIL OFL 1.1 — [ui/vendor/noto-sans-jp/LICENSE](ui/vendor/noto-sans-jp/LICENSE)
- サービス名とロゴ: 各所有者の商標 — [NOTICE.md](NOTICE.md)
