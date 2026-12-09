// 고양이 옷 기본 목형(티셔츠·반바지·운동화)을 체형 4개에 맞춰 만든다 → ui/office/models/cats/ai/wear/<옷>_<체형>.glb
//   node scripts/build-cat-wear.mjs <Tripo 원본 폴더> [--raw <폴더>] [--stripes <폴더>]
//     원본 폴더: sneaker.glb — `node scripts/tripo.mjs text "…"` 로 받은 것(40MB 라 저장소에 넣지 않는다)
//     --raw <폴더>: 운동화를 발에서 띄우지 않고 크기·자리만 맞춘 것을 그 폴더에 쓴다(check-cat-poses.mjs --wear 로 맞추기 전/후를 견줄 때)
//     --stripes <폴더>: 단색 대신 줄무늬 시험 그림을 입혀 그 폴더에 쓴다(무늬가 이음새에서 어긋나는지 볼 때)
// 티셔츠·반바지는 고양이 몸을 만드는 식(build-cat-v2.mjs 의 조각마다 (a, b) → 자리)을 그대로 써서, 몸통·위팔 / 엉덩이·허벅지 띠를 겉면 법선 쪽으로 몇 mm 띄운 껍질로 만든다.
//   체형이 달라도 같은 식이라 딱 맞고, 가중치는 같은 (a, b) 자리의 몸 가중치 그대로다(옮겨 붙이는 것이 아니라 같은 식). 가장자리(목·소매 끝·밑단·허리)는 살짝 도드라지게 말아 넣은 단.
//   티셔츠 UV 는 (a, b) 를 그대로 편 것(네 체형 같음): 그림 위 반 = 몸통 둘레 한 바퀴(이음새는 등 가운데 한 줄뿐, 옆선은 이어져 있다), 아래 반 = 왼팔·오른팔.
//   반바지 UV 는 그림 한 장 전체 = 몸 둘레 한 바퀴 × 허리 ~ 바짓단(엉덩이와 두 다리가 같은 눈금이라 무늬가 이어진다. 이음새는 등 가운데).
// 운동화는 Tripo 원본을 발에 맞춘다: 정면 +Z 로 돌려 줄이고 → 발 상자에 맞춰 늘이고 → 발 겉면에서 gap 만큼 띄우고 → 가장 가까운 다리 정점의 가중치를 옮긴다. UV 는 일반형에 신긴 신을 발 둘레로 편 것(가로 = 둘레 한 바퀴, 이음새는 뒤축. 세로 = 높이).
// 앱과의 약속: 옷 glb 는 그 체형 고양이 glb 의 뼈대·스킨(뼈 순서·역바인드)을 그대로 담는다 → 옷 메시를 고양이 뼈대에 걸면 동작을 따라간다.
//   운동화는 밑창이 발바닥 아래(y < 0)로 내려간다 → 신기면 메시 노드 extras.meowWear.sole(m) 만큼 고양이를 올려야 바닥에 묻히지 않는다.
// 결과는 node scripts/check-cat-poses.mjs --wear (동작마다 몸이 옷을 뚫는 정도)와 scripts/blender/render-cat.py (옷을 입힌 그림)로 본다
import path from "node:path";
import fs from "node:fs";
import assert from "node:assert";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
import { build, VARIANTS } from "./build-cat-v2.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(path.join(root, "package.json"));
const { NodeIO, Logger } = require("@gltf-transform/core");
const { ALL_EXTENSIONS } = require("@gltf-transform/extensions");
const { prune, cloneDocument } = require("@gltf-transform/functions");
const { MeshoptSimplifier } = require("meshoptimizer");
const sharp = require("sharp");

const CATS = path.join(root, "ui", "office", "models", "cats", "ai");
const argv = process.argv.slice(2), opt = (n) => { const i = argv.indexOf(n); return i < 0 ? "" : argv.splice(i, 2)[1]; }, RAW = opt("--raw"), STRIPES = opt("--stripes"), SRC = argv[0], OUT = RAW || STRIPES || path.join(CATS, "wear");
if (!SRC) { console.error("쓰기: node scripts/build-cat-wear.mjs <Tripo 원본 폴더> [--raw <폴더>] [--stripes <폴더>]"); process.exit(1); }
const HOLE = 0.25; // 메울 구멍의 둘레 한계(원본 좌표: 옷의 가장 긴 변이 1). 신 목은 이보다 훨씬 크다

const add = (a, b) => [a[0] + b[0], a[1] + b[1], a[2] + b[2]], sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]], mul = (a, s) => [a[0] * s, a[1] * s, a[2] * s];
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2], cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const dist = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]), norm = (v) => mul(v, 1 / (Math.hypot(...v) || 1));
const smooth = (e0, e1, x) => { const t = Math.max(0, Math.min(1, (x - e0) / (e1 - e0))); return t * t * (3 - 2 * t); };
const bbox = (pts) => pts.reduce(([lo, hi], p) => [lo.map((v, k) => Math.min(v, p[k])), hi.map((v, k) => Math.max(v, p[k]))], [[1e9, 1e9, 1e9], [-1e9, -1e9, -1e9]]);

const io = new NodeIO().registerExtensions(ALL_EXTENSIONS);

// --- 겉면까지의 거리·안팎 ---
const tri = (a, b, c) => { const cen = mul(add(add(a, b), c), 1 / 3); return { a, b, c, cen, r: Math.max(dist(a, cen), dist(b, cen), dist(c, cen)) }; };
/** 삼각형 위에서 p 에 가장 가까운 점 (Ericson, Real-Time Collision Detection 5.1.5) */
function closestTri(p, a, b, c) {
  const ab = sub(b, a), ac = sub(c, a), ap = sub(p, a), d1 = dot(ab, ap), d2 = dot(ac, ap);
  if (d1 <= 0 && d2 <= 0) return a;
  const bp = sub(p, b), d3 = dot(ab, bp), d4 = dot(ac, bp);
  if (d3 >= 0 && d4 <= d3) return b;
  const vc = d1 * d4 - d3 * d2;
  if (vc <= 0 && d1 >= 0 && d3 <= 0) return add(a, mul(ab, d1 / (d1 - d3)));
  const cp = sub(p, c), d5 = dot(ab, cp), d6 = dot(ac, cp);
  if (d6 >= 0 && d5 <= d6) return c;
  const vb = d5 * d2 - d1 * d6;
  if (vb <= 0 && d2 >= 0 && d6 <= 0) return add(a, mul(ac, d2 / (d2 - d6)));
  const va = d3 * d6 - d5 * d4;
  if (va <= 0 && d4 - d3 >= 0 && d5 - d6 >= 0) return add(b, mul(sub(c, b), (d4 - d3) / (d4 - d3 + d5 - d6)));
  const den = 1 / (va + vb + vc);
  return add(a, add(mul(ab, vb * den), mul(ac, vc * den)));
}
const closest = (tris, p) => { let best = Infinity, q = p; for (const t of tris) { if (dist(p, t.cen) - t.r > best) continue; const x = closestTri(p, t.a, t.b, t.c), d = dist(p, x); if (d < best) { best = d; q = x; } } return q; };
/** 점이 닫힌 조각 안인가(+x 광선이 홀수 번 지남) — check-cat-poses.mjs 와 같은 식 */
const inside = (tris, p) => { let n = 0; for (const { a, b, c } of tris) { if ((a[1] > p[1]) === (b[1] > p[1]) && (b[1] > p[1]) === (c[1] > p[1])) continue; const e1 = sub(b, a), e2 = sub(c, a), h = [0, -e2[2], e2[1]], det = dot(e1, h); if (Math.abs(det) < 1e-12) continue; const s = sub(p, a), u = dot(s, h) / det; if (u < 0 || u > 1) continue; const q = cross(s, e1), v = q[0] / det; if (v < 0 || u + v > 1) continue; if (dot(e2, q) / det > 0) n++; } return n % 2 === 1; };

/** 고양이 glb: 이어진 조각(몸·팔·다리…)마다 삼각형·정점, 뼈 자리·번호 */
async function cat(v) {
  const doc = await io.read(path.join(CATS, v + ".glb")), R = doc.getRoot(), joints = R.listSkins()[0].listJoints(), names = joints.map((j) => j.getName().replace("mixamorig:", ""));
  const prim = R.listMeshes()[0].listPrimitives()[0], P = prim.getAttribute("POSITION").getArray(), J = prim.getAttribute("JOINTS_0").getArray(), W = prim.getAttribute("WEIGHTS_0").getArray(), I = prim.getIndices().getArray(), nv = P.length / 3;
  const at = (i) => [P[i * 3], P[i * 3 + 1], P[i * 3 + 2]];
  const wid = new Int32Array(nv), wmap = new Map(); for (let i = 0; i < nv; i++) { const k = at(i).map((x) => Math.round(x * 1e5) + 0).join(","); if (!wmap.has(k)) wmap.set(k, i); wid[i] = wmap.get(k); }
  const parent = Int32Array.from({ length: nv }, (_, i) => i), find = (x) => { while (parent[x] !== x) x = parent[x] = parent[parent[x]]; return x; };
  for (let t = 0; t < I.length; t += 3) for (let e = 0; e < 3; e++) parent[find(wid[I[t + e]])] = find(wid[I[t + (e + 1) % 3]]);
  const comps = new Map(); for (let i = 0; i < nv; i++) { const r = find(wid[i]); if (!comps.has(r)) comps.set(r, { verts: [], tris: [], bones: new Set() }); const c = comps.get(r); c.verts.push(i); for (let k = 0; k < 4; k++) if (W[i * 4 + k] > 0.05) c.bones.add(names[J[i * 4 + k]]); }
  for (let t = 0; t < I.length; t += 3) comps.get(find(wid[I[t]])).tris.push(tri(at(I[t]), at(I[t + 1]), at(I[t + 2])));
  for (const c of comps.values()) { const has = (re) => [...c.bones].some((b) => re.test(b)); c.kind = has(/(Arm|Hand)$/) ? "arm" : has(/Leg$/) ? "leg" : has(/^tail/) ? "tail" : has(/^(Spine|Hips)/) ? "body" : "head"; c.left = at(c.verts[0])[0] > 0; }
  const all = [...comps.values()], kind = (k) => all.filter((c) => c.kind === k).sort((x, y) => y.tris.length - x.tris.length); // 큰 것부터: 몸통 다음이 가슴 털(장모)
  return { doc, kind, at, J, W, joint: Object.fromEntries(joints.map((j, i) => [names[i], j.getWorldTranslation()])), index: new Map(joints.map((j, i) => [j.getName(), i])) };
}

// --- 티셔츠·반바지: 몸의 식에서 띄운 껍질 ---
/** f 가 한쪽으로만 변하는 구간 [lo, hi] 에서 f(x) = y 인 x */
const solve = (f, lo, hi, y) => { const up = f(hi) > f(lo); for (let n = 0; n < 40; n++) { const m = (lo + hi) / 2; if ((f(m) < y) === up) lo = m; else hi = m; } return (lo + hi) / 2; };
/**
 * 껍질의 고리들 [b, 띄우는 거리]: b0 → b1 을 n 칸으로 나누고, 단이 있는 끝(h0·h1 = 단 너비, b 단위. 0 이면 단 없음)은
 * 도드라진 고리 둘(1.6 배) 뒤에 같은 자리에서 몸 쪽으로 말아 넣은 고리(0.3 배)를 하나 더 둔다 — 가장자리가 천 두께만큼 도톰해 보인다
 */
const band = (b0, b1, n, d, h0, h1) => {
  const s = Math.sign(b1 - b0), i0 = b0 + 2 * s * h0, i1 = b1 - 2 * s * h1;
  return [...(h0 ? [[b0, d * 0.3], [b0, d * 1.6], [b0 + s * h0, d * 1.6]] : []), ...Array.from({ length: n + 1 }, (_, k) => [i0 + (i1 - i0) * k / n, d]), ...(h1 ? [[b1 - s * h1, d * 1.6], [b1, d * 1.6], [b1, d * 0.3]] : [])];
};
/**
 * 몸 조각(build-cat-v2 의 part: 식 P(a, b), 가중치 W, 둘레 칸 수 nu)의 고리들을 겉면 법선 쪽으로 띄운 껍질 → 정점 { p, uv, w }·삼각형.
 * uv(a, b, 몸 위의 점) → [u, v], fix(띄운 점, 법선, b) → 손본 점, hidden(띄운 점) 이 네 귀 모두 참인 칸은 만들지 않는다(다른 몸 조각 속에 묻혀 안 보이는 천)
 */
function shell(c, part, rows, uv, fix = (p) => p, hidden = () => false) {
  const { nu, P } = part, E = 1e-4, verts = [], tris = [];
  for (const [b, d] of rows) for (let i = 0; i <= nu; i++) {
    const a = i / nu, q = P(a, b), n0 = norm(cross(sub(P(a + E, b), P(a - E, b)), sub(P(a, b + E), P(a, b - E)))), n = dot(n0, sub(q, part.inside(a, b))) < 0 ? mul(n0, -1) : n0;
    const top = part.W(q, a, b).sort((x, y) => y[1] - x[1]).slice(0, 4), sum = top.reduce((x, y) => x + y[1], 0), p = fix(add(q, mul(n, d)), n, b);
    verts.push({ p, n, uv: uv(a, b, q), w: top.map(([name, w]) => [c.index.get(name), w / sum]), hid: hidden(p) });
  }
  const at = (i, j) => j * (nu + 1) + i, mid = Math.floor(rows.length / 2), m = [at(0, mid), at(1, mid), at(0, mid + 1)].map((k) => verts[k]);
  const flip = dot(cross(sub(m[1].p, m[0].p), sub(m[2].p, m[0].p)), m[0].n) < 0; // 격자 도는 방향이 바깥을 보는가: 가운데 한 칸에서 정해 모든 칸에 쓴다(말아 넣은 단은 면이 법선과 직각이라 칸마다 재면 뒤집힌다)
  for (let j = 0; j < rows.length - 1; j++) for (let i = 0; i < nu; i++) {
    const q = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
    if (!q.every((k) => verts[k].hid)) for (const t of [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]) tris.push(flip ? [t[0], t[2], t[1]] : t);
  }
  return { verts, tris };
}
/** 껍질들을 한 메시로(뺀 칸만 쓰던 정점은 버린다) */
const join = (shells) => { const pos = [], uv = [], wts = [], idx = []; for (const s of shells) { const id = new Map(); for (const t of s.tris) for (const k of t) { if (!id.has(k)) { id.set(k, pos.length); pos.push(s.verts[k].p); uv.push(s.verts[k].uv); wts.push(s.verts[k].w); } idx.push(id.get(k)); } } return { pos, uv, wts, idx }; };

const GAP = { tshirt: 0.009, shorts: 0.007 }, HEM = 0.008, TUCK = 0.55; // 몸에서 띄우는 거리·단 너비(m), 반바지에서 다른 천 밑에 깔리는 천을 띄우는 비율. 허리에서 겹치는 곳은 티셔츠가 반바지 밖에 온다
/** 티셔츠: 몸통(밑단 ~ 머리 속)과 두 위팔(어깨 속 ~ 팔꿈치). 소매는 몸의 팔처럼 몸통 천 속에 꽂힌 통이다 — 겨드랑이에 구멍이 없고 팔을 들면 꽂힌 채 같이 돈다. 팔에 가려진 옆구리 천도 빼지 않는다(팔을 벌리면 드러난다) */
function tshirt(c, part) {
  const body = part("body"), y = (b) => body.P(0.5, b)[1], hemY = c.joint.Hips[1] + 0.065, b0 = solve(y, 0.05, 0.95, hemY), b1 = 0.96; // 위는 몸통 꼭대기까지(머리 속에 묻힌다): 목둘레에서 끊으면 어깨 위 맨살이 소매 뿌리에만 덮여 있다가 팔을 들 때 드러난다
  const fluff = c.kind("body").slice(1); // 장모의 가슴 털: 천이 그 속에 묻히지 않게 털 겉에서 띄우는 거리만큼 떨어질 때까지 민다
  const pushed = new Map(), clear = (p, n) => { let k = 0; for (; k < 80 && fluff.some((f) => inside(f.tris, p) || dist(p, closest(f.tris, p)) < GAP.tshirt); k++) p = add(p, mul(n, 0.002)); if (k) pushed.set(p, Math.min(1, k * 0.002 / GAP.tshirt)); return p; };
  const torso = shell(c, body, band(b0, b1, 14, GAP.tshirt, solve(y, 0.05, 0.95, hemY + HEM) - b0, 0), (a, b) => [a, 0.5 * (b1 - b) / (b1 - b0)], clear);
  // 털 위로 밀린 천은 털이 묶인 뼈(가슴)를 따라야 허리를 굽힐 때 털 가장자리가 천을 뚫지 않는다: 밀린 만큼 그 뼈로 섞는다
  for (const v of torso.verts) { const k = pushed.get(v.p), chest = c.index.get("mixamorig:Spine2"); if (k) { const m = new Map(v.w.map(([j, w]) => [j, w * (1 - k)])); m.set(chest, (m.get(chest) || 0) + k); v.w = [...m].sort((x, y) => y[1] - x[1]).slice(0, 4); const sum = v.w.reduce((x, y) => x + y[1], 0); v.w = v.w.map(([j, w]) => [j, w / sum]); } }
  // 팔의 b: 0.25 까지가 어깨 쪽 둥근 끝, 0.5 가 팔꿈치. 둥근 끝은 몸통 천 밑에 있지만 팔과 함께 돌아 등 쪽으로 드러나므로 끝까지 덮고, 맨 끝 고리는 가운데 점으로 막는다
  const A0 = 0.02, A1 = 0.5, sleeve = (name, u0) => {
    const p = part(name), sl = shell(c, p, band(A0, A1, 9, GAP.tshirt, 0, 0.03), (a, b) => [u0 + a / 2, 0.5 + 0.5 * (b - A0) / (A1 - A0)]), ring = sl.verts.slice(0, p.nu + 1);
    const tip = sl.verts.push({ ...ring[0], p: mul(ring.reduce((sum, v) => add(sum, v.p), [0, 0, 0]), 1 / ring.length) }) - 1;
    for (let i = 0; i < p.nu; i++) sl.tris.push([i, i + 1, tip]);
    return sl;
  };
  return join([torso, sleeve("armL", 0), sleeve("armR", 0.5)]);
}
/**
 * 반바지: 엉덩이(몸통 밑 ~ 허리)와 두 허벅지(다리 윗동 ~ 바짓단).
 * 엉덩이 천은 다리 윗동 높이 아래로 갈수록 몸에 붙이고, 다리 천은 몸통(배 밑이 두 다리 사이·앞으로 불룩하다) 겉에서도 띄운다 → 아래쪽에서는 다리 천이 늘 엉덩이 천 밖에 와서 허리부터 바짓단까지 한 장으로 보인다
 *   (둘을 제 조각에서 같은 거리로 띄우면 엉덩이 천 아래 끝이 다리 천 위로 겹쳐 속옷 선처럼 보이고 그 둘레에 틈이 난다).
 * 다리 윗동의 둥근 뚜껑은 허리 근처에서 몸통 벽 밖으로 살짝 나와 있어 같이 덮되, 엉덩이 천 밑에 깔리게 덜 띄운다. 다리 속 깊이 묻힌 엉덩이 천(몸통 밑)은 뺀다 — 엉덩이 뼈에 묶인 자리라 앉아도 드러나지 않는다.
 * UV 는 몸 가운데 축을 도는 각도 × 높이(허리 0 ~ 바짓단 1) 로 그림 한 장 전체: 엉덩이와 다리가 같은 눈금을 써서 무늬가 이어진다
 */
function shorts(c, part) {
  const body = part("body"), y = (b) => body.P(0.5, b)[1], waistY = c.joint.Hips[1] + 0.08, hemY = c.joint.Hips[1] * 0.72, b1 = solve(y, 0.05, 0.95, waistY), cz = body.inside(0, 0)[2];
  const uv = (ref) => (a, b, q) => { const u = 0.5 + Math.atan2(q[0], q[2] - cz) / (2 * Math.PI); return [u + Math.round((ref ?? a) - u), (waistY - q[1]) / (waistY - hemY)]; }; // 각도는 한 바퀴마다 되돌아오므로 기준(엉덩이는 제 둘레 자리 a, 다리는 왼쪽 0.75·오른쪽 0.25)에 가까운 쪽으로
  const legs = c.kind("leg"), deep = (p) => legs.some((o) => inside(o.tris, p) && dist(p, closest(o.tris, p)) > 2 * GAP.shorts); // 다리 속 깊이(다리 천보다 확실히 안쪽)
  const trunk = c.kind("body")[0].tris, legTop = part("legL").P(0, 0.25)[1], tuck = (yy) => TUCK + (1 - TUCK) * smooth(legTop - 0.04, legTop + 0.005, yy);
  const hips = shell(c, body, band(0.005, b1, 11, GAP.shorts, 0, b1 - solve(y, 0.05, 0.95, waistY - HEM)).map(([b, d]) => [b, d * tuck(y(b))]), uv(), undefined, deep);
  const leg = (name, ref, sx) => { // 다리의 b: 0.25 까지 윗동의 둥근 뚜껑, 0.4 까지 곧은 옆면
    const p = part(name), ly = (b) => p.P(0, b)[1], l1 = solve(ly, 0.25, 0.4, hemY);
    // 몸통 속이거나 몸통에 너무 가까운 점은 몸 가운데 축에서 멀어지는 쪽으로 민다(뚜껑은 엉덩이 천 밑에 깔릴 만큼만). 맞붙은 두 다리 사이의 천은 가운데 면을 넘지 않는다
    const out = (q, n, b) => { const dir = norm([q[0], 0, q[2] - cz]), far = GAP.shorts * (b < 0.25 ? TUCK : 1.6); for (let k = 0; k < 60 && (inside(trunk, q) || dist(q, closest(trunk, q)) < far); k++) q = add(q, mul(dir, 0.002)); return [sx * Math.max(0, sx * q[0]), q[1], q[2]]; };
    return shell(c, p, band(0.02, l1, 9, GAP.shorts, 0, l1 - solve(ly, 0.25, 0.4, hemY + HEM)).map(([b, d]) => [b, d * (b < 0.25 ? TUCK : 1)]), uv(ref), out);
  };
  return join([hips, leg("legL", 0.75, 1), leg("legR", 0.25, -1)]);
}
const SHELLS = { tshirt: { make: tshirt, color: "#6aa9e0" }, shorts: { make: shorts, color: "#3d4f7a" } };

// --- 운동화: Tripo 원본을 발에 맞춘다 ---
/**
 * 원본 쪽(정면 +Z 로 돌린 뒤의 좌표, 가장 긴 변이 1): file, tris 목표 삼각형 수(한 짝).
 * 고양이 쪽(키 1, m): bone 발 속에 든 천을 밀어낼 때 등질 뼈, dst(c) 원본 상자가 갈 왼발의 상자(다리가 짧은 체형은 신도 낮다: 엉덩이 뼈 높이에 비례), gap 발에서 띄우는 [최소, 최대],
 *   color 기본 색, sole 밑창 [그림에서 차지하는 높이 비율, 색, 두께 m — 발바닥(y 0) 아래로 이만큼 내려간다]
 */
const SNEAKER = {
  name: "sneaker", file: "sneaker.glb", tris: 1400, color: "#e4574c", sole: [0.26, "#f4f1ea", 0.012], bone: ["LeftUpLeg", "LeftFoot"], gap: [0.006, 0.05],
  dst: (c) => { const y1 = c.joint.Hips[1] * 0.55, [lo, hi] = bbox(c.kind("leg").filter((k) => k.left).flatMap((k) => k.verts.map(c.at)).filter((p) => p[1] <= y1)); return [[lo[0] - 0.004, -0.012, lo[2] - 0.008], [hi[0] + 0.006, y1, hi[2] + 0.035]]; },
};

/** 삼각형을 n 개로 줄이고 같은 자리 정점을 하나로 묶는다(이웃을 따라 다듬고 가중치를 퍼뜨릴 때 틈이 나지 않게) */
function reduce(P, I, n) {
  const [S] = MeshoptSimplifier.simplify(I, P, 3, n * 3, 1), ids = new Map(), pts = [], tris = [];
  const id = (i) => { const p = [P[i * 3], P[i * 3 + 1], P[i * 3 + 2]], k = p.map((x) => Math.round(x * 1e6)).join(","); if (!ids.has(k)) { ids.set(k, pts.length); pts.push(p); } return ids.get(k); };
  for (let t = 0; t < S.length; t += 3) { const v = [id(S[t]), id(S[t + 1]), id(S[t + 2])]; if (v[0] !== v[1] && v[1] !== v[2] && v[0] !== v[2]) tris.push(v); }
  return { pts, tris };
}

/** Tripo 원본 → 줄인 메시: pts(원본 좌표), tris. 안감은 남긴다(버리면 옆면에 구멍이 난다) */
async function source(g) {
  const prim = (await io.read(path.join(SRC, g.file))).getRoot().listMeshes()[0].listPrimitives()[0], P0 = prim.getAttribute("POSITION").getArray();
  const P = new Float32Array(P0.length); for (let i = 0; i < P.length; i += 3) { P[i] = -P0[i + 2]; P[i + 1] = P0[i + 1]; P[i + 2] = P0[i]; } // Tripo 는 +X 를 정면으로 내보낸다
  await MeshoptSimplifier.ready;
  let { pts, tris } = reduce(P, new Uint32Array(prim.getIndices().getArray()), 40000);
  ({ pts, tris } = reduce(Float32Array.from(pts.flat()), Uint32Array.from(tris.flat()), g.tris));
  // 작은 구멍은 메운다: 한쪽 면만 있는 모서리를 따라 한 바퀴 돌아 둘레가 짧으면 가운데 점과 부채꼴로 잇는다
  const edge = new Set(tris.flatMap(([a, b, c]) => [a + "," + b, b + "," + c, c + "," + a])), next = new Map(), done = new Set();
  for (const k of edge) { const [a, b] = k.split(",").map(Number); if (!edge.has(b + "," + a)) next.set(b, a); } // 구멍을 도는 방향(면의 모서리와 반대)
  for (const start of next.keys()) {
    const loop = []; for (let v = start; v !== undefined && !done.has(v) && loop.length < 40; v = next.get(v)) { done.add(v); loop.push(v); }
    if (loop.length < 3 || next.get(loop.at(-1)) !== start || loop.reduce((sum, v, i) => sum + dist(pts[v], pts[loop[(i + 1) % loop.length]]), 0) > HOLE) continue;
    const c = pts.push(mul(loop.reduce((sum, v) => add(sum, pts[v]), [0, 0, 0]), 1 / loop.length)) - 1; loop.forEach((v, i) => tris.push([v, loop[(i + 1) % loop.length], c]));
  }
  return { pts, tris, box: bbox(pts) };
}

const neighbors = (n, tris) => { const nb = Array.from({ length: n }, () => new Set()); for (const [a, b, c] of tris) { nb[a].add(b).add(c); nb[b].add(a).add(c); nb[c].add(a).add(b); } return nb.map((s) => [...s]); };

/** 원본 신 한 짝을 체형 c 의 왼발에 맞추고 거울로 오른발 것도 만든다 → 자리(앞 n 개가 왼쪽)·삼각형·가중치 */
function fit(g, s, c) {
  const [slo, shi] = s.box, [dlo, dhi] = g.dst(c), foot = c.kind("leg").find((k) => k.left).tris, buried = (p) => inside(foot, p);
  let pts = s.pts.map((p) => p.map((x, k) => dlo[k] + (x - slo[k]) / (shi[k] - slo[k]) * (dhi[k] - dlo[k]))), tris = s.tris;
  if (!RAW) {
    const side = pts.map((p) => Math.sign(p[0])), [ba, bb] = g.bone.map((n) => c.joint[n]), be = sub(bb, ba), onBone = (p) => add(ba, mul(be, Math.max(0, Math.min(1, dot(sub(p, ba), be) / dot(be, be)))));
    /** 신의 왼쪽 반은 왼쪽에 머문다: 맞붙은 두 다리 사이의 벽이 건너편 다리 속으로 가지 않게 가운데 면에서 멈춘다 */
    const own = (p, sx) => [sx * Math.max(0, sx * p[0]), p[1], p[2]];
    /** 가장 가까운 겉면에서 gap 안에 들게 당기거나 민다. 속에 든 점은 그 겉으로 꺼내 최소만큼 띄운다 */
    const hug = (p) => { const q = closest(foot, p), d = dist(p, q) || 1, max = p[1] > 0.5 * dhi[1] ? g.gap[0] : g.gap[1]; return buried(p) ? add(q, mul(sub(q, p), g.gap[0] / d)) : add(q, mul(sub(p, q), Math.min(max, Math.max(g.gap[0], d)) / d)); }; // 신 목 쪽(위 절반)은 발목에 바짝: 원본의 목 패딩·혀·고리가 멀리 떠 있으면 들쭉날쭉한 깃처럼 보인다
    /** 발 속에 든 점은 먼저 뼈에서 멀어지는 쪽으로 발 밖까지 밀어낸다(둘레 순서가 지켜진다) */
    const wrap = (p, i) => { if (buried(p)) { const dir = norm(sub(p, onBone(p))); for (let n = 0; n < 100 && buried(p) && side[i] * p[0] >= 0; n++) p = add(p, mul(dir, 0.002)); } return own(hug(p), side[i]); };
    const nb = neighbors(pts.length, tris);
    pts = pts.map(wrap);
    for (let n = 0; n < 2; n++) pts = pts.map((p, i) => nb[i].length ? mul(add(p, mul(nb[i].reduce((a, j) => add(a, pts[j]), [0, 0, 0]), 1 / nb[i].length)), 0.5) : p); // 접힌 곳을 편다
    pts = pts.map(wrap).map((p, i) => own(hug(p), side[i]));
    for (let n = 0; n < 4; n++) pts = pts.map((p, i) => p[1] > 0.5 * dhi[1] && nb[i].length ? own(hug(mul(add(p, mul(nb[i].reduce((a, j) => add(a, pts[j]), [0, 0, 0]), 1 / nb[i].length)), 0.5)), side[i]) : p); // 신 목은 몇 번 더 고르게 편다(혀·고리·패딩이 겹쳐 깃처럼 들쭉날쭉한 것)
    // 정점은 떠 있어도 면 가운데·변 가운데가 발에 닿는 곳(발의 모난 데를 가로지른 면)은 그 면을 더 띄운다
    const DEEP = 0.004, probes = ([a, b, k]) => [[a, b, k], [a, b], [b, k], [k, a]], mid = (m) => mul(m.reduce((sum, i) => add(sum, pts[i]), [0, 0, 0]), 1 / m.length);
    const depth = (x) => { const q = closest(foot, x), d = dist(x, q); return [buried(x) ? -d : d, q]; }; // 겉면까지의 거리(발 속이면 −)와 그 겉의 점
    for (let n = 0; n < 3; n++) for (const t of tris) for (const m of probes(t)) {
      const x = mid(m), [d, q] = depth(x), need = g.gap[0] / 2 - d;
      if (need > 0 && d > -DEEP) { const dir = norm(d < 0 ? sub(q, x) : sub(x, q)); for (const i of m) pts[i] = add(pts[i], mul(dir, need)); } // 가로지른 깊이는 몇 mm 다. 더 깊으면 밀어도 뿔처럼 솟기만 한다(아래에서 버린다)
    }
    pts = pts.map((p, i) => own(p, side[i]));
    tris = tris.filter((t) => probes(t).filter((m) => depth(mid(m))[0] < -DEEP).length < 2); // 발을 가로질러 지나는 면(신 목을 막은 면)을 버린다. 한 군데만 살짝 걸친 면까지 버리면 그 자리가 찢어진 틈으로 보인다
  }
  pts = pts.map((p) => [p[0], Math.max(-g.sole[2], p[1]), p[2]]);
  const n = pts.length;
  pts = [...pts, ...pts.map((p) => [-p[0], p[1], p[2]])]; tris = [...tris, ...tris.map(([a, b, k]) => [a + n, k + n, b + n])];
  // 가중치: 그 발 다리의 가장 가까운 정점 것을 옮기고 이웃과 한 번 섞는다(경계에서 꺾이지 않게). 건너편 다리 것을 집으면 두 다리가 엇갈릴 때 가운데 벽이 길게 늘어난다
  const legs = [true, false].map((left) => { const from = c.kind("leg").filter((k) => k.left === left).flatMap((k) => k.verts); return [from, from.map(c.at)]; }), nb = neighbors(pts.length, tris);
  const near = pts.map((p, v) => { const [from, fromP] = legs[v < n ? 0 : 1]; let best = Infinity, w = 0; fromP.forEach((q, i) => { const d = dist(p, q); if (d < best) { best = d; w = from[i]; } }); return [0, 1, 2, 3].map((k) => [c.J[w * 4 + k], c.W[w * 4 + k]]).filter((x) => x[1] > 0); });
  const wts = near.map((m, i) => { const sum = new Map(m); for (const j of nb[i]) for (const [b, w] of near[j]) sum.set(b, (sum.get(b) || 0) + w); const top = [...sum].sort((x, y) => y[1] - x[1]).slice(0, 4), tot = top.reduce((x, y) => x + y[1], 0); return top.map(([b, w]) => [b, w / tot]); });
  return { pts, n, tris, wts };
}
/** 맞춘 신 → 메시. UV 는 flat(일반형 왼발에 신긴 자리)을 발 둘레로 편 것: 가로 = 신 가운데 축을 도는 각도(앞코 0.5, 이음새는 뒤축), 세로 = 높이. 이음새를 건너는 면은 한 바퀴 더한 자리(u + 1)의 정점을 따로 쓴다 */
function unwrap(f, flat) {
  const [lo, hi] = bbox(flat), M = 0.02, U = flat.map((p) => 0.5 + Math.atan2(p[0] - (lo[0] + hi[0]) / 2, p[2] - (lo[2] + hi[2]) / 2) / (2 * Math.PI)), u = (i) => U[i % flat.length];
  const ids = new Map(), V = [], idx = [], id = (i, turn) => { const k = i * 2 + turn; if (!ids.has(k)) { ids.set(k, V.length); V.push([i, turn]); } return ids.get(k); };
  for (const t of f.tris) { const seam = Math.max(...t.map(u)) - Math.min(...t.map(u)) > 0.5; for (const i of t) idx.push(id(i, seam && u(i) < 0.5 ? 1 : 0)); }
  return { idx, pos: V.map(([i]) => f.pts[i]), wts: V.map(([i]) => f.wts[i]), uv: V.map(([i, turn]) => [u(i) + turn, M + (1 - (flat[i % flat.length][1] - lo[1]) / (hi[1] - lo[1])) * (1 - 2 * M)]) };
}

/** 고양이 glb 의 뼈대·스킨은 그대로 두고 메시만 옷({ pos, uv, wts, idx })으로 바꿔 쓴다 → 삼각형 수 */
async function write(g, c, m, file) {
  assert(m.pos.length < 65536 && m.pos.every((p) => p.every(Number.isFinite)) && m.wts.every((w) => Math.abs(w.reduce((x, y) => x + y[1], 0) - 1) < 1e-6), "자리·가중치가 깨졌다");
  // 법선: 같은 자리 정점(UV 이음새)은 함께 써서 이음새에 명암 줄이 생기지 않게
  const key = (p) => p.map((x) => Math.round(x * 1e6)).join(","), nor = new Map();
  for (let t = 0; t < m.idx.length; t += 3) { const [a, b, k] = [0, 1, 2].map((e) => m.pos[m.idx[t + e]]), n = cross(sub(b, a), sub(k, a)); for (const p of [a, b, k]) nor.set(key(p), add(nor.get(key(p)) || [0, 0, 0], n)); }
  const doc = cloneDocument(c.doc).setLogger(new Logger(Logger.Verbosity.WARN)), R = doc.getRoot(), buf = R.listBuffers()[0], node = R.listNodes().find((n) => n.getMesh()), acc = (type, arr) => doc.createAccessor().setType(type).setArray(arr).setBuffer(buf);
  for (const a of R.listAnimations()) { for (const x of [...a.listChannels(), ...a.listSamplers()]) x.dispose(); a.dispose(); } // 동작은 고양이 glb 것을 쓴다. 채널·샘플러까지 지워야 키 데이터가 파일에 남지 않는다
  const T = STRIPES ? 512 : 64, px = Buffer.alloc(T * T * 3), rgb = (hex) => [1, 3, 5].map((k) => parseInt(hex.slice(k, k + 2), 16));
  // 시험 무늬: 가로줄 8(위 반과 아래 반이 같은 무늬) + 세로줄 18(짝수라 둘레 이음새에서 이어진다)
  const stripe = (x, y) => (Math.floor(y / T * 8) % 2 ? (Math.floor(x / T * 18) % 2 ? "#ffffff" : "#e4574c") : (Math.floor(x / T * 18) % 2 ? "#3d4f7a" : "#f3c64b"));
  for (let y = 0; y < T; y++) for (let x = 0; x < T; x++) px.set(rgb(STRIPES ? stripe(x, y) : g.sole && 1 - (y + 0.5) / T < g.sole[0] ? g.sole[1] : g.color), (y * T + x) * 3);
  const tex = doc.createTexture(g.name).setImage(await sharp(px, { raw: { width: T, height: T, channels: 3 } }).webp({ lossless: true }).toBuffer()).setMimeType("image/webp");
  const prim = doc.createPrimitive().setMaterial(doc.createMaterial(g.name).setRoughnessFactor(1).setMetallicFactor(0).setDoubleSided(true).setBaseColorTexture(tex)).setIndices(acc("SCALAR", new Uint16Array(m.idx)))
    .setAttribute("POSITION", acc("VEC3", new Float32Array(m.pos.flat()))).setAttribute("NORMAL", acc("VEC3", new Float32Array(m.pos.flatMap((p) => norm(nor.get(key(p))))))).setAttribute("TEXCOORD_0", acc("VEC2", new Float32Array(m.uv.flat())))
    .setAttribute("JOINTS_0", acc("VEC4", new Uint8Array(m.wts.flatMap((w) => [0, 1, 2, 3].map((k) => w[k]?.[0] ?? 0))))).setAttribute("WEIGHTS_0", acc("VEC4", new Float32Array(m.wts.flatMap((w) => [0, 1, 2, 3].map((k) => w[k]?.[1] ?? 0)))));
  node.setName(g.name).setExtras(g.sole ? { meowWear: { sole: g.sole[2] } } : {}).setMesh(doc.createMesh(g.name).addPrimitive(prim));
  await doc.transform(prune());
  await io.write(file, doc);
  return m.idx.length / 3;
}

fs.mkdirSync(OUT, { recursive: true });
const shoe = await source(SNEAKER), lines = { tshirt: [], shorts: [], sneaker: [] };
let flat; // 운동화 UV 를 낼 모습: 첫 체형(일반형)의 왼발에 신긴 신. 네 체형이 이 UV 를 같이 쓴다
for (const v of Object.keys(VARIANTS)) {
  const c = await cat(v), parts = build(VARIANTS[v]).parts, part = (name) => parts.find((p) => p.name === name);
  for (const [name, s] of Object.entries(SHELLS)) { const n = await write({ name, color: s.color }, c, s.make(c, part), path.join(OUT, `${name}_${v}.glb`)); assert(n <= 3000, `${name} 가 삼각형 3000 을 넘는다`); lines[name].push(`${v} ${n}`); }
  const f = fit(SNEAKER, shoe, c); flat ??= f.pts.slice(0, f.n);
  lines.sneaker.push(`${v} ${await write(SNEAKER, c, unwrap(f, flat), path.join(OUT, `sneaker_${v}.glb`))}`);
}
for (const [name, l] of Object.entries(lines)) console.log(`${name}: 삼각형 ${l.join(" · ")}`);
