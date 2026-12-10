/**
 * @file 설정 화면 (오피스 office/ 가 Shadow DOM 으로 띄움).
 * mount(root, host, opts): root = document 또는 ShadowRoot, host = 화면을 넣을 요소.
 *   opts: { invoke, toast, getPlan() → 마지막 플랜 조회 결과, onSaved(갱신 주기, API 설정 저장 여부) }
 * 반환: { open(pane?), close(), toggle(), isOpen() }
 * 필요한 전역: escapeHtml, ORIGIN_BADGES (common.js), I18N·t (i18n.js), MeowWeather (weather.js), meowLocation·setMeowLocation·meowProviders (common.js).
 * 공개 API: MeowSettings.mount. 저장 단추는 Tauri 명령 save_config · save_api_config, 연동 스위치는 set_provider_on · set_provider_hook 를 부른다.
 * 웹 서비스 장애 알림(알림 메뉴의 카드)은 바로 저장: get_web_services · set_web_status_alert.
 */
/**
 * @typedef {Object} Cfg
 * @property {string} version 앱 버전
 * @property {string} os 운영체제 이름
 * @property {string} arch CPU 아키텍처
 * @property {number} hook_port 훅 수신 포트
 * @property {number} refresh_interval_minutes 자동 갱신 주기(분)
 * @property {boolean} autostart Windows 로그인 시 자동 시작
 * @property {number} alert_auto_hide_seconds [자세히] 알림 자동 숨김(초, 0=끔)
 * @property {AlertKind[]} alert_kinds 알림 종류 정의(alerts::KINDS)
 * @property {string[]} muted_alert_kinds 끈 알림 종류 id
 * @property {boolean} permission_hook 권한 요청 훅 연동
 * @property {boolean} auto_allow 자동 수락 모드
 * @property {boolean} reply_hold 알림 카드 답장 대기(바깥 Claude Code 세션)
 * @property {boolean} open_in_desktop 링크를 Claude 데스크톱 앱으로 열기
 * @property {boolean} panel_on_top 오피스 창 항상 위
 * @property {number} api_allocated_usd 월 할당 크레딧(USD)
 * @property {boolean} api_key_set Admin API 키 저장 여부(키 자체는 안 보냄)
 * @property {boolean} desktop_app Claude 데스크톱 앱 설치 여부
 * @property {string} claude_dir Claude 데이터 폴더
 * @property {string} config_path 설정 파일 경로
 * @property {string|null} note 참고 문구 (main.rs Cfg)
 */
/**
 * @typedef {Object} AlertKind
 * @property {string} id 종류 id
 * @property {string} label 화면 이름
 * @property {string} desc 설명
 * @property {"local"|"remote"|"app"} origin 출처 뱃지
 * @property {boolean} needs_hook Claude Code 훅이 있어야 받는 종류 (alerts.rs Kind)
 */
/**
 * @typedef {Object} ProviderLimit
 * @property {string} kind 안정 식별자(session|weekly|monthly|credits…)
 * @property {string} label 화면 이름
 * @property {number|null} percent 사용 %
 * @property {string|null} resets_at 초기화 시각(RFC3339)
 */
/**
 * @typedef {Object} ProviderSession
 * @property {string} id 세션 id
 * @property {string} title 제목
 * @property {string} project 작업 폴더 이름
 * @property {string} cwd 작업 폴더
 * @property {string} status "busy" | "idle" | ""(끝남)
 * @property {string|null} started_at 시작 시각
 * @property {string|null} last_at 마지막 활동
 * @property {string} url 열기 링크
 */
/**
 * @typedef {Object} ProviderSnapshot
 * @property {string} provider "chatgpt" | "antigravity"
 * @property {boolean} installed 설치됨
 * @property {boolean} logged_in 로그인됨
 * @property {string} account 계정 표시 이름
 * @property {string} plan 요금제 이름
 * @property {ProviderLimit[]} limits 한도 목록
 * @property {ProviderSession[]} sessions 최근 세션
 * @property {string} error 일부 실패 설명
 * @property {string} fetched_at 만든 시각
 * @property {boolean} auth_expired 로그인 만료 (providers.rs Snapshot)
 * @property {("not_installed"|"logged_out"|"connected"|"expired"|"degraded")} state 연결 상태 (providers.rs ConnState)
 */
/**
 * @typedef {Object} ProviderHookState
 * @property {boolean} enabled 설정이 켜져 있고 훅 파일에 항목 있음
 * @property {boolean} installed 훅 파일에 항목 있음
 * @property {boolean} stale 등록 경로가 현재 실행 파일과 다름
 * @property {boolean} auto_allow 자동 수락
 * @property {string} path 수정하는 훅 파일 경로
 * @property {boolean} present 서비스 설정 폴더가 이 PC 에 있음
 * @property {string|null} warning 알릴 문제 (main.rs ProviderHookState)
 */
/**
 * @typedef {Object} SettingsOpts
 * @property {function} [invoke] Tauri invoke (없으면 브라우저 미리보기)
 * @property {function(string):void} [toast] 알림 표시
 * @property {function():(Object|null)} [getPlan] 마지막 플랜 조회 결과({ plan?, error?, state? })
 * @property {function(number, boolean):void} [onSaved] 저장 뒤 (갱신 주기, API 설정 저장 여부)
 */
/**
 * @typedef {Object} SettingsApi
 * @property {function(string=):Promise<void>} open 설정 열기(pane: general|alerts|claude|chatgpt|antigravity|info)
 * @property {function():void} close 닫기
 * @property {function():(Promise<void>|void)} toggle 열림/닫힘 전환
 * @property {function():boolean} isOpen 열려 있는지
 */
'use strict';

const MeowSettings = (() => {
  const MARKUP = `    <div class="overlay" id="settings" hidden>
      <div class="modal modal-settings">
        <aside class="set-side">
          <div class="set-brand">
            <span class="brand-logo brand-logo-lg"></span>
            <div class="set-brand-text"><b>Meowffice</b><small>v<span id="side-version">—</span></small></div>
          </div>
          <nav class="set-nav" id="settings-tab">
            <div class="nav-h" data-i18n="settings.nav.common"></div>
            <button data-pane="general" class="on"><i class="ic ic-settings"></i><span data-i18n="settings.nav.general"></span></button>
            <button data-pane="alerts"><i class="ic ic-bell"></i><span data-i18n="settings.nav.alerts"></span></button>
            <button data-pane="info"><i class="ic ic-info"></i><span data-i18n="settings.nav.info"></span></button>
            <div class="nav-h" data-i18n="settings.nav.ai"></div>
            <button data-pane="claude"><i class="svc-logo svc-claude"></i>Claude<span class="nav-state" id="nav-claude-state"></span></button>
            <button data-pane="chatgpt"><i class="svc-logo svc-chatgpt"></i>ChatGPT<span class="nav-state" id="nav-chatgpt-state"></span></button>
            <button data-pane="antigravity"><i class="svc-logo svc-antigravity"></i>Antigravity<span class="nav-state" id="nav-antigravity-state"></span></button>
            <div class="nav-h" data-i18n="settings.nav.integrations"></div>
            <button data-pane="slack"><i class="svc-logo svc-slack"></i>Slack<span class="nav-state" id="nav-slack-state"></span></button>
          </nav>
        </aside>

        <section class="set-main">
          <button class="set-close" id="btn-close" data-i18n-title="settings.close"><i class="ic ic-x"></i></button>
          <div class="set-scroll">
            <!-- 일반 -->
            <div class="settings-pane" data-pane="general">
              <div class="set-head">
                <i class="ic ic-settings"></i>
                <div><h2 data-i18n="settings.general.title"></h2><p data-i18n="settings.general.desc"></p></div>
              </div>
              <div class="set-card">
                <div class="set-row">
                  <i class="ic ic-app-window row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.lang.title"></b><small data-i18n="settings.lang.desc"></small></div>
                  <select class="input input-sm" id="in-lang">
                    <option value="auto" data-i18n="settings.lang.auto"></option>
                    <option value="ko" data-i18n="settings.lang.ko"></option>
                    <option value="en" data-i18n="settings.lang.en"></option>
                    <option value="ja" data-i18n="settings.lang.ja"></option>
                  </select>
                </div>
              </div>
              <div class="set-card">
                <div class="set-row">
                  <i class="ic ic-clock row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.interval.title"></b><small data-i18n="settings.interval.desc"></small></div>
                </div>
                <select class="input row-under" id="in-interval"></select>
              </div>
              <div class="set-card">
                <div class="set-row">
                  <i class="ic ic-clock row-ic"></i>
                  <div class="row-text"><b data-i18n="loc.title"></b><small data-i18n="loc.desc"></small></div>
                </div>
                <div class="loc-box row-under">
                  <div class="loc-now" id="loc-now"></div>
                  <div class="loc-search">
                    <input class="input" id="in-loc-q" type="search" autocomplete="off" spellcheck="false" data-i18n-placeholder="loc.search.placeholder" />
                    <div class="loc-res" id="loc-res" hidden></div>
                  </div>
                  <div class="loc-btns">
                    <button type="button" class="btn btn-sm loc-btn" id="btn-loc-cur" data-i18n="loc.current" data-i18n-title="loc.current.title"></button>
                    <button type="button" class="btn btn-sm loc-btn" id="btn-loc-auto" data-i18n="loc.auto" data-i18n-title="loc.auto.title"></button>
                  </div>
                </div>
              </div>
              <div class="set-card">
                <label class="set-row">
                  <i class="ic ic-power row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.autostart.title"></b><small data-i18n="settings.autostart.desc"></small></div>
                  <input type="checkbox" class="switch" id="in-autostart" />
                </label>
                <label class="set-row">
                  <i class="ic ic-app-window row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.desktop.title"></b><small id="desktop-hint"></small></div>
                  <input type="checkbox" class="switch" id="in-desktop" />
                </label>
                <label class="set-row">
                  <i class="ic ic-pin row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.ontop.title"></b><small data-i18n="settings.ontop.desc"></small></div>
                  <input type="checkbox" class="switch" id="in-on-top" />
                </label>
              </div>
            </div>

            <!-- 알림 -->
            <div class="settings-pane" data-pane="alerts" hidden>
              <div class="set-head">
                <i class="ic ic-bell"></i>
                <div><h2 data-i18n="settings.alerts.title"></h2><p data-i18n="settings.alerts.desc"></p></div>
                <button class="btn btn-soft btn-sm head-btn" id="btn-preview-alert"><i class="ic ic-eye"></i><span data-i18n="settings.alerts.preview"></span></button>
              </div>
              <div class="set-card">
                <div class="card-title"><b data-i18n="settings.kinds.title"></b><small data-i18n="settings.kinds.desc"></small></div>
                <div id="alert-kinds"></div>
                <div class="note" id="kinds-hook-note" hidden><i class="ic ic-info"></i><span data-i18n-html="settings.kinds.hooknote"></span></div>
              </div>
              <div class="set-card">
                <div class="card-title"><b data-i18n="web.card.title"></b><small data-i18n="web.card.desc"></small></div>
                <div id="web-status-rows"></div>
              </div>
              <div class="set-card">
                <div class="set-row">
                  <i class="ic ic-timer row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.autohide.title"></b><small data-i18n="settings.autohide.desc"></small></div>
                  <select class="input input-sm" id="in-auto-hide"></select>
                </div>
              </div>
            </div>

            <!-- AI 서비스: Claude (Claude Code 연동 + API 크레딧) -->
            <div class="settings-pane" data-pane="claude" hidden>
              <div class="set-head">
                <i class="svc-logo svc-claude lg"></i>
                <div><h2>Claude</h2><p data-i18n="settings.claude.desc"></p></div>
              </div>
              <div class="set-card" id="ob-claude" hidden></div>
              <div class="sub-h" data-i18n="settings.claude.hook.h"></div>
              <div class="set-card">
                <div class="card-top"><span class="state-pill" id="hook-state"><i class="dot"></i></span></div>
                <label class="set-row">
                  <i class="ic ic-plug row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.permit.title"></b><small data-i18n="settings.permit.desc"></small></div>
                  <input type="checkbox" class="switch" id="in-permit" />
                </label>
                <dl class="kv">
                  <dt><i class="ic ic-folder"></i><span data-i18n="settings.claude.dir"></span></dt><dd class="mono" id="claude-dir">—</dd>
                  <dt><i class="ic ic-terminal"></i><span data-i18n="settings.claude.addr"></span></dt><dd class="mono" id="hook-addr">—</dd>
                </dl>
              </div>
              <div class="set-card">
                <label class="set-row">
                  <i class="ic ic-zap row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.autoallow.title"></b><small data-i18n="settings.autoallow.desc"></small></div>
                  <input type="checkbox" class="switch" id="in-auto-allow" />
                </label>
              </div>
              <div class="set-card">
                <label class="set-row">
                  <i class="ic ic-message-done row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.replyhold.title"></b><small data-i18n="settings.replyhold.desc"></small></div>
                  <input type="checkbox" class="switch" id="in-reply-hold" />
                </label>
              </div>
              <div class="sub-h" data-i18n="settings.api.h"></div>
              <div class="set-card">
                <div class="card-top"><span class="state-pill" id="api-key-state"><i class="dot"></i></span></div>
                <div class="set-row">
                  <i class="ic ic-key row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.apikey.title"></b><small data-i18n="settings.apikey.desc"></small></div>
                </div>
                <div class="input-row row-under">
                  <input class="input" id="in-api-key" type="password" autocomplete="off" spellcheck="false" placeholder="sk-ant-admin..." />
                  <button class="btn btn-soft" id="btn-api-validate" data-i18n="settings.apikey.validate"></button>
                  <button class="btn btn-soft" id="btn-api-clear" data-i18n="settings.apikey.delete" hidden></button>
                </div>
              </div>
              <div class="set-card">
                <div class="set-row">
                  <i class="ic ic-activity row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.alloc.title"></b><small data-i18n="settings.alloc.desc"></small></div>
                </div>
                <input class="input row-under" id="in-api-alloc" type="number" min="0" step="1" data-i18n-placeholder="settings.alloc.placeholder" />
              </div>
            </div>

            <!-- AI 서비스: ChatGPT (준비 중) -->
            <div class="settings-pane" data-pane="chatgpt" hidden>
              <div class="set-head">
                <i class="svc-logo svc-chatgpt lg"></i>
                <div><h2>ChatGPT</h2><p data-i18n="settings.chatgpt.desc"></p></div>
              </div>
              <div class="set-card" id="ob-chatgpt" hidden></div>
              <div class="set-card">
                <div class="card-top"><span class="state-pill" id="pv-chatgpt-state"><i class="dot"></i><span data-i18n="settings.pill.checking"></span></span></div>
                <div class="pv-info" id="pv-chatgpt-info"></div>
                <div class="pv-login" id="pv-chatgpt-login" hidden></div>
                <div class="note" id="pv-chatgpt-webhint" hidden><i class="ic ic-info"></i><span><span data-i18n="web.hint.chatgpt"></span> <a href="#" data-goto="alerts" data-i18n="web.hint.goto"></a></span></div>
                <label class="set-row">
                  <i class="ic ic-plug row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.chatgpt.show.title"></b><small data-i18n="settings.chatgpt.show.desc"></small></div>
                  <input type="checkbox" class="switch" id="pv-chatgpt-on" />
                </label>
              </div>
              <div class="set-card" id="pvh-chatgpt-card">
                <div class="card-title row-titled"><i class="ic ic-shield-check"></i><b data-i18n="settings.hook.card.title"></b><span class="state-pill" id="pvh-chatgpt-state"><i class="dot"></i><span data-i18n="settings.pill.off"></span></span></div>
                <label class="set-row">
                  <i class="ic ic-plug row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.chatgpt.hook.title"></b><small><span data-i18n="settings.chatgpt.hook.desc.a"></span><code id="pvh-chatgpt-path">~/.codex/hooks.json</code><span data-i18n="settings.chatgpt.hook.desc.b"></span></small></div>
                  <input type="checkbox" class="switch" id="pvh-chatgpt-on" />
                </label>
                <label class="set-row">
                  <i class="ic ic-zap row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.auto.title"></b><small data-i18n="settings.chatgpt.auto.desc"></small></div>
                  <input type="checkbox" class="switch" id="pvh-chatgpt-auto" />
                </label>
                <div class="note" id="pvh-chatgpt-trust" hidden><i class="ic ic-info"></i><span data-i18n-html="settings.chatgpt.trust"></span></div>
                <div class="note" id="pvh-chatgpt-stale" hidden><i class="ic ic-info"></i><span data-i18n="settings.chatgpt.stale"></span></div>
              </div>
            </div>

            <!-- 연동: Slack — 카드는 연결 단계에 따라 paintSlack 이 그린다 -->
            <div class="settings-pane" data-pane="slack" hidden>
              <div class="set-head">
                <i class="svc-logo svc-slack lg"></i>
                <div><h2>Slack</h2><p data-i18n="slack.desc"></p></div>
              </div>
              <div id="slack-body"></div>
            </div>

            <!-- AI 서비스: Antigravity (준비 중) -->
            <div class="settings-pane" data-pane="antigravity" hidden>
              <div class="set-head">
                <i class="svc-logo svc-antigravity lg"></i>
                <div><h2>Antigravity</h2><p data-i18n="settings.agy.desc"></p></div>
              </div>
              <div class="set-card" id="ob-antigravity" hidden></div>
              <div class="set-card">
                <div class="card-top"><span class="state-pill" id="pv-antigravity-state"><i class="dot"></i><span data-i18n="settings.pill.checking"></span></span></div>
                <div class="pv-info" id="pv-antigravity-info"></div>
                <div class="pv-login" id="pv-antigravity-login" hidden></div>
                <div class="note" id="pv-antigravity-webhint" hidden><i class="ic ic-info"></i><span><span data-i18n="web.hint.gemini"></span> <a href="#" data-goto="alerts" data-i18n="web.hint.goto"></a></span></div>
                <label class="set-row">
                  <i class="ic ic-plug row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.agy.show.title"></b><small data-i18n="settings.agy.show.desc"></small></div>
                  <input type="checkbox" class="switch" id="pv-antigravity-on" />
                </label>
              </div>
              <div class="set-card" id="pvh-antigravity-card">
                <div class="card-title row-titled"><i class="ic ic-shield-check"></i><b data-i18n="settings.agy.hook.card.title"></b><span class="state-pill" id="pvh-antigravity-state"><i class="dot"></i><span data-i18n="settings.pill.off"></span></span></div>
                <label class="set-row">
                  <i class="ic ic-plug row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.agy.hook.title"></b><small><span data-i18n="settings.agy.hook.desc.a"></span><code id="pvh-antigravity-path">~/.gemini/config/hooks.json</code><span data-i18n="settings.agy.hook.desc.b"></span></small></div>
                  <input type="checkbox" class="switch" id="pvh-antigravity-on" />
                </label>
                <label class="set-row">
                  <i class="ic ic-zap row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.auto.title"></b><small data-i18n="settings.agy.auto.desc"></small></div>
                  <input type="checkbox" class="switch" id="pvh-antigravity-auto" />
                </label>
                <div class="note" id="pvh-antigravity-stale" hidden><i class="ic ic-info"></i><span data-i18n="settings.agy.stale"></span></div>
              </div>
            </div>

            <!-- 정보 -->
            <div class="settings-pane" data-pane="info" hidden>
              <div class="set-head">
                <i class="ic ic-info"></i>
                <div><h2 data-i18n="settings.info.title"></h2><p data-i18n="settings.info.desc"></p></div>
              </div>
              <div class="set-grid">
                <div class="set-card">
                  <div class="card-title row-titled"><i class="ic ic-package"></i><b data-i18n="settings.info.version.h"></b></div>
                  <dl class="kv kv-right">
                    <dt data-i18n="settings.info.version.app"></dt><dd id="app-version">—</dd>
                    <dt data-i18n="settings.info.version.update"></dt><dd data-i18n="settings.info.version.update.hint"></dd>
                  </dl>
                </div>
                <div class="set-card">
                  <div class="card-title row-titled"><i class="ic ic-cpu"></i><b data-i18n="settings.info.sys.h"></b></div>
                  <dl class="kv kv-right">
                    <dt data-i18n="settings.info.sys.os"></dt><dd id="sys-os">—</dd>
                    <dt data-i18n="settings.info.sys.arch"></dt><dd id="sys-arch">—</dd>
                  </dl>
                </div>
              </div>
              <div class="set-card">
                <div class="card-title row-titled"><i class="ic ic-building"></i><b data-i18n="settings.info.dev.h"></b></div>
                <dl class="kv kv-right">
                  <dt data-i18n="settings.info.dev.company"></dt><dd data-i18n-html="settings.info.dev.company.name"></dd>
                  <dt data-i18n="settings.info.dev.web"></dt><dd><a href="https://muneo.co.kr" class="kv-link" id="dev-web"><i class="ic ic-link"></i>muneo.co.kr</a></dd>
                  <dt data-i18n="settings.info.dev.contact"></dt><dd><a href="https://github.com/MuneoAX/meowoffice/issues" class="kv-link" id="dev-mail"><i class="ic ic-link"></i>GitHub Issues</a></dd>
                  <dt data-i18n="settings.info.dev.thanks"></dt><dd><a href="https://www.threads.com/@yoonbang.ai" class="kv-link" id="dev-thanks"><i class="ic ic-link"></i>@yoonbang.ai</a> <span data-i18n="settings.info.dev.thanks.what"></span></dd>
                </dl>
              </div>
              <div class="set-card">
                <div class="set-row">
                  <i class="ic ic-file-text row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.info.config"></b><small class="mono" id="config-path">—</small></div>
                </div>
              </div>
              <div class="set-card">
                <div class="set-row">
                  <i class="ic ic-activity row-ic"></i>
                  <div class="row-text"><b data-i18n="settings.log.title"></b><small data-i18n="settings.log.desc"></small></div>
                  <span class="btn-pair">
                    <button class="btn btn-soft btn-sm" id="btn-log-dir" data-i18n="settings.log.folder"></button>
                    <button class="btn btn-soft btn-sm" id="btn-log-export" data-i18n="settings.log.export"></button>
                    <button class="btn btn-primary btn-sm" id="btn-log-open-send" data-i18n="settings.log.send"></button>
                  </span>
                </div>
                <div class="log-send" id="log-send" hidden>
                  <label class="field-label" for="in-log-symptom"><span data-i18n="settings.log.symptom.label"></span> <span class="log-count" id="log-symptom-count">0/2000</span></label>
                  <textarea class="input log-symptom" id="in-log-symptom" maxlength="2000" rows="4" data-i18n-placeholder="settings.log.symptom.placeholder"></textarea>
                  <p class="log-send-note" data-i18n="settings.log.note"></p>
                  <details class="log-preview" id="log-preview"><summary><span data-i18n="settings.log.preview"></span> <span id="log-preview-size"></span></summary><pre class="mono log-preview-text" id="log-preview-text"></pre></details>
                  <label class="check-row"><input type="checkbox" id="in-log-consent" /> <span data-i18n="settings.log.consent"></span></label>
                  <div class="log-send-result" id="log-send-result" role="status" aria-live="polite"></div>
                  <div class="log-send-actions">
                    <button class="btn btn-soft btn-sm" id="btn-log-cancel" data-i18n="settings.log.cancel"></button>
                    <button class="btn btn-primary btn-sm" id="btn-log-send" disabled></button>
                  </div>
                </div>
              </div>
            </div>
          </div>

          <div class="set-foot">
            <span class="conn-state" id="conn"><i class="dot"></i></span>
            <button class="btn btn-ghost" id="btn-quit" data-i18n="settings.quit"></button>
            <button class="btn btn-primary" id="btn-save" data-i18n="settings.save"></button>
          </div>
        </section>
      </div>
    </div>
`;

  /**
   * 설정 화면 마크업을 넣고 모든 동작을 연결한다.
   * MARKUP 을 host 에 삽입 → 위치 검색·서비스 연동 스위치·훅 연동·알림 종류·API 키·저장/닫기 단추 이벤트를 단다. 설정 값은 열 때(openSettings) get_config 로 채우고 [저장]에서 save_config(+save_api_config)로 보낸다.
   * @param {Document|ShadowRoot} root 요소를 id 로 찾을 범위
   * @param {HTMLElement} host 화면을 넣을 요소
   * @param {SettingsOpts} [opts={}] 주입 도구
   * @returns {SettingsApi} 열기·닫기 제어 객체
   * @see openSettings, closeSettings, Tauri 명령 get_config · save_config · save_api_config
   */
  function mount(root, host, opts = {}) {
    host.insertAdjacentHTML('beforeend', MARKUP);
    /**
     * mount 범위(root) 안에서 id 로 요소 찾기.
     * 전역 $ 와 달리 ShadowRoot 에서도 동작하도록 root.getElementById 를 쓴다.
     * @param {string} id 요소 id
     * @returns {HTMLElement|null} 요소
     */
    const $ = (id) => root.getElementById(id);
    const invoke = opts.invoke || null;
    const toast = opts.toast || ((m) => console.log(m));
    const dropEl = $("settings");
    $("btn-quit").addEventListener("click", () => invoke && invoke("quit_app"));
    // 사무실 위치: 도시 이름 검색(Open-Meteo 지명) · 현재 위치 · 자동(컴퓨터 시간대). 고르면 바로 저장 (저장 단추와 별개)
    /**
     * 설정 화면의 문구를 현재 언어로 채운다. data-i18n* 는 I18N.apply, HTML 이 든 문구는 data-i18n-html 로 innerHTML 에 넣는다(사전은 우리가 쓴 고정 문구뿐).
     * @returns {void}
     * @see I18N.apply
     */
    const applyText = () => {
      I18N.apply(root);
      for (const el of root.querySelectorAll("[data-i18n-html]")) el.innerHTML = t(el.dataset.i18nHtml);
    };
    /**
     * select 의 선택지를 다시 만든다(단위 문구가 언어마다 달라서). 고른 값은 유지.
     * @param {string} id select id
     * @param {number[]} vals 값 목록
     * @param {function(number):string} labelOf 값 → 표시 문구
     * @param {string} dflt 기존 값이 목록에 없을 때 쓸 값
     * @returns {void}
     */
    const fillSelect = (id, vals, labelOf, dflt) => {
      const el = $(id);
      if (!el) return;
      const cur = el.value || dflt;
      el.innerHTML = vals.map((v) => `<option value="${v}">${escapeHtml(labelOf(v))}</option>`).join("");
      el.value = cur;
      if (!el.value) el.value = dflt;
    };
    /**
     * 갱신 주기·알림 자동 숨김 select 를 현재 언어 단위로 채운다.
     * @returns {void}
     * @see fillSelect
     */
    const fillSelects = () => {
      fillSelect("in-interval", [1, 3, 5, 10, 15, 30, 60], (v) => (v === 60 ? t("settings.unit.hour", { n: 1 }) : t("settings.unit.min", { n: v })), "5");
      fillSelect("in-auto-hide", [0, 5, 10, 20, 30, 60], (v) => (v === 0 ? t("settings.off") : v === 60 ? t("settings.unit.min", { n: 1 }) : t("settings.unit.sec", { n: v })), "30");
    };
    applyText();
    fillSelects();
    /** 마지막으로 읽은 get_config 결과(언어를 바꿀 때 상태 문구를 다시 그리는 데 씀). */
    let cfgState = null;
    /** 서비스별 마지막 훅 상태(언어를 바꿀 때 알약을 다시 그리는 데 씀). */
    const hookState = {};
    const locNow = $("loc-now"), locQ = $("in-loc-q"), locRes = $("loc-res");
    if (locNow && locQ && typeof meowLocation === "function") {
      /**
       * "지금: 위치" 줄 갱신.
       * 현재 사무실 위치(meowLocation)의 이름을 loc.now 문구로 표시.
       * @returns {void}
       * @see meowLocation (common.js)
       */
      const showNow = () => { const c = meowLocation(); locNow.textContent = t("loc.now", { name: c.name }); };
      /**
       * 사무실 위치를 고르면 바로 저장하고 화면을 정리.
       * setMeowLocation 으로 저장 → 현재 위치 표시 갱신 → 검색 결과·입력 비움 → 토스트. 저장 단추와 별개로 즉시 적용.
       * @param {string} id "auto" | "custom"
       * @param {Place} [place] custom 일 때 { name, lat, lon, tz }
       * @returns {void}
       * @see setMeowLocation, meowLocation
       */
      const pick = (id, place) => {
        setMeowLocation(id, place);
        showNow();
        locRes.hidden = true; locQ.value = "";
        toast(t("loc.changed", { name: meowLocation().name }));
      };
      showNow();
      window.addEventListener("meow-location", showNow);
      window.addEventListener("meow-lang", showNow); // 도시 이름이 언어를 따름
      let timer = null, seq = 0, found = [];
      /**
       * 도시 검색 입력 처리(디바운스 300ms).
       * 두 글자 미만이면 결과를 숨기고, 아니면 300ms 뒤 MeowWeather.searchPlace 로 찾아 목록을 그린다. 늦게 온 이전 응답은 seq 번호로 버린다.
       * @returns {void}
       * @see MeowWeather.searchPlace
       */
      locQ.addEventListener("input", () => {
        clearTimeout(timer);
        const q = locQ.value.trim();
        if (q.length < 2) { locRes.hidden = true; return; }
        timer = setTimeout(async () => {
          const my = ++seq;
          try {
            found = await MeowWeather.searchPlace(q);
            if (my !== seq) return;
            locRes.innerHTML = found.length
              ? found.map((p, i) => `<button type="button" class="loc-item" data-i="${i}"><b>${escapeHtml(p.name)}</b><small>${escapeHtml(p.label)} · ${escapeHtml(p.tz)}</small></button>`).join("")
              : `<div class="loc-empty">${escapeHtml(t("loc.search.empty"))}</div>`;
          } catch (_) {
            if (my !== seq) return;
            found = [];
            locRes.innerHTML = `<div class="loc-empty">${escapeHtml(t("loc.search.fail"))}</div>`;
          }
          locRes.hidden = false;
        }, 300);
      });
      /**
       * 도시 검색 입력의 키 처리.
       * Enter 는 첫 결과를 선택, Escape 는 결과 목록을 닫는다.
       * @param {KeyboardEvent} e 키 이벤트
       * @returns {void}
       * @see pick
       */
      locQ.addEventListener("keydown", (e) => {
        if (e.key === "Enter" && found.length && !locRes.hidden) { e.preventDefault(); const p = found[0]; pick("custom", { name: p.label, lat: p.lat, lon: p.lon, tz: p.tz }); }
        if (e.key === "Escape") locRes.hidden = true;
      });
      /**
       * 검색 결과 항목 클릭 → 그 장소를 선택.
       * data-i 로 found 배열의 항목을 찾아 pick("custom", …).
       * @param {MouseEvent} e 클릭 이벤트
       * @returns {void}
       * @see pick
       */
      locRes.addEventListener("click", (e) => {
        const b = e.target.closest("[data-i]");
        if (!b) return;
        const p = found[+b.dataset.i];
        if (p) pick("custom", { name: p.label, lat: p.lat, lon: p.lon, tz: p.tz });
      });
      $("btn-loc-auto").addEventListener("click", () => pick("auto"));
      /**
       * [현재 위치로] 단추: 브라우저 위치 → 시간대 조회 → 저장.
       * geolocation 으로 좌표를 받고(제한 12초) MeowWeather.timezoneAt 으로 시간대를 구한다(실패하면 컴퓨터 시간대). 위치 서비스가 없거나 거부되면 토스트.
       * @returns {void}
       * @see MeowWeather.timezoneAt, pick
       */
      $("btn-loc-cur").addEventListener("click", () => {
        if (!navigator.geolocation) return toast(t("loc.current.fail"));
        navigator.geolocation.getCurrentPosition(async (pos) => {
          const lat = +pos.coords.latitude.toFixed(4), lon = +pos.coords.longitude.toFixed(4);
          const tz = (await MeowWeather.timezoneAt(lat, lon)) || Intl.DateTimeFormat().resolvedOptions().timeZone;
          pick("custom", { name: `${t("loc.current.name")} (${lat.toFixed(2)}, ${lon.toFixed(2)})`, lat, lon, tz });
        }, () => toast(t("loc.current.fail")), { timeout: 12000, maximumAge: 600000 });
      });
    }
    /**
     * 설정 하단 연결 상태 문구 표시.
     * text 가 비면 지우고, 있으면 점 + 이스케이프한 문구를 넣는다.
     * @param {string} text 표시할 문구(빈 문자열이면 지움)
     * @param {string} [cls] 상태 CSS 클래스("ok" | "err")
     * @returns {void}
     */
    function setConn(text, cls) {
      const el = $("conn");
      el.className = "conn-state" + (cls ? " " + cls : "");
      el.innerHTML = text ? `<i class="dot"></i>${escapeHtml(text)}` : "";
    }
    // 다른 AI 서비스(ChatGPT·Antigravity): 연결 상태·계정·한도 표시, "사무실에 표시" 켜고 끄기 (localStorage meow.provider.<이름>)
    const PV = ["chatgpt", "antigravity"];
    /**
     * 이 서비스를 "사무실에 표시"로 켜 뒀는지(화면 사본, 기본 꺼짐).
     * @param {string} n 서비스 이름("chatgpt" | "antigravity")
     * @returns {boolean} 켜짐 여부
     * @see meowProviders.on (common.js)
     */
    const pvOn = (n) => { try { return localStorage.getItem("meow.provider." + n) === "on"; } catch (_) { return false; } }; // 기본 꺼짐
    for (const n of PV) {
      const sw = $(`pv-${n}-on`);
      if (!sw) continue;
      sw.checked = pvOn(n);
      /**
       * "사무실에 표시" 스위치 변경 처리.
       * meowProviders.set 으로 저장(실패 시 토스트), 같은 창의 오피스가 바로 다시 조회하도록 storage 이벤트를 흉내 내 보낸 뒤 서비스 상태를 새로 그린다.
       * @returns {Promise<void>}
       * @see meowProviders.set, refreshProviders
       */
      sw.addEventListener("change", async () => {
        try { await meowProviders.set(n, sw.checked); } catch (e) { toast(t("settings.toast.save_fail", { err: e })); }
        window.dispatchEvent(new StorageEvent("storage", { key: "meow.provider." + n })); // 같은 창(오피스)도 바로 다시 조회
        refreshProviders();
        MeowOnboard.refresh();
      });
    }
    // 설치 → 로그인 → 연동: 각 서비스 페이지 맨 위 카드에 지금 단계의 단추 하나만. 단계 판정·진행은 MeowOnboard(onboard.js)
    const OB = { claude: "claude", chatgpt: "codex", antigravity: "antigravity" }; // 메뉴 이름 → 서비스
    /**
     * 맨 위 카드 세 장을 지금 단계로 그린다(상태 알약 · 제목·설명 · 단추 · 실패 이유). 상태를 아직 못 읽었으면(Tauri 밖) 숨긴다.
     * @returns {void}
     * @see MeowOnboard.view
     */
    function renderOnboard() {
      for (const [pane, id] of Object.entries(OB)) {
        const box = $("ob-" + pane), v = MeowOnboard.view(id);
        box.hidden = !v;
        if (!v) continue;
        const btn = v.btn ? `<button class="btn ${v.minor ? "btn-soft btn-sm" : "btn-primary"}" data-ob="${id}" style="white-space:nowrap;flex:none"${v.busy ? " disabled" : ""}${v.stage === "installing" ? " data-ob-run" : ""}>${escapeHtml(v.btn)}</button>` : "";
        const tail = v.detail ? `<br><code style="white-space:pre-wrap">${escapeHtml(v.detail.slice(-600))}</code>` : "";
        box.innerHTML = `<div class="card-top"><span class="state-pill${v.stage === "linked" ? " ok" : ""}"><i class="dot"></i>${escapeHtml(v.pill)}</span></div>
          <div class="set-row"><i class="ic ic-${v.stage === "not_installed" || v.stage === "installing" ? "download" : v.stage === "logged_out" || v.stage === "login" ? "key" : "plug"} row-ic"></i><div class="row-text"><b>${escapeHtml(v.title)}</b><small>${escapeHtml(v.desc)}</small></div>${btn}</div>
          ${v.err ? `<div class="note"><i class="ic ic-info"></i><span>${escapeHtml(v.err)}${tail}</span></div>` : ""}`;
      }
    }
    for (const pane of Object.keys(OB)) $("ob-" + pane).addEventListener("click", (e) => { const b = e.target.closest("[data-ob]"); if (b) MeowOnboard.act(b.dataset.ob); });
    MeowOnboard.on((ev, id) => {
      if (ev === "change") renderOnboard();
      else if (ev === "tick") { for (const [pane, sid] of Object.entries(OB)) { const b = $("ob-" + pane).querySelector("[data-ob-run]"); if (b) b.textContent = MeowOnboard.runText(sid); } }
      else if (ev === "linked" && id === "claude") { // 아래 스위치·알약도 방금 켠 연동에 맞춘다
        invoke("get_config").then((c) => { cfgState = c; $("in-permit").checked = !!c.permission_hook; syncAutoAllow(); paintCfg(); }).catch(() => {});
      } else if (ev === "linked") {
        const n = id === "codex" ? "chatgpt" : id;
        $(`pv-${n}-on`).checked = pvOn(n);
        refreshHook(n);
        refreshProviders();
      }
    });
    /**
     * 권한 요청 연동(공식 훅) 카드 상태 그리기.
     * 켜고 끄면 바로 훅 파일에 반영한다 (Claude 의 [저장] 방식과 달리 즉시 적용 — 파일 수정 결과를 바로 보여 주려고). 상태 알약·스위치·자동 수락·경로·신뢰/경로 갱신 안내를 맞춘다.
     * @param {string} n 서비스 이름("chatgpt" | "antigravity")
     * @param {ProviderHookState|null} st 훅 상태
     * @returns {void}
     * @see refreshHook, Tauri 명령 get_provider_hook · set_provider_hook
     */
    function renderHook(n, st) {
      const pill = $(`pvh-${n}-state`), on = $(`pvh-${n}-on`), auto = $(`pvh-${n}-auto`);
      if (!pill || !on) return;
      hookState[n] = st;
      const enabled = !!(st && st.enabled);
      on.checked = enabled;
      auto.checked = enabled && !!st.auto_allow;
      auto.disabled = !enabled;
      pill.className = "state-pill" + (enabled ? " ok" : "");
      pill.innerHTML = `<i class="dot"></i>${escapeHtml(t(enabled ? (st.stale ? "settings.pill.stale" : "settings.pill.connected") : st && st.installed ? "settings.pill.off_left" : "settings.pill.off"))}`;
      if (st && st.path) $(`pvh-${n}-path`).textContent = st.path;
      const trust = $(`pvh-${n}-trust`);
      if (trust) trust.hidden = !enabled;
      $(`pvh-${n}-stale`).hidden = !(enabled && st.stale);
    }
    /**
     * 서비스 훅 상태를 Rust 에서 받아 그린다.
     * Tauri 밖이거나 오류면 아무것도 안 한다.
     * @param {string} n 서비스 이름
     * @returns {Promise<void>}
     * @see get_provider_hook, renderHook
     */
    async function refreshHook(n) {
      if (!invoke) return;
      try { renderHook(n, await invoke("get_provider_hook", { name: n })); } catch (_) {}
    }
    /**
     * 위험한 설정을 켜기 전에 묻는 확인 창(설정 창 위). [켜기]면 true, [취소]·바깥 클릭·Esc 면 false.
     * window.confirm 은 macOS 웹뷰에서 뜨지 않을 수 있어 직접 그린다.
     * @param {string} title 제목
     * @param {string} body 설명 (글자 그대로 표시)
     * @returns {Promise<boolean>} 켜기로 했으면 true
     */
    function confirmRisk(title, body, ok = t("settings.confirm.on")) {
      return new Promise((resolve) => {
        const ov = document.createElement("div");
        ov.className = "overlay";
        ov.style.cssText = "position:fixed;z-index:60;pointer-events:auto"; // 오피스의 그림자 호스트는 pointer-events:none 이라 켜 주지 않으면 클릭이 창을 통과한다
        ov.innerHTML = `<div class="modal" role="alertdialog" aria-modal="true"><b style="font-size:14px"></b><p style="margin:10px 0 16px;font-size:12px;line-height:1.6;color:var(--text2);white-space:pre-line"></p><div style="display:flex;justify-content:flex-end;gap:8px"><button class="btn btn-soft" data-k="0">${escapeHtml(t("settings.confirm.cancel"))}</button><button class="btn btn-ghost" data-k="1">${escapeHtml(ok)}</button></div></div>`;
        ov.querySelector("b").textContent = title;
        ov.querySelector("p").textContent = body;
        const done = (ok) => { document.removeEventListener("keydown", onKey, true); ov.remove(); resolve(ok); };
        const onKey = (e) => { if (e.key === "Escape") { e.stopPropagation(); done(false); } };
        ov.addEventListener("click", (e) => { const k = e.target.closest("[data-k]"); if (k) done(k.dataset.k === "1"); else if (e.target === ov) done(false); });
        document.addEventListener("keydown", onKey, true);
        $("settings").parentNode.appendChild(ov); // 설정 화면과 같은 (그림자) DOM — 설정 스타일이 적용되게
        ov.querySelector('[data-k="0"]').focus();
      });
    }
    /** 자동 수락을 켤 때 확인 창에 보이는 경고(그때그때 현재 언어로) */
    const autoAllowWarn = () => t("settings.autoallow.warn");
    $("in-auto-allow").addEventListener("change", async () => {
      const sw = $("in-auto-allow"); // 그림자 DOM 에선 이벤트가 끝나면 e.target 이 비워지므로 요소를 직접 잡는다
      if (!sw.checked) return;
      if (!(await confirmRisk(t("settings.autoallow.confirm.title"), autoAllowWarn()))) sw.checked = false;
    });
    for (const n of PV) {
      const on = $(`pvh-${n}-on`), auto = $(`pvh-${n}-auto`);
      if (!on) continue;
      /**
       * 훅 연동 스위치(켬/자동 수락) 변경을 훅 파일에 적용.
       * 두 스위치를 잠그고 set_provider_hook 호출 → 결과로 카드를 그리고 토스트(경고·ChatGPT 는 신뢰 안내). 실패하면 revert() 로 스위치를 되돌리고 상태를 다시 읽는다.
       * @param {function():void} revert 실패 시 스위치를 되돌리는 함수
       * @returns {Promise<void>}
       * @see set_provider_hook, renderHook, refreshHook
       */
      const apply = async (revert) => {
        on.disabled = auto.disabled = true;
        try {
          const st = await invoke("set_provider_hook", { name: n, enabled: on.checked, autoAllow: auto.checked });
          renderHook(n, st);
          toast(st.warning ? st.warning : on.checked ? (n === "chatgpt" ? t("settings.toast.linked.trust") : t("settings.toast.linked")) : t("settings.toast.unlinked"));
        } catch (e) {
          revert();
          toast(t("settings.toast.apply_fail", { err: e }));
          await refreshHook(n);
        }
        on.disabled = false;
        auto.disabled = !on.checked;
        MeowOnboard.refresh();
      };
      on.addEventListener("change", () => apply(() => { on.checked = !on.checked; }));
      auto.addEventListener("change", async () => {
        if (auto.checked && !(await confirmRisk(t("settings.autoallow.confirm.title2"), autoAllowWarn()))) { auto.checked = false; return; }
        apply(() => { auto.checked = !auto.checked; });
      });
    }
    // 로그인 안내: 켜 둔 서비스의 로그인이 만료됐을 때, Antigravity 는 IDE 가 꺼져 있을 때 보인다(로그인 안 됨은 맨 위 카드가 맡는다). 버튼을 눌러야만 실행 (자동 실행 없음)
    /** 안내가 달라지는 상태 열쇠(연결 상태 + IDE 꺼짐) — 실행 뒤 이 값이 바뀌면 다시 그린다 */
    const pvKey = (s) => `${s && s.state}:${!!(s && s.app_closed)}`;
    /**
     * 로그인 안내 상자 표시.
     * run 이 있으면(IDE 꺼짐) [Antigravity 앱 열기] 로 provider_login 을, 없으면(로그인 만료) [로그인] 으로 다른 화면과 같은 로그인 흐름(MeowOnboard.login)을 실행하고,
     * 4초마다(최대 3분) 서비스 상태를 읽어 바뀌면 카드를 다시 그린다(사용자가 새로고침하지 않아도 안내가 사라지게). 4초 뒤 단추를 푼다.
     * @param {string} n 서비스 이름
     * @param {string} head 머리 문구(번역된 글)
     * @param {string} run 앱 열기 설명 사전 키(로그인 안내면 빈 문자열)
     * @param {string} was 지금 상태 열쇠(pvKey) — 이 값에서 바뀌면 다시 그린다
     * @returns {void}
     * @see MeowOnboard.login, Tauri 명령 provider_login, get_provider, refreshProviders
     */
    function showLoginGuide(n, head, run, was) {
      const box = $(`pv-${n}-login`);
      if (!box) return;
      box.hidden = false;
      box.innerHTML = `<b>${escapeHtml(head)}</b><p>${escapeHtml(t(run || "onboard.login.desc"))}</p><button class="btn btn-primary btn-sm" data-pv-login="${n}">${escapeHtml(run ? t("settings.login.agy.btn") : t("chat.new.login"))}</button><small class="pv-login-msg"></small>`;
      box.querySelector("button").addEventListener("click", async (ev) => {
        const b = ev.currentTarget, msg = box.querySelector(".pv-login-msg");
        b.disabled = true;
        try {
          const kind = run ? await invoke("provider_login", { name: n }) : await MeowOnboard.login(OB[n]);
          msg.textContent = kind ? t(kind === "cli" ? "settings.login.cli" : "settings.login.app") : (MeowOnboard.view(OB[n]) || {}).err || ""; // 열지 못한 이유는 흐름이 갖고 있다
          const t0 = Date.now();
          const iv = setInterval(async () => {
            if (!b.isConnected || Date.now() - t0 > 180e3) return clearInterval(iv); // 카드가 다시 그려졌거나 시간 초과
            const s = await invoke("get_provider", { name: n }).catch(() => null);
            if (s && pvKey(s) !== was) { clearInterval(iv); refreshProviders(); }
          }, 4000);
        } catch (e) { msg.textContent = t("settings.login.fail", { err: e }); }
        setTimeout(() => { b.disabled = false; }, 4000);
      });
    }
    /**
     * ChatGPT·Antigravity 연결 상태·계정·한도 카드를 새로 그린다.
     * 꺼진 서비스는 아무것도 읽지 않고 "꺼짐". 켜진 서비스는 get_provider 스냅샷으로 알약·사이드 상태·정보 줄(계정·요금제·한도·진행 중 세션·참고)을 그리고, 설치돼 있는데 로그아웃·만료면 로그인 안내를 띄운다.
     * @returns {Promise<void>}
     * @see Tauri 명령 get_provider, pvOn, showLoginGuide
     */
    async function refreshProviders() {
      if (!invoke) return;
      await Promise.all(PV.map(async (n) => {
        const pill = $(`pv-${n}-state`), info = $(`pv-${n}-info`), nav = $(`nav-${n}-state`), login = $(`pv-${n}-login`), hint = $(`pv-${n}-webhint`);
        if (!pill) return;
        if (login) { login.hidden = true; login.innerHTML = ""; }
        if (hint) hint.hidden = true;
        if (!pvOn(n)) {
          // 꺼져 있으면 로그인 정보를 읽지도, 네트워크에 묻지도 않는다
          // 웹만 쓰는 사용자는 연동을 켜지 않으므로, 꺼진 상태에서도 웹 안내를 보인다
          if (hint) hint.hidden = false;
          pill.className = "state-pill";
          pill.innerHTML = `<i class="dot"></i>${escapeHtml(t("settings.pill.off"))}`;
          if (nav) { nav.textContent = ""; nav.className = "nav-state"; }
          info.innerHTML = "";
          return;
        }
        let snap = null;
        try { snap = await invoke("get_provider", { name: n }); } catch (_) {}
        const st = (snap && snap.state) || "not_installed";
        const ok = st === "connected" || st === "degraded";
        pill.className = "state-pill" + (ok ? " ok" : "");
        pill.innerHTML = `<i class="dot"></i>${escapeHtml(I18N.t("conn." + st))}`;
        if (nav) { nav.textContent = ok ? t("settings.nav.linked") : st === "not_installed" ? "" : t("settings.nav.signin"); nav.className = "nav-state" + (ok ? "" : " soon"); }
        if (hint) hint.hidden = st !== "not_installed";
        const rows = [];
        if (snap && snap.account) rows.push([t("settings.pv.account"), snap.account]);
        if (snap && snap.plan) rows.push([t("settings.pv.plan"), snap.plan]);
        for (const l of (snap && snap.limits) || []) if (l.percent != null) rows.push([l.label || l.kind, t("settings.pv.used", { pct: Math.round(l.percent) })]);
        if (snap) rows.push([t("settings.pv.sessions"), t("settings.pv.running", { n: (snap.sessions || []).filter((x) => x.status).length })]);
        if (snap && snap.error) rows.push([t("settings.pv.note"), snap.error]);
        info.innerHTML = rows.map(([k, v]) => `<div><span>${escapeHtml(k)}</span><b>${escapeHtml(v)}</b></div>`).join("");
        if (st === "expired") showLoginGuide(n, t("settings.login.expired"), "", pvKey(snap));
        else if (snap && snap.app_closed) showLoginGuide(n, snap.error, "settings.login.agy.run", pvKey(snap)); // Antigravity IDE 가 꺼져 있어 한도를 못 읽음 → [Antigravity 열기]
      }));
    }
    /**
     * 설정 열기.
     * 서비스 훅·연동 사본을 설정 파일 기준으로 맞추고, get_config 결과(Cfg)로 모든 입력·표시를 채운 뒤 지정한 메뉴(기본 일반)로 보이게 한다. 설정을 못 읽으면 API 설정 저장은 건드리지 않도록 apiCfgLoaded=false 로 둔다.
     * @param {string} [pane="general"] 메뉴 이름(general|alerts|claude|chatgpt|antigravity|info), report 면 정보 메뉴에 로그 보내기 작성 칸을 펼쳐 연다(오피스 위쪽 신고 단추)
     * @returns {Promise<void>}
     * @see Tauri 명령 get_config, refreshHook, refreshProviders, renderKinds, syncAutoAllow, syncApiKey, setSideStatus, setSettingsPane
     */
    async function openSettings(pane) {
      syncLangSelect();
      // 연동 켬 여부는 설정 파일 기준으로 맞춘 뒤 표시
      for (const n of PV) refreshHook(n);
      MeowOnboard.refresh();
      meowProviders.sync().then(() => { for (const n of PV) { const sw = $(`pv-${n}-on`); if (sw) sw.checked = pvOn(n); } refreshProviders(); });
      refreshWeb();
      refreshSlack();
      apiCfgLoaded = false;
      if (invoke) {
        try {
          const c = await invoke("get_config");
          cfgState = c;
          apiCfgLoaded = true;
          const sel = $("in-interval");
          sel.value = String(c.refresh_interval_minutes || 5);
          if (!sel.value) sel.value = "5"; // 프리셋에 없는 값이면 기본
          $("in-autostart").checked = !!c.autostart;
          renderKinds(c.alert_kinds || [], c.muted_alert_kinds || []);
          const hide = $("in-auto-hide");
          hide.value = String(c.alert_auto_hide_seconds ?? 30);
          if (!hide.value) hide.value = "30"; // 프리셋에 없는 값이면 기본
          $("in-permit").checked = !!c.permission_hook;
          $("in-auto-allow").checked = !!c.auto_allow;
          $("in-reply-hold").checked = !!c.reply_hold;
          syncAutoAllow();
          $("in-desktop").checked = !!c.open_in_desktop;
          $("in-on-top").checked = !!c.panel_on_top;
          apiKeySet = !!c.api_key_set;
          apiClear = false;
          $("in-api-key").value = "";
          $("in-api-alloc").value = c.api_allocated_usd > 0 ? String(c.api_allocated_usd) : "";
          syncApiKey();
          $("app-version").textContent = c.version || "—";
          $("side-version").textContent = c.version || "—";
          $("sys-os").textContent = c.os || "—";
          $("sys-arch").textContent = c.arch || "—";
          $("claude-dir").textContent = c.claude_dir;
          $("hook-addr").textContent = `127.0.0.1:${c.hook_port}`;
          $("config-path").textContent = c.config_path;
          paintCfg();
        } catch (_) {}
      }
      setConn("", "");
      setSideStatus();
      setSettingsPane(pane === "report" ? "info" : pane || "general");
      dropEl.hidden = false;
      if (pane === "report" && logSend.hidden) $("btn-log-open-send").click();
    }
    /**
     * 설정값(get_config)에 따라 달라지는 문구를 현재 언어로 그린다: 데스크톱 앱 안내·Claude 메뉴 상태·Claude Code 연동 알약.
     * 설정을 아직 못 읽었으면(미리보기) 기본 문구. 언어가 바뀌면 다시 부른다.
     * @returns {void}
     * @see cfgState, openSettings
     */
    function paintCfg() {
      const c = cfgState;
      const on = !!(c && c.permission_hook);
      $("desktop-hint").textContent = t(c && !c.desktop_app ? "settings.desktop.hint.off" : "settings.desktop.hint.on");
      paintClaudeNav(on);
      const hs = $("hook-state");
      hs.className = "state-pill" + (on ? " ok" : "");
      hs.innerHTML = `<i class="dot"></i>${escapeHtml(t(on ? "settings.pill.connected" : "settings.pill.disconnected"))}`;
    }
    /**
     * 왼쪽 메뉴 Claude 옆 표시: 마지막 플랜 조회가 실패했으면 "확인 필요"(빨강), 아니면 권한 연동이 켜져 있을 때 "연동".
     * 예전에는 메뉴 맨 아래 따로 떠서 무엇의 상태인지 알 수 없었다(슬랙 상태로 오해).
     * @param {boolean} [hook] 권한 연동 켜짐(없으면 cfgState 로)
     * @returns {void}
     * @see opts.getPlan
     */
    function paintClaudeNav(hook = !!(cfgState && cfgState.permission_hook)) {
      const lastPlan = opts.getPlan ? opts.getPlan() : null;
      const st = lastPlan?.state;
      const ok = st ? st === "connected" : !!lastPlan?.plan;
      const err = !ok && (!!st || !!lastPlan?.error);
      const el = $("nav-claude-state");
      el.classList.toggle("err", err);
      el.textContent = err ? t("settings.nav.check") : hook ? t("settings.nav.linked") : "";
    }
    const setSideStatus = () => paintClaudeNav();
    /**
     * 웹 서비스 장애 알림 카드(알림 메뉴)를 새로 그린다.
     * Rust get_web_services 결과로 서비스마다 로고·계정·상태 문구·[웹에서 열기]·스위치 한 줄. Claude 는 항상 확인이라 스위치가 잠겨 있다.
     * @returns {Promise<void>}
     * @see Tauri 명령 get_web_services
     */
    async function refreshWeb() {
      const box = $("web-status-rows");
      if (!box) return;
      const list = invoke ? await invoke("get_web_services").catch(() => []) : [];
      const tr = (k, p) => I18N.t(k, p);
      box.innerHTML = list.map((w) => {
        const sub = w.issue ? tr("web.row.issue", { detail: w.issue.detail }) : !w.alertable ? tr("web.row.always") : !w.alerts_on ? tr("web.row.off") : !w.checked ? tr("web.state.checking") : tr("web.row.ok");
        return `<div class="set-row kind-row">
          <i class="svc-logo svc-${escapeHtml(w.id)} row-ic"></i>
          <div class="row-text"><b>${escapeHtml(w.label)}<span class="tag tag-app">${escapeHtml(w.account)}</span></b><small>${escapeHtml(sub)}</small></div>
          <button type="button" class="btn btn-soft btn-sm" data-web-open="${escapeHtml(w.url)}">${escapeHtml(tr("web.open"))}</button>
          <input type="checkbox" class="switch" data-web-alert="${escapeHtml(w.id)}" ${w.alerts_on ? "checked" : ""} ${w.alertable ? "" : "disabled"} />
        </div>`;
      }).join("");
    }
    const webBox = $("web-status-rows");
    if (webBox) {
      /**
       * [웹에서 열기] 단추 → open_url (허용된 주소만 Rust 가 연다).
       * @param {MouseEvent} e 클릭 이벤트
       * @returns {void}
       */
      webBox.addEventListener("click", (e) => {
        const b = e.target.closest("[data-web-open]");
        if (b && invoke) invoke("open_url", { url: b.dataset.webOpen }).catch((err) => toast(String(err)));
      });
      /**
       * 웹 서비스 스위치 → set_web_status_alert 로 바로 저장 (연동 스위치와 같은 방식, [저장] 단추와 무관).
       * 실패하면 스위치를 되돌리고 알린다.
       * @param {Event} e change 이벤트
       * @returns {Promise<void>}
       */
      webBox.addEventListener("change", async (e) => {
        const el = e.target.closest("[data-web-alert]");
        if (!el || !invoke) return;
        try {
          await invoke("set_web_status_alert", { name: el.dataset.webAlert, on: el.checked });
          toast(I18N.t(el.checked ? "web.on.toast" : "web.off.toast"));
          refreshWeb();
        } catch (err) {
          el.checked = !el.checked;
          toast(I18N.t("web.save.fail", { err }));
        }
      });
    }
    // 알림 종류 토글 목록 — 종류 정의(이름·설명·출처)는 Rust(alerts::KINDS)에서 받아 그대로 그림. 켬 = 알림 창에 띄움.
    // 아이콘·출처 뱃지만 화면 쪽 표시 정보.
    const KIND_ICONS = {
      local_done: "message-done",
      local_input: "message-question",
      agent: "bot",
      codex_done: "message-done",
      agy_done: "message-done",
      remote_input: "message-question",
      remote_review: "pull-request",
      update: "download",
      status: "activity",
    };
    const KIND_ORIGINS = {
      local: ORIGIN_BADGES.local,
      remote: { get label() { return t("settings.kinds.origin.remote"); }, cls: "tag-remote" }, // 언어가 바뀌어도 그릴 때마다 새 문구
      app: { get label() { return t("settings.kinds.origin.app"); }, cls: "tag-app" },
    };
    /**
     * 알림 종류 토글 목록 그리기.
     * 종류마다 아이콘·이름·출처 뱃지·설명·스위치 한 줄. 끈 종류(muted)는 체크 해제. 훅이 필요한 종류는 data-hook=1.
     * @param {AlertKind[]} kinds 종류 정의(Rust alerts::KINDS)
     * @param {string[]} muted 끈 종류 id
     * @returns {void}
     * @see KIND_ICONS, KIND_ORIGINS, mutedKinds
     */
    function renderKinds(kinds, muted) {
      $("alert-kinds").innerHTML = kinds
        .map((k) => {
          const o = KIND_ORIGINS[k.origin];
          return `<label class="set-row kind-row" data-hook="${k.needs_hook ? 1 : 0}">
            <i class="ic ic-${KIND_ICONS[k.id] || "bell"} row-ic"></i>
            <div class="row-text"><b>${escapeHtml(k.label)}${o ? `<span class="tag ${o.cls}">${o.label}</span>` : ""}</b><small>${escapeHtml(k.desc || "")}</small></div>
            <input type="checkbox" class="switch" value="${escapeHtml(k.id)}"${muted.includes(k.id) ? "" : " checked"} />
          </label>`;
        })
        .join("");
    }
    /**
     * 체크 해제된(끈) 알림 종류 id 목록.
     * @returns {string[]} 끈 종류 id
     * @see save_config 의 mutedAlertKinds
     */
    const mutedKinds = () => [...$("alert-kinds").querySelectorAll("input:not(:checked)")].map((i) => i.value);
    /**
     * 권한 요청 연동 상태에 맞춰 의존 스위치 활성/비활성·안내 표시.
     * 자동 수락·로컬/에이전트 알림은 권한 요청 연동(훅)이 켜져 있어야 의미가 있음.
     * @returns {void}
     */
    function syncAutoAllow() {
      $("in-auto-allow").disabled = !$("in-permit").checked;
      $("in-reply-hold").disabled = !$("in-permit").checked;
      for (const el of $("alert-kinds").querySelectorAll('[data-hook="1"] input')) el.disabled = !$("in-permit").checked;
      $("kinds-hook-note").hidden = $("in-permit").checked;
    }
    $("in-permit").addEventListener("change", syncAutoAllow);
    // 설정 메뉴 — 열 때마다 "일반"부터.
    // API 크레딧 설정: 키는 화면에 다시 보내지 않음 — 비워 두면 그대로, [키 삭제] 후 저장하면 지움.
    let apiKeySet = false;
    let apiClear = false;
    let apiCfgLoaded = false; // 설정을 못 읽었으면 저장 때 API 설정은 건드리지 않음(빈 입력으로 덮어쓰기 방지)
    /**
     * Admin API 키 입력·상태 알약 표시 맞추기.
     * 저장된 키(apiKeySet)와 삭제 예정(apiClear)에 따라 입력 안내문·[키 삭제] 단추·알약 문구를 정한다.
     * @param {string} [text] 알약에 쓸 문구(없으면 상태에 따라 자동)
     * @param {boolean} [ok] 알약을 "ok" 색으로 할지(없으면 저장돼 있는지)
     * @returns {void}
     * @see validate_api_key
     */
    function syncApiKey(text, ok) {
      const has = apiKeySet && !apiClear;
      $("in-api-key").placeholder = apiClear ? t("settings.apikey.ph.delete") : has ? t("settings.apikey.ph.saved") : "sk-ant-admin...";
      $("btn-api-clear").hidden = !has;
      const st = $("api-key-state");
      st.className = "state-pill" + ((ok ?? has) ? " ok" : "");
      st.innerHTML = `<i class="dot"></i>${escapeHtml(text || t(apiClear ? "settings.pill.delete_pending" : has ? "settings.pill.saved" : "settings.pill.nokey"))}`;
    }
    /**
     * [키 삭제]: 저장 때 키를 지우도록 표시.
     * apiClear 를 켜고 입력을 비운 뒤 알약을 "삭제 예정"으로.
     * @returns {void}
     * @see syncApiKey
     */
    $("btn-api-clear").addEventListener("click", () => {
      apiClear = true;
      $("in-api-key").value = "";
      syncApiKey();
    });
    /**
     * 키 입력 시 삭제 예정을 취소하고 상태를 다시 그린다.
     * @returns {void}
     * @see syncApiKey
     */
    $("in-api-key").addEventListener("input", () => {
      if ($("in-api-key").value) apiClear = false;
      syncApiKey();
    });
    /**
     * [검증]: 입력한 키를 validate_api_key 로 확인.
     * 입력이 비어 있고 저장된 키도 없으면 안내만. 확인 중 → 연결됨 / 오류 문구를 알약에 표시한다.
     * @returns {Promise<void>}
     * @see Tauri 명령 validate_api_key, syncApiKey
     */
    $("btn-api-validate").addEventListener("click", async () => {
      if (!invoke) return;
      const key = $("in-api-key").value.trim();
      if (!key && (!apiKeySet || apiClear)) return syncApiKey(t("settings.apikey.enter"), false);
      syncApiKey(t("settings.apikey.checking"), false);
      try {
        await invoke("validate_api_key", { key });
        syncApiKey(t("settings.pill.connected"), true);
      } catch (e) {
        syncApiKey(String(e), false);
      }
    });

    // ── 연동 › Slack: 슬랙 앱 만들기 → 토큰 두 개 → 주인 확인(6자리 코드 DM) → 연결됨. 단계는 slack_status(Rust slack::Status)가 정한다 ──
    let slackSt = null, slackEdit = false, slackMsg = "", slackBusy = false;
    /**
     * Slack 페이지를 지금 단계로 그린다(상태를 못 읽었으면 — Tauri 밖 — 처음 단계의 모습).
     * 단계: 토큰 없음(또는 [토큰 바꾸기]) = 앱 만들기 + 토큰 칸 / 개발 빌드 = 이번 실행에서 연결 / 주인 없음 = 6자리 코드 / 그 밖 = 워크스페이스·주인.
     * @returns {void}
     * @see Tauri 명령 slack_status · slack_pair, 이벤트 slack
     */
    function paintSlack() {
      const st = slackSt || { state: "off", tokens: false };
      const live = st.state === "online";
      const pillText = st.hold ? t("slack.pill.hold") : !st.tokens ? t("slack.pill.off") : live ? t("slack.pill.online", { team: st.team || "Slack" }) + (st.bot ? " · " + st.bot : "") : st.state === "auth_failed" ? t("slack.pill.auth") : st.state === "connecting" ? t("slack.pill.connecting") : t("slack.pill.retry");
      const pill = `<div class="card-top"><span class="state-pill${live ? " ok" : ""}"><i class="dot"></i>${escapeHtml(pillText)}</span></div>`;
      const row = (ic, title, desc, tail = "") => `<div class="set-row"><i class="ic ic-${ic} row-ic"></i><div class="row-text"><b>${escapeHtml(title)}</b><small>${escapeHtml(desc)}</small></div>${tail}</div>`;
      const btn = (act, label, cls = "btn-soft btn-sm") => `<button class="btn ${cls}" data-slack="${act}" style="white-space:nowrap;flex:none"${slackBusy ? " disabled" : ""}>${escapeHtml(label)}</button>`;
      const note = (text) => `<div class="note"><i class="ic ic-info"></i><span>${escapeHtml(text)}</span></div>`;
      $("nav-slack-state").textContent = live && st.owner ? t("settings.nav.linked") : "";
      let html;
      if (!st.tokens || slackEdit) {
        html = `<div class="set-card">${pill}${row("plug", t("slack.create.title"), t("slack.create.desc"), btn("create", t("slack.create.btn"), "btn-primary"))}
            <div class="slack-form"><input class="input" id="in-slack-name" maxlength="35" autocomplete="off" spellcheck="false" placeholder="${escapeHtml(t("slack.create.name"))}" /><input class="input" id="in-slack-botname" maxlength="35" autocomplete="off" spellcheck="false" placeholder="${escapeHtml(t("slack.create.bot"))}" /></div>
            <div class="slack-sub"><small>${escapeHtml(t("slack.create.name_note"))}</small></div>
            <div class="slack-sub"><small>${escapeHtml(t("slack.create.paste"))}</small><span class="slack-btns">${btn("yaml", t("slack.copy.yaml"))}${btn("json", t("slack.copy.json"))}</span></div></div>
          <div class="set-card">${row("key", t("slack.tokens.title"), t("slack.tokens.desc"), btn("tokens", t("slack.tokens.open")))}
            <div class="slack-form">
              <input class="input" id="in-slack-bot" type="password" autocomplete="off" spellcheck="false" placeholder="${escapeHtml(t("slack.token.bot"))}" />
              <input class="input" id="in-slack-app" type="password" autocomplete="off" spellcheck="false" placeholder="${escapeHtml(t("slack.token.app"))}" />
              <div class="slack-btns">${btn("save", slackBusy ? t("slack.token.checking") : t("slack.tokens.save"), "btn-primary")}${slackEdit ? btn("cancel", t("settings.confirm.cancel")) : ""}</div>
            </div>${slackMsg ? note(slackMsg) : ""}</div>`;
      } else if (st.hold) {
        html = `<div class="set-card">${pill}${row("plug", t("slack.hold.title"), t("slack.hold.desc"), btn("connect", t("slack.hold.btn"), "btn-primary"))}</div>`;
      } else {
        const state = st.state === "auth_failed" ? note(t("slack.state.auth")) : !live ? note(t("slack.state.retry")) : st.multi ? note(t("slack.multi")) : "";
        const owner = st.owner
          ? row("shield-check", t("slack.owner.title"), t("slack.owner.desc", { name: st.owner_name || st.owner }), btn("pair", t("slack.owner.redo")))
          : row("shield-check", t("slack.pair.title"), t("slack.pair.desc", { bot: st.bot || "Meowffice" }));
        const code = st.pair ? `<div class="slack-code" aria-label="${escapeHtml(st.pair)}"><span>${escapeHtml(st.pair)}</span><button type="button" class="slack-copy" data-slack="copycode" title="${escapeHtml(t("slack.pair.copy"))}" aria-label="${escapeHtml(t("slack.pair.copy"))}"><i class="ic ic-copy"></i></button></div>` : st.owner ? "" : `<div class="slack-sub"><small>${escapeHtml(t("slack.pair.wait"))}</small></div>`;
        html = `<div class="set-card">${pill}${state}${owner}${code}</div>
          <div class="slack-btns slack-foot">${btn("edit", t("slack.tokens.change"))}${btn("disconnect", t("slack.disconnect"), "btn-ghost btn-sm")}</div>`;
        // 주인을 아직 안 정했으면 연결되는 대로 코드를 받아 둔다(누를 단추가 없게)
        if (invoke && live && !st.owner && !st.pair) invoke("slack_pair").catch(() => {});
      }
      const keep = ["in-slack-bot", "in-slack-app", "in-slack-name", "in-slack-botname"].map((id) => ($(id) ? $(id).value : "")); // 다시 그려도 쓰던 글은 남긴다
      $("slack-body").innerHTML = html;
      ["in-slack-bot", "in-slack-app", "in-slack-name", "in-slack-botname"].forEach((id, i) => { if ($(id)) $(id).value = keep[i]; });
      // 슬랙 봇 표시 이름은 영문·숫자·공백·. - _ 만 된다: 다른 글자는 치는 대로 빼고 알려 준다
      const bn = $("in-slack-botname");
      if (bn) bn.addEventListener("input", () => { const v = bn.value.replace(/[^A-Za-z0-9 ._-]/g, ""); if (v !== bn.value) { bn.value = v; toast(t("slack.create.bot_ascii")); } });
    }
    /**
     * 연결 사정을 다시 읽어 그린다.
     * @returns {Promise<void>}
     */
    async function refreshSlack() {
      if (invoke) { try { slackSt = await invoke("slack_status"); } catch (_) { /* 옛 앱: 처음 단계로 보인다 */ } }
      paintSlack();
    }
    /**
     * Slack 페이지의 단추: 앱 만들기·매니페스트 복사·토큰 저장·주인 다시 정하기·연결 끊기(확인 뒤).
     * @param {MouseEvent} e 클릭 이벤트
     * @returns {Promise<void>}
     * @see Tauri 명령 slack_open · slack_manifest · slack_save_tokens · slack_connect · slack_pair · slack_disconnect
     */
    $("slack-body").addEventListener("click", async (e) => {
      const b = e.target.closest("[data-slack]");
      if (!b || !invoke) return;
      const act = b.dataset.slack;
      try {
        // 한 워크스페이스에 여럿이 각자 앱을 만들 때 멘션이 겹치지 않게: 앱 이름·봇 이름
        const appName = $("in-slack-name") ? $("in-slack-name").value.trim() : "", botName = $("in-slack-botname") ? $("in-slack-botname").value.trim() : "";
        if (act === "create" || act === "tokens") await invoke("slack_open", { what: act, name: appName, bot: botName });
        else if (act === "yaml" || act === "json") { await navigator.clipboard.writeText(await invoke("slack_manifest", { json: act === "json", name: appName, bot: botName })); toast(t("slack.copied")); }
        else if (act === "copycode") { // 주인 확인 코드: 슬랙 DM 에 바로 붙여 넣게
          await navigator.clipboard.writeText((slackSt && slackSt.pair) || "");
          toast(t("slack.pair.copied"));
          const i = b.querySelector(".ic"); if (i) { i.className = "ic ic-check"; setTimeout(() => { i.className = "ic ic-copy"; }, 1500); }
        }
        else if (act === "connect" || act === "pair") await invoke(act === "pair" ? "slack_pair" : "slack_connect");
        else if (act === "edit" || act === "cancel") { slackEdit = act === "edit"; slackMsg = ""; paintSlack(); }
        else if (act === "disconnect") { if (await confirmRisk(t("slack.disconnect.title"), t("slack.disconnect.body"), t("slack.disconnect"))) await invoke("slack_disconnect"); }
        else if (act === "save") {
          const a = $("in-slack-bot").value, bb = $("in-slack-app").value;
          slackBusy = true; slackMsg = ""; paintSlack();
          try { await invoke("slack_save_tokens", { a, b: bb }); slackEdit = false; $("in-slack-bot").value = $("in-slack-app").value = ""; }
          catch (err) { slackMsg = t(String(err) === "network" ? "slack.token.network" : String(err) === "bad_token" ? "slack.token.bad" : "slack.token.save_fail"); }
          slackBusy = false; refreshSlack();
        }
      } catch (err) { toast(t("settings.toast.apply_fail", { err })); }
    });
    if (window.__TAURI__ && window.__TAURI__.event) window.__TAURI__.event.listen("slack", (e) => { slackSt = e.payload; paintSlack(); });

    /**
     * 설정 메뉴 전환.
     * 예전 메뉴 이름(hook·api)은 claude 로 바꾼다. 해당 메뉴 단추 강조·본문 표시를 맞추고 스크롤을 맨 위로. (열 때마다 "일반"부터는 openSettings 가 호출.)
     * @param {string} name 메뉴 이름
     * @returns {void}
     * @see openSettings
     */
    function setSettingsPane(name) {
      if (name === "hook" || name === "api") name = "claude"; // 예전 메뉴 이름
      for (const b of $("settings-tab").querySelectorAll("button")) b.classList.toggle("on", b.dataset.pane === name);
      for (const p of dropEl.querySelectorAll(".settings-pane")) p.hidden = p.dataset.pane !== name;
      dropEl.querySelector(".set-scroll").scrollTop = 0;
    }
    // 안내 문구 속 다른 메뉴 링크(예: 알림 → 연동).
    /**
     * 안내 문구 속 다른 메뉴 링크(data-goto) 클릭 → 그 메뉴로 이동.
     * 예: 알림 → 연동.
     * @param {MouseEvent} e 클릭 이벤트
     * @returns {void}
     * @see setSettingsPane
     */
    dropEl.addEventListener("click", (e) => {
      const a = e.target.closest("[data-goto]");
      if (!a) return;
      e.preventDefault();
      setSettingsPane(a.dataset.goto);
    });
    /**
     * 왼쪽 메뉴 단추 클릭 → 해당 메뉴 표시.
     * @param {MouseEvent} e 클릭 이벤트
     * @returns {void}
     * @see setSettingsPane
     */
    $("settings-tab").addEventListener("click", (e) => {
      const b = e.target.closest("button[data-pane]");
      if (b) setSettingsPane(b.dataset.pane);
    });
    /**
     * 설정 창 닫기(숨김).
     * @returns {void}
     */
    function closeSettings() {
      dropEl.hidden = true;
    }
    $("btn-close").addEventListener("click", closeSettings);
    $("btn-preview-alert").addEventListener("click", () => invoke && invoke("preview_alert"));
    /**
     * 바깥(어두운 배경) 클릭 시 설정 닫기.
     * @param {MouseEvent} e 클릭 이벤트
     * @returns {void}
     * @see closeSettings
     */
    dropEl.addEventListener("click", (e) => {
      if (e.target === dropEl) closeSettings();
    });
    /**
     * [저장]: 설정을 Rust 에 보내고 닫는다.
     * save_config 로 일반·알림·연동 값을 저장하고, 설정을 읽어 둔 경우에만 save_api_config(할당 크레딧·키)도 저장한다. 성공하면 onSaved 콜백·"저장됨" 표시 후 0.7초 뒤 닫고, 실패하면 오류를 표시한다.
     * @returns {Promise<void>}
     * @see Tauri 명령 save_config · save_api_config, opts.onSaved, closeSettings
     */
    $("btn-save").addEventListener("click", async () => {
      if (!invoke) return closeSettings();
      const interval = parseInt($("in-interval").value, 10) || 5;
      try {
        await invoke("save_config", {
          refreshIntervalMinutes: interval,
          autostart: $("in-autostart").checked,
          alertAutoHideSeconds: parseInt($("in-auto-hide").value, 10) || 0,
          mutedAlertKinds: mutedKinds(),
          permissionHook: $("in-permit").checked,
          autoAllow: $("in-auto-allow").checked,
          replyHold: $("in-reply-hold").checked,
          openInDesktop: $("in-desktop").checked,
          panelOnTop: $("in-on-top").checked,
        });
        if (apiCfgLoaded) {
          const alloc = parseFloat($("in-api-alloc").value);
          await invoke("save_api_config", {
            allocated: Number.isFinite(alloc) && alloc > 0 ? alloc : 0,
            key: apiClear ? "" : $("in-api-key").value.trim() || null,
          });
        }
        if (opts.onSaved) opts.onSaved(interval, apiCfgLoaded);
        MeowOnboard.refresh();
        setConn(t("settings.conn.saved"), "ok");
        setTimeout(closeSettings, 700);
      } catch (e) {
        setConn(t("settings.conn.save_fail", { err: String(e) }), "err");
      }
    });


    /**
     * 개발사 웹사이트 링크: 기본 브라우저로 연다.
     * Tauri 밖(브라우저 미리보기)에서는 링크 기본 동작. 열기에 실패하면 오류를 토스트.
     * @param {MouseEvent} e 클릭 이벤트
     * @returns {void}
     * @see Tauri 명령 open_url
     */
    // Special thanks: 고양이 캐릭터 디자인을 도와준 분의 Threads 계정
    $("dev-thanks").addEventListener("click", (e) => {
      if (!invoke) return;
      e.preventDefault();
      invoke("open_url", { url: "https://www.threads.com/@yoonbang.ai" }).catch((err) => toast(String(err)));
    });
    $("dev-web").addEventListener("click", (e) => {
      if (!invoke) return;
      e.preventDefault();
      invoke("open_url", { url: "https://muneo.co.kr" }).catch((err) => toast(String(err)));
    });
    /**
     * 개발자 문의: 공개 저장소의 Issues 페이지를 기본 브라우저로 연다.
     * 열기에 실패하면 주소를 클립보드에 복사하고(그것도 안 되면 주소를 토스트) 알린다. 브라우저 미리보기는 링크 기본 동작.
     * @param {MouseEvent} e 클릭 이벤트
     * @returns {void}
     * @see Tauri 명령 open_url
     */
    $("dev-mail").addEventListener("click", (e) => {
      if (!invoke) return; // 브라우저 미리보기는 링크 기본 동작
      e.preventDefault();
      const url = $("dev-mail").href;
      invoke("open_url", { url }).catch(() =>
        navigator.clipboard.writeText(url).then(() => toast(t("settings.toast.addr_copied")), () => toast(url)));
    });
    /**
     * [폴더 열기]: 로그 폴더를 연다(문제 제보 시 이 폴더의 파일을 전달).
     * @returns {void}
     * @see Tauri 명령 open_log_dir
     */
    $("btn-log-dir").addEventListener("click", () => invoke && invoke("open_log_dir").catch((e) => toast(String(e))));
    /**
     * [내보내기]: 로그를 바탕화면으로 내보낸다(문제 제보 시 이 파일을 전달).
     * 저장된 경로의 파일 이름을 토스트로 알린다. 바탕화면이 막혀 다른 폴더(다운로드·로그 폴더)에 저장됐으면 폴더 이름도 붙인다.
     * @returns {Promise<void>}
     * @see Tauri 명령 export_log
     */
    $("btn-log-export").addEventListener("click", async () => {
      if (!invoke) return;
      try {
        const path = await invoke("export_log");
        const parts = path.split(/[\\/]/);
        toast(t("settings.log.saved", { file: parts.at(-2) === "Desktop" ? parts.at(-1) : parts.slice(-2).join("/") }));
      } catch (e) {
        toast(t("settings.log.export.fail", { err: String(e) }));
      }
    });

    // ── 로그 보내기 (원격 접수) ──────────────────────────────
    // 상태: 닫힘 → 열림(작성) → 보내는 중 → 접수됨(접수번호) | 실패(문구, 다시 보내기 가능). 보내는 중에는 단추를 막아 중복 접수를 막는다.
    const logSend = $("log-send"), logSym = $("in-log-symptom"), logConsent = $("in-log-consent"), logBtn = $("btn-log-send"), logRes = $("log-send-result");
    let logSending = false, logPreviewLoaded = false;
    /**
     * 보내기 단추를 켤지 정한다: 동의에 체크했고 보내는 중이 아닐 때만.
     * @returns {void}
     */
    const logSyncBtn = () => { logBtn.disabled = logSending || !logConsent.checked; logBtn.textContent = t(logSending ? "settings.log.sending" : "settings.log.send"); };
    /**
     * 바이트 수를 읽기 쉬운 크기 글자로.
     * @param {number} n 바이트 수
     * @returns {string} 예: "12.3 KB"
     */
    const sizeText = (n) => (n >= 1048576 ? (n / 1048576).toFixed(1) + " MB" : (n / 1024).toFixed(1) + " KB");
    /**
     * [보내기](로그 행): 작성 칸을 열고, 이미 열려 있으면 닫는다. 보내는 중에는 닫지 않고, 접수 결과(접수번호)는 다시 열어도 남겨 둔다.
     * @returns {void}
     */
    $("btn-log-open-send").addEventListener("click", () => {
      if (logSending && !logSend.hidden) return;
      logSend.hidden = !logSend.hidden;
      if (!logSend.hidden) { logSyncBtn(); logSym.focus(); }
    });
    $("btn-log-cancel").addEventListener("click", () => { if (!logSending) logSend.hidden = true; });
    logSym.addEventListener("input", () => { $("log-symptom-count").textContent = `${logSym.value.length}/2000`; });
    logConsent.addEventListener("change", logSyncBtn);
    /**
     * "보낼 로그 보기"를 처음 펼칠 때 가린 로그를 불러온다.
     * @returns {Promise<void>}
     * @see Tauri 명령 log_send_preview
     */
    $("log-preview").addEventListener("toggle", async (e) => {
      if (!e.target.open || logPreviewLoaded || !invoke) return;
      try {
        const p = await invoke("log_send_preview");
        $("log-preview-text").textContent = p.text + (p.cut ? "\n" + t("settings.log.preview.cut") : "");
        $("log-preview-size").textContent = `(${sizeText(p.bytes)})`;
        logPreviewLoaded = true;
      } catch (err) {
        $("log-preview-text").textContent = t("settings.log.preview.fail", { err: String(err) });
      }
    });
    /**
     * 접수 결과 칸을 채운다. 성공이면 접수번호와 복사 단추.
     * @param {boolean} ok 성공 여부
     * @param {string} text 보일 문구 (성공이면 접수번호)
     * @param {boolean} [trimmed] 로그 앞부분을 잘랐는가
     * @returns {void}
     */
    const logShow = (ok, text, trimmed) => {
      logRes.className = "log-send-result " + (ok ? "ok" : "err");
      logRes.textContent = "";
      if (!ok) { logRes.textContent = text; return; }
      const b = document.createElement("b"); b.textContent = text;
      const copy = document.createElement("button"); copy.className = "btn btn-soft btn-sm"; copy.textContent = t("settings.log.copy");
      copy.addEventListener("click", async () => {
        try { await navigator.clipboard.writeText(text); copy.textContent = t("settings.log.copied"); setTimeout(() => (copy.textContent = t("settings.log.copy")), 1200); } catch (_) { toast(t("settings.log.copy.fail")); }
      });
      logRes.append(t("settings.log.received"), b, " ", copy, trimmed ? t("settings.log.trimmed") : "");
    };
    /**
     * [보내기](작성 칸): 증상·동의를 넘겨 서버에 접수한다. 자동 재시도는 하지 않는다(중복 접수 방지).
     * @returns {Promise<void>}
     * @see Tauri 명령 send_log
     */
    logBtn.addEventListener("click", async () => {
      if (!invoke || logSending || !logConsent.checked) return;
      logSending = true; logSyncBtn();
      logRes.className = "log-send-result"; logRes.textContent = "";
      try {
        const r = await invoke("send_log", { symptom: logSym.value, consent: true });
        logShow(true, r.id || t("settings.log.noid"), r.trimmed);
        logSym.value = ""; $("log-symptom-count").textContent = "0/2000"; logConsent.checked = false;
      } catch (err) {
        logShow(false, String(err));
      } finally {
        logSending = false; logSyncBtn();
      }
    });

    // ── 언어 ─────────────────────────────────────────────
    /**
     * 언어 선택 칸을 저장된 값(localStorage meow.lang, 없으면 auto)에 맞춘다.
     * @returns {void}
     */
    function syncLangSelect() {
      let v = "auto";
      try { v = localStorage.getItem("meow.lang") || "auto"; } catch (_) { /* 저장소 없음 */ }
      const sel = $("in-lang");
      sel.value = v;
      if (!sel.value) sel.value = "auto";
    }
    /**
     * 고른 언어를 바로 적용(저장 단추와 별개). 화면 갱신은 meow-lang 이벤트 처리에서.
     * @returns {void}
     * @see I18N.setLang
     */
    $("in-lang").addEventListener("change", () => I18N.setLang($("in-lang").value));
    /**
     * 언어에 따라 달라지는 동적 문구를 다시 그린다(설정값·상태에서 만든 문구, 단추 글자).
     * @returns {void}
     */
    function paintDynamic() {
      paintCfg();
      setSideStatus();
      syncApiKey();
      paintSlack();
      logSyncBtn();
      if (!logPreviewLoaded) $("log-preview-text").textContent = t("settings.log.loading");
    }
    syncLangSelect();
    paintDynamic();
    /**
     * 언어가 바뀌면(이 창·다른 창) 설정 화면을 다시 채운다.
     * 정적 문구·select 단위·상태 문구·서비스 카드·웹 서비스 줄을 다시 그리고, 알림 종류(이름·설명은 Rust 에서 오므로 본체가 새 언어를 받은 뒤)는 잠시 뒤 get_config 로 다시 받는다. 사용자가 바꾼 스위치 값(끈 종류)은 유지.
     * @returns {void}
     * @see applyText, fillSelects, paintDynamic
     */
    window.addEventListener("meow-lang", () => {
      applyText();
      fillSelects();
      syncLangSelect();
      paintDynamic();
      for (const n of PV) if (n in hookState) renderHook(n, hookState[n]);
      renderOnboard();
      if (!invoke) return;
      refreshProviders();
      refreshWeb();
      setTimeout(async () => {
        if (dropEl.hidden || !cfgState) return;
        try {
          const c = await invoke("get_config");
          renderKinds(c.alert_kinds || [], mutedKinds());
          syncAutoAllow();
        } catch (_) { /* 다음에 열 때 갱신 */ }
      }, 400);
    });

    return {
      /**
       * 설정을 연다.
       * @param {string} [pane] 메뉴 이름
       * @returns {Promise<void>}
       * @see openSettings
       */
      open: (pane) => openSettings(pane),
      /**
       * 설정을 닫는다.
       * @returns {void}
       * @see closeSettings
       */
      close: () => closeSettings(),
      /**
       * 열려 있으면 닫고, 닫혀 있으면 연다.
       * @returns {Promise<void>|void}
       * @see openSettings, closeSettings
       */
      toggle: () => (dropEl.hidden ? openSettings() : closeSettings()),
      /**
       * 설정이 열려 있는지.
       * @returns {boolean}
       */
      isOpen: () => !dropEl.hidden,
    };
  }

  return { mount };
})();
