# 옷을 입힌 고양이를 동작마다 화면으로 검사한다: 옷에 덮여 있어야 할 털이 보이는가(픽셀 수), 옷 정점이 몸에서 멀리 튀거나 천이 길게 늘어나는가.
#   blender -b --python scripts/blender/check-cat-wear.py -- <고양이.glb> <출력 폴더> <옷.glb …>
#   쉬는 자세 + 동작 15개 × 프레임 셋(1/4·1/2·3/4 지점) × 앞·옆·뒤. 걸린 장면만 <출력 폴더>/<체형>_<동작>_<프레임>_<방향>.png 로 남기고 목록을 <체형>.json 에 쓴다.
# 그림은 색 표시용이다: 옷마다 한 색(티셔츠 파랑·반바지 초록·운동화 청록), 쉬는 자세에서 그 옷에 덮인 털은 옷마다 경고색(빨강·자홍·노랑), 나머지 털은 회색.
#   경고색 픽셀이 보이면 그 옷이 덮고 있던 털이 드러난 것이다. 옷 가장자리 바로 밑의 털은 조금만 움직여도 보이므로 가장자리에서 두 칸 안쪽 면만 경고색으로 칠한다.
#   회색 털이라도 옷 색에 사방이 둘러싸인 작은 점·좁은 틈(옷 한가운데나 옷 사이로 보이는 털)은 따로 센다(speck_px).
#   덮인 털에 둘러싸인 안 덮인 점(쉬는 자세에서 이미 옷을 뚫고 나온 털)도 덮인 것으로 쳐서 경고색이 된다.
import sys, os, json, math, bpy
import numpy as np
from mathutils import Vector
from mathutils.bvhtree import BVHTree

cat_glb, out, *wear = sys.argv[sys.argv.index("--") + 1:]
body = os.path.splitext(os.path.basename(cat_glb))[0]
os.makedirs(out, exist_ok=True)
COLOR = {"tshirt": ((0, 0, 1), (1, 0, 0)), "shorts": ((0, 1, 0), (1, 0, 1)), "sneaker": ((0, 1, 1), (1, 1, 0))}  # 옷: (옷 색, 그 옷에 덮인 털의 경고색)
FAR = {"tshirt": 0.03, "shorts": 0.03, "sneaker": 0.07}  # 옷 정점이 몸 겉에서 이보다 멀면 튄 것(m)
STRETCH = 3.7  # 옷의 모서리가 쉬는 자세보다 이 배율 넘게 늘어나면 뿔처럼 당겨진 것. 몸 자체가 앉을 때 허벅지 뒤(깔고 앉는 면)에서 3.3배쯤 늘어나고 옷은 그대로 따라간다 — check-cat-poses.mjs 의 몸 한계(stretch 3.7)와 같게 둔다
MIN_PX = 20  # 이보다 적은 경고색 픽셀은 가장자리 번짐으로 본다

bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=cat_glb)
arm = next(o for o in bpy.data.objects if o.type == "ARMATURE")
cat = next(o for o in bpy.data.objects if o.type == "MESH" and o.modifiers)
clothes = {}
for w in wear:  # render-cat.py 와 같은 방식으로 옷 메시를 고양이 뼈대에 건다
    old = set(bpy.data.objects)
    bpy.ops.import_scene.gltf(filepath=w)
    for o in set(bpy.data.objects) - old:
        if o.type == "MESH" and o.modifiers:
            arm.location.z = max(arm.location.z, -min((o.matrix_world @ v.co).z for v in o.data.vertices))
            o.parent = arm
            o.modifiers[0].object = arm
            clothes[os.path.basename(w).split("_")[0]] = o
        else:
            bpy.data.objects.remove(o)

def flat(name, color=None):
    """빛 없이 색만 내는 재질: color 가 없으면 면마다 칠한 색(cov)을 낸다"""
    m = bpy.data.materials.new(name); m.use_nodes = True
    nt = m.node_tree; nt.nodes.clear()
    e = nt.nodes.new("ShaderNodeEmission"); o = nt.nodes.new("ShaderNodeOutputMaterial"); nt.links.new(e.outputs[0], o.inputs[0])
    if color:
        e.inputs[0].default_value = (*color, 1)
    else:
        a = nt.nodes.new("ShaderNodeVertexColor"); a.layer_name = "cov"; nt.links.new(a.outputs[0], e.inputs[0])
    return m

def tree(o, dg):
    """지금 자세의 메시 → 겉면 찾기 나무와 정점(월드)"""
    ev = o.evaluated_get(dg); me = ev.to_mesh()
    vs = [ev.matrix_world @ v.co for v in me.vertices]
    t = BVHTree.FromPolygons(vs, [tuple(p.vertices) for p in me.polygons]); ev.to_mesh_clear()
    return t, vs

# 쉬는 자세에서 옷에 덮인 털: 정점에서 바깥으로 3cm 안에 그 옷이 있다. 이웃 정점까지 모두 덮인 정점만 남겨(가장자리 한 칸 안쪽) 그 정점들로만 된 면을 경고색으로
arm.data.pose_position = "REST"
dg = bpy.context.evaluated_depsgraph_get(); dg.update()
me = cat.data
grey = (0.25, 0.25, 0.25)
face = [grey] * len(me.polygons)
near = [[] for _ in me.vertices]
for e in me.edges:
    near[e.vertices[0]].append(e.vertices[1]); near[e.vertices[1]].append(e.vertices[0])
# 머리·꼬리는 옷 밖으로 나와 있는 것이 맞다(꼬리는 반바지를 뚫고 나온다): 덮인 털로 치지 않는다
wearable = [not any(cat.vertex_groups[g.group].name.endswith("Head") or "tail" in cat.vertex_groups[g.group].name for g in v.groups if g.weight > 0.5) for v in me.vertices]
for name, o in clothes.items():
    t, _ = tree(o, dg)
    cov = [wearable[v.index] and t.ray_cast(cat.matrix_world @ v.co + v.normal * 1e-4, v.normal, 0.03)[0] is not None for v in me.vertices]
    cov = [cov[i] or (len(near[i]) > 2 and sum(cov[j] for j in near[i]) * 3 >= len(near[i]) * 2) for i in range(len(cov))]  # 덮인 이웃에 둘러싸인 점
    deep = [cov[i] and all(cov[j] for j in near[i]) for i in range(len(cov))]
    deep = [deep[i] and all(deep[j] for j in near[i]) for i in range(len(cov))]
    for p in me.polygons:
        if all(deep[i] for i in p.vertices):
            face[p.index] = COLOR[name][1]
    o.data.materials.clear(); o.data.materials.append(flat(name, COLOR[name][0]))
layer = me.color_attributes.new("cov", "BYTE_COLOR", "CORNER")
for p in me.polygons:
    for li in p.loop_indices:
        layer.data[li].color = (*face[p.index], 1)
me.materials.clear(); me.materials.append(flat("cat"))
rest_len = {}  # 옷마다 쉬는 자세의 모서리 길이
for n, o in clothes.items():
    vs = tree(o, dg)[1]
    rest_len[n] = np.array([(vs[e.vertices[0]] - vs[e.vertices[1]]).length for e in o.data.edges])

scene = bpy.context.scene
try:
    scene.render.engine = "BLENDER_EEVEE"
except TypeError:
    scene.render.engine = "BLENDER_EEVEE_NEXT"
scene.eevee.taa_render_samples = 1
scene.render.filter_size = 0.01  # 픽셀이 섞이지 않게(색으로 센다)
scene.render.resolution_x, scene.render.resolution_y = 760, 1070
scene.view_settings.view_transform = "Standard"
scene.world = bpy.data.worlds.new("w"); scene.world.use_nodes = True
scene.world.node_tree.nodes["Background"].inputs[0].default_value = (0, 0, 0, 1)
cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam")); scene.collection.objects.link(cam); scene.camera = cam
cam.data.lens = 85; cam.data.sensor_fit = "VERTICAL"
for t in list(arm.animation_data.nla_tracks):
    arm.animation_data.nla_tracks.remove(t)

found, shots = [], 0
tmp = os.path.join(out, "_shot.png")

def look(anim, frame):
    """지금 자세를 잰다: 튄 정점·늘어난 모서리(자세마다 한 번), 경고색 픽셀(방향마다)"""
    global shots
    dg = bpy.context.evaluated_depsgraph_get()
    skin, _ = tree(cat, dg)
    odd = {}
    for n, o in clothes.items():
        vs = tree(o, dg)[1]
        far = sum(1 for v in vs if skin.find_nearest(v)[3] > FAR[n])
        long = int((np.array([(vs[e.vertices[0]] - vs[e.vertices[1]]).length for e in o.data.edges]) > rest_len[n] * STRETCH + 0.005).sum())
        if far or long:
            odd[n] = {"far": far, "stretched": long}
    if odd:
        found.append({"anim": anim, "frame": frame, "odd": odd})
    for view, yaw in (("front", 0.0), ("side", -math.pi / 2), ("back", math.pi)):
        cam.location = (5.3 * math.sin(yaw), -5.3 * math.cos(yaw), 0.5)
        cam.rotation_euler = (Vector((0, 0, 0.5)) - cam.location).to_track_quat("-Z", "Y").to_euler()
        scene.render.filepath = tmp
        bpy.ops.render.render(write_still=True); shots += 1
        img = bpy.data.images.load(tmp); px = np.empty(len(img.pixels), dtype=np.float32); img.pixels.foreach_get(px); bpy.data.images.remove(img)
        raw = px.reshape(scene.render.resolution_y, scene.render.resolution_x, 4)[:, :, :3]
        px = raw > 0.5
        is_ = lambda c: np.all(px == np.array(c, dtype=bool), axis=2)
        bare = {n: int(is_(c[1]).sum()) for n, c in COLOR.items() if n in clothes}
        # 옷 색에 사방(위·아래·왼쪽·오른쪽 R 픽셀 거리)이 둘러싸인 회색 털: 옷 한가운데나 옷과 옷 사이 좁은 틈으로 보이는 털(팔·꼬리처럼 넓은 것은 가운데가 둘러싸이지 않는다)
        m = np.all(np.abs(raw - 0.25) < 0.1, axis=2); g = np.any([is_(c[0]) for n, c in COLOR.items() if n in clothes], axis=0); R = 9
        m[R:, :] &= g[:-R, :]; m[:-R, :] &= g[R:, :]; m[:, R:] &= g[:, :-R]; m[:, :-R] &= g[:, R:]; m[:R, :] = m[-R:, :] = False; m[:, :R] = m[:, -R:] = False
        hit = {n: c for n, c in bare.items() if c >= MIN_PX}, int(m.sum())
        if hit[0] or hit[1] >= 2:
            os.replace(tmp, os.path.join(out, f"{body}_{anim}_{frame}_{view}.png"))
            found.append({"anim": anim, "frame": frame, "view": view, "bare_px": hit[0], "speck_px": hit[1]})

look("rest", 0)
arm.data.pose_position = "POSE"
for act in sorted(bpy.data.actions, key=lambda a: a.name):
    arm.animation_data.action = act
    arm.animation_data.action_slot = act.slots[0]
    f0, f1 = act.frame_range
    for k in (0.25, 0.5, 0.75):
        scene.frame_set(round(f0 + (f1 - f0) * k))
        look(act.name, scene.frame_current)
if os.path.exists(tmp):
    os.remove(tmp)
json.dump(found, open(os.path.join(out, body + ".json"), "w"), indent=1)
bare = [f for f in found if "view" in f]
print(f"WEAR {body}: 장면 {shots}개 가운데 털이 보이는 장면 {len(bare)}개(픽셀 합 {sum(sum(f['bare_px'].values()) + f['speck_px'] for f in bare)}), 옷이 튀거나 늘어난 자세 {len(found) - len(bare)}개")
for f in found:
    print("WEAR  ", json.dumps(f, ensure_ascii=False))
