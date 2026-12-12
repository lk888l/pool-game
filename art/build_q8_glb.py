"""Build the authentic 6-leg JOY Q8 Golden-Leg (乔氏 Q8 金腿) cabinet GLB.

Pure Python + NumPy + Pillow glTF 2.0 binary exporter (zero Blender dependency).
Run from the workspace root:
    python art/build_q8_glb.py

Coordinates follow Bevy / glTF 2.0 Y-up metres:
- +X along the long cushions (playing bed X in [-1.270, +1.270])
- +Y up from the floor (playing cloth bed at Y = 0.798, rail underside at Y = 0.785)
- +Z across the short cushions (playing bed Z in [-0.635, +0.635])

Design reference: https://www.joy147.com/newsinfo/106285.html (Q8 乔氏金腿)
- Six faceted hexagonal "diamond" solid-wood legs finished in satin champagne gold
  (4 corner legs + 2 center legs directly beneath the middle pockets), each with
  upper & lower faceted diamond-torus bulbs and recessed panel frames on all 6 faces.
- Deep dark mahogany / oxblood-rosewood satin-lacquered cabinet aprons (大板 / 小板)
  and vertical leg pilasters (扣板 / 小扣板) — low-glare, rich deep tone with no
  washed-out specular sheen.
- Wide upper champagne-gold side trim band (插条), stepped lower gold apron valance,
  gold pilaster borders, curved antique-brass ball-return tracks (滑道), and curved
  brass rest-cue hooks (大铜钩 / 小铜钩).
"""

from __future__ import annotations

import io
import json
import math
import struct
import tempfile
import time
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw


ROOT = Path(__file__).resolve().parents[1]
OUTPUT_GLB = ROOT / "assets" / "models" / "q8-cabinet.glb"
TEX_DIR = ROOT / "assets" / "models" / "textures"


# ---------------------------------------------------------------------------
# Seamless procedural PBR textures (calm, refined, photorealistic Q8 finishes)
# ---------------------------------------------------------------------------

def periodic_blur(field: np.ndarray, sigma_y: float, sigma_x: float) -> np.ndarray:
    h, w = field.shape
    fy = np.fft.fftfreq(h)[:, None]
    fx = np.fft.rfftfreq(w)[None, :]
    kernel = np.exp(-2.0 * (math.pi ** 2) * ((fy * sigma_y) ** 2 + (fx * sigma_x) ** 2))
    return np.fft.irfft2(np.fft.rfft2(field) * kernel, s=(h, w))


def tile_noise(rng: np.random.Generator, shape: tuple[int, int], sy: float, sx: float | None = None) -> np.ndarray:
    if sx is None:
        sx = sy
    v = periodic_blur(rng.standard_normal(shape), sy, sx)
    return (v - v.mean()) / max(float(v.std()), 1e-6)


def height_to_normal(height: np.ndarray, strength: float) -> np.ndarray:
    du = (np.roll(height, -1, axis=1) - np.roll(height, 1, axis=1)) * (0.5 * strength)
    dv = (np.roll(height, -1, axis=0) - np.roll(height, 1, axis=0)) * (0.5 * strength)
    n = np.stack((-du, dv, np.ones_like(du)), axis=-1)
    n /= np.linalg.norm(n, axis=-1, keepdims=True)
    return (n * 0.5 + 0.5) * 255.0


def pack_orm(ao: np.ndarray, roughness: np.ndarray, metallic: np.ndarray) -> np.ndarray:
    return np.stack((ao, roughness, metallic), axis=-1) * 255.0


def write_asset(path: Path, data: bytes):
    if path.exists() and path.read_bytes() == data:
        return
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as stream:
        pending = Path(stream.name)
        stream.write(data)
    try:
        for attempt in range(8):
            try:
                pending.replace(path)
                break
            except PermissionError:
                if attempt == 7:
                    raise
                time.sleep(.06 * (attempt + 1))
    finally:
        pending.unlink(missing_ok=True)


def encode_png(rgb: np.ndarray, path: Path | None = None) -> bytes:
    arr = np.clip(np.rint(rgb), 0, 255).astype(np.uint8)
    img = Image.fromarray(arr, mode="RGB")
    buf = io.BytesIO()
    img.save(buf, format="PNG", optimize=True)
    data = buf.getvalue()
    if path is not None:
        write_asset(path, data)
    return data


def generate_textures() -> dict[str, dict[str, bytes]]:
    """Generate clean, low-noise, photorealistic PBR texture sets for the Q8 cabinet."""
    TEX_DIR.mkdir(parents=True, exist_ok=True)
    rng = np.random.default_rng(20260808)
    textures: dict[str, dict[str, bytes]] = {}

    # 1. Champagne Gold Satin Lacquer (512x512) — warm refined Q8 diamond leg & trim gold.
    # Calibrated to Joy Q8 photo: warm champagne-antique gold, silky satin sheen, ZERO blotchy noise.
    shape = (512, 512)
    fine = tile_noise(rng, shape, 0.70, 34.0)
    mid = tile_noise(rng, shape, 2.2, 64.0)
    micro = tile_noise(rng, shape, 1.0, 1.8)
    h_gold = 0.62 * fine + 0.24 * mid + 0.14 * micro
    col_gold = (
        np.array([225.0, 176.0, 125.0])
        + (0.65 * fine + 0.35 * mid)[:, :, None] * np.array([2.2, 1.8, 1.2])
        + micro[:, :, None] * np.array([0.8, 0.65, 0.45])
    )
    ao_gold = np.clip(0.992 + 0.008 * np.clip(h_gold, -1.4, 1.0), 0.97, 1.0)
    rough_gold = np.clip(0.29 - 0.013 * fine - 0.010 * mid + 0.007 * micro, 0.24, 0.34)
    metal_gold = np.clip(0.74 + 0.018 * fine, 0.69, 0.81)
    textures["gold"] = {
        "color": encode_png(col_gold, TEX_DIR / "brushed-gold-color.png"),
        "orm": encode_png(pack_orm(ao_gold, rough_gold, metal_gold), TEX_DIR / "brushed-gold-orm.png"),
        "normal": encode_png(height_to_normal(h_gold, 0.032), TEX_DIR / "brushed-gold-normal.png"),
    }

    # 2. Bright Satin Rose-Champagne Trim (512x512) — crisp Q8 upper side band (插条) & valance edges.
    fine = tile_noise(rng, shape, 0.65, 42.0)
    sheen = tile_noise(rng, shape, 14.0, 48.0)
    h_trim = 0.74 * fine + 0.26 * sheen
    col_trim = (
        np.array([233.0, 192.0, 153.0])
        + fine[:, :, None] * np.array([1.8, 1.5, 1.1])
        + sheen[:, :, None] * np.array([1.2, 1.0, 0.7])
    )
    ao_trim = np.clip(0.994 + 0.006 * np.clip(h_trim, -1.2, 1.0), 0.97, 1.0)
    rough_trim = np.clip(0.305 - 0.010 * fine + 0.008 * sheen, 0.26, 0.35)
    metal_trim = np.clip(0.72 + 0.010 * fine, 0.68, 0.76)
    textures["trim_gold"] = {
        "color": encode_png(col_trim, TEX_DIR / "burnished-gold-color.png"),
        "orm": encode_png(pack_orm(ao_trim, rough_trim, metal_trim), TEX_DIR / "burnished-gold-orm.png"),
        "normal": encode_png(height_to_normal(h_trim, 0.025), TEX_DIR / "burnished-gold-normal.png"),
    }

    # 3. Antique Brass / Bronze Hardware (512x512) — ball-return rails (滑道), hooks (铜钩), reveals.
    fine = tile_noise(rng, shape, 0.80, 26.0)
    patina = tile_noise(rng, shape, 16.0, 24.0)
    h_bronze = 0.65 * fine + 0.35 * patina
    col_bronze = (
        np.array([127.0, 99.0, 75.0])
        + fine[:, :, None] * np.array([3.6, 2.6, 1.8])
        + patina[:, :, None] * np.array([3.2, 2.2, 1.4])
    )
    ao_bronze = np.clip(0.975 + 0.015 * np.clip(fine, -1.5, 1.0), 0.93, 1.0)
    rough_bronze = np.clip(0.295 - 0.020 * fine - 0.014 * patina, 0.24, 0.36)
    metal_bronze = np.clip(0.88 + 0.016 * fine, 0.84, 0.92)
    textures["bronze"] = {
        "color": encode_png(col_bronze, TEX_DIR / "antique-bronze-color.png"),
        "orm": encode_png(pack_orm(ao_bronze, rough_bronze, metal_bronze), TEX_DIR / "antique-bronze-orm.png"),
        "normal": encode_png(height_to_normal(h_bronze, 0.09), TEX_DIR / "antique-bronze-normal.png"),
    }

    # 4. Deep Dark Mahogany / Oxblood-Rosewood Satin Cabinet Veneer (512x1024, U along fibres).
    # Matches Joy Q8 official dark mahogany-burgundy body (median RGB ~[44, 15, 16]),
    # low-contrast fine hardwood grain with satin-rubbed roughness (0.42..0.52) so it NEVER
    # turns milky grey or mirror-like under studio window light!
    h, w = 512, 1024
    yy, xx = np.indices((h, w), dtype=np.float64)
    u = (xx / w) * math.tau
    v = (yy / h) * math.tau
    warp_low = tile_noise(rng, (h, w), 24.0, 84.0)
    warp_mid = tile_noise(rng, (h, w), 8.0, 36.0)
    cathedral = (
        0.48 * np.sin(u + 0.38 * np.sin(v))
        + 0.20 * np.cos(2.0 * u - 0.45 * v)
        + 0.65 * warp_low
        + 0.16 * warp_mid
    )
    phase = 7.0 * v + 2.2 * cathedral
    saw = np.sin(phase) + 0.34 * np.sin(2.0 * phase + 0.45)
    latewood = np.clip((saw - 0.22) / 1.25, 0.0, 1.0) ** 2.0
    fibres = tile_noise(rng, (h, w), 1.0, 46.0)
    fine_fibres = tile_noise(rng, (h, w), 0.60, 20.0)
    curl = tile_noise(rng, (h, w), 56.0, 28.0)
    pore_raw = tile_noise(rng, (h, w), 0.70, 10.0)
    pores = np.clip(-(pore_raw + 1.45), 0.0, 1.8) * (0.35 + 0.65 * latewood)

    # Rich deep oxblood-mahogany / dark rosewood tone (matches Joy Q8 cabinet panels even under bright windows).
    col_wood = (
        np.array([79.0, 32.0, 34.0])
        + latewood[:, :, None] * np.array([-19.0, -8.5, -7.5])
        + fibres[:, :, None] * np.array([3.6, 1.5, 1.2])
        + fine_fibres[:, :, None] * np.array([1.8, 0.75, 0.62])
        + curl[:, :, None] * np.array([2.4, 1.0, 0.85])
        - pores[:, :, None] * np.array([8.5, 3.8, 3.2])
    )
    h_wood = 0.20 * fine_fibres + 0.14 * fibres - 0.22 * latewood - 0.80 * pores
    ao_wood = np.clip(1.0 - 0.10 * pores - 0.03 * latewood, 0.86, 1.0)
    # Satin-rubbed hardwood lacquer: calm roughness 0.48..0.58 (rich deep mahogany, zero grey window washout!)
    rough_wood = np.clip(
        0.515 + 0.038 * pores + 0.018 * latewood - 0.008 * curl + 0.008 * fine_fibres,
        0.47,
        0.59,
    )
    metal_wood = np.zeros_like(rough_wood)
    textures["mahogany"] = {
        "color": encode_png(col_wood, TEX_DIR / "toned-maple.png"),
        "orm": encode_png(pack_orm(ao_wood, rough_wood, metal_wood), TEX_DIR / "toned-maple-orm.png"),
        "normal": encode_png(height_to_normal(h_wood, 0.09), TEX_DIR / "toned-maple-normal.png"),
    }

    # 5. Matte Charcoal Graphite Underframe (256x256)
    shape = (256, 256)
    pebble = 0.6 * tile_noise(rng, shape, 1.6, 1.6) + 0.4 * tile_noise(rng, shape, 0.8, 0.8)
    col_under = np.array([28.0, 27.0, 27.0]) + pebble[:, :, None] * np.array([1.5, 1.5, 1.5])
    ao_under = np.clip(0.96 + 0.02 * np.clip(pebble, -1.5, 1.0), 0.90, 1.0)
    rough_under = np.clip(0.62 - 0.02 * pebble, 0.56, 0.68)
    metal_under = np.full_like(rough_under, 0.12)
    textures["graphite"] = {
        "color": encode_png(col_under, TEX_DIR / "graphite-underframe-color.png"),
        "orm": encode_png(pack_orm(ao_under, rough_under, metal_under), TEX_DIR / "graphite-underframe-orm.png"),
        "normal": encode_png(height_to_normal(pebble, 0.14), TEX_DIR / "graphite-powdercoat-normal.png"),
    }

    # 6. Matte Isolation Rubber Pad (256x256)
    grain_r = 0.6 * tile_noise(rng, shape, 1.0, 1.0) + 0.4 * tile_noise(rng, shape, 2.5, 2.5)
    col_rub = np.array([22.0, 22.0, 23.0]) + grain_r[:, :, None] * np.array([1.2, 1.2, 1.2])
    ao_rub = np.clip(0.96 + 0.02 * np.clip(grain_r, -1.5, 1.0), 0.90, 1.0)
    rough_rub = np.clip(0.84 - 0.025 * grain_r, 0.78, 0.90)
    metal_rub = np.zeros_like(rough_rub)
    textures["rubber"] = {
        "color": encode_png(col_rub),
        "orm": encode_png(pack_orm(ao_rub, rough_rub, metal_rub), TEX_DIR / "isolation-rubber-orm.png"),
        "normal": encode_png(height_to_normal(grain_r, 0.12), TEX_DIR / "isolation-rubber-normal.png"),
    }

    # Printed enamel maker's plate on the centre of each short insert.
    plate = Image.new("RGB", (384, 128), (226, 222, 207))
    pen = ImageDraw.Draw(plate)
    navy = (32, 47, 69)
    pen.rounded_rectangle((1, 1, 382, 126), radius=10, outline=(126, 113, 91), width=5)
    pen.arc((58, 34, 128, 102), 0, 160, fill=navy, width=15)
    pen.rectangle((114, 24, 128, 70), fill=navy)
    pen.ellipse((146, 23, 227, 103), fill=(36, 102, 58))
    pen.ellipse((162, 37, 211, 89), fill=(226, 222, 207))
    pen.polygon([(235, 24), (254, 24), (276, 55), (298, 24), (317, 24),
                 (284, 70), (284, 101), (268, 101), (268, 70)], fill=navy)
    textures["plate"] = {"color": encode_png(np.asarray(plate))}
    return textures


# ---------------------------------------------------------------------------
# Mesh accumulation & geometry primitives (Bevy Y-up directly!)
# ---------------------------------------------------------------------------

class MeshBucket:
    """Collects triangles for a single glTF material with crisp normals & tangents."""

    def __init__(self, uv_scale: tuple[float, float] = (0.24, 0.24)):
        self.uv_scale = uv_scale
        self.pos: list[tuple[float, float, float]] = []
        self.nrm: list[tuple[float, float, float]] = []
        self.uv: list[tuple[float, float]] = []

    def add_tri(self, p0, p1, p2, n0, n1, n2, uv0, uv1, uv2):
        # Verify geometric winding matches average normal; flip if inverted.
        ax, ay, az = p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]
        bx, by, bz = p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]
        cx = ay * bz - az * by
        cy = az * bx - ax * bz
        cz = ax * by - ay * bx
        if cx * cx + cy * cy + cz * cz < 1e-18:
            return
        nx = n0[0] + n1[0] + n2[0]
        ny = n0[1] + n1[1] + n2[1]
        nz = n0[2] + n1[2] + n2[2]
        if cx * nx + cy * ny + cz * nz < 0.0:
            p1, p2 = p2, p1
            n1, n2 = n2, n1
            uv1, uv2 = uv2, uv1
        self.pos.extend((p0, p1, p2))
        self.nrm.extend((n0, n1, n2))
        self.uv.extend((uv0, uv1, uv2))

    def add_quad_flat(self, p0, p1, p2, p3, outward=None, uv_axis: int = 0):
        self.add_flat_face((p0, p1, p2, p3), outward, uv_axis)

    def add_flat_face(self, vertices, outward, uv_axis=0):
        p0, p1, p2 = vertices[:3]
        # Compute flat face normal from (p1-p0) x (p2-p0)
        ax, ay, az = p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]
        bx, by, bz = p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]
        nx, ny, nz = ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx
        ln = math.sqrt(nx * nx + ny * ny + nz * nz)
        if ln < 1e-10:
            return
        nx, ny, nz = nx / ln, ny / ln, nz / ln
        if outward is not None and (nx * outward[0] + ny * outward[1] + nz * outward[2]) < 0.0:
            nx, ny, nz = -nx, -ny, -nz
        n = (nx, ny, nz)
        uvs = [self._project_uv(p, n, uv_axis) for p in vertices]
        for i in range(1, len(vertices) - 1):
            self.add_tri(p0, vertices[i], vertices[i+1], n, n, n, uvs[0], uvs[i], uvs[i+1])

    def add_quad_smooth(self, p0, p1, p2, p3, n0, n1, n2, n3, uv0, uv1, uv2, uv3):
        self.add_tri(p0, p1, p2, n0, n1, n2, uv0, uv1, uv2)
        self.add_tri(p0, p2, p3, n0, n2, n3, uv0, uv2, uv3)

    def _project_uv(self, p, n, uv_axis: int = 0) -> tuple[float, float]:
        su, sv = self.uv_scale
        nx, ny, nz = n
        if abs(ny) > 0.78:
            if uv_axis == 0:
                return (p[0] / su, p[2] / sv)
            return (p[2] / su, p[0] / sv)
        hl = math.hypot(nx, nz)
        if hl < 1e-5:
            return (p[0] / su, p[1] / sv)
        hx, hz = -nz / hl, nx / hl
        u = (p[0] * hx + p[2] * hz) / su
        v = p[1] / sv
        return (u, v)

    def add_beveled_box(
        self,
        cx: float,
        cy: float,
        cz: float,
        sx: float,
        sy: float,
        sz: float,
        bevel: float = 0.003,
        uv_axis: int = 0,
    ):
        """Axis-aligned box with clean 1-segment chamfered edges on all 12 edges."""
        hx, hy, hz = sx * 0.5, sy * 0.5, sz * 0.5
        b = min(bevel, hx * 0.45, hy * 0.45, hz * 0.45)
        if b < 1e-5:
            # Simple sharp box
            x0, x1 = cx - hx, cx + hx
            y0, y1 = cy - hy, cy + hy
            z0, z1 = cz - hz, cz + hz
            self.add_quad_flat((x0, y1, z0), (x0, y1, z1), (x1, y1, z1), (x1, y1, z0), (0, 1, 0), uv_axis)
            self.add_quad_flat((x0, y0, z0), (x1, y0, z0), (x1, y0, z1), (x0, y0, z1), (0, -1, 0), uv_axis)
            self.add_quad_flat((x0, y0, z1), (x1, y0, z1), (x1, y1, z1), (x0, y1, z1), (0, 0, 1), uv_axis)
            self.add_quad_flat((x1, y0, z0), (x0, y0, z0), (x0, y1, z0), (x1, y1, z0), (0, 0, -1), uv_axis)
            self.add_quad_flat((x1, y0, z1), (x1, y0, z0), (x1, y1, z0), (x1, y1, z1), (1, 0, 0), uv_axis)
            self.add_quad_flat((x0, y0, z0), (x0, y0, z1), (x0, y1, z1), (x0, y1, z0), (-1, 0, 0), uv_axis)
            return

        # 3-layer chamfered loft along Y: bottom cap, bottom bevel, sides, top bevel, top cap
        def ring(inset_xz: float, y: float):
            rx, rz = hx - inset_xz, hz - inset_xz
            c = max(b * 0.85, 0.0005)
            c = min(c, rx * 0.45, rz * 0.45)
            return [
                (cx - rx + c, y, cz + rz),
                (cx + rx - c, y, cz + rz),
                (cx + rx, y, cz + rz - c),
                (cx + rx, y, cz - rz + c),
                (cx + rx - c, y, cz - rz),
                (cx - rx + c, y, cz - rz),
                (cx - rx, y, cz - rz + c),
                (cx - rx, y, cz + rz - c),
            ]

        layers = [
            ring(b, cy - hy),
            ring(0.0, cy - hy + b),
            ring(0.0, cy + hy - b),
            ring(b, cy + hy),
        ]
        n_pts = len(layers[0])
        for li in range(len(layers) - 1):
            r0, r1 = layers[li], layers[li + 1]
            for i in range(n_pts):
                j = (i + 1) % n_pts
                p0, p1, p2, p3 = r0[i], r0[j], r1[j], r1[i]
                mid = (
                    (p0[0] + p1[0] + p2[0] + p3[0]) * 0.25 - cx,
                    (p0[1] + p1[1] + p2[1] + p3[1]) * 0.25 - cy,
                    (p0[2] + p1[2] + p2[2] + p3[2]) * 0.25 - cz,
                )
                self.add_quad_flat(p0, p1, p2, p3, mid, uv_axis)
        # Top & bottom caps (triangle fan from center)
        for cap_ring, ny in ((layers[0], -1.0), (layers[-1], 1.0)):
            y = cap_ring[0][1]
            center = (cx, y, cz)
            n = (0.0, ny, 0.0)
            uv_c = self._project_uv(center, n, uv_axis)
            for i in range(n_pts):
                j = (i + 1) % n_pts
                p0, p1 = cap_ring[i], cap_ring[j]
                self.add_tri(
                    center, p0, p1, n, n, n,
                    uv_c, self._project_uv(p0, n, uv_axis), self._project_uv(p1, n, uv_axis),
                )

    def add_turned(
        self,
        cx: float,
        cz: float,
        profile: list[tuple[float, float]],
        steps: int = 36,
        cap_bottom: bool = True,
        cap_top: bool = True,
    ):
        """Smooth axisymmetric lathe surface around vertical axis (cx, *, cz)."""
        su, sv = self.uv_scale
        # Compute smooth vertical tangent normals along profile
        prof_n: list[tuple[float, float]] = []
        m = len(profile)
        for k in range(m):
            k0 = max(0, k - 1)
            k1 = min(m - 1, k + 1)
            dy = profile[k1][0] - profile[k0][0]
            dr = profile[k1][1] - profile[k0][1]
            # Outward normal in (r, y) plane: (dy, -dr)
            nr, ny = dy, -dr
            ln = math.hypot(nr, ny)
            if ln < 1e-9:
                nr, ny = 1.0, 0.0
            else:
                nr, ny = nr / ln, ny / ln
            prof_n.append((nr, ny))

        arc_v = [0.0]
        for k in range(1, m):
            arc_v.append(arc_v[-1] + math.hypot(profile[k][0] - profile[k - 1][0], profile[k][1] - profile[k - 1][1]))
        r_ref = max(sum(r for _, r in profile) / m, 0.01)
        circ = math.tau * r_ref

        for k in range(m - 1):
            y0, r0 = profile[k]
            y1, r1 = profile[k + 1]
            nr0, ny0 = prof_n[k]
            nr1, ny1 = prof_n[k + 1]
            v0, v1 = arc_v[k] / sv, arc_v[k + 1] / sv
            for i in range(steps):
                a0 = math.tau * i / steps
                a1 = math.tau * (i + 1) / steps
                c0, s0 = math.cos(a0), math.sin(a0)
                c1, s1 = math.cos(a1), math.sin(a1)
                p0 = (cx + r0 * c0, y0, cz + r0 * s0)
                p1 = (cx + r0 * c1, y0, cz + r0 * s1)
                p2 = (cx + r1 * c1, y1, cz + r1 * s1)
                p3 = (cx + r1 * c0, y1, cz + r1 * s0)
                n0 = (nr0 * c0, ny0, nr0 * s0)
                n1 = (nr0 * c1, ny0, nr0 * s1)
                n2 = (nr1 * c1, ny1, nr1 * s1)
                n3 = (nr1 * c0, ny1, nr1 * s0)
                u0 = (i / steps) * circ / su
                u1 = ((i + 1) / steps) * circ / su
                self.add_quad_smooth(p0, p1, p2, p3, n0, n1, n2, n3, (u0, v0), (u1, v0), (u1, v1), (u0, v1))

        if cap_bottom and profile[0][1] > 1e-5:
            y, r = profile[0]
            center = (cx, y, cz)
            n = (0.0, -1.0, 0.0)
            for i in range(steps):
                a0 = math.tau * i / steps
                a1 = math.tau * (i + 1) / steps
                p0 = (cx + r * math.cos(a0), y, cz + r * math.sin(a0))
                p1 = (cx + r * math.cos(a1), y, cz + r * math.sin(a1))
                self.add_tri(center, p0, p1, n, n, n, (0.0, 0.0), (r * math.cos(a0) / su, r * math.sin(a0) / sv), (r * math.cos(a1) / su, r * math.sin(a1) / sv))

        if cap_top and profile[-1][1] > 1e-5:
            y, r = profile[-1]
            center = (cx, y, cz)
            n = (0.0, 1.0, 0.0)
            for i in range(steps):
                a0 = math.tau * i / steps
                a1 = math.tau * (i + 1) / steps
                p0 = (cx + r * math.cos(a0), y, cz + r * math.sin(a0))
                p1 = (cx + r * math.cos(a1), y, cz + r * math.sin(a1))
                self.add_tri(center, p1, p0, n, n, n, (0.0, 0.0), (r * math.cos(a1) / su, r * math.sin(a1) / sv), (r * math.cos(a0) / su, r * math.sin(a0) / sv))

    def add_tube(self, points: list[tuple[float, float, float]], radius: float, sides: int = 12):
        """Sweeps a smooth circular rod along a 3D polyline with capped ends."""
        pts = [np.array(p, dtype=np.float64) for p in points]
        for _ in range(2):
            rounded = [pts[0]]
            for a, b in zip(pts, pts[1:]):
                rounded.extend((a * 0.75 + b * 0.25, a * 0.25 + b * 0.75))
            rounded.append(pts[-1])
            pts = rounded
        n_pts = len(pts)
        if n_pts < 2:
            return
        # Build parallel-transport frame along polyline
        tangents = []
        for i in range(n_pts):
            if i == 0:
                t = pts[1] - pts[0]
            elif i == n_pts - 1:
                t = pts[-1] - pts[-2]
            else:
                t = pts[i + 1] - pts[i - 1]
            ln = float(np.linalg.norm(t))
            tangents.append(t / max(ln, 1e-9))

        ref = np.array([0.0, 1.0, 0.0]) if abs(tangents[0][1]) < 0.9 else np.array([1.0, 0.0, 0.0])
        u_vec = np.cross(tangents[0], ref)
        u_vec /= max(float(np.linalg.norm(u_vec)), 1e-9)
        v_vec = np.cross(tangents[0], u_vec)
        frames = [(u_vec, v_vec)]
        for i in range(1, n_pts):
            t_prev, t_cur = tangents[i - 1], tangents[i]
            axis = np.cross(t_prev, t_cur)
            sin_a = float(np.linalg.norm(axis))
            cos_a = float(np.clip(np.dot(t_prev, t_cur), -1.0, 1.0))
            if sin_a > 1e-6:
                axis /= sin_a
                angle = math.atan2(sin_a, cos_a)
                # Rodrigues rotation on u_vec
                u_vec = (
                    u_vec * math.cos(angle)
                    + np.cross(axis, u_vec) * math.sin(angle)
                    + axis * np.dot(axis, u_vec) * (1.0 - math.cos(angle))
                )
            u_vec -= t_cur * np.dot(u_vec, t_cur)
            u_vec /= max(float(np.linalg.norm(u_vec)), 1e-9)
            v_vec = np.cross(t_cur, u_vec)
            frames.append((u_vec, v_vec))

        su, sv = self.uv_scale
        arc = [0.0]
        for i in range(1, n_pts):
            arc.append(arc[-1] + float(np.linalg.norm(pts[i] - pts[i - 1])))
        circ = math.tau * radius

        for k in range(n_pts - 1):
            pA, pB = pts[k], pts[k + 1]
            uA, vA = frames[k]
            uB, vB = frames[k + 1]
            u0_t, u1_t = arc[k] / su, arc[k + 1] / su
            for i in range(sides):
                a0 = math.tau * i / sides
                a1 = math.tau * (i + 1) / sides
                c0, s0 = math.cos(a0), math.sin(a0)
                c1, s1 = math.cos(a1), math.sin(a1)
                n0 = uA * c0 + vA * s0
                n1 = uA * c1 + vA * s1
                n2 = uB * c1 + vB * s1
                n3 = uB * c0 + vB * s0
                q0 = tuple(pA + n0 * radius)
                q1 = tuple(pA + n1 * radius)
                q2 = tuple(pB + n2 * radius)
                q3 = tuple(pB + n3 * radius)
                v0_t = (i / sides) * circ / sv
                v1_t = ((i + 1) / sides) * circ / sv
                self.add_quad_smooth(
                    q0, q1, q2, q3,
                    tuple(n0), tuple(n1), tuple(n2), tuple(n3),
                    (u0_t, v0_t), (u0_t, v1_t), (u1_t, v1_t), (u1_t, v0_t),
                )
        # End caps
        for idx, sign in ((0, -1.0), (n_pts - 1, 1.0)):
            c = tuple(pts[idx])
            n = tuple(tangents[idx] * sign)
            uV, vV = frames[idx]
            for i in range(sides):
                a0 = math.tau * i / sides
                a1 = math.tau * (i + 1) / sides
                q0 = tuple(pts[idx] + (uV * math.cos(a0) + vV * math.sin(a0)) * radius)
                q1 = tuple(pts[idx] + (uV * math.cos(a1) + vV * math.sin(a1)) * radius)
                self.add_tri(c, q0, q1, n, n, n, (0.0, 0.0), (0.02, 0.0), (0.0, 0.02))


# ---------------------------------------------------------------------------
# Authentic JOY Q8 Diamond Leg (六棱体钻石结构腿)
# ---------------------------------------------------------------------------

def add_faceted_torus_bulb(
    bucket: MeshBucket,
    cx: float,
    cz: float,
    y0: float,
    y1: float,
    r_end: float,
    r_peak: float,
    facet_flatness: float = 0.085,
    angle_offset: float = 0.0,
):
    """Builds the signature Joy Q8 rounded torus bulb with 6 chamfered elliptical facets.

    Matches the close-up inset in joy147.com/newsinfo/106285.html:
    smooth rounded top/bottom shoulders transitioning into 6 distinct flat-faceted
    medallions around the widest equator.
    """
    n_rings = 20
    n_seg = 72  # twelve samples across each milled flat
    rings = []
    for k in range(n_rings + 1):
        t = k / n_rings  # 0..1
        y = y0 + (y1 - y0) * t
        # Smooth torus bulge: sin(pi * t)^0.72
        bulge = math.sin(math.pi * t) ** 0.72
        r_base = r_end + (r_peak - r_end) * bulge
        ring = []
        for i in range(n_seg):
            ang = angle_offset + math.tau * i / n_seg
            # Distance from nearest of 6 facet centers (multiples of 60 deg)
            sector = ((ang - angle_offset) % (math.tau / 6.0)) - (math.pi / 6.0)
            # Flat plane radius = r_flat / cos(sector), clamped smoothly to circular radius
            cos_s = max(math.cos(sector), 0.7)
            r_hex = r_peak * (1.0 - facet_flatness) / cos_s
            r = min(r_base, r_hex)
            ring.append((cx + r * math.cos(ang), y, cz + r * math.sin(ang)))
        rings.append(ring)

    # Compute smooth vertex normals for rounded torus parts, crisper across facet creases
    su, sv = bucket.uv_scale
    for k in range(n_rings):
        rA, rB = rings[k], rings[k + 1]
        v0 = (y0 + (y1 - y0) * (k / n_rings)) / sv
        v1 = (y0 + (y1 - y0) * ((k + 1) / n_rings)) / sv
        for i in range(n_seg):
            j = (i + 1) % n_seg
            p0, p1, p2, p3 = rA[i], rA[j], rB[j], rB[i]
            # Evaluate analytic/local normal from neighbors
            def vtx_n(rk: int, idx: int):
                p = rings[rk][idx]
                pL = rings[rk][(idx - 1) % n_seg]
                pR = rings[rk][(idx + 1) % n_seg]
                pD = rings[max(0, rk - 1)][idx]
                pU = rings[min(n_rings, rk + 1)][idx]
                tx = (pR[0] - pL[0], pR[1] - pL[1], pR[2] - pL[2])
                ty = (pU[0] - pD[0], pU[1] - pD[1], pU[2] - pD[2])
                nx = ty[1] * tx[2] - ty[2] * tx[1]
                ny = ty[2] * tx[0] - ty[0] * tx[2]
                nz = ty[0] * tx[1] - ty[1] * tx[0]
                ln = math.sqrt(nx * nx + ny * ny + nz * nz)
                if ln < 1e-10:
                    return (0.0, 1.0, 0.0)
                nx, ny, nz = nx / ln, ny / ln, nz / ln
                # Ensure outward radial orientation
                if nx * (p[0] - cx) + nz * (p[2] - cz) < 0.0:
                    nx, ny, nz = -nx, -ny, -nz
                return (nx, ny, nz)

            n0, n1, n2, n3 = vtx_n(k, i), vtx_n(k, j), vtx_n(k + 1, j), vtx_n(k + 1, i)
            u0 = (i / n_seg) * (math.tau * r_peak) / su
            u1 = ((i + 1) / n_seg) * (math.tau * r_peak) / su
            bucket.add_quad_smooth(p0, p1, p2, p3, n0, n1, n2, n3, (u0, v0), (u1, v0), (u1, v1), (u0, v1))


def add_hex_paneled_shaft(
    bucket: MeshBucket,
    cx: float,
    cz: float,
    y_bot: float,
    y_top: float,
    r_bot: float,
    r_top: float,
    angle_offset: float = 0.0,
):
    """Builds the tall tapered hexagonal Joy Q8 shaft with 3D recessed panel frames on all 6 faces.

    Each of the 6 flat hexagonal faces features:
    - Outer stile/rail perimeter frame with crisp chamfered corners
    - Beveled inner moulding stepping 5.5 mm inward
    - Recessed smooth central panel matching joy147.com/newsinfo/106285.html
    """
    sides = 6
    # Corner chamfer half-angle in radians (gives crisp beveled hex ribs between the 6 faces)
    chamfer_ang = math.radians(5.0)
    h = y_top - y_bot

    def hex_pt(y: float, r_scale: float, ang: float, inset_radial: float = 0.0):
        t = (y - y_bot) / h
        r = (r_bot + (r_top - r_bot) * t) * r_scale - inset_radial
        return (cx + r * math.cos(ang), y, cz + r * math.sin(ang))

    # Build top and bottom beveled transition crowns (short 12-gon collar bevels)
    crown_h = 0.016
    yb_in = y_bot + crown_h
    yt_in = y_top - crown_h

    for f in range(sides):
        a_center = angle_offset + f * (math.tau / sides)
        a_left = a_center - math.pi / sides + chamfer_ang
        a_right = a_center + math.pi / sides - chamfer_ang
        a_next_left = a_center + math.pi / sides + chamfer_ang

        # Outward unit normal of this flat hexagonal face
        fnx, fnz = math.cos(a_center), math.sin(a_center)
        # Tangent along face width (rightward when facing outward)
        ftx, ftz = -fnz, fnx

        # Helper to map (u_frac in [-1, 1], v_frac in [0, 1], depth_inward) onto the tapered face
        def face_pt(u_frac: float, v_frac: float, depth: float = 0.0):
            y = yb_in + (yt_in - yb_in) * v_frac
            t_full = (y - y_bot) / h
            r_corner = r_bot + (r_top - r_bot) * t_full
            # Apothem of hexagon = r_corner * cos(30 deg)
            # Using chamfered corner at angle (pi/6 - chamfer_ang):
            d_face = r_corner * math.cos(math.pi / sides - chamfer_ang)
            half_w = r_corner * math.sin(math.pi / sides - chamfer_ang)
            x = cx + (d_face - depth) * fnx + (u_frac * half_w) * ftx
            z = cz + (d_face - depth) * fnz + (u_frac * half_w) * ftz
            return (x, y, z)

        out_hint = (fnx, 0.0, fnz)

        # The long stopped panels have clipped corners and a bevel that catches
        # the room on all eight edges. Build both rings in the tapered face plane.
        def panel_ring(half_w, lo, hi, clip_u, clip_v, depth):
            corners = [(-half_w + clip_u, lo), (half_w - clip_u, lo),
                       (half_w, lo + clip_v), (half_w, hi - clip_v),
                       (half_w - clip_u, hi), (-half_w + clip_u, hi),
                       (-half_w, hi - clip_v), (-half_w, lo + clip_v)]
            return [face_pt(u, v, depth) for u, v in corners]

        surround = panel_ring(1.0, 0.0, 1.0, 0.20, 0.045, 0.0)
        for i, (u, v) in enumerate([(1, 0), (1, 1), (-1, 1), (-1, 0)]):
            a = 2 * i + 1
            bucket.add_flat_face((surround[a], face_pt(u, v), surround[(a+1) % 8]), out_hint)
        lip = panel_ring(0.79, 0.034, 0.971, 0.24, 0.065, 0.0)
        bevel = panel_ring(0.68, 0.055, 0.949, 0.22, 0.06, -0.0018)
        inset = panel_ring(0.50, 0.094, 0.900, 0.19, 0.052, 0.0056)
        for outer, inner in [(surround, lip), (lip, bevel), (bevel, inset)]:
            for i in range(8):
                j = (i + 1) % 8
                bucket.add_quad_flat(outer[i], outer[j], inner[j], inner[i], out_hint)
        bucket.add_flat_face(inset, out_hint)

        # Corner vertical chamfer bevel between face f and face f+1
        c_mid = a_center + math.pi / sides
        c_out = (math.cos(c_mid), 0.0, math.sin(c_mid))
        p0 = hex_pt(yb_in, 1.0, a_right)
        p1 = hex_pt(yb_in, 1.0, a_next_left)
        p2 = hex_pt(yt_in, 1.0, a_next_left)
        p3 = hex_pt(yt_in, 1.0, a_right)
        bucket.add_quad_flat(p0, p1, p2, p3, c_out)

        # Bottom chamfered crown slope (y_bot -> yb_in)
        b_scale = 0.87
        bucket.add_quad_flat(
            hex_pt(y_bot, b_scale, a_left), hex_pt(y_bot, b_scale, a_right),
            hex_pt(yb_in, 1.0, a_right), hex_pt(yb_in, 1.0, a_left),
            (fnx, -0.6, fnz),
        )
        bucket.add_quad_flat(
            hex_pt(y_bot, b_scale, a_right), hex_pt(y_bot, b_scale, a_next_left),
            hex_pt(yb_in, 1.0, a_next_left), hex_pt(yb_in, 1.0, a_right),
            (c_out[0], -0.6, c_out[2]),
        )

        # Top chamfered crown slope (yt_in -> y_top)
        t_scale = 0.86
        bucket.add_quad_flat(
            hex_pt(yt_in, 1.0, a_left), hex_pt(yt_in, 1.0, a_right),
            hex_pt(y_top, t_scale, a_right), hex_pt(y_top, t_scale, a_left),
            (fnx, 0.6, fnz),
        )
        bucket.add_quad_flat(
            hex_pt(yt_in, 1.0, a_right), hex_pt(yt_in, 1.0, a_next_left),
            hex_pt(y_top, t_scale, a_next_left), hex_pt(y_top, t_scale, a_right),
            (c_out[0], 0.6, c_out[2]),
        )


def build_diamond_leg(
    gold: MeshBucket,
    trim_gold: MeshBucket,
    rubber: MeshBucket,
    cx: float,
    cz: float,
):
    """Builds one complete JOY Q8 Golden Diamond Leg from Y=0.000 to Y=0.568."""
    # 1. Floor isolation rubber pad (Y = 0.000 .. 0.012)
    rubber.add_turned(
        cx, cz,
        [(0.000, 0.055), (0.004, 0.060), (0.011, 0.060), (0.013, 0.056)],
        steps=28,
    )

    # 2. Lower gold foot plinth & stepped ankle ring (Y = 0.012 .. 0.048)
    gold.add_turned(
        cx, cz,
        [
            (0.012, 0.058),
            (0.016, 0.065),
            (0.036, 0.066),
            (0.044, 0.062),
            (0.049, 0.068),
        ],
        steps=32,
    )

    # 3. Lower faceted diamond-torus bulb (Y = 0.048 .. 0.114)
    add_faceted_torus_bulb(
        gold, cx, cz,
        y0=0.048, y1=0.114,
        r_end=0.066, r_peak=0.088,
        facet_flatness=0.085,
        angle_offset=math.pi / 6.0,
    )

    # 4. Lower turned neck & subtle highlight fillet (Y = 0.113 .. 0.146)
    gold.add_turned(
        cx, cz,
        [
            (0.113, 0.068),
            (0.122, 0.061),
            (0.132, 0.061),
            (0.146, 0.067),
        ],
        steps=32,
    )
    trim_gold.add_turned(
        cx, cz,
        [(0.125, 0.062), (0.128, 0.0645), (0.131, 0.062)],
        steps=32,
        cap_bottom=False, cap_top=False,
    )

    # 5. Tall tapered 6-sided fluted diamond shaft with recessed panels (Y = 0.144 .. 0.422)
    add_hex_paneled_shaft(
        gold, cx, cz,
        y_bot=0.144, y_top=0.422,
        r_bot=0.074, r_top=0.094,
        angle_offset=math.pi / 6.0,
    )

    # 6. Upper turned neck groove & accent ring (Y = 0.420 .. 0.452)
    gold.add_turned(
        cx, cz,
        [
            (0.420, 0.081),
            (0.430, 0.069),
            (0.440, 0.069),
            (0.452, 0.076),
        ],
        steps=32,
    )
    trim_gold.add_turned(
        cx, cz,
        [(0.433, 0.070), (0.436, 0.0728), (0.439, 0.070)],
        steps=32,
        cap_bottom=False, cap_top=False,
    )

    # 7. Upper bold faceted diamond-torus bulb (Y = 0.450 .. 0.530)
    add_faceted_torus_bulb(
        gold, cx, cz,
        y0=0.450, y1=0.530,
        r_end=0.074, r_peak=0.102,
        facet_flatness=0.088,
        angle_offset=math.pi / 6.0,
    )

    # 8. Upper cylindrical capital collar meeting the leg pilaster (Y = 0.528 .. 0.568)
    gold.add_turned(
        cx, cz,
        [
            (0.528, 0.076),
            (0.542, 0.073),
            (0.558, 0.078),
            (0.568, 0.084),
        ],
        steps=32,
    )


# ---------------------------------------------------------------------------
# Complete JOY Q8 Cabinet Assembly
# ---------------------------------------------------------------------------

def build_q8_cabinet() -> dict[str, MeshBucket]:
    buckets = {
        "gold": MeshBucket(uv_scale=(0.20, 0.20)),
        "trim_gold": MeshBucket(uv_scale=(0.20, 0.20)),
        "bronze": MeshBucket(uv_scale=(0.18, 0.18)),
        "mahogany": MeshBucket(uv_scale=(0.52, 0.24)),
        "graphite": MeshBucket(uv_scale=(0.20, 0.20)),
        "rubber": MeshBucket(uv_scale=(0.12, 0.12)),
        "plate": MeshBucket(),
    }

    gold = buckets["gold"]
    trim = buckets["trim_gold"]
    bronze = buckets["bronze"]
    wood = buckets["mahogany"]
    graphite = buckets["graphite"]
    rubber = buckets["rubber"]

    # 1. Structural Graphite Slate-Support Chassis (hidden cleanly beneath the aprons)
    graphite.add_beveled_box(0.0, 0.686, 0.0, 2.380, 0.182, 1.120, bevel=0.008)
    # Stop the cross members short of the six D-shaped drop pockets. The
    # shelf reaches farther inboard at the diagonally cut corner openings.
    for x in (-1.16, 0.0, 1.16):
        span = 1.240 if x == 0 else 1.140
        graphite.add_beveled_box(x, 0.680, 0.0, 0.145, 0.165, span, bevel=0.004)
    for z in (-0.42, 0.42):
        graphite.add_beveled_box(0.0, 0.682, z, 2.600, 0.155, 0.090, bevel=0.004)
    # Recessed lower dark shadow skirt
    graphite.add_beveled_box(0.0, 0.585, 0.0, 2.400, 0.026, 1.140, bevel=0.004)

    # The wooden rail overhangs the champagne insert by 3 mm. Its outer
    # dimensions at the crown are 2.820 x 1.540 m (the playable bed is separate).
    def rail_box(bucket, along_x, start, end, side, outer, depth, low, high, bevel):
        cross = side * (outer - depth * 0.5)
        mid = (start + end) * 0.5
        cx, cz = (mid, cross) if along_x else (cross, mid)
        sx, sz = (end - start, depth) if along_x else (depth, end - start)
        bucket.add_beveled_box(cx, (low + high) * 0.5, cz, sx, high - low, sz,
                               bevel=bevel, uv_axis=0 if along_x else 1)

    def insert(along_x, start, end, side):
        out = 0.767 if along_x else 1.407
        for bucket, depth, setback, low, high, bevel in [
            (graphite, 0.034, 0.003, 0.789, 0.797, 0.0012),
            (trim,     0.038, 0.000, 0.737, 0.791, 0.0025),
            (bronze,   0.039, 0.002, 0.732, 0.737, 0.0010),
            (wood,     0.038, 0.003, 0.725, 0.732, 0.0018),
        ]:
            rail_box(bucket, along_x, start, end, side, out-setback, depth, low, high, bevel)

    def apron(along_x, start, end, side):
        # The lower moulding sweeps up between the leg blocks. The veneer is a
        # continuous sloping panel seated behind the insert and the gold edge.
        out = 0.756 if along_x else 1.396
        facing = (0, 0, side) if along_x else (side, 0, 0)
        uv_axis = 0 if along_x else 1
        def point(t, elevation, setback):
            station = start + t * (end - start)
            cross = side * (out - setback)
            return (station, elevation, cross) if along_x else (cross, elevation, station)
        def section(t):
            ramp = min(t, 1-t) / 0.10
            k = min(ramp, 1.0)
            bottom = 0.574 + 0.034 * k*k*(3-2*k)
            return [point(t, 0.728, 0.032), point(t, 0.728, 0.0),
                    point(t, bottom+0.030, 0.005), point(t, bottom+0.028, 0.0025),
                    point(t, bottom+0.026, 0.0010), point(t, bottom+0.003, 0.0010),
                    point(t, bottom, 0.0040), point(t, bottom, 0.032)]
        sections = [section(t) for t in [0, .018, .040, .065, .085, .10, .90, .915, .935, .960, .982, 1]]
        for a, b in zip(sections, sections[1:]):
            for i, material in enumerate([wood, wood, bronze, trim, trim, trim, graphite]):
                normal = (0, 1, 0) if i == 0 else (0, -1, 0) if i == 6 else facing
                material.add_quad_flat(a[i], b[i], b[i+1], a[i+1], normal, uv_axis)
            wood.add_quad_flat(a[-1], b[-1], b[0], a[0], tuple(-v for v in facing), uv_axis)

    for side in (-1, 1):
        for start, end in [(-1.246, -0.044), (0.044, 1.246)]:
            insert(True, start, end, side)
        insert(False, -0.611, 0.611, side)
        for start, end in [(-1.138, -0.136), (0.136, 1.138)]:
            apron(True, start, end, side)
        apron(False, -0.508, 0.508, side)

        # Veneered leg blocks flank the bag; their narrow metal stiles sit
        # flush with the panel face, leaving room for the hanging net and cage.
        for along_x, ranges in [(True, [(-1.265, -1.136), (-.138, -.075),
                                        (.075, .138), (1.136, 1.265)]),
                                (False, [(-.621, -.506), (.506, .621)])]:
            out = .760 if along_x else 1.400
            for start, end in ranges:
                rail_box(wood, along_x, start, end, side, out, .078, .555, .730, .003)
                for edge in [start, end-.006]:
                    rail_box(trim, along_x, edge, edge+.006, side, out+.001, .018, .556, .727, .001)
                rail_box(trim, along_x, start, end, side, out+.001, .078, .551, .562, .002)
        for x in [-1.16, 0.0, 1.16]:
            z = side * (.585 if x == 0 else .560)
            # Offset the head of each leg into the chassis. The shoe remains
            # centred on the leg below the bottom of the pocket liner.
            if x == 0:
                wood.add_beveled_box(x, .634, side * .550, .205, .164, .135, bevel=.006)
            else:
                wood.add_beveled_box(x / abs(x) * 1.133, .634, z, .150, .164, .154, bevel=.006)
            trim.add_beveled_box(x, .557, z, .192, .014, .169, bevel=.003)
        # Silk-screened enamel nameplate, normal points out of each end rail.
        rail_box(bronze, False, -.055, .055, side, 1.408, .003, .750, .779, .0012)
        x = side * 1.4083
        n = (side, 0, 0)
        z = side * .053
        buckets["plate"].add_quad_smooth((x,.751,z), (x,.751,-z), (x,.778,-z), (x,.778,z),
                                         n,n,n,n, (0,1),(1,1),(1,0),(0,0))

    # 5. Six Authentic Joy Q8 Diamond Gold Legs (4 corners + 2 middle legs)
    leg_positions = [
        (-1.160, -0.560),
        (0.000, -0.585),
        (1.160, -0.560),
        (-1.160, 0.560),
        (0.000, 0.585),
        (1.160, 0.560),
    ]
    for lx, lz in leg_positions:
        build_diamond_leg(gold, trim, rubber, lx, lz)

    # 6. Authentic Brass Ball-Return Tracks ("滑道") & Rest-Cue Hooks ("大铜钩" / "小铜钩")
    # 6A. Twin curved brass ball-return guide rails under each corner pocket sweeping toward the long side
    for sx in (-1.0, 1.0):
        for sz in (-1.0, 1.0):
            for y_off, z_off in ((0.0, 0.0), (0.014, 0.016)):
                pts = [
                    (sx * 1.345, 0.606 + y_off, sz * (0.640 + z_off)),
                    (sx * 1.358, 0.584 + y_off, sz * (0.693 + z_off)),
                    (sx * 1.315, 0.574 + y_off, sz * (0.756 + z_off)),
                    (sx * 1.210, 0.578 + y_off, sz * (0.772 + z_off)),
                    (sx * 1.055, 0.585 + y_off, sz * (0.768 + z_off)),
                    (sx * 1.015, 0.596 + y_off, sz * (0.754 + z_off)),
                ]
                bronze.add_tube(pts, radius=0.0042, sides=10)
            # Vertical brass hanger strap & mounting nut ("滑道螺母")
            bronze.add_tube(
                [
                    (sx * 1.020, 0.586, sz * 0.763),
                    (sx * 1.020, 0.688, sz * 0.760),
                    (sx * 1.020, 0.700, sz * 0.752),
                ],
                radius=0.0038,
                sides=8,
            )
            trim.add_turned(sx * 1.020, sz * 0.762, [(0.692, 0.008), (0.706, 0.008)], steps=10)

    # 6B. Twin curved brass ball-return guide rails under each middle pocket sweeping toward -X
    for sz in (-1.0, 1.0):
        for y_off, z_off in ((0.0, 0.0), (0.014, 0.015)):
            pts = [
                (0.055, 0.602 + y_off, sz * (0.720 + z_off)),
                (0.000, 0.576 + y_off, sz * (0.758 + z_off)),
                (-0.115, 0.576 + y_off, sz * (0.770 + z_off)),
                (-0.245, 0.584 + y_off, sz * (0.768 + z_off)),
                (-0.285, 0.595 + y_off, sz * (0.754 + z_off)),
            ]
            bronze.add_tube(pts, radius=0.0042, sides=10)
        bronze.add_tube(
            [
                (-0.280, 0.586, sz * 0.763),
                (-0.280, 0.688, sz * 0.760),
                (-0.280, 0.700, sz * 0.752),
            ],
            radius=0.0038,
            sides=8,
        )

    # 6C. Curved brass rest-cue hooks ("大铜钩" on long aprons, "小铜钩" on end aprons)
    for sz in (-1.0, 1.0):
        for hx in (-0.64, 0.64):
            hook_pts = [
                (hx, 0.622, sz * 0.748),
                (hx, 0.562, sz * 0.764),
                (hx, 0.530, sz * 0.772),
                (hx, 0.514, sz * 0.784),
                (hx, 0.518, sz * 0.800),
                (hx, 0.536, sz * 0.808),
            ]
            bronze.add_tube(hook_pts, radius=0.0042, sides=10)
    for sx in (-1.0, 1.0):
        hook_pts = [
            (sx * 1.392, 0.622, 0.0),
            (sx * 1.406, 0.566, 0.0),
            (sx * 1.410, 0.540, 0.0),
            (sx * 1.422, 0.526, 0.0),
            (sx * 1.436, 0.530, 0.0),
            (sx * 1.442, 0.546, 0.0),
        ]
        bronze.add_tube(hook_pts, radius=0.0038, sides=10)

    return buckets


# ---------------------------------------------------------------------------
# Tangent generation & glTF 2.0 binary (.glb) packager
# ---------------------------------------------------------------------------

def compute_tangents(pos: np.ndarray, nrm: np.ndarray, uv: np.ndarray) -> np.ndarray:
    """Compute per-triangle orthogonal tangent vectors (vec4 with handedness w)."""
    n_verts = len(pos)
    tangents = np.zeros((n_verts, 4), dtype=np.float32)
    p0 = pos[0::3]
    p1 = pos[1::3]
    p2 = pos[2::3]
    u0 = uv[0::3]
    u1 = uv[1::3]
    u2 = uv[2::3]

    e1 = p1 - p0
    e2 = p2 - p0
    du1 = u1[:, 0] - u0[:, 0]
    dv1 = u1[:, 1] - u0[:, 1]
    du2 = u2[:, 0] - u0[:, 0]
    dv2 = u2[:, 1] - u0[:, 1]

    det = du1 * dv2 - du2 * dv1
    safe = np.where(np.abs(det) > 1e-10, det, 1.0)
    inv_det = np.where(np.abs(det) > 1e-10, 1.0 / safe, 0.0)[:, None]

    t_tri = (e1 * dv2[:, None] - e2 * dv1[:, None]) * inv_det
    b_tri = (e2 * du1[:, None] - e1 * du2[:, None]) * inv_det

    t_rep = np.repeat(t_tri, 3, axis=0)
    b_rep = np.repeat(b_tri, 3, axis=0)

    # Gram-Schmidt orthogonalize against vertex normal
    ndott = np.sum(nrm * t_rep, axis=1, keepdims=True)
    t_ortho = t_rep - nrm * ndott
    t_len = np.linalg.norm(t_ortho, axis=1, keepdims=True)

    # Fallback tangent when UVs are degenerate
    alt = np.where(np.abs(nrm[:, 1:2]) < 0.9, np.array([[0.0, 1.0, 0.0]], dtype=np.float32), np.array([[1.0, 0.0, 0.0]], dtype=np.float32))
    fb = np.cross(nrm, alt)
    fb /= np.maximum(np.linalg.norm(fb, axis=1, keepdims=True), 1e-6)
    t_final = np.where(t_len > 1e-6, t_ortho / np.maximum(t_len, 1e-6), fb)

    w = np.where(np.sum(np.cross(nrm, t_final) * b_rep, axis=1) < 0.0, -1.0, 1.0).astype(np.float32)
    tangents[:, :3] = t_final
    tangents[:, 3] = w
    return tangents


def write_glb(path: Path, buckets: dict[str, MeshBucket], textures: dict[str, dict[str, bytes]]) -> None:
    bin_blob = bytearray()
    buffer_views = []
    accessors = []
    images = []
    textures_json = []
    materials = []
    meshes = []
    nodes = []

    def append_bytes(data: bytes, target: int | None = None) -> int:
        while len(bin_blob) % 4 != 0:
            bin_blob.append(0)
        offset = len(bin_blob)
        bin_blob.extend(data)
        bv = {"buffer": 0, "byteOffset": offset, "byteLength": len(data)}
        if target is not None:
            bv["target"] = target
        idx = len(buffer_views)
        buffer_views.append(bv)
        return idx

    def add_image_tex(png_bytes: bytes) -> int:
        bv_idx = append_bytes(png_bytes)
        img_idx = len(images)
        images.append({"bufferView": bv_idx, "mimeType": "image/png"})
        tex_idx = len(textures_json)
        textures_json.append({"sampler": 0, "source": img_idx})
        return tex_idx

    mat_defs = [
        ("gold", "Champagne gold satin lacquer", 0.32, 0.23),
        ("trim_gold", "Burnished gold edge", 0.18, 0.24),
        ("bronze", "Antique bronze reveal", 0.0, 0.30),
        ("mahogany", "Dark mahogany satin veneer", 0.42, 0.24),
        ("graphite", "Graphite underframe", 0.0, 0.62),
        ("rubber", "Leveller isolation rubber", 0.0, 0.84),
        ("plate", "Enamel maker plate", 0.24, 0.27),
    ]

    extensions = set()
    for key, display_name, cc_factor, cc_rough in mat_defs:
        bucket = buckets[key]
        if not bucket.pos:
            continue

        tex_set = textures[key]
        col_tex = add_image_tex(tex_set["color"])
        pbr = {"baseColorTexture": {"index": col_tex},
               "metallicFactor": 0.0 if key in ("mahogany", "rubber", "plate") else 1.0,
               "roughnessFactor": 1.0 if "orm" in tex_set else 0.42}
        mat_obj = {"name": display_name, "pbrMetallicRoughness": pbr}
        if "orm" in tex_set:
            orm_tex = add_image_tex(tex_set["orm"])
            pbr["metallicRoughnessTexture"] = {"index": orm_tex}
            mat_obj["occlusionTexture"] = {"index": orm_tex}
            mat_obj["normalTexture"] = {"index": add_image_tex(tex_set["normal"])}
        layers = {}
        if cc_factor > 0.0:
            layers["KHR_materials_clearcoat"] = {
                "clearcoatFactor": cc_factor, "clearcoatRoughnessFactor": cc_rough}
        if key in ("trim_gold", "bronze"):
            layers["KHR_materials_anisotropy"] = {"anisotropyStrength": 0.38}
        if layers:
            mat_obj["extensions"] = layers
            extensions.update(layers)
        mat_idx = len(materials)
        materials.append(mat_obj)

        pos = np.asarray(bucket.pos, dtype=np.float32)
        nrm = np.asarray(bucket.nrm, dtype=np.float32)
        nrm /= np.maximum(np.linalg.norm(nrm, axis=1, keepdims=True), 1e-6)
        uv = np.asarray(bucket.uv, dtype=np.float32)
        tan = compute_tangents(pos, nrm, uv)

        vertices = np.column_stack((pos, nrm, uv, tan))
        _, unique, indices = np.unique(vertices, axis=0, return_index=True, return_inverse=True)
        pos, nrm, uv, tan = (attribute[unique] for attribute in (pos, nrm, uv, tan))

        def add_accessor(arr: np.ndarray, acc_type: str, include_bounds: bool = False) -> int:
            bv_idx = append_bytes(arr.tobytes(), target=34962)
            acc = {
                "bufferView": bv_idx,
                "componentType": 5126,  # FLOAT
                "count": len(arr),
                "type": acc_type,
            }
            if include_bounds:
                acc["min"] = [float(v) for v in arr.min(axis=0)]
                acc["max"] = [float(v) for v in arr.max(axis=0)]
            idx = len(accessors)
            accessors.append(acc)
            return idx

        pos_acc = add_accessor(pos, "VEC3", include_bounds=True)
        nrm_acc = add_accessor(nrm, "VEC3")
        uv_acc = add_accessor(uv, "VEC2")
        tan_acc = add_accessor(tan, "VEC4")

        index_data = indices.astype("<u4" if len(pos) > 65535 else "<u2")
        index_view = append_bytes(index_data.tobytes(), target=34963)
        index_acc = len(accessors)
        accessors.append({"bufferView": index_view, "componentType": 5125 if index_data.itemsize == 4 else 5123,
                          "count": index_data.size, "type": "SCALAR"})
        mesh_idx = len(meshes)
        meshes.append({
            "name": display_name,
            "primitives": [{
                "attributes": {
                    "POSITION": pos_acc,
                    "NORMAL": nrm_acc,
                    "TEXCOORD_0": uv_acc,
                    "TANGENT": tan_acc,
                },
                "indices": index_acc,
                "material": mat_idx,
                "mode": 4,
            }],
        })
        nodes.append({"name": display_name, "mesh": mesh_idx})

    while len(bin_blob) % 4 != 0:
        bin_blob.append(0)

    gltf = {
        "asset": {"version": "2.0", "generator": "art/build_q8_glb.py (JOY Q8 Golden Leg)"},
        "scene": 0,
        "scenes": [{"name": "q8-cabinet", "nodes": list(range(len(nodes)))}],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "textures": textures_json,
        "images": images,
        "samplers": [{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}],
        "accessors": accessors,
        "bufferViews": buffer_views,
        "buffers": [{"byteLength": len(bin_blob)}],
    }
    gltf["extensionsUsed"] = sorted(extensions)

    json_bytes = json.dumps(gltf, separators=(",", ":")).encode("utf-8")
    while len(json_bytes) % 4 != 0:
        json_bytes += b" "

    total_len = 12 + 8 + len(json_bytes) + 8 + len(bin_blob)
    header = struct.pack("<4sII", b"glTF", 2, total_len)
    json_chunk = struct.pack("<I4s", len(json_bytes), b"JSON") + json_bytes
    bin_chunk = struct.pack("<I4s", len(bin_blob), b"BIN\x00") + bytes(bin_blob)
    write_asset(path, header + json_chunk + bin_chunk)

    total_tris = sum(len(b.pos) // 3 for b in buckets.values())
    print(f"Wrote {path} ({total_len / 1024:.1f} KB, {total_tris:,} triangles, {len(materials)} materials)")


def main() -> None:
    textures = generate_textures()
    buckets = build_q8_cabinet()
    write_glb(OUTPUT_GLB, buckets, textures)


if __name__ == "__main__":
    main()
