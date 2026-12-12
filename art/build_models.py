"""Refresh the editable cabinet from the runtime GLB and rebuild the luminaire.

    python art/build_q8_glb.py

    blender --background --factory-startup --python art/build_models.py

Blender 4.5 LTS. Authoring units are metres, +X follows the long cushion, and
Blender +Z is up. glTF conversion maps up to Bevy +Y. The cabinet GLB is authored in build_q8_glb.py.
"""

import math
import struct
import sys
import zlib
from pathlib import Path

import bpy
import numpy as np
from mathutils import Vector
from mathutils.bvhtree import BVHTree


ART = Path(__file__).resolve().parent
OUTPUT = ART.parent / "assets" / "models"
TEXTURES = OUTPUT / "textures"
REFERENCE = "https://www.joy147.com/newsinfo/106285.html"


# ---------------------------------------------------------------------------
# Seamless procedural PBR texture synthesis (pure NumPy, 100% periodic)
# ---------------------------------------------------------------------------

def periodic_blur(field, sigma_y, sigma_x):
    """Exact periodic 2D Gaussian blur in frequency space for seamless tiling."""
    h, w = field.shape
    fy = np.fft.fftfreq(h)[:, None]
    fx = np.fft.rfftfreq(w)[None, :]
    kernel = np.exp(-2.0 * (math.pi ** 2) * ((fy * sigma_y) ** 2 + (fx * sigma_x) ** 2))
    return np.fft.irfft2(np.fft.rfft2(field) * kernel, s=(h, w))


def tile_noise(rng, shape, sigma_y, sigma_x=None):
    if sigma_x is None:
        sigma_x = sigma_y
    v = periodic_blur(rng.standard_normal(shape), sigma_y, sigma_x)
    return (v - v.mean()) / max(float(v.std()), 1e-6)


def height_to_normal(height, strength):
    """OpenGL tangent-space normal map (+X right, +Y up in image, +Z out)."""
    du = (np.roll(height, -1, axis=1) - np.roll(height, 1, axis=1)) * (0.5 * strength)
    dv = (np.roll(height, -1, axis=0) - np.roll(height, 1, axis=0)) * (0.5 * strength)
    n = np.stack((-du, dv, np.ones_like(du)), axis=-1)
    n /= np.linalg.norm(n, axis=-1, keepdims=True)
    return (n * 0.5 + 0.5) * 255.0


def pack_orm(ao, roughness, metallic):
    """glTF 2.0 ORM packing: R=Occlusion, G=Roughness, B=Metallic."""
    return np.stack((ao, roughness, metallic), axis=-1) * 255.0


def write_png(path, rgb):
    arr = np.clip(np.rint(rgb), 0, 255).astype(np.uint8)
    h, w, channels = arr.shape
    raw = np.concatenate(
        [np.zeros((h, 1), dtype=np.uint8), arr.reshape(h, w * channels)], axis=1
    ).tobytes()

    def chunk(kind, payload):
        return (
            struct.pack(">I", len(payload))
            + kind
            + payload
            + struct.pack(">I", zlib.crc32(kind + payload) & 0xFFFFFFFF)
        )

    header = struct.pack(">IIBBBBB", w, h, 8, 6 if channels == 4 else 2, 0, 0, 0)
    path.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def generate_luminaire_textures(tex_dir):
    tex_dir.mkdir(parents=True, exist_ok=True)
    rng = np.random.default_rng(202608)
    # Preserve the published luminaire's noise sequence after separating the cabinet bake.
    rng.bit_generator.advance(9_109_296)
    shape = (256, 256)
    pebble_mid = tile_noise(rng, shape, 1.6, 1.6)
    pebble_fine = tile_noise(rng, shape, 0.75, 0.75)
    mica = np.clip(tile_noise(rng, shape, 0.55, 0.55) - 1.25, 0.0, 2.0)
    macro = tile_noise(rng, shape, 14.0, 14.0)
    h_powder = 0.55 * pebble_mid + 0.45 * pebble_fine
    nrm_powder = height_to_normal(h_powder, 0.24)
    ao_powder = np.clip(0.96 + 0.03 * np.clip(h_powder, -1.5, 1.0), 0.88, 1.0)

    write_png(tex_dir / "luminaire-shell-normal.png", nrm_powder)

    col_shell = (
        np.array([42.0, 46.0, 49.0])
        + pebble_mid[:, :, None] * np.array([2.2, 2.4, 2.5])
        + mica[:, :, None] * np.array([13.0, 14.0, 14.5])
        + macro[:, :, None] * np.array([0.9, 1.0, 1.0])
    )
    rough_shell = np.clip(0.44 - 0.032 * pebble_mid - 0.050 * mica + 0.010 * macro, 0.38, 0.52)
    metal_shell = np.clip(0.24 + 0.12 * mica, 0.18, 0.40)
    write_png(tex_dir / "luminaire-shell-color.png", col_shell)
    write_png(
        tex_dir / "luminaire-shell-orm.png",
        pack_orm(ao_powder, rough_shell, metal_shell),
    )

    # 6. Brushed Satin Nickel Steel (512x512) & Luminaire Pewter Bezel (512x512).
    shape = (512, 512)
    fine = tile_noise(rng, shape, 0.90, 40.0)
    mid = tile_noise(rng, shape, 2.4, 68.0)
    h_steel = 0.66 * fine + 0.34 * mid
    ao_steel = np.clip(0.985 + 0.015 * np.clip(h_steel, -1.5, 1.0), 0.95, 1.0)
    rough_steel = np.clip(0.215 - 0.028 * fine - 0.016 * mid, 0.16, 0.28)
    metal_steel = np.clip(0.94 + 0.014 * fine, 0.92, 0.97)
    col_steel = np.array([186.0, 190.0, 188.0]) + h_steel[:, :, None] * np.array([7.5, 7.5, 7.5])
    write_png(tex_dir / "brushed-steel-color.png", col_steel)
    write_png(tex_dir / "brushed-steel-orm.png", pack_orm(ao_steel, rough_steel, metal_steel))
    write_png(tex_dir / "brushed-steel-normal.png", height_to_normal(h_steel, 0.18))

    col_bezel = np.array([164.0, 168.0, 166.0]) + h_steel[:, :, None] * np.array([6.5, 6.5, 6.5])
    rough_bezel = np.clip(0.210 - 0.026 * fine - 0.014 * mid, 0.16, 0.27)
    write_png(tex_dir / "brushed-bezel-color.png", col_bezel)
    write_png(tex_dir / "brushed-bezel-orm.png", pack_orm(ao_steel, rough_bezel, metal_steel))
    write_png(tex_dir / "brushed-bezel-normal.png", height_to_normal(h_steel, 0.16))


# ---------------------------------------------------------------------------
# Blender PBR material wiring (standard glTF 2.0 + optional clearcoat)
# ---------------------------------------------------------------------------

def linear(value):
    value /= 255.0
    return value / 12.92 if value <= 0.04045 else ((value + 0.055) / 1.055) ** 2.4


def load_packed_image(path, colorspace):
    image = bpy.data.images.load(str(path), check_existing=True)
    image.colorspace_settings.name = colorspace
    if not image.packed_file:
        image.pack()
    return image


def gltf_material_output_group():
    group = bpy.data.node_groups.get("glTF Material Output")
    if group is None:
        group = bpy.data.node_groups.new("glTF Material Output", "ShaderNodeTree")
        group.interface.new_socket(
            name="Occlusion", in_out="INPUT", socket_type="NodeSocketFloat"
        )
    return group


def finish(
    name,
    color,
    metal,
    roughness,
    color_tex=None,
    orm_tex=None,
    normal_tex=None,
    normal_strength=1.0,
    clearcoat=0.0,
    clearcoat_roughness=0.15,
    emission=None,
    uv_scale=(0.24, 0.24),
):
    material = bpy.data.materials.new(name)
    material.use_nodes = True
    material["uv_scale_u"] = float(uv_scale[0])
    material["uv_scale_v"] = float(uv_scale[1])
    rgba = (*map(linear, color), 1.0)
    material.diffuse_color = rgba
    nt = material.node_tree
    bsdf = nt.nodes.get("Principled BSDF")
    bsdf.inputs["Base Color"].default_value = rgba
    bsdf.inputs["Metallic"].default_value = metal
    bsdf.inputs["Roughness"].default_value = roughness

    if color_tex:
        sampler = nt.nodes.new("ShaderNodeTexImage")
        sampler.image = load_packed_image(color_tex, "sRGB")
        nt.links.new(sampler.outputs["Color"], bsdf.inputs["Base Color"])

    if orm_tex:
        sampler = nt.nodes.new("ShaderNodeTexImage")
        sampler.image = load_packed_image(orm_tex, "Non-Color")
        sep = nt.nodes.new("ShaderNodeSeparateColor")
        nt.links.new(sampler.outputs["Color"], sep.inputs["Color"])
        nt.links.new(sep.outputs["Green"], bsdf.inputs["Roughness"])
        nt.links.new(sep.outputs["Blue"], bsdf.inputs["Metallic"])
        gltf_out = nt.nodes.new("ShaderNodeGroup")
        gltf_out.node_tree = gltf_material_output_group()
        nt.links.new(sep.outputs["Red"], gltf_out.inputs["Occlusion"])

    if normal_tex:
        sampler = nt.nodes.new("ShaderNodeTexImage")
        sampler.image = load_packed_image(normal_tex, "Non-Color")
        nrm = nt.nodes.new("ShaderNodeNormalMap")
        nrm.inputs["Strength"].default_value = normal_strength
        nt.links.new(sampler.outputs["Color"], nrm.inputs["Color"])
        nt.links.new(nrm.outputs["Normal"], bsdf.inputs["Normal"])

    if clearcoat > 0.0:
        bsdf.inputs["Coat Weight"].default_value = clearcoat
        bsdf.inputs["Coat Roughness"].default_value = clearcoat_roughness

    if emission:
        bsdf.inputs["Emission Color"].default_value = rgba
        bsdf.inputs["Emission Strength"].default_value = emission

    return material


# ---------------------------------------------------------------------------
# Geometry construction (exact physical dimensions preserved)
# ---------------------------------------------------------------------------

def activate(obj):
    bpy.ops.object.select_all(action="DESELECT")
    obj.select_set(True)
    bpy.context.view_layer.objects.active = obj


def uv_scales(material):
    return (
        float(material.get("uv_scale_u", 0.24)),
        float(material.get("uv_scale_v", 0.24)),
    )


def object_mesh(name, vertices, faces, material, bevel=0, uv_axis=0):
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(vertices, [], faces)
    mesh.update()
    mesh.materials.append(material)
    obj = bpy.data.objects.new(name, mesh)
    bpy.context.collection.objects.link(obj)
    uv = mesh.uv_layers.new(name="physical_uv")
    scale_u, scale_v = uv_scales(material)
    for face in mesh.polygons:
        n = face.normal
        hl = math.hypot(n.x, n.y)
        if abs(n.z) > 0.8 or hl < 1e-5:
            sign = 1.0 if n.z >= 0.0 else -1.0
            for loop in face.loop_indices:
                p = mesh.vertices[mesh.loops[loop].vertex_index].co
                uv.data[loop].uv = (p[uv_axis] / scale_u, sign * p[1 - uv_axis] / scale_v)
        else:
            hx, hy = -n.y / hl, n.x / hl
            bx, by, bz = -n.z * hy, n.z * hx, hl
            for loop in face.loop_indices:
                p = mesh.vertices[mesh.loops[loop].vertex_index].co
                u_val = (p.x * hx + p.y * hy) / scale_u
                v_val = (p.x * bx + p.y * by + p.z * bz) / scale_v
                uv.data[loop].uv = (u_val, v_val)
    if bevel:
        modifier = obj.modifiers.new("Machined radius", "BEVEL")
        modifier.width = bevel
        modifier.segments = 3
        modifier.harden_normals = True
        obj.modifiers.new("Face-weighted shading", "WEIGHTED_NORMAL")
    return obj


def prism(name, layers, material, bevel=0, uv_axis=0, faceted=False):
    """Loft matching horizontal, counterclockwise sections from foot to crown."""
    count = len(layers[0])
    vertices = [p for layer in layers for p in layer]
    faces = [list(reversed(range(count)))]
    for layer in range(len(layers) - 1):
        for i in range(count):
            j = (i + 1) % count
            a, b = layer * count + i, layer * count + j
            quad = (a, b, b + count, a + count)
            if faceted:
                faces.extend([(quad[0], quad[1], quad[2]), (quad[0], quad[2], quad[3])])
            else:
                faces.append(quad)
    faces.append(list(range(len(vertices) - count, len(vertices))))
    return object_mesh(name, vertices, faces, material, bevel, uv_axis)


def octagon(cx, cy, half_x, half_y, cut, z, angle=0):
    points = [
        (-half_x + cut, -half_y),
        (half_x - cut, -half_y),
        (half_x, -half_y + cut),
        (half_x, half_y - cut),
        (half_x - cut, half_y),
        (-half_x + cut, half_y),
        (-half_x, half_y - cut),
        (-half_x, -half_y + cut),
    ]
    co, si = math.cos(angle), math.sin(angle)
    return [(cx + x * co - y * si, cy + x * si + y * co, z) for x, y in points]


def plate(name, x, y, z0, z1, length, width, chamfer, material, bevel=0, uv_axis=0):
    return prism(
        name,
        [octagon(x, y, length / 2, width / 2, chamfer, z) for z in (z0, z1)],
        material,
        bevel,
        uv_axis,
    )


def turned(name, x, y, profile, material, steps=32):
    rings = [
        [
            (
                x + r * math.cos(math.tau * i / steps),
                y + r * math.sin(math.tau * i / steps),
                z,
            )
            for i in range(steps)
        ]
        for z, r in profile
    ]
    obj = prism(name, rings, material)
    mesh = obj.data
    uv = mesh.uv_layers["physical_uv"]
    scale_u, scale_v = uv_scales(material)
    r_ref = max(sum(r for _, r in profile) / len(profile), 0.01)
    circ = math.tau * r_ref
    arc_v = [0.0]
    for k in range(1, len(profile)):
        dz = profile[k][0] - profile[k - 1][0]
        dr = profile[k][1] - profile[k - 1][1]
        arc_v.append(arc_v[-1] + math.hypot(dz, dr))
    face_idx = 1
    for layer in range(len(profile) - 1):
        v0 = arc_v[layer] / scale_v
        v1 = arc_v[layer + 1] / scale_v
        for i in range(steps):
            face = mesh.polygons[face_idx]
            face.use_smooth = True
            u0 = (i / steps) * circ / scale_u
            u1 = ((i + 1) / steps) * circ / scale_u
            coords = ((u0, v0), (u1, v0), (u1, v1), (u0, v1))
            for loop, uv_xy in zip(face.loop_indices, coords):
                uv.data[loop].uv = uv_xy
            face_idx += 1
    return obj


# ---------------------------------------------------------------------------
# Scene builders
# ---------------------------------------------------------------------------

def bake_floor_visibility(scene):
    # Cast from the receiver through the actual cabinet. The slate, built by
    # the game above this GLB, closes the centre of the deck.
    verts, faces = [], []
    for obj in scene.objects:
        if obj.type != "MESH":
            continue
        start = len(verts)
        verts.extend(obj.matrix_world @ v.co for v in obj.data.vertices)
        faces.extend(tuple(start + i for i in f.vertices) for f in obj.data.polygons)
    first = len(verts)
    verts.extend([(-1.27, -.635, .79), (1.27, -.635, .79),
                  (1.27, .635, .79), (-1.27, .635, .79)])
    faces.extend([(first, first+1, first+2), (first, first+2, first+3)])
    tree = BVHTree.FromPolygons(verts, faces, all_triangles=True)
    w, h = 384, 288
    mask = np.zeros((h, w), dtype=np.float32)
    # Blender (X,Y,Z) corresponds to Bevy (X,-Z,Y). Alternate stratified
    # patterns between texels to avoid bands at the edges of the penumbra.
    patterns = []
    for phase in range(4):
        rays, emitters = [], []
        for i in range(32):
            u = (i + .5) / 32
            v = (i * .61803399 + phase * .25) % 1.0
            azimuth = math.tau * v
            rays.append(Vector((math.sqrt(u)*math.cos(azimuth), math.sqrt(u)*math.sin(azimuth), math.sqrt(1-u))))
            emitters.append((Vector(((u-.5)*1.92, (0.17 if i % 2 else -0.17) + (v-.5)*.085, 2.375)), .34/32))
            if i % 2 == 0:
                emitters.append((Vector(((u-.5)*2.10, 3.72, .56 + v*2.46)), .14/16))
        patterns.append((rays, emitters))
    # This mask attenuates the unshadowed area-light and room-fill share only.
    for row in range(h):
        z = ((row + .5)/h - .5) * 4.5
        for col in range(w):
            x = ((col + .5)/w - .5) * 6.0
            origin = Vector((x, -z, .001))
            rays, emitters = patterns[(col & 1) + 2*(row & 1)]
            shade = 0.0
            for direction in rays:
                hit = tree.ray_cast(origin, direction, 3.0)[3]
                if hit is not None:
                    shade += (.34/32) * (1.0 - (hit/3.0)**2)
            for position, weight in emitters:
                ray = position - origin
                if tree.ray_cast(origin, ray, ray.length)[3] is not None:
                    shade += weight
            fade = max(0.0, min(1.0, (3.0-abs(x))/.22, (2.25-abs(z))/.22))
            mask[row, col] = shade * fade
    for axis in (0, 1, 0, 1):
        mask = (np.roll(mask, 1, axis) + 2*mask + np.roll(mask, -1, axis)) * .25
    rgba = np.zeros((h, w, 4), dtype=np.uint8)
    rgba[:, :, 3] = np.rint(mask * 255)
    write_png(OUTPUT / "q8-floor-visibility.png", rgba)


def save_cabinet():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.name = "Q8 Golden Leg"
    scene.unit_settings.system = "METRIC"
    scene["reference"] = REFERENCE
    bpy.ops.import_scene.gltf(filepath=str(OUTPUT / "q8-cabinet.glb"),
                              merge_vertices=True, import_pack_images=True)
    bpy.context.preferences.filepaths.save_version = 0
    bpy.ops.wm.save_as_mainfile(filepath=str(ART / "q8-cabinet.blend"), compress=True)
    # The gallery lightmap includes the real cabinet. This separate visibility
    # texture belongs to the legacy two-strip training room only.
    if "--legacy-floor" in sys.argv:
        bake_floor_visibility(scene)


def luminaire():
    shell = finish(
        "Fine graphite powdercoat",
        (42, 46, 49),
        0.24,
        0.44,
        color_tex=TEXTURES / "luminaire-shell-color.png",
        orm_tex=TEXTURES / "luminaire-shell-orm.png",
        normal_tex=TEXTURES / "luminaire-shell-normal.png",
        uv_scale=(0.18, 0.18),
    )
    bezel = finish(
        "Pewter anodised bevel",
        (164, 168, 166),
        0.94,
        0.21,
        color_tex=TEXTURES / "brushed-bezel-color.png",
        orm_tex=TEXTURES / "brushed-bezel-orm.png",
        normal_tex=TEXTURES / "brushed-bezel-normal.png",
        uv_scale=(0.20, 0.20),
    )
    cord = finish(
        "Suspension steel",
        (134, 138, 136),
        0.94,
        0.22,
        orm_tex=TEXTURES / "brushed-steel-orm.png",
        normal_tex=TEXTURES / "brushed-steel-normal.png",
        uv_scale=(0.12, 0.12),
    )
    opal = finish(
        "Opal LED diffuser",
        (255, 250, 238),
        0.00,
        0.24,
        clearcoat=0.40,
        clearcoat_roughness=0.10,
        emission=12_700.0,  # 6,550 lm / (pi * 1.920 m * 0.085 m)
    )
    for y in (-0.17, 0.17):
        label = f"Light bar {y} "
        plate(label + "housing", 0, y, 0.002, 0.055, 2.05, 0.118, 0.018, shell, 0.005)
        plate(label + "bezel", 0, y, 0.001, 0.008, 1.954, 0.097, 0.012, bezel, 0.0015)
        plate(label + "diffuser", 0, y, -0.001, 0.004, 1.920, 0.085, 0.010, opal, 0.002)
    for x in (-0.704, 0.704):
        plate("Bridge", x, 0, 0.033, 0.062, 0.076, 0.424, 0.012, shell, 0.004)
        turned("Cable latch", x, 0, [(0.061, 0.016), (0.064, 0.019), (0.083, 0.014)], bezel, 16)
        turned("Suspension", x, 0, [(0.079, 0.0021), (1.03, 0.0021)], cord, 12)
        turned("Ceiling rose", x, 0, [(1.022, 0.028), (1.034, 0.035), (1.045, 0.035)], shell, 24)


def save(name, builder):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.unit_settings.system = "METRIC"
    scene.name = name
    builder()
    bpy.ops.object.select_all(action="SELECT")
    bpy.context.view_layer.objects.active = list(scene.objects)[0]
    bpy.ops.object.origin_set(type="ORIGIN_GEOMETRY", center="BOUNDS")
    bpy.context.preferences.filepaths.save_version = 0
    bpy.ops.wm.save_as_mainfile(filepath=str(ART / f"{name}.blend"), compress=True)

    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
    by_finish = {}
    for obj in list(scene.objects):
        activate(obj)
        for modifier in list(obj.modifiers):
            bpy.ops.object.modifier_apply(modifier=modifier.name)
        by_finish.setdefault(obj.active_material.name, []).append(obj)
    for material, objects in by_finish.items():
        activate(objects[0])
        for obj in objects[1:]:
            obj.select_set(True)
        if len(objects) > 1:
            bpy.ops.object.join()
        batched = objects[0]
        batched.name = material
        has_tex = any(
            node.type == "TEX_IMAGE" for node in batched.active_material.node_tree.nodes
        )
        if not has_tex:
            mesh = batched.data
            for uv_layer in list(mesh.uv_layers):
                mesh.uv_layers.remove(uv_layer)
        tri = batched.modifiers.new("Triangulate", "TRIANGULATE")
        tri.keep_custom_normals = True
        bpy.ops.object.modifier_apply(modifier=tri.name)

    bpy.ops.export_scene.gltf(
        filepath=str(OUTPUT / f"{name}.glb"),
        export_format="GLB",
        export_yup=True,
        export_texcoords=True,
        export_normals=True,
        export_tangents=True,
        export_materials="EXPORT",
        export_animations=False,
        export_cameras=False,
    )


if __name__ == "__main__":
    save_cabinet()
    if "--cabinet-only" not in sys.argv:
        generate_luminaire_textures(TEXTURES)
        save("training-luminaire", luminaire)
