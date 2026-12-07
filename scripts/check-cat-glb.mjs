// 고양이 glb(scripts/build-cat-v2.mjs 결과)의 메시·리깅 쓰레기를 센다. 항목마다 개수를 찍고, 의도한 것(겹쳐 꽂은 팔다리, 열린 눈 가장자리 등)은 따로 센다.
//   node scripts/check-cat-glb.mjs [파일.glb ...]   (없으면 ui/office/models/cats/ai 의 체형 4개)
// "문제" 줄이 모두 0 이면 끝 코드 0, 아니면 1.
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(path.join(root, "package.json"));
const { NodeIO } = require("@gltf-transform/core");
const { ALL_EXTENSIONS } = require("@gltf-transform/extensions");
const { MeshoptDecoder } = require("meshoptimizer");
await MeshoptDecoder.ready;
const io = new NodeIO().registerExtensions(ALL_EXTENSIONS).registerDependencies({ "meshopt.decoder": MeshoptDecoder });
const files = process.argv.slice(2).length ? process.argv.slice(2) : ["korean_cheese", "scottish_fold", "persian", "munchkin"].map((n) => path.join(root, "ui", "office", "models", "cats", "ai", n + ".glb"));
const key = (a, n = 5) => Array.from(a, (v) => (Math.round(v * 10 ** n) + 0).toString()).join(","); // +0: -0 과 0 을 같게
let bad = 0;

for (const file of files) {
  const doc = await io.read(file), R = doc.getRoot(), out = [], problem = (name, n, note = "") => { out.push(`  ${n ? "문제" : "    "} ${name}: ${n}${note ? "  (" + note + ")" : ""}`); bad += n; }, info = (name, v) => out.push(`       ${name}: ${v}`);
  const prims = R.listMeshes().flatMap((m) => m.listPrimitives());
  const skin = R.listSkins()[0], joints = skin ? skin.listJoints().map((j) => j.getName()) : [];
  for (const prim of prims) {
    const P = prim.getAttribute("POSITION").getArray(), N = prim.getAttribute("NORMAL")?.getArray(), UV = prim.getAttribute("TEXCOORD_0")?.getArray(), J = prim.getAttribute("JOINTS_0")?.getArray(), Wt = prim.getAttribute("WEIGHTS_0")?.getArray(), I = prim.getIndices().getArray();
    const nv = P.length / 3, nt = I.length / 3, pos = (i) => [P[i * 3], P[i * 3 + 1], P[i * 3 + 2]];
    info("정점·삼각형", `${nv} · ${nt}`);
    // 1) 중복 정점: 위치·법선·UV·가중치가 모두 같은데 따로 있는 것
    const seen = new Set(); let dup = 0;
    for (let i = 0; i < nv; i++) { const k = key(P.subarray(i * 3, i * 3 + 3)) + "|" + (N ? key(N.subarray(i * 3, i * 3 + 3), 3) : "") + "|" + (UV ? key(UV.subarray(i * 2, i * 2 + 2)) : ""); if (seen.has(k)) dup++; else seen.add(k); }
    problem("1 중복 정점", dup);
    // 2) 퇴화 면
    const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]], cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]], dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let degen = 0, flipped = 0; const faceKeys = new Map();
    // 위치로 묶은 정점 번호(이음새·극점은 한 점으로) — 연결·모서리 검사용
    const wid = new Int32Array(nv), wmap = new Map(); for (let i = 0; i < nv; i++) { const k = key(P.subarray(i * 3, i * 3 + 3)); if (!wmap.has(k)) wmap.set(k, wmap.size); wid[i] = wmap.get(k); }
    const edges = new Map(), parent = Int32Array.from({ length: wmap.size }, (_, i) => i), find = (x) => { while (parent[x] !== x) x = parent[x] = parent[parent[x]]; return x; };
    const used = new Uint8Array(nv);
    for (let t = 0; t < nt; t++) {
      const a = I[t * 3], b = I[t * 3 + 1], c = I[t * 3 + 2]; used[a] = used[b] = used[c] = 1;
      const fn = cross(sub(pos(b), pos(a)), sub(pos(c), pos(a)));
      if (wid[a] === wid[b] || wid[b] === wid[c] || wid[a] === wid[c] || Math.hypot(...fn) < 1e-12) { degen++; continue; }
      if (N && dot(fn, [N[a * 3] + N[b * 3] + N[c * 3], N[a * 3 + 1] + N[b * 3 + 1] + N[c * 3 + 1], N[a * 3 + 2] + N[b * 3 + 2] + N[c * 3 + 2]]) < 0) flipped++;
      const fk = [wid[a], wid[b], wid[c]].sort((x, y) => x - y).join(","); faceKeys.set(fk, (faceKeys.get(fk) || 0) + 1);
      for (const [x, y] of [[wid[a], wid[b]], [wid[b], wid[c]], [wid[c], wid[a]]]) { const ek = x < y ? x + "," + y : y + "," + x; edges.set(ek, (edges.get(ek) || 0) + 1); parent[find(x)] = find(y); }
    }
    problem("2 퇴화 면", degen);
    // 3) 같은 자리에 포개진 면
    problem("3 포개진 면", [...faceKeys.values()].filter((n) => n > 1).length);
    // 조각(이어진 덩어리)과 주된 뼈
    const comp = new Map(); for (let i = 0; i < nv; i++) { if (!used[i]) continue; const r = find(wid[i]); if (!comp.has(r)) comp.set(r, { verts: [], tris: [], bone: new Map(), open: 0 }); comp.get(r).verts.push(i); }
    for (let t = 0; t < nt; t++) { const c = comp.get(find(wid[I[t * 3]])); if (c) c.tris.push(t); }
    for (const [ek, n] of edges) if (n === 1) comp.get(find(+ek.split(",")[0])).open++;
    for (const c of comp.values()) { if (J) for (const i of c.verts) for (let k = 0; k < 4; k++) if (Wt[i * 4 + k] > 0) c.bone.set(J[i * 4 + k], (c.bone.get(J[i * 4 + k]) || 0) + Wt[i * 4 + k]); c.main = joints[[...c.bone].sort((a, b) => b[1] - a[1])[0]?.[0]] || "?"; c.rigid = c.bone.size === 1; }
    // 4) 묻힌 면: 세 꼭짓점이 모두 다른 닫힌 조각 안(+x 광선이 그 조각을 홀수 번 지남)에 있는 면. 같은 뼈에 통째로 묶인 조각 사이면 쓰레기, 아니면 관절에서 겹쳐 꽂은 것(움직이면 드러남)
    const closed = [...comp.values()].filter((c) => !c.open && c.tris.length > 100);
    const inside = (p, c) => { let n = 0; for (const t of c.tris) { const a = pos(I[t * 3]), b = pos(I[t * 3 + 1]), d = pos(I[t * 3 + 2]); if ((a[1] > p[1]) === (b[1] > p[1]) && (b[1] > p[1]) === (d[1] > p[1])) continue; const e1 = sub(b, a), e2 = sub(d, a), h = [0, -e2[2], e2[1]], det = dot(e1, h); if (Math.abs(det) < 1e-12) continue; const s = sub(p, a), u = dot(s, h) / det; if (u < 0 || u > 1) continue; const q = cross(s, e1), v = q[0] / det; if (v < 0 || u + v > 1) continue; if (dot(e2, q) / det > 0) n++; } return n % 2 === 1; };
    let buriedJunk = 0, buriedJoint = 0;
    for (const c of comp.values()) for (const o of closed) {
      if (o === c) continue; const memo = new Map(), isIn = (i) => { if (!memo.has(wid[i])) memo.set(wid[i], inside(pos(i), o)); return memo.get(wid[i]); };
      for (const t of c.tris) if (isIn(I[t * 3]) && isIn(I[t * 3 + 1]) && isIn(I[t * 3 + 2])) { if (c.rigid && o.rigid && c.main === o.main) buriedJunk++; else buriedJoint++; }
    }
    problem("4 묻힌 면(같은 뼈 조각 속, 절대 안 보임)", buriedJunk);
    info("  겹쳐 꽂은 관절 속 면(의도: 움직이면 드러남)", buriedJoint);
    // 5) 떠도는 것
    const ext = R.listNodes().map((n) => n.getExtras().meowMesh).find(Boolean) || {};
    problem("5 안 쓰는 정점", nv - used.reduce((a, b) => a + b, 0));
    problem("5 작은 섬(삼각형 12개 미만)", [...comp.values()].filter((c) => c.tris.length < 12).length);
    problem("5 조각 수가 의도와 다름", ext.parts != null && ext.parts !== comp.size ? 1 : 0, `조각 ${comp.size}개, 의도 ${ext.parts ?? "?"}개`);
    // 6) 뒤집힌 면
    problem("6 뒤집힌 면(면 방향과 정점 법선이 반대)", flipped);
    let inward = 0; for (const c of closed) { let vol = 0; for (const t of c.tris) { const a = pos(I[t * 3]), b = pos(I[t * 3 + 1]), d = pos(I[t * 3 + 2]); vol += dot(a, cross(b, d)); } if (vol < 0) inward++; }
    problem("6 안쪽을 보는 조각", inward);
    // 7) 비다양체·열린 모서리
    problem("7 비다양체 모서리(면 3개 이상이 맞닿음)", [...edges.values()].filter((n) => n > 2).length);
    const openComps = [...comp.values()].filter((c) => c.open).length;
    problem("7 의도 밖 열린 조각", ext.open != null ? Math.max(0, openComps - ext.open) : openComps, `열린 조각 ${openComps}개[${[...comp.values()].filter((c) => c.open).map((c) => c.tris.length).join(" ")}], 의도 ${ext.open ?? "?"}개(눈 가장자리, 머리 속에서 잘라 낸 뿌리, 귀 구멍 테와 귓속)`);
    // 의도한 열린 조각이라도 그 열린 모서리는 머리 속에 묻혀 있어야 한다(잘라 낸 뿌리). 머리 겉면에서 4mm 넘게 밖에 있는 열린 모서리는 눈에 보이는 구멍이다(눈 가장자리는 겉면 2mm 위라 걸리지 않는다)
    const head = closed.filter((c) => /Head$/.test(c.main)).sort((a, b) => b.tris.length - a.tris.length)[0];
    if (head) {
      const wrep = new Int32Array(wmap.size); for (let i = nv - 1; i >= 0; i--) wrep[wid[i]] = i;
      const hc = [0, 1, 2].map((k) => head.verts.reduce((s, i) => s + P[i * 3 + k], 0) / head.verts.length); let holes = 0;
      for (const [ek, n] of edges) { if (n !== 1) continue; const [a, b] = ek.split(",").map((x) => pos(wrep[+x])), m = a.map((v, k) => (v + b[k]) / 2), d = Math.hypot(...sub(m, hc)); if (!inside(m, head) && !inside(m.map((v, k) => v + (hc[k] - v) * 0.004 / d), head)) holes++; }
      problem("7 머리 밖으로 드러난 열린 모서리(구멍)", holes);
    }
    // 리깅
    if (J) {
      let sumBad = 0, zero = 0, cross2 = 0, asym = 0; const byPos = new Map();
      const wOf = (i) => { const m = new Map(); for (let k = 0; k < 4; k++) if (Wt[i * 4 + k] > 1e-4) m.set(joints[J[i * 4 + k]], (m.get(joints[J[i * 4 + k]]) || 0) + Wt[i * 4 + k]); return m; };
      for (let i = 0; i < nv; i++) byPos.set(key(P.subarray(i * 3, i * 3 + 3), 4), i);
      for (let i = 0; i < nv; i++) {
        const w = wOf(i), s = [...w.values()].reduce((a, b) => a + b, 0);
        if (s < 1e-4) zero++; else if (Math.abs(s - 1) > 1e-3) sumBad++;
        for (const [b, v] of w) if (v > 0.01 && ((P[i * 3] > 0.02 && /Right/.test(b)) || (P[i * 3] < -0.02 && /Left/.test(b)))) { cross2++; break; }
        const m = byPos.get(key([-P[i * 3], P[i * 3 + 1], P[i * 3 + 2]], 4));
        if (m == null) { if (Math.abs(P[i * 3]) > 1e-4) { asym++; if (process.env.DEBUG) console.log("짝 없음", pos(i), [...w]); } continue; }
        const wm = wOf(m); for (const [b, v] of w) { const o = b.replace(/Left|Right/, (x) => x === "Left" ? "Right" : "Left"); if (Math.abs((wm.get(o) || 0) - v) > 0.01) { asym++; break; } }
      }
      info("리깅: 뼈 수 · 정점당 영향 뼈", `${joints.length} · 최대 4(glTF 한 묶음)`);
      problem("R1 가중치 합이 1 이 아닌 정점", sumBad); problem("R1 가중치 0 인 정점", zero);
      problem("R2 반대쪽(L/R) 뼈에 묶인 정점", cross2); problem("R2 좌우 짝이 없거나 가중치가 다른 정점", asym);
    }
    const attrs = prim.listSemantics(); problem("8 안 쓰는 정점 속성", attrs.filter((a) => !["POSITION", "NORMAL", "TEXCOORD_0", "JOINTS_0", "WEIGHTS_0"].includes(a)).length, attrs.join(" "));
  }
  // 8) 안 쓰는 데이터
  const usedMat = new Set(prims.map((p) => p.getMaterial())), usedTex = new Set([...usedMat].flatMap((m) => m ? [m.getBaseColorTexture(), m.getMetallicRoughnessTexture(), m.getNormalTexture(), m.getEmissiveTexture(), m.getOcclusionTexture()] : []).filter(Boolean));
  problem("8 안 쓰는 재질·텍스처", R.listMaterials().filter((m) => !usedMat.has(m)).length + R.listTextures().filter((t) => !usedTex.has(t)).length);
  problem("8 아무도 안 쓰는 접근자", R.listAccessors().filter((a) => a.listParents().length <= 1).length);
  // 어느 동작에서도 쉬는 자세 그대로인 뼈의 채널(지워도 같은 것) — 한 동작이라도 움직이는 뼈의 채널은 동작을 바꿀 때 자세를 되돌리므로 필요하다
  const moving = new Set(), chans = [];
  for (const an of R.listAnimations()) for (const ch of an.listChannels()) { const n = ch.getTargetNode(), s = ch.getSampler(); if (!n || !s) { chans.push({ empty: true }); continue; } const out2 = s.getOutput().getArray(), k = ch.getTargetPath() === "rotation" ? 4 : 3, rest = ch.getTargetPath() === "rotation" ? n.getRotation() : ch.getTargetPath() === "translation" ? n.getTranslation() : n.getScale(); let still = true; for (let i = 0; i < out2.length && still; i++) if (Math.abs(Math.abs(out2[i]) - Math.abs(rest[i % k])) > 1e-4) still = false; if (!still) moving.add(n); chans.push({ n, still, empty: s.getInput().getCount() === 0 }); }
  problem("8 빈 동작 채널", chans.filter((c) => c.empty).length);
  problem("8 어느 동작에서도 안 움직이는 뼈의 채널", chans.filter((c) => c.n && c.still && !moving.has(c.n)).length, `동작 ${R.listAnimations().length}개, 채널 ${chans.length}개`);
  console.log(path.basename(file)); console.log(out.join("\n"));
}
process.exit(bad ? 1 : 0);
