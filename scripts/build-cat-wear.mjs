// 고양이 옷 기본 목형(티셔츠·반바지·운동화)을 Tripo 원본에서 체형 4개에 맞춰 만든다 → ui/office/models/cats/ai/wear/<옷>_<체형>.glb
//   node scripts/build-cat-wear.mjs <Tripo 원본 폴더> [--raw <폴더>] [--stripes <폴더>]
//     원본 폴더: tshirt.glb · shorts.glb · sneaker.glb — `node scripts/tripo.mjs text "…"` 로 받은 것(40MB 씩이라 저장소에 넣지 않는다)
//     --raw <폴더>: 몸에서 띄우지 않고 크기·자리만 맞춘 것을 그 폴더에 쓴다(check-cat-poses.mjs --wear 로 맞추기 전/후를 견줄 때)
//     --stripes <폴더>: 단색 대신 줄무늬 시험 그림을 입혀 그 폴더에 쓴다(앞·뒤판이 만나는 옆선에서 무늬가 어긋나는지 볼 때)
// 앱과의 약속: 옷 glb 는 그 체형 고양이 glb 의 뼈대·스킨(뼈 순서·역바인드)을 그대로 담는다 → 옷 메시를 고양이 뼈대에 걸면 동작을 따라간다.
//   운동화는 밑창이 발바닥 아래(y < 0)로 내려간다 → 신기면 메시 노드 extras.meowWear.sole(m) 만큼 고양이를 올려야 바닥에 묻히지 않는다.
//   UV 는 일반형에 입힌 옷을 앞·뒤에서 본 그대로의 판 두 장(그림 왼쪽 반 = 앞, 오른쪽 반 = 뒤. 운동화는 바깥 옆·안쪽 옆)이고 네 체형이 같다 → 무늬 그림 한 장이 어느 체형에나 맞는다.
// 순서: 원본을 정면 +Z 로 돌리고 안감을 버린 뒤 줄이고 작은 구멍을 메운다 → 체형의 몸 상자에 맞춰 늘인다 → 몸 겉면에서 gap 만큼 띄운다 → 몸을 가로지르는 면을 버린다 → 겉에 드러난 가장 가까운 몸 정점의 가중치를 옮긴다
// 맞춘 결과는 node scripts/check-cat-poses.mjs --wear (동작마다 몸이 옷을 뚫는 정도)와 scripts/blender/render-cat.py (옷을 입힌 그림)로 본다
import path from "node:path";
import fs from "node:fs";
import assert from "node:assert";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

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
const HOLE = 0.25; // 메울 구멍의 둘레 한계(원본 좌표: 옷의 가장 긴 변이 1). 목·소매·바짓단·신 목은 이보다 훨씬 크다
const BODIES = ["korean_cheese", "scottish_fold", "persian", "munchkin"];

const add = (a, b) => [a[0] + b[0], a[1] + b[1], a[2] + b[2]], sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]], mul = (a, s) => [a[0] * s, a[1] * s, a[2] * s];
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2], cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const dist = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]), norm = (v) => mul(v, 1 / (Math.hypot(...v) || 1));
const smooth = (e0, e1, x) => { const t = Math.max(0, Math.min(1, (x - e0) / (e1 - e0))); return t * t * (3 - 2 * t); };
const bbox = (pts) => pts.reduce(([lo, hi], p) => [lo.map((v, k) => Math.min(v, p[k])), hi.map((v, k) => Math.max(v, p[k]))], [[1e9, 1e9, 1e9], [-1e9, -1e9, -1e9]]);
const pad = ([lo, hi], d) => [lo.map((v) => v - d), hi.map((v) => v + d)];

/**
 * 옷마다 — 원본 쪽(정면 +Z 로 돌린 뒤의 좌표, 가장 긴 변이 1): file, tris 목표 삼각형 수, spine 옷의 속심(선분들, 또는 자리마다 선분들을 주는 식. 면이 속심을 등지면 겉감, 보면 안감 → 안감을 버린다),
 *   srcX 기준 상자의 x 반너비를 좁힐 때(티셔츠: 소매를 뺀 몸통), uv 펼쳐 볼 축(2 = 앞뒤, 0 = 좌우).
 *   고양이 쪽(키 1, m): on 맞출 몸 조각, bones 몸 속에 든 천을 밀어낼 때 등질 뼈, dst(c) 기준 상자가 갈 몸의 상자, gap 몸에서 띄우는 [최소, 최대],
 *   mirror 왼쪽 것을 만들어 오른쪽에 거울로 하나 더, color 기본 색, sole 밑창 [그림에서 차지하는 높이 비율, 색, 두께 m — 발바닥(y 0) 아래로 이만큼 내려간다]
 * 겹치는 곳(허리)에서 티셔츠가 반바지 밖에 오도록 gap 을 서로 떼어 둔다
 */
const WEAR = {
  tshirt: { // 원본: 몸통이 짧고, 끝으로 갈수록 넓어지는 소매가 옆으로 뻗은 옷
    file: "tshirt.glb", tris: 3000, uv: 2, color: "#6aa9e0", on: ["body", "arm"], bones: [["Hips", "Neck"], ["LeftArm", "LeftHand"], ["RightArm", "RightHand"]], gap: [0.010, 0.020],
    spine: (p) => [Math.abs(p[0]) < 0.25 || p[1] < -0.1 ? [[0, -1, 0], [0, 1, 0]] : [[0, 0.07, -0.06], [Math.sign(p[0]), 0.07, -0.06]]], // 몸통 축 / 소매 축. 가까운 쪽으로 고르면 소매 밑 옆구리 천이 소매 축을 보고 안감으로 몰린다 → 자리로 가른다
    srcX: 0.22,
    dst: (c) => { const y0 = c.joint.Hips[1] + 0.07, y1 = c.joint.Neck[1] + 0.02, [lo, hi] = pad(c.box(["body"], y0, y1), 0.01); return [[lo[0], y0, lo[2]], [hi[0], y1, hi[2]]]; },
    sleeve: { w: (p) => smooth(0.22, 0.28, Math.abs(p[0])), pivot: [0.22, 0.085, -0.06], tip: [0.5, 0.05, -0.06], len: 0.55 }, // w 원본의 그 점이 소매인 정도(0 몸통 ~ 1 소매), pivot → tip 소매 축, len 길이 배율
  },
  shorts: { // 다리가 짧은 체형은 바짓단·신 높이도 낮다(엉덩이 뼈 높이에 비례)
    file: "shorts.glb", tris: 2500, uv: 2, color: "#3d4f7a", on: ["body", "leg"], bones: [["LeftUpLeg", "LeftFoot"], ["RightUpLeg", "RightFoot"]], gap: [0.004, 0.009], // 골반 뼈는 넣지 않는다: 가랑이 천이 그쪽을 등지고 다리 속을 타고 발까지 내려간다
    spine: [[[0, 0, 0], [0, 1, 0]], [[0.25, -1, 0], [0.25, 0, 0]], [[-0.25, -1, 0], [-0.25, 0, 0]]],
    dst: (c) => { const y0 = c.joint.Hips[1] * 0.72, y1 = c.joint.Hips[1] + 0.085, [lo, hi] = pad(c.box(["leg"], y0, y1), 0.008); return [[lo[0], y0, lo[2]], [hi[0], y1, hi[2]]]; },
  },
  sneaker: {
    file: "sneaker.glb", tris: 1400, uv: 0, color: "#e4574c", sole: [0.26, "#f4f1ea", 0.012], on: ["leg"], bones: [["LeftUpLeg", "LeftFoot"]], gap: [0.006, 0.05], mirror: true,
    dst: (c) => { const y1 = c.joint.Hips[1] * 0.55, [lo, hi] = c.box(["leg"], 0, y1, 1); return [[lo[0] - 0.004, -0.012, lo[2] - 0.008], [hi[0] + 0.006, y1, hi[2] + 0.035]]; },
  },
};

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
/** 선분들 위에서 p 에 가장 가까운 점 */
const onSegs = (p, segs) => segs.map(([a, b]) => { const e = sub(b, a); return add(a, mul(e, Math.max(0, Math.min(1, dot(sub(p, a), e) / dot(e, e))))); }).sort((x, y) => dist(p, x) - dist(p, y))[0];

/** 고양이 glb: 이어진 조각(몸·팔·다리…)마다 삼각형·정점, 뼈 자리 */
async function cat(v) {
  const doc = await io.read(path.join(CATS, v + ".glb")), R = doc.getRoot(), skin = R.listSkins()[0], names = skin.listJoints().map((j) => j.getName().replace("mixamorig:", ""));
  const prim = R.listMeshes()[0].listPrimitives()[0], P = prim.getAttribute("POSITION").getArray(), J = prim.getAttribute("JOINTS_0").getArray(), W = prim.getAttribute("WEIGHTS_0").getArray(), I = prim.getIndices().getArray(), nv = P.length / 3;
  const at = (i) => [P[i * 3], P[i * 3 + 1], P[i * 3 + 2]];
  const wid = new Int32Array(nv), wmap = new Map(); for (let i = 0; i < nv; i++) { const k = at(i).map((x) => Math.round(x * 1e5) + 0).join(","); if (!wmap.has(k)) wmap.set(k, i); wid[i] = wmap.get(k); }
  const parent = Int32Array.from({ length: nv }, (_, i) => i), find = (x) => { while (parent[x] !== x) x = parent[x] = parent[parent[x]]; return x; };
  for (let t = 0; t < I.length; t += 3) for (let e = 0; e < 3; e++) parent[find(wid[I[t + e]])] = find(wid[I[t + (e + 1) % 3]]);
  const comps = new Map(); for (let i = 0; i < nv; i++) { const r = find(wid[i]); if (!comps.has(r)) comps.set(r, { verts: [], tris: [], bones: new Set() }); const c = comps.get(r); c.verts.push(i); for (let k = 0; k < 4; k++) if (W[i * 4 + k] > 0.05) c.bones.add(names[J[i * 4 + k]]); }
  for (let t = 0; t < I.length; t += 3) comps.get(find(wid[I[t]])).tris.push(tri(at(I[t]), at(I[t + 1]), at(I[t + 2])));
  for (const c of comps.values()) { const has = (re) => [...c.bones].some((b) => re.test(b)); c.kind = has(/(Arm|Hand)$/) ? "arm" : has(/Leg$/) ? "leg" : has(/^tail/) ? "tail" : has(/^(Spine|Hips)/) ? "body" : "head"; c.left = at(c.verts[0])[0] > 0; }
  const all = [...comps.values()];
  /** 그 조각들에서 높이 y0~y1 에 있는 정점의 상자. side = 1 이면 왼쪽(+x) 조각만 */
  const box = (kinds, y0, y1, side) => bbox(all.filter((c) => kinds.includes(c.kind) && (!side || c.left)).flatMap((c) => c.verts.map(at)).filter((p) => p[1] >= y0 && p[1] <= y1));
  return { doc, all, at, J, W, box, joint: Object.fromEntries(skin.listJoints().map((j, i) => [names[i], j.getWorldTranslation()])) };
}

/** 삼각형을 n 개로 줄이고 같은 자리 정점을 하나로 묶는다(이웃을 따라 다듬고 가중치를 퍼뜨릴 때 틈이 나지 않게) */
function reduce(P, I, n) {
  const [S] = MeshoptSimplifier.simplify(I, P, 3, n * 3, 1), ids = new Map(), pts = [], tris = [];
  const id = (i) => { const p = [P[i * 3], P[i * 3 + 1], P[i * 3 + 2]], k = p.map((x) => Math.round(x * 1e6)).join(","); if (!ids.has(k)) { ids.set(k, pts.length); pts.push(p); } return ids.get(k); };
  for (let t = 0; t < S.length; t += 3) { const v = [id(S[t]), id(S[t + 1]), id(S[t + 2])]; if (v[0] !== v[1] && v[1] !== v[2] && v[0] !== v[2]) tris.push(v); }
  return { pts, tris };
}
const faceN = (pts, [a, b, c]) => cross(sub(pts[b], pts[a]), sub(pts[c], pts[a]));

/** Tripo 원본 → 겉감만 남겨 줄인 메시: pts(원본 좌표), tris [i, j, k, 판] (판 0 = 앞/바깥, 1 = 뒤/안: UV 에서 놓일 쪽) */
async function source(g) {
  const prim = (await io.read(path.join(SRC, g.file))).getRoot().listMeshes()[0].listPrimitives()[0], P0 = prim.getAttribute("POSITION").getArray();
  const P = new Float32Array(P0.length); for (let i = 0; i < P.length; i += 3) { P[i] = -P0[i + 2]; P[i + 1] = P0[i + 1]; P[i + 2] = P0[i]; } // Tripo 는 +X 를 정면으로 내보낸다
  await MeshoptSimplifier.ready;
  let { pts, tris } = reduce(P, new Uint32Array(prim.getIndices().getArray()), 40000); // 먼저 잔주름이 사라질 만큼만 줄인다: 원본 그대로면 면 방향이 들쭉날쭉해 겉감·안감이 얼룩덜룩 갈린다
  if (g.spine) {
    tris = tris.filter((t) => { const cen = mul(add(add(pts[t[0]], pts[t[1]]), pts[t[2]]), 1 / 3), q = onSegs(cen, typeof g.spine === "function" ? g.spine(cen) : g.spine); return dot(faceN(pts, t), sub(cen, q)) > 0; });
    // 떨어져 남은 부스러기(안감 가장자리 조각)는 버린다: 가장 큰 덩어리의 1/20 은 돼야 남긴다(소매가 몸통과 따로 떨어진 덩어리인 원본도 있다)
    const parent = pts.map((_, i) => i), find = (x) => { while (parent[x] !== x) x = parent[x] = parent[parent[x]]; return x; }, size = new Map();
    for (const [a, b, c] of tris) { parent[find(a)] = find(b); parent[find(b)] = find(c); }
    for (const t of tris) size.set(find(t[0]), (size.get(find(t[0])) || 0) + 1);
    const big = Math.max(...size.values()) / 20; tris = tris.filter((t) => size.get(find(t[0])) >= big);
  }
  ({ pts, tris } = reduce(Float32Array.from(pts.flat()), Uint32Array.from(tris.flat()), g.tris));
  // 작은 구멍(끈 구멍, 안감을 버리다 난 틈)은 메운다: 한쪽 면만 있는 모서리를 따라 한 바퀴 돌아 둘레가 짧으면 가운데 점과 부채꼴로 잇는다
  const edge = new Set(tris.flatMap(([a, b, c]) => [a + "," + b, b + "," + c, c + "," + a])), next = new Map(), done = new Set();
  for (const k of edge) { const [a, b] = k.split(",").map(Number); if (!edge.has(b + "," + a)) next.set(b, a); } // 구멍을 도는 방향(면의 모서리와 반대)
  for (const start of next.keys()) {
    const loop = []; for (let v = start; v !== undefined && !done.has(v) && loop.length < 40; v = next.get(v)) { done.add(v); loop.push(v); }
    if (loop.length < 3 || next.get(loop.at(-1)) !== start || loop.reduce((sum, v, i) => sum + dist(pts[v], pts[loop[(i + 1) % loop.length]]), 0) > HOLE) continue;
    const c = pts.push(mul(loop.reduce((sum, v) => add(sum, pts[v]), [0, 0, 0]), 1 / loop.length)) - 1; loop.forEach((v, i) => tris.push([v, loop[(i + 1) % loop.length], c]));
  }
  // 펼칠 판: 면이 보는 쪽으로 정하되, 옆선에서 삼각형 하나씩 들쭉날쭉하지 않게 이웃 면들의 다수를 따르기를 몇 번 한다
  let panel = tris.map((t) => (faceN(pts, t)[g.uv] >= 0 ? 0 : 1)); const byEdge = new Map();
  tris.forEach(([a, b, c], t) => { for (const [x, y] of [[a, b], [b, c], [c, a]]) { const k = Math.min(x, y) + "," + Math.max(x, y); byEdge.set(k, [...(byEdge.get(k) || []), t]); } });
  const around = tris.map(([a, b, c], t) => [[a, b], [b, c], [c, a]].flatMap(([x, y]) => byEdge.get(Math.min(x, y) + "," + Math.max(x, y)).filter((o) => o !== t)));
  for (let n = 0; n < 8; n++) panel = panel.map((p, t) => { const back = around[t].reduce((sum, o) => sum + panel[o], 0); return back * 2 > around[t].length ? 1 : back * 2 < around[t].length ? 0 : p; });
  tris = tris.map((t, i) => [...t, panel[i]]);
  return { pts, tris, box: bbox(pts) };
}

const neighbors = (n, tris) => { const nb = Array.from({ length: n }, () => new Set()); for (const [a, b, c] of tris) { nb[a].add(b).add(c); nb[b].add(a).add(c); nb[c].add(a).add(b); } return nb.map((s) => [...s]); };

/** 원본 메시를 체형 c 에 입힌다 → 자리·삼각형·가중치 */
function fit(g, s, c) {
  const [slo, shi] = g.srcX ? [[-g.srcX, s.box[0][1], s.box[0][2]], [g.srcX, s.box[1][1], s.box[1][2]]] : s.box, [dlo, dhi] = g.dst(c);
  const place = (p) => p.map((x, k) => dlo[k] + (x - slo[k]) / (shi[k] - slo[k]) * (dhi[k] - dlo[k]));
  let pts = s.pts.map(place), tris = s.tris;
  const sleeve = g.sleeve && s.pts.map(g.sleeve.w), side = pts.map((p) => Math.sign(p[0]));
  if (g.sleeve) { // 원본 소매는 옆으로 뻗고 고양이 팔은 아래로 늘어진다 → 어깨를 축으로 팔 방향까지 돌려 어깨 뼈 자리에 건다
    const piv = place(g.sleeve.pivot), d = sub(place(g.sleeve.tip), piv), arm = sub(c.joint.LeftForeArm, c.joint.LeftArm), th = Math.atan2(arm[1], arm[0]) - Math.atan2(d[1], d[0]), cs = Math.cos(th), sn = Math.sin(th);
    pts = pts.map((p, i) => { const w = sleeve[i], sx = Math.sign(p[0]), x = (p[0] * sx - piv[0]) * g.sleeve.len, y = p[1] - piv[1]; return [p[0] + w * sx * (c.joint.LeftArm[0] + x * cs - y * sn - p[0] * sx), p[1] + w * (c.joint.LeftArm[1] + x * sn + y * cs - p[1]), p[2] + w * (c.joint.LeftArm[2] - piv[2])]; });
  }
  /** 몸 조각 묶음: 그 안인가, 그 겉면(서로의 속에 든 면 — 몸통에 꽂힌 팔다리 뿌리 — 은 뺀다) */
  const group = (kinds) => { const ks = c.all.filter((k) => kinds.includes(k.kind) && (!g.mirror || k.left)); return { buried: (p) => ks.some((k) => inside(k.tris, p)), surf: ks.flatMap((k) => k.tris.filter((t) => !ks.some((o) => o !== k && inside(o.tris, t.cen)))) }; };
  if (!RAW) {
    // 티셔츠는 몸통 천을 몸에, 소매를 팔에 따로 맞춘다: 한데 맞추면 팔에 덮인 옆구리 천이 팔 바깥까지 밀려 나온다
    const all = group(g.on), body = g.sleeve && group(["body"]), arm = g.sleeve && group(["arm"]);
    const bones = g.bones.map(([a, b]) => [c.joint[a], c.joint[b]]);
    /** 옷의 왼쪽 반은 몸 왼쪽에 머문다: 맞붙은 두 다리 사이의 천이 건너편 다리 속으로(또는 뚫고 그 바깥까지) 가지 않게 가운데 면에서 멈춘다 */
    const own = (p, sx) => [sx * Math.max(0, sx * p[0]), p[1], p[2]];
    /** 가장 가까운 겉면에서 gap 안에 들게 당기거나 민다. 속에 든 점은 그 겉으로 꺼내 최소만큼 띄운다 */
    const hug = (t, p) => { const q = closest(t.surf, p), d = dist(p, q) || 1; return t.buried(p) ? add(q, mul(sub(q, p), g.gap[0] / d)) : add(q, mul(sub(p, q), Math.min(g.gap[1], Math.max(g.gap[0], d)) / d)); };
    /** 몸 속에 든 점은 먼저 뼈에서 멀어지는 쪽으로 몸 밖까지 밀어낸다(가까운 겉으로 꺼내면 팔보다 가는 소매가 한쪽으로 쏠려 납작해진다) */
    const wrapOn = (t, p, sx) => { if (t.buried(p)) { const dir = norm(sub(p, onSegs(p, bones))); for (let n = 0; n < 100 && t.buried(p) && sx * p[0] >= 0; n++) p = add(p, mul(dir, 0.002)); } return own(hug(t, p), sx); };
    const mine = (i) => (!sleeve ? all : sleeve[i] < 0.5 ? body : arm), wrap = (p, i) => wrapOn(mine(i), p, side[i]);
    const nb = neighbors(pts.length, tris);
    pts = pts.map(wrap);
    for (let n = 0; n < 2; n++) pts = pts.map((p, i) => nb[i].length ? mul(add(p, mul(nb[i].reduce((a, j) => add(a, pts[j]), [0, 0, 0]), 1 / nb[i].length)), 0.5) : p); // 접힌 곳을 편다
    // 끝으로 몸 전체에 대어 본다. 티셔츠에서 남의 조각 속에 든 천(팔에 덮인 옆구리, 몸통에 묻힌 소매 밑)은 제 조각에 바짝 붙여 그대로 둔다: 쉬는 자세에서는 가려져 있다가 팔을 들면 드러나는 천이다(버리면 그 자리가 구멍이 된다)
    pts = pts.map(wrap).map((p, i) => { const other = sleeve && (sleeve[i] < 0.5 ? arm : body); if (!other || !other.buried(p)) return own(hug(all, p), side[i]); const q = closest(mine(i).surf, p); return add(q, mul(norm(sub(p, q)), g.gap[0])); });
    // 정점은 떠 있어도 면 가운데·변 가운데가 몸에 닿는 곳(몸의 모난 데를 가로지른 면)은 그 면을 더 띄운다
    const DEEP = 0.004, probes = ([a, b, k]) => [[a, b, k], [a, b], [b, k], [k, a]], mid = (m) => mul(m.reduce((sum, i) => add(sum, pts[i]), [0, 0, 0]), 1 / m.length);
    const depth = (x) => { const q = closest(all.surf, x), d = dist(x, q); return [all.buried(x) ? -d : d, q]; }; // 겉면까지의 거리(몸 속이면 −)와 그 겉의 점
    for (let n = 0; n < 3; n++) for (const t of tris) for (const m of probes(t)) {
      const x = mid(m), [d, q] = depth(x), need = g.gap[0] / 2 - d;
      if (need > 0 && d > -DEEP) { const dir = norm(d < 0 ? sub(q, x) : sub(x, q)); for (const i of m) pts[i] = add(pts[i], mul(dir, need)); } // 가로지른 깊이는 몇 mm 다. 더 깊으면 밀어도 뿔처럼 솟기만 한다(아래에서 버린다)
    }
    pts = pts.map((p, i) => own(p, side[i]));
    if (!sleeve) tris = tris.filter((t) => probes(t).filter((m) => depth(mid(m))[0] < -DEEP).length < 2); // 몸을 가로질러 지나는 면(가랑이 골에 낀 천, 신 목을 막은 면)을 버린다. 한 군데만 살짝 걸친 면까지 버리면 그 자리가 찢어진 틈으로 보인다
  }
  if (g.sole) pts = pts.map((p) => [p[0], Math.max(-g.sole[2], p[1]), p[2]]);
  const n = pts.length; // 거울로 늘리기 전 정점 수
  if (g.mirror) { pts = [...pts, ...pts.map((p) => [-p[0], p[1], p[2]])]; tris = [...tris, ...tris.map(([a, b, k, panel]) => [a + n, k + n, b + n, panel])]; }
  // 가중치: 겉에 드러난 가장 가까운 몸 정점 것을 옮기고 이웃과 한 번 섞는다(경계에서 옷이 꺾이지 않게). 속에 든 정점(몸통에 꽂힌 팔 뿌리)은 뺀다. 티셔츠는 자리 맞출 때처럼 몸통 천은 몸에서, 소매는 팔에서
  const nearest = (kinds) => { const skin = c.all.filter((k) => kinds.includes(k.kind)), from = skin.flatMap((k) => k.verts.filter((i) => !skin.some((o) => o !== k && inside(o.tris, c.at(i))))), fromP = from.map(c.at); return (p) => { let best = Infinity, w = 0; fromP.forEach((q, i) => { const d = dist(p, q); if (d < best) { best = d; w = from[i]; } }); return [0, 1, 2, 3].map((k) => [c.J[w * 4 + k], c.W[w * 4 + k]]); }; };
  const nb = neighbors(pts.length, tris), any = !sleeve && nearest(g.on), ofBody = sleeve && nearest(["body"]), ofArm = sleeve && nearest(["arm"]);
  const near = pts.map((p, i) => { const m = new Map(), put = (list, f) => { for (const [b, w] of list) if (w * f > 0) m.set(b, (m.get(b) || 0) + w * f); }; if (sleeve) { put(ofBody(p), 1 - sleeve[i]); put(ofArm(p), sleeve[i]); } else put(any(p), 1); return m; });
  const wts = near.map((m, i) => { const sum = new Map(m); for (const j of nb[i]) for (const [b, w] of near[j]) sum.set(b, (sum.get(b) || 0) + w); const top = [...sum].sort((x, y) => y[1] - x[1]).slice(0, 4), tot = top.reduce((x, y) => x + y[1], 0); return top.map(([b, w]) => [b, w / tot]); });
  assert(pts.every((p) => p.every(Number.isFinite)) && wts.every((w) => Math.abs(w.reduce((x, y) => x + y[1], 0) - 1) < 1e-6), "자리·가중치가 깨졌다");
  return { pts, n, tris, wts };
}

/** 고양이 glb 의 뼈대·스킨은 그대로 두고 메시만 옷으로 바꿔 쓴다 */
async function write(g, flat, c, f, file) {
  // 정점을 (자리, 판) 마다 하나씩: 앞판·뒷판의 경계는 UV 가 달라 갈라진다
  const ids = new Map(), V = [], idx = [], id = (i, panel) => { const k = i * 2 + panel; if (!ids.has(k)) { ids.set(k, V.length); V.push([i, panel]); } return ids.get(k); };
  const nor = f.pts.map(() => [0, 0, 0]);
  for (const [a, b, k, panel] of f.tris) { idx.push(id(a, panel), id(b, panel), id(k, panel)); const n = cross(sub(f.pts[b], f.pts[a]), sub(f.pts[k], f.pts[a])); for (const i of [a, b, k]) nor[i] = add(nor[i], n); }
  assert(V.length < 65536 && idx.length / 3 <= g.tris * (g.mirror ? 2.2 : 1.1), "옷 메시가 너무 크다"); // 구멍을 메운 만큼은 목표를 넘을 수 있다
  const [lo, hi] = bbox(flat), ua = 2 - g.uv, M = 0.02; // 펼치는 축이 z 면 가로는 x, x 면 가로는 z. 세로는 늘 y
  const uv = V.flatMap(([i, panel]) => { const p = flat[i % flat.length], a = (p[ua] - lo[ua]) / (hi[ua] - lo[ua]), b = (p[1] - lo[1]) / (hi[1] - lo[1]), u = (g.uv === 2) === (panel === 0) ? a : 1 - a; return [(panel + M + u * (1 - 2 * M)) / 2, M + (1 - b) * (1 - 2 * M)]; }); // 판을 그 판이 보이는 쪽에서 본 모습으로
  const doc = cloneDocument(c.doc).setLogger(new Logger(Logger.Verbosity.WARN)), R = doc.getRoot(), buf = R.listBuffers()[0], node = R.listNodes().find((n) => n.getMesh()), acc = (type, arr) => doc.createAccessor().setType(type).setArray(arr).setBuffer(buf);
  for (const a of R.listAnimations()) { for (const x of [...a.listChannels(), ...a.listSamplers()]) x.dispose(); a.dispose(); } // 동작은 고양이 glb 것을 쓴다. 채널·샘플러까지 지워야 키 데이터가 파일에 남지 않는다
  const T = STRIPES ? 512 : 64, px = Buffer.alloc(T * T * 3), rgb = (hex) => [1, 3, 5].map((k) => parseInt(hex.slice(k, k + 2), 16));
  // 시험 무늬: 가로줄 8 + 판마다 세로줄 9(홀수라야 앞판 오른쪽 끝과 뒤판 왼쪽 끝의 줄 색이 같다 — 옆선에서 이어져 보이면 UV 가 맞는 것)
  const stripe = (x, y) => (Math.floor(y / T * 8) % 2 ? (Math.floor((x % (T / 2)) / (T / 2) * 9) % 2 ? "#ffffff" : "#e4574c") : (Math.floor((x % (T / 2)) / (T / 2) * 9) % 2 ? "#3d4f7a" : "#f3c64b"));
  for (let y = 0; y < T; y++) for (let x = 0; x < T; x++) px.set(rgb(STRIPES ? stripe(x, y) : g.sole && 1 - (y + 0.5) / T < g.sole[0] ? g.sole[1] : g.color), (y * T + x) * 3);
  const tex = doc.createTexture(g.name).setImage(await sharp(px, { raw: { width: T, height: T, channels: 3 } }).webp({ lossless: true }).toBuffer()).setMimeType("image/webp");
  const prim = doc.createPrimitive().setMaterial(doc.createMaterial(g.name).setRoughnessFactor(1).setMetallicFactor(0).setDoubleSided(true).setBaseColorTexture(tex)).setIndices(acc("SCALAR", new Uint16Array(idx)))
    .setAttribute("POSITION", acc("VEC3", new Float32Array(V.flatMap(([i]) => f.pts[i])))).setAttribute("NORMAL", acc("VEC3", new Float32Array(V.flatMap(([i]) => norm(nor[i]))))).setAttribute("TEXCOORD_0", acc("VEC2", new Float32Array(uv)))
    .setAttribute("JOINTS_0", acc("VEC4", new Uint8Array(V.flatMap(([i]) => [0, 1, 2, 3].map((k) => f.wts[i][k]?.[0] ?? 0))))).setAttribute("WEIGHTS_0", acc("VEC4", new Float32Array(V.flatMap(([i]) => [0, 1, 2, 3].map((k) => f.wts[i][k]?.[1] ?? 0)))));
  node.setName(g.name).setExtras(g.sole ? { meowWear: { sole: g.sole[2] } } : {}).setMesh(doc.createMesh(g.name).addPrimitive(prim));
  await doc.transform(prune());
  await io.write(file, doc);
  return idx.length / 3;
}

fs.mkdirSync(OUT, { recursive: true });
const cats = new Map(); for (const v of BODIES) cats.set(v, await cat(v));
for (const [name, g] of Object.entries(WEAR)) {
  g.name = name;
  const s = await source(g), line = [];
  let flat; // UV 를 낼 모습: 첫 체형(일반형)에 입힌 옷. 네 체형이 이 UV 를 같이 쓴다
  for (const v of BODIES) { const c = cats.get(v), f = fit(g, s, c); flat ??= f.pts.slice(0, f.n); line.push(`${v} ${await write(g, flat, c, f, path.join(OUT, `${name}_${v}.glb`))}`); }
  console.log(`${name}: 원본 ${s.tris.length} 삼각형 → ${line.join(" · ")}`);
}
