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
const ell = (c, r, warp) => (a, b) => { const d = sphDir(a, b), p = [d[0] * r[0], d[1] * r[1], d[2] * r[2]]; if (warp) warp(p, d); return add(c, p); };
/** 캡슐: A → B, 반지름 rA → rB. a = 둘레, b = 길이(양 끝 CAP 만큼은 반구) */
const CAP = 0.25;
const capsule = (A, B, rA, rB) => {
  const ax = norm(sub(B, A)), u = norm(cross(ax, [0, 0, 1])), v = cross(ax, u);
  return (a, b) => {
    let c, r, off = 0;
    if (b < CAP) { const th = (b / CAP) * Math.PI / 2; c = A; off = -Math.cos(th) * rA; r = Math.sin(th) * rA; }
    else if (b > 1 - CAP) { const th = ((1 - b) / CAP) * Math.PI / 2; c = B; off = Math.cos(th) * rB; r = Math.sin(th) * rB; }
    else { const t = (b - CAP) / (1 - 2 * CAP); c = lerp(A, B, t); r = rA + (rB - rA) * t; }
    return add(add(c, mul(ax, off)), add(mul(u, Math.cos(a * TAU) * r), mul(v, Math.sin(a * TAU) * r)));
  };
};
/** 귀: 뿌리 B0 → 끝 T 로 가늘어지는 뿔. 앞면(귓속)은 납작하게, 뒷면은 둥글게. bend 는 끝으로 갈수록 더해지는 휨(접힌 귀) */
const earAxis = (B0, T, bend) => (s) => add(lerp(B0, T, s), mul(bend, s * s));
const ear = (B0, T, w0, t0, bend) => {
  const A = norm(sub(T, B0)), W = norm(cross(A, [0, 0, 1])), N = cross(W, A), axis = earAxis(B0, T, bend); // N 은 거의 정면(+Z)
  return (a, b) => {
    const s = b * (2 - b), k = Math.pow(1 - s, 0.6), cs = Math.cos(a * TAU), sn = Math.sin(a * TAU); // 끝 쪽에 격자를 촘촘히(둥근 끝)
    return add(axis(s), add(mul(W, w0 * k * cs), mul(N, t0 * k * sn * (sn > 0 ? 0.45 : 1))));
  };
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
  cheekL: [0, 848, 192, 176], cheekR: [192, 848, 192, 176], ruff: [384, 848, 256, 176],
};

/** 머리 반지름(x, y, z)과 눈 자리(머리 가운데 기준 가운데 x·y, 반지름) — 모양(build)과 눈두덩 그늘(color)이 같이 쓴다 */
const HR = [0.323, 0.252, 0.28], EYE = { x: 0.145, y: -0.056, rx: 0.09, ry: 0.095 }, EYE_VIS = 0.84; // rx·ry 는 보이는 눈 크기. 눈 조각은 1/EYE_VIS 배 크고 그 바깥 테는 얼굴 겉면 밑에 묻힌다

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
  const legH = 0.13 * (v.leg || 1), dy = legH - 0.13, fat = v.fluff ? 1.1 : 1;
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

  // 머리: 아래쪽(볼)이 조금 더 넓은 타원체
  const hc = up([0, 0.626, 0]), hr = HR;
  const headWarp = (p, d) => { p[0] *= 1 - 0.06 * d[1]; if (d[2] > 0) p[2] *= (1 - 0.12 * d[1]) * (1 - 0.25 * d[0] * d[0]); }; // 볼이 넓고, 얼굴 앞면은 코 높이가 가장 앞·이마는 뒤로 눕고, 눈 바깥쪽은 옆으로 돌아간다(옆에서도 눈이 보임)
  part("head", "fur", 48, 28, ell(hc, hr, headWarp), onHead, hc);
  /** 머리 겉면의 z (머리 가운데 기준 x, y 에서) */
  const headZ = (x, y) => { const v = y / hr[1], u = x / (hr[0] * (1 - 0.06 * v)); return hr[2] * (1 - 0.12 * v) * (1 - 0.25 * u * u) * Math.sqrt(Math.max(0, 1 - u * u - v * v)); };

  // 귀: 접힌 귀는 짧고 끝이 앞·아래로 휜다
  const [eb, et, bend, ew, eth] = v.fold ? [up([0.165, 0.75, 0]), up([0.275, 0.905, 0.05]), [0, -0.075, 0.14], 0.15, 0.13] : [up([0.15, 0.74, 0]), up([0.262, 0.99, 0.02]), [0, 0, 0], 0.19, 0.2];
  const earP = ear(eb, et, ew, eth, bend), eAxis = earAxis(eb, et, bend);
  pair("ear", "ear", 20, 14, earP, onHead, (a, b) => eAxis(Math.min(b * (2 - b), 0.9)));

  // 눈: 정면에서 본 타원을 머리 겉면에 그대로 얹어(얼굴 곡면을 따라 감김) 가운데만 살짝 볼록하게, 가장자리는 겉면 밑으로
  const { x: ex, y: ey, rx: erx, ry: ery } = EYE;
  const eyeP = (a, b) => { const x = ex + erx / EYE_VIS * b * Math.cos(a * TAU), y = ey + ery / EYE_VIS * b * Math.sin(a * TAU); return add(hc, [x, y, headZ(x, y) - 0.006 + 0.02 * (1 - b * b)]); }; // b = EYE_VIS 에서 겉면과 만난다
  pair("eye", "eye", 32, 8, eyeP, onHead, add(hc, [ex, ey, 0]));

  // 코(아래가 좁은 분홍 삼각)와 그 아래 흰 주둥이 두 알
  const nc = add(hc, [0, -0.113, headZ(0, -0.113) + 0.01]);
  part("nose", "nose", 10, 6, ell(nc, [0.028, 0.018, 0.018], (p, d) => { p[0] *= 0.65 + 0.35 * d[1]; }), onHead, nc);
  const mc = add(hc, [0.018, -0.143, headZ(0.018, -0.143) + 0.005]);
  pair("muzzle", "muzzle", 12, 8, ell(mc, [0.021, 0.019, 0.02]), onHead, mc);
  // 입: 주둥이 두 알 바로 아래. 앱이 여기에 벌릴 때만 보이는 입속(너비 2hw, 높이 D)과 혀를 붙인다 — 앱은 입속을 c 에서 1.2hw 뒤에 두므로 그만큼 앞으로 적는다
  const MOUTH_HW = 0.016, face = { mouth: { c: add(hc, [0, -0.162, headZ(0, -0.162) + MOUTH_HW * 1.2 + 0.002]), hw: MOUTH_HW, D: 0.026 } };

  // 수염 3쌍: 눈 아래·뒤쪽 볼에서 옆·뒤로 뻗는 막대(아래 것일수록 아래로 기운다). 여섯 개가 같은 칸(단색)
  for (const [i, [y, tilt]] of [[0.522, 0.01], [0.48, -0.02], [0.44, -0.05]].entries()) {
    const A = up([0.235, y, 0.14]), B = up([0.35, y + tilt, 0.05]);
    pair("whisker" + i, "whisker", 6, 6, capsule(A, B, 0.015, 0.015), onHead, lerp(A, B, 0.5), CELL.whisker);
  }

  // 장모: 볼 털(아래·바깥으로 뾰족)과 가슴 털
  if (v.fluff) {
    const cc = up([0.25, 0.5, 0.03]);
    pair("cheek", "fur", 16, 10, ell(cc, [0.1, 0.085, 0.13], (p, d) => { const k = 1 - 0.45 * smooth(0, 1, d[0]); p[1] *= k; p[2] *= k; p[1] -= 0.035 * smooth(0, 1, d[0]); }), onHead, cc);
    const rc = up([0, 0.345, 0.075]);
    part("ruff", "fur", 20, 10, ell(rc, [0.125, 0.075, 0.075], (p, d) => { p[1] -= 0.03 * smooth(0.2, 1, d[2]) * (1 - Math.abs(d[0])); }), () => [["mixamorig:Spine2", 1]], rc);
  }

  // 몸: 아래가 조금 넓은 콩. 윗부분은 머리 속에 묻힌다
  const SPINE = ["mixamorig:Hips", "mixamorig:Spine", "mixamorig:Spine1", "mixamorig:Spine2", "mixamorig:Neck"], spineY = [0.2, 0.265, 0.325, 0.385].map((y) => y + dy);
  const bc = up([0, 0.245, 0]);
  part("body", "fur", 28, 16, ell(bc, [0.15 * fat, 0.165, 0.118 * fat], (p, d) => { const k = 1 - 0.1 * d[1]; p[0] *= k; p[2] *= k; }), (p) => chain(SPINE, spineY, p[1], 0.025), bc);

  // 팔: 어깨에서 몸 옆으로 늘어뜨린 캡슐. 어깨에 핀으로 꽂은 인형 팔처럼 위팔 뼈에만 묶는다
  const aA = up([0.122, 0.365, 0]), aB = up([0.18, 0.215, 0.01]), aAx = norm(sub(aB, aA)), aLen = Math.hypot(...sub(aB, aA));
  const ARM = ["mixamorig:LeftArm", "mixamorig:LeftForeArm", "mixamorig:LeftHand"];
  pair("arm", "limb", 16, 12, capsule(aA, aB, 0.044, 0.05), (p) => chain(ARM, [0.5, 0.88], dot(sub(p, aA), aAx) / aLen, 0.12), lerp(aA, aB, 0.5));

  // 다리: 짧은 기둥, 바닥(y 0)에서 잘라 발바닥을 평평하게
  const lx = 0.078, lA = [lx, legH + 0.035, 0], lB = [lx, 0.064, 0.008], legP = capsule(lA, lB, 0.07, 0.072);
  const LEG = ["mixamorig:LeftFoot", "mixamorig:LeftLeg", "mixamorig:LeftUpLeg"], legY = [legH * 0.22, legH * 0.55];
  pair("leg", "limb", 16, 12, (a, b) => { const p = legP(a, b); p[1] = Math.max(0, p[1]); return p; }, (p) => chain(LEG, legY, p[1], legH * 0.1), lerp(lA, lB, 0.5));

  // 꼬리: 방울(장모는 크고 길쭉). 마디 네 개에 뒤로 가며 나눠 묶어 흔들면 살짝 휜다
  const ty = legH + (v.fluff ? 0.06 : 0.025), tz = v.fluff ? -0.185 : -0.152, tr = v.fluff ? [0.075, 0.085, 0.1] : [0.058, 0.058, 0.058];
  const tc = [0, ty, tz], TAILZ = [-0.1, -0.125, -0.15, -0.175];
  const TAIL = ["tail_01", "tail_02", "tail_03", "tail_04"];
  part("tail", "fur", 20, 12, ell(tc, tr, v.fluff ? (p, d) => { p[1] += 0.05 * smooth(-0.2, 1, -d[2]); } : null), (p) => chain(TAIL, TAILZ.slice(1).map((z) => -z), -p[2], 0.012), tc);

  // 뼈: [이름, 부모, 월드 자리]. 회전은 모두 0(월드 축 그대로)이고 꼬리 마디만 +Y 가 뒤(-Z)를 향한다(앱이 마디 축 기준으로 흔든다)
  const hipY = legH + 0.01, sh = up([0.05, 0.375, 0]);
  const bones = [
    ["Root", null, [0, 0, 0]], ["mixamorig:Hips", "Root", [0, hipY, 0]],
    ["mixamorig:Spine", "mixamorig:Hips", [0, spineY[0], 0]], ["mixamorig:Spine1", "mixamorig:Spine", [0, spineY[1], 0]], ["mixamorig:Spine2", "mixamorig:Spine1", [0, spineY[2], 0]],
    ["mixamorig:Neck", "mixamorig:Spine2", [0, spineY[3], 0]], ["mixamorig:Head", "mixamorig:Neck", up([0, 0.44, 0])],
  ];
  for (const [side, m] of [["Left", (p) => p], ["Right", mirror]]) {
    const n = (s) => `mixamorig:${side}${s}`;
    bones.push([n("Shoulder"), "mixamorig:Spine2", m(sh)], [n("Arm"), n("Shoulder"), m(aA)], [n("ForeArm"), n("Arm"), m(lerp(aA, aB, 0.5))], [n("Hand"), n("ForeArm"), m(lerp(aA, aB, 0.95))]);
    bones.push([n("UpLeg"), "mixamorig:Hips", m([lx, hipY, 0])], [n("Leg"), n("UpLeg"), m([lx, legY[1], 0.002])], [n("Foot"), n("Leg"), m([lx, legY[0], 0.004])], [n("ToeBase"), n("Foot"), m([lx, 0.01, 0.045])]);
  }
  bones.push(["tail_root", "mixamorig:Hips", [0, ty, -0.08]]);
  TAIL.forEach((n, i) => bones.push([n, i ? TAIL[i - 1] : "tail_root", [0, ty, TAILZ[i]]]));
  return { parts, bones, face };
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
  korean_tuxedo: { v: "korean_cheese", base: "#35383f", belly: "#fbfaf8", socks: "#fbfaf8", eye: "#8a5cc8" },
  american_shorthair: { v: "korean_cheese", base: "#c6c9cd", stripe: "#4a4d52", belly: "#f3f3f3", eye: "#c9a23a" },
  boss: { v: "korean_cheese", base: "#9aa3b2", belly: "#eef0f4", socks: "#eef0f4", eye: "#8a5cc8" },
  maine_coon: { v: "persian", base: "#8f6e4c", stripe: "#4a3526", belly: "#dcc8a8", eye: "#c9a23a" },
  ragdoll: { v: "persian", base: "#f5eee2", point: "#8c7668", belly: "#ffffff", socks: "#ffffff", eye: "#4f8fe0" },
  norwegian_forest: { v: "persian", base: "#9c7d5a", stripe: "#54402c", belly: "#f5eee2", socks: "#f5eee2", eye: "#5fa648" },
  turkish_angora: { v: "persian", base: "#fbf8f2", eye: "#5aa6d6" },
};
const REF = { base: "#4b4954", eye: "#8a5cc8" }; // 참고 그림 색(--ref)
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
/** 눈 칸의 한 점 색: ex·ey = 눈 가운데 기준 자리(-1~1, +ex 바깥쪽, +ey 위). 흰자 초승달(아래·바깥) → 홍채 → 큰 동공 → 반짝임 둘(안쪽 위 큰 것, 바깥 아래 작은 것) */
function eyeColor(C, ex, ey) {
  const r = Math.hypot(ex, ey), iris = hex(C.eye), ix = ex + 0.1, iy = ey - 0.07, ir = Math.hypot(ix, iy);
  let c = [252, 250, 252];
  c = mix(c, mix(mix(iris, [255, 255, 255], 0.3), mul(iris, 0.6), smooth(-0.7, 0.7, iy)), smooth(0.94, 0.9, ir)); // 홍채: 아래는 밝고 위는 어둡게
  c = mix(c, [255, 255, 255], 0.3 * smooth(0.6, 0.8, ir) * smooth(0.94, 0.88, ir) * smooth(-0.15, -0.6, iy)); // 홍채 아래쪽 밝은 띠(유리알에 비친 빛)
  c = mix(c, [24, 19, 32], smooth(0.7, 0.64, Math.hypot(ix + 0.1, iy - 0.07))); // 동공: 홍채보다 안쪽 위로 치우쳐 바깥 아래 홍채가 넓게 보인다
  c = mix(c, [255, 255, 255], smooth(0.24, 0.2, Math.hypot(ex + 0.34, ey - 0.38)));
  c = mix(c, [255, 255, 255], smooth(0.08, 0.05, Math.hypot(ex - 0.2, ey + 0.5)) * 0.8);
  c = mul(c, 1 - 0.5 * smooth(0.25, 1, ey) * smooth(0.45, 1, r)); // 윗눈두덩이 덮는 그늘(움푹한 깊이감)
  return mix(c, [28, 22, 34], smooth(0.9, 0.97, r) * smooth(-0.35, 0.2, ey)); // 눈 테두리는 위쪽만 — 아래는 흰자가 곡면을 따라 보인다
}
/** 조각의 (a, b) 자리 색 0~255 */
function color(C, part, a, b) {
  const name = part.name.replace(/[LR]$|\d+[LR]$/, "");
  if (part.kind === "eye") return eyeColor(C, b / EYE_VIS * Math.cos(a * TAU), b / EYE_VIS * Math.sin(a * TAU));
  if (part.kind === "nose") return hex("#f39ab0");
  if (part.kind === "muzzle") return hex("#fdfbf8");
  if (part.kind === "whisker") return hex("#8a5a34");
  if (part.kind === "ear") {
    // 귓속 분홍: 납작한 앞면 가운데의 세모(끝으로 갈수록 좁아짐)
    const sn = Math.sin(a * TAU), cs = Math.abs(Math.cos(a * TAU)), s = b * (2 - b);
    return mix(fur(C, "ear", null, a, b), hex("#f6a9bc"), smooth(0.1, 0.4, sn) * smooth(0.62 - s * 0.3, 0.5 - s * 0.3, cs) * smooth(0.8, 0.7, s));
  }
  const d = part.kind === "limb" ? null : sphDir(a, b), c = fur(C, name, d, a, b);
  if (name !== "head" || d[2] <= 0) return c;
  // 눈구멍 둘레 그늘: 눈 가장자리 바로 밖을 어둡게(위쪽일수록 진하게) — 눈이 얼굴에 파묻혀 보인다
  const v = (d[1] * HR[1] - EYE.y) / EYE.ry, q = Math.hypot((Math.abs(d[0] * HR[0] * (1 - 0.06 * d[1])) - EYE.x) / EYE.rx, v);
  return mul(c, 1 - 0.3 * smooth(1.3, 1, q) * (0.4 + 0.6 * smooth(-0.6, 0.6, v)));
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
  const E = 1e-3;
  for (const part of parts) {
    const { nu, nv, P, cell: [x0, y0, w, h] } = part, base = pos.length / 3;
    for (let j = 0; j <= nv; j++) for (let i = 0; i <= nu; i++) {
      const a = i / nu, b = j / nv, p = P(a, b), bb = Math.min(1 - 0.02, Math.max(0.02, b)); // 극점에선 둘레 기울기가 0 이라 조금 안쪽에서 잰다
      let n = norm(cross(sub(P(a + E, bb), P(a - E, bb)), sub(P(a, bb + E), P(a, bb - E))));
      if (dot(n, sub(P(a, bb), part.inside(a, bb))) < 0) n = mul(n, -1);
      pos.push(...p); nor.push(...n);
      uv.push((x0 + PAD + a * (w - 2 * PAD)) / TEX, (y0 + PAD + (1 - b) * (h - 2 * PAD)) / TEX);
      const ws = part.W(p, a, b).sort((u, v) => v[1] - u[1]).slice(0, 4), sum = ws.reduce((s, x) => s + x[1], 0);
      for (let k = 0; k < 4; k++) { jnt.push(ws[k] ? boneIndex.get(ws[k][0]) : 0); wgt.push(ws[k] ? ws[k][1] / sum : 0); }
    }
    const at = (i, j) => base + j * (nu + 1) + i, V = (k) => pos.slice(k * 3, k * 3 + 3);
    for (let j = 0; j < nv; j++) for (let i = 0; i < nu; i++) {
      for (const t of [[at(i, j), at(i + 1, j), at(i + 1, j + 1)], [at(i, j), at(i + 1, j + 1), at(i, j + 1)]]) {
        const fn = cross(sub(V(t[1]), V(t[0])), sub(V(t[2]), V(t[0])));
        if (Math.hypot(...fn) < 1e-12) continue; // 극점의 넓이 0 삼각형
        const vn = add(add(nor.slice(t[0] * 3, t[0] * 3 + 3), nor.slice(t[1] * 3, t[1] * 3 + 3)), nor.slice(t[2] * 3, t[2] * 3 + 3));
        idx.push(...(dot(fn, vn) < 0 ? [t[0], t[2], t[1]] : t)); // 앞면이 바깥을 보게
      }
    }
  }
  assert(pos.length / 3 < 65536, "정점이 16비트 번호를 넘는다");
  return { pos, nor, uv, jnt, wgt, idx };
}

// 거칠기 그림(G 채널, UV 는 털 텍스처와 같음): 눈 칸만 매끈하게 → 재질 하나로 눈에만 빛 반사가 생긴다(재질·셰이더 추가 없음)
const RW = TEX / 4, rough = Buffer.alloc(RW * RW * 3, 255);
for (const k of ["eyeL", "eyeR"]) { const [x0, y0, w, h] = CELL[k].map((n) => n / 4); for (let y = y0; y < y0 + h; y++) for (let x = x0; x < x0 + w; x++) rough.set([0, 45, 0], (y * RW + x) * 3); }
for (let i = 2; i < rough.length; i += 3) rough[i] = 0; // B = 금속성 0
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
  const mat = doc.createMaterial("cat_v2").setRoughnessFactor(1).setMetallicFactor(0).setMetallicRoughnessTexture(doc.createTexture("rough").setImage(ROUGH).setMimeType("image/webp")).setBaseColorTexture(doc.createTexture("coat").setImage(tex).setMimeType("image/webp"));
  const prim = doc.createPrimitive().setMaterial(mat).setIndices(acc("SCALAR", new Uint16Array(m.idx)))
    .setAttribute("POSITION", acc("VEC3", new Float32Array(m.pos))).setAttribute("NORMAL", acc("VEC3", new Float32Array(m.nor))).setAttribute("TEXCOORD_0", acc("VEC2", new Float32Array(m.uv)))
    .setAttribute("JOINTS_0", acc("VEC4", new Uint8Array(m.jnt))).setAttribute("WEIGHTS_0", acc("VEC4", new Float32Array(m.wgt)));
  const body = doc.createNode("cat_v2").setMesh(doc.createMesh("cat_v2").addPrimitive(prim)).setSkin(skin).setExtras({ meowFace: face });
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

const io = new NodeIO().registerExtensions(ALL_EXTENSIONS);
const args = process.argv.slice(2);
if (args[0] === "--ref") {
  const v = VARIANTS.korean_cheese, { parts } = build(v), { doc } = document(v, await paint(REF, parts));
  await io.write(args[1], doc);
  anims(args[1], v.old);
} else {
  for (const [name, v] of Object.entries(VARIANTS)) {
    if (args.length && !args.includes(name)) continue;
    const file = path.join(OUT, name + ".glb");
    const { doc, parts, verts, tris } = document(v, await paint(COATS[name], build(v).parts));
    await io.write(file, doc);
    anims(file, v.old);
    console.log(`${name}: 정점 ${verts}, 삼각형 ${tris}, ${(fs.statSync(file).size / 1024).toFixed(0)}KB`);
    for (const [breed, C] of Object.entries(COATS)) if (C.v === name && breed !== name) fs.writeFileSync(path.join(OUT, "skins", breed + ".webp"), await paint(C, parts));
  }
}
