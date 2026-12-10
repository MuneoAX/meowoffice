/**
 * @file 옷장 (OfficeWardrobe): 간식으로 고양이 옷(티셔츠·반바지·운동화)을 사고, 고른 고양이(품종)에게 입히고 색을 고른다.
 * 왼쪽은 방석 위에 선 고양이 미리보기(끌어서 돌려 봄), 오른쪽은 옷 줄 셋. 옷 하나의 상태는 넷이다:
 * 여는 곳: 고른 고양이 머리 위 [옷장] 단추, 사무실 탈의실 사물함(metadata.wardrobe 메시) 클릭. 창 안에서 다른 품종으로 바꿀 수 있다.
 *   잠김(가격표) → [색을 누름] 입어 보는 중(미리보기에만, 저장 안 함) → [사기 → 한 번 확인] 산 옷·입음 ⇄ [벗기기·입히기] 산 옷·벗음
 * 옷은 고양이(품종)마다, 한 벌(옷·색)마다 따로 산다 — 산 색은 동그라미에 표시. 차림은 품종마다 기억한다(같은 품종 고양이는 같은 차림 — 경험치와 같은 단위).
 * 간식·산 옷·차림은 demo.js 의 진행 기록(buyWear·putOn)이 맡고, 여기는 화면만 그린다.
 * 공개 API: OfficeWardrobe.init({ demo, preview, toast }) → { open(breed), close() }.
 * 전역 의존: t(i18n), CatModel, OfficeCat, window.__icon.
 */
'use strict';

const OfficeWardrobe = (() => {
  /** 고를 수 있는 기본 색 [사전 키 끝, 색]. 산 옷은 이 밖의 색도 고를 수 있다 */
  const COLORS = [['white', '#f2f0ea'], ['ink', '#2f3440'], ['red', '#e4574c'], ['yellow', '#f2c14e'], ['green', '#5fb878'], ['sky', '#6aa9e0'], ['navy', '#3d4f7a'], ['pink', '#ff8fb1']];
  /** 옷마다 처음 입힐 색 */
  const FIRST = { tshirt: '#6aa9e0', shorts: '#3d4f7a', sneaker: '#e4574c' };
  /** 옷 그림(24칸). 고른 색으로 칠한다 */
  const SHAPE = {
    tshirt: '<path d="M8 3 3 6l2 4.2L7.5 9v12h9V9l2.5 1.2L21 6l-5-3c-1 2.2-7 2.2-8 0Z"/>',
    shorts: '<path d="M5 4h14l1.5 16h-7L12 11l-1.5 9h-7Z"/>',
    sneaker: '<path d="M3 8.5c2.6 0 4-.8 5-3l4 5c3 1.6 9 1.4 9 5.2V18H3Z"/><path d="M3 15.5h18" fill="none"/>',
  };
  const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));

  /**
   * @param {{demo: DemoApi, preview: Object, toast: function(string): void}} o preview OfficeCatPreview 인스턴스
   * @returns {{open: function(string): void, close: function(): void}}
   */
  function init(o) {
    const { demo } = o;
    let ov = null, breed = '', list = null, purse = null;
    let trying = {}; // 잠긴 옷을 입어 보는 색: 옷 → 색 (미리보기에만)
    let asking = ''; // 사기 확인을 묻는 중인 옷
    let lastColor = {}; // 벗기 전에 입던 색: 옷 → 색 (다시 입히면 그 색)

    const owns = (k, c) => demo.hasWear(breed, k, c); // 이 고양이가 이 옷 이 색 한 벌을 샀는지
    const anyOwned = (k) => demo.state.wear.owned.some((x) => x.startsWith(`${breed}:${k}:`));
    const ownedColor = (k) => (demo.state.wear.owned.find((x) => x.startsWith(`${breed}:${k}:`)) || '').split(':')[2] || '';
    const outfit = () => demo.state.wear.on[breed] || {};
    /** 미리보기 고양이에게 지금 차림 + 입어 보는 옷을 입힌다. hop 이면 폴짝 뛴다(입히는 순간의 반응) */
    const show = (hop) => {
      const cat = o.preview.cat();
      if (!cat) return;
      CatModel.dress(cat, { ...outfit(), ...trying });
      if (hop && !matchMedia('(prefers-reduced-motion: reduce)').matches) OfficeCat.hop(cat, 0.7);
    };

    function paint() {
      const left = demo.balance();
      purse.innerHTML = `${window.__icon('fish')}<span>${esc(t('wardrobe.treats', { n: left }))}</span>`;
      list.innerHTML = CatModel.WEAR.map((k) => {
        // 지금 보이는 색: 입어 보는 색(사기 전) > 입은 색. 그 한 벌을 샀으면 have
        const price = demo.wearPrice[k], on = outfit()[k] || '', shown = trying[k] || on, have = !trying[k] && !!on;
        const dots = COLORS.map(([name, c]) => `<button type="button" class="wd-dot${shown === c ? ' on' : ''}${owns(k, c) ? ' own' : ''}" data-color="${c}" style="--c:${c}" title="${esc(t('wardrobe.color.' + name))}" aria-label="${esc(t('wardrobe.color.' + name))}" aria-pressed="${shown === c}"></button>`).join('')
          + `<label class="wd-dot wd-any${shown && !COLORS.some(([, c]) => c === shown) ? ' on' : ''}" title="${esc(t('wardrobe.custom'))}"><input type="color" value="${shown || lastColor[k] || FIRST[k]}" aria-label="${esc(t('wardrobe.custom'))}"></label>`;
        let act, note = '';
        if (!trying[k] && !on && anyOwned(k)) act = `<button type="button" class="chat-btn pri" data-act="wear">${esc(t('wardrobe.wear'))}</button>`;
        else if (have) act = `<button type="button" class="chat-btn${on ? '' : ' pri'}" data-act="${on ? 'off' : 'wear'}">${esc(t(on ? 'wardrobe.off' : 'wardrobe.wear'))}</button>`;
        else if (asking === k) {
          act = `<span class="wd-ask"><button type="button" class="chat-btn pri" data-act="buy">${esc(t('wardrobe.buy.yes'))}</button><button type="button" class="chat-btn" data-act="cancel">${esc(t('wardrobe.cancel'))}</button></span>`;
          note = t('wardrobe.buy.confirm', { n: price });
        } else {
          act = `<button type="button" class="chat-btn pri" data-act="ask"${left < price ? ' disabled' : ''}>${esc(t('wardrobe.buy', { n: price }))}</button>`;
          note = left < price ? t('wardrobe.short', { n: price - left }) : t(trying[k] ? 'wardrobe.trying' : 'wardrobe.try.hint');
        }
        return `<li class="wd-row${have || (!trying[k] && anyOwned(k)) ? '' : ' locked'}" data-kind="${k}">
          <svg class="wd-ic" viewBox="0 0 24 24" style="--c:${shown || FIRST[k]}" aria-hidden="true">${SHAPE[k]}</svg>
          <div class="wd-main">
            <div class="wd-top"><b class="wd-name">${esc(t('wardrobe.kind.' + k))}</b><span class="wd-tag">${window.__icon('fish')}${price}</span></div>
            <div class="wd-dots">${dots}</div>
            ${note ? `<p class="wd-note" role="status">${esc(note)}</p>` : ''}
          </div>
          <div class="wd-act">${act}</div>
        </li>`;
      }).join('');
    }

    /** 색 하나를 고름: 산 색이면 바로 입히고, 아니면 입어 보기(다시 누르면 그만). 폴짝 뛸지 */
    function pick(k, c) {
      if (owns(k, c)) { delete trying[k]; const hop = outfit()[k] !== c.toLowerCase(); demo.putOn(breed, k, c); return hop; }
      if (trying[k] === c) { delete trying[k]; return false; }
      trying[k] = c; asking = ''; return true;
    }
    /** 옷 줄 안의 누름 처리. 바뀐 뒤 다시 그리고, 누른 단추 자리에 초점을 돌려준다(다시 그리면 단추가 새로 만들어진다) */
    function onClick(e) {
      const row = e.target.closest('.wd-row'), dot = e.target.closest('button.wd-dot'), btn = e.target.closest('[data-act]');
      if (!row || !(dot || btn)) return;
      const k = row.dataset.kind, act = btn && btn.dataset.act;
      let hop = false;
      if (dot) {
        const c = dot.dataset.color;
        hop = pick(k, c);
      } else if (act === 'ask') { asking = k; if (!trying[k]) trying[k] = FIRST[k]; } // 사려면 색 하나가 정해져 있어야 한다
      else if (act === 'cancel') asking = '';
      else if (act === 'buy') {
        asking = '';
        if (demo.buyWear(breed, k, trying[k])) { // 사면 입어 보던 그 색 한 벌을 바로 입힌다
          demo.putOn(breed, k, trying[k]); delete trying[k]; hop = true;
          o.toast(t('wardrobe.bought', { item: t('wardrobe.kind.' + k), n: demo.balance() }));
        }
      } else if (act === 'off') { lastColor[k] = outfit()[k]; demo.putOn(breed, k, null); }
      else if (act === 'wear') { demo.putOn(breed, k, owns(k, lastColor[k]) ? lastColor[k] : ownedColor(k)); hop = true; }
      paint(); show(hop);
      const again = list.querySelector(`[data-kind="${k}"] ${dot ? `.wd-dot[data-color="${dot.dataset.color}"]` : '.wd-act button'}`);
      if (again) again.focus();
    }

    function close() {
      if (!ov) return;
      document.removeEventListener('keydown', onKey, true);
      o.preview.hide();
      ov.remove(); ov = null; trying = {}; asking = '';
    }
    const onKey = (e) => { if (e.key === 'Escape') { e.stopPropagation(); if (asking) { asking = ''; paint(); } else close(); } };

    /**
     * 옷장을 연다.
     * @param {string} br 옷을 입힐 품종
     * @returns {void}
     */
    function open(br) {
      close();
      breed = br;
      try { if (window.__TAURI__) window.__TAURI__.core.invoke('log_ui', { level: 'debug', message: `wardrobe open: ${br}, treats ${demo.balance()}, owned ${demo.state.wear.owned.filter((x) => x.startsWith(br + ':')).length}` }).catch(() => {}); } catch (_) { /* 무시 */ }
      ov = document.createElement('div'); ov.className = 'chat-modal wd';
      ov.innerHTML = `<div class="chat-modal-c wd-c" role="dialog" aria-modal="true" aria-labelledby="wd-h">
        <button type="button" class="chat-modal-x" title="${esc(t('app.close'))}" aria-label="${esc(t('app.close'))}">×</button>
        <h2 class="chat-modal-h" id="wd-h">${esc(t('wardrobe.open'))}</h2>
        <div class="wd-body">
          <div class="wd-side">
            <div class="chat-catpv wd-pv"><canvas class="chat-catpv-c"></canvas></div>
            <select class="chat-in wd-cat" aria-label="${esc(t('wardrobe.cat'))}">${CatModel.breeds().map((b) => `<option value="${b}"${b === br ? ' selected' : ''}>${esc(CatModel.breedName(b))}</option>`).join('')}</select>
            <p class="wd-note"></p>
            <div class="wd-purse"></div>
          </div>
          <ul class="wd-list"></ul>
        </div>
      </div>`;
      list = ov.querySelector('.wd-list'); purse = ov.querySelector('.wd-purse');
      const note = ov.querySelector('.wd-side .wd-note');
      note.textContent = t('wardrobe.note', { breed: CatModel.breedName(br) });
      ov.querySelector('.wd-cat').addEventListener('change', (e) => { // 다른 품종의 옷장으로: 입어 보던 것·묻던 것은 버린다
        breed = e.target.value; trying = {}; asking = ''; lastColor = {};
        note.textContent = t('wardrobe.note', { breed: CatModel.breedName(breed) });
        o.preview.set(breed); paint();
      });
      ov.addEventListener('click', (e) => { if (e.target === ov || e.target.closest('.chat-modal-x')) close(); });
      list.addEventListener('click', onClick);
      list.addEventListener('change', (e) => { // 다른 색 고르기: 고르기를 마쳤을 때 한 번(산 색이면 입고, 아니면 입어 보기)
        const row = e.target.closest('.wd-row');
        if (!row || e.target.type !== 'color') return;
        pick(row.dataset.kind, e.target.value.toLowerCase()); paint(); show(true);
      });
      // 미리보기를 끌면 고양이를 돌려 본다 (새 대화 창의 미리보기와 같은 조작)
      const pv = ov.querySelector('.wd-pv');
      let px = null, py = 0;
      pv.addEventListener('pointerdown', (e) => { if (e.button !== 0) return; px = e.clientX; py = e.clientY; pv.setPointerCapture(e.pointerId); pv.classList.add('drag'); });
      pv.addEventListener('pointermove', (e) => { if (px == null) return; o.preview.turn(e.clientX - px, e.clientY - py); px = e.clientX; py = e.clientY; });
      const end = () => { px = null; pv.classList.remove('drag'); };
      pv.addEventListener('pointerup', end); pv.addEventListener('pointercancel', end);
      document.addEventListener('keydown', onKey, true);
      (document.getElementById('widgets') || document.body).appendChild(ov); // #widgets 안이라야 색·글꼴 변수(--pri·--ink·--font)가 먹는다
      o.preview.show(pv.querySelector('canvas'), br, true);
      paint();
      ov.querySelector('.chat-modal-x').focus();
    }
    return { open, close };
  }
  return { init };
})();
