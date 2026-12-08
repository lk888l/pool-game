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
from pathlib import Path

import numpy as np
from PIL import Image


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


def encode_png(rgb: np.ndarray, path: Path | None = None) -> bytes:
    arr = np.clip(np.rint(rgb), 0, 255).astype(np.uint8)
    img = Image.fromarray(arr, mode="RGB")
    buf = io.BytesIO()
    img.save(buf, format="PNG", optimize=True)
    data = buf.getvalue()
    if path is not None:
        path.write_bytes(data)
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
        np.array([228.0, 174.0, 114.0])
        + (0.65 * fine + 0.35 * mid)[:, :, None] * np.array([2.2, 1.8, 1.2])
        + micro[:, :, None] * np.array([0.8, 0.65, 0.45])
    )
    ao_gold = np.clip(0.992 + 0.008 * np.clip(h_gold, -1.4, 1.0), 0.97, 1.0)
    rough_gold = np.clip(0.275 - 0.012 * fine - 0.008 * mid + 0.006 * micro, 0.24, 0.32)
    metal_gold = np.clip(0.87 + 0.010 * fine, 0.84, 0.90)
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
        np.array([238.0, 192.0, 136.0])
        + fine[:, :, None] * np.array([1.8, 1.5, 1.1])
        + sheen[:, :, None] * np.array([1.2, 1.0, 0.7])
    )
    ao_trim = np.clip(0.994 + 0.006 * np.clip(h_trim, -1.2, 1.0), 0.97, 1.0)
    rough_trim = np.clip(0.235 - 0.010 * fine + 0.006 * sheen, 0.20, 0.27)
    metal_trim = np.clip(0.89 + 0.008 * fine, 0.86, 0.92)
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
        np.array([154.0, 102.0, 62.0])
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
        np.array([68.0, 22.0, 20.0])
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
        uvs = [self._project_uv(p, n, uv_axis) for p in (p0, p1, p2, p3)]
        self.add_tri(p0, p1, p2, n, n, n, uvs[0], uvs[1], uvs[2])
        self.add_tri(p0, p2, p3, n, n, n, uvs[0], uvs[2], uvs[3])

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
    n_rings = 14
    n_seg = 48  # divisible by 6 (8 segments per facet)
    rings = []
    for k in range(n_rings + 1):
        t = k / n_rings  # 0..1
        y = y0 + (y1 - y0) * t
        # Smooth torus bulge: sin(pi * t)^0.72
        bulge = math.sin(math.pi * t) ** 0.72
        r_base = r_end + (r_peak - r_end) * bulge
        # Facet flattening strongest at equator (t = 0.5)
        eq = math.sin(math.pi * t) ** 2.4
        ring = []
        for i in range(n_seg):
            ang = angle_offset + math.tau * i / n_seg
            # Distance from nearest of 6 facet centers (multiples of 60 deg)
            sector = ((ang - angle_offset) % (math.tau / 6.0)) - (math.pi / 6.0)
            # Flat plane radius = r_flat / cos(sector), clamped smoothly to circular radius
            cos_s = max(math.cos(sector), 0.7)
            r_hex = r_base * (1.0 - facet_flatness * eq) / cos_s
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

        # Outer rectangle of the flat face: u in [-1, 1], v in [0, 1]
        # Panel frame outer lip: u in [-0.66, 0.66], v in [0.085, 0.915]
        # Panel inner bevel floor: u in [-0.52, 0.52], v in [0.135, 0.865], depth = 0.0055
        uO, vO0, vO1 = 1.0, 0.0, 1.0
        uF, vF0, vF1 = 0.66, 0.085, 0.915
        uI, vI0, vI1 = 0.52, 0.135, 0.865
        depth = 0.0055

        # 4 outer border strips (bottom, top, left, right)
        bucket.add_quad_flat(face_pt(-uO, vO0), face_pt(uO, vO0), face_pt(uF, vF0), face_pt(-uF, vF0), out_hint)
        bucket.add_quad_flat(face_pt(-uF, vF1), face_pt(uF, vF1), face_pt(uO, vO1), face_pt(-uO, vO1), out_hint)
        bucket.add_quad_flat(face_pt(-uO, vO0), face_pt(-uF, vF0), face_pt(-uF, vF1), face_pt(-uO, vO1), out_hint)
        bucket.add_quad_flat(face_pt(uF, vF0), face_pt(uO, vO0), face_pt(uO, vO1), face_pt(uF, vF1), out_hint)

        # 4 beveled recession slopes stepping into the recessed panel
        bucket.add_quad_flat(face_pt(-uF, vF0, 0.0), face_pt(uF, vF0, 0.0), face_pt(uI, vI0, depth), face_pt(-uI, vI0, depth), (fnx, 0.6, fnz))
        bucket.add_quad_flat(face_pt(-uI, vI1, depth), face_pt(uI, vI1, depth), face_pt(uF, vF1, 0.0), face_pt(-uF, vF1, 0.0), (fnx, -0.6, fnz))
        bucket.add_quad_flat(face_pt(-uF, vF0, 0.0), face_pt(-uI, vI0, depth), face_pt(-uI, vI1, depth), face_pt(-uF, vF1, 0.0), (fnx + 0.5 * ftx, 0.0, fnz + 0.5 * ftz))
        bucket.add_quad_flat(face_pt(uI, vI0, depth), face_pt(uF, vF0, 0.0), face_pt(uF, vF1, 0.0), face_pt(uI, vI1, depth), (fnx - 0.5 * ftx, 0.0, fnz - 0.5 * ftz))

        # Recessed flat inner panel (with subtle central ridge highlight)
        bucket.add_quad_flat(face_pt(-uI, vI0, depth), face_pt(uI, vI0, depth), face_pt(uI, vI1, depth), face_pt(-uI, vI1, depth), out_hint)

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
    }

    gold = buckets["gold"]
    trim = buckets["trim_gold"]
    bronze = buckets["bronze"]
    wood = buckets["mahogany"]
    graphite = buckets["graphite"]
    rubber = buckets["rubber"]

    # 1. Structural Graphite Slate-Support Chassis (hidden cleanly beneath the aprons)
    graphite.add_beveled_box(0.0, 0.686, 0.0, 2.380, 0.182, 1.120, bevel=0.008)
    for x in (-1.16, 0.0, 1.16):
        graphite.add_beveled_box(x, 0.680, 0.0, 0.145, 0.165, 1.320, bevel=0.004)
    for z in (-0.42, 0.42):
        graphite.add_beveled_box(0.0, 0.682, z, 2.600, 0.155, 0.090, bevel=0.004)
    # Recessed lower dark shadow skirt
    graphite.add_beveled_box(0.0, 0.585, 0.0, 2.400, 0.026, 1.140, bevel=0.004)

    # 2. Wide Upper Champagne-Gold Side Rail Band ("插条") directly under wood rails (Y = 0.736 .. 0.786)
    # Matches the unmistakable wide champagne-gold side band of the Joy Q8!
    def build_upper_gold_band(along_x: bool, start: float, end: float, sign: float):
        axis = 0 if along_x else 1
        outer = (0.788 if along_x else 1.423) * sign
        length = end - start
        mid = 0.5 * (start + end)

        def strip(y0: float, y1: float, inset: float, depth: float, shorten: float, bucket: MeshBucket, bev: float):
            cross = outer - sign * (inset + depth * 0.5)
            cx, cz = (mid, cross) if along_x else (cross, mid)
            along = length - shorten
            sx, sz = (along, depth) if along_x else (depth, along)
            bucket.add_beveled_box(cx, 0.5 * (y0 + y1), cz, sx, y1 - y0, sz, bevel=bev, uv_axis=axis)

        # Crisp dark shadow reveal right under the mahogany top rail
        strip(0.781, 0.787, 0.003, 0.044, 0.004, graphite, 0.001)
        # Main prominent champagne-gold side trim band ("插条") matching Joy Q8 proportions
        strip(0.736, 0.782, -0.002, 0.052, 0.000, trim, 0.0028)
        # Crisp recessed lower gold lip & shadow groove above the mahogany apron
        strip(0.730, 0.738, 0.003, 0.048, 0.006, gold, 0.0018)
        strip(0.725, 0.732, 0.008, 0.044, 0.010, bronze, 0.0012)

    for s in (-1.0, 1.0):
        build_upper_gold_band(True, -1.312, -0.078, s)
        build_upper_gold_band(True, 0.078, 1.312, s)
        build_upper_gold_band(False, -0.676, 0.676, s)

    # 3. Main Deep-Mahogany Apron Panels ("大板" & "小板") + Lower Champagne-Gold Valance
    def build_apron_panel(along_x: bool, start: float, end: float, sign: float):
        axis = 0 if along_x else 1
        outer = (0.774 if along_x else 1.409) * sign
        length = end - start
        mid = 0.5 * (start + end)

        def part(y0: float, y1: float, out_bump: float, depth: float, shorten: float, bucket: MeshBucket, bev: float):
            cross = outer + sign * (out_bump - depth * 0.5)
            cx, cz = (mid, cross) if along_x else (cross, mid)
            along = length - shorten
            sx, sz = (along, depth) if along_x else (depth, along)
            bucket.add_beveled_box(cx, 0.5 * (y0 + y1), cz, sx, y1 - y0, sz, bevel=bev, uv_axis=axis)

        # Clean, smooth, deep dark mahogany main apron face (Y = 0.606 .. 0.736)
        part(0.606, 0.736, 0.000, 0.048, 0.000, wood, 0.003)
        # Thin dark bronze pinstripe reveal above lower valance
        part(0.604, 0.609, 0.002, 0.046, 0.004, bronze, 0.001)
        # Prominent stepped champagne-gold lower apron skirt / valance (Y = 0.576 .. 0.605)
        part(0.578, 0.605, 0.005, 0.052, 0.000, trim, 0.003)
        part(0.572, 0.580, 0.001, 0.046, 0.006, gold, 0.002)

    for s in (-1.0, 1.0):
        # Long side aprons ("大板") between corner pilasters and middle pilaster
        build_apron_panel(True, -1.135, -0.140, s)
        build_apron_panel(True, 0.140, 1.135, s)
        # End aprons ("小板") between corner pilasters
        build_apron_panel(False, -0.515, 0.515, s)

    # 4. 6 Vertical Leg Pilaster Blocks ("扣板" at 4 corners & "小扣板" at 2 middle pockets)
    # Directly above each of the 6 gold legs, cleanly framed with champagne-gold borders!
    # 4A. Middle Pocket Pilasters ("小扣板") at X = 0.0, Z = +/-0.585
    for sz in (-1.0, 1.0):
        # Recessed structural block behind the middle drop net (sits right on top of the middle leg)
        wood.add_beveled_box(0.0, 0.660, sz * 0.595, 0.285, 0.190, 0.145, bevel=0.004, uv_axis=0)
        # Lower gold leg-seat collar directly above the middle leg capital
        trim.add_beveled_box(0.0, 0.568, sz * 0.615, 0.296, 0.022, 0.180, bevel=0.003, uv_axis=0)
        # Flanking vertical pilaster cheeks on left & right of middle pocket drop net
        for sx in (-1.0, 1.0):
            # Vertical mahogany pilaster block
            wood.add_beveled_box(sx * 0.118, 0.654, sz * 0.742, 0.068, 0.168, 0.088, bevel=0.003, uv_axis=0)
            # Crisp outer & inner champagne-gold vertical borders framing the mahogany block
            trim.add_beveled_box(sx * 0.148, 0.654, sz * 0.748, 0.016, 0.174, 0.084, bevel=0.002, uv_axis=0)
            trim.add_beveled_box(sx * 0.086, 0.654, sz * 0.746, 0.014, 0.172, 0.082, bevel=0.002, uv_axis=0)
            # Lower stepped gold base moulding of the pilaster cheek
            trim.add_beveled_box(sx * 0.118, 0.576, sz * 0.746, 0.084, 0.028, 0.094, bevel=0.003, uv_axis=0)
        # Lower gold apron tie-bar spanning cleanly right below the middle pocket net
        trim.add_beveled_box(0.0, 0.573, sz * 0.728, 0.296, 0.024, 0.082, bevel=0.003, uv_axis=0)

    # 4B. Corner Pilasters ("扣板") at X = +/-1.16, Z = +/-0.56
    for sx in (-1.0, 1.0):
        for sz in (-1.0, 1.0):
            # Heavy corner structural leg-mounting block sitting cleanly atop each corner leg
            wood.add_beveled_box(sx * 1.160, 0.662, sz * 0.560, 0.215, 0.194, 0.215, bevel=0.005, uv_axis=0)
            # Lower gold leg-seat collar directly above corner leg capital
            trim.add_beveled_box(sx * 1.160, 0.568, sz * 0.560, 0.228, 0.022, 0.228, bevel=0.003, uv_axis=0)

            # Long-side corner pilaster cheek (flanking the corner net along X)
            wood.add_beveled_box(sx * 1.192, 0.654, sz * 0.740, 0.118, 0.168, 0.090, bevel=0.003, uv_axis=0)
            trim.add_beveled_box(sx * 1.135, 0.654, sz * 0.746, 0.016, 0.174, 0.086, bevel=0.002, uv_axis=0)
            trim.add_beveled_box(sx * 1.248, 0.654, sz * 0.742, 0.016, 0.172, 0.084, bevel=0.002, uv_axis=0)
            trim.add_beveled_box(sx * 1.192, 0.576, sz * 0.744, 0.132, 0.028, 0.096, bevel=0.003, uv_axis=0)

            # End-side corner pilaster cheek (flanking the corner net along Z)
            wood.add_beveled_box(sx * 1.374, 0.654, sz * 0.568, 0.090, 0.168, 0.112, bevel=0.003, uv_axis=1)
            trim.add_beveled_box(sx * 1.380, 0.654, sz * 0.514, 0.086, 0.174, 0.016, bevel=0.002, uv_axis=1)
            trim.add_beveled_box(sx * 1.376, 0.654, sz * 0.622, 0.084, 0.172, 0.016, bevel=0.002, uv_axis=1)
            trim.add_beveled_box(sx * 1.378, 0.576, sz * 0.568, 0.096, 0.028, 0.126, bevel=0.003, uv_axis=1)

            # Diagonal lower gold bridge connecting the two cheeks underneath the corner net
            # (keeps the white corner net 100% open & visible above Y = 0.585 while looking rock-solid!)
            gold.add_beveled_box(sx * 1.255, 0.573, sz * 0.655, 0.155, 0.022, 0.155, bevel=0.004, uv_axis=0)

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
            for rail_idx, (y_off, z_off) in enumerate(((0.0, 0.0), (0.014, 0.016))):
                pts = [
                    (sx * 1.345, 0.606 + y_off, sz * (0.640 + z_off)),
                    (sx * 1.358, 0.584 + y_off, sz * (0.715 + z_off)),
                    (sx * 1.315, 0.574 + y_off, sz * (0.778 + z_off)),
                    (sx * 1.210, 0.578 + y_off, sz * (0.794 + z_off)),
                    (sx * 1.055, 0.585 + y_off, sz * (0.790 + z_off)),
                    (sx * 1.015, 0.596 + y_off, sz * (0.776 + z_off)),
                ]
                bronze.add_tube(pts, radius=0.0042, sides=10)
            # Vertical brass hanger strap & mounting nut ("滑道螺母")
            bronze.add_tube(
                [
                    (sx * 1.020, 0.586, sz * 0.785),
                    (sx * 1.020, 0.688, sz * 0.782),
                    (sx * 1.020, 0.700, sz * 0.774),
                ],
                radius=0.0038,
                sides=8,
            )
            trim.add_turned(sx * 1.020, sz * 0.784, [(0.692, 0.008), (0.706, 0.008)], steps=10)

    # 6B. Twin curved brass ball-return guide rails under each middle pocket sweeping toward -X
    for sz in (-1.0, 1.0):
        for y_off, z_off in ((0.0, 0.0), (0.014, 0.015)):
            pts = [
                (0.055, 0.602 + y_off, sz * (0.742 + z_off)),
                (0.000, 0.576 + y_off, sz * (0.780 + z_off)),
                (-0.115, 0.576 + y_off, sz * (0.792 + z_off)),
                (-0.245, 0.584 + y_off, sz * (0.790 + z_off)),
                (-0.285, 0.595 + y_off, sz * (0.776 + z_off)),
            ]
            bronze.add_tube(pts, radius=0.0042, sides=10)
        bronze.add_tube(
            [
                (-0.280, 0.586, sz * 0.785),
                (-0.280, 0.688, sz * 0.782),
                (-0.280, 0.700, sz * 0.774),
            ],
            radius=0.0038,
            sides=8,
        )

    # 6C. Curved brass rest-cue hooks ("大铜钩" on long aprons, "小铜钩" on end aprons)
    for sz in (-1.0, 1.0):
        for hx in (-0.64, 0.64):
            hook_pts = [
                (hx, 0.584, sz * 0.770),
                (hx, 0.562, sz * 0.786),
                (hx, 0.530, sz * 0.792),
                (hx, 0.514, sz * 0.806),
                (hx, 0.518, sz * 0.822),
                (hx, 0.536, sz * 0.830),
            ]
            bronze.add_tube(hook_pts, radius=0.0042, sides=10)
    for sx in (-1.0, 1.0):
        hook_pts = [
            (sx * 1.404, 0.584, 0.0),
            (sx * 1.418, 0.566, 0.0),
            (sx * 1.422, 0.540, 0.0),
            (sx * 1.434, 0.526, 0.0),
            (sx * 1.448, 0.530, 0.0),
            (sx * 1.454, 0.546, 0.0),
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
        ("gold", "Champagne gold satin lacquer", 0.0, 0.28),
        ("trim_gold", "Burnished gold edge", 0.0, 0.22),
        ("bronze", "Antique bronze reveal", 0.0, 0.30),
        ("mahogany", "Dark mahogany satin veneer", 0.14, 0.32),
        ("graphite", "Graphite underframe", 0.0, 0.62),
        ("rubber", "Leveller isolation rubber", 0.0, 0.84),
    ]

    uses_clearcoat = False
    for key, display_name, cc_factor, cc_rough in mat_defs:
        bucket = buckets[key]
        if not bucket.pos:
            continue

        tex_set = textures[key]
        col_tex = add_image_tex(tex_set["color"])
        orm_tex = add_image_tex(tex_set["orm"])
        nrm_tex = add_image_tex(tex_set["normal"])

        mat_obj = {
            "name": display_name,
            "doubleSided": False,
            "pbrMetallicRoughness": {
                "baseColorTexture": {"index": col_tex},
                "metallicRoughnessTexture": {"index": orm_tex},
                "metallicFactor": 1.0,
                "roughnessFactor": 1.0,
            },
            "occlusionTexture": {"index": orm_tex, "strength": 1.0},
            "normalTexture": {"index": nrm_tex, "scale": 1.0},
        }
        if cc_factor > 0.0:
            uses_clearcoat = True
            mat_obj["extensions"] = {
                "KHR_materials_clearcoat": {
                    "clearcoatFactor": cc_factor,
                    "clearcoatRoughnessFactor": cc_rough,
                }
            }
        mat_idx = len(materials)
        materials.append(mat_obj)

        pos = np.asarray(bucket.pos, dtype=np.float32)
        nrm = np.asarray(bucket.nrm, dtype=np.float32)
        nrm /= np.maximum(np.linalg.norm(nrm, axis=1, keepdims=True), 1e-6)
        uv = np.asarray(bucket.uv, dtype=np.float32)
        tan = compute_tangents(pos, nrm, uv)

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
    if uses_clearcoat:
        gltf["extensionsUsed"] = ["KHR_materials_clearcoat"]

    json_bytes = json.dumps(gltf, separators=(",", ":")).encode("utf-8")
    while len(json_bytes) % 4 != 0:
        json_bytes += b" "

    total_len = 12 + 8 + len(json_bytes) + 8 + len(bin_blob)
    header = struct.pack("<4sII", b"glTF", 2, total_len)
    json_chunk = struct.pack("<I4s", len(json_bytes), b"JSON") + json_bytes
    bin_chunk = struct.pack("<I4s", len(bin_blob), b"BIN\x00") + bytes(bin_blob)
    path.write_bytes(header + json_chunk + bin_chunk)

    total_tris = sum(len(b.pos) // 3 for b in buckets.values())
    print(f"Wrote {path} ({total_len / 1024:.1f} KB, {total_tris:,} triangles, {len(materials)} materials)")


def main() -> None:
    textures = generate_textures()
    buckets = build_q8_cabinet()
    write_glb(OUTPUT_GLB, buckets, textures)


if __name__ == "__main__":
    main()
