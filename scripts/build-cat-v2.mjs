// 고양이 v2(봉제 인형 같은 치비 고양이) 모델을 처음부터 만든다 — 메시·뼈대·가중치·텍스처를 식으로 만들고, 동작은 옛 고양이 동작을 옮긴다.
// 참고 그림: 큰 머리(귀 포함 키의 약 62%), 큰 귀·분홍 귓속, 큰 눈(홍채·동공·반짝임 2개), 분홍 코·흰 주둥이 2알, 갈색 수염 3쌍, 콩 모양 몸, 짧은 팔다리, 방울 꼬리, 무광 펠트.
//   node scripts/build-cat-v2.mjs                     체형 4개(ui/office/models/cats/ai/*.glb)와 품종 무늬 13개(ai/skins/*.webp)를 다시 만든다
//   node scripts/build-cat-v2.mjs korean_cheese       그 체형(과 그 체형을 쓰는 무늬)만
//   node scripts/build-cat-v2.mjs --ref <출력.glb>    참고 그림 색(짙은 회색·보라 눈)의 일반형 한 개만 — 참고 그림과 견줘 볼 때
// 앱(catmodel.js)과의 약속: 키 1.0·발바닥 y 0·정면 +Z·왼쪽 +X, 뼈 이름은 옛 AI 모델과 같게(mixamorig:* 23개 + tail_root·tail_01~04),
// 네 체형이 같은 UV 배치(어느 무늬든 어느 체형에나 맞음), 코가 얼굴 가운데 세로줄에서 가장 앞(앱의 faceAI 가 코를 이렇게 찾는다), 메시 노드 extras.meowFace.mouth 에 입 자리.
// 모든 조각은 (a, b) → 자리 식 하나로 만든다: 같은 식으로 정점·법선을 구하고, 텍스처는 칸의 픽셀마다 (a, b) 를 거꾸로 구해 색을 정한다(UV 펴기·굽기 없음).
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
import { execFileSync } from "node:child_process";
import assert from "node:assert";
import fs from "node:fs";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..");
const require = createRequire(path.join(root, "package.json"));
const { Document, NodeIO } = require("@gltf-transform/core");
const { ALL_EXTENSIONS, EXTTextureWebP } = require("@gltf-transform/extensions");
const sharp = require("sharp");

const OUT = path.join(root, "ui", "office", "models", "cats", "ai");
const TEX = 1024, PAD = 3; // 텍스처 한 변(px), 칸 가장자리 여백(이웃 칸 색이 번지지 않게)

// --- 벡터 ---
const add = (a, b) => [a[0] + b[0], a[1] + b[1], a[2] + b[2]], sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const mul = (a, s) => [a[0] * s, a[1] * s, a[2] * s], dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const norm = (v) => { const l = Math.hypot(...v) || 1; return [v[0] / l, v[1] / l, v[2] / l]; };
const lerp = (a, b, t) => a.map((v, i) => v + (b[i] - v) * t);
const clamp01 = (x) => Math.max(0, Math.min(1, x));
const smooth = (e0, e1, x) => { const t = clamp01((x - e0) / (e1 - e0)); return t * t * (3 - 2 * t); };
const mirror = (p) => [-p[0], p[1], p[2]];
const TAU = Math.PI * 2;

// --- 조각 모양 식 ---
/** 타원체: a = 경도(0.5 가 정면 +Z, 이음새는 뒤), b = 위도(0 아래 → 1 위). warp(p, d) 로 모양을 손본다 */
const sphDir = (a, b) => { const lon = (a * 2 - 1) * Math.PI, lat = (b - 0.5) * Math.PI; return [Math.sin(lon) * Math.cos(lat), Math.sin(lat), Math.cos(lon) * Math.cos(lat)]; };
/** 모난 타원체 방향: eN(세로)·eE(가로) 가 1 이면 구, 작을수록 네모에 가깝다 */
const spow = (v, e) => Math.sign(v) * Math.abs(v) ** e;
const sdir = (a, b, eN, eE) => { const lon = (a * 2 - 1) * Math.PI, lat = (b - 0.5) * Math.PI, cl = spow(Math.cos(lat), eN); return [cl * spow(Math.sin(lon), eE), spow(Math.sin(lat), eN), cl * spow(Math.cos(lon), eE)]; };
const ell = (c, r, warp) => (a, b) => { const d = sphDir(a, b), p = [d[0] * r[0], d[1] * r[1], d[2] * r[2]]; if (warp) warp(p, d); return add(c, p); };
/** 캡슐: A → B, 반지름 rA → rB. a = 둘레, b = 길이(양 끝 CAP 만큼은 반구). kA·kB = 단면을 앞뒤(v)로 늘이는 배율(납작한 팔). e < 1 이면 반지름이 위에서 빨리 늘어 옆선이 곧은 뿔 대신 물방울 같은 호가 된다. capA < 1 이면 A 쪽 끝이 납작하다(반구가 혹처럼 튀어나오지 않게) */
const CAP = 0.25;
const capsule = (A, B, rA, rB, kA = 1, kB = 1, e = 1, capA = 1) => {
  const ax = norm(sub(B, A)), u = norm(cross(ax, [0, 0, 1])), v = cross(ax, u);
  return (a, b) => {
    let c, r, off = 0, k = b < CAP ? 1 + (kA - 1) * b / CAP : b > 1 - CAP ? kB : kA + (kB - kA) * (b - CAP) / (1 - 2 * CAP); // A 쪽 끝은 꼭대기로 갈수록 앞뒤 늘임을 풀어 둥근 끝이 혹처럼 도드라지지 않게
    if (b < CAP) { const th = (b / CAP) * Math.PI / 2; c = A; off = -Math.cos(th) * rA * capA; r = Math.sin(th) * rA; }
    else if (b > 1 - CAP) { const th = ((1 - b) / CAP) * Math.PI / 2; c = B; off = Math.cos(th) * rB; r = Math.sin(th) * rB; }
    else { const t = (b - CAP) / (1 - 2 * CAP); c = lerp(A, B, t); r = rA + (rB - rA) * Math.pow(t, e); }
    return add(add(c, mul(ax, off)), add(mul(u, Math.cos(a * TAU) * r), mul(v, Math.sin(a * TAU) * r * k)));
  };
};
/** 귀: 뿌리 B0 → 끝 T 로 가늘어지는 뿔. 앞면(귓속)은 납작하게, 뒷면은 둥글게. bend 는 끝으로 갈수록 더해지는 휨(접힌 귀) */
const earAxis = (B0, T, bend) => (s) => add(lerp(B0, T, s), mul(bend, s * s));
/**
 * 귓속 구멍이 높이 s 에서 차지하는 둘레 cos 구간 [안쪽 끝, 바깥 끝] (+ 가 바깥쪽). 닫힌 높이에서는 두 끝이 같다.
 * 모양: 위는 달걀꼴로 모이고(참고 앞 그림의 분홍을 귀 앞면 좌표로 옮겨 잰 것), 아래는 머리 선과 나란히 기운 선으로 닫으며, 두 모양이 만나는 귀퉁이와 꼭짓점을 둥글린다.
 * rim = [반너비, 좁아지기 시작하는 높이 s, 꼭짓점 높이 s, 위쪽 둥글기, 가운데선 치우침, 아래 선의 높이 s(가운데선에서), 아래 선의 기울기(바깥쪽이 낮다), 귀퉁이 둥글림 반지름]
 */
const earSpans = new Map();
const earSpan = (s) => {
  const key = G.ear.rim.join() + "|" + s.toFixed(6); if (earSpans.has(key)) return earSpans.get(key);
  const [hw, mid, top, p, c0, cutS, cutK, rho] = G.ear.rim, t = s > mid ? (s - mid) / (top - mid) : 0, half = t >= 1 ? -1 : hw * Math.pow(1 - t * t, p);
  // 안쪽이 음수인 두 식(달걀꼴, 아래 선 위쪽)의 둥근 교집합: 큰 쪽을 고르되 두 값이 rho 안으로 가까우면 부드럽게 잇는다
  const F = (u) => { const a = Math.abs(u - c0) - half, b = 2 * (cutS - cutK * u - s), h = Math.max(rho - Math.abs(a - b), 0); return Math.max(a, b) + h * h / (4 * rho); };
  let lo = null, hi = null, best = 0, bv = 1e9; for (let k = -100; k <= 100; k++) { const u = k / 100, v = F(u); if (v < bv) { bv = v; best = u; } if (v < 0) { if (lo === null) lo = u; hi = u; } }
  const edge = (a, b) => { for (let n = 0; n < 20; n++) { const m = (a + b) / 2; if (F(m) < 0) a = m; else b = m; } return a; }; // a 안쪽, b 바깥쪽
  const r = lo === null ? [best, best] : [edge(lo, lo - 0.01), edge(hi, hi + 0.01)]; earSpans.set(key, r); return r;
};
/** 귀 둘레 a 가운데 구멍이 차지하는 구간: 앞면(a 0~0.5)의 격자 줄 EAR_HOLE[0]·[1] 이 늘 구멍 경계에 놓인다 — 구멍 가장자리가 격자를 따라 매끈하다 */
const EAR_HOLE = [0.125, 0.375];
const ear = (B0, T, w0, t0, bend, pow = 0.6, flat = 0.45, powT = pow, yaw = 0) => {
  const A = norm(sub(T, B0)), W0 = norm(cross(A, [0, 0, 1])), N0 = cross(W0, A), axis = earAxis(B0, T, bend); // N0 은 거의 정면(+Z)
  const W = add(mul(W0, Math.cos(yaw)), mul(N0, -Math.sin(yaw))), N = add(mul(N0, Math.cos(yaw)), mul(W0, Math.sin(yaw))); // yaw: 귓속(납작한 면)을 바깥쪽으로 돌린다
  const P = (a, b) => {
    const s = b * (2 - b), k = Math.pow(1 - s, pow), kt = Math.pow(1 - s, powT), [h0, h1] = EAR_HOLE, [uIn, uOut] = earSpan(s), hw = (uOut - uIn) / 2, t1 = Math.acos(uOut), t2 = Math.acos(uIn); // 끝 쪽에 격자를 촘촘히(둥근 끝)
    // 앞면의 둘레 각: 바깥 테(0 ~ t1) · 구멍(t1 ~ t2) · 안쪽 테(t2 ~ π) 를 각각 고르게 나눈다. 뒷면은 그대로
    const th = a >= 0.5 ? a * TAU : a < h0 ? a / h0 * t1 : a > h1 ? Math.PI - (0.5 - a) / (0.5 - h1) * (Math.PI - t2) : t1 + (a - h0) / (h1 - h0) * (t2 - t1), cs = Math.cos(th), sn = Math.sin(th);
    // 구멍 안: 가장자리에서 짧은 벽으로 꺾여 내려가 평평한 바닥이 된다(테보다 살짝만 낮다). 구멍이 좁아지는 곳에서는 깊이도 0 으로(닫힌 위아래에서 면이 포개지지 않는다)
    const dip = a > h0 && a < h1 ? G.ear.bowl * smooth(0, 0.2, hw) * smooth(0, 0.12, 1 - Math.abs(2 * (a - h0) / (h1 - h0) - 1)) : 0;
    return add(axis(s), add(mul(W, w0 * k * cs), mul(N, t0 * kt * sn * (sn > 0 ? flat : 1) * (1 - dip))));
  };
  P.N = N; // 귓속 조각의 법선 방향 판정에 쓴다(앞을 본다)
  return P;
};

// --- 가중치: 한 줄로 이어진 뼈(bones)와 그 사이 경계(bounds, 오름차순)에서 좌표 x 의 가중치. 경계 ±w 안은 이웃 뼈와 섞는다 ---
function chain(bones, bounds, x, w) {
  let i = 0; while (i < bounds.length && x >= bounds[i]) i++;
  const out = new Map([[bones[i], 1]]);
  for (let k = 0; k < bounds.length; k++) {
    const t = (x - bounds[k]) / w;
    if (Math.abs(t) >= 1) continue;
    const up = 0.5 + 0.5 * Math.sin(t * Math.PI / 2); // 경계 위쪽 뼈 몫
    out.clear(); out.set(bones[k], 1 - up); out.set(bones[k + 1], up);
  }
  return [...out];
}

// --- 텍스처 칸 [x, y, w, h] (px). 네 체형이 같이 쓴다 ---
const CELL = {
  head: [0, 0, 1024, 416], body: [0, 416, 448, 256], earL: [448, 416, 160, 256], earR: [608, 416, 160, 256],
  eyeL: [768, 416, 128, 128], eyeR: [896, 416, 128, 128], nose: [768, 544, 64, 64], muzzleL: [832, 544, 64, 64], muzzleR: [896, 544, 64, 64], whisker: [960, 544, 64, 64],
  armL: [0, 672, 192, 176], armR: [192, 672, 192, 176], legL: [384, 672, 192, 176], legR: [576, 672, 192, 176], tail: [768, 672, 256, 176],
  cheekL: [0, 848, 192, 176], cheekR: [192, 848, 192, 176], ruff: [384, 848, 256, 176], earInL: [640, 848, 96, 176], earInR: [736, 848, 96, 176],
};

/**
 * 기준 모양(일반형)의 치수 — 키 1.0 기준 m. 참고 그림 네 장의 실루엣에 맞춘 값이다.
 * head: 가운데(cy, cz), 반지름(rx, 위·아래 ryU·ryD, 앞·뒤 rzF·rzB), 모남(세로 단면 위 eN·아래 eND, 가로 단면 앞 eE·뒤 eEB. 1 = 타원, 작을수록 네모), cheek·tilt·plan 은 build 참고
 * ear: 뿌리(b*)·끝(t*)·너비 w·두께 t·끝 둥글기 pow·앞면 납작함 flat, eye: 머리 가운데 기준 가운데(x, y)와 보이는 반지름
 * body: bottom 은 몸 밑바닥 높이(다리 사이 틈의 꼭대기)
 * whisker: [뿌리 x, y, z, 끝 x, y, z] 세 개
 */
const G = {
  head: { cy: 0.622, cz: 0.0065, rx: 0.317, ryU: 0.245, ryD: 0.25, rzF: 0.259, rzB: 0.293, eN: 0.95, eND: 0.8288, eE: 0.75, eEB: 1, cheek: 0.0025, tilt: 0.0825, plan: 0.35, sh: 0.06, shY: 0.4, crown: 0.01 },
  ear: { bx: 0.156, by: 0.733, bz: -0.0065, tx: 0.265, ty: 0.99, tz: 0.035, w: 0.193, t: 0.214, pow: 0.5375, flat: 0.2838, powT: 0.3849, bend: [-0.0165, 0, -0.006], yaw: 0.38, rim: [0.635, 0.16, 0.7775, 0.45, -0.03, 0.1975, 0.324, 0.04], bowl: 0.5, lip: 0.12, flF: 0.1 },
  eye: { x: 0.155, y: -0.044, rx: 0.089, ry: 0.0955 },
  face: { noseY: -0.11, noseOut: 0.001, noseR: [0.03, 0.015, 0.02], muzX: 0.016, muzY: -0.137, muzOut: 0.004, muzR: [0.019, 0.018, 0.02] },
  whisker: [[0.2375, 0.52, 0.13, 0.346, 0.518, 0.037], [0.2275, 0.495, 0.1355, 0.32, 0.457, 0.05], [0.1905, 0.4805, 0.147, 0.275, 0.418, 0.073]], whiskerR: 0.014,
  body: { cy: 0.2295, cz: 0.01, rx: 0.138, ryU: 0.19, bottom: 0.14, rzF: 0.127, rzB: 0.111, eN: 1.225, eE: 1.2812, taper: -0.0875, eND: 0.5, eEL: 0.742 },
  arm: { a: [0.092, 0.362, 0.002], b: [0.171, 0.224, 0.001], rA: 0.02, rB: 0.05, kA: 2.2, kB: 1.2563, e: 0.32, capA: 0.96 },
  leg: { x: 0.073, top: 0.03, az: 0.004, bz: 0.004, rA: 0.072, rB: 0.0705, c: 0.0645, rzK: 1.0487, sq: 0.8, flare: 0.3, spread: 0.008, cIn: 0.058 },
  tail: { y: 0.054, z: -0.118, r: 0.059 },
};

/** 체형: fold 접힌 귀, fluff 장모(볼 털·가슴 털·큰 꼬리), leg 다리 길이 배율. old = 동작을 가져올 옛 체형 */
const VARIANTS = {
  korean_cheese: { old: "standard" },
  scottish_fold: { old: "foldear", fold: true },
  persian: { old: "longhair", fluff: true },
  munchkin: { old: "shortleg", leg: 0.6 },
};

/**
 * 체형 하나의 조각 목록과 뼈 자리를 만든다.
 * 조각: { name, kind(색 정하는 법), cell, nu, nv(격자), P(a,b), W(p,a,b) → [[뼈, 가중치]], inside(a,b) → 조각 안쪽 점(법선 방향 판정) }
 */
function build(v) {
  const g = G, legH = 0.13 * (v.leg || 1), dy = legH - 0.13, fat = v.fluff ? 1.1 : 1;
  const up = (p) => [p[0], p[1] + dy, p[2]]; // 다리 위 모든 것은 다리 길이만큼 함께 오르내린다
  const parts = [];
  const part = (name, kind, nu, nv, P, W, inside, cell = CELL[name]) => parts.push({ name, kind, cell, nu, nv, P, W, inside: typeof inside === "function" ? inside : () => inside });
  /** 왼쪽 조각(…L)을 만들고 거울로 오른쪽(…R)도 만든다 */
  const pair = (name, kind, nu, nv, P, W, inside, cell) => {
    const ins = typeof inside === "function" ? inside : () => inside;
    part(name + "L", kind, nu, nv, P, W, ins, cell || CELL[name + "L"]);
    part(name + "R", kind, nu, nv, (a, b) => mirror(P(a, b)), (p, a, b) => W(mirror(p), a, b).map(([n, w]) => [n.replace("Left", "Right"), w]), (a, b) => mirror(ins(a, b)), cell || CELL[name + "R"]);
  };
  const HEAD = [["mixamorig:Head", 1]], onHead = () => HEAD;

  // 머리: 위·아래, 앞·뒤 반지름이 다른 둥근 덩이. 볼이 넓고(cheek), 얼굴 앞면은 코 높이가 가장 앞·이마는 뒤로 눕고(tilt), 눈 바깥쪽은 옆으로 돌아간다(plan). 귀 뿌리 높이에서는 옆이 살짝 들어간다(sh) — 정면에서 귀 앞쪽 머리 선이 참고처럼 가파르게 내려가 귓속 아래 끝이 맞는다
  const h = g.head, hc = up([0, h.cy, h.cz]);
  const headP = (a, b) => {
    const d = sdir(a, b, b > 0.5 ? h.eN : h.eND, Math.abs(a - 0.5) < 0.25 ? h.eE : h.eEB);
    return add(hc, [d[0] * h.rx * (1 - h.cheek * d[1]) * (1 - h.sh * smooth(h.shY, h.shY + 0.18, d[1])), d[1] * (d[1] > 0 ? h.ryU : h.ryD) + h.crown * smooth(0.9, 1, d[1]), d[2] * (d[2] > 0 ? h.rzF * (1 - h.tilt * d[1]) * (1 - h.plan * d[0] * d[0]) : h.rzB)]);
  };
  part("head", "fur", 72, 44, headP, onHead, hc);
  parts[0].origin = hc; // 눈구멍 그늘을 그릴 때 머리 가운데 기준 자리를 쓴다
  /** 얼굴 앞면의 z (머리 가운데 기준 x, y 에서): 식을 거꾸로 푼다(성긴 격자에서 가까운 점 → 뉴턴법) */
  const headZ = (x, y) => {
    let a = 0.5, b = 0.5, best = 1e9;
    for (let i = 0; i <= 20; i++) for (let j = 0; j <= 20; j++) { const p = sub(headP(0.27 + i * 0.023, 0.08 + j * 0.042), hc), e = (p[0] - x) ** 2 + (p[1] - y) ** 2; if (e < best) { best = e; a = 0.27 + i * 0.023; b = 0.08 + j * 0.042; } }
    for (let it = 0; it < 8; it++) {
      const p = sub(headP(a, b), hc), E = 1e-4, pa = sub(headP(a + E, b), hc), pb = sub(headP(a, b + E), hc);
      const j00 = (pa[0] - p[0]) / E, j10 = (pa[1] - p[1]) / E, j01 = (pb[0] - p[0]) / E, j11 = (pb[1] - p[1]) / E, det = j00 * j11 - j01 * j10 || 1e-9, ex = x - p[0], ey = y - p[1];
      a += (ex * j11 - ey * j01) / det; b += (ey * j00 - ex * j10) / det;
    }
    return headP(a, b)[2] - hc[2];
  };

  // 귀: 접힌 귀는 짧고 끝이 앞·아래로 휜다
  const e = g.ear;
  const [eb, et, bend, ew, eth] = v.fold ? [up([0.165, 0.75, 0]), up([0.275, 0.905, 0.05]), [0, -0.075, 0.14], 0.15, 0.13] : [up([e.bx, e.by, e.bz]), up([e.tx, e.ty, e.tz]), e.bend, e.w, e.t];
  const earRaw = ear(eb, et, ew, eth, bend, e.pow, e.flat, e.powT, v.fold ? 0 : e.yaw), eAxis = earAxis(eb, et, bend);
  /** 덩이(P = 겉면 식, c = 가운데)의 겉면 찾기: 점 p 가 겉면에서 떨어진 높이(안쪽이면 음수)와 그 자리 법선을 내는 함수 — 다른 조각의 밑단을 겉면에 녹여 붙일 때 쓴다 */
  const surfAt = (P, c) => {
    const shell = []; // 방향마다 겉면까지 거리와 법선(성긴 격자)
    for (let i = 0; i < 64; i++) for (let j = 1; j < 48; j++) { const a = i / 64, b = j / 48, q = sub(P(a, b), c), l = Math.hypot(...q); let n = norm(cross(sub(P(a + 1e-3, b), P(a - 1e-3, b)), sub(P(a, b + 1e-3), P(a, b - 1e-3)))); if (dot(n, q) < 0) n = mul(n, -1); shell.push([q[0] / l, q[1] / l, q[2] / l, l, n, [a, b]]); }
    return (p) => {
      const q = sub(p, c), l = Math.hypot(...q) || 1e-9, u = mul(q, 1 / l); let best = -2, hit = shell[0];
      for (const sh of shell) { const d = u[0] * sh[0] + u[1] * sh[1] + u[2] * sh[2]; if (d > best) { best = d; hit = sh; } }
      // 격자 간격만큼의 방향 오차를 없앤다: 겉면 점 S(a, b) 가 방향 u 위에 오도록 (a, b) 를 세 번 다듬는다
      let [a, b] = hit[5], S = sub(P(a, b), c);
      for (let it = 0; it < 3; it++) {
        const Sa = mul(sub(sub(P(a + 1e-3, b), c), S), 1e3), Sb = mul(sub(sub(P(a, b + 1e-3), c), S), 1e3), e = sub(mul(u, Math.hypot(...S)), S);
        const aa = dot(Sa, Sa), ab = dot(Sa, Sb), bb = dot(Sb, Sb), det = aa * bb - ab * ab || 1e-12, ea = dot(Sa, e), eb = dot(Sb, e);
        a += (ea * bb - eb * ab) / det; b = Math.min(0.98, Math.max(0.02, b + (eb * aa - ea * ab) / det)); S = sub(P(a, b), c);
      }
      let n = norm(cross(sub(P(a + 1e-3, b), P(a - 1e-3, b)), sub(P(a, b + 1e-3), P(a, b - 1e-3)))); if (dot(n, S) < 0) n = mul(n, -1);
      return { up: (l - Math.hypot(...S)) * dot(n, u), n }; // 반지름 방향 차이를 법선 방향 높이로
    };
  };
  const headAt = surfAt(headP, hc);
  /** 플레어: 겉면에서 R 안쪽 높이의 살을 겉면을 따라 바깥(축 반대쪽)으로 벌려(4분원 필렛) 겉면에 접하게 한다. axis = 조각 축 위의 가까운 점 */
  const flare = (p, { up: hh, n }, axis, R) => { if (hh >= R) return p; let dir = sub(p, axis); dir = sub(dir, mul(n, dot(dir, n))); const t = R - Math.max(0, hh); return add(p, mul(norm(dir), R - Math.sqrt(Math.max(0, R * R - t * t)))); };
  // 귀 밑단 플레어: 겉면에서 FL 안쪽 높이는 귀 살을 머리 겉면을 따라 바깥으로 벌려(4분원 필렛) 겉면에 접하게 붙인다 — 이음선에 꺾인 그늘이 생기지 않는다
  const FL = 0.04, flAt = (a) => FL * (1 - (1 - (v.fold ? 1 : G.ear.flF)) * Math.max(smooth(0, 0.5, Math.sin(a * TAU)), smooth(0.2, -0.6, Math.cos(a * TAU)))); // 앞면과 안쪽(가운데선 쪽)은 작게 벌린다(flF 배): 머리 위 둥근 면이 귀 뿌리 앞을 가리고, 두 귀의 밑단이 가운데서 만나 V 골을 만들지 않게. 접힌귀는 줄이지 않는다(머리 위로 누운 귀와 머리 사이에 틈이 비친다)
  // 밑단 내리기: 귀 뿌리 둘레(b = 0)가 머리 옆·뒤에서는 겉면 위에 뜬다(머리가 둥글게 내려가서). 뜬 만큼 + 3mm 를 머리 법선 반대로 내리고, 위로 갈수록(b 0.25 까지) 덜 내린다
  const drops = new Map(), drop = (a) => { if (!drops.has(a)) { const at = headAt(earRaw(a, 0)); drops.set(a, mul(at.n, -Math.max(0, at.up + 0.003))); } return drops.get(a); };
  const earP = (a, b, k = 1) => { const p = add(earRaw(a, b), mul(drop(a), smooth(0.25, 0, b))); return k ? lerp(p, flare(p, headAt(p), eAxis(b * (2 - b)), flAt(a)), k) : p; }; // k = 플레어를 얼마나 적용할지
  pair("ear", "ear", 48, 24, earP, onHead, (a, b) => eAxis(Math.min(b * (2 - b), 0.9)));
  // 귓속: 구멍 구간만 덮는 따로 된 조각(가장자리 자리가 귀의 구멍 경계와 똑같아 틈 없이 맞물린다). 오목한 면이라 안쪽 점은 귀 뒤 멀리에 둔다(법선이 앞을 보게). 바닥은 밑단 플레어로 벌리지 않는다(벌리면 머리 겉면을 따라 번진다) — 가장자리만 귀와 같이 벌린다
  pair("earIn", "earIn", 16, 24, (a, b) => earP(EAR_HOLE[0] + a * (EAR_HOLE[1] - EAR_HOLE[0]), b, smooth(0.15, 0, 1 - Math.abs(2 * a - 1))), onHead, (a, b) => sub(eAxis(b * (2 - b)), mul(earRaw.N, 0.5)));

  // 눈: 정면에서 본 타원을 머리 겉면에 그대로 얹어(얼굴 곡면을 따라 감김) 가운데만 살짝 볼록하게. 파묻힌 느낌은 눈구멍 둘레 그늘(color)로 낸다
  const { x: ex, y: ey, rx: erx, ry: ery } = g.eye;
  const eyeP = (a, b) => { const x = ex + erx * b * Math.cos(a * TAU), y = ey + ery * b * Math.sin(a * TAU); return add(hc, [x, y, headZ(x, y) + 0.002 + 0.012 * (1 - b * b)]); }; // 가장자리도 겉면보다 2mm 위(머리 격자와 엇갈려 톱니가 생기지 않게)
  pair("eye", "eye", 32, 8, eyeP, onHead, add(hc, [ex, ey, 0]));

  // 코(아래가 좁은 분홍 삼각)와 그 아래 흰 주둥이 두 알
  const f = g.face, nc = add(hc, [0, f.noseY, headZ(0, f.noseY) + f.noseOut]);
  part("nose", "nose", 12, 8, ell(nc, f.noseR, (p, d) => { p[0] *= 0.65 + 0.35 * d[1]; }), onHead, nc);
  const mc = add(hc, [f.muzX, f.muzY, headZ(f.muzX, f.muzY) + f.muzOut]);
  pair("muzzle", "muzzle", 16, 12, ell(mc, f.muzR), onHead, mc);
  // 입: 주둥이 두 알 바로 아래. 앱이 여기에 벌릴 때만 보이는 입속(너비 2hw, 높이 D)과 혀를 붙인다 — 앱은 입속을 c 에서 1.2hw 뒤에 두므로 그만큼 앞으로 적는다
  const MOUTH_HW = 0.016, mouthY = f.muzY - f.muzR[1], face = { mouth: { c: add(hc, [0, mouthY, headZ(0, mouthY) + MOUTH_HW * 1.2 + 0.002]), hw: MOUTH_HW, D: 0.026 } };

  // 수염 3쌍: 눈 아래·뒤쪽 볼에서 옆·뒤로 뻗는 막대. 여섯 개가 같은 칸(단색)
  g.whisker.forEach((w, i) => {
    const A = up([w[0], w[1], w[2]]), B = up([w[3], w[4], w[5]]);
    pair("whisker" + i, "whisker", 8, 6, capsule(A, B, g.whiskerR, g.whiskerR), onHead, lerp(A, B, 0.5), CELL.whisker);
  });

  // 장모: 볼 털(아래·바깥으로 뾰족)과 가슴 털
  if (v.fluff) {
    const cc = up([0.25, 0.5, 0.03]);
    pair("cheek", "fur", 20, 12, ell(cc, [0.1, 0.085, 0.13], (p, d) => { const k = 1 - 0.45 * smooth(0, 1, d[0]); p[1] *= k; p[2] *= k; p[1] -= 0.035 * smooth(0, 1, d[0]); }), onHead, cc);
    const rc = up([0, 0.345, 0.075]);
    part("ruff", "fur", 24, 12, ell(rc, [0.125, 0.075, 0.075], (p, d) => { p[1] -= 0.03 * smooth(0.2, 1, d[2]) * (1 - Math.abs(d[0])); }), () => [["mixamorig:Spine2", 1]], rc);
  }

  // 몸: 아래가 조금 넓은 콩(taper). 윗부분은 머리 속에 묻힌다
  const SPINE = ["mixamorig:Hips", "mixamorig:Spine", "mixamorig:Spine1", "mixamorig:Spine2", "mixamorig:Neck"], spineY = [0.2, 0.265, 0.325, 0.385].map((y) => y + dy);
  const B = g.body, bc = up([0, B.cy, B.cz]);
  // 아래쪽은 모나게(eND): 옆·앞 벽이 곧게 내려가 몸통이 다리로 이어진다(다리 윗동은 이 벽 바로 안쪽에 맞춘다 — leg.flare). 아래쪽 가로 단면도 모나게(eEL) 해서 다리 윗동이 몸 앞으로 튀어나오지 않게
  const bodyP = (a, b) => { const eP = B.eE + (B.eEL - B.eE) * smooth(0.5, 0.2, b), d = sdir(a, b, b > 0.5 ? B.eN : B.eND, eP), dx = d, // 가로 단면 모남은 가운데 높이에서 아래로 서서히 바뀐다(갑자기 바뀌면 턱이 생긴다)
      k = 1 - B.taper * d[1]; return add(bc, [dx[0] * B.rx * fat * k, d[1] * (d[1] > 0 ? B.ryU : B.cy - B.bottom), d[2] * (d[2] > 0 ? B.rzF : B.rzB) * fat * k]); };
  part("body", "fur", 40, 24, bodyP, (p) => chain(SPINE, spineY, p[1], 0.025), bc);

  // 팔: 어깨에서 몸 옆으로 늘어뜨린 캡슐. 어깨에 핀으로 꽂은 인형 팔처럼 위팔 뼈에만 묶는다
  const aA = up(g.arm.a), aB = up(g.arm.b), aAx = norm(sub(aB, aA)), aLen = Math.hypot(...sub(aB, aA));
  const ARM = ["mixamorig:LeftArm", "mixamorig:LeftForeArm"]; // 짧은 인형 팔: 팔꿈치 하나만 넓게 섞어 굽힌다(손목 뼈는 소품·IK 자리로만 쓴다)
  const bodyAt = surfAt(bodyP, bc), armP = capsule(aA, aB, g.arm.rA, g.arm.rB, g.arm.kA, g.arm.kB, g.arm.e, g.arm.capA); // bodyAt: 다리 윗동을 몸통에 붙일 때 쓴다
  pair("arm", "limb", 24, 24, armP, (p) => chain(ARM, [0.5], dot(sub(p, aA), aAx) / aLen, 0.3), lerp(aA, aB, 0.5));

  // 다리: 짧은 기둥
  const L = g.leg, lx = L.x, lA = [lx, legH + L.top, L.az], lB = [lx, 0, L.bz];
  // 위는 반구, 옆은 곧게, 바닥은 모서리만 둥글린(c) 평평한 발바닥. 단면은 앞뒤로 rzK 배
  const legP = (a, b) => {
    let r, y; const cc = L.c + (L.cIn - L.c) * smooth(0.2, -0.6, Math.cos(a * TAU)); // 발바닥 모서리 반지름: 안쪽(가랑이 쪽)은 따로(cIn) — 참고는 안쪽 모서리가 더 각지다
    // 고리는 둥근 곳에 몰아 준다(곧은 옆면은 적게): 위 반구 0~0.25, 옆 0.25~0.4, 바닥 모서리 0.4~0.9, 발바닥 0.9~1
    if (b < 0.25) { const th = b / 0.25 * Math.PI / 2; r = L.rA * Math.sin(th); y = lA[1] + L.rA * 0.5 * Math.cos(th); } // 윗동은 납작하게(몸 속에 묻힘)
    else if (b < 0.4) { const t = (b - 0.25) / 0.15; r = L.rA + (L.rB - L.rA) * t; y = lA[1] + (cc - lA[1]) * t; }
    else if (b < 0.9) { const th = (b - 0.4) / 0.5 * Math.PI / 2; r = L.rB - cc + cc * Math.cos(th); y = cc - cc * Math.sin(th); }
    else { r = (L.rB - cc) * (1 - b) / 0.1; y = 0; }
    const t = clamp01(1 - y / lA[1]), d = L.spread * clamp01(1 - y / (0.75 * lA[1])) / 2; // A자: 가랑이(다리 높이의 3/4)부터 아래로 갈수록 안쪽 선만 바깥으로 물러난다(바깥 선은 몸통 옆선에서 곧게)
    return [lx + d + r * (1 - d / L.rB) * spow(Math.cos(a * TAU), L.sq), y, L.az + (L.bz - L.az) * t + r * L.rzK * (1 + L.flare * (1 - t)) * spow(Math.sin(a * TAU), L.sq)]; // 단면을 모나게(sq): 두 다리 앞면이 평평하게 맞닿아 가운데로 몸 밑이 들여다보이지 않는다. 위로 갈수록 앞뒤로 두꺼워(flare) 배 앞면과 턱 없이 이어진다
  };
  const LEG = ["mixamorig:LeftLeg", "mixamorig:LeftUpLeg"], legY = [legH * 0.22, legH * 0.55]; // 짧은 다리: 무릎 하나만 넓게 섞는다(발목 뼈엔 살을 묶지 않음 — 좁게 섞으면 앉을 때 사탕 포장지처럼 꼬인다)
  // 몸통 이음: 다리 윗동을 몸통 겉면에 접하게 벌리고 법선도 몸통에 맞춘다 — 몸통 벽이 턱 없이 다리로 이어진다
  const FLL = 0.03, legJoin = (a, b) => { const p = legP(a, b), q = flare(p, bodyAt(p), [lx, p[1], lerp(lA, lB, 0.5)[2]], FLL); q[0] = Math.max(q[0], p[0]); return q; }; // 안쪽(가랑이)으로는 벌리지 않는다: 두 다리 사이 틈이 메워지고 가운데선을 넘는다
  // 다리 윗동은 몸통(엉덩이 뼈)에 섞어 묶는다: 몸통 벽에 맞춰 벌려 둔 윗동이 허벅지와 함께 돌면 앉을 때 몸에서 떨어져 뒤가 비친다
  pair("leg", "limb", 28, 22, legJoin, (p) => { const ws = chain(LEG, [legY[1]], p[1], legH * 0.4), h = smooth(legH - 0.061, 1.2 * legH, p[1]); return h ? [...ws.map(([n, w]) => [n, w * (1 - h)]), ["mixamorig:Hips", h]] : ws; }, lerp(lA, lB, 0.5));

  // 꼬리: 방울(장모는 크고 길쭉). 마디 네 개에 뒤로 가며 나눠 묶어 흔들면 살짝 휜다
  const T = g.tail, ty = legH + (v.fluff ? 0.06 : T.y), tz = v.fluff ? -0.185 : T.z, tr = v.fluff ? [0.075, 0.085, 0.1] : [T.r, T.r, T.r];
  const tc = [0, ty, tz], TAILZ = [-0.1, -0.125, -0.15, -0.175];
  const TAIL = ["tail_01", "tail_02", "tail_03", "tail_04"];
  part("tail", "fur", 28, 16, ell(tc, tr, v.fluff ? (p, d) => { p[1] += 0.05 * smooth(-0.2, 1, -d[2]); } : null), (p) => chain(TAIL, TAILZ.slice(1).map((z) => -z), -p[2], 0.012), tc);

  // 뼈: [이름, 부모, 월드 자리]. 회전은 모두 0(월드 축 그대로)이고 꼬리 마디만 +Y 가 뒤(-Z)를 향한다(앱이 마디 축 기준으로 흔든다)
  // 허벅지가 도는 축(hipJ)은 다리 뿌리보다 위: 앉으면 다리 전체가 앞으로 나오고(발이 의자 앞쪽으로) 엉덩이 뒤로 살이 튀어나오지 않는다
  const hipY = legH + 0.01, hipJ = legH + 0.042 + (0.13 - legH) * 0.3, sh = up([0.05, 0.375, 0]);
  const bones = [
    ["Root", null, [0, 0, 0]], ["mixamorig:Hips", "Root", [0, hipY, 0]],
    ["mixamorig:Spine", "mixamorig:Hips", [0, spineY[0], 0]], ["mixamorig:Spine1", "mixamorig:Spine", [0, spineY[1], 0]], ["mixamorig:Spine2", "mixamorig:Spine1", [0, spineY[2], 0]],
    ["mixamorig:Neck", "mixamorig:Spine2", [0, spineY[3], 0]], ["mixamorig:Head", "mixamorig:Neck", up([0, 0.44, 0])],
  ];
  for (const [side, m] of [["Left", (p) => p], ["Right", mirror]]) {
    const n = (s) => `mixamorig:${side}${s}`;
    bones.push([n("Shoulder"), "mixamorig:Spine2", m(sh)], [n("Arm"), n("Shoulder"), m(aA)], [n("ForeArm"), n("Arm"), m(lerp(aA, aB, 0.5))], [n("Hand"), n("ForeArm"), m(lerp(aA, aB, 0.95))]);
    bones.push([n("UpLeg"), "mixamorig:Hips", m([lx, hipJ, 0])], [n("Leg"), n("UpLeg"), m([lx, legY[1], 0.002])], [n("Foot"), n("Leg"), m([lx, legY[0], 0.004])], [n("ToeBase"), n("Foot"), m([lx, 0.01, 0.045])]);
  }
  bones.push(["tail_root", "mixamorig:Hips", [0, ty, -0.08]]);
  TAIL.forEach((n, i) => bones.push([n, i ? TAIL[i - 1] : "tail_root", [0, ty, TAILZ[i]]]));
  // 귀 뿌리: 플레어 구간의 법선을 머리 법선으로 맞춰 이음선의 명암이 끊기지 않게 한다(조각은 그대로)
  const earN = (p, a) => { const { up: hh, n } = headAt(p); return [n, smooth(flAt(a), 0, hh)]; };
  for (const p of parts) if (/^ear[LR]/.test(p.name)) p.blendN = earN; // 귓속 조각은 빼 둔다: 플레어하지 않는 바닥의 법선을 머리 쪽으로 돌리면 면 방향이 뒤집힌다
  for (const p of parts) if (/^ear[LR]/.test(p.name)) p.hole = EAR_HOLE; // 구멍 구간의 면은 만들지 않는다(mesh)
  for (const p of parts) if (/^earIn/.test(p.name)) { p.joined = true; p.oneSign = [0.5, 0.35]; p.lip = v.fold ? 0.03 : G.ear.lip; } // 귀와 가장자리를 함께 써 한 덩어리로 이어진다 — 조각 수에 따로 세지 않는다
  for (const p of parts) if (/^leg/.test(p.name)) p.blendN = (q) => { const { up: hh, n } = bodyAt(q); return [n, smooth(FLL, 0, hh)]; };
  for (const p of parts) if (/^(ear|nose|muzzle|whisker|cheek)/.test(p.name)) p.inHead = true; // 머리 뼈에 같이 묶인 조각: 머리 속에 묻힌 면은 뺀다(mesh)
  return { parts, bones, face, headZ };
}

// --- 색 ---
const hex = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
const hash3 = (x, y, z) => { const s = Math.sin(x * 127.1 + y * 311.7 + z * 74.7) * 43758.5453; return s - Math.floor(s); };
/** 부드러운 3차원 값 잡음 0~1 */
function noise3(p) {
  const i = p.map(Math.floor), f = p.map((v, k) => { const t = v - i[k]; return t * t * (3 - 2 * t); });
  let r = 0;
  for (let c = 0; c < 8; c++) { const o = [c & 1, (c >> 1) & 1, (c >> 2) & 1]; r += hash3(i[0] + o[0], i[1] + o[1], i[2] + o[2]) * (o[0] ? f[0] : 1 - f[0]) * (o[1] ? f[1] : 1 - f[1]) * (o[2] ? f[2] : 1 - f[2]); }
  return r;
}
/**
 * 품종 털색. base 바탕, belly 배·주둥이 둘레, socks 손발, point 얼굴 가운데·귀·팔다리 끝·꼬리(샴), stripe 줄무늬, spots 점무늬, patches 얼룩 두 색(삼색),
 * eye 홍채. v = 무늬를 입힐 체형(BREEDS 의 file 과 같아야 한다 — catmodel.js). 체형 이름과 같은 품종은 그 glb 에 넣는다.
 */
const COATS = {
  korean_cheese: { v: "korean_cheese", base: "#f2b06a", stripe: "#e0933f", belly: "#fff7ec", socks: "#fff7ec", eye: "#5fa648" },
  scottish_fold: { v: "scottish_fold", base: "#a9adb5", stripe: "#8b9099", belly: "#ecedf0", eye: "#e0a030" },
  persian: { v: "persian", base: "#f4efe6", eye: "#e0a030" },
  munchkin: { v: "munchkin", base: "#eba55e", belly: "#fff7ec", socks: "#fff7ec", eye: "#5fa648" },
  siamese: { v: "korean_cheese", base: "#f1e6d3", point: "#5c4338", eye: "#4f8fe0" },
  russian_blue: { v: "korean_cheese", base: "#7f8c9c", eye: "#58b368" },
  bengal: { v: "korean_cheese", base: "#dc9c50", spots: "#5a3a1e", belly: "#f6e3c6", eye: "#5fa648" },
  sphynx: { v: "korean_cheese", base: "#e6bfad", eye: "#5aa6d6" },
  korean_tabby: { v: "korean_cheese", base: "#9d958a", stripe: "#4d463f", belly: "#f1ebe1", socks: "#f1ebe1", eye: "#c9a23a" },
  korean_calico: { v: "korean_cheese", base: "#fbf6ee", patches: ["#e8943e", "#3a3536"], eye: "#c9a23a" },
  korean_tuxedo: { v: "korean_cheese", base: "#35303c", belly: "#fbfaf8", socks: "#fbfaf8", eye: "#8a5cc8" },
  american_shorthair: { v: "korean_cheese", base: "#c6c9cd", stripe: "#4a4d52", belly: "#f3f3f3", eye: "#c9a23a" },
  boss: { v: "korean_cheese", base: "#9aa3b2", belly: "#eef0f4", socks: "#eef0f4", eye: "#8a5cc8" },
  maine_coon: { v: "persian", base: "#8f6e4c", stripe: "#4a3526", belly: "#dcc8a8", eye: "#c9a23a" },
  ragdoll: { v: "persian", base: "#f5eee2", point: "#8c7668", belly: "#ffffff", socks: "#ffffff", eye: "#4f8fe0" },
  norwegian_forest: { v: "persian", base: "#9c7d5a", stripe: "#54402c", belly: "#f5eee2", socks: "#f5eee2", eye: "#5fa648" },
  turkish_angora: { v: "persian", base: "#fbf8f2", eye: "#5aa6d6" },
};
const REF = { base: "#35303c", eye: "#9a6fd0" }; // 참고 그림 색(--ref)
const mix = (a, b, t) => a.map((v, i) => v + (b[i] - v) * t);
const MUZZLE_DIR = norm([0, -0.45, 0.89]), FACE_DIR = norm([0, -0.2, 1]);

/** 털 조각의 한 점 색(펠트 얼룩 전). name 조각 이름(좌우 글자 뺌), d 타원체 방향(머리·몸·꼬리·볼·가슴), a 둘레, s 길이 방향(팔다리·귀: 0 뿌리 → 1 끝) */
function fur(C, name, d, a, s) {
  const limb = name === "arm" || name === "leg", q = limb || name === "ear" ? [Math.cos(a * TAU) * 1.2, Math.sin(a * TAU) * 1.2, s * 3] : d; // 잡음 넣을 자리
  let c = hex(C.base);
  if (C.patches) { const n = noise3(mul(add(q, [name.length * 3.7, 1.3, 0.7]), 1.9)); c = n > 0.56 ? hex(C.patches[0]) : n < 0.42 ? hex(C.patches[1]) : c; }
  if (C.stripe) {
    // 머리: 정수리를 앞뒤로 넘는 줄 + 볼 옆 가로줄, 몸·꼬리: 가로 띠(배 쪽은 빼고), 팔다리: 고리
    const m = name === "head" ? Math.max(smooth(0.3, 0.6, Math.sin(d[0] * 24)) * smooth(0.45, 0.65, d[1]), smooth(0.4, 0.7, Math.sin(d[1] * 20)) * smooth(0.72, 0.86, Math.abs(d[0])) * smooth(0.5, 0.1, d[2]))
      : name === "body" ? smooth(0.3, 0.6, Math.sin(d[1] * 13 + 1)) * smooth(0.35, 0.05, d[2])
      : name === "tail" ? smooth(0.2, 0.5, Math.sin(d[2] * 11))
      : limb ? smooth(0.3, 0.6, Math.sin(s * 21)) * smooth(0.9, 0.75, s) : 0;
    c = mix(c, hex(C.stripe), m * 0.8);
  }
  if (C.spots && name !== "ear") c = mix(c, hex(C.spots), smooth(0.62, 0.68, noise3(mul(add(q, [name.length, 0, 0]), limb ? 2.6 : 7))) * (name === "body" ? smooth(0.5, 0.2, d[2]) : name === "head" ? smooth(0.2, 0.5, d[1]) : 1));
  if (C.point) c = mix(c, hex(C.point), name === "head" ? smooth(0.6, 0.86, dot(d, FACE_DIR)) : name === "ear" || name === "tail" ? 1 : limb ? smooth(0.3, 0.7, s) : 0);
  if (C.belly) c = mix(c, hex(C.belly), name === "body" ? smooth(0.15, 0.45, d[2]) * smooth(0.85, 0.55, Math.abs(d[0])) : name === "head" ? smooth(0.88, 0.94, dot(d, MUZZLE_DIR)) : name === "ruff" ? 1 : 0);
  if (C.socks && limb) c = mix(c, hex(C.socks), smooth(0.62, 0.7, s));
  return c;
}
/** 눈 칸의 한 점 색: ex·ey = 눈 가운데 기준 자리(-1~1, +ex 바깥쪽, +ey 위). 흰자 초승달(바깥·아래) → 홍채 → 큰 동공 → 반짝임(안쪽 위). 눈꺼풀 선은 눈알 밖이라 머리 쪽(color)에서 그린다 */
// 자리·크기는 참고 앞모습에서 경계에 원을 맞춰 잰 값(눈 반지름 = 1): 홍채 1.03 @ 안쪽 0.22·위 0.09, 동공 0.89 @ 0.24·0.14, 반짝임 0.25 @ 0.42·0.53
const pupilAt = (ex, ey) => Math.hypot(ex + 0.27, ey - 0.14) / 0.89, glintAt = (ex, ey) => Math.hypot(ex + 0.47, ey - 0.5);
function eyeColor(C, ex, ey) {
  const r = Math.hypot(ex, ey), iris = hex(C.eye), iy = ey - 0.09, ir = Math.hypot(ex + 0.22, iy);
  let c = [252, 250, 252];
  c = mix(c, mix(mul(iris, 0.87), mul(iris, 0.98), smooth(-0.7, 0.7, iy)), smooth(1.05, 1.01, ir)); // 홍채: 조명 아래에서 참고 값(아래 152,113,195 / 위 159,126,203)이 나오게 아래를 더 낮춘다
  c = mix(c, [255, 255, 255], 0.06 * smooth(0.9, 0.96, ir) * smooth(1.03, 0.98, ir) * smooth(-0.3, -0.7, iy)); // 홍채 아래쪽 밝은 띠: 좁고 은은하게
  c = mix(c, mix([38, 26, 52], [18, 13, 22], smooth(-0.7, 0.1, ey)), smooth(1, 0.96, pupilAt(ex, ey))); // 동공: 아래로 갈수록 보랏빛이 돈다
  c = mul(c, 1 - 0.3 * smooth(0.25, 1, ey) * smooth(0.45, 1, r)); // 윗눈두덩이 덮는 그늘(움푹한 깊이감)
  return mix(c, [255, 255, 255], smooth(0.27, 0.23, glintAt(ex, ey)));
}
/** 조각의 (a, b) 자리 색 0~255 */
function color(C, part, a, b) {
  const name = part.name.replace(/[LR]$|\d+[LR]$/, "");
  if (part.kind === "eye") return eyeColor(C, b * Math.cos(a * TAU), b * Math.sin(a * TAU));
  if (part.kind === "nose") return hex("#f39ab0");
  if (part.kind === "muzzle") return hex("#fdfbf8");
  if (part.kind === "whisker") return hex("#8a5a34");
  if (part.kind === "ear") return fur(C, "ear", null, a, b);
  if (part.kind === "earIn") return mix(mul(fur(C, "ear", null, 0.25, b), 0.8), hex("#f6a9bc"), smooth(part.lip * 0.6, part.lip, 1 - Math.abs(2 * a - 1))); // 가장자리의 짧은 벽(lip)은 그늘진 털색, 바닥은 분홍. 접힌귀는 벽이 밑단에서 넓게 늘어나 띠로 보여 가늘게 둔다
  const d = part.kind === "limb" ? null : sphDir(a, b); let c = fur(C, name, d, a, b);
  // 그려 넣는 그늘(앱 조명은 고르게 밝아 조각 사이 그늘이 안 생긴다): 턱 밑, 머리에 가린 어깨, 팔에 가린 옆구리, 팔 안쪽, 다리 안쪽·윗동
  if (name === "head") c = mul(c, 1 - 0.34 * smooth(-0.3, -0.95, d[1]));
  if (name === "body") c = mul(c, (1 - 0.3 * smooth(0.5, 0.95, d[1])) * (1 - 0.22 * smooth(0.55, 0.95, Math.abs(d[0])) * smooth(-0.6, 0, d[1])));
  if (part.kind === "limb") { const p = part.P(a, b), x = Math.abs(p[0]); c = mul(c, name === "arm" ? 1 - 0.3 * smooth(0.16, 0.09, x) : 1 - 0.3 * smooth(0.035, 0.005, x)); }
  if (name !== "head" || d[2] <= 0) return c;
  // 눈구멍 둘레 그늘: 눈 가장자리 바로 밖을 어둡게(위쪽일수록 진하게) — 눈이 얼굴에 파묻혀 보인다
  const p = sub(part.P(a, b), part.origin), u = (Math.abs(p[0]) - G.eye.x) / G.eye.rx, v = (p[1] - G.eye.y) / G.eye.ry, q = Math.hypot(u, v);
  c = mul(c, 1 - 0.3 * smooth(1.3, 1, q) * (0.4 + 0.6 * smooth(-0.6, 0.6, v)));
  // 눈꺼풀 선: 눈알 바로 밖의 어두운 띠. 굵기는 참고 앞모습에서 각도별로 잰 값(눈 반지름 단위) — 바깥 위가 가장 굵고(0.19) 안쪽으로 가늘어지며, 바깥 아래는 가는 테(0.04)만 남는다
  const th = Math.atan2(v, u), lid = 0.04 * smooth(-1.5, -0.7, th) * smooth(2.6, 2.2, th) + 0.15 * smooth(0.1, 0.6, th) * smooth(2.4, 1.3, th);
  return mix(c, [8, 6, 10], smooth(1.02 + lid, 0.99 + lid, q) * smooth(0, 0.02, lid));
}
/** 텍스처 한 장(RGB) — 칸마다 픽셀의 (a, b) 를 구해 색을 정하고, 털 조각엔 펠트 느낌의 잔 얼룩을 더한다 */
async function paint(C, parts) {
  const px = Buffer.alloc(TEX * TEX * 3);
  for (let i = 0; i < px.length; i += 3) px.set(hex(C.base), i);
  for (const part of parts) {
    const [x0, y0, w, h] = part.cell, felt = part.kind === "fur" || part.kind === "limb" || part.kind === "ear";
    for (let y = y0; y < y0 + h; y++) for (let x = x0; x < x0 + w; x++) {
      const a = clamp01((x + 0.5 - x0 - PAD) / (w - 2 * PAD)), b = 1 - clamp01((y + 0.5 - y0 - PAD) / (h - 2 * PAD));
      let c = color(C, part, a, b);
      if (felt) c = mul(c, 1 + (noise3([x / 2.5, y / 2.5, 0]) - 0.5) * 0.12 + (hash3(x, y, 1) - 0.5) * 0.07);
      px.set(c.map((v) => Math.max(0, Math.min(255, Math.round(v)))), (y * TEX + x) * 3);
    }
  }
  return sharp(px, { raw: { width: TEX, height: TEX, channels: 3 } }).webp({ quality: 92 }).toBuffer();
}

// --- glb ---
/** 조각들을 한 메시로: 격자 정점(자리·법선·UV·가중치)과 삼각형. 법선은 식의 기울기에서, 방향은 조각 안쪽 점 반대로 */
function mesh(parts, boneIndex) {
  const pos = [], nor = [], uv = [], jnt = [], wgt = [], idx = [];
  const V0 = (k) => pos.slice(k * 3, k * 3 + 3); let headCount = 0;
  let open = 0; // 닫히지 않은 조각 수(눈 가장자리, 머리 속에서 면을 뺀 조각 — 귀는 구멍 테와 귓속이 각각 세어진다) — 검사 스크립트가 의도한 것으로 센다
  const E = 1e-3;
  for (const part of parts) {
    const { nu, nv, P, cell: [x0, y0, w, h] } = part, base = pos.length / 3;
    let cut = part.kind === "eye";
    const headTris = part.inHead ? idx.slice(0, headCount) : null, memo = new Map();
    /** 정점 k 가 머리(첫 조각, 닫힌 면) 안인가: +x 광선이 머리 면을 홀수 번 지나면 안 */
    const buried = (k) => {
      if (memo.has(k)) return memo.get(k);
      const p = V0(k); p[0] = Math.abs(p[0]); let n = 0; // 좌우 조각이 같은 판정을 받게 +x 쪽에서 잰다
      for (let t = 0; t < headTris.length; t += 3) {
        const a = V0(headTris[t]), b = V0(headTris[t + 1]), c = V0(headTris[t + 2]);
        if ((a[1] > p[1]) === (b[1] > p[1]) && (b[1] > p[1]) === (c[1] > p[1])) continue;
        const e1 = sub(b, a), e2 = sub(c, a), h = [0, -e2[2], e2[1]], det = dot(e1, h); if (Math.abs(det) < 1e-12) continue;
        const q0 = sub(p, a), u = dot(q0, h) / det; if (u < 0 || u > 1) continue;
        const q = cross(q0, e1), w2 = q[0] / det; if (w2 < 0 || u + w2 > 1) continue;
        if (dot(e2, q) / det > 0) n++;
      }
      memo.set(k, n % 2 === 1); return n % 2 === 1;
    };
    // 한 점으로 모인 줄(귓속 꼭짓점 위)은 둘레 기울기가 0 이라 법선을 못 낸다 → 조금 아래 줄의 법선을 쓴다
    const rawN = (a, bb) => { const c = cross(sub(P(a + E, bb), P(a - E, bb)), sub(P(a, bb + E), P(a, bb - E))); return Math.hypot(...c) > 1e-14 || bb < 0.1 ? norm(c) : rawN(a, bb - 0.04); };
    const out = (n, a, bb) => dot(n, sub(P(a, bb), part.inside(a, bb)));
    // 오목하고 휘는 조각(귓속): 안쪽 점 판정이 자리에 따라 뒤집힌다 → 믿을 수 있는 한 곳(oneSign)에서 정한 방향을 조각 전체에 쓴다
    const flip = part.oneSign ? out(rawN(...part.oneSign), ...part.oneSign) : 0;
    for (let j = 0; j <= nv; j++) for (let i = 0; i <= nu; i++) {
      const a = i / nu, b = j / nv, p = P(a, b), bb = Math.min(1 - 0.02, Math.max(0.02, b)); // 극점에선 둘레 기울기가 0 이라 조금 안쪽에서 잰다
      let n = rawN(part.oneSign ? Math.min(1 - E, Math.max(E, a)) : a, bb); // 귓속 조각의 가장자리는 조각 안쪽에서만 잰다(밖은 귀 앞면이라 벽 법선이 틀어진다)
      if ((flip || out(n, a, bb)) < 0) n = mul(n, -1);
      if (part.blendN) { const [n2, w] = part.blendN(p, a); n = norm(lerp(n, n2, w)); }
      pos.push(...p); nor.push(...n);
      uv.push((x0 + PAD + a * (w - 2 * PAD)) / TEX, (y0 + PAD + (1 - b) * (h - 2 * PAD)) / TEX);
      const ws = part.W(p, a, b).sort((u, v) => v[1] - u[1]).slice(0, 4), sum = ws.reduce((s, x) => s + x[1], 0);
      for (let k = 0; k < 4; k++) { jnt.push(ws[k] ? boneIndex.get(ws[k][0]) : 0); wgt.push(ws[k] ? ws[k][1] / sum : 0); }
    }
    const at = (i, j) => base + j * (nu + 1) + i, V = (k) => pos.slice(k * 3, k * 3 + 3);
    for (let j = 0; j < nv; j++) for (let i = 0; i < nu; i++) {
      if (part.hole && i / nu > part.hole[0] - 1e-9 && (i + 1) / nu < part.hole[1] + 1e-9) continue; // 귀 앞면의 구멍
      // 네모를 가르는 대각선을 가운데(a 0.5) 좌우에서 거울로 — 가운데 조각(머리·코·몸)의 삼각형이 좌우 대칭이 된다
      for (const t of i < nu / 2 ? [[at(i, j), at(i + 1, j), at(i + 1, j + 1)], [at(i, j), at(i + 1, j + 1), at(i, j + 1)]] : [[at(i, j), at(i + 1, j), at(i, j + 1)], [at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]]) {
        const fn = cross(sub(V(t[1]), V(t[0])), sub(V(t[2]), V(t[0])));
        const near = (i, j) => Math.hypot(...sub(V(i), V(j))) < 2e-5;
        if (Math.hypot(...fn) < 1e-12 || near(t[0], t[1]) || near(t[1], t[2]) || near(t[0], t[2])) continue; // 극점·모서리의 넓이 0 삼각형
        if (headTris && t.every(buried)) { cut = true; continue; } // 머리 속에 묻혀 밖에서 안 보이는 면
        const vn = add(add(nor.slice(t[0] * 3, t[0] * 3 + 3), nor.slice(t[1] * 3, t[1] * 3 + 3)), nor.slice(t[2] * 3, t[2] * 3 + 3));
        idx.push(...((flip ? flip < 0 : dot(fn, vn) < 0) ? [t[0], t[2], t[1]] : t)); // 앞면이 바깥을 보게. 방향을 한 곳에서 정한 조각(oneSign)은 격자 순서대로 — 구멍의 짧은 벽은 정점 법선이 면과 거의 직각이라 법선으로 고르면 뒤집힌다
      }
    }
    if (cut) open++;
    if (part.name === "head") headCount = idx.length;
  }
  // 어느 면도 쓰지 않는 정점(극점의 남는 한 개, 뺀 면의 정점)은 버린다
  const map = new Int32Array(pos.length / 3).fill(-1), keep = [];
  for (const k of idx) if (map[k] < 0) { map[k] = keep.length; keep.push(k); }
  const pick = (arr, n) => keep.flatMap((k) => arr.slice(k * n, k * n + n));
  assert(keep.length < 65536, "정점이 16비트 번호를 넘는다");
  return { pos: pick(pos, 3), nor: pick(nor, 3), uv: pick(uv, 2), jnt: pick(jnt, 4), wgt: pick(wgt, 4), idx: idx.map((k) => map[k]), open };
}

// 거칠기 그림(G 채널, UV 는 털 텍스처와 같음): 눈 칸만 조금 매끈하게 → 재질 하나로 눈에만 옅은 빛 반사가 생긴다(더 매끈하면 주변이 비쳐 동공이 뿌옇게 뜬다)(재질·셰이더 추가 없음)
const RW = TEX / 2, rough = Buffer.alloc(RW * RW * 3, 255);
for (let i = 0; i < rough.length; i += 3) { rough[i] = 0; rough[i + 2] = 0; } // G = 거칠기 1, B = 금속성 0
// 눈 칸: 조금 매끈하게. 동공(반짝임 뺀 곳)은 금속성 1 — 바탕색이 거의 검정인 금속은 확산도 반사도 없어 깊은 검정으로 남는다(비금속이면 조명 반사가 얹혀 회색으로 뜬다)
for (const k of ["eyeL", "eyeR"]) {
  const [x0, y0, w, h] = CELL[k];
  for (let y = y0 / 2; y < (y0 + h) / 2; y++) for (let x = x0 / 2; x < (x0 + w) / 2; x++) {
    const a = clamp01((x * 2 + 1 - x0 - PAD) / (w - 2 * PAD)), b = 1 - clamp01((y * 2 + 1 - y0 - PAD) / (h - 2 * PAD)), ex = b * Math.cos(a * TAU), ey = b * Math.sin(a * TAU);
    rough.set([0, 215, pupilAt(ex, ey) < 0.96 && glintAt(ex, ey) > 0.29 ? 200 : 0], (y * RW + x) * 3);
  }
}
const ROUGH = await sharp(rough, { raw: { width: RW, height: RW, channels: 3 } }).webp({ lossless: true }).toBuffer();

const TAIL_Q = [-Math.SQRT1_2, 0, 0, Math.SQRT1_2]; // X 축 -90°: 마디의 +Y 가 뒤(-Z), +Z 가 위
/** 체형 glb 문서(동작 없음) */
function document(v, tex) {
  const { parts, bones, face } = build(v), doc = new Document(), buf = doc.createBuffer();
  doc.createExtension(EXTTextureWebP).setRequired(true);
  const world = new Map(), nodes = new Map(), isTail = (n) => /^tail_0/.test(n);
  for (const [name, parent, p] of bones) {
    const n = doc.createNode(name); nodes.set(name, n); world.set(name, p);
    if (!parent) continue;
    nodes.get(parent).addChild(n);
    const d = sub(p, world.get(parent));
    if (isTail(name)) n.setRotation(isTail(parent) ? [0, 0, 0, 1] : TAIL_Q).setTranslation(isTail(parent) ? [d[0], -d[2], d[1]] : d); // 마디 축 기준: 뒤로 간 만큼이 +Y
    else n.setTranslation(d);
  }
  const ibm = [];
  for (const [name, , p] of bones) ibm.push(...(isTail(name) ? [1, 0, 0, 0, 0, 0, 1, 0, 0, -1, 0, 0, -p[0], p[2], -p[1], 1] : [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, -p[0], -p[1], -p[2], 1]));
  const skin = doc.createSkin("cat").setInverseBindMatrices(doc.createAccessor("ibm").setType("MAT4").setArray(new Float32Array(ibm)).setBuffer(buf));
  for (const [name] of bones) skin.addJoint(nodes.get(name));
  skin.setSkeleton(nodes.get("Root"));
  const m = mesh(parts, new Map(bones.map(([n], i) => [n, i])));
  const acc = (type, arr) => doc.createAccessor().setType(type).setArray(arr).setBuffer(buf);
  const mat = doc.createMaterial("cat_v2").setRoughnessFactor(1).setMetallicFactor(1).setMetallicRoughnessTexture(doc.createTexture("rough").setImage(ROUGH).setMimeType("image/webp")).setBaseColorTexture(doc.createTexture("coat").setImage(tex).setMimeType("image/webp"));
  const prim = doc.createPrimitive().setMaterial(mat).setIndices(acc("SCALAR", new Uint16Array(m.idx)))
    .setAttribute("POSITION", acc("VEC3", new Float32Array(m.pos))).setAttribute("NORMAL", acc("VEC3", new Float32Array(m.nor))).setAttribute("TEXCOORD_0", acc("VEC2", new Float32Array(m.uv)))
    .setAttribute("JOINTS_0", acc("VEC4", new Uint8Array(m.jnt))).setAttribute("WEIGHTS_0", acc("VEC4", new Float32Array(m.wgt)));
  const body = doc.createNode("cat_v2").setMesh(doc.createMesh("cat_v2").addPrimitive(prim)).setSkin(skin).setExtras({ meowFace: face, meowMesh: { parts: parts.filter((p) => !p.joined).length, open: m.open } });
  doc.createScene("Scene").addChild(doc.createNode("Armature").addChild(body).addChild(nodes.get("Root")));
  let top = -Infinity, bottom = Infinity;
  for (let i = 1; i < m.pos.length; i += 3) { top = Math.max(top, m.pos[i]); bottom = Math.min(bottom, m.pos[i]); }
  assert(Math.abs(bottom) < 1e-6 && top > 0.8 && top <= 1.001, `키가 약속(발바닥 0, 머리끝 1 이하)과 다르다: ${bottom} ~ ${top}`);
  return { doc, parts, verts: m.pos.length / 3, tris: m.idx.length / 3 };
}

/**
 * 옛 고양이 동작 15개를 이 뼈대로 옮긴다(ai-cat-anims.mjs 에서 팔 벌리기 단계만 뺀 것 — 인형 팔은 몸 옆에 붙어 늘어진 것이 맞다).
 * 옮기기 → 서기·걷기의 허리·목 굽힘 줄이기 → 서 있을 때 두 발 붙이기
 */
function anims(file, old) {
  const run = (s, ...a) => execFileSync(process.execPath, [path.join(here, s), ...a], { stdio: "inherit" }), OLD = path.join(OUT, "..");
  run("retarget-old-anims.mjs", file, path.join(OLD, `cat_${old}.glb`), file, "--replace");
  run("retarget-old-anims.mjs", file, path.join(OLD, `anims_${old}.glb`), file, "skate,roll", "--replace");
  run("tune-ai-anims.mjs", file, file, "0.3", "idle,walk,carry,hold,raise_hand");
  run("calm-ai-stand.mjs", file, file, "idle,hold,raise_hand,walk");
}
/**
 * 옮긴 동작의 팔·다리를 큰 머리·짧은 팔다리에 맞게 손본다(동작 파일의 키를 고쳐 쓴다).
 * - 앞발 들고 앉기(sit_up): 팔이 머리 속으로 파고든다 → 팔만 앉기(sit) 첫 자세로.
 * - 마시기·그루밍: 손이 입에 닿게, 손들기: 손이 머리 옆 바깥에 오게 — 손이 올라간 만큼(w) 팔을 그쪽으로 보내고 모자라면 만화처럼 늘인다(최대 1.6배, 입까지는 2배). 마시기에서 손이 거의 안 올라가는 체형은 그루밍처럼 왼손을 입에 댄다.
 * - 손들기·네 발 걷기: 손목·아래팔이 머리 속(머리 덩이 + 손 두께)에 들어가는 키는 머리 밖으로 밀어낸다.
 * - 다리: 의자에 앉는 동작은 앉는 높이를 체형과 무관하게 맞추고, 허벅지가 앞을 보는 키는 무릎을 편다.
 * - 모든 동작: 손목·팔 가운데·팔꿈치가 쉬는 자세보다 몸통 속으로 깊이 들어가는 키는 몸통 밖으로 밀어낸다 — 옛 동작은 팔을 곧게 내리거나 배 앞으로 모으는데, 이 체형은 몸이 통통하고 어깨가 몸 옆면 안쪽이라 그대로 두면 팔이 몸통 속에 숨는다.
 * 늘이기는 아래팔·손목 뼈의 자리(이동)를 길이 방향으로 옮기는 것이라 굵기는 그대로다. 동작을 바꿀 때 길이가 남지 않게 모든 동작에 두 뼈의 이동 채널을 둔다.
 */
const SEAT = 0.08, LEG_UNDER = 0.092; // 앉았을 때 다리 밑면 높이(m), 엉덩이 관절에서 뻗은 다리 밑면까지(m, check-cat-poses 의 앉은 동작 "바닥" 으로 확인)
async function fitArms(file, v) {
  const doc = await io.read(file), R = doc.getRoot(), buf = R.listBuffers()[0], node = (n) => R.listNodes().find((x) => x.getName() === n);
  const find = (n) => R.listAnimations().find((a) => a.getName() === n), sit = find("sit");
  for (const ch of find("sit_up").listChannels()) {
    const nd = ch.getTargetNode(), src = /(Arm|ForeArm)$/.test(nd.getName()) && sit.listChannels().find((c) => c.getTargetNode() === nd && c.getTargetPath() === ch.getTargetPath());
    if (!src) continue;
    const out = ch.getSampler().getOutput(), arr = out.getArray(), first = src.getSampler().getOutput().getArray().slice(0, 4);
    for (let i = 0; i < arr.length; i++) arr[i] = first[i % 4];
    out.setArray(arr);
  }
  const qmul = (a, b) => [a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1], a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0], a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3], a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2]];
  const qinv = (q) => [-q[0], -q[1], -q[2], q[3]], qrot = (q, v) => qmul(qmul(q, [...v, 0]), qinv(q)).slice(0, 3);
  const fromTo = (a, b) => { const c = cross(a, b), q = [c[0], c[1], c[2], 1 + dot(a, b)], l = Math.hypot(...q) || 1; return q.map((x) => x / l); };
  const slerp = (a, b, t) => { let d = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]; const bb = d < 0 ? b.map((x) => -x) : b; d = Math.abs(d); if (d > 0.9995) return a.map((x, i) => x + (bb[i] - x) * t); const th = Math.acos(d), sn = Math.sin(th); return a.map((x, i) => (x * Math.sin((1 - t) * th) + bb[i] * Math.sin(t * th)) / sn); };
  const head = node("mixamorig:Head"), body = R.listNodes().find((n) => n.getMesh()), mouth = body.getExtras().meowFace.mouth.c;
  const restPos = (n) => { let p = [0, 0, 0]; for (let x = n; x; x = x.getParentNode()) p = add(p, x.getTranslation()); return p; }; // 쉬는 자세는 팔·머리 뼈 축이 월드와 같다
  const headRest = restPos(head), h = G.head, hc = [0, h.cy - 0.44, h.cz], M = 0.06; // 머리 덩이 가운데(머리 뼈 기준), M = 손 두께
  const outOfHead = (p) => { const q = sub(p, hc), r = [h.rx + M, (q[1] > 0 ? h.ryU : h.ryD) + M, (q[2] > 0 ? h.rzF : h.rzB) + M], d = Math.hypot(q[0] / r[0], q[1] / r[1], q[2] / r[2]); return d >= 1 ? p : add(hc, mul(q, 1 / d)); };
  // 몸통 덩이(가슴 뼈 기준 타원체). bodyD = 가운데 0, 겉면 1
  const spine = node("mixamorig:Spine1"), B = G.body, fat = v.fluff ? 1.1 : 1, bc = [0, B.cy + 0.13 * ((v.leg || 1) - 1), B.cz], bcL = sub(bc, restPos(spine));
  const bodyD = (q) => Math.hypot(q[0] / (B.rx * fat), q[1] / (q[1] > 0 ? B.ryU : B.cy - B.bottom), q[2] / ((q[2] > 0 ? B.rzF : B.rzB) * fat));
  for (const anim of R.listAnimations()) {
    const name = anim.getName(), chans = anim.listChannels(), input = chans[0].getSampler().getInput(), n = input.getCount(); // 옮긴 동작은 채널이 모두 같은 시각 배열을 쓴다
    const rot = new Map(), tra = new Map();
    for (const c of chans) (c.getTargetPath() === "rotation" ? rot : tra).set(c.getTargetNode(), c.getSampler().getOutput());
    const world = (nd, k) => { const p = nd.getParentNode(), t = tra.has(nd) ? Array.from(tra.get(nd).getArray().slice(k * 3, k * 3 + 3)) : nd.getTranslation(), q = rot.has(nd) ? Array.from(rot.get(nd).getArray().slice(k * 4, k * 4 + 4)) : nd.getRotation(); if (!p) return { p: t, q }; const w = world(p, k); return { p: add(w.p, qrot(w.q, t)), q: qmul(w.q, q) }; };
    if (/^(sit|sit_type|sit_talk|drink)$/.test(name)) { // 의자에 앉는 동작: 앞으로 뻗은 다리 밑면이 원점 위 SEAT 에 오게 엉덩이 높이를 맞춘다 — 체형(다리 길이)이 달라도 앱은 좌판에서 같은 값(catmodel.js BODIES.ai.sitDrop)만큼 내린다
      const hips = node("mixamorig:Hips"), o = tra.get(hips), a = o.getArray(), d = SEAT - (world(node("mixamorig:LeftUpLeg"), 0).p[1] - LEG_UNDER);
      for (let k = 0; k < n; k++) a[k * 3 + 1] += d;
      o.setArray(a);
    }
    for (const side of ["Left", "Right"]) { // 앉은 다리: 허벅지가 앞을 볼수록 무릎을 편다 — 짧고 굵은 다리는 무릎을 접으면 구겨지고 발이 엉덩이 밑에 남는다. 펴면 발이 앞으로 나온다
      const uR = rot.get(node(`mixamorig:${side}UpLeg`)).getArray(), kO = rot.get(node(`mixamorig:${side}Leg`)), kR = kO.getArray();
      for (let k = 0; k < n; k++) kR.set(slerp(Array.from(kR.slice(k * 4, k * 4 + 4)), [0, 0, 0, 1], smooth(0.5, 0.9, qrot(Array.from(uR.slice(k * 4, k * 4 + 4)), [0, -1, 0])[2])), k * 4);
      kO.setArray(kR);
    }
    for (const [side, sx] of [["Left", 1], ["Right", -1]]) {
      const arm = node(`mixamorig:${side}Arm`), fore = node(`mixamorig:${side}ForeArm`), hand = node(`mixamorig:${side}Hand`);
      const tF = fore.getTranslation(), tH = hand.getTranslation(), len = Math.hypot(...tF) + Math.hypot(...tH), restDir = norm(tF);
      const aR = rot.get(arm).getArray(), fR = rot.get(fore).getArray(), outF = new Float32Array(n * 3), outH = new Float32Array(n * 3);
      const frames = []; for (let k = 0; k < n; k++) frames.push({ S: world(arm, k), Wp: world(hand, k).p, H: world(head, k), P: world(arm.getParentNode(), k), B: world(spine, k) });
      const rS = restPos(arm), rW = restPos(hand), dW = bodyD(sub(rW, bc)) * fat, dM = bodyD(sub(lerp(rS, rW, 0.6), bc)) * fat; // 쉬는 자세의 손목·팔 가운데 깊이. 통통한 몸(장모)은 쉬는 자세부터 팔이 더 묻혀 있어 일반형만큼 나오게 한다
      const up = frames.map((f) => f.Wp[1] - f.S.p[1]), lo = Math.min(...up), hi = Math.max(...up);
      const target = name === "drink" || name === "groom" ? add(sub(mouth, headRest), [sx * 0.035, -0.035, 0.035]) : name === "raise_hand" ? [sx * 0.35, -0.03, 0.03] : null; // 머리 뼈 기준
      // w = 손을 목표로 보내는 정도. 그루밍은 손이 거의 안 움직인다(고개를 숙여 핥음) → 왼손을 입에 대고 있게
      frames.forEach((f, k) => {
        let D = f.Wp, toFace = 0; // toFace = 손을 입·머리 옆으로 보내는 정도
        if (target) { const w = toFace = name === "groom" || (name === "drink" && hi - lo < 0.04) ? +(sx > 0) : hi - lo < 0.02 ? 0 : smooth(lo + 0.25 * (hi - lo), lo + 0.8 * (hi - lo), up[k]); D = lerp(f.Wp, add(f.H.p, qrot(f.H.q, target)), w); }
        const bend = (name === "drink" || name === "groom") && toFace > 0; // 입에 대지 않는 쪽 팔은 다른 동작처럼 다룬다
        const outB = (p, dmin) => { // 높이는 두고 옆·앞으로 민다(가운데에서 곧게 밀면 위로 올라가 머리에 박힌다)
          const q = sub(qrot(qinv(f.B.q), sub(p, f.B.p)), bcL), d = bodyD(q); if (d >= dmin) return p;
          const h = dmin * dmin - bodyD([0, q[1], 0]) ** 2, dxz = bodyD([q[0], 0, q[2]]), k = h > 0 && dxz > 1e-6 ? Math.sqrt(h) / dxz : 0;
          return add(f.B.p, qrot(f.B.q, add(bcL, k ? [q[0] * k, q[1], q[2] * k] : mul(q, dmin / (d || 1e-9)))));
        };
        if (!bend) for (let i = 0; i < 3; i++) { // 손목, 그다음 팔 가운데가 묻힌 만큼 손목을 더 민다. 팔 길이는 그대로
          const l = Math.hypot(...sub(D, f.S.p)) || 1e-9; D = outB(D, dW);
          const mid = lerp(f.S.p, D, 0.6); D = add(D, mul(sub(outB(mid, dM), mid), 1.7));
          D = add(f.S.p, mul(norm(sub(D, f.S.p)), l));
        }
        if (!/^(drink|groom|sleep|roll)$/.test(name)) { // 누운 동작·입에 대는 동작은 머리에 닿는 것이 자연스럽다
          const out = (p) => add(f.H.p, qrot(f.H.q, outOfHead(qrot(qinv(f.H.q), sub(p, f.H.p)))));
          D = out(D);
          const mid = lerp(f.S.p, D, 0.6); D = add(D, mul(sub(out(mid), mid), 1.7)); // 아래팔 가운데가 머리에 묻히면 그만큼 손목을 더 민다
        }
        const move = Math.hypot(...sub(D, f.Wp)), b = clamp01(move / 0.03), to = sub(D, f.S.p), dist = Math.hypot(...to), s = 1 + (Math.max(0.6, Math.min(bend ? 2 : 1.6, dist * (bend ? 1.2 : 1) / len)) - 1) * b; // 입까지는 팔이 짧아 2배까지
        if (b > 0) {
          let qa = fromTo(restDir, norm(to)), qf = [0, 0, 0, 1];
          if (bend) { // 입으로 가는 팔은 팔꿈치를 아래·앞으로 굽혀 턱 밑을 돌아간다(곧게 뻗으면 턱 속을 지난다)
            const L1 = Math.hypot(...tF) * s, L2 = Math.hypot(...tH) * s, d = Math.min(dist, L1 + L2 - 1e-4), dir = norm(to), a = (L1 * L1 - L2 * L2 + d * d) / (2 * d);
            const pole = norm(sub([0, -0.6, 0.8], mul(dir, dot([0, -0.6, 0.8], dir)))), E = outB(add(add(f.S.p, mul(dir, a)), mul(pole, Math.sqrt(Math.max(0, L1 * L1 - a * a)))), dM);
            qa = fromTo(restDir, norm(sub(E, f.S.p))); qf = qmul(qinv(qa), fromTo(norm(tH), norm(sub(D, E))));
          }
          aR.set(slerp(Array.from(aR.slice(k * 4, k * 4 + 4)), qmul(qinv(f.P.q), qa), b), k * 4);
          fR.set(slerp(Array.from(fR.slice(k * 4, k * 4 + 4)), qf, b), k * 4);
        }
        outF.set(mul(tF, s), k * 3); outH.set(mul(tH, s), k * 3);
      });
      rot.get(arm).setArray(aR); rot.get(fore).setArray(fR);
      for (const [nd, arr] of [[fore, outF], [hand, outH]]) {
        const smp = doc.createAnimationSampler().setInput(input).setOutput(doc.createAccessor().setType("VEC3").setArray(arr).setBuffer(buf)).setInterpolation("LINEAR");
        anim.addSampler(smp).addChannel(doc.createAnimationChannel().setTargetNode(nd).setTargetPath("translation").setSampler(smp));
      }
    }
  }
  await io.write(file, doc);
}

export { build, VARIANTS, G, COATS }; // 모양을 참고 그림과 수치로 견주는 도구가 가져다 쓴다

const io = new NodeIO().registerExtensions(ALL_EXTENSIONS);
const args = process.argv.slice(2);
if (path.resolve(process.argv[1] || "") !== fileURLToPath(import.meta.url)) ; // 다른 스크립트가 불러온 것이면 만들지 않는다
else if (args[0] === "--ref") {
  const v = VARIANTS.korean_cheese, { parts } = build(v), { doc } = document(v, await paint(REF, parts));
  await io.write(args[1], doc);
  anims(args[1], v.old); await fitArms(args[1], v);
} else {
  for (const [name, v] of Object.entries(VARIANTS)) {
    if (args.length && !args.includes(name)) continue;
    const file = path.join(OUT, name + ".glb");
    const { doc, parts, verts, tris } = document(v, await paint(COATS[name], build(v).parts));
    await io.write(file, doc);
    anims(file, v.old); await fitArms(file, v);
    console.log(`${name}: 정점 ${verts}, 삼각형 ${tris}, ${(fs.statSync(file).size / 1024).toFixed(0)}KB`);
    for (const [breed, C] of Object.entries(COATS)) if (C.v === name && breed !== name) fs.writeFileSync(path.join(OUT, "skins", breed + ".webp"), await paint(C, parts));
  }
}
