/**
 * 사무실 아래 상태 바 (높이 32px, 창 맨 아래).
 * 왼쪽: 시스템 사용률(CPU·메모리는 최근 1분 선 그래프, 배터리는 잔량 그림 + 충전 번개. 앱 명령 sys_stats 를 2초마다)과 화면 그리기 횟수(fps).
 * 오른쪽: 확대 막대 자리(office.js 가 zoomSlot 에 막대를 채운다).
 * 상태 바를 켜면 body 에 has-sb 를 붙여 #stage(3D 화면·위젯)를 그만큼 줄인다 — 위젯·도크·안내가 상태 바와 겹치지 않는다.
 * 공개 API: OfficeStatusBar.init({ scene, onResize }) → { zoomSlot }
 */
const OfficeStatusBar = (() => {
  const POLL_MS = 2000;
  const GB = 1024 ** 3;
  const SPARK_N = 30, SW = 44, SH = 14; // 선 그래프: 최근 30번(1분) 값, 그림 크기(px)
  const SPARK = '<svg class="sb-sp" viewBox="0 0 44 14" aria-hidden="true"><polygon/><polyline/></svg>';
  const BAT = '<svg class="sb-bat" viewBox="0 0 25 12" aria-hidden="true"><rect class="o" x="0.6" y="0.6" width="20.8" height="10.8" rx="3"/><rect class="l" x="2.5" y="2.5" height="7" rx="1.2"/><path class="n" d="M23.6 4.2v3.6"/></svg>'
    + '<svg class="sb-bolt" viewBox="0 0 24 24" aria-hidden="true" hidden><path d="M13.5 1.5 4 13.5h6.5l-1 9 9.5-12h-6.5z"/></svg>';
  /**
   * 부품 그림(배터리 그림과 같은 높이·선 굵기). 이름표가 숨는 좁은 창에서는 이 그림이 숫자의 이름이다.
   * @param {string} i18nKey 그림 이름(읽어 주는 말)의 번역 키
   * @param {number} w 그림 너비(높이는 12)
   * @param {string} body SVG 안쪽
   * @returns {string} HTML
   */
  const part = (i18nKey, w, body) => `<svg class="sb-ic" viewBox="0 0 ${w} 12" width="${w}" height="12" role="img" data-i18n-aria-label="${i18nKey}" aria-label="${t(i18nKey)}" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round">${body}</svg>`;
  // CPU: 다리 핀이 사방으로 나온 정사각 칩
  const CHIP = '<rect x="2.6" y="2.6" width="6.8" height="6.8" rx="1.4"/><rect class="l" x="4.7" y="4.7" width="2.6" height="2.6" rx="0.5"/><path d="M4.5 .6v2M7.5 .6v2M4.5 9.4v2M7.5 9.4v2M.6 4.5h2M.6 7.5h2M9.4 4.5h2M9.4 7.5h2"/>';
  // 메모리: 칩 둘이 얹힌 RAM 스틱, 아래에 금색 접점 줄(가운데는 홈)
  const RAM = '<rect x=".6" y="1.1" width="14.8" height="7" rx="1.2"/><path class="l" d="M3.2 3.4h3.4v2.4H3.2zM9.4 3.4h3.4v2.4H9.4z"/><path class="g" d="M2.8 8.6v2.6M5 8.6v2.6M7.2 8.6v2.6M11 8.6v2.6M13.2 8.6v2.6"/>';
  /**
   * 사용률 칸 하나: (부품 그림 +) 이름 + 그림(선 그래프·배터리) + 숫자.
   * @param {string} key 칸 이름(data-k)
   * @param {string} label 보이는 이름
   * @param {string} i18nKey 이름의 번역 키 (없으면 '')
   * @param {string} gfx 이름과 숫자 사이 그림(SVG)
   * @param {string} [ic] 이름 앞 부품 그림(SVG)
   * @returns {string} HTML
   */
  const meter = (key, label, i18nKey, gfx, ic = '') => `<span class="sb-it" data-k="${key}" hidden>${ic}<em${i18nKey ? ` data-i18n="${i18nKey}"` : ''}>${label}</em>${gfx}<span class="sb-v"></span></span>`;

  /**
   * 칸 값 쓰기. 값이 없으면 칸을 숨긴다.
   * @param {HTMLElement} bar 상태 바
   * @param {string} key 칸 이름
   * @param {?string} text 숫자 문구 (null 이면 칸 숨김)
   * @param {string} [title] 툴팁
   * @param {string} [lv] 경고 단계('mid'·'hi', 없으면 평소 색)
   * @returns {?HTMLElement} 보이는 칸 (숨겼으면 null)
   */
  function put(bar, key, text, title, lv) {
    const it = bar.querySelector(`.sb-it[data-k="${key}"]`);
    if (!it) return null;
    it.hidden = text == null;
    if (text == null) return null;
    it.querySelector('.sb-v').textContent = text;
    it.dataset.lv = lv || '';
    it.title = title || '';
    return it;
  }

  /**
   * 선 그래프에 값 하나를 더해 다시 그린다 (세로 0~100 고정, 오른쪽 끝이 지금). 값이 덜 모인 처음 1분은 있는 값을 너비에 맞춰 편다.
   * @param {?HTMLElement} it 칸 (null 이면 아무것도 안 함)
   * @param {number[]} hist 그 칸의 최근 값들 (이 함수가 채운다)
   * @param {number} pct 새 값(0~100)
   * @returns {void}
   */
  function spark(it, hist, pct) {
    if (!it) return;
    hist.push(Math.max(0, Math.min(100, pct)));
    if (hist.length === 1) hist.push(hist[0]); // 첫 값: 점 하나로는 선이 안 된다
    if (hist.length > SPARK_N) hist.shift();
    const step = SW / (hist.length - 1);
    const pts = hist.map((p, i) => `${(i * step).toFixed(1)},${(SH - 1 - (p / 100) * (SH - 2)).toFixed(1)}`).join(' ');
    const g = it.querySelector('.sb-sp');
    g.lastChild.setAttribute('points', pts);
    g.firstChild.setAttribute('points', `0,${SH} ${pts} ${SW},${SH}`); // 선 아래 옅은 채움
  }

  /**
   * 상태 바를 만들어 body 맨 아래에 붙이고 측정을 시작한다.
   * @param {{scene: BABYLON.Scene, onResize?: function(): void}} o 장면(그린 횟수 세기용), 화면 크기가 바뀐 뒤 부를 함수(엔진 resize)
   * @returns {{zoomSlot: HTMLElement}} 확대 막대를 넣을 자리
   */
  function init(o) {
    const bar = document.createElement('footer');
    bar.id = 'statusbar';
    bar.innerHTML = `<div class="sb-sys">${meter('cpu', 'CPU', '', SPARK, part('status.bar.cpuTip', 12, CHIP))}${meter('mem', t('status.bar.mem'), 'status.bar.mem', SPARK, part('status.bar.mem', 16, RAM))}${meter('bat', t('status.bar.bat'), 'status.bar.bat', BAT)}<span class="sb-it" data-k="fps" data-i18n-title="status.bar.fpsTip" title="${t('status.bar.fpsTip')}"><span class="sb-v">–</span></span><span class="sb-it" data-k="slack" hidden><span class="sb-v"></span></span></div><div class="sb-zoom"></div>`;
    document.body.appendChild(bar);
    document.body.classList.add('has-sb');
    /**
     * 창이 좁아 넘치면 덜 중요한 것부터 한 단계씩 줄인다 (data-fit 에 단계 숫자를 이어 쓴다 — office.css 가 [data-fit*="n"] 로 읽는다).
     * 1 선 그래프 → 2 CPU·메모리·배터리 이름표(부품 그림 + 숫자만 남는다) → 3 배터리 칸 → 4 확대 막대 길이·오류 제보 글자 → 5 서비스 이름(로고만) → 6 현황 글자. 서비스 칸과 fps 칸은 끝까지 남는다.
     * @returns {void}
     */
    const fit = () => { let n = 0; do { bar.dataset.fit = '123456'.slice(0, n); } while (bar.scrollWidth > bar.clientWidth && ++n <= 6); };
    const ro = new ResizeObserver(fit); // 창 크기뿐 아니라 칸 내용(서비스 칸·배터리·언어)이 바뀌어도 다시 잰다
    ro.observe(bar);
    requestAnimationFrame(() => { for (const c of bar.children) ro.observe(c); }); // office.js 가 현황 단추·서비스 칸을 붙인 뒤
    if (o.onResize) o.onResize();

    // 화면 그린 횟수: 렌더 루프가 쉬는 동안(움직임 없음)은 일부러 적게 그리므로 실제 그린 횟수를 센다
    let frames = 0, since = performance.now();
    if (o.scene) o.scene.onAfterRenderObservable.add(() => { frames++; });
    /**
     * 1초마다 fps 칸 갱신.
     * @returns {void}
     */
    const fpsTick = () => {
      const now = performance.now();
      const fps = Math.round((frames * 1000) / Math.max(1, now - since));
      frames = 0; since = now;
      put(bar, 'fps', `${fps} fps`, t('status.bar.fpsTip'));
    };
    setInterval(() => { if (!document.hidden) fpsTick(); }, 1000);

    const inv = window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke;
    if (!inv) return { zoomSlot: bar.querySelector('.sb-zoom') }; // 브라우저 시연: 시스템 칸 없음
    let busy = false;
    const hist = { cpu: [], mem: [] };
    const lvOf = (p) => (p >= 92 ? 'hi' : p >= 80 ? 'mid' : '');
    /**
     * sys_stats 를 불러 CPU·메모리·배터리 칸을 갱신. 창이 가려졌거나 이전 호출이 안 끝났으면 건너뛴다.
     * @returns {Promise<void>}
     */
    const poll = async () => {
      if (busy || document.hidden) return;
      busy = true;
      try {
        const s = await inv('sys_stats');
        if (s.cpu != null) spark(put(bar, 'cpu', `${Math.round(s.cpu)}%`, t('status.bar.cpuTip'), lvOf(s.cpu)), hist.cpu, s.cpu);
        else put(bar, 'cpu', null);
        if (s.memTotal) {
          const p = (100 * s.memUsed) / s.memTotal;
          spark(put(bar, 'mem', `${Math.round(p)}%`, t('status.bar.memTip', { used: (s.memUsed / GB).toFixed(1), total: (s.memTotal / GB).toFixed(1) }), lvOf(p)), hist.mem, p);
        } else put(bar, 'mem', null);
        if (s.battery != null) {
          const it = put(bar, 'bat', `${s.battery}%`, s.charging ? t('status.bar.batCharging') : t('status.bar.batTip'), s.battery <= 10 ? 'hi' : s.battery <= 20 ? 'mid' : ''); // 배터리는 낮을수록 경고
          it.querySelector('.sb-bat .l').setAttribute('width', (17 * Math.max(4, Math.min(100, s.battery))) / 100);
          it.querySelector('.sb-bolt').toggleAttribute('hidden', !s.charging);
        } else put(bar, 'bat', null);
      } catch (e) {
        // 명령이 없는 옛 앱·일시 실패: 칸만 숨긴다
        put(bar, 'cpu', null); put(bar, 'mem', null); put(bar, 'bat', null);
      } finally { busy = false; }
    };
    poll();
    setInterval(poll, POLL_MS);
    // 슬랙: 평소엔 아무것도 없고, 2분 넘게 끊겨 있을 때만(Rust 가 late 로 알린다) "슬랙 재연결 중"
    const slack = (st) => put(bar, 'slack', st && st.late ? t('status.bar.slack') : null);
    inv('slack_status').then(slack, () => {});
    if (window.__TAURI__.event) window.__TAURI__.event.listen('slack', (e) => slack(e.payload));
    return { zoomSlot: bar.querySelector('.sb-zoom') };
  }

  return { init };
})();
