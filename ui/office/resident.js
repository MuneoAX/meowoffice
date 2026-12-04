/**
 * 상시근로자 고양이의 '예약' 탭 (대화 도크 안): 프로필(이름·포지션·스킬·이어가기·일시정지·해고), 예약 업무 목록(켜기·다음 실행·지금 실행·편집·삭제),
 * 업무 추가·편집 폼(제목·지시문·간격/매일·요일/한 번), 실행 기록 최근 20줄([열기]).
 * Tauri 명령: resident_get · resident_save · resident_run · skill_presets · chat_close.
 * 공개 API: OfficeResident.show(box, key) — box 에 key 고양이의 예약 화면을 그린다(chat.js setTab 이 호출).
 */
const OfficeResident = (() => {
  const tr = (k, p) => (typeof t === 'function' ? t(k, p) : k);
  const inv = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);
  const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };
  const btn = (cls, text, fn) => { const b = el('button', cls, text); b.type = 'button'; b.addEventListener('click', fn); return b; };
  const toast = (m) => { if (typeof ui !== 'undefined' && ui.toast) ui.toast(m); };
  const CUSTOM_MAX = 8192; // 직접 입력 스킬 상한(바이트, Rust skills::CUSTOM_MAX)
  const RES_SKILL = { office: 'status-report', marketing: 'copywriting', planning: 'write-spec', designer: 'svg-diagram', support: 'draft-response', finance: 'variance-analysis', hr: 'onboarding', legal: 'review-contract', management: 'summarize-meeting' }; // 포지션별 기본 스킬(chat.js 새 대화 창과 같음)
  /** 지역 시각 yyyy-MM-ddTHH:mm (datetime-local 값) */
  const localStamp = (d) => new Date(d.getTime() - d.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
  let box = null, key = null, data = null, presets = null, edit = null, timer = 0, cb = {};
  /** "2026-12-04T09:00" → "12/04 09:00" */
  const when = (s) => (s ? s.slice(5, 10).replace('-', '/') + ' ' + s.slice(11, 16) : '');
  /**
   * 업무 예약을 한 줄 글로.
   * @param {Object} w { kind, min | hm, days | at }
   * @returns {string}
   */
  function whenText(w) {
    if (w.kind === 'every') return tr('resident.job.every_min', { n: w.min });
    if (w.kind === 'once') return tr('resident.job.once') + ' ' + when(w.at);
    const days = (w.days || []).length ? w.days.slice().sort().map((d) => tr('resident.day.' + d)).join('·') : tr('resident.job.daily');
    return days + ' ' + w.hm;
  }
  /**
   * 오류 코드 → 사용자 문구.
   * @param {*} e invoke 오류
   * @returns {string}
   */
  function errMsg(e) {
    const k = String((e && e.message) || e || '');
    for (const [code, msg] of [['min_interval', 'resident.job.min_interval'], ['bad_job', 'resident.job.bad'], ['bad_when', 'resident.job.bad'], ['too_many_jobs', 'resident.job.too_many'], ['job_busy', 'resident.err.job_busy'], ['day_cap', 'resident.err.day_cap'], ['busy_limit', 'chat.err.busy_limit'], ['bad_name', 'resident.name_needed'], ['bad_skill', 'resident.err.skill_long']]) if (k.includes(code)) return tr(msg);
    if (k === 'busy') return tr('resident.err.busy');
    return tr('chat.new.fail');
  }
  /**
   * 고친 프로필·업무를 저장하고 다시 그린다(resident_save).
   * @param {Object} next 저장할 프로필 전체
   * @returns {Promise<boolean>} 성공 여부
   */
  async function save(next) {
    try { data = await inv('resident_save', { key, data: next }); paint(); if (cb.changed) cb.changed(); return true; } catch (e) { toast(errMsg(e)); return false; }
  }
  /** 지금 프로필 사본(저장용). */
  const copy = () => JSON.parse(JSON.stringify({ name: data.name, breed: data.breed, position: data.position, skill: data.skill || {}, keep: !!data.keep, paused: !!data.paused, jobs: (data.jobs || []).map(({ next, ...j }) => j) }));
  /**
   * 프로필 칸: 이름·포지션·스킬·이어가기·일시정지 + [저장] [해고하기].
   * @returns {HTMLElement}
   */
  function profile() {
    const d = copy();
    const w = el('div', 'res-sec');
    w.appendChild(el('div', 'chat-lb', tr('resident.name')));
    const nm = el('input', 'chat-ta chat-in'); nm.maxLength = 40; nm.value = d.name;
    w.appendChild(nm);
    w.appendChild(el('div', 'chat-lb', tr('resident.position')));
    const ps = el('div', 'chat-modes chat-pos');
    for (const p of ['office', 'marketing', 'planning', 'designer', 'support', 'finance', 'hr', 'legal', 'management']) {
      const b = btn('chat-mode' + (d.position === p ? ' on' : ''), tr('resident.pos.' + p), () => {
        if (sel.value === RES_SKILL[d.position] && RES_SKILL[p]) { sel.value = RES_SKILL[p]; cu.hidden = true; } // 예전 포지션 기본 스킬 그대로였을 때만 새 기본값으로(직접 고른 스킬은 둠)
        d.position = p; for (const x of ps.children) x.classList.toggle('on', x === b);
      });
      b.title = b.textContent; ps.appendChild(b);
    }
    w.appendChild(ps);
    w.appendChild(el('div', 'chat-lb', tr('resident.skill')));
    const sel = el('select', 'chat-ta chat-in');
    for (const v of (presets || []).map((p) => p.id).concat(['custom', 'none'])) { const op = el('option', '', tr('resident.skill.' + v)); op.value = v; sel.appendChild(op); }
    sel.value = d.skill.preset || (d.skill.custom ? 'custom' : 'none');
    const cu = el('textarea', 'chat-ta'); cu.value = d.skill.custom || ''; cu.placeholder = tr('resident.skill.custom_ph'); cu.maxLength = CUSTOM_MAX;
    cu.hidden = sel.value !== 'custom';
    sel.addEventListener('change', () => { cu.hidden = sel.value !== 'custom'; });
    w.append(sel, cu);
    const chk = (label, on) => { const l = el('label', 'res-chk'); const c = el('input'); c.type = 'checkbox'; c.checked = on; l.append(c, el('span', '', label)); w.appendChild(l); return c; };
    const keep = chk(tr('resident.keep'), d.keep);
    w.appendChild(el('div', 'chat-svc-n', tr('resident.keep.note')));
    const pause = chk(tr('resident.pause'), d.paused);
    w.appendChild(el('div', 'chat-svc-n', tr('resident.mode') + ': ' + tr('chat.mode.' + (['accept_edits', 'read_only'].includes(data.mode) ? data.mode : 'ask')) + ' — ' + tr('resident.job.scope.' + (data.mode === 'accept_edits' || data.mode === 'read_only' ? data.mode : 'ask'))));
    const acts = el('div', 'chat-modal-a');
    acts.appendChild(btn('chat-btn', tr('resident.fire'), fire));
    acts.appendChild(btn('chat-btn pri', tr('resident.save'), async () => {
      if (!nm.value.trim()) { toast(tr('resident.name_needed')); return; }
      if (sel.value === 'custom' && new TextEncoder().encode(cu.value.trim()).length > CUSTOM_MAX) { toast(tr('resident.err.skill_long')); return; }
      d.name = nm.value.trim(); d.keep = keep.checked; d.paused = pause.checked;
      d.skill = sel.value === 'custom' ? { custom: cu.value } : sel.value === 'none' ? {} : { preset: sel.value };
      if (await save(d)) toast(tr('resident.saved'));
    }));
    w.appendChild(acts);
    return w;
  }
  /**
   * 해고: 도크의 대화 닫기(chat.js doClose 가 해고 확인을 묻고 chat_close). 일하는 중(예약 실행 포함)이면 거부된다.
   * @returns {void}
   */
  function fire() {
    if (cb.close) cb.close();
  }
  /**
   * 업무 목록 칸.
   * @returns {HTMLElement}
   */
  function jobs() {
    const w = el('div', 'res-sec');
    w.appendChild(el('h4', 'res-h', tr('resident.jobs')));
    const list = data.jobs || [];
    if (!list.length && !edit) w.appendChild(el('div', 'chat-svc-n', tr('resident.job.none')));
    list.forEach((j, i) => {
      const row = el('div', 'res-job' + (j.on ? '' : ' off'));
      const on = el('input'); on.type = 'checkbox'; on.checked = !!j.on; on.title = tr('resident.job.on');
      on.addEventListener('change', () => { const d = copy(); d.jobs[i].on = on.checked; save(d); });
      const txt = el('div', 'res-job-t');
      txt.append(el('b', '', j.title), el('small', '', whenText(j.when) + ' · ' + (j.next ? tr('resident.job.next', { t: when(j.next) }) : tr('resident.job.none_next')) + (j.fails ? ' · ⚠' + j.fails : '')));
      const a = el('div', 'res-job-a');
      a.append(
        btn('chat-link', tr('resident.job.run_now'), async () => { try { await inv('resident_run', { key, job: j.id }); toast(tr('resident.job.started')); refresh(); } catch (e) { toast(errMsg(e)); } }),
        btn('chat-link', tr('resident.job.edit'), () => { edit = { i, j: JSON.parse(JSON.stringify(j)) }; paint(); }),
        btn('chat-link', tr('resident.job.delete'), async () => { if (!(await window.meowAsk(tr('resident.job.delete_confirm', { title: j.title }), tr('resident.job.delete')))) return; const d = copy(); d.jobs.splice(i, 1); save(d); }),
      );
      row.append(on, txt, a);
      w.appendChild(row);
    });
    if (edit) w.appendChild(form());
    else if (list.length < 10) w.appendChild(btn('chat-btn', tr('resident.job.add'), () => { edit = { i: -1, j: { id: '', title: '', prompt: '', when: { kind: 'at', hm: '09:00', days: [1, 2, 3, 4, 5] }, on: true } }; paint(); }));
    return w;
  }
  /**
   * 업무 추가·편집 폼: 제목 · 지시문 · 종류(간격 / 매일·요일 / 한 번)와 값.
   * @returns {HTMLElement}
   */
  function form() {
    const j = edit.j;
    const w = el('div', 'res-form');
    w.appendChild(el('div', 'chat-lb', tr('resident.job.title')));
    const ti = el('input', 'chat-ta chat-in'); ti.maxLength = 80; ti.value = j.title;
    w.appendChild(ti);
    w.appendChild(el('div', 'chat-lb', tr('resident.job.prompt')));
    const pr = el('textarea', 'chat-ta'); pr.value = j.prompt; pr.maxLength = 8192; pr.placeholder = tr('resident.job.prompt_ph');
    w.appendChild(pr);
    w.appendChild(el('div', 'chat-lb', tr('resident.job.kind')));
    const kinds = el('div', 'chat-modes');
    const val = el('div', 'res-when');
    const paintVal = () => {
      val.replaceChildren();
      const k = j.when.kind;
      for (const b of kinds.children) b.classList.toggle('on', b.dataset.k === k);
      if (k === 'every') {
        const n = el('input', 'chat-ta chat-in res-num'); n.type = 'number'; n.min = 15; n.step = 5; n.value = j.when.min || 60;
        n.addEventListener('input', () => { j.when.min = Number(n.value); });
        val.append(n, el('span', 'chat-svc-n', tr('resident.job.min_unit')));
      } else if (k === 'at') {
        const tm = el('input', 'chat-ta chat-in res-num'); tm.type = 'time'; tm.value = j.when.hm || '09:00';
        tm.addEventListener('input', () => { j.when.hm = tm.value; });
        const ds = el('div', 'chat-modes');
        for (const d of [1, 2, 3, 4, 5, 6, 0]) {
          const b = btn('chat-mode' + ((j.when.days || []).includes(d) ? ' on' : ''), tr('resident.day.' + d), () => { const s = new Set(j.when.days || []); if (s.has(d)) s.delete(d); else s.add(d); j.when.days = [...s]; b.classList.toggle('on', s.has(d)); });
          ds.appendChild(b);
        }
        val.append(tm, ds, el('div', 'chat-svc-n', tr('resident.job.days_note')));
      } else {
        // 맥 WKWebView 는 빈 값을 회색 자리표시로만 보여 줘 분만 바꾸면 값이 비므로 실제 값(지금 + 1시간)을 채운다
        if (!j.when.at) j.when.at = localStamp(new Date(Date.now() + 3600e3));
        const at = el('input', 'chat-ta chat-in'); at.type = 'datetime-local'; at.value = j.when.at;
        at.addEventListener('input', () => { j.when.at = at.value.slice(0, 16); });
        val.appendChild(at);
      }
    };
    for (const k of ['every', 'at', 'once']) {
      const b = btn('chat-mode', tr('resident.job.' + k), () => { j.when = k === 'every' ? { kind: k, min: 60 } : k === 'at' ? { kind: k, hm: '09:00', days: [] } : { kind: k, at: '' }; paintVal(); });
      b.dataset.k = k;
      kinds.appendChild(b);
    }
    w.append(kinds, val);
    paintVal();
    const acts = el('div', 'chat-modal-a');
    acts.append(
      btn('chat-btn', tr('chat.new.cancel'), () => { edit = null; paint(); }),
      btn('chat-btn pri', tr('resident.save'), async () => {
        j.title = ti.value.trim(); j.prompt = pr.value.trim();
        if (!j.title || !j.prompt) { toast(tr('resident.job.bad')); return; }
        // 시각은 입력 칸에서 바로 읽는다(input 이벤트 없이 바뀌는 웹뷰 대비)
        const atIn = val.querySelector('input[type=datetime-local]'), tmIn = val.querySelector('input[type=time]');
        if (atIn) j.when.at = atIn.value.slice(0, 16);
        if (tmIn) j.when.hm = tmIn.value.slice(0, 5);
        if ((j.when.kind === 'once' && (new Date(j.when.at) <= new Date()) && !edit.j.id) || (j.when.kind === 'once' && !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/.test(j.when.at || '')) || (j.when.kind === 'at' && !/^\d{2}:\d{2}$/.test(j.when.hm || ''))) { toast(tr('resident.job.bad_time')); return; }
        if (j.when.kind === 'every' && !(j.when.min >= 15)) { toast(tr('resident.job.min_interval')); return; }
        const d = copy();
        if (edit.i >= 0) d.jobs[edit.i] = j; else d.jobs.push(j);
        const keep = edit;
        edit = null;
        if (!(await save(d))) { edit = keep; paint(); }
      }),
    );
    w.appendChild(acts);
    return w;
  }
  /**
   * 실행 기록 최근 20줄(최신 먼저). [열기] 는 그 실행 대화를 도크에 연다.
   * @returns {HTMLElement}
   */
  function runs() {
    const w = el('div', 'res-sec');
    w.appendChild(el('h4', 'res-h', tr('resident.runs.title')));
    const list = (data.runs || []).slice(-20).reverse();
    if (!list.length) w.appendChild(el('div', 'chat-svc-n', tr('resident.runs.none')));
    const titleOf = (id) => ((data.jobs || []).find((j) => j.id === id) || {}).title || '—';
    for (const r of list) {
      const row = el('div', 'res-run res-' + r.result);
      let what = tr('resident.run.' + r.result);
      if (r.error) what += ' (' + (r.error === 'app_quit' ? tr('resident.run.app_quit') : typeof OfficeChat !== 'undefined' ? OfficeChat.kit.errText(r.error) : r.error) + ')';
      if (r.denied) what += ' · ' + tr('resident.run.denied', { n: r.denied });
      row.append(el('span', 'res-run-t', when(r.started || r.due)), el('span', '', titleOf(r.job) + ' · ' + what));
      if (r.key && typeof OfficeChat !== 'undefined') row.appendChild(btn('chat-link', tr('resident.runs.open'), () => OfficeChat.show(r.key, 'chat')));
      w.appendChild(row);
    }
    return w;
  }
  /** 전체를 다시 그린다. */
  function paint() {
    if (!box || !data) return;
    box.replaceChildren(el('div', 'chat-ban note', tr('resident.run_note')), profile(), jobs(), runs());
  }
  /**
   * 데이터를 다시 읽어 그린다(편집 중이면 폼을 지우지 않게 목록만 미룸).
   * @returns {Promise<void>}
   */
  /** 예약 탭의 글 칸(체크 상자 말고)에 입력 중인지 — 그때만 다시 그리기를 미룬다. */
  const typing = () => { const f = document.activeElement; return !!f && box.contains(f) && (f.tagName === 'TEXTAREA' || f.tagName === 'SELECT' || (f.tagName === 'INPUT' && f.type !== 'checkbox')); };
  async function refresh() {
    if (!box || !key) return;
    const k = key;
    try { const d = await inv('resident_get', { key: k }); if (k !== key) return; data = d; if (!edit && !typing()) paint(); } catch (e) { box.replaceChildren(el('div', 'chat-svc-n', tr('chat.new.fail'))); }
  }
  /**
   * box 에 key 고양이의 예약 화면을 그린다. 보이는 동안 15초마다 기록을 새로 읽는다.
   * @param {HTMLElement} b 그릴 곳
   * @param {string} k 고양이(본 대화) 열쇠
   * @param {{changed: function():void, close: function():void}} c 프로필이 바뀜(사무실 이름표 다시 읽기) · 해고(도크의 대화 닫기)
   * @returns {Promise<void>}
   */
  async function show(b, k, c) {
    if (key !== k) { edit = null; data = null; b.replaceChildren(); }
    box = b; key = k; cb = c || {};
    if (!presets) { try { presets = await inv('skill_presets'); } catch (e) { presets = []; } }
    await refresh();
    clearInterval(timer);
    timer = setInterval(() => { if (!box || box.hidden || !box.isConnected) { clearInterval(timer); return; } refresh(); }, 15000);
  }
  window.addEventListener('meow-lang', () => { if (box && !box.hidden) paint(); });
  // 턴이 끝나면(어느 대화든 상태 이벤트) 곧 다시 읽어 '실행 중' 기록이 바로 바뀌게 — 본체가 끝난 실행을 1초 안에 닫으므로 1.5초 뒤
  let soon = 0;
  if (window.__TAURI__ && window.__TAURI__.event) window.__TAURI__.event.listen('chat', (e) => {
    const t0 = e.payload && e.payload.ev && e.payload.ev.t;
    if ((t0 !== 'state' && t0 !== 'turn_end') || !box || box.hidden || soon) return;
    soon = setTimeout(() => { soon = 0; refresh(); }, 1500);
  });
  return { show };
})();
