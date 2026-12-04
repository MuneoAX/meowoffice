# 고양이 glb 를 참고 그림 같은 조명(위·앞의 큰 면광원 + 약한 채움 + 뒤 테두리 빛, 바닥 그림자, 무광)으로 찍는다 — 모양 확인용. 모델은 만들지 않는다.
#   blender -b --python scripts/blender/render-cat.py -- <모델.glb> <출력 접두사>   → <접두사>_front.png, <접두사>_side.png (쉬는 자세)
import sys, math, bpy
from mathutils import Vector

glb, out = sys.argv[sys.argv.index("--") + 1:][:2]
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=glb)
for o in bpy.data.objects:
    if o.type == "ARMATURE":
        o.data.pose_position = "REST"  # 불러오면 첫 동작이 걸려 있다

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
# glTF 정면(+Z)은 Blender 의 -Y. 앞: 카메라가 -Y 쪽, 옆(얼굴이 그림 오른쪽): 카메라가 -X 쪽
for name, yaw in (("front", 0.0), ("side", -math.pi / 2)):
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
