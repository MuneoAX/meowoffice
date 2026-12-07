/**
 * @file AI CLI 3종(Claude Code·Codex·Antigravity)의 설치 → 로그인 → 연동 흐름. 설정 › AI 서비스 맨 위 카드, 새 대화 창, 사용량·로그인 안내·대화 실패의 [로그인] 이 모두 이 한 곳을 쓴다.
 *
 * 단계(Rust onboard::Stage, chat_services 가 준다): not_installed → installing → logged_out → link_off(자동 연동 대상) / user_off(직접 끔) → linked.
 * 이 파일이 더하는 진행 상태(flow, 한 번 누른 동안만): installing · login(로그인 창을 열고 확인을 기다림, 3초마다 최대 5분) · linking, 실패(fail): install · busy · login · login_timeout · link.
 * 자동으로 넘어가는 길: 설치 끝 → 로그인 안 됨이면 로그인 창 열기 → 로그인 확인 → 연동 켜기(사용자가 직접 끈 서비스는 건너뜀, Rust onboard_link 가 판정).
 * 공개 API: MeowOnboard.refresh · row · view · act · install · login · link · on · runText.
 * Tauri 명령: chat_services · svc_install · onboard_login · onboard_link · log_ui.
 */
'use strict';
/**
 * @typedef {Object} OnboardView 지금 보일 것
 * @property {string} stage 단계: not_installed | installing | logged_out | login | linking | link_off | user_off | linked
 * @property {string} pill 짧은 상태 이름
 * @property {string} title 제목
 * @property {string} desc 설명
 * @property {string} btn 단추 글(없으면 빈 문자열)
 * @property {boolean} busy 단추를 누를 수 없음(진행 중)
 * @property {boolean} minor 단추가 보조(로그인 여부를 알 수 없을 때의 [로그인])
 * @property {string} fail 실패 종류: install | busy | login | login_timeout | link (없으면 빈 문자열)
 * @property {string} err 실패 이유(없으면 빈 문자열)
 * @property {string} detail 설치 출력 끝부분 등 덧붙일 글
 */
const MeowOnboard = (() => {
  const WAIT = 300e3, EVERY = 3000; // 로그인 확인을 기다리는 한도·간격
  /** 사무실 표시(providers) 쪽 서비스 이름 */
  const PROVIDER = { codex: 'chatgpt', antigravity: 'antigravity' };
  const t = (k, v) => I18N.t(k, v);
  let rows = {}, sig = '';
  const flow = {}, subs = new Set();
  let tick = null;

  const log = (m) => { try { if (invoke) invoke('log_ui', { level: 'info', message: 'onboard: ' + m }); } catch (_) { /* 무시 */ } };
  const emit = (ev, id) => subs.forEach((f) => { try { f(ev, id); } catch (_) { /* 한 화면의 오류가 다른 화면을 막지 않게 */ } });
  /** 보이는 것이 달라졌을 때만 알린다(로그인을 기다리며 3초마다 읽어도 화면을 다시 그리지 않게) */
  function changed() {
    const now = JSON.stringify([Object.values(rows).map((r) => [r.service, r.stage, r.installed, r.logged_in, r.linked]), Object.entries(flow).map(([id, f]) => [id, f.phase, f.fail, f.how, f.detail])]);
    const busy = Object.values(flow).some((f) => f.phase === 'installing');
    if (busy && !tick) tick = setInterval(() => emit('tick'), 1000);
    if (!busy && tick) { clearInterval(tick); tick = null; }
    if (now !== sig) { sig = now; emit('change'); }
  }
  /**
   * 서비스 상태를 다시 읽는다.
   * @param {boolean} [fresh] 캐시 없이(로그인 확인을 기다리는 동안)
   * @returns {Promise<void>}
   */
  async function refresh(fresh) {
    if (invoke) {
      try { rows = Object.fromEntries(((await invoke('chat_services', { fresh: !!fresh })) || []).map((x) => [String(x.service).toLowerCase(), x])); } catch (_) { /* 이전 값 유지 */ }
    }
    changed();
  }
  const row = (id) => rows[id] || null;
  /** 단계. 예전 값(stage 없음)은 설치·로그인 여부로 미룬다 */
  const stageOf = (id) => { const r = rows[id]; return !r ? '' : r.stage || (!r.installed ? 'not_installed' : r.logged_in === false ? 'logged_out' : 'linked'); };
  const stop = (id) => { const f = flow[id]; if (f && f.timer) clearInterval(f.timer); };
  const set = (id, f) => { stop(id); if (f) flow[id] = f; else delete flow[id]; changed(); };

  /**
   * 설치(공식 설치 명령, 최대 10분) → 끝나면 다음 단계로 저절로.
   * @param {string} id 서비스
   * @returns {Promise<void>}
   */
  async function install(id) {
    if (!invoke || (flow[id] && flow[id].phase)) return;
    set(id, { phase: 'installing', at: Date.now() });
    let r;
    try { r = await invoke('svc_install', { service: id }); } catch (e) { r = { ok: false, tail: '', busy: String(e) === 'busy' }; }
    await refresh(true);
    log(`${id} install ok=${!!r.ok}${r.busy ? ' busy' : ''} → ${stageOf(id)}`);
    if (!r.ok) return set(id, { fail: r.busy ? 'busy' : 'install', detail: r.tail || '' });
    emit('installed', id); // 화면이 다시 그려지기 전에(방금 설치한 서비스를 고르게)
    set(id, null);
    if (stageOf(id) === 'logged_out') await login(id);
    else if (stageOf(id) === 'link_off') await link(id, false);
  }
  /**
   * 로그인 창을 열고(새 콘솔 또는 앱) 로그인이 확인될 때까지 기다린 뒤 연동을 켠다.
   * 확인 = 로그인됨이고, 전에 로그인 안 됨이었거나 자격 증명 표식(stamp)이 바뀜(만료 뒤 다시 로그인). 로그인 여부를 알 수 없는 서비스는 한도까지 기다리다 조용히 끝낸다.
   * @param {string} id 서비스
   * @returns {Promise<?string>} "cli" | "app", 열지 못하면 null(이유는 view(id).err)
   */
  async function login(id) {
    if (!invoke) return null;
    if (!rows[id]) await refresh(); // 아직 읽은 적 없으면(대화 실패 알림에서 바로 누름) 지금 상태부터 — 나중 값과 견줘야 한다
    const before = rows[id] || {};
    const me = { phase: 'login', at: Date.now(), how: '' };
    set(id, me);
    try { me.how = await invoke('onboard_login', { service: id }); } catch (e) {
      log(`${id} login open failed`);
      if (flow[id] === me) set(id, { fail: 'login', detail: String(e) === 'not_installed' ? t('onboard.err.not_installed') : String(e) });
      return null;
    }
    if (flow[id] !== me) return me.how; // 그사이 다시 눌렀다
    log(`${id} login opened how=${me.how}`);
    me.timer = setInterval(async () => {
      if (Date.now() - me.at > WAIT) {
        log(`${id} login wait timeout known=${before.logged_in != null}`);
        return flow[id] === me && set(id, before.logged_in == null ? null : { fail: 'login_timeout' });
      }
      if (me.reading) return;
      me.reading = true;
      await refresh(true);
      me.reading = false;
      const r = rows[id] || {};
      if (flow[id] !== me || !(r.logged_in === true && (before.logged_in !== true || (r.stamp != null && r.stamp !== before.stamp)))) return;
      log(`${id} login confirmed`);
      set(id, null);
      emit('login_done', id);
      await link(id, false);
    }, EVERY);
    changed();
    return me.how;
  }
  /**
   * 연동 켜기. 자동(force=false)이면 사용자가 직접 끈 서비스는 그대로 둔다.
   * @param {string} id 서비스
   * @param {boolean} force 사용자가 단추를 눌렀는지
   * @returns {Promise<void>}
   */
  async function link(id, force) {
    if (!invoke) return;
    set(id, { phase: 'linking' });
    let fail = null;
    try { log(`${id} link force=${!!force} → on=${await invoke('onboard_link', { service: id, force: !!force })}`); } catch (e) { log(`${id} link failed`); fail = { fail: 'link', detail: String(e) }; }
    if (PROVIDER[id]) { // 사무실 표시 사본을 설정 파일에 맞추고, 같은 창의 오피스·설정이 바로 다시 읽게
      try { await meowProviders.sync(); window.dispatchEvent(new StorageEvent('storage', { key: 'meow.provider.' + PROVIDER[id] })); } catch (_) { /* 무시 */ }
    }
    await refresh();
    set(id, fail);
    emit('linked', id);
  }
  /**
   * 지금 단계의 단추를 눌렀을 때 할 일.
   * @param {string} id 서비스
   * @returns {Promise<*>}
   */
  function act(id) {
    const f = flow[id] || {}, s = stageOf(id);
    if (f.phase === 'installing' || f.phase === 'linking' || s === 'installing') return Promise.resolve();
    if (f.phase === 'login' || (f.fail || '').startsWith('login') || s === 'logged_out') return login(id);
    if (s === 'not_installed') return install(id);
    if (s === 'link_off' || s === 'user_off') return link(id, true);
    return login(id); // 연동됨인데 로그인 여부를 알 수 없을 때의 [로그인]
  }
  /** 설치 단추 글: "설치 중… 12초" (공식 스크립트가 조용히 받아 % 는 알 수 없어 지난 시간만) */
  const runText = (id) => { const f = flow[id]; return f && f.at ? t('chat.install.running', { s: Math.max(0, Math.round((Date.now() - f.at) / 1000)) }) : t('onboard.pill.installing'); };
  /**
   * 지금 보일 것.
   * @param {string} id 서비스
   * @returns {?OnboardView} 아직 상태를 못 읽었으면 null
   */
  function view(id) {
    const r = rows[id], f = flow[id] || {};
    if (!r) return null;
    const svc = t('chat.svc.' + id);
    const s = f.phase || stageOf(id);
    const what = t(id === 'claude' ? 'onboard.link.desc' : 'onboard.link.desc_shown'); // [연동하기] 가 실제로 켜는 것(서비스마다 다르다)
    const v = { stage: s, pill: '', title: '', desc: '', btn: '', busy: false, minor: false, fail: f.fail || '', err: '', detail: f.detail && f.fail === 'install' ? f.detail : '' };
    if (s === 'installing') Object.assign(v, { pill: t('onboard.pill.installing'), title: t('onboard.installing.title', { svc }), desc: t('chat.install.wait'), btn: runText(id), busy: true });
    else if (s === 'not_installed') Object.assign(v, { pill: t('conn.not_installed'), title: t('onboard.install.title', { svc }), desc: t('onboard.install.desc'), btn: t('chat.install.go') });
    else if (s === 'login') Object.assign(v, { pill: t('onboard.pill.login'), title: t('onboard.login.wait.title'), desc: t(f.how === 'app' ? 'onboard.login.wait.app' : 'onboard.login.wait.cli'), btn: t('onboard.login.again') });
    else if (s === 'logged_out') Object.assign(v, { pill: t('conn.logged_out'), title: t('onboard.login.title', { svc }), desc: t('onboard.login.desc'), btn: t('chat.new.login') });
    else if (s === 'linking') Object.assign(v, { pill: t('onboard.pill.linking'), title: t('onboard.pill.linking'), desc: what, btn: t('onboard.link.go'), busy: true });
    else if (s === 'link_off') Object.assign(v, { pill: t('onboard.pill.link_off'), title: t('onboard.link.title', { svc }), desc: what, btn: t('onboard.link.go') });
    else if (s === 'user_off') Object.assign(v, { pill: t('onboard.pill.link_off'), title: t('onboard.user_off.title'), desc: t('onboard.user_off.desc') + ' ' + what, btn: t('onboard.user_off.go') });
    else if (r.logged_in == null) Object.assign(v, { pill: t('onboard.pill.linked'), title: t('onboard.linked.title', { svc }), desc: t('chat.new.login_maybe'), btn: t('chat.new.login'), minor: true });
    else Object.assign(v, { pill: t('onboard.pill.linked'), title: t('onboard.linked.title', { svc }), desc: t('onboard.linked.desc') });
    if (f.fail === 'install') v.err = t('onboard.err.install');
    else if (f.fail === 'busy') v.err = t('chat.install.busy');
    else if (f.fail === 'login') v.err = t('onboard.err.login', { err: f.detail });
    else if (f.fail === 'login_timeout') v.err = t('onboard.err.login_timeout');
    else if (f.fail === 'link') v.err = t('onboard.err.link', { err: f.detail });
    if (v.err && v.btn && f.fail !== 'busy') v.btn = t('onboard.retry');
    return v;
  }
  /**
   * 바뀜 알림 받기. fn(ev, id): 'change'(보이는 것이 달라짐) · 'tick'(설치 중 1초마다) · 'installed' · 'login_done' · 'linked'.
   * @param {function(string, string=): void} fn 받을 함수
   * @returns {function(): void} 그만 받기
   */
  const on = (fn) => { subs.add(fn); return () => subs.delete(fn); };

  return { refresh, row, view, act, install, login, link, on, runText };
})();
