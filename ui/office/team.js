/**
 * @file 팀 채팅방 (OfficeTeam) — 회의실. 설계서: docs/CHAT-DESIGN.md 9장(회의실 확장점)의 첫 단계.
 * 사용자와 참가자(Claude·Codex 세션) 여럿이 한 방에서 이야기한다. 사용자가 말하면 참가자들이 차례로(한 명씩) 답하고, 뒤에 답하는 참가자는 앞 참가자의 답을 본다.
 * 진행(누가 다음에 말하는지·무엇을 보여 주는지)은 이 파일(화면 쪽)이 맡는다: 참가자마다 기존 1:1 세션 하나(chat_new · chat_fork · chat_takeover 로 준비)에
 * chat_send 로 "방 머리말 + 그 참가자가 마지막으로 말한 뒤의 대화 + 답해 달라는 말"을 보내고, 그 열쇠의 "chat" 이벤트(delta·message·tool_*·approval·turn_end·state)를 모아 방 목록에 그린다.
 * 방은 사무실 창이 열려 있는 동안만 산다(저장하지 않음). 창을 닫아도 참가자들의 1:1 세션은 Rust 쪽에 그대로 남는다.
 * 화면: 대화 도크 안에 얹는다(OfficeChat.mountExtra). 말풍선·마크다운·도구 항목·결재 줄은 OfficeChat.kit 을 그대로 쓴다(항목에 speaker 를 붙이고 말한 이 머리는 kind 'speaker').
 * 사무실 연출: 방이 있는 동안 참가 고양이들은 한 회의실에 모여 앉는다(opts.onStage → demo.setTeam).
 * 보안: 모델 출력은 글자로만 그린다(kit). 대화 본문을 로그로 보내지 않는다(오류는 종류만).
 * Tauri 명령: chat_services · chat_open · chat_new · chat_fork · chat_takeover · chat_send · chat_interrupt · chat_close · pick_folder · log_ui (+ kit 이 쓰는 answer_permit · get_permits).
 * 공개 API: OfficeTeam.{ init(opts), open(), onEvent(payload), active(), keys() }.
 *
 * @typedef {Object} TeamOpts
 * @property {HTMLElement} widgets 만들기 창을 붙일 #widgets
 * @property {function(string, *=):Promise<*>} invoke Tauri invoke
 * @property {function(string):void} toast 토스트
 * @property {function():Array<{key:string, service:string, name:string, title:string, project:string}>} sessions 지금 사무실에 있는 고양이 중 대화할 수 있는 세션들 (service: "claude" | "codex")
 * @property {function(string):string} nameOf 세션 열쇠 → 고양이 이름(품종 이름)
 * @property {function():string[]} recentFolders 최근 작업 폴더들
 * @property {function(string[]):Promise<void>} onCreated 새 세션·사본이 만들어짐 (열쇠들) — 고양이를 출근시킨다
 * @property {function(?string[]):boolean} onStage 참가 고양이들을 회의실로(열쇠들) / 제자리로(null). 한 회의실에 다 앉힐 수 있으면 true
 * @property {function(string, string):void} onRekey 참가 세션의 열쇠가 바뀜 (이전, 새)
 * @property {function(boolean):void} onActive 방이 생기거나 끝남 (단추 표시용)
 * @property {function():void} onShow 방 화면을 보이기 직전 (고른 고양이 선택 해제)
 *
 * @typedef {Object} TeamPart 참가자
 * @property {string} key 세션 열쇠
 * @property {string} service "claude" | "codex"
 * @property {string} name 방에서 쓰는 이름(고양이 이름, 겹치면 번호)
 * @property {number} seen 이 참가자에게 이미 전한 대화 기록 수(room.log 의 앞에서부터)
 * @property {boolean} waiting 지금 이 참가자의 답을 기다리는 중
 */
'use strict';

const OfficeTeam = (() => {
  const MAX_PARTS = 6; // 회의실 한 방의 자리 수
  const CLIP = 8000; // 다른 참가자에게 전하는 한 발언의 글자 수 상한
  const PROVIDER = { claude: 'claude', codex: 'chatgpt' };
  /** @type {TeamOpts} */
  let o = null;
  let view, partsEl, listEl, statusEl, ta, sendBtn, latestBtn, endBtn;
  let room = null; // { parts, log: [{who, text}], items, running, cancel, stopping, cur }
  let uid = 0, sticky = true, raf = 0, endArm = 0;
  const dirty = new Set();

  const tr = (k, p) => (typeof t === 'function' ? t(k, p) : k);
  const K = () => OfficeChat.kit;
  const el = (tag, cls, text) => K().el(tag, cls, text);
  const bad = (what, e) => { try { o.invoke('log_ui', { level: 'warn', message: `team: ${what} ${K().kindOf(e)}` }); } catch (_) { /* 무시 */ } };
  const svcName = (svc) => tr('team.svc.' + svc);
  const logoEl = (svc) => { const i = el('i', 'pv-logo pv-' + (PROVIDER[svc] || 'claude')); i.setAttribute('aria-hidden', 'true'); return i; };
  const speakerOf = (p) => ({ service: p.service, provider: PROVIDER[p.service] || 'claude', name: p.name, sub: svcName(p.service) });

  // ── 목록 ────────────────────────────────────────────────
  const nearBottom = () => listEl.scrollHeight - listEl.scrollTop - listEl.clientHeight < 48;
  const toBottom = () => { listEl.scrollTop = listEl.scrollHeight; sticky = true; latestBtn.hidden = true; };
  /**
   * 항목을 방 목록 맨 아래에 붙인다.
   * @param {Object} it 항목 (chat.js 와 같은 모양 + speaker)
   * @returns {Object} 붙인 항목
   */
  function add(it) {
    it.u = ++uid;
    room.items.push(it);
    const stick = sticky;
    listEl.appendChild(K().build(it));
    while (room.items.length > 600) { const old = room.items.shift(); if (old.el) old.el.remove(); }
    if (stick) toBottom(); else latestBtn.hidden = false;
    return it;
  }
  /**
   * 항목 치우기 (끝난 결재 줄 등).
   * @param {Object} it 항목
   * @returns {void}
   */
  function drop(it) {
    if (!room) return;
    const i = room.items.indexOf(it);
    if (i >= 0) room.items.splice(i, 1);
    if (it.el) it.el.remove();
  }
  const note = (text) => add({ kind: 'note', text });
  /**
   * 답변 말풍선 다시 그리기 예약 (조각은 프레임당 한 번만).
   * @param {Object} it 답변 항목
   * @returns {void}
   */
  function schedule(it) {
    dirty.add(it);
    if (raf) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      const stick = sticky;
      for (const x of dirty) if (x.el && x.el.isConnected) K().paintAsst(x);
      dirty.clear();
      if (stick) toBottom(); else latestBtn.hidden = false;
    });
  }

  // ── 그리기: 머리·상태·입력 ───────────────────────────────
  /**
   * 참가자 칩(지금 말하는 이는 강조), 상태 줄("X 답변 중…"), 입력창·보내기/중단 단추를 방 상태에 맞춘다.
   * @returns {void}
   */
  function paint() {
    if (!room) return;
    partsEl.replaceChildren();
    for (const p of room.parts) {
      const c = el('span', 'team-part' + (room.cur === p ? ' on' : '') + (p.bad ? ' bad' : ''));
      c.append(logoEl(p.service), el('span', '', p.name));
      c.title = svcName(p.service);
      partsEl.appendChild(c);
    }
    const cur = room.running ? room.cur : null;
    statusEl.hidden = !room.running;
    statusEl.textContent = room.stopping ? tr('team.status.stopping') : cur ? tr('team.status', { name: cur.name }) : '';
    ta.disabled = room.running;
    ta.placeholder = tr('team.placeholder');
    sendBtn.textContent = room.running ? tr('chat.stop') : tr('chat.send');
    sendBtn.classList.toggle('stop', room.running);
    sendBtn.disabled = room.running ? room.stopping : false;
    if (!endArm) endBtn.textContent = tr('team.end');
  }
  const autosize = () => { ta.style.height = 'auto'; ta.style.height = Math.min(ta.scrollHeight, 8 * 20 + 16) + 'px'; };

  // ── 진행 ────────────────────────────────────────────────
  /**
   * 참가자에게 보낼 말을 만든다: 방 머리말(참가자 명단 + "당신은 X") + 그 참가자가 아직 못 본 대화("이름: 말") + X 로서 답해 달라는 말.
   * 제 발언은 그 세션이 이미 알고 있으므로 빼고 보낸다.
   * @param {Object} r 방
   * @param {TeamPart} part 이번에 말할 참가자
   * @returns {string} chat_send 로 보낼 글
   */
  function compose(r, part) {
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
      tr('team.prompt.ask', { name: part.name }),
    ].join('\n');
  }
  /**
   * 기다리던 참가자의 턴을 끝낸다: 흐르던 말풍선·도는 도구 표시를 멈추고 결재 줄을 치운 뒤 speak 의 대기를 푼다.
   * @param {TeamPart} part 참가자
   * @param {{outcome: string, error: ?string}} res 턴 결과 (outcome: "done" | "failed" | "interrupted")
   * @returns {void}
   */
  function finish(part, res) {
    if (!part.waiting) return;
    part.waiting = false;
    clearTimeout(part.endT); clearInterval(part.watch);
    for (const it of part.turn) {
      if (it.kind === 'assistant' && it.streaming) { it.streaming = false; schedule(it); }
      if (it.kind === 'tool' && it.running) { it.running = false; if (it.el) K().paintTool(it); }
      if (it.kind === 'perm') drop(it);
    }
    const done = part.wait; part.wait = null;
    if (done) done(res);
  }
  /**
   * 참가자 한 명이 말한다: 말을 보내고(chat_send) 그 턴이 끝날 때까지(turn_end, 또는 turn_end 없이 상태가 쉼·오류로 바뀔 때까지) 기다린 뒤 답을 방 기록에 넣는다.
   * 실패(보내기 거부·턴 실패)는 한 줄로 알리고 넘어간다 — 다음 참가자가 이어 말한다.
   * @param {Object} r 방
   * @param {TeamPart} part 참가자
   * @returns {Promise<void>}
   */
  async function speak(r, part) {
    const me = r.parts.indexOf(part);
    const from = part.seen, upto = r.log.length;
    const text = compose(r, part);
    r.cur = part; part.turn = []; part.byId = new Map(); part.active = false;
    add({ kind: 'speaker', speaker: speakerOf(part) });
    paint();
    part.waiting = true;
    const ended = new Promise((res) => { part.wait = res; });
    const sentAt = Date.now();
    try { await o.invoke('chat_send', { key: part.key, text }); } catch (e) {
      part.waiting = false; part.wait = null; part.bad = true;
      const k = K().kindOf(e); bad('send', e);
      note(tr('team.fail', { name: part.name, why: k.includes('view_only') ? tr('team.why.view') : K().errText(k) }));
      return;
    }
    part.seen = upto;
    // 안전망: 이벤트를 놓쳐도 영영 기다리지 않게 5초마다 상태를 묻는다 (chat_open 은 진행 중 턴을 건드리지 않는다)
    part.watch = setInterval(async () => {
      if (!part.waiting || Date.now() - sentAt < 4000) return;
      try {
        const op = await o.invoke('chat_open', { key: part.key });
        if (part.waiting && op && !K().isBusyState(op.state)) finish(part, { outcome: op.state === 'error' ? 'failed' : 'interrupted', error: op.why || null });
      } catch (e) { /* 다음 회차에 */ }
    }, 5000);
    const res = await ended;
    const said = part.turn.filter((it) => it.kind === 'assistant').map((it) => (it.text || '').trim()).filter(Boolean).join('\n\n');
    const clipped = said.length > CLIP ? said.slice(0, CLIP) + ' …' : said;
    if (res.outcome === 'done') {
      part.bad = false;
      if (clipped) r.log.push({ who: me, text: clipped }); else if (room === r) note(tr('team.empty', { name: part.name }));
    } else if (res.outcome === 'interrupted') {
      if (clipped) r.log.push({ who: me, text: clipped });
      if (room === r) note(tr('team.stopped', { name: part.name }));
    } else {
      part.seen = from; // 실패한 턴: 다음에 같은 대화를 다시 전한다 (겹쳐 전해지는 쪽이 빠뜨리는 것보다 낫다)
      part.bad = true;
      if (room === r) note(tr('team.fail', { name: part.name, why: K().errText(K().kindOf(res.error || 'failed')) }));
    }
  }
  /**
   * 사용자가 방에 말한다 → 참가자들이 차례로 답한다(한 바퀴). 도는 동안 입력은 막고 중단만 받는다.
   * @returns {Promise<void>}
   */
  async function send() {
    const r = room;
    const text = ta.value.trim();
    if (!r || r.running || !text) return;
    ta.value = ''; autosize();
    r.running = true; r.cancel = false; r.stopping = false;
    r.log.push({ who: -1, text });
    add({ kind: 'user', text, speaker: { service: 'user', name: tr('team.prompt.user') } });
    toBottom();
    for (const part of r.parts) {
      if (r.cancel || room !== r) break;
      await speak(r, part);
    }
    r.running = false; r.stopping = false; r.cur = null;
    if (room === r) { paint(); setTimeout(() => { try { ta.focus(); } catch (e) { /* 무시 */ } }, 0); }
  }
  /**
   * 중단: 지금 말하는 참가자의 턴을 끊고(chat_interrupt) 이번 바퀴의 남은 참가자는 건너뛴다.
   * @returns {Promise<void>}
   */
  async function stop() {
    const r = room;
    if (!r || !r.running || r.stopping) return;
    r.cancel = true; r.stopping = true; paint();
    const p = r.cur;
    if (!p || !p.waiting) return;
    try { await o.invoke('chat_interrupt', { key: p.key }); } catch (e) { bad('interrupt', e); finish(p, { outcome: 'interrupted', error: null }); } // 이미 끝난 턴이면 바로 푼다
  }
  /**
   * 방을 끝낸다: 도는 중이면 끊고, 고양이들을 제자리로 돌려보내고, 도크를 닫는다. 참가자들의 1:1 대화는 그대로 남는다.
   * @returns {void}
   */
  function end() {
    const r = room;
    if (!r) return;
    r.cancel = true;
    const p = r.cur;
    if (r.running && p && p.waiting) { o.invoke('chat_interrupt', { key: p.key }).catch(() => {}); finish(p, { outcome: 'interrupted', error: null }); }
    for (const x of r.parts) { clearTimeout(x.endT); clearInterval(x.watch); }
    room = null;
    dirty.clear();
    listEl.replaceChildren();
    try { o.onStage(null); } catch (e) { bad('stage', e); }
    if (OfficeChat.extraOpen()) OfficeChat.hide();
    o.onActive(false);
    o.toast(tr('team.ended'));
  }
  /**
   * "chat" 이벤트 수신 (office.js 가 OfficeChat.onEvent 와 함께 넘긴다). 방 참가자의 열쇠가 아니면 버린다.
   * 지금 답을 기다리는 참가자의 이벤트만 방 목록에 그린다(그 세션을 1:1 로 따로 쓰는 턴은 방에 섞지 않는다). 모양은 runner.rs 의 AgentEvent(serde tag "t").
   * @param {{key: string, seq: number, ev: Object}} p 이벤트
   * @returns {void}
   */
  function onEvent(p) {
    if (!room || !p || !p.key || !p.ev) return;
    const part = room.parts.find((x) => x.key === p.key);
    if (!part) return;
    const ev = p.ev;
    if (ev.t === 'rekey') { // 세션 id 확정으로 열쇠가 바뀜(사본의 첫 턴 등): 따라가고 연출도 새 열쇠로
      const old = part.key; part.key = ev.to;
      try { o.onRekey(old, ev.to); o.onStage(room.parts.map((x) => x.key)); } catch (e) { bad('rekey', e); }
      return;
    }
    if (!part.waiting) return;
    const sp = speakerOf(part);
    const asst = (id) => {
      let it = part.byId.get('m:' + id);
      if (!it) { it = add({ kind: 'assistant', id, text: '', streaming: true, speaker: sp }); part.byId.set('m:' + id, it); part.turn.push(it); }
      return it;
    };
    switch (ev.t) {
      case 'state':
        if (K().isBusyState(ev.state)) { part.active = true; clearTimeout(part.endT); }
        else if (part.active || ev.state === 'error' || ev.state === 'view_only') {
          // turn_end 없이 끝나는 길(시작 실패·보내기 시간 초과·결재 시간 초과·강제 종료): 잠깐 기다려도 turn_end 가 없으면 여기서 끝낸다
          clearTimeout(part.endT);
          part.endT = setTimeout(() => finish(part, { outcome: ev.state === 'idle' ? 'interrupted' : 'failed', error: ev.reason || null }), 700);
        }
        break;
      case 'delta': { const it = asst(ev.item); it.text += ev.text || ''; it.streaming = true; schedule(it); break; }
      case 'message': { const it = asst(ev.item); it.text = ev.text || ''; it.streaming = false; schedule(it); break; }
      case 'tool_start': {
        const it = add({ kind: 'tool', id: ev.item, running: true, speaker: sp, tool: { kind: ev.kind || 'other', title: ev.title || '', detail: ev.detail || '', ok: null, summary: '' } });
        part.byId.set('t:' + ev.item, it); part.turn.push(it);
        break;
      }
      case 'tool_end': {
        const it = part.byId.get('t:' + ev.item);
        if (it) { it.running = false; it.tool.ok = !!ev.ok; it.tool.summary = ev.summary || ''; if (it.el) K().paintTool(it); }
        break;
      }
      case 'approval': { // 결재 대기: 1:1 과 같은 줄(수락/거절·질문 선택지)을 방 안에 그대로
        const it = add({ kind: 'perm', permit: ev.permit, question: !!ev.question, info: null, speaker: sp });
        it.onGone = () => drop(it);
        part.byId.set('p:' + ev.permit, it); part.turn.push(it);
        K().fillPerm(null, it).then(() => { if (sticky && room) toBottom(); }); // 내용(도구·명령)이 채워져 줄이 길어지면 단추가 보이게 다시 맨 아래로
        break;
      }
      case 'approval_done': { const it = part.byId.get('p:' + ev.permit); if (it) { part.byId.delete('p:' + ev.permit); drop(it); } break; }
      case 'notice': {
        const k = 'chat.notice.' + String(ev.code || '');
        note(tr(k) !== k ? tr(k) : tr('chat.notice.other', { code: ev.code || '' }));
        break;
      }
      case 'turn_end': finish(part, { outcome: ev.outcome || 'done', error: ev.error || null }); break;
      default: break; // user_message(보낸 머리말 되울림) · turn_start · usage 는 방에 그리지 않는다
    }
  }

  // ── 방 열기 ─────────────────────────────────────────────
  /**
   * 방 화면을 도크에 보인다.
   * @returns {void}
   */
  function show() {
    if (!room) return;
    o.onShow();
    OfficeChat.showExtra();
    paint();
    if (sticky) toBottom();
    setTimeout(() => { try { if (!ta.disabled) ta.focus(); } catch (e) { /* 무시 */ } }, 0);
  }
  /**
   * 준비된 참가 세션들로 방을 만든다: 이름을 정하고(고양이 이름, 겹치면 번호) 고양이들을 회의실로 부른 뒤 방 화면을 연다.
   * @param {Array<{key: string, service: string}>} list 참가 세션들 (2개 이상)
   * @returns {void}
   */
  function start(list) {
    const used = new Map();
    const parts = list.map((x) => {
      let name = o.nameOf(x.key) || svcName(x.service);
      const n = (used.get(name) || 0) + 1; used.set(name, n);
      if (n > 1) name = `${name} ${n}`;
      return { key: x.key, service: x.service, name, seen: 0, waiting: false, wait: null, turn: [], byId: new Map(), bad: false };
    });
    room = { parts, log: [], items: [], running: false, cancel: false, stopping: false, cur: null };
    listEl.replaceChildren(); sticky = true;
    note(tr('team.note.keep'));
    let staged = true;
    try { staged = o.onStage(parts.map((p) => p.key)) !== false; } catch (e) { bad('stage', e); }
    if (!staged) o.toast(tr('team.no_room')); // 자리가 모자라도 대화는 그대로 한다
    o.onActive(true);
    show();
  }

  // ── 만들기 창 ───────────────────────────────────────────
  let modal = null, opening = false;
  /**
   * 팀 채팅 만들기 창: 참가자(새 Claude · 새 Codex · 지금 있는 고양이들) · 새 세션의 작업 폴더 · 승인 방식을 고른다.
   * 지금 있는 고양이를 고르면 chat_open 으로 상태를 확인한다 — 다른 창에서 쓰는 대화(보기만)는 사본으로 참가하거나, Codex 가 쉬는 중이면 이어받아 참가할 수 있다.
   * @returns {Promise<void>}
   */
  async function openNew() {
    if (modal || opening) return;
    opening = true;
    let services = [];
    try { services = (await o.invoke('chat_services')) || []; } catch (e) { bad('services', e); } finally { opening = false; }
    const have = new Map(services.map((x) => [String(x.service).toLowerCase(), x]));
    const svcs = ['claude', 'codex'].map((id) => ({ id, ...(have.get(id) || { installed: true, logged_in: true }) }));
    const usable = (s) => s.installed && s.logged_in !== false;
    const recent = (o.recentFolders() || []).slice(0, 8);
    const cands = (o.sessions() || []).map((c) => ({ ...c, on: false, checking: false, state: '', why: '', canTake: false, how: 'direct', off: '' }));
    const st = { fresh: { claude: usable(svcs[0]), codex: usable(svcs[1]) }, cwd: recent[0] || '', mode: 'ask', busy: false, err: '' };
    const LOAD = typeof OfficeLoading !== 'undefined' ? OfficeLoading : null;
    modal = el('div', 'chat-modal');
    const mine = modal;
    const card = el('div', 'chat-modal-c');
    modal.appendChild(card);
    const close = () => { if (modal !== mine) return; document.removeEventListener('keydown', onKey, true); mine.remove(); modal = null; };
    const onKey = (e) => { if (e.key === 'Escape') { e.stopPropagation(); if (!st.busy) close(); } };
    document.addEventListener('keydown', onKey, true);
    modal.addEventListener('mousedown', (e) => { if (e.target === modal && !st.busy) close(); });
    const count = () => (st.fresh.claude ? 1 : 0) + (st.fresh.codex ? 1 : 0) + cands.filter((c) => c.on).length;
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
          const b = row(c.on, false, [logoEl(c.service), el('b', '', c.name), el('small', '', sub)], () => {
            if (c.checking) return;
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
      if (st.fresh.claude || st.fresh.codex) {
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
        if (st.fresh.claude && st.cwd && !recent.includes(st.cwd)) card.appendChild(el('div', 'chat-ban note', tr('chat.trust')));
        if (st.fresh.claude) card.appendChild(el('div', 'chat-ban note', tr('chat.bill.claude')));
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
        if ((st.fresh.claude || st.fresh.codex) && !st.cwd) { st.err = tr('chat.new.no_folder'); paintM(); return; }
        st.busy = true; st.err = ''; paintM();
        const making = make();
        (LOAD ? LOAD.wrap(making, card, tr('team.new.making'), { delay: 120 }) : making).then((list) => { close(); start(list); }, (e) => {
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
      const list = [], made = [];
      try {
        for (const s of svcs) {
          if (!st.fresh[s.id]) continue;
          const r = await o.invoke('chat_new', { service: s.id, cwd: st.cwd, mode: st.mode, trustAck: true });
          if (!r || !r.key) throw new Error('no_key');
          made.push(r.key); list.push({ key: r.key, service: s.id });
        }
        for (const c of cands) {
          if (!c.on) continue;
          if (c.how === 'fork') {
            const r = await o.invoke('chat_fork', { key: c.key });
            if (!r || !r.key) throw new Error('no_key');
            made.push(r.key); list.push({ key: r.key, service: c.service });
          } else {
            if (c.how === 'takeover') await o.invoke('chat_takeover', { key: c.key });
            const op = await o.invoke('chat_open', { key: c.key }); // 그사이 다른 창이 쓰기 시작했으면 참가시키지 않는다
            if (!op || op.state === 'view_only' || K().isBusyState(op.state)) throw new Error('view_only');
            list.push({ key: c.key, service: c.service });
          }
        }
      } catch (e) {
        for (const k of made) o.invoke('chat_close', { key: k }).catch(() => {});
        throw e;
      }
      if (st.fresh.claude) { try { localStorage.setItem('office.chatBillSeen', '1'); } catch (e) { /* 무시 */ } }
      if (made.length) { try { await o.onCreated(made); } catch (e) { bad('created', e); } }
      return list;
    };
    paintM();
    o.widgets.appendChild(modal);
  }
  /**
   * 팀 채팅 단추: 방이 있으면 그 방을 보이고, 없으면 만들기 창을 연다.
   * @returns {void}
   */
  function open() {
    if (!o) return;
    if (room) show(); else openNew();
  }

  // ── 시작 ────────────────────────────────────────────────
  /**
   * 방 화면 요소를 만들어 대화 도크에 얹는다 (OfficeChat.init 뒤에 부른다).
   * @param {TeamOpts} opts 콜백 묶음
   * @returns {void}
   */
  function init(opts) {
    o = opts;
    view = el('div', 'team-view');
    const head = el('header', 'team-head');
    const title = el('span', 'team-title', tr('team.title'));
    endBtn = el('button', 'chat-btn', tr('team.end')); endBtn.type = 'button';
    endBtn.addEventListener('click', () => { // 한 번 더 눌러야 끝난다 (3초 안)
      if (endArm) { clearTimeout(endArm); endArm = 0; end(); return; }
      endBtn.textContent = tr('team.end.confirm'); endBtn.classList.add('pri');
      endArm = setTimeout(() => { endArm = 0; endBtn.classList.remove('pri'); endBtn.textContent = tr('team.end'); }, 3000);
    });
    const x = el('button', 'chat-ib chat-x', '×'); x.type = 'button';
    x.addEventListener('click', () => OfficeChat.hide()); // 방은 그대로 두고 화면만 닫는다 (팀 채팅 단추로 다시 연다)
    head.append(title, el('span', 'chat-sp'), endBtn, x);
    partsEl = el('div', 'team-parts');
    const wrap = el('div', 'chat-listw');
    listEl = el('div', 'chat-list');
    latestBtn = el('button', 'chat-latest', tr('chat.latest')); latestBtn.type = 'button'; latestBtn.hidden = true;
    latestBtn.addEventListener('click', toBottom);
    wrap.append(listEl, latestBtn);
    statusEl = el('div', 'team-status'); statusEl.hidden = true;
    const form = el('form', 'chat-form');
    ta = el('textarea', 'chat-ta'); ta.rows = 1;
    sendBtn = el('button', 'chat-send', tr('chat.send')); sendBtn.type = 'submit';
    form.append(ta, sendBtn);
    view.append(head, partsEl, wrap, statusEl, form);
    OfficeChat.mountExtra(view, () => { if (endArm) { clearTimeout(endArm); endArm = 0; endBtn.classList.remove('pri'); } });

    listEl.addEventListener('scroll', () => { sticky = nearBottom(); if (sticky) latestBtn.hidden = true; });
    ta.addEventListener('input', autosize);
    ta.addEventListener('keydown', (e) => {
      if (e.key !== 'Enter' || e.shiftKey || e.isComposing || e.keyCode === 229) return; // 줄바꿈·한글 조합 중 Enter 는 무시
      e.preventDefault(); send();
    });
    form.addEventListener('submit', (e) => { e.preventDefault(); if (room && room.running) stop(); else send(); });
    window.addEventListener('meow-lang', () => { title.textContent = tr('team.title'); latestBtn.textContent = tr('chat.latest'); paint(); });
  }

  return { init, open, onEvent, active: () => !!room, keys: () => (room ? room.parts.map((p) => p.key) : []) };
})();
