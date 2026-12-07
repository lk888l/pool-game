"""Rebuild the editable Blender scenes and their runtime GLB exports.

    blender --background --factory-startup --python art/build_models.py

Blender 4.5 LTS. Authoring units are metres, +X follows the long cushion, and
Blender +Z is up. glTF conversion maps up to Bevy +Y. Both cabinets and lights
use independent named components in the .blend. Only the GLBs batch by finish.
"""

import math
import struct
import zlib
from pathlib import Path

import bpy
import numpy as np


ART = Path(__file__).resolve().parent
OUTPUT = ART.parent / "assets" / "models"
TEXTURES = OUTPUT / "textures"
REFERENCE = "https://www.joybilliard.com/billiards-table/chinese-eight-ball-billiards-table.html"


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
    h, w, _ = arr.shape
    raw = np.concatenate(
        [np.zeros((h, 1), dtype=np.uint8), arr.reshape(h, w * 3)], axis=1
    ).tobytes()

    def chunk(kind, payload):
        return (
            struct.pack(">I", len(payload))
            + kind
            + payload
            + struct.pack(">I", zlib.crc32(kind + payload) & 0xFFFFFFFF)
        )

    header = struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)
    path.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def generate_textures(tex_dir):
    """Generate all seamless PBR texture sets (color, ORM, normal) in tex_dir."""
    tex_dir.mkdir(parents=True, exist_ok=True)
    rng = np.random.default_rng(202608)

    # 1. Brushed Champagne Gold (1024x1024): crisp anisotropic Q8 diamond-cut metallic finish.
    shape = (1024, 1024)
    fine = tile_noise(rng, shape, 0.80, 48.0)
    mid = tile_noise(rng, shape, 2.0, 92.0)
    micro = tile_noise(rng, shape, 1.1, 2.2)
    macro = tile_noise(rng, shape, 56.0, 112.0)
    h_gold = 0.64 * fine + 0.25 * mid + 0.11 * micro
    brush_tone = 0.68 * fine + 0.32 * mid
    col_gold = (
        np.array([226.0, 186.0, 118.0])
        + brush_tone[:, :, None] * np.array([7.0, 5.8, 4.0])
        + macro[:, :, None] * np.array([3.6, 2.9, 1.9])
    )
    ao_gold = np.clip(0.985 + 0.015 * np.clip(h_gold, -1.6, 1.0), 0.94, 1.0)
    rough_gold = np.clip(0.195 - 0.032 * fine - 0.018 * mid + 0.012 * macro, 0.14, 0.26)
    metal_gold = np.clip(0.96 + 0.014 * fine + 0.008 * macro, 0.93, 0.99)
    write_png(tex_dir / "brushed-gold-color.png", col_gold)
    write_png(tex_dir / "brushed-gold-orm.png", pack_orm(ao_gold, rough_gold, metal_gold))
    write_png(tex_dir / "brushed-gold-normal.png", height_to_normal(h_gold, 0.14))

    # 2. Burnished Gold Edge (512x512): mirror-burnished high-polish metallic chamfer trim.
    shape = (512, 512)
    fine = tile_noise(rng, shape, 1.0, 52.0)
    sheen = tile_noise(rng, shape, 18.0, 56.0)
    h_rolled = 0.72 * fine + 0.28 * sheen
    col_rolled = (
        np.array([242.0, 206.0, 140.0])
        + fine[:, :, None] * np.array([5.2, 4.4, 3.0])
        + sheen[:, :, None] * np.array([3.0, 2.5, 1.8])
    )
    ao_rolled = np.clip(0.99 + 0.01 * np.clip(h_rolled, -1.2, 1.0), 0.97, 1.0)
    rough_rolled = np.clip(0.115 - 0.018 * fine + 0.010 * sheen, 0.085, 0.155)
    metal_rolled = np.clip(0.975 + 0.010 * fine, 0.96, 0.995)
    write_png(tex_dir / "burnished-gold-color.png", col_rolled)
    write_png(tex_dir / "burnished-gold-orm.png", pack_orm(ao_rolled, rough_rolled, metal_rolled))
    write_png(tex_dir / "burnished-gold-normal.png", height_to_normal(h_rolled, 0.09))

    # 3. Antique Bronze Reveal (512x512): dark oiled & hand-brushed bronze patina.
    shape = (512, 512)
    fine = tile_noise(rng, shape, 0.80, 26.0)
    mid = tile_noise(rng, shape, 2.0, 44.0)
    patina = tile_noise(rng, shape, 14.0, 22.0)
    pits = np.minimum(tile_noise(rng, shape, 1.0, 1.5) + 1.25, 0.0)
    h_bronze = 0.48 * fine + 0.24 * mid + 0.14 * patina + 0.48 * pits
    col_bronze = (
        np.array([82.0, 56.0, 35.0])
        + fine[:, :, None] * np.array([7.0, 5.2, 3.4])
        + patina[:, :, None] * np.array([7.5, 5.5, 3.5])
        + pits[:, :, None] * np.array([10.0, 7.2, 4.8])
    )
    ao_bronze = np.clip(0.96 + 0.05 * pits + 0.018 * np.clip(fine, -1.5, 1.0), 0.84, 1.0)
    rough_bronze = np.clip(0.285 - 0.032 * fine - 0.028 * patina - 0.038 * pits, 0.22, 0.38)
    metal_bronze = np.clip(0.86 + 0.025 * fine + 0.020 * patina + 0.035 * pits, 0.80, 0.92)
    write_png(tex_dir / "antique-bronze-color.png", col_bronze)
    write_png(tex_dir / "antique-bronze-orm.png", pack_orm(ao_bronze, rough_bronze, metal_bronze))
    write_png(tex_dir / "antique-bronze-normal.png", height_to_normal(h_bronze, 0.22))

    # 4. Toned Maple / Architectural Hardwood Veneer (1024x512, U along fibres).
    h, w = 512, 1024
    yy, xx = np.indices((h, w), dtype=np.float64)
    u = (xx / w) * math.tau
    v = (yy / h) * math.tau
    warp_low = tile_noise(rng, (h, w), 22.0, 72.0)
    warp_mid = tile_noise(rng, (h, w), 7.5, 32.0)
    cathedral = (
        0.65 * np.sin(u + 0.45 * np.sin(v))
        + 0.28 * np.cos(2.0 * u - 0.5 * v)
        + 0.85 * warp_low
        + 0.22 * warp_mid
    )
    phase = 6.0 * v + 2.8 * cathedral
    saw = np.sin(phase) + 0.42 * np.sin(2.0 * phase + 0.45) + 0.18 * np.sin(3.0 * phase + 0.90)
    latewood = np.clip((saw - 0.18) / 1.32, 0.0, 1.0) ** 1.90
    sub_ring = np.clip((np.sin(2.0 * phase + 1.2) - 0.35) / 0.65, 0.0, 1.0) ** 2.1
    fibres = tile_noise(rng, (h, w), 0.95, 42.0)
    fine_fibres = tile_noise(rng, (h, w), 0.55, 18.0)
    curl = tile_noise(rng, (h, w), 52.0, 24.0)
    pore_raw = tile_noise(rng, (h, w), 0.65, 8.5)
    pores = np.clip(-(pore_raw + 1.20), 0.0, 2.2) * (0.40 + 0.60 * latewood)
    col_wood = (
        np.array([138.0, 84.0, 44.0])
        + latewood[:, :, None] * np.array([-64.0, -44.0, -26.0])
        + sub_ring[:, :, None] * np.array([-19.0, -13.0, -8.0])
        + fibres[:, :, None] * np.array([9.0, 6.2, 3.8])
        + fine_fibres[:, :, None] * np.array([4.6, 3.2, 2.0])
        + curl[:, :, None] * np.array([4.2, 2.8, 1.5])
        - pores[:, :, None] * np.array([32.0, 23.0, 15.0])
    )
    h_wood = (
        0.24 * fine_fibres
        + 0.16 * fibres
        - 0.28 * latewood
        - 1.30 * pores
    )
    ao_wood = np.clip(1.0 - 0.20 * pores - 0.05 * latewood, 0.72, 1.0)
    rough_wood = np.clip(
        0.245 + 0.068 * pores + 0.032 * latewood - 0.012 * curl + 0.012 * fine_fibres,
        0.20,
        0.36,
    )
    metal_wood = np.zeros_like(rough_wood)
    write_png(tex_dir / "toned-maple.png", col_wood)
    write_png(tex_dir / "toned-maple-orm.png", pack_orm(ao_wood, rough_wood, metal_wood))
    write_png(tex_dir / "toned-maple-normal.png", height_to_normal(h_wood, 0.34))

    # 5. Graphite Powdercoat (256x256): underframe (black) & luminaire housing (shell).
    shape = (256, 256)
    pebble_mid = tile_noise(rng, shape, 1.6, 1.6)
    pebble_fine = tile_noise(rng, shape, 0.75, 0.75)
    mica = np.clip(tile_noise(rng, shape, 0.55, 0.55) - 1.25, 0.0, 2.0)
    macro = tile_noise(rng, shape, 14.0, 14.0)
    h_powder = 0.55 * pebble_mid + 0.45 * pebble_fine
    nrm_powder = height_to_normal(h_powder, 0.24)
    ao_powder = np.clip(0.96 + 0.03 * np.clip(h_powder, -1.5, 1.0), 0.88, 1.0)

    col_underframe = (
        np.array([36.0, 35.0, 34.0])
        + pebble_mid[:, :, None] * np.array([2.0, 1.9, 1.8])
        + mica[:, :, None] * np.array([11.0, 10.8, 10.4])
        + macro[:, :, None] * np.array([0.8, 0.8, 0.8])
    )
    rough_underframe = np.clip(0.46 - 0.032 * pebble_mid - 0.050 * mica + 0.010 * macro, 0.38, 0.54)
    metal_underframe = np.clip(0.18 + 0.10 * mica, 0.12, 0.34)
    write_png(tex_dir / "graphite-underframe-color.png", col_underframe)
    write_png(
        tex_dir / "graphite-underframe-orm.png",
        pack_orm(ao_powder, rough_underframe, metal_underframe),
    )
    write_png(tex_dir / "graphite-powdercoat-normal.png", nrm_powder)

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

    # 7. Molded Isolation Rubber (256x256): fine matte vulcanized grain.
    shape = (256, 256)
    grain_r = 0.60 * tile_noise(rng, shape, 1.0, 1.0) + 0.40 * tile_noise(rng, shape, 2.5, 2.5)
    ao_rub = np.clip(0.96 + 0.03 * np.clip(grain_r, -1.5, 1.0), 0.88, 1.0)
    rough_rub = np.clip(0.80 - 0.03 * grain_r, 0.74, 0.86)
    metal_rub = np.zeros_like(rough_rub)
    write_png(tex_dir / "isolation-rubber-orm.png", pack_orm(ao_rub, rough_rub, metal_rub))
    write_png(tex_dir / "isolation-rubber-normal.png", height_to_normal(grain_r, 0.18))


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

def cabinet():
    gold = finish(
        "Champagne gold satin lacquer",
        (226, 186, 118),
        0.96,
        0.20,
        color_tex=TEXTURES / "brushed-gold-color.png",
        orm_tex=TEXTURES / "brushed-gold-orm.png",
        normal_tex=TEXTURES / "brushed-gold-normal.png",
        clearcoat=0.22,
        clearcoat_roughness=0.14,
        uv_scale=(0.18, 0.18),
    )
    rolled = finish(
        "Burnished gold edge",
        (242, 206, 140),
        0.98,
        0.12,
        color_tex=TEXTURES / "burnished-gold-color.png",
        orm_tex=TEXTURES / "burnished-gold-orm.png",
        normal_tex=TEXTURES / "burnished-gold-normal.png",
        uv_scale=(0.18, 0.18),
    )
    bronze = finish(
        "Antique bronze reveal",
        (82, 56, 35),
        0.86,
        0.29,
        color_tex=TEXTURES / "antique-bronze-color.png",
        orm_tex=TEXTURES / "antique-bronze-orm.png",
        normal_tex=TEXTURES / "antique-bronze-normal.png",
        uv_scale=(0.24, 0.24),
    )
    black = finish(
        "Graphite underframe",
        (36, 35, 34),
        0.18,
        0.46,
        color_tex=TEXTURES / "graphite-underframe-color.png",
        orm_tex=TEXTURES / "graphite-underframe-orm.png",
        normal_tex=TEXTURES / "graphite-powdercoat-normal.png",
        uv_scale=(0.18, 0.18),
    )
    steel = finish(
        "Nickel screw",
        (186, 190, 188),
        0.94,
        0.22,
        color_tex=TEXTURES / "brushed-steel-color.png",
        orm_tex=TEXTURES / "brushed-steel-orm.png",
        normal_tex=TEXTURES / "brushed-steel-normal.png",
        uv_scale=(0.16, 0.16),
    )
    rubber = finish(
        "Leveller isolation rubber",
        (26, 27, 27),
        0.00,
        0.80,
        orm_tex=TEXTURES / "isolation-rubber-orm.png",
        normal_tex=TEXTURES / "isolation-rubber-normal.png",
        uv_scale=(0.12, 0.12),
    )
    wood = finish(
        "Toned maple veneer",
        (255, 255, 255),
        0.00,
        0.25,
        color_tex=TEXTURES / "toned-maple.png",
        orm_tex=TEXTURES / "toned-maple-orm.png",
        normal_tex=TEXTURES / "toned-maple-normal.png",
        clearcoat=0.78,
        clearcoat_roughness=0.10,
        uv_scale=(0.48, 0.24),
    )
    bpy.context.scene["reference"] = REFERENCE
    bpy.context.scene["bed_height_metres"] = 0.798

    plate("Slate support", 0, 0, 0.580, 0.779, 2.390, 1.100, 0.058, black, 0.006)
    plate("Lower shadow rail", 0, 0, 0.545, 0.591, 2.426, 1.134, 0.066, bronze, 0.007)
    for x in (-1.06, -0.35, 0.35, 1.06):
        plate("Transverse mounting beam", x, 0, 0.634, 0.764, 0.090, 1.471, 0.009, black, 0.002)
    for y in (-0.38, 0.38):
        plate("Long mounting beam", 0, y, 0.622, 0.753, 2.756, 0.082, 0.009, black, 0.002)

    def apron(name, along_x, start, end, sign):
        axis = 0 if along_x else 1
        outer = (0.784 if along_x else 1.419) * sign
        length = end - start
        mid = (start + end) / 2

        def band(label, base, crown, offset, depth, shortening, material, bevel):
            cross = outer - sign * (offset + depth / 2)
            x, y = (mid, cross) if along_x else (cross, mid)
            along = length - shortening
            dx, dy = (along, depth) if along_x else (depth, along)
            plate(
                name + " " + label,
                x,
                y,
                base,
                crown,
                dx,
                dy,
                min(0.021, depth * 0.27),
                material,
                bevel,
                axis,
            )

        band("maple rail block", 0.723, 0.785, 0.000, 0.069, 0, wood, 0.004)
        band("undercut", 0.714, 0.728, 0.009, 0.057, 0.008, black, 0.0015)
        band("upper gilt lip", 0.697, 0.715, 0.012, 0.058, 0.009, rolled, 0.0025)
        band("champagne face", 0.572, 0.699, 0.019, 0.054, 0.016, gold, 0.007)
        band("foot moulding", 0.557, 0.581, 0.021, 0.052, 0.020, bronze, 0.0035)
        band("lower gilt lip", 0.552, 0.561, 0.023, 0.050, 0.022, rolled, 0.002)
        band("field surround", 0.591, 0.679, 0.0165, 0.005, 0.086, bronze, 0.002)
        band("veneer field", 0.595, 0.675, 0.015, 0.004, 0.098, wood, 0.0012)

    for side in (-1, 1):
        for x0, x1 in ((-1.319, -0.080), (0.080, 1.319)):
            apron(f"Long apron {side} {x0}", True, x0, x1, side)
        apron(f"End apron {side}", False, -0.682, 0.682, side)

    for x in (-1.051, 1.051):
        for y in (-0.485, 0.485):
            label = f"Pedestal ({x}, {y}) "
            turned(
                label + "isolation pad",
                x,
                y,
                [(0, 0.077), (0.009, 0.086), (0.018, 0.086), (0.021, 0.079)],
                rubber,
            )
            turned(
                label + "levelling base",
                x,
                y,
                [(0.017, 0.082), (0.020, 0.090), (0.028, 0.092), (0.035, 0.078), (0.041, 0.052)],
                steel,
            )
            turned(
                label + "threaded adjuster",
                x,
                y,
                [(0.039, 0.037), (0.065, 0.037)],
                steel,
                24,
            )
            turned(
                label + "lock nut",
                x,
                y,
                [(0.046, 0.045), (0.048, 0.050), (0.059, 0.050), (0.062, 0.045)],
                bronze,
                6,
            )

            def mould(label_suffix, levels, material, bevel=0.002, faceted=False):
                loops = [
                    octagon(x, y, radius, radius, radius * 0.44, z, math.radians(angle))
                    for z, radius, angle in levels
                ]
                return prism(label + label_suffix, loops, material, bevel, faceted=faceted)

            mould(
                "foot shoe",
                [(0.062, 0.081, 0), (0.074, 0.109, 0), (0.086, 0.115, 0), (0.096, 0.113, 0)],
                bronze,
            )
            mould(
                "foot bead",
                [(0.096, 0.111, 0), (0.103, 0.115, 0), (0.109, 0.111, 0)],
                rolled,
            )
            mould(
                "diamond cut gold body",
                [
                    (0.108, 0.110, 0),
                    (0.143, 0.122, 0),
                    (0.206, 0.101, 8),
                    (0.337, 0.162, 23),
                    (0.379, 0.158, 23),
                    (0.479, 0.107, 0),
                    (0.505, 0.107, 0),
                ],
                gold,
                0.0024,
                True,
            )
            mould(
                "girdle fillet",
                [
                    (0.349, 0.163, 23),
                    (0.351, 0.165, 23),
                    (0.356, 0.165, 23),
                    (0.358, 0.163, 23),
                ],
                rolled,
                0.0009,
            )
            mould(
                "capital neck",
                [(0.503, 0.110, 0), (0.510, 0.121, 0), (0.518, 0.121, 0)],
                rolled,
            )
            mould(
                "capital",
                [(0.517, 0.119, 0), (0.527, 0.132, 0), (0.546, 0.139, 0), (0.564, 0.139, 0)],
                gold,
                0.003,
            )
            plate(label + "mounting block", x, y, 0.560, 0.631, 0.291, 0.291, 0.035, black, 0.004)


def luminaire():
    shell = finish(
        "Fine graphite powdercoat",
        (42, 46, 49),
        0.24,
        0.44,
        color_tex=TEXTURES / "luminaire-shell-color.png",
        orm_tex=TEXTURES / "luminaire-shell-orm.png",
        normal_tex=TEXTURES / "graphite-powdercoat-normal.png",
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
        emission=5.5,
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
    generate_textures(TEXTURES)
    save("q8-cabinet", cabinet)
    save("training-luminaire", luminaire)
