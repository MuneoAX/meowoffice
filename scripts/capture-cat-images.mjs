// 고양이가 나오는 그림을 지금 고양이 모델로 다시 찍는다(고양이 모델을 바꾼 뒤에 돌린다).
// 사용법: npm i --no-save playwright-core@1.49.1 && npx playwright-core install chromium && node scripts/capture-cat-images.mjs [--only tour|office|demo] [--lang ko] [--tour-shots <폴더>]
//   tour   → ui/office/tour-cat.jpg (처음 안내에서 따라갈 고양이가 없을 때 보여 주는 사진, 360x360)
//   office → assets/readme/office-<언어>.png (사무실 화면, 1440x880)
//   demo   → assets/readme/demo-<언어>.gif (업무실 확대, 860x460, 70장 x 0.26초)
//   --tour-shots <폴더> → 그림은 다시 만들지 않고, 처음 안내 전 단계를 라이트·다크로 찍어 그 폴더에 둔다(바뀐 사진 확인용)
// ui/ 를 임시 서버로 띄워 Playwright 가 받아 둔 Chromium 으로 연다(설치된 Edge·Chrome 은 띄우지 않는다). 고양이 움직임이 무작위라 찍을 때마다 장면은 조금씩 다르다.
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import assert from 'node:assert';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const sharp = require('sharp');
let chromium;
try { ({ chromium } = require('playwright-core')); } catch (e) { console.error('playwright-core 가 없습니다: npm i --no-save playwright-core@1.49.1'); process.exit(2); }

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const root = path.join(repo, 'ui');
const arg = (n) => { const i = process.argv.indexOf(n); return i > 0 ? process.argv[i + 1] : ''; };
const only = arg('--only'), shots = arg('--tour-shots');
const LANGS = arg('--lang') ? [arg('--lang')] : ['en', 'ko', 'ja'];
const SCENE = 'nointro&time=14:30&weather=clear&temp=9&quality=high'; // 시각·날씨 고정(날씨를 받으러 나가지 않는다)

const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml', '.png': 'image/png', '.jpg': 'image/jpeg', '.webp': 'image/webp', '.json': 'application/json', '.glb': 'model/gltf-binary', '.wasm': 'application/wasm', '.otf': 'font/otf', '.woff2': 'font/woff2' };
const server = http.createServer((q, r) => {
  const f = path.join(root, decodeURIComponent(q.url.split('?')[0]));
  if (!f.startsWith(root)) { r.writeHead(403); return r.end(); }
  fs.readFile(f, (e, d) => { if (e) { r.writeHead(404); return r.end(); } r.writeHead(200, { 'Content-Type': TYPES[path.extname(f)] || 'application/octet-stream' }); r.end(d); });
});
await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
const BASE = `http://127.0.0.1:${server.address().port}/office/index.html?`;

/** 브라우저 안: 언어·안내 본 표시를 정하고, opt.sessions 가 있으면 그 수만큼 세션이 있는 가짜 Tauri(실시간 화면)를 단다. 없으면 화면에 든 시연. */
function setup(opt) {
  try { localStorage.setItem('meow.lang', opt.lang); localStorage.setItem('office.mouseHint', 99); if (!opt.tour) localStorage.setItem('office.tour', 'done'); } catch (e) { /* 무시 */ }
  if (opt.sessions == null) return;
  const now = new Date().toISOString(), at = (m) => new Date(Date.now() - m * 60e3).toISOString();
  const data = {
    get_config: {}, get_cloud: [], get_permits: [], get_alert_history: [],
    get_local: { sessions: Array.from({ length: opt.sessions }, (_, i) => ({ id: 'm' + i, status: i % 3 ? 'busy' : 'idle', project: ['meowoffice', 'cat-cafe', 'weather-app', 'shop-api'][i % 4], title: '', last_at: now })) },
    get_plan: { plan: { plan: 'Max', account: { name: '' }, limits: [{ kind: 'session', label: '5h', percent: 42, resets_at: at(-140) }, { kind: 'weekly_all', label: 'week', percent: 67, resets_at: at(-3000) }] }, state: 'connected', fetched_at: now },
  };
  window.__TAURI__ = { core: { invoke: async (cmd) => (cmd in data ? data[cmd] : null) }, event: { listen: async () => () => {} } };
}

const browser = await chromium.launch({ args: ['--use-angle=d3d11', '--enable-gpu', '--ignore-gpu-blocklist'] }); // 그래픽 카드로 그린다(없으면 초당 2장이라 움직임을 못 찍는다)
/** 사무실을 열고 다 뜰 때까지 기다린다. @returns {Promise<import('playwright-core').Page>} */
async function open({ w, h, query = '', scheme = 'light', css = '', ...opt }) {
  const ctx = await browser.newContext({ viewport: { width: w, height: h }, colorScheme: scheme });
  const p = await ctx.newPage();
  p.on('pageerror', (e) => console.log(`  페이지 오류: ${e.message.slice(0, 160)}`));
  await p.addInitScript(setup, opt);
  await p.goto(BASE + SCENE + query);
  await p.waitForSelector('#statusbar .sb-rep', { state: 'attached', timeout: 90000 });
  if (css) { await p.addStyleTag({ content: css }); await p.evaluate(() => window.dispatchEvent(new Event('resize'))); }
  return p;
}
/** 다시 만든 그림을 저장한다. 크기는 바꾸기 전 파일과 같아야 한다(쓰는 쪽 배치가 그 크기에 맞춰져 있다). */
async function save(rel, buf) {
  const file = path.join(repo, rel), was = await sharp(file, { animated: true }).metadata(), is = await sharp(buf, { animated: true }).metadata();
  assert.deepEqual([is.format, is.width, is.height, is.pages], [was.format, was.width, was.height, was.pages], `${rel}: 형식·크기가 바뀌었습니다`);
  console.log(`${rel}: ${fs.statSync(file).size} → ${buf.length} 바이트`);
  fs.writeFileSync(file, buf);
}
const BARE = '#widgets, #statusbar, .room-signs, #toast { display: none !important; } body.has-sb #stage { height: 100% !important; }'; // 3D 화면만

const JOBS = {
  // 자리에 앉아 일하는 고양이 한 마리를 책상 건너편 위에서
  async tour() {
    const p = await open({ w: 720, h: 720, lang: 'ko', query: '&breed=american_shorthair&sim=40', css: BARE + '#bubbles { display: none !important; }' });
    await p.waitForFunction(() => window.__office.demo.agents.some((a) => a.at === a.desk && a.desk.kind === 'desk' && a.cat.pose === 'sit'), null, { timeout: 120000 });
    await p.evaluate(() => {
      const o = window.__office, a = o.demo.agents.find((x) => x.at === x.desk && x.desk.kind === 'desk' && x.cat.pose === 'sit'), out = a.desk.chair.out;
      o.camera.lowerRadiusLimit = 1;
      for (const m of o.scene.meshes) if (m.name === 'coinPill') m.visibility = 0; // 상태 글자(한국어)는 빼고 서비스 동전만: 이 사진은 모든 언어에서 쓴다
      o.camera.target.copyFrom(a.cat.root.position).addInPlaceFromFloats(0, 0.75, 0);
      o.camera.alpha = Math.atan2(-out.z, -out.x) + 0.7; o.camera.beta = 0.8; o.camera.radius = 3.5; // 의자가 빠지는 쪽의 반대 = 모니터 쪽
    });
    await p.waitForTimeout(1500);
    await p.waitForFunction(() => { // 돌던 동전이 카메라를 볼 때 찍는다(옆을 보면 로고가 안 보인다)
      const o = window.__office, V = BABYLON.Vector3, near = (n) => V.DistanceSquared(n.getAbsolutePosition(), o.camera.target);
      const spin = o.scene.transformNodes.filter((n) => n.name === 'coinSpin').sort((x, y) => near(x) - near(y))[0];
      return Math.abs(V.Dot(spin.getDirection(V.Forward()), o.camera.getDirection(V.Forward()))) > 0.97 * Math.sin(o.camera.beta); // 동전은 세로축으로만 돈다
    }, null, { polling: 'raf', timeout: 30000 });
    await save('ui/office/tour-cat.jpg', await sharp(await p.screenshot()).resize(360, 360).jpeg({ quality: 82, mozjpeg: true }).toBuffer());
  },
  // 세션 14개가 붙은 실시간 화면
  async office() {
    for (const lang of LANGS) {
      const p = await open({ w: 1440, h: 880, lang, sessions: 14 });
      await p.waitForTimeout(25000); // 고양이들이 내려와 자리를 잡을 때까지
      await save(`assets/readme/office-${lang}.png`, await sharp(await p.screenshot()).png({ palette: true, effort: 10 }).toBuffer()); // 256색: 그대로 두면 1.3MB(원래 약 1MB)
      await p.context().close();
    }
  },
  // 업무실을 가까이서 18초
  async demo() {
    for (const lang of LANGS) {
      const p = await open({ w: 860, h: 460, lang, query: '&cam=7,5,15&sim=30', css: BARE });
      await p.waitForTimeout(3000);
      const frames = [];
      for (let i = 0, t0 = Date.now(); i < 70; i++) { await p.waitForTimeout(Math.max(0, t0 + i * 260 - Date.now())); frames.push(await p.screenshot()); }
      await save(`assets/readme/demo-${lang}.gif`, await sharp(frames, { join: { animated: true } }).gif({ delay: frames.map(() => 260), loop: 0, colours: 128, effort: 10, interFrameMaxError: 8 }).toBuffer());
      await p.context().close();
    }
  },
};

if (shots) {
  fs.mkdirSync(shots, { recursive: true });
  for (const scheme of ['light', 'dark']) {
    const p = await open({ w: 1360, h: 900, lang: arg('--lang') || 'ko', scheme, tour: true, sessions: 0 }); // 세션이 없어야 고양이 사진이 나온다
    await p.evaluate(() => { if (!OfficeTour.isOpen()) OfficeTour.start(); });
    for (let i = 0; i < 6; i++) {
      await p.waitForTimeout(900);
      await p.screenshot({ path: path.join(shots, `tour-${scheme}-${i + 1}.png`) });
      if (i < 5) await p.keyboard.press('ArrowRight');
    }
    assert(await p.evaluate(() => OfficeTour.isOpen()), '안내가 6단계 전에 닫혔습니다');
    await p.context().close();
  }
} else {
  for (const [name, job] of Object.entries(JOBS)) if (!only || only === name) await job();
}
await browser.close(); server.close();
