/**
 * @file 채팅 답변용 최소 마크다운 렌더러 (MeowMd). 모델 출력은 신뢰할 수 없는 입력이므로 innerHTML 을 쓰지 않고
 * createElement/textContent 로만 조립한다. 원시 HTML 은 글자로 보이고, 링크는 http/https 만 <a> 가 되며 클릭은 open_url 로 연다(그 밖의 스킴은 링크 글만, 주소는 툴팁).
 * 지원: 코드 펜스(닫히지 않은 펜스도 코드로, ```svg 는 정리한 뒤 <img> 그림으로), # ~ ###### 제목, 목록(-, *, +, 1. — 번호 목록은 시작 번호 유지), 인용(>), 구분선, 표(| 머리 | … | + |---| 구분 줄, 칸 정렬 :--:), 문단,
 * 인라인(`코드`, **굵게**, *기울임*, ~~취소선~~, [글](주소)). 그림 문법(![..](..))은 "그림: 주소" 글자로만. 구문 강조는 하지 않는다.
 * 공개 API: MeowMd.render(text, opts) → DocumentFragment.
 */
'use strict';

const MeowMd = (() => {
  /**
   * 번역 문구 (없으면 기본값).
   * @param {string} key 문구 키
   * @param {string} dflt 기본 문구
   * @returns {string}
   */
  const tr = (key, params) => { try { return typeof t === 'function' ? t(key, params) : key; } catch (e) { return key; } };

  /**
   * 링크 주소가 열어도 되는 http/https 인지.
   * @param {string} url 주소
   * @returns {boolean}
   */
  function safeUrl(url) {
    try { const u = new URL(url); return u.protocol === 'http:' || u.protocol === 'https:'; } catch (e) { return false; }
  }

  /**
   * 링크 열기: 앱이면 open_url (웹뷰 이동 금지), 아니면 새 창.
   * @param {string} url http/https 주소
   * @returns {void}
   */
  function openUrl(url) {
    const inv = window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke;
    if (inv) inv('open_url', { url }).catch(() => {});
    else window.open(url, '_blank', 'noopener');
  }

  const INLINE = /!\[([^\]]*)\]\(([^)\s]+)\)|`([^`\n]+)`|\*\*([^*\n]+?)\*\*|\*([^*\s][^*\n]*?)\*|\[([^\]\n]+)\]\(([^)\s]+)\)|~~([^~\n]+?)~~/;

  /**
   * 인라인 마크다운을 부모에 붙인다.
   * @param {Node} parent 붙일 부모
   * @param {string} text 한 줄(또는 여러 줄) 글
   * @returns {void}
   */
  function inline(parent, text) {
    let rest = text;
    while (rest) {
      const m = INLINE.exec(rest);
      if (!m) { parent.appendChild(document.createTextNode(rest)); return; }
      if (m.index > 0) parent.appendChild(document.createTextNode(rest.slice(0, m.index)));
      if (m[2] !== undefined) {
        parent.appendChild(document.createTextNode(tr('office.md.image', { alt: m[2] })));
      } else if (m[3] !== undefined) {
        const c = document.createElement('code'); c.textContent = m[3]; parent.appendChild(c);
      } else if (m[4] !== undefined) {
        const b = document.createElement('strong'); inline(b, m[4]); parent.appendChild(b);
      } else if (m[5] !== undefined) {
        const i = document.createElement('em'); inline(i, m[5]); parent.appendChild(i);
      } else if (m[8] !== undefined) {
        const d = document.createElement('del'); inline(d, m[8]); parent.appendChild(d);
      } else if (safeUrl(m[7])) {
        const a = document.createElement('a');
        // href 를 달지 않는다: 가운데 클릭·끌기로 웹뷰가 직접 이동하는 길을 막고, 열기는 open_url 로만 (설계서 7.4)
        a.dataset.url = m[7]; a.title = m[7]; a.setAttribute('role', 'link'); a.tabIndex = 0; a.style.cursor = 'pointer';
        a.addEventListener('click', (e) => { e.preventDefault(); openUrl(m[7]); });
        a.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); openUrl(m[7]); } });
        inline(a, m[6]);
        parent.appendChild(a);
      } else {
        const sp = document.createElement('span'); sp.title = m[7]; inline(sp, m[6]); parent.appendChild(sp); // 열 수 없는 스킴(file: 등): 링크 글만, 열지 않음
      }
      rest = rest.slice(m.index + m[0].length);
    }
  }

  /**
   * 여러 줄 글을 줄바꿈(<br>)과 함께 붙인다.
   * @param {Node} parent 부모
   * @param {string[]} lines 줄들
   * @returns {void}
   */
  function lines(parent, arr) {
    arr.forEach((ln, i) => { if (i) parent.appendChild(document.createElement('br')); inline(parent, ln); });
  }

  /**
   * 코드 블록(복사 단추 포함) 만들기.
   * @param {string} code 코드 본문
   * @returns {HTMLElement}
   */
  function codeBlock(code) {
    const wrap = document.createElement('div');
    wrap.className = 'md-code';
    const btn = document.createElement('button');
    btn.type = 'button'; btn.className = 'md-copy'; btn.textContent = tr('chat.copy');
    btn.addEventListener('click', () => {
      try {
        navigator.clipboard.writeText(code).then(() => { btn.textContent = tr('chat.copied'); setTimeout(() => { btn.textContent = tr('chat.copy'); }, 1200); }, () => {});
      } catch (e) { /* 클립보드 불가 */ }
    });
    const pre = document.createElement('pre');
    const c = document.createElement('code'); c.textContent = code; pre.appendChild(c);
    wrap.append(btn, pre);
    return wrap;
  }

  /**
   * ```svg 블록을 그림으로: 파싱해 <script>·<foreignObject>·on* 속성·외부 href 를 뺀 뒤 data: 주소의 <img> 로 띄운다
   * (img 로 띄운 SVG 는 스크립트·외부 자원이 막혀 격리됨 — 빼는 것은 이중 안전). 못 읽으면(답변 중 덜 온 글 포함) 코드 블록으로.
   * @param {string} code SVG 원문
   * @returns {HTMLElement}
   */
  function svgBlock(code) {
    const xml = sanitizeSvg(code);
    if (!xml) return codeBlock(code);
    const wrap = codeBlock(code); // 복사 단추는 원본 코드를 복사
    wrap.classList.add('md-svg');
    const img = document.createElement('img');
    img.alt = 'SVG'; img.src = 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(xml);
    wrap.replaceChild(img, wrap.querySelector('pre'));
    return wrap;
  }
  /**
   * SVG 원문을 안전한 글로(못 읽음·너무 큼이면 null).
   * @param {string} code SVG 원문
   * @returns {?string}
   */
  function sanitizeSvg(code) {
    if (code.length > 512 * 1024 || typeof DOMParser === 'undefined') return null;
    const doc = new DOMParser().parseFromString(code, 'image/svg+xml');
    const root = doc.documentElement;
    if (!root || root.localName !== 'svg' || doc.getElementsByTagName('parsererror').length) return null;
    for (const e of [...root.querySelectorAll('script, foreignObject')]) e.remove();
    for (const e of [root, ...root.querySelectorAll('*')]) {
      for (const a of [...e.attributes]) {
        const n = a.name.toLowerCase();
        if (n.startsWith('on') || ((n === 'href' || n.endsWith(':href')) && !a.value.trim().startsWith('#'))) e.removeAttribute(a.name);
      }
    }
    return new XMLSerializer().serializeToString(root);
  }

  /**
   * 표 한 줄을 칸들로 나눈다: 앞뒤 | 를 떼고 | 로 가른다(`코드` 안의 | 와 \| 는 칸 구분이 아님).
   * @param {string} ln 표 줄
   * @returns {string[]} 칸 글들
   */
  function cells(ln) {
    let t = ln.trim();
    if (t.startsWith('|')) t = t.slice(1);
    if (t.endsWith('|') && !t.endsWith('\\|')) t = t.slice(0, -1);
    const out = []; let cur = ''; let code = false;
    for (let k = 0; k < t.length; k++) {
      const ch = t[k];
      if (ch === '\\' && t[k + 1] === '|') { cur += '|'; k++; continue; }
      if (ch === '`') code = !code;
      if (ch === '|' && !code) { out.push(cur.trim()); cur = ''; continue; }
      cur += ch;
    }
    out.push(cur.trim());
    return out;
  }
  /** 표 구분 줄(|---|:--:|)인지 */
  const isSep = (ln) => /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/.test(ln) && ln.includes('-');
  /**
   * 표 만들기(가로로 넘치면 그 안에서만 스크롤).
   * @param {string[]} head 머리 칸
   * @param {string[]} aligns 칸 정렬 ('left'|'center'|'right'|'')
   * @param {string[][]} rows 본문 줄들
   * @returns {HTMLElement}
   */
  function table(head, aligns, rows) {
    const wrap = document.createElement('div'); wrap.className = 'md-table';
    const tb = document.createElement('table');
    const tr0 = document.createElement('tr');
    head.forEach((h, k) => { const th = document.createElement('th'); if (aligns[k]) th.style.textAlign = aligns[k]; inline(th, h); tr0.appendChild(th); });
    const thead = document.createElement('thead'); thead.appendChild(tr0); tb.appendChild(thead);
    const tbody = document.createElement('tbody');
    for (const r of rows) {
      const trr = document.createElement('tr');
      head.forEach((_, k) => { const td = document.createElement('td'); if (aligns[k]) td.style.textAlign = aligns[k]; inline(td, r[k] || ''); trr.appendChild(td); });
      tbody.appendChild(trr);
    }
    tb.appendChild(tbody); wrap.appendChild(tb);
    return wrap;
  }

  /** 빈 칸·대시만 있는 칸(버린 것 없음 표시) */
  const blank = (c) => /^\s*[-–—]?\s*$/.test(c || '');
  /** '논의 안 됨' 류(회의록 언어와 화면 언어가 다를 수 있어 세 말 모두) — 다시 볼 조건에서는 숨긴다 */
  const undiscussed = (c) => /^\s*(논의\s*안\s*됨|not discussed|議論なし)\.?\s*$/i.test(c || '');
  /** "김밥 (바로 먹을 수 있음)" → ['김밥', '바로 먹을 수 있음'] — 끝이 ')'·'）' 일 때 첫 ' (' 또는 전각 '（' 에서 나눔(괄호 안 괄호 허용, 일본어 서기는 전각 괄호를 쓰기도 함) */
  const splitParen = (c) => {
    const s = (c || '').trim();
    const at = [[s.indexOf(' ('), 2], [s.indexOf('（'), 1]].filter(([i]) => i > 0).sort((a, b) => a[0] - b[0])[0];
    return at && /[)）]$/.test(s) ? [s.slice(0, at[0]).trim(), s.slice(at[0] + at[1], -1).trim()] : [s, ''];
  };
  /**
   * 회의록 결정 표를 결정마다 접히는 카드로 그린다(첫 칸이 같은 줄끼리 한 카드, 첫 칸이 빈 줄은 앞 카드에 붙임).
   * 머리: 결정 + 후보를 한 줄에 하나씩 세로로(선택지가 문장일 수 있어) ✓/✕ · 이름 · 한 구절 이유(뺀 것은 → 이유) — 접혀 있어도 왜 뺐는지 보인다.
   * 펼치면 후보마다 작은 회색 한 줄만 더: 후보로 낸 사람·논의 중 다른 이유·다시 볼 조건('논의 안 됨'이면 뺌).
   * 칸 순서(.md 표 머리 그대로): 결정 | 고른 것 (이유) | 버린 선택지 | 후보로 낸 사람 | 버린 이유 | 다시 볼 조건.
   * 펼쳐도 더 볼 회색 줄이 없으면 펼치지 않는 카드(div).
   * @param {string[]} head 머리 칸
   * @param {string[][]} rows 본문 줄들
   * @returns {HTMLElement}
   */
  function accordion(head, rows) {
    const groups = [];
    for (const r of rows) {
      const g = groups[groups.length - 1];
      if (g && (blank(r[0]) || (r[0] || '') === g[0][0])) g.push(r); else groups.push([r]);
    }
    const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) inline(e, text); return e; };
    const wrap = el('div', 'md-accs');
    for (const g of groups) {
      const opts = g.filter((r) => !r.slice(3).every(blank));
      const [pick, pickRaw] = splitParen(g[0][1]);
      const [pickWhy, pickMore] = splitParen(pickRaw); // "이유 (논의 중: …)" → 이유는 늘, 논의 중은 펼칠 때
      const items = []; // { keep, name, why, meta } — 선택지는 문장일 수 있어 한 줄에 하나씩 세로로
      if (pick) items.push({ keep: true, name: pick, why: pickWhy, meta: pickMore ? [pickMore] : [] });
      for (const r of opts) {
        const [why, more] = splitParen(r[4]);
        const meta = [];
        if (!blank(r[3])) meta.push(`${head[3] || ''}: ${r[3]}`);
        if (more) meta.push(more);
        if (!blank(r[5]) && !undiscussed(r[5])) meta.push(`${head[5] || ''}: ${r[5]}`);
        items.push({ keep: false, name: r[2] || '', why, meta });
      }
      const open = items.some((x) => x.meta.length); // 펼쳐도 더 볼 게 없으면 펼치지 않는 카드
      const card = el(open ? 'details' : 'div', 'md-acc');
      const sum = el(open ? 'summary' : 'div', 'md-acc-h');
      sum.appendChild(el('b', '', g[0][0] || ''));
      if (open) { const tg = el('span', 'md-acc-t'); tg.append(el('span', 'o', tr('office.md.acc.open')), el('span', 'c', tr('office.md.acc.close'))); sum.appendChild(tg); }
      const body = el('div', 'md-opts'); // 접혀 있어도 보이게 머리 안에 — 고른 이유·뺀 이유가 늘 보이고, 회색 부가 줄만 펼칠 때
      for (const x of items) {
        const o = el('div', 'md-opt ' + (x.keep ? 'keep' : 'drop'));
        o.append(el('span', 'mk', x.keep ? '✓' : '✕'), el('b', '', x.name));
        if (x.why) o.appendChild(el('span', 'why', x.why));
        if (x.meta.length) o.appendChild(el('small', 'meta', x.meta.join(' · ')));
        body.appendChild(o);
      }
      sum.appendChild(body);
      card.appendChild(sum);
      wrap.appendChild(card);
    }
    return wrap;
  }

  /**
   * 마크다운 글을 DocumentFragment 로 그린다.
   * 코드 펜스를 먼저 떼어 낸 뒤 줄 단위로 블록(제목·목록·인용·구분선·문단)을 만들고 각 글에 인라인 규칙을 적용한다.
   * 스트리밍 중 닫히지 않은 펜스는 끝까지를 코드 블록으로 본다.
   * @param {string} text 마크다운 글
   * @returns {DocumentFragment}
   * @see inline, codeBlock
   */
  function render(text, opts) {
    const frag = document.createDocumentFragment();
    const src = String(text == null ? '' : text).replace(/\r\n?/g, '\n').split('\n');
    let i = 0;
    let para = [];
    const flush = () => {
      if (!para.length) return;
      const p = document.createElement('p'); lines(p, para); frag.appendChild(p); para = [];
    };
    while (i < src.length) {
      const ln = src[i];
      const fence = /^\s*```/.exec(ln);
      if (fence) {
        flush();
        const buf = []; i++;
        while (i < src.length && !/^\s*```\s*$/.test(src[i])) { buf.push(src[i]); i++; }
        i++; // 닫는 펜스 (없으면 끝)
        frag.appendChild(/^\s*```\s*svg\s*$/i.test(ln) ? svgBlock(buf.join('\n')) : codeBlock(buf.join('\n')));
        continue;
      }
      if (!ln.trim()) { flush(); i++; continue; }
      const h = /^(#{1,6})\s+(.*?)\s*#*\s*$/.exec(ln);
      // ####~###### 는 ### 과 같은 크기(너무 작아지지 않게)
      if (h) { flush(); const e = document.createElement('h' + Math.min(5, h[1].length + 2)); inline(e, h[2]); frag.appendChild(e); i++; continue; }
      // 표: 머리 줄 다음이 구분 줄(|---|)
      if (ln.includes('|') && i + 1 < src.length && isSep(src[i + 1])) {
        flush();
        const head = cells(ln);
        const aligns = cells(src[i + 1]).map((c) => (/^:-+:$/.test(c) ? 'center' : /-:$/.test(c) ? 'right' : /^:-/.test(c) ? 'left' : ''));
        i += 2;
        const rows = [];
        while (i < src.length && src[i].trim() && src[i].includes('|')) { rows.push(cells(src[i])); i++; }
        frag.appendChild(opts && opts.acc && head.length > 4 ? accordion(head, rows) : table(head, aligns, rows));
        continue;
      }
      if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(ln)) { flush(); frag.appendChild(document.createElement('hr')); i++; continue; }
      if (/^\s*>/.test(ln)) {
        flush();
        const buf = [];
        while (i < src.length && /^\s*>/.test(src[i])) { buf.push(src[i].replace(/^\s*>\s?/, '')); i++; }
        const q = document.createElement('blockquote'); lines(q, buf); frag.appendChild(q);
        continue;
      }
      const li = /^\s*([-*+]|\d+[.)])\s+(.*)$/.exec(ln);
      if (li) {
        flush();
        const ordered = /\d/.test(li[1]);
        const list = document.createElement(ordered ? 'ol' : 'ul');
        if (ordered) { const n = parseInt(li[1], 10); if (n > 1) list.start = n; } // '2. …' 로 시작하면 2부터
        while (i < src.length) {
          const m = /^\s*([-*+]|\d+[.)])\s+(.*)$/.exec(src[i]);
          if (!m || /\d/.test(m[1]) !== ordered) break;
          const item = document.createElement('li'); inline(item, m[2]); list.appendChild(item); i++;
        }
        frag.appendChild(list);
        continue;
      }
      para.push(ln); i++;
    }
    flush();
    return frag;
  }

  return { render };
})();
