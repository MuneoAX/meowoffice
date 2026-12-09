// 화면 세로 간격 검사. 사용법: npm i --no-save playwright-core && npx playwright-core install chromium && node scripts/ui-gap-check.mjs [--shots <폴더>] [--only <장면 이름 일부>] [--width 700] [--dark] [--lang en]
// ui/ 를 임시 서버로 띄우고 가짜 Tauri 로 화면마다 열어, 위아래로 놓인 형제 요소의 '보이는 부분'끼리 겹치거나 간격이 모자란 쌍을 찾는다. 있으면 끝 코드 1.
// 보이는 부분 = 바탕·테두리가 있는 요소는 상자 전체, 없는 요소는 안의 글자·상자(안쪽 여백은 간격으로 친다).
// 최소 간격: 상자가 끼면 MIN(4px), 글자끼리는 겹치지만 않으면 된다(두 줄 이름표 같은 줄 간격).
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const MIN = 4;
const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'ui');
const arg = (n) => { const i = process.argv.indexOf(n); return i > 0 ? process.argv[i + 1] : ''; };
const shots = arg('--shots'), only = arg('--only');

let chromium;
try { ({ chromium } = createRequire(import.meta.url)('playwright-core')); } catch (e) { console.error('playwright-core 가 없습니다: npm i --no-save playwright-core'); process.exit(2); }

const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml', '.png': 'image/png', '.jpg': 'image/jpeg', '.webp': 'image/webp', '.json': 'application/json', '.glb': 'model/gltf-binary', '.wasm': 'application/wasm', '.otf': 'font/otf', '.woff2': 'font/woff2' };
const server = http.createServer((q, r) => {
  const f = path.join(root, decodeURIComponent(q.url.split('?')[0]));
  if (!f.startsWith(root)) { r.writeHead(403); return r.end(); }
  fs.readFile(f, (e, d) => { if (e) { r.writeHead(404); return r.end(); } r.writeHead(200, { 'Content-Type': TYPES[path.extname(f)] || 'application/octet-stream' }); r.end(d); });
});
await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
const BASE = `http://127.0.0.1:${server.address().port}`;

/** 브라우저 안: 가짜 Tauri (화면을 채울 만큼의 시험 값). opt.plain = 가짜 Tauri 없이 시연 화면, opt.svc 'mixed' = 로그인 안 됨·설치 안 됨, 'stages' = 서비스마다 다른 온보딩 단계(설치는 실패·로그인 창은 열림으로 답한다), opt.tour = 처음 안내를 띄움, opt.notes = 업데이트 내역 창을 띄움, opt.team = 끝난 팀 방 하나(회의록 포함), opt.slack = 슬랙 연결 단계('pair' 주인 확인 코드 · 'done' 연결됨 · 'retry' 재연결 중 · 'hold' 개발 빌드) */
function fake(opt) {
  try { localStorage.setItem('meow.lang', opt.lang || 'ko'); if (!opt.tour) localStorage.setItem('office.tour', 'done'); } catch (e) { /* 무시 */ }
  if (opt.plain) return; // 가짜 Tauri 없이: 화면에 든 시연 값으로 (알림 창·설정·사용량 상세)
  const now = new Date().toISOString(), at = (m) => new Date(Date.now() - m * 60e3).toISOString();
  const res = { rid: 'r1', name: '나비', breed: '', position: 'office', paused: false, jobs_on: true };
  const view = { rid: 'r1', name: '나비', breed: '', position: 'office', keep: false, paused: false, skill: { preset: 'status-report' }, mode: 'ask', service: 'claude',
    jobs: [{ id: 'j1', title: '주간 현황 보고', prompt: '이 폴더의 메모로 주간 보고를 써 줘', when: { kind: 'at', hm: '09:00', days: [1] }, on: true, last: at(4000), fails: 0, next: at(-4000) },
      { id: 'j2', title: '받은 자료 요약', prompt: '새 자료를 요약해 줘', when: { kind: 'every', min: 120 }, on: false, last: at(300), fails: 3, next: null }],
    runs: [{ job: 'j1', due: at(4000), started: at(4000), ended: at(3996), result: 'done', error: null, denied: 1, key: 'L:run1' }, { job: 'j2', due: at(300), started: at(300), ended: at(299), result: 'failed', error: 'auth', denied: 0, key: 'L:run2' }] };
  const notes = { version: '9.9.9', notes: '## 새 기능\n- **간격** 정리\n- 확인 창 색\n## 고친 것\n- 좁은 창 겹침' };
  const data = {
    chat_services: opt.svc === 'mixed'
      ? [{ service: 'claude', installed: true, logged_in: false, stage: 'logged_out' }, { service: 'codex', installed: false, logged_in: null, stage: 'not_installed' }, { service: 'antigravity', installed: false, logged_in: null, stage: 'not_installed' }]
      : opt.svc === 'stages'
        ? [{ service: 'claude', installed: true, logged_in: false, stage: 'logged_out' }, { service: 'codex', installed: false, logged_in: null, stage: 'not_installed' }, { service: 'antigravity', installed: true, logged_in: true, stage: 'user_off' }]
        : [{ service: 'claude', installed: true, logged_in: true, linked: true, stage: 'linked' }, { service: 'codex', installed: true, logged_in: true, stage: 'link_off' }, { service: 'antigravity', installed: true, logged_in: null, linked: true, stage: 'linked' }],
    svc_install: { ok: false, tail: 'curl: (6) Could not resolve host: example.invalid' }, onboard_login: 'cli', onboard_link: true,
    skill_presets: ['status-report', 'copywriting', 'write-spec', 'svg-diagram', 'draft-response', 'variance-analysis', 'onboarding', 'review-contract', 'summarize-meeting'].map((id) => ({ id, body: '…' })),
    get_config: {}, get_cloud: [], get_permits: [], get_web_services: [],
    get_progress: { points: 25, spent: 0, unlocked: true, cats: {}, wear: { owned: ['tshirt'], on: {} } }, // 옷장: 티셔츠는 샀고, 반바지(20)는 살 수 있고, 운동화(30)는 간식이 모자란다
    team_store_load: !opt.team ? null : JSON.stringify({ savedAt: Date.now(), rooms: [{ id: 't1', ended: true, createdAt: Date.now(), lastAt: Date.now(), parts: [{ key: 'L:res1', service: 'claude', name: '나비' }, { key: 'L:m1', service: 'codex', name: '모네' }],
      log: [{ who: 0, text: '배포 일정을 정해요. 금요일이 어때요?', at: Date.now() }, { who: 1, text: '검수가 남아 월요일이 안전해요.', at: Date.now() }],
      minutes: [{ at: Date.now(), by: '나비', svc: 'claude', file: 'C:/x/회의록-1.md', pos: 2, text: '## 요약\n배포 일정을 정했다.\n\n## 결정\n- 월요일에 배포한다\n- 검수는 금요일까지\n\n## 할 일\n- 나비: 검수 목록\n\n## 남은 쟁점\n없음' }] }] }),
    get_local: { sessions: [0, 1, 2].map((i) => ({ id: 'm' + i, status: i ? 'busy' : 'idle', project: ['meowffice', 'cat-cafe', 'shop-api'][i], title: '시험 세션 ' + i, last_at: now })) },
    chat_sessions: { sessions: [{ key: 'L:res1', service: 'claude', provider: 'claude', state: 'idle', cwd: 'C:/x/나비', project: '나비', title: '', busy: false, started_at: now, last_at: now, resident: res }], hidden: [] },
    chat_history: { items: [{ id: 'u1', role: 'user', text: '이번 주 현황 보고 써 줘', at: now }, { id: 'a1', role: 'assistant', text: '## 현황 보고\n**전체 상태:** 순항\n\n- 항목 하나\n- 항목 둘\n\n다음 주 계획은 아래와 같아요.', at: now }], next_cursor: null },
    resident_get: view, resident_save: view, chat_new: { key: 'L:new1' },
    get_plan: { plan: { plan: 'Max', account: { name: '시험 계정' }, limits: [{ kind: 'session', label: '5시간 세션', percent: 42, resets_at: at(-140) }, { kind: 'weekly_all', label: '주간 · 전체 모델', percent: 67, resets_at: at(-3000) }] }, state: 'connected', fetched_at: now },
    get_alert_history: [
      { key: 'a1', id: 'a1', title: 'cat-cafe 응답 완료', message: '작업을 마쳤습니다.', state: 'done', env: 'local', project: 'cat-cafe', provider: 'claude', updated_at: at(1), read: false, resolved: false, reply_until: -1 },
      { key: 'a2', id: 'codex:1', title: '입력 대기', message: '배포 전에 검수를 돌릴까요?', state: 'need_input', env: 'local', project: 'shop-api', provider: 'chatgpt', updated_at: at(4), read: false, resolved: false },
      { key: 'a4', id: 'u', title: '새 버전 9.9.9', message: '업데이트할 수 있습니다.', state: 'update', env: 'update', provider: 'app', updated_at: at(30), read: true, resolved: false }],
    take_update_notes: opt.notes ? notes : null, current_notes: notes,
    slack_status: !opt.slack ? null : { state: opt.slack === 'retry' ? 'waiting' : opt.slack === 'hold' ? 'off' : 'online', tokens: true, hold: opt.slack === 'hold', team: 'Flexbox', owner: opt.slack === 'pair' ? '' : 'U1', owner_name: '집사', multi: opt.slack === 'done', pair: opt.slack === 'pair' ? '482913' : null, late: false },
    slack_channels: [{ id: 'C1', name: 'dev-cats' }, { id: 'C2', name: 'general' }],
  };
  window.__TAURI__ = {
    core: { invoke: async (cmd, a) => {
      if (cmd === 'chat_open') return { state: 'idle', can_send: true, why: null, live: [], seq: 0, meta: { key: a.key, service: 'claude', provider: 'claude', id: 'res1', cwd: 'C:/x', project: '나비', title: '', mode: 'ask' } };
      if (cmd === 'sys_stats') { const w = Date.now() / 400; return { cpu: 20 + 12 * Math.sin(w) * Math.sin(w * 0.37), memUsed: (11.6 + 0.5 * Math.sin(w * 0.6)) * 2 ** 30, memTotal: 16 * 2 ** 30, battery: 100, charging: true }; } // 상태 바의 CPU·메모리·배터리 칸
      return cmd in data ? data[cmd] : null;
    } },
    event: { listen: async () => () => {} },
  };
}

/** 브라우저 안: 간격이 모자란 쌍 찾기. @returns {{a: string, b: string, gap: number}[]} */
function scan(MIN) {
  const alpha = (c) => { const m = /rgba?\(([^)]+)\)/.exec(c); if (!m) return 0; const p = m[1].split(/[,\s/]+/).filter(Boolean); return p.length > 3 ? parseFloat(p[3]) : 1; };
  const line = (s, side) => parseFloat(s[`border${side}Width`]) > 0 && s[`border${side}Style`] !== 'none' && alpha(s[`border${side}Color`]) > 0.04;
  const name = (e) => { const c = typeof e.className === 'string' && e.className.trim() ? '.' + e.className.trim().split(/\s+/).slice(0, 2).join('.') : ''; return `${e.tagName.toLowerCase()}${e.id ? '#' + e.id : ''}${c} "${(e.textContent || '').trim().replace(/\s+/g, ' ').slice(0, 18)}"`; };
  const kids = (e) => [...(e.shadowRoot ? e.shadowRoot.children : []), ...e.children];
  const out = [];
  /** 요소의 보이는 부분. @returns {?{t: number, b: number, l: number, r: number, tk: string, bk: string}} */
  function ink(e) {
    const s = getComputedStyle(e);
    if (s.display === 'none' || s.visibility === 'hidden' || +s.opacity < 0.05 || !e.checkVisibility()) return null; // checkVisibility: 접힌 <details> 안처럼 그려지지 않는 것
    const r = e.getBoundingClientRect();
    if (s.display !== 'contents' && (!r.width || !r.height)) return null;
    if (alpha(s.backgroundColor) > 0.04 || s.backgroundImage !== 'none' || /^(img|canvas|svg|input|select|textarea|video|hr)$/i.test(e.tagName)) return { t: r.top, b: r.bottom, l: r.left, r: r.right, tk: 'box', bk: 'box' };
    let u = null;
    const add = (x) => { if (!x) return; if (!u) { u = { ...x }; return; } if (x.t < u.t) { u.t = x.t; u.tk = x.tk; } if (x.b > u.b) { u.b = x.b; u.bk = x.bk; } u.l = Math.min(u.l, x.l); u.r = Math.max(u.r, x.r); };
    for (const n of e.childNodes) {
      if (n.nodeType === 3 && n.nodeValue.trim()) { const g = document.createRange(); g.selectNodeContents(n); for (const q of g.getClientRects()) if (q.width && q.height) add({ t: q.top, b: q.bottom, l: q.left, r: q.right, tk: 'text', bk: 'text' }); }
    }
    for (const c of kids(e)) if (!/^(absolute|fixed)$/.test(getComputedStyle(c).position)) add(ink(c));
    if (u && s.overflowX !== 'visible') { u.l = Math.max(u.l, r.left); u.r = Math.min(u.r, r.right); } // 잘려서 안 보이는 부분(말줄임·가로 스크롤)은 뺀다
    if (u && s.overflowY !== 'visible') { // 스크롤 영역: 내용이 더 있는 쪽('cut')은 스크롤 위치에 따라 달라지므로 간격을 따지지 않는다
      u.t = Math.max(u.t, r.top); u.b = Math.min(u.b, r.bottom);
      if (e.scrollTop > 0) u.tk = 'cut';
      if (e.scrollHeight - e.scrollTop - e.clientHeight > 1) u.bk = 'cut';
    }
    const top = line(s, 'Top'), bot = line(s, 'Bottom');
    if ((top || bot) && !u) u = { t: r.top, b: r.bottom, l: r.left, r: r.right, tk: 'box', bk: 'box' };
    if (u && top) { u.t = r.top; u.tk = 'box'; u.l = r.left; u.r = r.right; }
    if (u && bot) { u.b = r.bottom; u.bk = 'box'; u.l = r.left; u.r = r.right; }
    return u;
  }
  (function walk(e) {
    const s = getComputedStyle(e);
    if (s.display === 'none' || s.visibility === 'hidden' || +s.opacity < 0.05 || e.id === 'bubbles' || /^(script|style|svg|canvas|select)$/i.test(e.tagName)) return; // #bubbles = 3D 위 말풍선·이름표(위치가 장면을 따른다)
    const flow = [];
    for (const c of kids(e)) {
      walk(c);
      const cs = getComputedStyle(c);
      if (/^(absolute|fixed|sticky)$/.test(cs.position) || /^(inline|contents|none)/.test(cs.display) || cs.float !== 'none') continue; // 줄 안 요소·띄운 요소는 쌓이는 블록이 아니다
      const k = ink(c);
      if (!k) continue;
      let up = null;
      for (const p of flow) if (p.k.t < k.t - 0.5 && Math.min(p.k.r, k.r) - Math.max(p.k.l, k.l) > 2 && (!up || p.k.b > up.k.b)) up = p;
      if (up && up.k.bk !== 'cut' && k.tk !== 'cut') { const gap = k.t - up.k.b, min = up.k.bk === 'text' && k.tk === 'text' ? 0 : MIN; if (gap < min - 0.5) out.push({ a: name(up.c), b: name(c), gap: Math.round(gap * 10) / 10 }); }
      flow.push({ c, k });
    }
  })(document.body);
  return out;
}

const OFFICE = '/office/index.html?nointro';
const click = (p, sel, text) => (text ? p.locator(sel, { hasText: text }) : p.locator(sel)).first().dispatchEvent('click', {}, { timeout: 5000 }); // 3D 화면이 계속 그려져 '멈출 때까지 기다리는' 누르기는 시간 초과가 난다
/** 장면: [이름, 주소, 가짜 Tauri 옵션, 여는 순서(p, check) — check(이름) 을 부를 때마다 그 화면을 검사한다] */
const SCENES = [
  ['office', OFFICE, {}, async (p, check) => {
    await check('closed'); // 팝오버는 모두 닫힌 채 시작한다
    await click(p, '.sb-ov'); await check('overview');
    await click(p, '.tb-alerts'); await p.waitForTimeout(300); await check('alerts'); // 위쪽 종 단추 → 최근 알림 팝오버(현황은 닫힌다)
    await click(p, '.al-reply'); await check('alert-reply'); // 최근 알림 행의 답장 입력칸
    await click(p, '.tb-cats'); await p.waitForTimeout(300); await check('cats'); // 위쪽 고양이 단추 → 업무 현황 팝오버
    await click(p, '.cat-row'); await p.waitForTimeout(600); await check('cat-card'); // 고르면 팝오버는 닫히고 도크가 열린다
  }],
  ['wardrobe', OFFICE, {}, async (p, check) => { // 고양이를 고르고 머리 위 [옷장] 단추 → 산 옷·살 수 있는 옷·간식이 모자란 옷, 입어 보기, 사기 확인
    await click(p, '.cat-row'); await p.waitForTimeout(600);
    await click(p, '.wear-btn'); await p.waitForTimeout(1500); await check('open');
    await click(p, '.wd-row[data-kind="tshirt"] [data-act="wear"]'); await p.waitForTimeout(300); await check('worn');
    await click(p, '.wd-row[data-kind="shorts"] .wd-dot >> nth=2'); await p.waitForTimeout(300); await check('try');
    await click(p, '.wd-row[data-kind="shorts"] [data-act="ask"]'); await p.waitForTimeout(300); await check('confirm');
  }],
  ['new-chat', OFFICE, {}, async (p, check) => {
    await p.evaluate(() => OfficeChat.openNew()); await p.waitForTimeout(1200); await check('temp');
    await click(p, '.chat-modal .chat-more'); await p.waitForTimeout(300); await check('temp-more');
    await click(p, '.chat-kinds .chat-mode >> nth=1'); await p.waitForTimeout(600); await check('resident');
    await p.locator('.chat-modal select.chat-in').first().selectOption('custom'); await p.waitForTimeout(300); await check('resident-custom');
  }],
  ['new-chat-mixed', OFFICE, { svc: 'mixed' }, async (p, check) => { await p.evaluate(() => OfficeChat.openNew()); await p.waitForTimeout(1200); await check('login-install'); }],
  ['new-chat-slack', OFFICE, { slack: 'done' }, async (p, check) => { // 새 대화 창의 슬랙 연동 줄: 안 함 → 나와의 DM → 채널(채널 고르기 + 공개 경고)
    await p.evaluate(() => OfficeChat.openNew()); await p.waitForTimeout(1200); await check('off');
    await click(p, '.chat-slack .chat-mode >> nth=1'); await p.waitForTimeout(300); await check('dm');
    await click(p, '.chat-slack .chat-mode >> nth=2'); await p.waitForTimeout(500); await check('channel');
  }],
  ...['pair', 'done', 'retry', 'hold'].map((k) => ['slack-' + k, OFFICE, { slack: k }, async (p, check) => { // 설정 › 연동 › Slack 의 단계들(토큰 넣기 전 단계는 아래 settings 장면이 본다)
    await click(p, '.sb-rep'); await p.waitForTimeout(800);
    await click(p, '.set-nav button[data-pane="slack"]'); await p.waitForTimeout(400); await check('page');
    if (k === 'done') { await click(p, '[data-slack="edit"]'); await p.waitForTimeout(300); await check('edit'); } // [토큰 바꾸기]: 앱 만들기 + 토큰 칸
  }]),
  ['onboard', OFFICE, { svc: 'stages' }, async (p, check) => { // 설정 › AI 서비스 맨 위 카드: 로그인 필요 · 설치 필요 · 직접 끔, 그리고 설치 실패 · 로그인 기다림
    await click(p, '.sb-rep'); await p.waitForTimeout(800);
    for (const pane of ['claude', 'chatgpt', 'antigravity']) { await click(p, `.set-nav button[data-pane="${pane}"]`); await p.waitForTimeout(400); await check(pane); }
    await click(p, '.set-nav button[data-pane="chatgpt"]'); await click(p, '#ob-chatgpt [data-ob]'); await p.waitForTimeout(600); await check('install-fail');
    await click(p, '.set-nav button[data-pane="claude"]'); await click(p, '#ob-claude [data-ob]'); await p.waitForTimeout(600); await check('login-wait');
  }],
  ['onboard-done', OFFICE, {}, async (p, check) => { // 연동됨 · 연동 전(연동하기) · 로그인 여부 모름
    await click(p, '.sb-rep'); await p.waitForTimeout(800);
    for (const pane of ['claude', 'chatgpt', 'antigravity']) { await click(p, `.set-nav button[data-pane="${pane}"]`); await p.waitForTimeout(400); await check(pane); }
  }],
  ['dock', OFFICE, {}, async (p, check) => {
    for (const tab of ['chat', 'info', 'jobs']) { await p.evaluate((t) => OfficeChat.show('L:res1', t), tab); await p.waitForTimeout(1200); await check(tab); }
    await click(p, '.res-pane .chat-btn', '+'); await p.waitForTimeout(300); await check('job-form');
    await click(p, '.res-pane .chat-link >> nth=2'); await p.waitForTimeout(300); await check('ask');
  }],
  ['team-new', OFFICE, {}, async (p, check) => { await click(p, '.team-btn'); await p.waitForTimeout(1000); await check('create'); }],
  ['team-room', OFFICE, { team: true }, async (p, check) => {
    await p.evaluate(() => OfficeTeam.open('t1')); await p.waitForTimeout(1200); await check('chat'); // 대화 + 회의록 파일 카드
    await click(p, '.team-tabs button >> nth=1'); await p.waitForTimeout(500); await check('minutes'); // 회의록(요약·결정·할 일)
  }],
  ['update', OFFICE, { notes: true }, async (p, check) => { await p.waitForSelector('.ap-card', { timeout: 8000 }); await check('notes'); }],
  ['tour', OFFICE, { tour: true }, async (p, check) => { await p.evaluate(() => { if (!OfficeTour.isOpen()) OfficeTour.start(); }); await p.waitForTimeout(1200); await check('first'); }],
  ['usage', OFFICE, { plain: true }, async (p, check) => { await click(p, '.sb-ov'); await click(p, '.ov-more'); await p.waitForTimeout(800); await check('detail'); }],
  ['settings', OFFICE, { plain: true }, async (p, check) => {
    await click(p, '.sb-rep'); await p.waitForTimeout(800);
    for (const pane of await p.locator('.set-nav button[data-pane]').evaluateAll((bs) => bs.map((b) => b.dataset.pane))) { await click(p, `.set-nav button[data-pane="${pane}"]`); await p.waitForTimeout(400); await check(pane); }
  }],
  ['notify', '/notify.html', { plain: true }, async (p, check) => {
    await check('alerts');
    // 카드 답장: 남은 시간 줄이 있는 카드 → 입력칸을 편 카드
    await p.evaluate(() => setAlerts([{ key: 'r1@1', id: 'r1', title: 'shop-api', message: '응답이 끝났습니다.', state: 'done', env: 'local', provider: 'claude', project: 'shop-api', url: '', reply_until: Date.now() + 105e3, updated_at: new Date().toISOString() }]));
    await check('reply-wait');
    await click(p, '[data-act="reply"]'); await check('reply-compose'); // 멈춘 남은 시간 줄 + 입력칸
    await p.evaluate(() => { draft.text = '쓰던 글'; draft.dead = true; render(); }); await check('reply-dead'); // 총 상한에 걸림: 글은 남기고 [닫기][글 복사]
  }],
];

const browser = await chromium.launch(); // Playwright 가 받아 둔 Chromium 만 쓴다(설치된 Edge·Chrome 은 띄우지 않는다)
const bad = new Map();
let broken = 0;
for (const [sceneName, url, opt, steps] of SCENES) {
  if (only && !sceneName.includes(only)) continue;
  const ctx = await browser.newContext({ viewport: { width: +arg('--width') || 1360, height: 900 }, colorScheme: process.argv.includes('--dark') ? 'dark' : 'light' });
  const p = await ctx.newPage();
  p.on('pageerror', (e) => console.log(`  [${sceneName}] 페이지 오류: ${e.message.slice(0, 160)}`));
  await p.addInitScript(fake, { ...opt, lang: arg('--lang') });
  const check = async (step) => {
    const found = await p.evaluate(scan, MIN);
    for (const f of found) { const k = `${f.a} ↕ ${f.b}`; if (!bad.has(k)) bad.set(k, { ...f, at: `${sceneName}/${step}` }); }
    if (shots) { fs.mkdirSync(shots, { recursive: true }); await p.screenshot({ path: path.join(shots, `${sceneName}-${step}.png`) }); }
    console.log(`${sceneName}/${step}: ${found.length}`);
  };
  try { await p.goto(BASE + url); if (url === OFFICE) await p.waitForSelector('#statusbar .sb-rep', { state: 'attached', timeout: 60000 }); /* 사무실이 다 뜬 표시(상태 바 맨 끝 단추) */ await p.waitForTimeout(2500); await steps(p, check); } catch (e) { broken++; console.log(`  [${sceneName}] 장면을 끝까지 열지 못함: ${String(e.message).split('\n')[0]}`); }
  await ctx.close();
}
await browser.close(); server.close();
for (const f of bad.values()) console.log(`${String(f.gap).padStart(6)}px  ${f.at}\n          ${f.a}\n        ↕ ${f.b}`);
console.log(`간격이 모자란 쌍 ${bad.size}개(최소 ${MIN}px), 열지 못한 장면 ${broken}개`);
process.exit(bad.size || broken ? 1 : 0);
