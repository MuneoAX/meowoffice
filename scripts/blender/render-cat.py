# 고양이 glb 를 참고 그림 같은 조명(위·앞의 큰 면광원 + 약한 채움 + 뒤 테두리 빛, 바닥 그림자, 무광)으로 찍는다 — 모양 확인용. 모델은 만들지 않는다.
#   blender -b --python scripts/blender/render-cat.py -- <모델.glb> <출력 접두사> [옷.glb …] [--pose <동작>]   → <접두사>_front.png, <접두사>_side.png, <접두사>_back.png
#   옷(build-cat-wear.mjs 결과)을 주면 고양이 뼈대에 걸어 같이 찍는다. --pose 가 없으면 쉬는 자세, 있으면 그 동작의 가운데 프레임
import sys, math, bpy
from mathutils import Vector

args = sys.argv[sys.argv.index("--") + 1:]
pose = args.pop(args.index("--pose") + 1) if "--pose" in args else ""
glb, out, *wear = [a for a in args if a != "--pose"]
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=glb)
arm = next(o for o in bpy.data.objects if o.type == "ARMATURE")
for w in wear:  # 옷 glb 에 든 뼈대는 고양이 것과 같다 → 옷 메시만 고양이 뼈대로 옮기고 나머지는 버린다
    old = set(bpy.data.objects)
    bpy.ops.import_scene.gltf(filepath=w)
    for o in set(bpy.data.objects) - old:
        if o.type == "MESH" and o.modifiers:  # 뼈 모양 표시용 공(수식어 없음)은 옷이 아니다
            arm.location.z = max(arm.location.z, -min((o.matrix_world @ v.co).z for v in o.data.vertices))  # 신 밑창이 발바닥 아래로 내려온 만큼 고양이를 올린다(앱도 extras.meowWear.sole 로 그렇게 한다)
            o.parent = arm
            o.modifiers[0].object = arm
        else:
            bpy.data.objects.remove(o)
if pose:
    act = bpy.data.actions[pose]
    for t in list(arm.animation_data.nla_tracks):
        arm.animation_data.nla_tracks.remove(t)
    arm.animation_data.action = act
    arm.animation_data.action_slot = act.slots[0]
    bpy.context.scene.frame_set(int(sum(act.frame_range) / 2))
else:
    arm.data.pose_position = "REST"  # 불러오면 첫 동작이 걸려 있다

scene = bpy.context.scene
scene.render.engine = "CYCLES"
scene.cycles.samples = 96
scene.cycles.use_denoising = True
scene.render.resolution_x, scene.render.resolution_y = 760, 1070
scene.view_settings.view_transform = "Standard"
world = bpy.data.worlds.new("w"); scene.world = world; world.use_nodes = True
world.node_tree.nodes["Background"].inputs[0].default_value = (1, 1, 1, 1)
world.node_tree.nodes["Background"].inputs[1].default_value = 0.3  # 고른 주변광
scene.render.film_transparent = True  # 배경은 비워 두고(흰 바탕에 얹는다) 바닥은 그림자만 받는다

# 바닥: 접지 그림자만 받는 면
bpy.ops.mesh.primitive_plane_add(size=40)
bpy.context.object.is_shadow_catcher = True

def area(name, loc, size, watts):
    d = bpy.data.lights.new(name, "AREA"); d.size = size; d.energy = watts
    o = bpy.data.objects.new(name, d); scene.collection.objects.link(o); o.location = loc
    o.rotation_euler = (Vector((0, 0, 0.55)) - Vector(loc)).to_track_quat("-Z", "Y").to_euler()
    return o

cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam")); scene.collection.objects.link(cam); scene.camera = cam
cam.data.lens = 85; cam.data.sensor_fit = "VERTICAL"
# glTF 정면(+Z)은 Blender 의 -Y. 앞: 카메라가 -Y 쪽, 옆(얼굴이 그림 오른쪽): 카메라가 -X 쪽, 뒤: +Y 쪽
for name, yaw in (("front", 0.0), ("side", -math.pi / 2), ("back", math.pi)):
    for o in [x for x in bpy.data.objects if x.type == "LIGHT"]:
        bpy.data.objects.remove(o)
    rot = lambda v: (v[0] * math.cos(yaw) - v[1] * math.sin(yaw), v[0] * math.sin(yaw) + v[1] * math.cos(yaw), v[2])
    area("key", rot((-1.2, -3.0, 3.4)), 4.0, 230)   # 위·앞의 큰 면광원
    area("fill", rot((2.6, -2.2, 1.0)), 4.0, 45)    # 약한 채움
    area("rim", rot((0.8, 3.0, 2.4)), 2.0, 90)     # 뒤 테두리 빛
    cam.location = rot((0, -5.3, 0.5))
    cam.rotation_euler = (Vector((0, 0, 0.5)) - cam.location).to_track_quat("-Z", "Y").to_euler()
    scene.render.filepath = f"{out}_{name}.png"
    bpy.ops.render.render(write_still=True)
