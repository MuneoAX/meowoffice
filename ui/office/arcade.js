/**
 * @file 오락기 창 (OfficeArcade): 라운지 오락기(metadata.arcade 메시)를 누르면 게임을 앱 안 창으로 띄운다.
 * 게임은 games/ 의 한 파일 HTML 을 고치지 않고 iframe 에 넣는다. sandbox 는 스크립트만 허락한다(같은 출처 권한 없음 → 앱 IPC·저장소에 닿지 못한다. 최고 점수도 창을 닫으면 잊는다).
 * 열면 iframe 에 글쇠 포커스를 준다. 포커스가 게임 안에 있는 동안 글쇠는 게임만 받는다(게임의 Esc = 일시정지) — 바깥 문서는 다른 출처 프레임의 글쇠를 볼 수 없다.
 * 닫기: × 단추 · 창 밖 클릭 · (포커스가 게임 밖일 때) Esc. 닫으면 iframe 을 없애 소리도 멈춘다.
 * 오락기 화면: 게임을 돌리지 않고, 게임 장면 4장을 도트로 줄인 그림을 보여 준다(평소 대기 장면, 고양이가 앉으면 플레이 장면 3장을 번갈아).
 * 공개 API: OfficeArcade.open(), OfficeArcade.close(), OfficeArcade.screen(tex), OfficeArcade.setPlaying(on).
 * 전역 의존: I18N.
 */
'use strict';

const OfficeArcade = (() => {
  let ov = null;
  /** 창이 떠 있는 동안 사무실 단축키(Q·E 돌리기 등)로 새지 않게 모든 글쇠를 여기서 끊는다. Esc 는 닫기 */
  const onKey = (e) => { e.stopPropagation(); if (e.key === 'Escape') close(); };

  /**
   * 창을 닫는다 (iframe 째 없앤다 → 게임·소리가 멈춘다).
   * @returns {void}
   */
  function close() {
    if (!ov) return;
    document.removeEventListener('keydown', onKey, true);
    ov.remove(); ov = null;
  }

  /**
   * 게임 창을 연다.
   * @returns {void}
   */
  function open() {
    close();
    ov = document.createElement('div'); ov.className = 'chat-modal';
    ov.innerHTML = `<div class="chat-modal-c arcade-c" role="dialog" aria-modal="true" aria-labelledby="arcade-h">
        <button type="button" class="chat-modal-x" data-i18n-title="app.close" data-i18n-aria-label="app.close">×</button>
        <h2 class="chat-modal-h" id="arcade-h" data-i18n="arcade.title"></h2>
        <iframe class="arcade-f" src="games/ganjinyang-space.html" sandbox="allow-scripts" data-i18n-title="arcade.title"></iframe>
        <p class="arcade-hint" data-i18n="arcade.hint"></p>
      </div>`;
    I18N.apply(ov);
    ov.addEventListener('click', (e) => { if (e.target === ov || e.target.closest('.chat-modal-x')) close(); });
    document.addEventListener('keydown', onKey, true);
    (document.getElementById('widgets') || document.body).appendChild(ov); // #widgets 안이라야 색·글꼴 변수가 먹는다 (옷장과 같다)
    const f = ov.querySelector('iframe');
    f.addEventListener('load', () => f.contentWindow.focus()); // 다 뜬 뒤에도 글쇠가 게임으로 가게
    f.focus();
  }
  // ── 오락기 화면 ──
  // 게임을 돌리지 않고 게임에서 뜬 장면 4장(대기 1 + 플레이 3)을 도트로 줄인 한 장(games/ganjinyang-screen.png, 90×120 칸)으로 보여 준다
  const FW = 90, FH = 120, PLAY = [1, 2, 3];
  const sheet = new Image(); sheet.src = 'games/ganjinyang-screen.png';
  let tex = null, playing = false, shown = -1, step = 0, timer = 0;
  /** i 번째 장면을 화면 텍스처 가운데에 도트 그대로(번지지 않게) 그린다. */
  const show = (i) => {
    if (!tex || !sheet.complete || i === shown) return;
    const { width: W, height: H } = tex.getSize(), g = tex.getContext(), w = Math.round(H * FW / FH);
    g.imageSmoothingEnabled = false;
    g.fillStyle = '#05030f'; g.fillRect(0, 0, W, H);
    g.drawImage(sheet, i * FW, 0, FW, FH, (W - w) / 2, 0, w, H);
    tex.update(true); shown = i;
  };
  /**
   * 오락기 화면 텍스처를 받는다(오락기가 만들어질 때 한 번). 대기 장면부터.
   * @param {BABYLON.DynamicTexture} t 화면 텍스처
   * @returns {void}
   */
  function screen(t) {
    tex = t;
    if (sheet.complete) show(0); else sheet.addEventListener('load', () => show(0), { once: true });
  }
  /**
   * 고양이가 오락기에 앉았는지 알린다. 앉아 있으면 플레이 장면 3장을 번갈아, 아니면 대기 장면.
   * @param {boolean} on 앉은 고양이가 있는지
   * @returns {void}
   */
  function setPlaying(on) {
    if (on === playing) return;
    playing = on; clearInterval(timer);
    if (on) timer = setInterval(() => show(PLAY[step++ % PLAY.length]), 250);
    else show(0);
  }
  return { open, close, screen, setPlaying };
})();
