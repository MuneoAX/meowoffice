/**
 * @file 오락기 창 (OfficeArcade): 라운지 오락기(metadata.arcade 메시)를 누르면 게임을 앱 안 창으로 띄운다.
 * 게임은 games/ 의 한 파일 HTML 을 고치지 않고 iframe 에 넣는다. sandbox 는 스크립트만 허락한다(같은 출처 권한 없음 → 앱 IPC·저장소에 닿지 못한다. 최고 점수도 창을 닫으면 잊는다).
 * 열면 iframe 에 글쇠 포커스를 준다. 포커스가 게임 안에 있는 동안 글쇠는 게임만 받는다(게임의 Esc = 일시정지) — 바깥 문서는 다른 출처 프레임의 글쇠를 볼 수 없다.
 * 닫기: × 단추 · 창 밖 클릭 · (포커스가 게임 밖일 때) Esc. 닫으면 iframe 을 없애 소리도 멈춘다.
 * 오락기 화면: 같은 게임을 화면 밖 iframe 으로 하나 더 띄워(소리 끔) 그 캔버스를 오락기 화면 텍스처에 1초 10번 베껴 그린다.
 *   평소엔 게임의 대기 화면 그대로, 고양이가 앉아 있으면(setPlaying) 게임을 시작하고 글쇠를 대신 눌러 플레이 화면이 돈다. 일어나면 다시 대기 화면으로.
 *   이 iframe 은 앱 안 파일이라 같은 출처로 연다(캔버스를 읽어야 해서). 사람이 하는 게임 창은 위처럼 sandbox 그대로.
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
  let feed = null, tex = null, playing = false, held = '';
  /** 화면 밖 게임에 글쇠 사건을 보낸다(게임은 window 의 keydown·keyup 의 code 를 본다). */
  const key = (type, code) => { try { const w = feed.contentWindow; w.dispatchEvent(new w.KeyboardEvent(type, { code })); } catch (e) { /* 아직 안 뜸 */ } };
  /** 고양이 손놀림 흉내: 가끔 좌우를 바꿔 누르고 발사는 계속 누른다. */
  const play = () => {
    if (Math.random() < 0.15) { if (held) key('keyup', held); held = ['ArrowLeft', 'ArrowRight', ''][Math.floor(Math.random() * 3)]; if (held) key('keydown', held); }
    key('keydown', 'Space'); // 대기·게임 오버 화면이면 시작, 게임 중이면 발사
  };
  /** 화면 밖 게임의 캔버스를 오락기 화면 텍스처에 베낀다(세로 게임을 가로 화면 가운데에). */
  const copy = () => {
    const c = feed && feed.contentDocument && feed.contentDocument.getElementById('c');
    if (!c || !tex) return;
    const { width: W, height: H } = tex.getSize(), g = tex.getContext(), w = Math.round(H * c.width / c.height);
    g.fillStyle = '#05030f'; g.fillRect(0, 0, W, H);
    g.drawImage(c, (W - w) / 2, 0, w, H);
    tex.update(true);
    if (playing) play();
  };
  /**
   * 오락기 화면 텍스처를 받아 화면 밖 게임을 띄우고 베끼기 시작한다(오락기가 만들어질 때 한 번).
   * @param {BABYLON.DynamicTexture} t 화면 텍스처
   * @returns {void}
   */
  function screen(t) {
    tex = t;
    if (feed) return;
    feed = document.createElement('iframe');
    feed.src = 'games/ganjinyang-space.html'; feed.tabIndex = -1; feed.setAttribute('aria-hidden', 'true');
    Object.assign(feed.style, { position: 'fixed', left: '-10000px', top: '0', width: '480px', height: '640px', border: '0', pointerEvents: 'none' }); // display:none 이면 게임 루프(rAF)가 멈춘다
    feed.addEventListener('load', () => { try { feed.contentWindow.AudioContext = feed.contentWindow.webkitAudioContext = undefined; } catch (e) { /* 소리만 못 끔 */ } }); // 화면용 게임은 소리 없이
    document.body.appendChild(feed);
    setInterval(copy, 100);
  }
  /**
   * 고양이가 오락기에 앉았는지 알린다. 앉으면 게임을 시작해 플레이 화면, 모두 일어나면 대기 화면으로 되돌린다.
   * @param {boolean} on 앉은 고양이가 있는지
   * @returns {void}
   */
  function setPlaying(on) {
    if (on === playing || !feed) return;
    playing = on;
    if (!on) { held = ''; try { feed.contentWindow.location.reload(); } catch (e) { /* 다음에 */ } } // 대기 화면부터 다시
  }
  return { open, close, screen, setPlaying };
})();
