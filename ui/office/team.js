/**
 * @file 팀 채팅방 (OfficeTeam) — 회의실. 설계서: docs/CHAT-DESIGN.md 9장(회의실 확장점)의 첫 단계.
 * 사용자와 참가자(Claude·Codex 세션) 여럿이 한 방에서 이야기한다. 사용자가 말하면 참가자들이 차례로(한 명씩) 답하고, 뒤에 답하는 참가자는 앞 참가자의 답을 본다.
 * 방은 여러 개 둘 수 있고 동시에 진행될 수 있다(실행기의 동시 답변 3개 제한은 그대로 — 넘으면 그 참가자는 이번 차례를 건너뛴다). 한 세션(고양이)은 한 번에 한 방에만 참가한다.
 * 진행(누가 다음에 말하는지·무엇을 보여 주는지)은 이 파일(화면 쪽)이 맡는다: 참가자마다 기존 1:1 세션 하나(chat_new · chat_fork · chat_takeover 로 준비)에
 * chat_send 로 "방 머리말 + 그 참가자가 마지막으로 말한 뒤의 대화 + 답해 달라는 말"을 보내고, 그 열쇠의 "chat" 이벤트(delta·message·tool_*·approval·turn_end·state)를 모아 방 목록에 그린다.
 * 저장: 방 목록·참가자 열쇠·방 기록(사용자 말·참가자 답 본문, 참가자별 seen)·회의록을 데이터 폴더의 teams.json(team_store_save, chatstore.rs)에 두고
 * localStorage(office.teams)에도 같은 것을 비춰 둔다(창이 닫히는 순간 파일 쓰기가 못 끝나도 남게) — 불러올 때는 savedAt 이 늦은 쪽을 쓴다. 앱을 껐다 켜도 목록과 기록이 남고 이어서 말할 수 있다.
 * 도구 항목·결재 줄·안내 줄은 저장하지 않는다. 창을 닫을 때 돌던 바퀴는 끊긴 것으로 표시하고(cut) 다음 말에서 이어 간다. 상한: 방 20개, 방당 기록 300건·30만 자, 끝난 방은 30일 뒤 정리.
 * 회의록: 방마다 '회의록 자동 작성' 체크(기본 켬, r.auto). 켜 두면 한 바퀴가 끝날 때마다(중지한 바퀴 제외) 참가자 한 명(서기, 첫 참가자부터)에게 지금까지의 대화를 정해진 제목(요약·논의·결정·할 일·남은 쟁점)으로 정리하게 하고,
 * 머리(일시·참가자·작성자)와 대화 기록을 붙여 meetings/<날짜 시각> <방 이름>.md 로 저장한다(minutes_save). 다음부터는 그 방의 최신 회의록 1장과 그 파일을 새 내용으로 갈아 쓴다(바퀴마다 쌓이지 않게). 회의록 답은 방 기록(log)에 넣지 않는다 — 다른 참가자에게 다시 전하지 않게.
 * 방 화면은 제목 밑 탭 '대화 | 회의록' 으로 나눈다. 항목마다 pane('chat'|'min')이 있고 방은 r.items(대화)·r.mitems(회의록)에 따로 쌓는다.
 * 서기의 답은 회의록 탭에 실시간으로 써지고(그동안 상태 줄에 '회의록 정리 중'), 끝나면 파일 카드가 붙는다. 체크를 끄면 회의록을 만들지 않고 회의록 탭도 숨긴다(만들어 둔 회의록·파일은 그대로). 말을 보내면 대화 탭으로 돌아온다.
 * 화면: 대화 도크 안에 얹는다(OfficeChat.mountExtra). 말풍선·마크다운·도구 항목·결재 줄은 OfficeChat.kit 을 그대로 쓴다(항목에 speaker 를 붙이고 말한 이 머리는 kind 'speaker').
 * 방 목록은 업무 현황 카드의 '팀 업무' 탭(panel.js)이 list() 로 그린다. 사무실 연출: 방이 있는 동안 참가 고양이들은 방마다 다른 회의실에 모여 앉는다(opts.onStage → demo.setTeam).
 * 보안: 모델 출력은 글자로만 그린다(kit). 대화 본문을 로그로 보내지 않는다(오류는 종류만).
 * Tauri 명령: chat_services · chat_open · chat_new · chat_fork · chat_takeover · chat_send · chat_interrupt · chat_close · pick_folder · log_ui · team_store_load · team_store_save
 *   · minutes_save · minutes_open · minutes_dir_open (+ kit 이 쓰는 answer_permit · get_permits).
 * 공개 API: OfficeTeam.{ init(opts), openNew(), open(id), remove(id), list(), onEvent(payload), active(), keys() }.
 *
 * @typedef {Object} TeamOpts
 * @property {HTMLElement} widgets 만들기 창을 붙일 #widgets
 * @property {function(string, *=):Promise<*>} invoke Tauri invoke
 * @property {function(string):void} toast 토스트
 * @property {function():Array<{key:string, service:string, name:string, title:string, project:string}>} sessions 지금 사무실에 있는 고양이 중 대화할 수 있는 세션들 (service: "claude" | "codex" | "antigravity")
 * @property {function(string):string} nameOf 세션 열쇠 → 고양이 이름(품종 이름)
 * @property {function():string[]} recentFolders 최근 작업 폴더들
 * @property {function(string[]):Promise<void>} onCreated 새 세션·사본이 만들어짐 (열쇠들) — 고양이를 출근시킨다
 * @property {function(string, ?string[]):boolean} onStage 방(id)의 참가 고양이들을 회의실로(열쇠들) / 제자리로(null). 한 회의실에 다 앉힐 수 있으면 true
 * @property {function(string, string):void} onRekey 참가 세션의 열쇠가 바뀜 (이전, 새)
 * @property {function():void} onChange 방 목록·상태가 바뀜 (업무 현황 '팀 업무' 탭 다시 그리기)
 * @property {function():void} onListed 새 방이 목록에 생김 (팀 업무 탭으로 바꾸기)
 * @property {function():void} onShow 방 화면을 보이기 직전 (고른 고양이 선택 해제)
 *
 * @typedef {Object} TeamPart 참가자
 * @property {string} key 세션 열쇠
 * @property {string} service "claude" | "codex" | "antigravity"
 * @property {string} name 방에서 쓰는 이름(고양이 이름, 겹치면 번호)
 * @property {number} seen 이 참가자에게 이미 전한 대화 기록 수(room.log 의 앞에서부터)
 * @property {boolean} waiting 지금 이 참가자의 답을 기다리는 중
 * @property {boolean} [sending] chat_send 응답을 기다리는 중 (이때 중단은 보낸 뒤에 건다)
 *
 * @typedef {Object} TeamListItem 목록 한 줄 (list() 결과)
 * @property {string} id 방 id
 * @property {string} name 방 이름 (첫 사용자 말 앞부분, 없으면 참가자 이름들)
 * @property {Array<{provider: string, name: string}>} parts 참가자들
 * @property {string} status "answering" | "approval" | "idle" | "ended"
 * @property {string} speaker 지금 답하는 참가자 이름 (answering 일 때)
 * @property {number} lastAt 마지막 활동 시각 (epoch ms)
 * @property {boolean} ended 끝난 방
 * @property {boolean} viewing 지금 도크에 보이는 방
 */
'use strict';

const OfficeTeam = (() => {
  const MAX_PARTS = 6; // 회의실 한 방의 자리 수
  const CLIP = 8000; // 다른 참가자에게 전하는 한 발언의 글자 수 상한
  const STORE = 'office.teams'; // 저장 열쇠 (localStorage)
  const MAX_ROOMS = 20; // 저장해 두는 방 수 상한 (끝난 방 포함)
  const MAX_LOG = 300; // 방당 기록 건수 상한
  const MAX_CHARS = 300000; // 방당 기록 글자 수 상한
  const ENDED_KEEP_MS = 30 * 86400e3; // 끝난 방을 남겨 두는 기간
  const MAX_MIN = 10; // 방당 남겨 두는 회의록 수
  const PROVIDER = { claude: 'claude', codex: 'chatgpt', antigravity: 'antigravity' };
  const svcIn = (s) => (s === 'codex' || s === 'antigravity' ? s : 'claude'); // 저장본의 서비스 이름(모르는 값은 claude)
  /** @type {TeamOpts} */
  let o = null;
  let view, titleEl, tabChat, tabMin, emptyEl, partsEl, listEl, statusEl, formEl, ta, sendBtn, latestBtn, endBtn, tabsEl, autoLab, autoChk;
  /**
   * 방 id → 방 { id, parts, log, items(대화 탭), mitems(회의록 탭), running, cancel, stopping, cur, ended, cut, createdAt, lastAt, draft, minutes, minutesAt, minuting, auto }.
   * minutes: [{ at, by, svc, file, text, pos }] (pos = 그 회의록을 만들 때의 log 길이), minutesAt: 마지막 회의록 때의 log 길이, minuting: 회의록 작성 중, auto: 회의록 자동 작성(체크).
   * @type {Map<string, Object>}
   */
  const rooms = new Map();
  let viewId = null; // 지금 방 화면에 붙어 있는 방
  let tab = 'chat'; // 방 화면 탭: 'chat' 대화 | 'min' 회의록 (다른 방을 열면 대화로)
  let uid = 0, sticky = true, raf = 0, endArm = 0, saveT = 0;
  let loaded = false; // 저장본을 다 불러오기 전에는 쓰지 않는다 (빈 목록으로 덮어쓰지 않게)
  const dirty = new Set();

  const tr = (k, p) => (typeof t === 'function' ? t(k, p) : k);
  const K = () => OfficeChat.kit;
  const el = (tag, cls, text) => K().el(tag, cls, text);
  const bad = (what, e) => { try { o.invoke('log_ui', { level: 'warn', message: `team: ${what} ${K().kindOf(e)}` }); } catch (_) { /* 무시 */ } };
  const svcName = (svc) => tr('team.svc.' + svc);
  const logoEl = (svc) => { const i = el('i', 'pv-logo pv-' + (PROVIDER[svc] || 'claude')); i.setAttribute('aria-hidden', 'true'); return i; };
  const speakerOf = (p) => ({ service: p.service, provider: PROVIDER[p.service] || 'claude', name: p.name, sub: svcName(p.service) });
  const viewed = () => rooms.get(viewId) || null;
  const showing = (r) => !!r && r.id === viewId;
  const changed = () => { try { o.onChange(); } catch (e) { /* 무시 */ } };
  /**
   * 방 이름: 첫 사용자 말의 앞부분, 아직 말이 없으면 참가자 이름들.
   * @param {Object} r 방
   * @returns {string}
   */
  function nameOf(r) {
    const first = r.log.find((m) => m.who < 0);
    if (first) { const s = first.text.replace(/\s+/g, ' ').trim(); return s.length > 28 ? s.slice(0, 28) + '…' : s; }
    return r.parts.map((p) => p.name).join(', ');
  }

  // ── 저장 ────────────────────────────────────────────────
  /**
   * 방 기록을 상한(MAX_LOG 건·MAX_CHARS 자)에 맞춰 앞에서부터 덜어 낸다. 참가자별 seen 도 함께 당긴다.
   * @param {Object} r 방
   * @returns {void}
   */
  function trimLog(r) {
    let chars = 0;
    for (const m of r.log) chars += m.text.length;
    while (r.log.length > 2 && (r.log.length > MAX_LOG || chars > MAX_CHARS)) {
      chars -= r.log.shift().text.length;
      for (const p of r.parts) p.seen = Math.max(0, p.seen - 1);
      for (const m of r.minutes || []) m.pos = Math.max(0, m.pos - 1);
      r.minutesAt = Math.max(0, (r.minutesAt || 0) - 1);
    }
  }
  /**
   * 방 수 상한·보관 기간에 맞춰 끝난 방을 오래된 것부터 지운다.
   * @returns {void}
   */
  function prune() {
    const now = Date.now();
    for (const r of [...rooms.values()]) if (r.ended && now - r.lastAt > ENDED_KEEP_MS && !showing(r)) rooms.delete(r.id);
    const endedOld = [...rooms.values()].filter((r) => r.ended && !showing(r)).sort((a, b) => a.lastAt - b.lastAt);
    while (rooms.size > MAX_ROOMS && endedOld.length) rooms.delete(endedOld.shift().id);
  }
  /**
   * 모든 방을 데이터 폴더(teams.json)에 쓰고 localStorage 에도 비춰 둔다. 답을 기다리는 중인 참가자는 보내기 전 seen 으로 적는다(창이 닫혀 답을 못 받으면 다음에 같은 대화를 다시 전하게).
   * localStorage 용량이 넘치면 가장 오래된 끝난 방을 지우고 한 번 더 해 본다. 저장본을 다 불러오기 전에는 아무것도 쓰지 않는다.
   * @returns {void}
   */
  function save() {
    clearTimeout(saveT); saveT = 0;
    if (!loaded) return;
    const dump = () => JSON.stringify({ v: 2, savedAt: Date.now(), rooms: [...rooms.values()].map((r) => ({
      id: r.id, ended: !!r.ended, cut: !!(r.cut || r.running), createdAt: r.createdAt, lastAt: r.lastAt,
      parts: r.parts.map((p) => ({ key: p.key, service: p.service, name: p.name, seen: p.waiting && p.from != null ? p.from : p.seen })),
      log: r.log, minutes: r.minutes || [], minutesAt: r.minutesAt || 0, auto: !!r.auto,
    })) });
    const data = dump();
    o.invoke('team_store_save', { data }).catch((e) => bad('store', e));
    // 사본(localStorage)이 차면 사본만 포기한다 — 방을 지우면 다음 저장 때 teams.json 에서도 사라진다. 불러오기는 파일·사본 중 늦은 쪽을 쓴다.
    try { localStorage.setItem(STORE, data); } catch (e) { try { localStorage.removeItem(STORE); } catch (e2) { /* 저장소를 못 쓰는 환경 */ } }
  }
  const saveSoon = () => { if (!saveT) saveT = setTimeout(save, 400); };
  /**
   * 회의록을 방의 회의록 탭에 다시 붙인다: 작성자 머리 + 회의록 본문 말풍선 + 파일 카드.
   * @param {Object} r 방
   * @param {Object} m 회의록 { at, by, svc, file, text, pos }
   * @returns {void}
   */
  function addMinutes(r, m) {
    const sp = { service: m.svc, provider: PROVIDER[m.svc] || 'claude', name: m.by, sub: tr('team.min.sub') };
    add(r, { kind: 'speaker', speaker: sp, pane: 'min' });
    add(r, { kind: 'assistant', text: m.text, streaming: false, speaker: sp, pane: 'min' });
    add(r, { kind: 'minutes', min: m, pane: 'min' });
  }
  /**
   * 저장해 둔 방들을 불러온다 (창을 다시 열었을 때·앱을 다시 켰을 때). 데이터 폴더 파일과 localStorage 중 savedAt 이 늦은 쪽을 쓴다(파일이 없으면 localStorage — 예전 저장본).
   * 화면 항목은 기록(사용자 말·참가자 답)과 회의록으로 다시 만든다. 진행 중이던 방은 참가 세션을 다시 확인하도록 표시하고(needOpen) 고양이들을 회의실로 부른다.
   * 다 불러오면 바로 한 번 저장해 두 곳을 맞춘다.
   * @returns {Promise<void>}
   */
  async function restore() {
    const parse = (s) => { try { const d = JSON.parse(s || 'null'); return d && Array.isArray(d.rooms) ? d : null; } catch (e) { return null; } };
    let file = null;
    try { file = parse(await o.invoke('team_store_load')); } catch (e) { bad('load', e); }
    let mirror = null;
    try { mirror = parse(localStorage.getItem(STORE)); } catch (e) { mirror = null; }
    const data = !file ? mirror : !mirror ? file : (mirror.savedAt || 0) > (file.savedAt || 0) ? mirror : file;
    for (const x of (data && data.rooms) || []) {
      if (!x || typeof x.id !== 'string' || rooms.has(x.id) || !Array.isArray(x.parts) || x.parts.length < 2 || !Array.isArray(x.log)) continue;
      const parts = x.parts.filter((p) => p && typeof p.key === 'string').map((p) => ({ key: p.key, service: svcIn(p.service), name: String(p.name || ''), seen: Math.max(0, p.seen | 0), waiting: false, wait: null, turn: [], byId: new Map(), bad: false, needOpen: true }));
      const log = x.log.filter((m) => m && typeof m.text === 'string' && Number.isInteger(m.who) && m.who < parts.length).map((m) => ({ who: m.who, text: m.text, at: m.at || 0 }));
      const mins = (Array.isArray(x.minutes) ? x.minutes : []).filter((m) => m && typeof m.text === 'string')
        .map((m) => ({ at: m.at || 0, by: String(m.by || ''), svc: svcIn(m.svc), file: typeof m.file === 'string' ? m.file : '', text: m.text, pos: Math.min(Math.max(0, m.pos | 0), log.length) }))
        .sort((a, b) => a.pos - b.pos || a.at - b.at).slice(-MAX_MIN);
      const r = { id: x.id, parts, log, items: [], running: false, cancel: false, stopping: false, cur: null, ended: !!x.ended, cut: !!x.cut && !x.ended, createdAt: x.createdAt || Date.now(), lastAt: x.lastAt || Date.now(), draft: '',
        minutes: mins, minutesAt: Math.min(Math.max(0, x.minutesAt | 0), log.length), minuting: false, auto: x.auto !== false }; // auto 가 없는 예전 저장본은 켬
      for (const p of parts) p.seen = Math.min(p.seen, log.length);
      rooms.set(r.id, r);
      note(r, tr('team.note.keep'));
      for (const m of mins) addMinutes(r, m);
      log.forEach((m) => {
        if (m.who < 0) add(r, { kind: 'user', text: m.text, speaker: { service: 'user', name: tr('team.prompt.user') } });
        else { const sp = speakerOf(parts[m.who]); add(r, { kind: 'speaker', speaker: sp }); add(r, { kind: 'assistant', text: m.text, streaming: false, speaker: sp }); }
      });
      if (r.cut) note(r, tr('team.note.cut'));
    }
    loaded = true;
    prune();
    for (const r of rooms.values()) if (!r.ended) { try { o.onStage(r.id, r.parts.map((p) => p.key)); } catch (e) { bad('stage', e); } }
    save();
  }

  // ── 목록(방 화면) ───────────────────────────────────────
  /**
   * 회의록 파일 카드: "회의록 · 작성자 · 시각", 파일 이름, [열기]·[폴더] (저장에 실패했으면 단추 없이 안내만).
   * @param {Object} it 항목 { kind: 'minutes', min }
   * @returns {HTMLElement}
   */
  function minutesEl(it) {
    const m = it.min;
    const e = el('div', 'team-min');
    e.appendChild(el('b', '', tr('team.min.card', { name: m.by, time: new Date(m.at).toLocaleString() })));
    if (m.file) {
      e.appendChild(el('small', '', m.file));
      const acts = el('span', 'team-min-a');
      const ob = el('button', 'chat-btn', tr('team.min.open')); ob.type = 'button';
      ob.addEventListener('click', () => o.invoke('minutes_open', { file: m.file }).catch((er) => { bad('min_open', er); o.toast(tr('team.min.gone')); }));
      const db = el('button', 'chat-btn', tr('team.min.dir')); db.type = 'button';
      db.addEventListener('click', () => o.invoke('minutes_dir_open').catch((er) => bad('min_dir', er)));
      acts.append(ob, db);
      e.appendChild(acts);
    } else e.appendChild(el('small', '', tr('team.min.save_fail')));
    it.el = e;
    return e;
  }
  const build = (it) => (it.kind === 'minutes' ? minutesEl(it) : K().build(it));
  const nearBottom = () => listEl.scrollHeight - listEl.scrollTop - listEl.clientHeight < 48;
  const toBottom = () => { listEl.scrollTop = listEl.scrollHeight; sticky = true; latestBtn.hidden = true; };
  /**
   * 방의 탭별 항목 목록.
   * @param {Object} r 방
   * @param {string} pane 'chat' 대화 | 'min' 회의록
   * @returns {Object[]} r.items 또는 r.mitems
   */
  const itemsOf = (r, pane) => (pane === 'min' ? (r.mitems || (r.mitems = [])) : r.items);
  /**
   * 항목을 그 탭(it.pane, 기본 'chat')의 맨 아래에 붙인다 (그 방·그 탭이 화면에 보일 때만 요소를 만든다).
   * @param {Object} r 방
   * @param {Object} it 항목 (chat.js 와 같은 모양 + speaker, pane)
   * @returns {Object} 붙인 항목
   */
  function add(r, it) {
    it.u = ++uid; it.pane = it.pane || 'chat';
    const arr = itemsOf(r, it.pane);
    arr.push(it);
    while (arr.length > 600) { const old = arr.shift(); if (old.el) old.el.remove(); }
    if (!showing(r) || it.pane !== tab) return it;
    emptyEl.remove();
    const stick = sticky;
    listEl.appendChild(build(it));
    if (stick) toBottom(); else latestBtn.hidden = false;
    return it;
  }
  /**
   * 항목 치우기 (끝난 결재 줄 등).
   * @param {Object} r 방
   * @param {Object} it 항목
   * @returns {void}
   */
  function drop(r, it) {
    const arr = itemsOf(r, it.pane), i = arr.indexOf(it);
    if (i >= 0) arr.splice(i, 1);
    if (it.el) it.el.remove();
  }
  /**
   * 안내 한 줄.
   * @param {Object} r 방
   * @param {string} text 문구
   * @param {string} [pane] 'chat'(기본) | 'min'
   * @returns {Object} 붙인 항목
   */
  const note = (r, text, pane) => add(r, { kind: 'note', text, pane });
  /**
   * 답변 말풍선 다시 그리기 예약 (조각은 프레임당 한 번만). 화면에 붙어 있지 않은 방의 말풍선은 표시만 해 두고 그 방을 열 때 그린다.
   * @param {Object} it 답변 항목
   * @returns {void}
   */
  function schedule(it) {
    dirty.add(it);
    if (raf) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      const stick = sticky;
      for (const x of dirty) { if (x.el && x.el.isConnected) K().paintAsst(x); else x.stale = true; }
      dirty.clear();
      if (stick) toBottom(); else latestBtn.hidden = false;
    });
  }
  /**
   * 방 화면을 방 r 의 지금 탭(tab) 것으로 바꿔 그린다 (항목 요소는 한 번 만든 것을 다시 붙인다). 다른 방으로 바뀌면 대화 탭부터.
   * 회의록 탭이 비어 있으면 '한 바퀴가 끝나면 서기가 정리해요' 안내를 보인다.
   * @param {Object} r 방
   * @returns {void}
   */
  function render(r) {
    const prev = viewed();
    if (prev && prev !== r) prev.draft = ta.value;
    if (prev !== r) tab = 'chat';
    viewId = r.id;
    const frag = document.createDocumentFragment();
    const list = itemsOf(r, tab);
    for (const it of list) {
      frag.appendChild(it.el || build(it));
      if (it.kind === 'assistant' && it.stale) { it.stale = false; K().paintAsst(it); }
    }
    emptyEl.textContent = tr(r.ended ? 'team.min.empty_ended' : 'team.min.empty');
    if (tab === 'min' && !list.length) frag.appendChild(emptyEl);
    listEl.replaceChildren(frag);
    if (prev !== r) { ta.value = r.draft || ''; autosize(); }
    disarm();
    sticky = true;
    paint();
    toBottom();
  }

  /**
   * 방 화면 탭을 바꾼다 (같은 탭이면 그대로).
   * @param {string} t 'chat' 대화 | 'min' 회의록
   * @returns {void}
   */
  function setTab(t) {
    if (tab === t) return;
    tab = t;
    const r = viewed();
    if (r) render(r);
  }

  // ── 그리기: 머리·탭·상태·입력 ────────────────────────────
  /**
   * 화면에 붙은 방의 제목·참가자 칩(지금 말하는 이는 강조)·상태 줄("X 답변 중…")·입력창·보내기/중단 단추를 맞춘다. 끝난 방은 입력 없이 기록만 보인다.
   * @returns {void}
   */
  function paint() {
    const r = viewed();
    if (!r) return;
    titleEl.textContent = nameOf(r); titleEl.title = tr('team.title');
    const nMin = (r.minutes || []).length;
    const asks = (pane) => itemsOf(r, pane).some((it) => it.kind === 'perm'); // 그 탭에 결재 대기 줄이 있으면 탭에 빨간 점 (다른 탭을 보고 있어도 알게)
    tabChat.textContent = tr('team.tab.chat'); tabChat.classList.toggle('on', tab === 'chat'); tabChat.classList.toggle('ask', asks('chat'));
    tabsEl.hidden = !(r.auto || (r.ended && nMin)); // 회의록 탭은 자동 작성을 켠 방에만 — 대화 탭뿐이면 탭 줄을 숨긴다 (끝난 방은 남은 회의록이 있으면 보인다)
    tabMin.textContent = nMin ? tr('team.tab.min_n', { n: nMin }) : tr('team.tab.min'); tabMin.classList.toggle('on', tab === 'min'); tabMin.classList.toggle('ask', asks('min'));
    partsEl.replaceChildren();
    for (const p of r.parts) {
      const c = el('span', 'team-part' + (r.cur === p ? ' on' : '') + (p.bad ? ' bad' : ''));
      c.append(logoEl(p.service), el('span', '', p.name));
      c.title = svcName(p.service);
      partsEl.appendChild(c);
    }
    const cur = r.running ? r.cur : null;
    statusEl.hidden = !(r.running || r.ended);
    statusEl.classList.toggle('ro', !!r.ended);
    statusEl.textContent = r.ended ? tr('team.status.ended') : r.stopping ? tr('team.status.stopping') : cur ? tr(r.minuting ? 'team.min.making' : 'team.status', { name: cur.name }) : '';
    autoLab.hidden = !!r.ended; // 진행 중에도 바꿀 수 있다 (막지 않는다)
    autoChk.checked = !!r.auto;
    autoLab.lastChild.textContent = tr('team.min.btn'); autoLab.title = tr('team.min.tip');
    formEl.hidden = !!r.ended;
    ta.disabled = r.running;
    ta.placeholder = tr('team.placeholder');
    sendBtn.textContent = r.running ? tr('chat.stop') : tr('chat.send');
    sendBtn.classList.toggle('stop', r.running);
    sendBtn.disabled = r.running ? r.stopping : false;
    if (!endArm) endBtn.textContent = tr(r.ended ? 'team.del' : 'team.end');
  }
  const autosize = () => K().autosize(ta); // 입력창 높이 맞춤은 1:1 대화와 같은 것(kit)
  const disarm = () => { if (endArm) { clearTimeout(endArm); endArm = 0; } if (endBtn) endBtn.classList.remove('pri'); };
  /**
   * 방 상태가 바뀜: 화면에 붙어 있으면 다시 그리고, 목록(팀 업무 탭)에 알리고, 곧 저장한다.
   * @param {Object} r 방
   * @returns {void}
   */
  function touch(r) { if (showing(r)) paint(); changed(); saveSoon(); }

  // ── 진행 ────────────────────────────────────────────────
  /**
   * 참가자에게 보낼 말을 만든다: 방 머리말(참가자 명단 + "당신은 X") + 그 참가자가 아직 못 본 대화("이름: 말") + X 로서 답해 달라는 말.
   * 제 발언은 그 세션이 이미 알고 있으므로 빼고 보낸다.
   * @param {Object} r 방
   * @param {TeamPart} part 이번에 말할 참가자
   * @param {string} [ask] 끝에 붙일 부탁 (없으면 "X 로서 답하세요")
   * @returns {string} chat_send 로 보낼 글
   */
  function compose(r, part, ask) {
    const me = r.parts.indexOf(part);
    const user = tr('team.prompt.user');
    const roster = [user].concat(r.parts.map((p) => `${p.name} (${svcName(p.service)})`)).join(', ');
    const lines = r.log.slice(part.seen).filter((m) => m.who !== me).map((m) => `${m.who < 0 ? user : r.parts[m.who].name}: ${m.text}`);
    return [
      tr('team.prompt.head'),
      tr('team.prompt.roster', { list: roster }),
      tr('team.prompt.you', { name: part.name }),
      '',
      tr('team.prompt.since'),
      '',
      lines.join('\n\n'),
      '',
      ask || tr('team.prompt.ask', { name: part.name }),
    ].join('\n');
  }
  /**
   * 기다리던 참가자의 턴을 끝낸다: 흐르던 말풍선·도는 도구 표시를 멈추고 결재 줄을 치운 뒤 speak 의 대기를 푼다.
   * @param {Object} r 방
   * @param {TeamPart} part 참가자
   * @param {{outcome: string, error: ?string}} res 턴 결과 (outcome: "done" | "failed" | "interrupted")
   * @returns {void}
   */
  function finish(r, part, res) {
    if (!part.waiting) return;
    part.waiting = false;
    clearTimeout(part.endT); clearInterval(part.watch);
    for (const it of part.turn) {
      if (it.kind === 'assistant' && it.streaming) { it.streaming = false; schedule(it); }
      if (it.kind === 'tool' && it.running) { it.running = false; if (it.el) K().paintTool(it); }
      if (it.kind === 'perm') drop(r, it);
    }
    const done = part.wait; part.wait = null;
    if (done) done(res);
  }
  /**
   * 참가자 한 명이 말한다: 말을 보내고(chat_send) 그 턴이 끝날 때까지(turn_end, 또는 turn_end 없이 상태가 쉼·오류로 바뀔 때까지) 기다린 뒤 답을 방 기록에 넣는다.
   * 실패(보내기 거부·턴 실패)는 한 줄로 알리고 넘어간다 — 다음 참가자가 이어 말한다.
   * how 가 'minutes' 면 회의록을 부탁하고, 답은 방 기록에 넣지 않고 돌려준다.
   * @param {Object} r 방
   * @param {TeamPart} part 참가자
   * @param {string} [how] 'minutes' = 회의록 작성
   * @returns {Promise<{ok: boolean, text: string}>} 회의록 작성일 때 답 (그 밖에는 ok 만 의미)
   */
  async function speak(r, part, how) {
    const minutes = how === 'minutes';
    const pane = minutes ? 'min' : 'chat'; // 회의록 작성은 회의록 탭에 그린다 (onEvent 가 part.pane 을 본다)
    part.pane = pane;
    const me = r.parts.indexOf(part);
    const from = part.seen, upto = r.log.length;
    const text = compose(r, part, minutes ? tr('team.prompt.minutes', { name: part.name }) : undefined);
    r.cur = part; part.turn = []; part.byId = new Map(); part.active = false;
    add(r, { kind: 'speaker', speaker: minutes ? { ...speakerOf(part), sub: tr('team.min.sub') } : speakerOf(part), pane });
    touch(r);
    if (part.needOpen) { // 창을 다시 연 뒤 첫 말: 실행기가 이 세션을 다시 알게 한다 (앱을 다시 켠 뒤에는 등록부에 없다)
      part.needOpen = false;
      try { await o.invoke('chat_open', { key: part.key }); } catch (e) { bad('reopen', e); }
    }
    if (r.cancel || r.ended) { note(r, tr('team.stopped', { name: part.name }), pane); return { ok: false, text: '' }; } // 다시 여는 사이 중단·끝내기
    part.waiting = true; part.from = from; part.sending = true;
    const ended = new Promise((res) => { part.wait = res; });
    const sentAt = Date.now();
    try { await o.invoke('chat_send', { key: part.key, text }); } catch (e) {
      part.sending = false; part.waiting = false; part.wait = null; part.bad = true;
      const k = K().kindOf(e); bad('send', e);
      note(r, tr('team.fail', { name: part.name, why: k.includes('view_only') ? tr('team.why.view') : k.includes('not_found') ? tr('team.why.gone') : K().errText(k) }), pane);
      return { ok: false, text: '' };
    }
    part.sending = false;
    part.seen = upto;
    if (r.cancel || r.ended) { // 보내는 사이 중단·끝내기(stop 은 보내는 중이면 기다린다): 막 시작한 턴을 끊는다
      o.invoke('chat_interrupt', { key: part.key }).catch((e) => { bad('interrupt', e); finish(r, part, { outcome: 'interrupted', error: null }); });
    }
    // 안전망: 이벤트를 놓쳐도 영영 기다리지 않게 5초마다 상태를 묻는다 (chat_open 은 진행 중 턴을 건드리지 않는다)
    if (part.waiting) part.watch = setInterval(async () => { // (끝내기로 이미 풀렸으면 두지 않는다)
      if (!part.waiting || Date.now() - sentAt < 4000) return;
      try {
        const op = await o.invoke('chat_open', { key: part.key });
        if (part.waiting && op && !K().isBusyState(op.state)) finish(r, part, { outcome: op.state === 'error' ? 'failed' : 'interrupted', error: op.why || null });
      } catch (e) { /* 다음 회차에 */ }
    }, 5000);
    const res = await ended;
    const said = part.turn.filter((it) => it.kind === 'assistant').map((it) => (it.text || '').trim()).filter(Boolean).join('\n\n');
    if (minutes) { // 회의록: 방 기록에 넣지 않는다 (실패하면 다음 서기가 같은 대화를 받게 seen 을 되돌린다)
      if (res.outcome === 'done' && said) { part.bad = false; return { ok: true, text: said }; }
      if (res.outcome === 'interrupted') note(r, tr('team.stopped', { name: part.name }), pane);
      else if (res.outcome === 'done') note(r, tr('team.empty', { name: part.name }), pane);
      else { part.seen = from; part.bad = true; note(r, tr('team.fail', { name: part.name, why: K().errText(K().kindOf(res.error || 'failed')) }), pane); }
      return { ok: false, text: '' };
    }
    const clipped = said.length > CLIP ? said.slice(0, CLIP) + ' …' : said;
    const push = () => { r.log.push({ who: me, text: clipped, at: Date.now() }); r.lastAt = Date.now(); };
    if (res.outcome === 'done') {
      part.bad = false;
      if (clipped) push(); else note(r, tr('team.empty', { name: part.name }));
    } else if (res.outcome === 'interrupted') {
      if (clipped) push();
      note(r, tr('team.stopped', { name: part.name }));
    } else {
      part.seen = from; // 실패한 턴: 다음에 같은 대화를 다시 전한다 (겹쳐 전해지는 쪽이 빠뜨리는 것보다 낫다)
      part.bad = true;
      note(r, tr('team.fail', { name: part.name, why: K().errText(K().kindOf(res.error || 'failed')) }));
    }
    trimLog(r);
    return { ok: res.outcome === 'done', text: '' };
  }
  /**
   * 사용자가 (화면에 붙은) 방에 말한다 → 참가자들이 차례로 답한다(한 바퀴). 도는 동안 그 방의 입력은 막고 중단만 받는다.
   * @returns {Promise<void>}
   */
  async function send() {
    const r = viewed();
    const text = ta.value.trim();
    if (!r || r.ended || r.running || !text) return;
    ta.value = ''; r.draft = ''; autosize();
    setTab('chat'); // 회의록 탭에서 말해도 답은 대화 탭에 쌓인다
    r.running = true; r.cancel = false; r.stopping = false; r.cut = false;
    r.log.push({ who: -1, text, at: Date.now() }); r.lastAt = Date.now();
    add(r, { kind: 'user', text, speaker: { service: 'user', name: tr('team.prompt.user') } });
    toBottom();
    touch(r);
    for (const part of r.parts) {
      if (r.cancel || r.ended) break;
      await speak(r, part);
    }
    r.running = false; r.stopping = false; r.cur = null;
    touch(r);
    if (!r.cancel) await makeMinutes(r); // 중지·끝내기로 끊긴 바퀴 뒤에는 쓰지 않는다
    if (showing(r) && OfficeChat.extraOpen()) setTimeout(() => { try { ta.focus(); } catch (e) { /* 무시 */ } }, 0);
  }
  /**
   * 중단: (화면에 붙은 방에서) 지금 말하는 참가자의 턴을 끊고(chat_interrupt) 이번 바퀴의 남은 참가자는 건너뛴다.
   * @returns {Promise<void>}
   */
  async function stop() {
    const r = viewed();
    if (!r || !r.running || r.stopping) return;
    r.cancel = true; r.stopping = true; touch(r);
    const p = r.cur;
    if (!p || !p.waiting || p.sending) return; // 보내는 중이면 speak 가 보낸 뒤 끊는다 (지금 끊으면 not_running 으로 풀리고 턴은 그대로 돈다)
    try { await o.invoke('chat_interrupt', { key: p.key }); } catch (e) { bad('interrupt', e); finish(r, p, { outcome: 'interrupted', error: null }); } // 이미 끝난 턴이면 바로 푼다
  }
  /**
   * 회의록 파일 본문: 제목·일시·참가자·작성자 머리 + 서기가 쓴 회의록 + 대화 기록 전체.
   * @param {Object} r 방
   * @param {TeamPart} by 작성한 참가자
   * @param {string} body 서기가 쓴 회의록(마크다운)
   * @param {number} at 작성 시각 (epoch ms)
   * @returns {string} 마크다운
   */
  function minutesDoc(r, by, body, at) {
    const user = tr('team.prompt.user');
    const fmt = (ms) => new Date(ms).toLocaleString();
    const first = (r.log[0] && r.log[0].at) || r.createdAt;
    const who = [user].concat(r.parts.map((p) => `${p.name} (${svcName(p.service)})`)).join(', ');
    const out = [`# ${tr('team.min.h')} — ${nameOf(r)}`, '', `- ${tr('team.min.when')}: ${fmt(first)} ~ ${fmt(at)}`, `- ${tr('team.min.who')}: ${who}`,
      `- ${tr('team.min.by')}: ${by.name} (${svcName(by.service)})`, '', body.trim(), '', '---', '', `## ${tr('team.min.log')}`, ''];
    for (const m of r.log) out.push(`**${m.who < 0 ? user : r.parts[m.who].name}** · ${fmt(m.at || at)}`, '', m.text.trim(), '');
    return out.join('\n');
  }
  /**
   * 회의록을 쓸 차례인지: 자동 작성이 켜져 있고, 끝난 방·도는 중이 아니고, 마지막 회의록 뒤에 참가자 답이 하나라도 있다.
   * @param {Object} r 방
   * @returns {boolean}
   */
  const minutesDue = (r) => !!r && !!r.auto && !r.ended && !r.running && r.log.slice(r.minutesAt || 0).some((m) => m.who >= 0);
  /**
   * 회의록을 만든다(쓸 차례일 때만 — minutesDue): 서기(첫 참가자부터, 답하지 못한 참가자는 뒤로)에게 정리를 부탁하고, 실패하면 다음 참가자에게 넘긴다.
   * 받은 회의록에 머리·대화 기록을 붙여 파일로 저장하고(minutes_save, 앞 회의록 파일이 있으면 그 파일을 덮어쓴다) 회의록 탭의 최신 회의록 1장을 갈아 끼운다. 도는 동안 입력은 막고 중단만 받는다.
   * @param {Object} r 방
   * @returns {Promise<boolean>} 회의록을 받았으면 true (파일 저장 실패여도 방에는 남는다)
   */
  async function makeMinutes(r) {
    if (!minutesDue(r)) return false;
    r.running = true; r.minuting = true; r.cancel = false; r.stopping = false; r.cut = false;
    touch(r);
    let text = '', by = null;
    for (const p of r.parts.filter((x) => !x.bad).concat(r.parts.filter((x) => x.bad))) {
      if (r.cancel || r.ended) break;
      const res = await speak(r, p, 'minutes');
      if (res.ok) { text = res.text; by = p; break; }
    }
    r.running = false; r.minuting = false; r.stopping = false; r.cur = null;
    if (!by || r.ended) { touch(r); return false; }
    const at = Date.now();
    let file = '';
    const prev = (r.minutes || []).slice(-1)[0];
    try { file = (await o.invoke('minutes_save', { title: nameOf(r), body: minutesDoc(r, by, text, at), file: (prev && prev.file) || null })) || ''; } catch (e) { bad('minutes', e); }
    const m = { at, by: by.name, svc: by.service, file, text, pos: r.log.length };
    r.minutes = (r.minutes || []).slice(0, -1).concat(m); // 최신 1장을 갈아 끼운다 (파일도 같은 것을 덮어썼다)
    r.minutesAt = r.log.length; r.lastAt = at;
    r.mitems = []; // 회의록 탭을 남은 회의록들로 다시 만든다 (앞 장·작성 중 항목을 치운다)
    for (const x of r.minutes) addMinutes(r, x);
    if (showing(r) && tab === 'min') render(r);
    o.toast(tr(file ? 'team.min.saved' : 'team.min.save_fail'));
    touch(r);
    return true;
  }
  /**
   * 방을 끝낸다: 도는 중이면 끊고, 고양이들을 제자리로 돌려보낸다. 방은 '끝난 팀 업무'로 남아 기록을 볼 수 있다(읽기 전용). 참가자들의 1:1 대화는 그대로 남는다.
   * @param {string} id 방 id
   * @returns {void}
   */
  function end(id) {
    const r = rooms.get(id);
    if (!r || r.ended) return;
    r.cancel = true;
    const p = r.cur;
    if (r.running && p && p.waiting) { o.invoke('chat_interrupt', { key: p.key }).catch(() => {}); finish(r, p, { outcome: 'interrupted', error: null }); }
    for (const x of r.parts) { clearTimeout(x.endT); clearInterval(x.watch); }
    r.ended = true; r.cut = false; r.lastAt = Date.now();
    try { o.onStage(r.id, null); } catch (e) { bad('stage', e); }
    prune();
    disarm();
    touch(r);
    o.toast(tr('team.ended'));
  }
  /**
   * 끝난 방을 지운다 (기록도 함께). 진행 중인 방은 먼저 끝내야 한다.
   * @param {string} id 방 id
   * @returns {void}
   */
  function remove(id) {
    const r = rooms.get(id);
    if (!r || !r.ended) return;
    rooms.delete(id);
    if (viewId === id) { viewId = null; listEl.replaceChildren(); if (OfficeChat.extraOpen()) OfficeChat.hide(); }
    changed(); save();
  }
  /**
   * 팀 업무 목록 (panel.js 가 그린다): 진행 중인 방과 끝난 방, 최근 활동 순.
   * @returns {TeamListItem[]}
   */
  function list() {
    const open = !!o && typeof OfficeChat !== 'undefined' && OfficeChat.extraOpen();
    return [...rooms.values()].sort((a, b) => b.lastAt - a.lastAt).map((r) => ({
      id: r.id, name: nameOf(r), parts: r.parts.map((p) => ({ provider: PROVIDER[p.service] || 'claude', name: p.name })),
      status: r.ended ? 'ended' : r.running ? (r.items.concat(r.mitems || []).some((it) => it.kind === 'perm') ? 'approval' : 'answering') : 'idle',
      speaker: r.running && r.cur ? r.cur.name : '', lastAt: r.lastAt, ended: !!r.ended, viewing: open && showing(r),
    }));
  }
  /**
   * "chat" 이벤트 수신 (office.js 가 OfficeChat.onEvent 와 함께 넘긴다). 진행 중인 방의 참가자 열쇠가 아니면 버린다(한 세션은 한 방에만 있다).
   * 지금 답을 기다리는 참가자의 이벤트만 방 목록에 그린다(그 세션을 1:1 로 따로 쓰는 턴은 방에 섞지 않는다). 모양은 runner.rs 의 AgentEvent(serde tag "t").
   * @param {{key: string, seq: number, ev: Object}} p 이벤트
   * @returns {void}
   */
  function onEvent(p) {
    if (!p || !p.key || !p.ev) return;
    let r = null, part = null;
    for (const x of rooms.values()) { if (x.ended) continue; const q = x.parts.find((y) => y.key === p.key); if (q) { r = x; part = q; break; } }
    if (!part) return;
    const ev = p.ev;
    if (ev.t === 'rekey') { // 세션 id 확정으로 열쇠가 바뀜(사본의 첫 턴 등): 따라가고 저장·연출도 새 열쇠로
      const old = part.key; part.key = ev.to;
      try { o.onRekey(old, ev.to); o.onStage(r.id, r.parts.map((x) => x.key)); } catch (e) { bad('rekey', e); }
      save();
      return;
    }
    if (!part.waiting) return;
    const sp = speakerOf(part);
    const asst = (id) => {
      let it = part.byId.get('m:' + id);
      if (!it) { it = add(r, { kind: 'assistant', id, text: '', streaming: true, speaker: sp, pane: part.pane }); part.byId.set('m:' + id, it); part.turn.push(it); }
      return it;
    };
    switch (ev.t) {
      case 'state':
        if (K().isBusyState(ev.state)) { part.active = true; clearTimeout(part.endT); }
        else if (part.active || ev.state === 'error' || ev.state === 'view_only') {
          // turn_end 없이 끝나는 길(시작 실패·보내기 시간 초과·결재 시간 초과·강제 종료): 잠깐 기다려도 turn_end 가 없으면 여기서 끝낸다
          clearTimeout(part.endT);
          part.endT = setTimeout(() => finish(r, part, { outcome: ev.state === 'idle' ? 'interrupted' : 'failed', error: ev.reason || null }), 700);
        }
        break;
      case 'delta': { const it = asst(ev.item); it.text += ev.text || ''; it.streaming = true; schedule(it); break; }
      case 'message': { const it = asst(ev.item); it.text = ev.text || ''; it.streaming = false; schedule(it); break; }
      case 'tool_start': {
        const it = add(r, { kind: 'tool', id: ev.item, running: true, speaker: sp, pane: part.pane, tool: { kind: ev.kind || 'other', title: ev.title || '', detail: ev.detail || '', ok: null, summary: '' } });
        part.byId.set('t:' + ev.item, it); part.turn.push(it);
        break;
      }
      case 'tool_end': {
        const it = part.byId.get('t:' + ev.item);
        if (it) { it.running = false; it.tool.ok = !!ev.ok; it.tool.summary = ev.summary || ''; if (it.el) K().paintTool(it); }
        break;
      }
      case 'approval': { // 결재 대기: 1:1 과 같은 줄(수락/거절·질문 선택지)을 방 안에 그대로
        const it = add(r, { kind: 'perm', permit: ev.permit, question: !!ev.question, info: null, speaker: sp, pane: part.pane });
        it.onGone = () => { drop(r, it); if (showing(r)) paint(); changed(); };
        part.byId.set('p:' + ev.permit, it); part.turn.push(it);
        K().fillPerm(null, it).then(() => { if (sticky && showing(r)) toBottom(); }); // 내용(도구·명령)이 채워져 줄이 길어지면 단추가 보이게 다시 맨 아래로
        if (showing(r)) paint(); // 탭의 결재 점
        changed();
        break;
      }
      case 'approval_done': { const it = part.byId.get('p:' + ev.permit); if (it) { part.byId.delete('p:' + ev.permit); drop(r, it); if (showing(r)) paint(); changed(); } break; }
      case 'notice': {
        const k = 'chat.notice.' + String(ev.code || '');
        note(r, tr(k) !== k ? tr(k) : tr('chat.notice.other', { code: ev.code || '' }), part.pane);
        break;
      }
      case 'turn_end': finish(r, part, { outcome: ev.outcome || 'done', error: ev.error || null }); break;
      default: break; // user_message(보낸 머리말 되울림) · turn_start · usage 는 방에 그리지 않는다
    }
  }

  // ── 방 열기 ─────────────────────────────────────────────
  /**
   * 방을 대화 도크에 연다 (팀 업무 목록의 행을 눌렀을 때). 끝난 방은 기록만 보인다.
   * @param {string} id 방 id
   * @returns {void}
   */
  function open(id) {
    const r = rooms.get(id);
    if (!o || !r) return;
    o.onShow();
    render(r);
    OfficeChat.showExtra();
    toBottom();
    changed();
    setTimeout(() => { try { if (!ta.disabled && !r.ended) ta.focus(); } catch (e) { /* 무시 */ } }, 0);
  }
  /**
   * 준비된 참가 세션들로 방을 만든다: 이름을 정하고(고양이 이름, 겹치면 번호) 고양이들을 회의실로 부른 뒤 방 화면을 연다.
   * @param {Array<{key: string, service: string}>} parts0 참가 세션들 (2개 이상)
   * @returns {void}
   */
  function start(parts0) {
    const used = new Map();
    const parts = parts0.map((x) => {
      let name = o.nameOf(x.key) || svcName(x.service);
      const n = (used.get(name) || 0) + 1; used.set(name, n);
      if (n > 1) name = `${name} ${n}`;
      return { key: x.key, service: x.service, name, seen: 0, waiting: false, wait: null, turn: [], byId: new Map(), bad: false };
    });
    const now = Date.now();
    const r = { id: 't' + now.toString(36) + Math.random().toString(36).slice(2, 6), parts, log: [], items: [], running: false, cancel: false, stopping: false, cur: null, ended: false, cut: false, createdAt: now, lastAt: now, draft: '', auto: true };
    rooms.set(r.id, r);
    prune();
    note(r, tr('team.note.keep'));
    let staged = true;
    try { staged = o.onStage(r.id, parts.map((p) => p.key)) !== false; } catch (e) { bad('stage', e); }
    if (!staged) o.toast(tr('team.no_room')); // 회의실이 모자라도 대화는 그대로 한다
    save();
    try { o.onListed(); } catch (e) { /* 무시 */ }
    open(r.id);
  }

  // ── 만들기 창 ───────────────────────────────────────────
  let modal = null, opening = false;
  /**
   * 팀 채팅 만들기 창: 참가자(새 Claude · 새 Codex · 지금 있는 고양이들) · 새 세션의 작업 폴더 · 승인 방식을 고른다.
   * 지금 있는 고양이를 고르면 chat_open 으로 상태를 확인한다 — 다른 창에서 쓰는 대화(보기만)는 사본으로 참가하거나, Codex 가 쉬는 중이면 이어받아 참가할 수 있다.
   * 이미 다른 팀 채팅에 참가 중인 고양이는 고를 수 없다(한 세션은 한 방에만).
   * @returns {Promise<void>}
   */
  async function openNew() {
    if (!o || modal || opening) return;
    prune();
    if ([...rooms.values()].filter((r) => !r.ended).length >= MAX_ROOMS) { o.toast(tr('team.new.max_rooms', { n: MAX_ROOMS })); return; }
    opening = true;
    let services = [];
    try { services = (await o.invoke('chat_services')) || []; } catch (e) { bad('services', e); } finally { opening = false; }
    const have = new Map(services.map((x) => [String(x.service).toLowerCase(), x]));
    const svcs = ['claude', 'codex', 'antigravity'].map((id) => ({ id, ...(have.get(id) || { installed: id !== 'antigravity', logged_in: true }) }));
    const usable = (s) => s.installed && s.logged_in !== false;
    const recent = (o.recentFolders() || []).slice(0, 8);
    const taken = new Set(keys());
    const cands = (o.sessions() || []).map((c) => ({ ...c, on: false, checking: false, state: '', why: '', canTake: false, how: 'direct', off: taken.has(c.key) ? 'team.new.inroom' : '', fixed: taken.has(c.key) }));
    const st = { fresh: { claude: usable(svcs[0]), codex: usable(svcs[1]), antigravity: false }, cwd: recent[0] || '', mode: 'ask', busy: false, err: '' }; // Antigravity 새 고양이는 고를 때만
    const anyFresh = () => Object.values(st.fresh).some(Boolean);
    const LOAD = typeof OfficeLoading !== 'undefined' ? OfficeLoading : null;
    modal = el('div', 'chat-modal');
    const mine = modal;
    const card = el('div', 'chat-modal-c');
    modal.appendChild(card);
    const close = () => { if (modal !== mine) return; document.removeEventListener('keydown', onKey, true); mine.remove(); modal = null; };
    const onKey = (e) => { if (e.key === 'Escape') { e.stopPropagation(); if (!st.busy) close(); } };
    document.addEventListener('keydown', onKey, true);
    modal.addEventListener('mousedown', (e) => { if (e.target === modal && !st.busy) close(); });
    const count = () => Object.values(st.fresh).filter(Boolean).length + cands.filter((c) => c.on).length;
    const tail = (p) => p.split(/[\\/]/).filter(Boolean).slice(-2).join('/') || p;
    /**
     * 고른 기존 세션의 상태를 확인한다 (chat_open): 답변 중이면 참가 불가, 보기만이면 사본·이어받기 중 고르게 한다.
     * @param {Object} c 후보
     * @returns {Promise<void>}
     */
    const check = async (c) => {
      c.checking = true; c.off = ''; paintM();
      try {
        const op = await o.invoke('chat_open', { key: c.key });
        c.state = op.state || 'idle'; c.why = op.why || ''; c.canTake = !!(op.meta && op.meta.can_takeover);
        if (K().isBusyState(c.state)) { c.on = false; c.off = 'team.new.busy'; }
        else if (c.why === 'bad_cwd') { c.on = false; c.off = 'team.new.unavail'; } // 작업 폴더가 없거나 쓸 수 없는 대화: 사본도 못 만든다
        else c.how = c.state === 'view_only' ? 'fork' : 'direct';
      } catch (e) { bad('check', e); c.on = false; c.off = 'team.new.unavail'; }
      c.checking = false;
      if (modal === mine) paintM();
    };
    const row = (on, dis, parts, onClick) => {
      const b = el('button', 'team-row' + (on ? ' on' : '') + (dis ? ' dis' : '')); b.type = 'button'; b.disabled = !!dis;
      b.appendChild(el('span', 'team-ck', on ? '✓' : ''));
      for (const x of parts) b.appendChild(x);
      b.addEventListener('click', onClick);
      return b;
    };
    const paintM = () => {
      card.replaceChildren();
      card.appendChild(el('h3', 'chat-modal-h', tr('team.new.title')));
      const x = el('button', 'chat-modal-x', '×'); x.type = 'button'; x.title = tr('chat.new.cancel'); x.addEventListener('click', () => { if (!st.busy) close(); });
      card.appendChild(x);
      card.appendChild(el('div', 'chat-ban note', tr('team.new.sub')));
      // 참가자: 새 고양이
      card.appendChild(el('div', 'chat-lb', tr('team.new.parts')));
      const rows = el('div', 'team-rows');
      for (const s of svcs) {
        const ok = usable(s);
        const sub = !s.installed ? tr('team.new.need_install') : s.logged_in === false ? tr('team.new.need_login') : tr('team.new.add_sub');
        rows.appendChild(row(st.fresh[s.id], !ok, [logoEl(s.id), el('b', '', tr('team.new.add', { svc: svcName(s.id) })), el('small', '', sub)], () => { st.fresh[s.id] = !st.fresh[s.id]; st.err = ''; paintM(); }));
      }
      card.appendChild(rows);
      // 참가자: 지금 있는 고양이들
      if (cands.length) {
        card.appendChild(el('div', 'chat-lb', tr('team.new.existing')));
        const ex = el('div', 'team-rows');
        for (const c of cands) {
          const sub = c.checking ? tr('team.new.checking') : c.off ? tr(c.off) : [svcName(c.service), c.title || c.project].filter(Boolean).join(' · ');
          const b = row(c.on, c.fixed, [logoEl(c.service), el('b', '', c.name), el('small', '', sub)], () => {
            if (c.checking || c.fixed) return;
            c.on = !c.on; st.err = '';
            if (c.on) check(c); else paintM();
          });
          ex.appendChild(b);
          if (c.on && !c.checking && c.state === 'view_only') { // 다른 창에서 쓰는 대화: 사본으로 참가 / (Codex 쉼 구간) 이어받아 참가
            const how = el('div', 'team-how');
            how.appendChild(el('span', '', tr('team.new.view')));
            for (const h of ['fork'].concat(c.canTake ? ['takeover'] : [])) {
              const hb = el('button', 'chat-btn' + (c.how === h ? ' on' : ''), tr('team.new.' + h)); hb.type = 'button';
              hb.addEventListener('click', () => { c.how = h; paintM(); });
              how.appendChild(hb);
            }
            if (c.how === 'takeover') how.appendChild(el('div', '', tr('chat.takeover.confirm')));
            ex.appendChild(how);
          }
        }
        card.appendChild(ex);
      }
      // 새 고양이의 작업 폴더·승인 방식 (새 대화 창과 같은 방식)
      if (anyFresh()) {
        card.appendChild(el('div', 'chat-lb', tr('team.new.folder')));
        const fl = el('div', 'chat-folders');
        const shown = st.cwd && !recent.includes(st.cwd) ? [st.cwd].concat(recent) : recent;
        for (const f of shown.slice(0, 6)) {
          const b = el('button', 'chat-fold' + (st.cwd === f ? ' on' : ''), tail(f)); b.type = 'button'; b.title = f;
          b.addEventListener('click', () => { st.cwd = f; paintM(); });
          fl.appendChild(b);
        }
        const pick = el('button', 'chat-btn', tr('chat.new.pick')); pick.type = 'button';
        pick.addEventListener('click', async () => { try { const p = await o.invoke('pick_folder'); if (p) { st.cwd = p; st.err = ''; paintM(); } } catch (e) { bad('pick', e); } });
        fl.appendChild(pick);
        card.appendChild(fl);
        card.appendChild(el('div', 'chat-lb', tr('chat.new.mode')));
        const md = el('div', 'chat-modes');
        for (const m of ['ask', 'accept_edits', 'read_only']) {
          const b = el('button', 'chat-mode' + (st.mode === m ? ' on' : ''), tr('chat.mode.' + m)); b.type = 'button';
          b.addEventListener('click', () => { st.mode = m; paintM(); });
          md.appendChild(b);
        }
        card.appendChild(md);
        if (st.fresh.claude) K().trustNote(card, st.cwd, st, paintM);
      }
      card.appendChild(el('div', 'chat-ban note', tr('team.note.keep')));
      if (st.err) card.appendChild(el('div', 'chat-ban err', st.err));
      const acts = el('div', 'chat-modal-a');
      const cancel = el('button', 'chat-btn', tr('chat.new.cancel')); cancel.type = 'button'; cancel.disabled = st.busy; cancel.addEventListener('click', close);
      const go = el('button', 'chat-btn pri', tr('team.new.start')); go.type = 'button';
      go.disabled = st.busy || cands.some((c) => c.on && c.checking);
      go.addEventListener('click', () => {
        const n = count();
        if (n < 2) { st.err = tr('team.new.need2'); paintM(); return; }
        if (n > MAX_PARTS) { st.err = tr('team.new.max', { n: MAX_PARTS }); paintM(); return; }
        st.busy = true; st.err = ''; paintM();
        const making = make();
        (LOAD ? LOAD.wrap(making, card, tr('team.new.making'), { delay: 120 }) : making).then((made) => { close(); start(made); }, (e) => {
          bad('new', e); st.busy = false;
          st.err = K().kindOf(e).includes('busy_limit') ? tr('chat.err.busy_limit') : tr('team.new.fail');
          if (modal === mine) paintM();
        });
      });
      acts.append(cancel, go);
      card.appendChild(acts);
    };
    /**
     * 참가 세션들을 준비한다: 새 세션 만들기(chat_new) · 사본 만들기(chat_fork) · 이어받기(chat_takeover). 하나라도 실패하면 이번에 만든 세션은 닫고 실패로 끝낸다.
     * @returns {Promise<Array<{key: string, service: string}>>} 참가 세션들
     */
    const make = async () => {
      const out = [], made = [];
      try {
        for (const s of svcs) {
          if (!st.fresh[s.id]) continue;
          const r = await o.invoke('chat_new', { service: s.id, cwd: st.cwd, mode: st.mode, trustAck: true, trustDir: s.id === 'claude' && st.trustIt === st.cwd });
          if (!r || !r.key) throw new Error('no_key');
          made.push(r.key); out.push({ key: r.key, service: s.id });
        }
        for (const c of cands) {
          if (!c.on) continue;
          if (c.how === 'fork') {
            const r = await o.invoke('chat_fork', { key: c.key });
            if (!r || !r.key) throw new Error('no_key');
            made.push(r.key); out.push({ key: r.key, service: c.service });
          } else {
            if (c.how === 'takeover') await o.invoke('chat_takeover', { key: c.key });
            const op = await o.invoke('chat_open', { key: c.key }); // 그사이 다른 창이 쓰기 시작했으면 참가시키지 않는다
            if (!op || op.state === 'view_only' || K().isBusyState(op.state)) throw new Error('view_only');
            out.push({ key: c.key, service: c.service });
          }
        }
      } catch (e) {
        for (const k of made) o.invoke('chat_close', { key: k }).catch(() => {});
        throw e;
      }
      if (made.length) { try { await o.onCreated(made); } catch (e) { bad('created', e); } }
      return out;
    };
    paintM();
    o.widgets.appendChild(modal);
  }
  /**
   * 진행 중인 방들에 참가한 세션 열쇠들.
   * @returns {string[]}
   */
  function keys() {
    const out = [];
    for (const r of rooms.values()) if (!r.ended) for (const p of r.parts) out.push(p.key);
    return out;
  }

  // ── 시작 ────────────────────────────────────────────────
  /**
   * 방 화면 요소를 만들어 대화 도크에 얹고, 저장해 둔 방들을 불러온다 (OfficeChat.init 뒤에 부른다).
   * @param {TeamOpts} opts 콜백 묶음
   * @returns {void}
   */
  function init(opts) {
    o = opts;
    view = el('div', 'team-view');
    const head = el('header', 'team-head');
    titleEl = el('span', 'team-title', tr('team.title'));
    autoLab = el('label', 'res-chk team-auto'); autoChk = el('input'); autoChk.type = 'checkbox';
    autoLab.append(autoChk, el('span', '', tr('team.min.btn')));
    autoChk.addEventListener('change', () => {
      disarm();
      const r = viewed();
      if (!r) return;
      r.auto = autoChk.checked;
      if (!r.auto) { if (r.minuting) stop(); setTab('chat'); } // 끄면 쓰던 회의록을 멈추고 회의록 탭을 닫는다 (만들어 둔 회의록·파일은 그대로)
      touch(r);
      makeMinutes(r); // 켠 순간 정리할 대화가 있으면 바로 한 번 쓴다 (도는 중이면 그 바퀴가 끝날 때)
    });
    endBtn = el('button', 'chat-btn', tr('team.end')); endBtn.type = 'button';
    endBtn.addEventListener('click', () => { // 한 번 더 눌러야 끝난다·지워진다 (3초 안)
      const r = viewed();
      if (!r) return;
      if (endArm) { disarm(); if (r.ended) remove(r.id); else end(r.id); return; } // 끝내기는 끝내기만 (회의록은 '회의록 자동 작성' 체크로 따로)
      endBtn.textContent = tr(r.ended ? 'team.del.confirm' : 'team.end.confirm'); endBtn.classList.add('pri');
      endArm = setTimeout(() => { endArm = 0; endBtn.classList.remove('pri'); paint(); }, 3000);
    });
    const x = el('button', 'chat-ib chat-x', '×'); x.type = 'button';
    x.addEventListener('click', () => OfficeChat.hide()); // 방은 그대로 두고 화면만 닫는다 (팀 업무 목록에서 다시 연다)
    head.append(titleEl, el('span', 'chat-sp'), x); // 제목을 넓게: 회의록 자동 작성 체크·끝내기 단추는 아래 탭 줄 오른쪽에
    tabsEl = el('div', 'chat-tabs team-tabs'); // 제목 밑 탭: 대화 | 회의록
    tabChat = el('button', '', tr('team.tab.chat')); tabChat.type = 'button'; tabChat.addEventListener('click', () => setTab('chat'));
    tabMin = el('button', '', tr('team.tab.min')); tabMin.type = 'button'; tabMin.addEventListener('click', () => setTab('min'));
    tabsEl.append(tabChat, tabMin);
    const bar = el('div', 'team-bar'); // 제목 밑 줄: 왼쪽 탭(대화 | 회의록) · 오른쪽 회의록 자동 작성 체크·끝내기 단추
    const acts = el('span', 'team-acts');
    acts.append(autoLab, endBtn);
    bar.append(tabsEl, acts);
    emptyEl = el('div', 'team-min-empty');
    partsEl = el('div', 'team-parts');
    const wrap = el('div', 'chat-listw');
    listEl = el('div', 'chat-list');
    latestBtn = el('button', 'chat-latest', tr('chat.latest')); latestBtn.type = 'button'; latestBtn.hidden = true;
    latestBtn.addEventListener('click', toBottom);
    wrap.append(listEl, latestBtn);
    statusEl = el('div', 'team-status'); statusEl.hidden = true;
    formEl = el('form', 'chat-form');
    ta = el('textarea', 'chat-ta'); ta.rows = 1;
    sendBtn = el('button', 'chat-send', tr('chat.send')); sendBtn.type = 'submit';
    formEl.append(ta, sendBtn);
    view.append(head, bar, partsEl, wrap, statusEl, formEl);
    OfficeChat.mountExtra(view, () => { disarm(); const r = viewed(); if (r) r.draft = ta.value; changed(); });

    listEl.addEventListener('scroll', () => { sticky = nearBottom(); if (sticky) latestBtn.hidden = true; });
    ta.addEventListener('input', autosize);
    ta.addEventListener('keydown', (e) => {
      if (e.key !== 'Enter' || e.shiftKey || e.isComposing || e.keyCode === 229) return; // 줄바꿈·한글 조합 중 Enter 는 무시
      e.preventDefault(); send();
    });
    formEl.addEventListener('submit', (e) => { e.preventDefault(); const r = viewed(); if (r && r.running) stop(); else send(); });
    window.addEventListener('meow-lang', () => { latestBtn.textContent = tr('chat.latest'); paint(); });
    window.addEventListener('pagehide', save); // 창이 닫힐 때: 돌던 바퀴는 끊긴 것으로 적힌다
    restore().catch((e) => { bad('restore', e); loaded = true; }).finally(changed);
  }

  return { init, openNew, open, remove, list, onEvent, keys, minutesDue, active: () => [...rooms.values()].some((r) => !r.ended) };
})();
