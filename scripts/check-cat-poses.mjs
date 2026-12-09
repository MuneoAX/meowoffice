// 고양이 glb(scripts/build-cat-v2.mjs 결과)를 동작마다 스키닝해 자세 문제를 센다. check-cat-glb.mjs 가 쉬는 자세의 메시를 본다면 이건 움직인 뒤를 본다.
//   node scripts/check-cat-poses.mjs [glb…]   (기본: ui/office/models/cats/ai/*.glb)   동작 파일의 15개 동작 × 아홉 프레임. 문제가 있으면 종료 코드 1
//   node scripts/check-cat-poses.mjs --app [--breeds a,b] [--shots <폴더>] [--json <파일>] [--dress]
//       앱(사무실 화면)을 띄워 품종마다 장면(동작 + 소품)을 강제로 재생하고, 그때의 뼈 행렬을 받아 팔이 몸통에 묻히는지 잰다.
//       상자·결재판·노트북·서서 먹기는 앱이 팔을 따로 움직이므로(catmodel.js hookArmIK) 동작 파일만으로는 볼 수 없다.
//       --dress: 옷 세 가지를 입히고, 장면마다 앞·옆·뒤 세 방향에서 크게 찍는다(옷 밖으로 털이 나오는 곳을 눈으로 볼 때. --shots 와 함께)
//       준비: npm i --no-save playwright-core && npx playwright-core install chromium
//   node scripts/check-cat-poses.mjs --wear [폴더]   (기본: ui/office/models/cats/ai/wear)
//       옷(scripts/build-cat-wear.mjs 결과)을 입혀 동작마다 몸이 옷을 뚫고 나오는지 잰다: 몸 정점에서 살 속으로 2.5cm 안에 옷이 있고 바깥쪽에는 없으면 그 정점은 옷 밖으로 나온 것이다
//       (팔을 가슴에 대면 가슴 천이 팔 속에 들어가지만 소매가 그 위를 덮고 있다 — 이런 정점은 보이지 않으니 세지 않는다).
//       비율은 쉬는 자세에서 그 옷에 덮인 몸 정점 수 대비(%), 깊이는 mm. 동작마다 다섯 프레임 가운데 가장 나쁜 값.
//       쉬는 자세 줄만은 덮이지 않은 살까지 모두 센다 — 몸에 맞추지 않은 옷(build-cat-wear.mjs --raw)은 여기서 드러난다
// 재는 것(cm):
//   팔 숨음   한쪽 팔에서, 쉬는 자세 때 겉으로 보이던 정점 가운데 몸통 속으로 들어간 비율(%)과 그 깊이. 두 팔 중 나쁜 쪽
//   다리 틈   다리 윗동이 몸통 밖으로 벌어진 거리(앉을 때 다리가 몸에서 떨어져 뒤가 비치는 것)
//   팔→머리·꼬리→몸   쉬는 자세의 겹침(의도한 이음)보다 더 파고든 깊이
//   바닥   선 동작에서 가장 낮은 점의 높이(뚫으면 −, 뜨면 +). 의자에 앉는 동작은 이 값이 체형과 무관하게 8cm(앱의 sitDrop)여야 좌판에 맞게 앉는다
//   좌우   앉은 동작에서 두 다리의 가장 낮은 점 높이 차
//   늘어남  쉬는 자세 대비 모서리 길이의 최대 배율
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { NodeIO } from "@gltf-transform/core";
import { ALL_EXTENSIONS } from "@gltf-transform/extensions";

const here = path.dirname(fileURLToPath(import.meta.url)), UI = path.join(here, "..", "ui"), DIR = path.join(UI, "office", "models", "cats", "ai");
const argv = process.argv.slice(2), opt = (n) => { const i = argv.indexOf(n); return i < 0 ? "" : argv.splice(i, 2)[1]; }, APP = argv.includes("--app"), DRESS = argv.includes("--dress");
const breedsArg = opt("--breeds"), shots = opt("--shots"), jsonOut = opt("--json"), wearAt = argv.indexOf("--wear"), WEAR = wearAt < 0 ? "" : argv.splice(wearAt, 2)[1] || path.join(DIR, "wear");
// 넘으면 문제로 치는 값(cm, %, 배율). wear = 옷 밖으로 나온 몸 정점 비율(%). 손이 입·얼굴에 닿는 동작은 팔→머리를 보지 않는다
// 누운 동작(잠·뒹굴기·네 발 걷기)은 팔이 몸에 눌려 붙는 것이 자연스러워 한계를 따로 둔다. 늘어남 최대는 앉을 때 다리 윗동 밑면(안 보이는 곳)에서 나온다
const LIMIT = { wear: 15, hide: 20, hideLie: 35, legGap: 0.8, armHead: 2, seat: [7, 9], tailBody: 2, floor: 1.5, lr: 1, stretch: 3.7 }, LIE = /^(sleep|roll|walk4)$/;
const STAND = /^(idle|walk|carry|hold|raise_hand)$/, SIT = /^sit/, CHAIR = /^(sit|sit_type|sit_talk|drink)$/, TOUCH = /^(drink|groom|sleep|roll|walk4)$/;

const io = new NodeIO().registerExtensions(ALL_EXTENSIONS);
const mul4 = (a, b) => { const o = new Array(16).fill(0); for (let c = 0; c < 4; c++) for (let r = 0; r < 4; r++) for (let k = 0; k < 4; k++) o[c * 4 + r] += a[k * 4 + r] * b[c * 4 + k]; return o; };
const trs = (t, q) => { const [x, y, z, w] = q; return [1 - 2 * (y * y + z * z), 2 * (x * y + z * w), 2 * (x * z - y * w), 0, 2 * (x * y - z * w), 1 - 2 * (x * x + z * z), 2 * (y * z + x * w), 0, 2 * (x * z + y * w), 2 * (y * z - x * w), 1 - 2 * (x * x + y * y), 0, t[0], t[1], t[2], 1]; };
const slerp = (a, b, t) => { let d = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]; const bb = d < 0 ? b.map((v) => -v) : b; d = Math.abs(d); if (d > 0.9995) return a.map((v, i) => v + (bb[i] - v) * t); const th = Math.acos(d), s = Math.sin(th); return a.map((v, i) => (v * Math.sin((1 - t) * th) + bb[i] * Math.sin(t * th)) / s); };
const sample = (ch, t) => { const s = ch.getSampler(), T = s.getInput().getArray(), V = s.getOutput().getArray(), n = ch.getTargetPath() === "rotation" ? 4 : 3; if (T.length < 2 || t <= T[0]) return Array.from(V.slice(0, n)); if (t >= T[T.length - 1]) return Array.from(V.slice(V.length - n)); let k = 0; while (k < T.length - 2 && T[k + 1] <= t) k++; const a = Array.from(V.slice(k * n, k * n + n)), b = Array.from(V.slice(k * n + n, k * n + 2 * n)), u = (t - T[k]) / (T[k + 1] - T[k]); return n === 4 ? slerp(a, b, u) : a.map((v, i) => v + (b[i] - v) * u); };

/** glb 하나를 읽어, 뼈 행렬(뼈마다 16칸)을 주면 그 자세를 재는 도구를 만든다 */
async function load(file) {
  const doc = await io.read(file), R = doc.getRoot(), skin = R.listSkins()[0], joints = skin.listJoints(), names = joints.map((j) => j.getName().replace("mixamorig:", "")), ibm = skin.getInverseBindMatrices().getArray();
  const prim = R.listMeshes()[0].listPrimitives()[0], P = prim.getAttribute("POSITION").getArray(), J = prim.getAttribute("JOINTS_0").getArray(), Wt = prim.getAttribute("WEIGHTS_0").getArray(), I = prim.getIndices().getArray(), nv = P.length / 3;
  const pose = (anim, t) => { // 뼈마다 스키닝 행렬(월드 × 역바인드)
    const local = new Map(); if (anim) for (const ch of anim.listChannels()) { const n = ch.getTargetNode(); if (!local.has(n)) local.set(n, {}); local.get(n)[ch.getTargetPath()] = sample(ch, t); }
    const world = new Map(), W = (n) => { if (world.has(n)) return world.get(n); const l = local.get(n) || {}, m = trs(l.translation || n.getTranslation(), l.rotation || n.getRotation()), p = n.getParentNode(), w = p ? mul4(W(p), m) : m; world.set(n, w); return w; };
    return joints.map((j, i) => mul4(W(j), Array.from(ibm.slice(i * 16, i * 16 + 16))));
  };
  const skinTo = (M, P, J, Wt) => { const nv = P.length / 3, out = new Float32Array(nv * 3); for (let i = 0; i < nv; i++) { const x0 = P[i * 3], y0 = P[i * 3 + 1], z0 = P[i * 3 + 2]; let x = 0, y = 0, z = 0; for (let k = 0; k < 4; k++) { const w = Wt[i * 4 + k]; if (!w) continue; const m = M[J[i * 4 + k]]; x += (m[0] * x0 + m[4] * y0 + m[8] * z0 + m[12]) * w; y += (m[1] * x0 + m[5] * y0 + m[9] * z0 + m[13]) * w; z += (m[2] * x0 + m[6] * y0 + m[10] * z0 + m[14]) * w; } out[i * 3] = x; out[i * 3 + 1] = y; out[i * 3 + 2] = z; } return out; }, skinned = (M) => skinTo(M, P, J, Wt);
  // 조각(같은 자리 정점으로 이어진 덩어리)을 뼈로 가른다: 다리·팔·꼬리·몸통·머리
  const wid = new Int32Array(nv), wmap = new Map(); for (let i = 0; i < nv; i++) { const k = [0, 1, 2].map((j) => Math.round(P[i * 3 + j] * 1e5) + 0).join(","); if (!wmap.has(k)) wmap.set(k, i); wid[i] = wmap.get(k); }
  const parent = Int32Array.from({ length: nv }, (_, i) => i), find = (x) => { while (parent[x] !== x) x = parent[x] = parent[parent[x]]; return x; };
  for (let t = 0; t < I.length; t += 3) for (let e = 0; e < 3; e++) parent[find(wid[I[t + e]])] = find(wid[I[t + (e + 1) % 3]]);
  const comps = new Map(); for (let i = 0; i < nv; i++) { const r = find(wid[i]); if (!comps.has(r)) comps.set(r, { verts: [], tris: [], bones: new Set() }); const c = comps.get(r); c.verts.push(i); for (let k = 0; k < 4; k++) if (Wt[i * 4 + k] > 0.05) c.bones.add(names[J[i * 4 + k]]); }
  for (let t = 0; t < I.length; t += 3) comps.get(find(wid[I[t]])).tris.push(t);
  const has = (c, re) => [...c.bones].some((b) => re.test(b)), all = [...comps.values()];
  const legs = all.filter((c) => has(c, /Leg$/)), arms = all.filter((c) => has(c, /(Arm|Hand)$/)), tail = all.filter((c) => has(c, /^tail/));
  const body = all.filter((c) => has(c, /^Spine/) && !has(c, /(Arm|Leg|Hand)$/)).sort((a, b) => b.tris.length - a.tris.length)[0];
  const head = all.filter((c) => c.bones.size === 1 && c.bones.has("Head")).sort((a, b) => b.tris.length - a.tris.length)[0];
  const pt = (S, i) => [S[i * 3], S[i * 3 + 1], S[i * 3 + 2]];
  /** 점이 닫힌 조각 안인가(+x 광선이 홀수 번 지남) */
  const inside = (S, c, p) => { let n = 0; for (const t of c.tris) { const a = pt(S, I[t]), b = pt(S, I[t + 1]), d = pt(S, I[t + 2]); if ((a[1] > p[1]) === (b[1] > p[1]) && (b[1] > p[1]) === (d[1] > p[1])) continue; const e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]], e2 = [d[0] - a[0], d[1] - a[1], d[2] - a[2]], hz = -e2[2], hy = e2[1], det = e1[1] * hz + e1[2] * hy; if (Math.abs(det) < 1e-12) continue; const s = [p[0] - a[0], p[1] - a[1], p[2] - a[2]], u = (s[1] * hz + s[2] * hy) / det; if (u < 0 || u > 1) continue; const q = [s[1] * e1[2] - s[2] * e1[1], s[2] * e1[0] - s[0] * e1[2], s[0] * e1[1] - s[1] * e1[0]], v = q[0] / det; if (v < 0 || u + v > 1) continue; if ((e2[0] * q[0] + e2[1] * q[1] + e2[2] * q[2]) / det > 0) n++; } return n % 2 === 1; };
  /** 점에서 조각 겉면(삼각형들)까지의 거리 */
  const near = (S, c, p) => {
    let best = 1e9;
    for (const t of c.tris) {
      const a = pt(S, I[t]), b = pt(S, I[t + 1]), d = pt(S, I[t + 2]), ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]], ac = [d[0] - a[0], d[1] - a[1], d[2] - a[2]], ap = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
      const dot = (u, v) => u[0] * v[0] + u[1] * v[1] + u[2] * v[2], d00 = dot(ab, ab), d01 = dot(ab, ac), d11 = dot(ac, ac), d20 = dot(ap, ab), d21 = dot(ap, ac), den = d00 * d11 - d01 * d01 || 1e-18;
      // 삼각형 평면의 가장 가까운 점이 삼각형 밖이면 세 변 가운데 가까운 곳으로
      let v = (d11 * d20 - d01 * d21) / den, w = (d00 * d21 - d01 * d20) / den;
      if (v < 0 || w < 0 || v + w > 1) { let q = 1e9; for (const [o, e] of [[a, ab], [a, ac], [b, [d[0] - b[0], d[1] - b[1], d[2] - b[2]]]]) { const r = [p[0] - o[0], p[1] - o[1], p[2] - o[2]], k = Math.min(1, Math.max(0, dot(r, e) / (dot(e, e) || 1e-18))), x = (r[0] - e[0] * k) ** 2 + (r[1] - e[1] * k) ** 2 + (r[2] - e[2] * k) ** 2; if (x < q) q = x; } if (q < best) best = q; continue; }
      const x = (ap[0] - ab[0] * v - ac[0] * w) ** 2 + (ap[1] - ab[1] * v - ac[1] * w) ** 2 + (ap[2] - ab[2] * v - ac[2] * w) ** 2; if (x < best) best = x;
    }
    return Math.sqrt(best);
  };
  const every = (c, n) => c.verts.filter((_, k) => k % n === 0);
  /** src 조각들의 점이 dst 안으로 파고든 가장 깊은 값(cm) */
  const depth = (S, src, dst) => { let m = 0; for (const c of src) for (const i of every(c, 3)) { const p = pt(S, i); if (inside(S, dst, p)) m = Math.max(m, near(S, dst, p)); } return m * 100; };
  // 다리 윗동: 쉬는 자세에서 다리 높이의 위쪽 1/4 에 있는 정점. 몸통 밖이면 겉면까지 거리가 틈이다
  const legTop = legs.map((c) => { const top = Math.max(...c.verts.map((i) => P[i * 3 + 1])); return c.verts.filter((i) => P[i * 3 + 1] > top * 0.75); });
  const gap = (S) => { let m = 0; for (const vs of legTop) for (const i of vs) { const p = pt(S, i); if (!inside(S, body, p)) m = Math.max(m, near(S, body, p)); } return m * 100; };
  const edges = []; for (let t = 0; t < I.length; t += 3) for (const [a, b] of [[I[t], I[t + 1]], [I[t + 1], I[t + 2]], [I[t + 2], I[t]]]) if (a < b) edges.push([a, b, Math.hypot(P[a * 3] - P[b * 3], P[a * 3 + 1] - P[b * 3 + 1], P[a * 3 + 2] - P[b * 3 + 2])]);
  // 팔→머리는 아래팔·손만 본다: 어깨에 꽂힌 팔은 들면 뿌리가 머리 밑동 속에서 돌 뿐 겉으로 보이지 않는다
  const fore = arms.map((c) => ({ verts: c.verts.filter((i) => { let w = 0; for (let k = 0; k < 4; k++) if (/(ForeArm|Hand)$/.test(names[J[i * 4 + k]])) w += Wt[i * 4 + k]; return w >= 0.5; }) }));
  const rest = skinned(pose(null, 0)), base = { armHead: depth(rest, fore, head), tailBody: depth(rest, tail, body), legGap: gap(rest) };
  // 팔마다 쉬는 자세에서 몸통 밖에 있는(겉으로 보이는) 정점: 이것이 몸통 속으로 들어가면 팔이 숨은 것이다
  const armOut = arms.map((c) => every(c, 2).filter((i) => !inside(rest, body, pt(rest, i))));
  /** 팔 숨음: 두 팔 중 나쁜 쪽의 [묻힌 비율 %, 묻힌 깊이 cm] */
  const hide = (S) => { let frac = 0, dep = 0; for (const vs of armOut) { let n = 0; for (const i of vs) { const p = pt(S, i); if (inside(S, body, p)) { n++; dep = Math.max(dep, near(S, body, p)); } } frac = Math.max(frac, n / vs.length); } return [frac * 100, dep * 100]; };
  /** 뼈 행렬로 잡은 자세 하나를 잰다. full 이 아니면 팔 숨음만 */
  const measure = (M, full) => {
    const S = skinned(M), [hideP, hideD] = hide(S), r = { hideP, hideD };
    if (!full) return r;
    r.legGap = gap(S) - base.legGap; r.armHead = depth(S, fore, head) - base.armHead; r.tailBody = depth(S, tail, body) - base.tailBody;
    r.lo = Infinity; for (let i = 0; i < nv; i++) r.lo = Math.min(r.lo, S[i * 3 + 1]);
    const lo = legs.map((c) => Math.min(...c.verts.map((i) => S[i * 3 + 1]))); r.lr = legs.length === 2 ? Math.abs(lo[0] - lo[1]) * 100 : 0;
    r.stretch = 0; for (let k = 0; k < edges.length; k += 2) { const [a, b, l] = edges[k], q = Math.hypot(S[a * 3] - S[b * 3], S[a * 3 + 1] - S[b * 3 + 1], S[a * 3 + 2] - S[b * 3 + 2]) / l; if (q > r.stretch) r.stretch = q; }
    return r;
  };
  // --- 옷 ---
  // 보는 몸 정점: 몸통·팔·다리 가운데 쉬는 자세에서 겉에 드러난 것(머리·귀·꼬리는 옷 밖이 맞고, 다른 조각 속에 꽂힌 뿌리는 어차피 안 보인다)
  const flesh = all.filter((c) => has(c, /^(Spine|Hips)|(Arm|Hand|Leg)$/)), hidden = (S, c, i) => flesh.some((o) => o !== c && inside(S, o, pt(S, i))), fleshV = flesh.flatMap((c) => every(c, 2).filter((i) => !hidden(rest, c, i)).map((i) => [i, c]));
  /**
   * 옷 glb(같은 뼈대) → (뼈 행렬, 방향, 볼 정점들) 을 주면 그 방향 2.5cm 안에 옷이 있는 정점들 [정점, 조각, 거리 m].
   * 방향 +1 = 바깥쪽에 옷이 있다(덮였다), -1 = 살 속 쪽에 옷이 있다
   */
  const wear = async (file) => {
    const wr = (await io.read(file)).getRoot(), wp = wr.listMeshes()[0].listPrimitives()[0], WP = wp.getAttribute("POSITION").getArray(), WJ = wp.getAttribute("JOINTS_0").getArray(), WW = wp.getAttribute("WEIGHTS_0").getArray(), WI = wp.getIndices().getArray(), nt = WI.length / 3, T = 0.025;
    if (wr.listSkins()[0].listJoints().map((j) => j.getName()).join() !== joints.map((j) => j.getName()).join()) throw new Error(`뼈대가 다르다: ${file}`);
    return (M, sign, list = fleshV) => {
      const S = skinned(M), C = skinTo(M, WP, WJ, WW), N = new Float32Array(nv * 3), ball = new Float32Array(nt * 4);
      for (let t = 0; t < I.length; t += 3) { const a = I[t] * 3, b = I[t + 1] * 3, c = I[t + 2] * 3, ux = S[b] - S[a], uy = S[b + 1] - S[a + 1], uz = S[b + 2] - S[a + 2], vx = S[c] - S[a], vy = S[c + 1] - S[a + 1], vz = S[c + 2] - S[a + 2]; for (const k of [I[t], I[t + 1], I[t + 2]]) { const w = wid[k] * 3; N[w] += uy * vz - uz * vy; N[w + 1] += uz * vx - ux * vz; N[w + 2] += ux * vy - uy * vx; } } // 같은 자리 정점(UV 이음새)은 법선을 같이 쓴다
      for (let t = 0; t < nt; t++) { const a = WI[t * 3] * 3, b = WI[t * 3 + 1] * 3, c = WI[t * 3 + 2] * 3, x = (C[a] + C[b] + C[c]) / 3, y = (C[a + 1] + C[b + 1] + C[c + 1]) / 3, z = (C[a + 2] + C[b + 2] + C[c + 2]) / 3; ball.set([x, y, z, Math.max(Math.hypot(C[a] - x, C[a + 1] - y, C[a + 2] - z), Math.hypot(C[b] - x, C[b + 1] - y, C[b + 2] - z), Math.hypot(C[c] - x, C[c + 1] - y, C[c + 2] - z))], t * 4); }
      const got = [];
      for (const [i, comp] of list) {
        const w = wid[i] * 3, l = sign / (Math.hypot(N[w], N[w + 1], N[w + 2]) || 1), dx = N[w] * l, dy = N[w + 1] * l, dz = N[w + 2] * l, ox = S[i * 3], oy = S[i * 3 + 1], oz = S[i * 3 + 2]; let best = T;
        for (let t = 0; t < nt; t++) {
          const reach = ball[t * 4 + 3] + best; if (Math.abs(ball[t * 4] - ox) > reach || Math.abs(ball[t * 4 + 1] - oy) > reach || Math.abs(ball[t * 4 + 2] - oz) > reach) continue;
          // 반직선과 삼각형이 만나는 곳(Möller–Trumbore)
          const a = WI[t * 3] * 3, b = WI[t * 3 + 1] * 3, c = WI[t * 3 + 2] * 3, e1x = C[b] - C[a], e1y = C[b + 1] - C[a + 1], e1z = C[b + 2] - C[a + 2], e2x = C[c] - C[a], e2y = C[c + 1] - C[a + 1], e2z = C[c + 2] - C[a + 2];
          const hx = dy * e2z - dz * e2y, hy = dz * e2x - dx * e2z, hz = dx * e2y - dy * e2x, det = e1x * hx + e1y * hy + e1z * hz; if (Math.abs(det) < 1e-14) continue;
          const sx = ox - C[a], sy = oy - C[a + 1], sz = oz - C[a + 2], u = (sx * hx + sy * hy + sz * hz) / det; if (u < 0 || u > 1) continue;
          const qx = sy * e1z - sz * e1y, qy = sz * e1x - sx * e1z, qz = sx * e1y - sy * e1x, v = (dx * qx + dy * qy + dz * qz) / det; if (v < 0 || u + v > 1) continue;
          const d = (e2x * qx + e2y * qy + e2z * qz) / det; if (d > 5e-4 && d < best) best = d; // 0.5mm 안은 맞닿은 것(바닥에 눌린 신 밑창과 발바닥)
        }
        if (best < T && !hidden(S, comp, i)) got.push([i, comp, best]); // 접힌 곳에서 다른 몸 조각 속에 든 살은 어차피 안 보인다(앉으면 배가 다리 속으로 들어간다)
      }
      return got;
    };
  };
  return { pose, measure, wear, base, anims: R.listAnimations(), bones: joints.length };
}
const hidden = (r, anim) => r.hideP > (LIE.test(anim) ? LIMIT.hideLie : LIMIT.hide); // 깊이는 참고로만 적는다: 어깨에 꽂힌 팔은 들면 뿌리 뒤쪽 몇 점이 깊이 들어간다

/** 동작 파일의 동작마다 아홉 프레임을 잰다 */
async function checkFiles(files) {
  let bad = 0;
  const flag = (v, lim) => (v > lim ? "!" : " "), cell = (v, lim, on = true) => `${v.toFixed(1).padStart(5)}${on ? flag(v, lim) : "·"}`;
  for (const file of files) {
    const g = await load(file), out = []; let n = 0;
    for (const anim of g.anims) {
      const name = anim.getName(), dur = Math.max(...anim.listSamplers().map((s) => s.getInput().getMax([])[0])), touch = TOUCH.test(name);
      const m = { hideP: 0, hideD: 0, hideN: 0, legGap: 0, armHead: 0, tailBody: 0, lo: 9, lr: 0, stretch: 0 };
      for (let f = 0; f <= 8; f++) { const r = g.measure(g.pose(anim, dur * f / 8), true); if (hidden(r, name)) m.hideN++; for (const k in r) m[k] = k === "lo" ? Math.min(m.lo, r.lo) : Math.max(m[k], r[k]); }
      const floor = m.lo * 100, probs = [m.hideN > 0, m.legGap > LIMIT.legGap, !touch && m.armHead > LIMIT.armHead, m.tailBody > LIMIT.tailBody, STAND.test(name) && Math.abs(floor) > LIMIT.floor, CHAIR.test(name) && (floor < LIMIT.seat[0] || floor > LIMIT.seat[1]), SIT.test(name) && m.lr > LIMIT.lr, m.stretch > LIMIT.stretch].filter(Boolean).length;
      n += probs;
      out.push(`  ${probs ? "문제" : "    "} ${name.padEnd(11)} 팔 숨음 ${m.hideN}/9 ${m.hideP.toFixed(0).padStart(3)}% ${m.hideD.toFixed(1).padStart(4)}${m.hideN ? "!" : " "} 다리 틈${cell(m.legGap, LIMIT.legGap)} 팔→머리${cell(m.armHead, LIMIT.armHead, !touch)} 꼬리→몸${cell(m.tailBody, LIMIT.tailBody)} 바닥${STAND.test(name) ? (floor < 0 ? "-" : "+") + cell(Math.abs(floor), LIMIT.floor).trim().padStart(4) : floor.toFixed(1).padStart(5) + (CHAIR.test(name) ? (floor < LIMIT.seat[0] || floor > LIMIT.seat[1] ? "!" : " ") : "·")} 좌우${cell(m.lr, LIMIT.lr, SIT.test(name))} 늘어남${m.stretch.toFixed(2).padStart(5)}${flag(m.stretch, LIMIT.stretch)}`);
    }
    console.log(`${path.basename(file)}  — 문제 ${n}   (! = 한계 넘음, · = 이 동작에서는 보지 않음, 단위 cm. 팔 숨음 = 숨은 프레임/잰 프레임, 최대 비율, 최대 깊이)`);
    console.log(`       쉬는 자세의 의도한 겹침: 팔→머리 ${g.base.armHead.toFixed(1)} 꼬리→몸 ${g.base.tailBody.toFixed(1)} 다리 윗동 틈 ${g.base.legGap.toFixed(1)}`);
    console.log(out.join("\n"));
    bad += n;
  }
  return bad;
}

/** 체형마다 그 체형의 옷을 입혀 쉬는 자세와 동작마다 다섯 프레임을 잰다 */
async function checkWear(dir) {
  let bad = 0;
  for (const body of fs.readdirSync(DIR).filter((f) => f.endsWith(".glb"))) {
    const v = body.slice(0, -4), g = await load(path.join(DIR, body)), names = fs.readdirSync(dir).filter((f) => f.endsWith(`_${v}.glb`)).sort(), rest = g.pose(null, 0), out = [];
    const wears = await Promise.all(names.map((f) => g.wear(path.join(dir, f)))), cover = wears.map((w) => w(rest, 1)), covered = cover.map((c) => c.length), worst = wears.map(() => [0, 0, ""]);
    // 덮여 있던 정점 가운데 살 속에 옷이 있고 그 위를 덮은 옷은 없는 것. 덮인 적 없는 살(발바닥, 손)은 세지 않는다: 접힌 다리 속으로 말려 든 바짓단이 발바닥 밑에 있다고 발바닥이 옷을 뚫은 것은 아니다
    const poke = (k, M, list) => { const under = wears[k](M, -1, list), over = new Set(under.length ? wears[k](M, 1, under).map((h) => h[0]) : []); return under.filter((h) => !over.has(h[0])); };
    for (const anim of [null, ...g.anims]) {
      const name = anim ? anim.getName() : "(쉬는 자세)", dur = anim ? Math.max(...anim.listSamplers().map((s) => s.getInput().getMax([])[0])) : 0;
      const cells = wears.map((w, k) => { let p = 0, d = 0; for (let f = 0; f <= (anim ? 4 : 0); f++) { const hits = anim ? poke(k, g.pose(anim, dur * f / 4), cover[k]) : poke(k, rest); /* 쉬는 자세는 모든 살을 본다 */ p = Math.max(p, hits.length / covered[k] * 100); d = Math.max(d, ...hits.map((h) => h[2] * 1000)); } if (p > worst[k][0]) worst[k] = [p, d, name]; if (p > LIMIT.wear) bad++; return `${p.toFixed(1).padStart(5)}% ${d.toFixed(0).padStart(2)}mm${p > LIMIT.wear ? "!" : " "}`; });
      out.push(`  ${name.padEnd(11)} ${cells.join("   ")}`);
    }
    console.log(`${v} — 옷 밖으로 나온 몸 정점 비율·가장 깊은 곳   (! = ${LIMIT.wear}% 넘음)`);
    console.log(`  ${"".padEnd(11)} ${names.map((f, k) => `${f.slice(0, -v.length - 5)}(덮인 정점 ${covered[k]})`.padEnd(15)).join(" ")}`);
    console.log(out.join("\n"));
    console.log(`  ${"가장 나쁨".padEnd(8)} ${worst.map(([p, d, n]) => `${p.toFixed(1)}% ${d.toFixed(0)}mm ${n}`).join(" · ")}`);
  }
  return bad;
}

// 앱에서 강제로 만드는 장면: [이름, 고양이에 덮어쓸 값]. 동작 고르기는 catmodel.js animName, 팔 IK 는 hookArmIK
const OFF = { signal: null, act: null, prop: null, cup: null, held: false, skating: false, quad: false, fishing: false };
const SCENES = [
  ["idle", { pose: "stand" }], ["walk", { pose: "walk" }],
  ["carry+상자", { pose: "walk", prop: "box" }], ["carry+결재판", { pose: "walk", prop: "board" }], ["carry+노트북", { pose: "walk", prop: "laptop" }],
  ["hold+상자", { pose: "stand", prop: "box" }], ["hold+결재판", { pose: "stand", prop: "board" }], ["hold+노트북", { pose: "stand", prop: "laptop" }],
  ["서서 먹기", { pose: "stand", act: "eat" }], ["raise_hand", { pose: "stand", act: "sign" }], ["groom", { pose: "stand", act: "groom" }], ["sit_up", { pose: "stand", quad: true }],
  ["sit", { pose: "sit" }], ["sit_type", { pose: "sit", act: "type" }], ["sit_talk", { pose: "sit", act: "talk" }], ["drink+잔", { pose: "sit", act: "drink", cup: "hand" }],
  ["sleep", { pose: "loaf" }], ["skate", { pose: "stand", skating: true }], ["roll", { pose: "stand", act: "roll" }],
];

/** 앱을 띄워 품종마다 장면을 강제로 재생하고 팔 숨음을 잰다 */
async function checkApp() {
  let chromium;
  try { ({ chromium } = createRequire(import.meta.url)("playwright-core")); } catch (e) { console.error("playwright-core 가 없습니다: npm i --no-save playwright-core && npx playwright-core install chromium"); process.exit(2); }
  const { COATS } = await import("./build-cat-v2.mjs"); // 품종 → 체형
  const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".png": "image/png", ".jpg": "image/jpeg", ".webp": "image/webp", ".json": "application/json", ".glb": "model/gltf-binary", ".wasm": "application/wasm" };
  const server = http.createServer((q, r) => { const f = path.join(UI, decodeURIComponent(q.url.split("?")[0])); if (!f.startsWith(UI)) { r.writeHead(403); return r.end(); } fs.readFile(f, (e, d) => { if (e) { r.writeHead(404); return r.end(); } r.writeHead(200, { "Content-Type": TYPES[path.extname(f)] || "application/octet-stream" }); r.end(d); }); });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const breeds = breedsArg ? breedsArg.split(",") : Object.keys(COATS), geo = new Map(), rows = [];
  if (shots) fs.mkdirSync(shots, { recursive: true });
  const browser = await chromium.launch(); // Playwright 가 받은 Chromium 만 쓴다
  const one = async (breed, page) => {
    const v = COATS[breed].v; if (!geo.has(v)) geo.set(v, load(path.join(DIR, v + ".glb"))); const g = await geo.get(v);
    await page.addInitScript(() => { try { localStorage.setItem("office.tour", "done"); } catch (e) { /* 무시 */ } });
    await page.goto(`http://127.0.0.1:${server.address().port}/office/index.html?nointro&lite&time=13:00&breed=${breed === "boss" ? "korean_cheese" : breed}`);
    await page.waitForFunction((b) => { const o = window.__office, c = o && (b === "boss" ? o.boss : o.cats.find((x) => x.model)); return c && c.model && c.model.cfg.ai; }, breed, { timeout: 300000 });
    await page.addStyleTag({ content: "#stage > *:not(canvas), body > *:not(#stage) { opacity: 0 !important; }" });
    const got = await page.evaluate(([b, dress]) => {
      const o = window.__office, c = b === "boss" ? o.boss : o.cats.find((x) => x.model), me = c.model.meshes.find((x) => x.skeleton);
      window.__c = c; window.__force = null; window.__rec = null; window.__ang = 0.6;
      if (dress) CatModel.dress(c, { tshirt: "#6aa9e0", shorts: "#3d4f7a", sneaker: "#e4574c" });
      const orig = CatModel.animate; CatModel.animate = (cat, dt) => { if (cat === c && window.__force) Object.assign(cat, window.__force); return orig(cat, dt); };
      for (const m of o.scene.meshes) if (!m.name.startsWith(c.id + ":") && !(m.metadata && m.metadata.catId === c.id)) m.isVisible = false;
      o.camera.lowerRadiusLimit = 0.3;
      o.scene.onBeforeRenderObservable.add(() => { const f = c.root.getDirection(new BABYLON.Vector3(0, 0, -1)), pos = c.root.getAbsolutePosition(); o.camera.target.set(pos.x, pos.y + (dress ? 0.24 : 0.45) + c.model.top.position.y, pos.z); o.camera.alpha = Math.atan2(f.z, f.x) + window.__ang; o.camera.beta = 1.3; o.camera.radius = dress ? 1.5 : 2.2; }); // 옷 보기: 몸·발이 화면에 차게 가까이, 낮게
      let last = 0; // 그린 직후의 뼈 행렬(스키닝에 쓰인 그대로)을 0.1초마다 모은다
      o.scene.onAfterRenderObservable.add(() => { const t = performance.now(); if (window.__rec && t - last > 100) { last = t; window.__rec.push(Array.from(me.skeleton.getTransformMatrices(me))); } });
      return c.model.breed;
    }, [breed, DRESS]);
    if (got !== breed) throw new Error(`품종이 다르다: ${breed} 를 열었는데 ${got}`);
    for (const [name, force] of SCENES) {
      await page.evaluate((f) => { window.__force = f; }, { ...OFF, ...force });
      await page.waitForTimeout(700); // 동작이 바뀌어 섞이는 동안은 재지 않는다
      await page.evaluate(() => { window.__rec = []; });
      await page.waitForTimeout(1100);
      if (shots) for (const [tag, ang] of DRESS ? [["_앞", 0.6], ["_옆", 2.2], ["_뒤", 3.8]] : [["", 0.6]]) { await page.evaluate((a) => { window.__ang = a; }, ang); if (DRESS) await page.waitForTimeout(150); await page.screenshot({ path: path.join(shots, `${breed}_${name.replace(/[^\w가-힣]+/g, "_")}${tag}.png`) }).catch(() => {}); } // 캡처는 참고용: 느린 기계에서 시간 초과가 나도 재는 일은 계속한다
      await page.waitForTimeout(1100);
      const { frames, anim } = await page.evaluate(() => { const frames = window.__rec; window.__rec = null; return { frames, anim: window.__c.model.anim }; });
      const m = { breed, body: v, scene: name, anim, frames: frames.length, hideN: 0, hideP: 0, hideD: 0 };
      for (const f of frames) { if (f.length < g.bones * 16) throw new Error(`뼈 수가 모자라다: ${f.length / 16} / ${g.bones}`); /* Babylon 은 끝에 빈 칸 하나를 더 둔다 */ const r = g.measure(Array.from({ length: g.bones }, (_, i) => f.slice(i * 16, i * 16 + 16))); if (hidden(r, anim)) m.hideN++; m.hideP = Math.max(m.hideP, r.hideP); m.hideD = Math.max(m.hideD, r.hideD); }
      rows.push(m);
    }
  };
  // 세 쪽씩 나란히. 화면이 제때 안 뜨면(느린 기계) 그 품종만 두 번까지 다시 한다
  const queue = [...breeds], retry = async (b) => { for (let t = 0; ; t++) { const page = await browser.newPage({ viewport: DRESS ? { width: 640, height: 640 } : { width: 420, height: 420 } }); try { return await one(b, page); } catch (e) { if (t === 2) throw e; for (let i = rows.length - 1; i >= 0; i--) if (rows[i].breed === b) rows.splice(i, 1); } finally { await page.close(); } } };
  await Promise.all(Array.from({ length: 3 }, async () => { while (queue.length) await retry(queue.shift()); }));
  await browser.close(); server.close();
  if (jsonOut) fs.writeFileSync(jsonOut, JSON.stringify(rows, null, 1));
  let bad = 0;
  console.log(`앱 장면별 팔 숨음: 숨은 프레임/잰 프레임 · 최대 비율% · 최대 깊이cm   (! = 숨은 프레임 있음. 한계 ${LIMIT.hide}%)`);
  for (const breed of breeds) {
    const mine = rows.filter((r) => r.breed === breed), n = mine.filter((r) => r.hideN).length; bad += n;
    console.log(`${breed} (${mine[0].body}) — 문제 ${n}`);
    for (const r of mine) console.log(`  ${r.hideN ? "문제" : "    "} ${r.scene.padEnd(12)} ${r.anim.padEnd(11)} ${String(r.hideN).padStart(2)}/${String(r.frames).padEnd(2)} ${r.hideP.toFixed(0).padStart(3)}% ${r.hideD.toFixed(1).padStart(4)}${r.hideN ? "!" : ""}`);
  }
  return bad;
}

const bad = WEAR ? await checkWear(WEAR) : APP ? await checkApp() : await checkFiles(argv.length ? argv : fs.readdirSync(DIR).filter((f) => f.endsWith(".glb")).map((f) => path.join(DIR, f)));
console.log(bad ? `\n문제 ${bad}건` : "\n문제 없음");
process.exit(bad ? 1 : 0);
