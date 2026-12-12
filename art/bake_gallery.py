"""Author the room, bake irradiance and render an empty-room HDR panorama in Cycles.

blender -b -t 8 --factory-startup --python-exit-code 1 -P art/bake_gallery.py
python -B art/pack_gallery.py

All construction coordinates are Bevy metres, Y up. Each patch gets a unique
UV1 rectangle, including the turned rack cues and rounded upholstery. UV0 is
independent, in physical repeats. The GLB and the bake come from the same mesh.
Only the intermediate float rasters go into target, never the distribution.
"""

import ast
import math
import random
import sys
from pathlib import Path

import bpy
import numpy as np
from mathutils import Vector

BASE = Path(__file__).resolve().parents[1]
OUT = BASE / "target" / "gallery"
OUT.mkdir(exist_ok=True, parents=True)
RIG = ast.literal_eval((BASE / "assets/studio/canopy.ron").read_text())
DRAFT = "--draft" in sys.argv
SIZE = 1024 if DRAFT else 2048
RNG = random.Random(4172)
# Approximate diffuse RGB during the bake. The renderer adds its own spatially
# varying albedo, ORM and normal maps. Material names are the Rust bindings.
COLORS = {
    "wall": (94, 97, 101),
    "dado": (49, 54, 58),
    "ceiling": (128, 131, 134),
    "felt": (38, 42, 44),
    "floor": (97, 80, 70),
    "rug": (53, 56, 58),
    "bronze": (106, 75, 48),
    "brass": (188, 149, 92),
    "iron": (27, 30, 33),
    "slat": (104, 73, 53),
    "shelf": (89, 59, 45),
    "linen": (90, 86, 73),
    "seat": (64, 75, 77),
    "welt": (90, 101, 97),
    "maple": (195, 163, 115),
    "ebony": (42, 23, 16),
    "chalk": (38, 83, 103),
    "opal": (254, 240, 215),
    "glass": (163, 186, 213),
    "print": (216, 193, 154),
    "ceramic": (218, 216, 199),
    "carbon": (47, 49, 53),
}


# x/y/z in the source scene to x/y/z in Blender.
def xyz(p):
    return p[0], -p[2], p[1]


def color(rgb):
    return tuple((c / 255.0) ** 2.2 for c in rgb)


class Geometry:
    def __init__(self):
        self.vertices, self.faces, self.uv, self.charts, self.slots = [], [], [], [], []

    def patch(self, material, points, rows, cols, size, tex, density=1.0, chart_uv=None):
        """One grid patch, ccw as seen from the front. Rows cross columns in UV."""
        start = len(self.vertices)
        self.vertices.extend(map(xyz, points))
        uv = [(u / cols, v / rows) for v in range(rows + 1) for u in range(cols + 1)]
        self.uv.extend(tex(u, v) for u, v in uv)
        self.charts.append((size[0] * density, size[1] * density, start, chart_uv or uv))
        for j in range(rows):
            for i in range(cols):
                a = start + j * (cols + 1) + i
                self.faces.append((a, a + 1, a + cols + 2, a + cols + 1))
                self.slots.append(material)

    def box(self, mat, c, size, bevel=0.0, only=None, scale=1.0, vertical=False):
        r = min(bevel, min(size) * 0.45)
        half = np.array(size) * 0.5
        inner = half - r
        seed = RNG.random()
        for k in range(3):
            u, v = (k + 1) % 3, (k + 2) % 3
            if mat == "floor" and k == 1:
                u, v = 0, 2
            elif mat in ("glass", "print") and k != 1:
                u, v = 2 - k, 1
            elif (vertical and v == 1) or (not vertical and size[v] > size[u]):
                u, v = v, u

            # Extend the face into its two rounded edges with correct continuity.
            def samples(axis):
                a = half[axis]
                return [-a, r - a, a - r, a] if r else [-a, a]

            for sign in (-1, 1):
                if only is not None and sign * (k + 1) not in only:
                    continue
                forward = sign if u == (k + 1) % 3 else -sign
                us, vs = samples(u), samples(v)
                points = []
                for b in vs:
                    for a in us:
                        p = np.zeros(3)
                        p[k], p[u], p[v] = sign * half[k], a * forward, b
                        if r:
                            closest = np.clip(p, -inner, inner)
                            d = p - closest
                            p = closest + d * (r / np.linalg.norm(d))
                        points.append(p + c)

                def tex(i, j, k=k, u=u, us=us, vs=vs, forward=forward):
                    if mat == "glass":
                        # The three bays look out onto a single distant skyline.
                        if k == 2:
                            return (c[0] + (i - 0.5) * size[u]) / 7.32 + 0.5, j
                        return 0.13 + 0.74 * i, 0.27 + 0.44 * j
                    if mat == "print":
                        # One portrait and a pair of companion pieces.
                        frame = 0 if k == 0 else 1 if c[0] < 0 else 2
                        return (frame + 0.01 + 0.98 * i) / 3, j
                    a = us[round(i * (len(us) - 1))]
                    b = vs[round(j * (len(vs) - 1))]
                    if mat == "floor":
                        return (c[0] + a * forward) / 1.44, (c[2] + b) / 0.84
                    return seed + a / scale, seed * 0.43 + b / scale

                patch_uv = [(a / size[u] + 0.5, b / size[v] + 0.5) for b in vs for a in us]
                self.patch(
                    mat,
                    points,
                    len(vs) - 1,
                    len(us) - 1,
                    (size[u], size[v]),
                    tex,
                    0.4 if mat in ("glass", "opal", "iron", "brass") else 1.0,
                    patch_uv,
                )

    def shaft(self, mat, x, z, y0, y1, r0, r1, n=20):
        pts = [
            (x + r * math.cos(a), y, z - r * math.sin(a))
            for y, r in ((y0, r0), (y1, r1))
            for a in np.linspace(0.0, math.tau, n + 1)
        ]
        self.patch(mat, pts, 1, n, (math.tau * max(r0, r1), y1 - y0), lambda i, j: (i, j), 1.6)

    def rack_side(self, a, b):
        # Rotate a bevelled piece in the Y/Z wall plane about its centre.
        y, z = np.mean([a, b], axis=0)
        angle = math.atan2(b[0] - a[0], b[1] - a[1])
        length = math.dist(a, b)
        sine, cosine = math.sin(angle), math.cos(angle)
        start = len(self.vertices)
        self.box("slat", (0, 0, 0), (0.046, 0.016, length + 0.009), 0.003, scale=0.63)
        for i in range(start, len(self.vertices)):
            dx, neg_z, dy = self.vertices[i]
            self.vertices[i] = xyz(
                (4.552 + dx, y + dy * cosine - neg_z * sine, z - dy * sine - neg_z * cosine)
            )

    def atlas(self):
        # Turn the longest side horizontal, then first-fit the shelves. Border
        # texels separate islands when the game samples across their edges.
        border = 3
        charts = sorted(self.charts, key=lambda q: (-min(q[0], q[1]), -max(q[0], q[1])))
        scale = int(SIZE / math.sqrt(sum(w * h for w, h, *_ in charts)))
        while scale > 0:
            shelves = []
            coords = {}
            bottom = 0
            for w, h, idx, _ in charts:
                pw = max(3, math.ceil(scale * max(w, h))) + 2 * border
                ph = max(3, math.ceil(scale * min(w, h))) + 2 * border
                row = next((r for r in shelves if r[0] + pw <= SIZE and ph <= r[2]), None)
                if row is None:
                    row = [0, bottom, ph]
                    bottom += ph
                    shelves.append(row)
                if bottom > SIZE or pw > SIZE:
                    break
                coords[idx] = (
                    row[0] + border + 0.5,
                    row[1] + border + 0.5,
                    pw - 2 * border - 1,
                    ph - 2 * border - 1,
                )
                row[0] += pw
            else:
                break
            scale -= 1
        if scale <= 0:
            raise ValueError("insufficient area for lightmap")
        print(f"Packed {len(charts)} islands at {scale} texels/m, {bottom}/{SIZE} rows", flush=True)
        uv = np.zeros((len(self.vertices), 2), dtype=np.float32)
        for w, h, idx, patch in charts:
            x, y, pw, ph = coords[idx]
            for i, (u, v) in enumerate(patch):
                if w < h:
                    u, v = v, 1 - u
                uv[idx + i] = ((x + u * pw) / SIZE, (y + v * ph) / SIZE)
        np.save(OUT / "rects.npy", np.array(list(coords.values())))
        return uv

    def build(self):
        mesh = bpy.data.meshes.new("Practice room")
        mesh.from_pydata(self.vertices, [], self.faces)
        mesh.update()
        for name, uv in (("Surface", self.uv), ("Irradiance", self.atlas())):
            layer = mesh.uv_layers.new(name=name)
            coords = np.asarray(uv, dtype=np.float32)[np.asarray(self.faces)].ravel()
            layer.data.foreach_set("uv", coords)
        mesh.uv_layers.active_index = 0
        mesh.uv_layers[0].active_render = True
        room = bpy.data.objects.new("Practice room", mesh)
        bpy.context.collection.objects.link(room)
        ids = {}
        for k, rgb in COLORS.items():
            mat = bpy.data.materials.new("Club_" + k)
            mat.diffuse_color = (*color(rgb), 1)
            mat.roughness = 0.68
            ids[k] = len(mesh.materials)
            mesh.materials.append(mat)
        mesh.polygons.foreach_set(
            "material_index", np.array([ids[m] for m in self.slots], dtype=np.int32)
        )
        return room


def architecture(g):
    box = g.box
    # Rug, satin brass threshold and dark timber floor. All solids are in
    # metres. Only the inward-facing patches of the shell need atlas space.
    box("rug", (0, -0.012, 0), (5, 0.024, 3.55), only=(2,), scale=0.58)
    for sign in (-1, 1):
        box("floor", (0, -0.012, sign * 2.7875), (9.2, 0.024, 2.025), only=(2,))
        box("floor", (sign * 3.55, -0.012, 0), (2.1, 0.024, 3.55), only=(2,))
        box("bronze", (0, 0.0004, sign * 1.775), (5.04, 0.0008, 0.02), only=(2,))
        box("bronze", (sign * 2.5, 0.0004, 0), (0.02, 0.0008, 3.55), only=(2,))
    for side in (1, -1, 3):

        def panel(mat, bottom, top, inset, depth, face_only=False, *, side=side):
            length = 7.6 if abs(side) == 1 else 9.2
            h = top - bottom
            d = (4.6 if abs(side) == 1 else 3.8) - inset + depth / 2
            p = (math.copysign(d, side), (top + bottom) / 2, 0.0)
            dims = (depth, h, length)
            box(
                mat,
                p if side != 3 else p[::-1],
                dims if side != 3 else dims[::-1],
                0 if face_only else 0.002,
                only=(-side,) if face_only else (-side, 2, -2),
                scale=1.36,
            )

        panel("wall", 0.79, 3.55, 0, 0.10, True)
        panel("dado", 0.09, 0.79, 0.022, 0.03, True)
        panel("iron", 0, 0.09, 0.035, 0.035)
        panel("bronze", 0.092, 0.103, 0.025, 0.004)
        panel("shelf", 0.786, 0.825, 0.062, 0.068)
        panel("brass", 0.808, 0.814, 0.063, 0.004)
    for sx in (-1, 1):
        for sz in (-1, 1):
            box("iron", (sx * 4.55, 1.77, sz * 3.75), (0.135, 3.54, 0.135), 0.008)
    # The north window and clerestory have deep reveals. The glazing is
    # behind the mullions, with an emissive skyline and soft net drapes.
    box("dado", (0, 0.28, -3.87), (9.2, 0.56, 0.14), only=(3,))
    box("wall", (0, 3.285, -3.87), (9.2, 0.53, 0.14), only=(3,))
    box("shelf", (0, 0.58, -3.83), (9.2, 0.046, 0.24), 0.006)
    for x0, x1 in [(-4.6, -3.45), (-1.35, -1.05), (1.05, 1.35), (3.45, 4.6)]:
        box("wall", ((x0 + x1) / 2, 1.79, -3.87), (x1 - x0, 2.46, 0.14), 0.004)
    for cx in (-2.40, 0.0, 2.40):
        box("glass", (cx, 1.79, -3.935), (2.12, 2.48, 0.018), only=(3,))
        for dx in (-1.032, 0, 1.032):
            box("iron", (cx + dx, 1.79, -3.89), (0.043, 2.46, 0.07), 0.004)
        for y in (0.62, 2.38, 3.0):
            box("iron", (cx, y, -3.89), (2.08, 0.035, 0.07), 0.004)
        box("bronze", (cx, 2.36, -3.85), (2.06, 0.005, 0.009))
    for x in (-3.46, -1.2, 1.2, 3.46):
        # Wavy full-height fabric returns soften the edge of each window bay.
        line = np.linspace(-0.24, 0.24, 41)
        p = [
            (x + u * s, h, -3.66 + 0.058 * math.cos(u * 73) + 0.016 * math.sin(u * 29))
            for h, s in ((0.016, 1.18), (3.305, 1.0))
            for u in line
        ]
        g.patch("linen", p, 1, len(line) - 1, (0.80, 3.29), lambda u, v: (u * 2, v * 6))
    box("glass", (-4.585, 2.60, 0), (0.035, 0.76, 4.2), only=(1,))
    for y in (2.22, 2.98):
        box("iron", (-4.556, y, 0), (0.107, 0.04, 4.26), 0.004)
    for z in (-2.11, -0.7, 0.7, 2.11):
        box("iron", (-4.556, 2.6, z), (0.107, 0.79, 0.035), 0.003)
    # Recessed, indirectly lit ceiling with a dark shadow line.
    box("ceiling", (0, 3.60, 0), (9.2, 0.10, 7.6), only=(-2,))
    for s in (-1, 1):
        box("ceiling", (0, 3.43, s * 2.95), (9.2, 0.24, 1.70), only=(-2, -3 * s))
        box("ceiling", (s * 3.7, 3.43, 0), (1.8, 0.24, 4.2), only=(-2, -s))
        box("iron", (0, 3.33, s * 2.09), (5.61, 0.045, 0.032))
        box("iron", (s * 2.79, 3.33, 0), (0.032, 0.045, 4.18))
        box("opal", (0, 3.36, s * 2.085), (5.57, 0.014, 0.014))
        box("opal", (s * 2.785, 3.36, 0), (0.014, 0.014, 4.18))
    # Main view. Ribbed walnut acoustic wall, recessed wall art, banquette.
    for side, count, z0, height in [(1, 34, -2.94, 2.38), (-1, 42, -1.52, 1.24)]:
        x = side * 4.6
        zc = z0 + (count - 1) * 0.0365
        box("felt", (x - side * 0.01, 0.84 + height * 0.5, zc), (0.020, height, 0.073 * count + 0.08))
        for i in range(count):
            pos = (x - side * 0.042, 0.84 + height * 0.5, z0 + i * 0.073)
            box("slat", pos, (0.044, height, 0.045), 0.004, scale=1.6, vertical=True)
        box("iron", (x - side * 0.057, 0.85 + height, zc), (0.115, 0.054, 0.073 * count + 0.08), 0.003)
        box("opal", (x - side * 0.087, 0.821 + height, zc), (0.015, 0.011, 0.073 * count))
    # Bench upholstery has rounded corners and stitched perimeter piping.
    for z in (-2.62, -0.82):
        box("iron", (4.24, 0.174, z), (0.48, 0.346, 0.064), 0.008)
    box("shelf", (4.24, 0.372, -1.72), (0.59, 0.084, 2.27), 0.011)
    box("bronze", (3.941, 0.371, -1.72), (0.006, 0.012, 2.24))
    for z in (-2.26, -1.18):
        box("seat", (4.20, 0.462, z), (0.49, 0.105, 1.077), 0.036, scale=0.41)
        box("welt", (3.956, 0.47, z), (0.005, 0.005, 1.01), 0.002)
        box("seat", (4.466, 0.743, z), (0.135, 0.534, 1.077), 0.054, scale=0.41)
        for y in (0.59, 0.817):
            box("welt", (4.398, y, z), (0.004, 0.004, 0.977), 0.001)
        for off in (-0.33, 0, 0.33):
            box("felt", (4.398, 0.702, z + off), (0.006, 0.013, 0.013), 0.002)
    # A hardwood triangle on a brass peg, sized for five 57.15 mm balls.
    rack = [(1.472, -0.332), (1.19, -0.495), (1.19, -0.169)]
    for a, b in zip(rack, rack[1:] + rack[:1]):
        g.rack_side(a, b)
    box("brass", (4.557, 1.443, -0.332), (0.087, 0.018, 0.019), 0.005)
    box("brass", (4.513, 1.443, -0.332), (0.008, 0.026, 0.027), 0.003)
    # A low tea stand with a folded towel and a lidded porcelain mug.
    box("shelf", (4.17, 0.543, -0.227), (0.506, 0.050, 0.542), 0.012)
    box("bronze", (4.17, 0.535, -0.227), (0.509, 0.006, 0.545), 0.002)
    for dx in (-0.208, 0.208):
        for dz in (-0.222, 0.222):
            box("iron", (4.17 + dx, 0.263, -0.227 + dz), (0.042, 0.526, 0.042), 0.004)
    box("shelf", (4.17, 0.136, -0.227), (0.435, 0.031, 0.47), 0.005)
    for i in range(3):
        box(
            "linen",
            (4.134 + i * 0.003, 0.58 + i * 0.021, -0.338),
            (0.257, 0.022, 0.183),
            0.01,
            scale=0.19,
        )
    x, z = 4.102, -0.103
    for mat, lo, hi, r0, r1 in [
        ("ceramic", 0.568, 0.577, 0.028, 0.028),
        ("ceramic", 0.577, 0.675, 0.033, 0.042),
        ("brass", 0.675, 0.678, 0.042, 0.042),
        ("ceramic", 0.678, 0.681, 0.046, 0.046),
        ("ceramic", 0.681, 0.694, 0.046, 0.009),
        ("ceramic", 0.694, 0.702, 0.008, 0.009),
        ("ceramic", 0.702, 0.704, 0.009, 0.0001),
    ]:
        g.shaft(mat, x, z, lo, hi, r0, r1, 24)
    for h in (0.599, 0.655):
        box("ceramic", (x, h, z + 0.049), (0.009, 0.009, 0.037), 0.004)
    box("ceramic", (x, 0.627, z + 0.065), (0.009, 0.06, 0.009), 0.004)
    # Small framed lithographs. Raised trim and separate picture lights.
    for face, pos in [(1, 0.385), (3, -1.65), (3, 1.65)]:

        def picture(mat, dx, y, d, w, h, depth, bevel=0, *, face=face, pos=pos):
            c = (4.6 - d if face == 1 else 3.8 - d, y, pos + dx)
            size = (depth, h, w)
            box(
                mat,
                c if face == 1 else c[::-1],
                size if face == 1 else size[::-1],
                bevel,
                only=(-face,) if mat == "print" else None,
            )

        picture("iron", 0, 1.715, 0.056, 1.02, 1.245, 0.071, 0.006)
        picture("linen", 0, 1.715, 0.093, 0.965, 1.19, 0.012)
        picture("print", 0, 1.715, 0.101, 0.841, 1.062, 0.004)
        for s in (-1, 1):
            picture("brass", s * 0.483, 1.715, 0.103, 0.012, 1.20, 0.013, 0.002)
            picture("brass", 0, 1.715 + s * 0.598, 0.103, 0.98, 0.012, 0.013, 0.002)
            picture("bronze", s * 0.22, 2.367, 0.145, 0.018, 0.018, 0.28)
        picture("bronze", 0, 2.351, 0.27, 0.716, 0.04, 0.061, 0.005)
        picture("opal", 0, 2.329, 0.27, 0.682, 0.009, 0.024)
    # Individual brass rests on a standing cue rack, ferrules and blue tips.
    box("shelf", (4.516, 0.158, 1.958), (0.156, 0.074, 1.114), 0.01)
    box("shelf", (4.537, 1.252, 1.958), (0.108, 0.099, 1.114), 0.008)
    for y in (0.15, 1.245):
        box("brass", (4.433 if y < 1 else 4.478, y, 1.958), (0.011, 0.012, 1.053), 0.001)
    for i in range(6):
        z = 1.508 + 0.18 * i
        x = 4.458
        box("bronze", (x + 0.014, 1.25, z), (0.077, 0.019, 0.047), 0.006)
        for mat, y0, y1, r0, r1 in [
            ("iron", 0.194, 0.222, 0.017, 0.016),
            ("ebony", 0.222, 0.54, 0.016, 0.0135),
            ("brass", 0.54, 0.553, 0.0135, 0.0135),
            ("ebony", 0.553, 0.73, 0.0135, 0.012),
            ("bronze", 0.73, 0.743, 0.012, 0.012),
            ("maple", 0.743, 1.639, 0.012, 0.005),
            ("brass", 1.639, 1.65, 0.005, 0.005),
            ("chalk", 1.65, 1.655, 0.005, 0.005),
        ]:
            if mat == "maple" and i in (1, 4):
                mat = "carbon"
            if mat == "ebony" and i in (2, 3):
                mat = "shelf"
            g.shaft(mat, x, z, y0, y1, r0, r1)
    for z in (1.09, 1.15):
        box("chalk", (4.563, 0.837, z), (0.025, 0.024, 0.025), 0.002)
    for z in (1.20, 2.716):
        box("iron", (4.537, 1.77, z), (0.125, 0.41, 0.060), 0.008)
        box("brass", (4.470, 1.77, z), (0.012, 0.35, 0.061), 0.005)
        box("opal", (4.46, 1.77, z), (0.014, 0.327, 0.018), 0.004)


def fixtures():
    def area(name, at, to, w, h, watts, tint):
        lamp = bpy.data.lights.new(name, "AREA")
        lamp.shape, lamp.size, lamp.size_y = "RECTANGLE", w, h
        lamp.energy, lamp.color = watts, tint
        obj = bpy.data.objects.new(name, lamp)
        bpy.context.collection.objects.link(obj)
        obj.location = xyz(at)
        obj.rotation_euler = (Vector(xyz(to)) - obj.location).to_track_quat("-Z", "Y").to_euler()
        return obj

    height, rgb, strips = RIG
    # One Cycles unit represents 100 cd/m². Real strip meshes are rendered
    # separately in Bevy, so they must not be visible on the HDR panorama.
    for x, z, width, depth in strips:
        obj = area(
            "Canopy",
            (x, height, z),
            (x, 0, z),
            width,
            depth,
            max(rgb) * width * depth * math.pi / 100.0,
            [c / max(rgb) for c in rgb],
        )
        obj.rotation_euler = (0, 0, 0)
    # Broad light through the sheers and a series of warm gallery lights.
    warm = (1.0, 0.72, 0.46)
    for z in (-2.26, -0.98, 2.1):
        area("Wall wash", (3.75, 3.27, z), (4.61, 1.32, z), 0.45, 0.23, 12.0, warm)
    for x in (-1.65, 1.65):
        area("Frame", (x, 2.316, 3.54), (x, 1.45, 3.71), 0.65, 0.065, 2.1, warm)
    area("Frame", (4.34, 2.316, 0.385), (4.51, 1.45, 0.385), 0.65, 0.065, 2.1, warm)
    for s in (-1, 1):
        area("Reveal", (0, 3.4, s * 2.0), (0, 3.55, s * 1.91), 5.4, 0.055, 24.0, warm)
        area("Return", (s * 2.71, 3.4, 0), (s * 2.6, 3.55, 0), 0.055, 3.96, 18.0, warm)
        area("West", (s * 1.1, 2.7, -3.53), (s * 0.6, 0.25, 0.9), 1.7, 1.8, 23.0, (0.73, 0.84, 1.0))
    area("Above rack", (4.35, 2.20, 1.98), (4.58, 1.1, 1.98), 1.22, 0.07, 3.3, warm)
    area("Ribs", (4.49, 3.17, -1.73), (4.57, 0.80, -1.73), 2.3, 0.045, 6.0, warm)
    area("Cove", (-4.47, 2.01, 0), (-4.58, 0.70, 0), 3.0, 0.04, 6.0, warm)


def bake_room():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.max_bounces = 5
    scene.cycles.diffuse_bounces = 4
    scene.cycles.sample_clamp_indirect = 12.0
    scene.cycles.use_denoising = True
    geo = Geometry()
    architecture(geo)
    room = geo.build()
    room.select_set(True)
    bpy.context.view_layer.objects.active = room
    # Keep material names but skip shader graphs. Rust supplies mipmapped
    # finishes from the existing KTX2 library. Avoid re-encoding them as PNG.
    bpy.ops.export_scene.gltf(
        filepath=str(OUT / "gallery.glb"),
        export_format="GLB",
        use_selection=True,
        export_texcoords=True,
        export_tangents=True,
        export_materials="EXPORT",
        export_yup=True,
    )
    fixtures()
    lm = bpy.data.images.new("Lightmap", width=SIZE, height=SIZE, float_buffer=True)
    lm.colorspace_settings.name = "Non-Color"
    for mat in room.data.materials:
        key = mat.name[5:]
        mat.use_nodes = True
        graph = mat.node_tree
        surface = graph.nodes.get("Principled BSDF")
        surface.inputs["Base Color"].default_value = (*color(COLORS[key]), 1)
        surface.inputs["Roughness"].default_value = 0.65
        if key == "opal":
            surface.inputs["Emission Color"].default_value = (1.0, 0.727, 0.49, 1)
            surface.inputs["Emission Strength"].default_value = 9.0
        elif key in ("print", "glass"):
            file = OUT / (key + ".png")
            if file.exists():
                tex = graph.nodes.new("ShaderNodeTexImage")
                tex.image = bpy.data.images.load(str(file))
                uv = graph.nodes.new("ShaderNodeUVMap")
                uv.uv_map = "Surface"
                graph.links.new(uv.outputs[0], tex.inputs[0])
                graph.links.new(tex.outputs[0], surface.inputs["Base Color"])
                if key == "glass":
                    graph.links.new(tex.outputs[0], surface.inputs["Emission Color"])
            elif key == "glass":
                surface.inputs["Emission Color"].default_value = (0.45, 0.62, 0.81, 1)
            if key == "glass":
                surface.inputs["Emission Strength"].default_value = 7.8
        target = graph.nodes.new("ShaderNodeTexImage")
        target.image = lm
        graph.nodes.active = target
    # The cabinet casts onto the rug, but only the room receives this UV
    # bake. Keep all six feet and the open bays between the aprons. A solid
    # box here would give the rug a rectangular patch of unbroken shadow.
    scene.cycles.samples = 5 if DRAFT else 96
    scene.cycles.use_adaptive_sampling = False
    previous = set(scene.objects)
    bpy.ops.import_scene.gltf(filepath=str(BASE / "assets/models/q8-cabinet.glb"))
    # Only the slate and playing surface are built at runtime.
    bpy.ops.mesh.primitive_cube_add(size=1.0, location=(0, 0, 0.802))
    deck = bpy.context.object
    deck.dimensions = (2.80, 1.52, 0.072)
    deck.data.materials.append(bpy.data.materials["Club_ebony"])
    blockers = set(scene.objects) - previous
    bpy.ops.object.select_all(action="DESELECT")
    bpy.context.view_layer.objects.active = room
    room.select_set(True)
    print("Baking diffuse room light", flush=True)
    bpy.ops.object.bake(
        type="DIFFUSE",
        pass_filter={"DIRECT", "INDIRECT"},
        margin=3,
        margin_type="EXTEND",
        uv_layer="Irradiance",
        use_clear=True,
    )
    raw = np.empty(SIZE * SIZE * 4, dtype=np.float32)
    lm.pixels.foreach_get(raw)
    tex = raw.reshape((SIZE, SIZE, 4))[::-1, :, :3]
    print("Lightmap levels", np.percentile(tex, [0, 10, 50, 95, 99, 100]), flush=True)
    np.save(OUT / "light.npy", tex)
    # Remove table before the environment capture. The playfield, nearby
    # balls, cue, rail and canopy are all analytic hits in the fragment pass.
    for obj in blockers:
        bpy.data.objects.remove(obj, do_unlink=True)
    if "--light-only" in sys.argv:
        return
    camera = bpy.data.cameras.new("Reflection probe")
    camera.type = "PANO"
    camera.panorama_type = "EQUIRECTANGULAR"
    scene.camera = bpy.data.objects.new("Reflection probe", camera)
    bpy.context.collection.objects.link(scene.camera)
    scene.camera.location = xyz((0, 0.826575, 0))
    scene.camera.rotation_euler = (math.pi / 2, 0, 0)
    scene.cycles.samples = 6 if DRAFT else 48
    scene.cycles.use_adaptive_sampling = True
    scene.cycles.adaptive_threshold = 0.02
    scene.render.resolution_y = 512 if DRAFT else 1024
    scene.render.resolution_x = 2 * scene.render.resolution_y
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "OPEN_EXR"
    scene.render.image_settings.color_depth = "32"
    scene.render.filepath = str(OUT / "panorama.exr")
    bpy.ops.render.render(write_still=True)
    frame = bpy.data.images.load(scene.render.filepath)
    buf = np.empty(len(frame.pixels), dtype=np.float32)
    frame.pixels.foreach_get(buf)
    data = buf.reshape((frame.size[1], frame.size[0], 4))[::-1, :, :3]
    # From Blender's -Z world front to the sampling atlas's +Z front.
    data = np.roll(data[:, ::-1], frame.size[0] // 2, axis=1)
    np.save(OUT / "panorama.npy", data)


if __name__ == "__main__":
    bake_room()
