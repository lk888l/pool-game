"""Bake original, seamless PBR billiards & studio finishes.

Run with Python 3.10+, numpy, scipy, and zstandard:
    python art/materials/bake.py

Outputs full-mip-pyramid Zstandard-compressed KTX2 RGBA8 textures into
`assets/materials/`. Naming convention (enforced by Rust unit tests):
- Color maps (sRGB): filenames MUST NOT contain "orm", "normal", or "depth".
- Normal maps (linear tangent-space OpenGL +Y): filenames contain "normal".
- ORM maps (linear): filenames contain "orm" (R=AO, G=Roughness, B=Metallic).
- Depth/height maps (linear, 0=highest crest, 255=deepest cavity for Bevy POM):
  filenames contain "depth".
"""

import math
from pathlib import Path
import struct
import time

import numpy as np
from scipy.ndimage import gaussian_filter
from scipy.spatial import cKDTree
import zstandard


OUTPUT = Path(__file__).resolve().parents[2] / "assets" / "materials"


def make_rng(seed: int) -> np.random.Generator:
    return np.random.default_rng(seed)


def noise(shape, sigma, rng: np.random.Generator) -> np.ndarray:
    """Seamless zero-mean unit-variance Gaussian-filtered periodic noise."""
    raw = rng.standard_normal(shape, dtype=np.float32)
    values = gaussian_filter(raw, sigma, mode="wrap")
    std = float(values.std())
    return (values - float(values.mean())) / max(std, 1e-4)


def norm_field(arr: np.ndarray) -> np.ndarray:
    """Normalize an array to zero mean and unit standard deviation."""
    std = float(arr.std())
    return (arr - float(arr.mean())) / max(std, 1e-4)


def normals(height: np.ndarray, strength: float) -> np.ndarray:
    """Seamless tangent-space OpenGL normal map (+X right, +Y up) via 3x3 Sobel."""
    h = np.asarray(height, dtype=np.float32)
    hy = (np.roll(h, -1, 0) + 2.0 * h + np.roll(h, 1, 0)) * 0.25
    hx = (np.roll(h, -1, 1) + 2.0 * h + np.roll(h, 1, 1)) * 0.25
    du = (np.roll(hy, -1, 1) - np.roll(hy, 1, 1)) * strength
    dv = (np.roll(hx, -1, 0) - np.roll(hx, 1, 0)) * strength
    n = np.stack((-du, dv, np.ones_like(du)), axis=-1)
    n /= np.linalg.norm(n, axis=-1, keepdims=True)
    return (n * 0.5 + 0.5) * 255.0


def depth_map(height: np.ndarray, low_pct: float = 1.5, high_pct: float = 98.5) -> np.ndarray:
    """Convert height field to Bevy parallax depth map (0=crest, 255=deepest cavity)."""
    h = np.asarray(height, dtype=np.float32)
    lo = float(np.percentile(h, low_pct))
    hi = float(np.percentile(h, high_pct))
    norm_h = np.clip((h - lo) / max(hi - lo, 1e-4), 0.0, 1.0)
    depth = (1.0 - norm_h) * 255.0
    return np.stack((depth, depth, depth), axis=-1)


def orm_map(ao: np.ndarray, roughness: np.ndarray, metallic=0.0) -> np.ndarray:
    """Pack glTF/Bevy ORM channels: R=AO, G=Roughness, B=Metallic (0..255)."""
    ao_c = np.clip(ao, 0.0, 255.0).astype(np.float32)
    r_c = np.clip(roughness, 0.0, 255.0).astype(np.float32)
    if np.isscalar(metallic):
        m_c = np.full_like(r_c, float(metallic))
    else:
        m_c = np.clip(metallic, 0.0, 255.0).astype(np.float32)
    return np.stack((ao_c, r_c, m_c), axis=-1)


def bake(name: str, rgb: np.ndarray, kind: str) -> None:
    """Write KTX2 RGBA8 with independently Zstandard-compressed levels and full mip pyramid."""
    rgb = np.clip(np.asarray(rgb, dtype=np.float32) / 255.0, 0.0, 1.0)
    h, w, _ = rgb.shape
    srgb = kind == "color"
    dfd = struct.pack(
        "<IIHH4B4B8B",
        92, 0, 2, 88, 1, 1, 2 if srgb else 1, 0,
        0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0,
    )
    for i, channel in enumerate((0, 1, 2, 15)):
        dfd += struct.pack("<HBBIII", i * 8, 7, channel | (16 if srgb and i == 3 else 0), 0, 0, 255)

    levels = []
    compressor = zstandard.ZstdCompressor(level=9)
    while True:
        lh, lw = rgb.shape[:2]
        rgba = np.empty((lh, lw, 4), dtype=np.uint8)
        rgba[:, :, :3] = np.rint(rgb * 255.0).astype(np.uint8)
        rgba[:, :, 3] = 255
        raw = rgba.tobytes()
        levels.append((compressor.compress(raw), len(raw)))
        if lh == 1 and lw == 1:
            break
        if srgb:
            linear = np.where(rgb <= 0.04045, rgb / 12.92, ((rgb + 0.055) / 1.055) ** 2.4)
        else:
            linear = rgb
        reduced = linear.reshape(
            max(1, lh // 2), min(2, lh), max(1, lw // 2), min(2, lw), 3
        ).mean(axis=(1, 3))
        if srgb:
            rgb = np.where(
                reduced <= 0.0031308,
                12.92 * reduced,
                1.055 * np.power(np.maximum(reduced, 0.0), 1.0 / 2.4) - 0.055,
            )
        elif kind == "normal":
            n = 2.0 * reduced - 1.0
            rgb = 0.5 + 0.5 * n / np.maximum(np.linalg.norm(n, axis=-1, keepdims=True), 1e-3)
        else:
            rgb = reduced

    index_end = 80 + len(levels) * 24
    header = b"\xabKTX 20\xbb\r\n\x1a\n" + struct.pack(
        "<13I2Q",
        43 if srgb else 37, 1, w, h, 0, 0, 1, len(levels), 2,
        index_end, len(dfd), 0, 0, 0, 0,
    )
    offset = index_end + len(dfd)
    data, indices = bytearray(), []
    for encoded, length in reversed(levels):
        indices.append(struct.pack("<3Q", offset + len(data), len(encoded), length))
        data.extend(encoded)
    (OUTPUT / f"{name}.ktx2").write_bytes(header + b"".join(reversed(indices)) + dfd + data)


def cloth() -> None:
    """1024x1024 tournament worsted wool baize cloth (tiled at ~96 mm)."""
    rng = make_rng(1001)
    shape = (1024, 1024)
    y, x = np.indices(shape, dtype=np.float32)
    u = x * (2.0 * math.pi / shape[1])
    v = y * (2.0 * math.pi / shape[0])

    # Subtle periodic loom tension drift so yarn lines feel organically woven.
    wu = 0.012 * noise(shape, 34, rng)
    wv = 0.012 * noise(shape, 34, rng)

    # Crisp worsted 2/1 diagonal twill weave (144 yarns / 96 mm -> ~0.67 mm pitch).
    k = 144.0
    px = k * (u + wu)
    py = k * (v + wv)
    warp = np.cos(px)
    weft = np.cos(py)

    # Per-yarn subtle thickness irregularity (1D seamless along each yarn family).
    warp_var = gaussian_filter(rng.standard_normal(shape[1], dtype=np.float32), 2.2, mode="wrap")
    warp_var = (warp_var / max(float(warp_var.std()), 1e-4))[None, :]
    weft_var = gaussian_filter(rng.standard_normal(shape[0], dtype=np.float32), 2.2, mode="wrap")
    weft_var = (weft_var / max(float(weft_var.std()), 1e-4))[:, None]

    # Diagonal twill wale selector (72 ribs / tile -> authentic Strachan/Andy worsted twill).
    twill_phase = 72.0 * (u + wu) + 72.0 * (v + wv)
    twill_sel = 0.5 + 0.5 * np.tanh(1.85 * np.cos(twill_phase))
    twill_rib = np.cos(twill_phase)

    yarn_body = (
        twill_sel * (0.50 + 0.50 * warp * (1.0 + 0.11 * warp_var))
        + (1.0 - twill_sel) * (0.50 + 0.50 * weft * (1.0 + 0.11 * weft_var))
    )
    interlock = np.cos(px) * np.cos(py)

    # Directional brushed wool nap along table length (+U) + fine wool fuzz fibers.
    nap_fine = noise(shape, (0.85, 6.4), rng)
    nap_med = noise(shape, (2.2, 22.0), rng)
    micro_fuzz = noise(shape, (0.65, 2.0), rng)

    # Combined tactile weave & nap relief calibrated for crisp close-up & grazing light.
    weave_h = norm_field(yarn_body + 0.34 * twill_rib + 0.20 * interlock)
    height = 0.68 * norm_field(0.56 * weave_h + 0.30 * nap_fine + 0.15 * micro_fuzz + 0.14 * nap_med)
    crevice = np.clip(-weave_h, 0.0, 2.3) / 2.3

    # Zero low-frequency luminance drift inside the 96 mm tile so tiling is invisible at distance;
    # non-repeating macro tonal variation is layered in world space by baize.wesl.
    sheen_mod = 0.56 * weave_h + 0.28 * nap_fine + 0.14 * micro_fuzz

    # Deep rich tournament emerald-teal worsted wool baize.
    base = np.array([12.0, 91.0, 62.0], dtype=np.float32)
    color = (
        base
        + sheen_mod[:, :, None] * np.array([3.6, 7.6, 5.4], dtype=np.float32)
        - crevice[:, :, None] * np.array([4.4, 13.8, 9.4], dtype=np.float32)
        + (0.04 * warp_var + 0.04 * weft_var)[:, :, None] * np.array([1.8, 3.6, 2.6], dtype=np.float32)
    )

    ao = np.clip(252.0 - 54.0 * crevice + 6.0 * nap_fine, 190.0, 255.0)
    # Brushed wool nap sheen crowns (~0.81) vs deep inter-yarn crevices (~0.95).
    roughness = np.clip(222.0 + 20.0 * crevice - 11.0 * nap_med - 6.0 * nap_fine, 204.0, 244.0)

    bake("baize-color", color, "color")
    bake("baize-normal", normals(height, 0.72), "normal")
    bake("baize-orm", orm_map(ao, roughness, 0.0), "data")


def timber() -> None:
    """1024x2048 milled hardwood American black walnut / rosewood rail timber (grain along U)."""
    rng = make_rng(2002)
    shape = (1024, 2048)
    y, x = np.indices(shape, dtype=np.float32)
    u = x * (2.0 * math.pi / shape[1])
    v = y * (2.0 * math.pi / shape[0])

    # Flowing cathedral growth-ring arches along U with rich organic grain distortion.
    arch = (
        0.26 * np.sin(u + 0.58 * np.sin(v))
        + 0.13 * np.sin(2.0 * u - 0.68 * v + 0.4)
        + 0.06 * np.cos(3.0 * u + v)
    )
    organic_warp = 0.22 * noise(shape, (38, 136), rng) + 0.06 * noise(shape, (12, 46), rng)
    ring_phase = 12.0 * v + 12.0 * (arch + organic_warp)

    # Asymmetric latewood/earlywood bands (crisp dark latewood veins, warm figured earlywood).
    ring_s = 0.5 + 0.5 * np.sin(ring_phase)
    latewood = np.power(ring_s, 2.9)
    fine_ring = np.power(0.5 + 0.5 * np.sin(2.0 * ring_phase + 0.8), 3.6)
    ring_pattern = 0.78 * latewood + 0.22 * fine_ring

    # Long axial wood fibers, figured chatoyancy curl, and subtle heartwood warmth variation.
    long_grain = noise(shape, (4.2, 136), rng)
    fine_fibers = noise(shape, (1.2, 34), rng)
    chatoyancy = noise(shape, (84, 32), rng)
    heartwood = noise(shape, (52, 200), rng)

    # Open walnut vessel pores: crisp recessed dark slits aligned with U.
    pore_field = noise(shape, (1.0, 14.5), rng) + 0.28 * noise(shape, (0.75, 5.8), rng)
    pores = np.clip(-(pore_field + 1.48) / 1.25, 0.0, 1.0)
    pores *= 0.42 + 0.58 * (1.0 - latewood)

    # Tactile micro-relief beneath high-gloss clearcoat lacquer.
    height = norm_field(
        -0.44 * ring_pattern
        + 0.28 * fine_fibers
        + 0.16 * long_grain
        - 1.85 * pores
    )

    # Deep luxury oiled American black walnut / rosewood palette.
    base = np.array([66.0, 38.0, 23.0], dtype=np.float32)
    color = (
        base
        - ring_pattern[:, :, None] * np.array([38.0, 24.0, 15.5], dtype=np.float32)
        + long_grain[:, :, None] * np.array([9.5, 6.0, 3.8], dtype=np.float32)
        + fine_fibers[:, :, None] * np.array([5.5, 3.6, 2.2], dtype=np.float32)
        + chatoyancy[:, :, None] * np.array([6.5, 4.0, 2.0], dtype=np.float32)
        + heartwood[:, :, None] * np.array([8.5, 4.2, 2.0], dtype=np.float32)
        - pores[:, :, None] * np.array([32.0, 20.0, 13.0], dtype=np.float32)
    )

    ao = np.clip(252.0 - 74.0 * pores - 16.0 * ring_pattern + 5.0 * fine_fibers, 165.0, 255.0)
    # Glossy rubbed base beneath clearcoat (~0.30) with rougher open vessel pores (~0.56).
    roughness = np.clip(
        82.0 + 58.0 * pores + 13.0 * ring_pattern - 8.0 * fine_fibers + 4.0 * long_grain,
        70.0, 148.0,
    )

    bake("timber-color", color, "color")
    bake("timber-normal", normals(height, 0.52), "normal")
    bake("timber-orm", orm_map(ao, roughness, 0.0), "data")
    bake("timber-depth", depth_map(height, 1.0, 98.5), "data")


def maple() -> None:
    """512x512 silky Canadian hard maple / ash cue shaft (axial grain along V)."""
    rng = make_rng(3003)
    shape = (512, 512)
    y, x = np.indices(shape, dtype=np.float32)
    u = x * (2.0 * math.pi / shape[1])
    v = y * (2.0 * math.pi / shape[0])

    drift = (
        0.10 * np.sin(v + 0.45 * np.sin(u))
        + 0.045 * np.sin(2.0 * v - u)
        + 0.08 * noise(shape, (52, 12), rng)
    )
    ring_phase = 14.0 * (u + drift)
    latewood = np.power(0.5 + 0.5 * np.sin(ring_phase), 3.1)
    fine_ring = np.power(0.5 + 0.5 * np.sin(2.0 * ring_phase + 0.5), 3.6)
    rings = 0.78 * latewood + 0.22 * fine_ring

    silky_fibers = noise(shape, (32, 0.85), rng)
    fine_grain = noise(shape, (12, 0.55), rng)
    tone_flow = noise(shape, (64, 18), rng)

    ray_flecks = np.clip(noise(shape, (4.2, 0.6), rng) - 1.75, 0.0, 1.4)
    micro_pores = np.clip(-(noise(shape, (6.5, 0.55), rng) + 1.80), 0.0, 1.0)

    height = norm_field(
        0.36 * silky_fibers
        + 0.26 * fine_grain
        - 0.26 * rings
        - 0.82 * micro_pores
    )

    # Warm honey-cream hand-burnished hard maple cue shaft.
    base = np.array([216.0, 185.0, 138.0], dtype=np.float32)
    color = (
        base
        - rings[:, :, None] * np.array([26.0, 30.0, 31.0], dtype=np.float32)
        + silky_fibers[:, :, None] * np.array([7.5, 6.8, 5.4], dtype=np.float32)
        + fine_grain[:, :, None] * np.array([3.6, 3.2, 2.7], dtype=np.float32)
        + tone_flow[:, :, None] * np.array([5.5, 4.6, 3.4], dtype=np.float32)
        - ray_flecks[:, :, None] * np.array([15.0, 16.0, 13.0], dtype=np.float32)
        - micro_pores[:, :, None] * np.array([16.0, 16.0, 14.0], dtype=np.float32)
    )

    ao = np.clip(252.0 - 28.0 * micro_pores - 9.0 * rings + 4.0 * silky_fibers, 218.0, 255.0)
    roughness = np.clip(
        76.0 + 22.0 * micro_pores + 10.0 * rings - 7.0 * silky_fibers,
        62.0, 106.0,
    )

    bake("maple-color", color, "color")
    bake("maple-normal", normals(height, 0.22), "normal")
    bake("maple-orm", orm_map(ao, roughness, 0.0), "data")


def periodic_voronoi(shape, grid_n: int, jitter: float, warp_amp: float, rng: np.random.Generator):
    """Seamless periodic Voronoi distance fields (d1, edge, cell_id) on [0, 1)^2."""
    h, w = shape
    gy, gx = np.indices((grid_n, grid_n), dtype=np.float32)
    cx = (gx + 0.5 + rng.uniform(-jitter, jitter, size=(grid_n, grid_n)).astype(np.float32)) / grid_n
    cy = (gy + 0.5 + rng.uniform(-jitter, jitter, size=(grid_n, grid_n)).astype(np.float32)) / grid_n
    base_pts = np.stack((cx.ravel() % 1.0, cy.ravel() % 1.0), axis=-1)
    n_cells = len(base_pts)

    margin = 2.6 / grid_n
    tiled_pts = [base_pts]
    tiled_ids = [np.arange(n_cells, dtype=np.int32)]
    for oy in (-1.0, 0.0, 1.0):
        for ox in (-1.0, 0.0, 1.0):
            if ox == 0.0 and oy == 0.0:
                continue
            shifted = base_pts + np.array([ox, oy], dtype=np.float32)
            keep = (
                (shifted[:, 0] >= -margin) & (shifted[:, 0] <= 1.0 + margin)
                & (shifted[:, 1] >= -margin) & (shifted[:, 1] <= 1.0 + margin)
            )
            if np.any(keep):
                tiled_pts.append(shifted[keep])
                tiled_ids.append(np.nonzero(keep)[0].astype(np.int32))
    all_pts = np.concatenate(tiled_pts, axis=0)
    all_ids = np.concatenate(tiled_ids, axis=0)

    py, px = np.indices(shape, dtype=np.float32)
    scale = w / 512.0
    qu = (px + 0.5) / w + warp_amp * noise(shape, 7.5 * scale, rng) + (warp_amp * 0.4) * noise(shape, 2.8 * scale, rng)
    qv = (py + 0.5) / h + warp_amp * noise(shape, 7.5 * scale, rng) + (warp_amp * 0.4) * noise(shape, 2.8 * scale, rng)
    query = np.stack((qu.ravel() % 1.0, qv.ravel() % 1.0), axis=-1)

    tree = cKDTree(all_pts)
    dists, idx = tree.query(query, k=2, workers=-1)
    d1 = (dists[:, 0].reshape(shape) * grid_n).astype(np.float32)
    edge = ((dists[:, 1] - dists[:, 0]).reshape(shape) * grid_n).astype(np.float32)
    cell_id = all_ids[idx[:, 0]].reshape(shape)
    return d1, edge, cell_id, n_cells


def leather() -> None:
    """1024x1024 hand-burnished dark saddle-chestnut full-grain pebbled cowhide + depth map."""
    rng = make_rng(4004)
    shape = (1024, 1024)

    # Primary cellular leather pebbles (~40x40 cells -> ~1.7 mm full-grain milled cowhide pebbles).
    d1, edge, cell_id, n_cells = periodic_voronoi(shape, grid_n=40, jitter=0.44, warp_amp=0.0048, rng=rng)
    cell_var = rng.normal(0.0, 1.0, size=n_cells).astype(np.float32)[cell_id]
    cell_var = gaussian_filter(cell_var, 2.6, mode="wrap")

    # Plump, rounded pebble domes with crisp, deep inter-pebble creases.
    pebble_body = 1.0 - np.exp(-np.power(np.maximum(edge, 0.0) / 0.145, 1.32))
    pebble_body = gaussian_filter(pebble_body, 0.85, mode="wrap")
    crown_dome = np.clip(1.0 - np.power(d1 * 0.72, 2.0), 0.0, 1.0)
    crease = np.clip(1.0 - pebble_body, 0.0, 1.0)

    # Secondary sub-grain texture, supple flexing folds, and hair-follicle pores.
    micro_grain = noise(shape, 1.35, rng)
    hide_fold = noise(shape, (32.0, 10.5), rng) * 0.55 + noise(shape, (10.5, 32.0), rng) * 0.45
    pores = np.clip(-(noise(shape, 1.5, rng) + 1.62) / 1.15, 0.0, 1.0)
    pores *= 0.40 + 0.60 * np.clip(crease * 1.4, 0.0, 1.0)

    # Broad warm oil-tanned pull-up burnishing across the hide.
    burnish = 0.60 * noise(shape, 56, rng) + 0.40 * noise(shape, 20, rng)

    relief = 0.96 * norm_field(
        1.35 * pebble_body
        + 0.44 * crown_dome
        + 0.14 * cell_var
        + 0.18 * hide_fold
        + 0.11 * micro_grain
        - 0.46 * pores
    )

    # Deep rich oil-tanned saddle-chestnut / espresso-cognac cowhide (never pale cardboard).
    base = np.array([86.0, 48.0, 26.0], dtype=np.float32)
    color = (
        base
        + crown_dome[:, :, None] * np.array([24.0, 14.5, 7.2], dtype=np.float32)
        + burnish[:, :, None] * np.array([11.0, 6.4, 3.0], dtype=np.float32)
        + cell_var[:, :, None] * np.array([4.8, 2.8, 1.5], dtype=np.float32)
        + hide_fold[:, :, None] * np.array([4.2, 2.5, 1.3], dtype=np.float32)
        + micro_grain[:, :, None] * np.array([2.2, 1.4, 0.8], dtype=np.float32)
        - np.power(crease, 0.95)[:, :, None] * np.array([44.0, 27.0, 15.5], dtype=np.float32)
        - pores[:, :, None] * np.array([18.0, 11.0, 6.5], dtype=np.float32)
    )

    ao = np.clip(253.0 - 112.0 * np.power(crease, 0.92) - 24.0 * pores, 132.0, 255.0)
    # Oil-rubbed glossy pebble crowns (~0.34) vs deeply matte creases (~0.84).
    roughness = np.clip(
        104.0
        - 18.0 * crown_dome
        - 9.0 * burnish
        + 108.0 * np.power(crease, 0.85)
        + 18.0 * pores
        + 4.0 * micro_grain,
        84.0, 218.0,
    )

    bake("pocket-hide-color", color, "color")
    bake("pocket-hide-normal", normals(relief, 0.82), "normal")
    bake("pocket-hide-orm", orm_map(ao, roughness, 0.0), "data")
    bake("pocket-hide-depth", depth_map(relief, 1.5, 98.0), "data")


def _sd_box(px: np.ndarray, py: np.ndarray, cx: float, cy: float, hx: float, hy: float) -> np.ndarray:
    dx = np.abs(px - cx) - hx
    dy = np.abs(py - cy) - hy
    return np.hypot(np.maximum(dx, 0.0), np.maximum(dy, 0.0)) + np.minimum(np.maximum(dx, dy), 0.0)


def _smin(a: np.ndarray, b: np.ndarray, k: float) -> np.ndarray:
    """Polynomial smooth minimum for clean concave serif brackets."""
    h = np.clip(0.5 + 0.5 * (b - a) / k, 0.0, 1.0)
    return b * (1.0 - h) + a * h - k * h * (1.0 - h)


def _sd_serif_one(dx: np.ndarray, dy: np.ndarray) -> np.ndarray:
    """Analytic signed distance field for a classic tournament billiard serif '1'."""
    cx = 0.018
    top_y = 0.214
    bot_y = -0.204

    stem = _sd_box(dx, dy, cx, 0.005, 0.040, 0.205) - 0.004
    foot = _sd_box(dx, dy, 0.015, bot_y + 0.022, 0.114, 0.020) - 0.004
    body = _smin(stem, foot, 0.048)
    body = np.maximum(body, bot_y - dy)

    x0 = -0.106
    x1 = cx + 0.010
    t = np.clip((dx - x0) / (x1 - x0), 0.0, 1.0)
    upper_y = 0.140 + (top_y - 0.140) * (0.45 * t + 0.55 * t * t)
    lower_y = 0.104 + (0.168 - 0.104) * (0.35 * t + 0.65 * t * t)

    mid_y = 0.5 * (upper_y + lower_y)
    half_h = 0.5 * (upper_y - lower_y)
    flag_y = np.abs(dy - mid_y) - half_h
    beak_left = (x0 - dx) - 0.26 * (dy - 0.122)
    beak_right = dx - (cx + 0.036)
    flag = np.maximum.reduce((flag_y, beak_left, beak_right, dy - top_y))

    glyph = np.minimum(body, flag)
    return np.maximum(glyph, dy - top_y)


def balls() -> None:
    """1024x2048 equirectangular phenolic resin billiard balls (4x4 supersampled edges)."""
    rng = make_rng(5005)
    h, w = 1024, 2048
    y_idx, x_idx = np.indices((h, w), dtype=np.float32)

    lon = (x_idx + 0.5) * (2.0 * math.pi / w)
    lat = (0.5 - (y_idx + 0.5) / h) * math.pi
    cos_lat = np.cos(lat)
    xyz = np.stack((cos_lat * np.cos(lon), np.sin(lat), cos_lat * np.sin(lon)), axis=-1)

    # Subtle full-res cast phenolic resin depth (smooth, spotless).
    resin_cue = 0.65 * noise((h, w), 42, rng) + 0.35 * noise((h, w), 14, rng)
    resin_one = 0.65 * noise((h, w), 42, rng) + 0.35 * noise((h, w), 14, rng)

    sub_offsets = (np.arange(4, dtype=np.float32) + 0.5) / 4.0 - 0.5
    ss_oy, ss_ox = np.meshgrid(sub_offsets, sub_offsets, indexing="ij")
    ss_oy = ss_oy.ravel()
    ss_ox = ss_ox.ravel()

    # --- 1. Cue Ball: warm cast Aramith ivory + 6 pro-cup crimson dots ---
    cue_ivory = np.array([247.0, 240.0, 222.0], dtype=np.float32)
    cue_dot = np.array([174.0, 26.0, 24.0], dtype=np.float32)
    cue = cue_ivory + resin_cue[:, :, None] * np.array([1.0, 0.9, 0.7], dtype=np.float32)

    dot_radius = 0.124
    max_abs = np.max(np.abs(xyz), axis=-1)
    dot_theta = np.arccos(np.clip(max_abs, -1.0, 1.0))

    cue[dot_theta < dot_radius - 0.012] = cue_dot
    edge_mask = (dot_theta >= dot_radius - 0.012) & (dot_theta <= dot_radius + 0.012)
    ey, ex = np.nonzero(edge_mask)
    if len(ey) > 0:
        cov = np.zeros(len(ey), dtype=np.float32)
        for oy, ox in zip(ss_oy, ss_ox):
            slon = (ex + 0.5 + ox) * (2.0 * math.pi / w)
            slat = (0.5 - (ey + 0.5 + oy) / h) * math.pi
            scl = np.cos(slat)
            smax = np.maximum.reduce((np.abs(scl * np.cos(slon)), np.abs(np.sin(slat)), np.abs(scl * np.sin(slon))))
            cov += (smax > math.cos(dot_radius)).astype(np.float32)
        cov /= 16.0
        cue[ey, ex] = cue[ey, ex] * (1.0 - cov[:, None]) + cue_dot * cov[:, None]

    bake("cue-ball", cue, "color")

    # --- 2. One Ball: rich tournament golden-amber phenolic resin + ivory rondels + serif '1' ---
    gold_base = np.array([234.0, 150.0, 12.0], dtype=np.float32)
    ivory_rondel = np.array([248.0, 241.0, 222.0], dtype=np.float32)
    ink_dark = np.array([24.0, 20.0, 16.0], dtype=np.float32)
    ring_dark = np.array([38.0, 31.0, 24.0], dtype=np.float32)

    ball = gold_base + resin_one[:, :, None] * np.array([1.2, 0.9, 0.4], dtype=np.float32)

    rondel_inner = 0.421
    ring_outer = 0.434

    for axis in (1.0, -1.0):
        facing = xyz[:, :, 0] * axis
        theta = np.arccos(np.clip(facing, -1.0, 1.0))
        active = theta <= ring_outer + 0.015
        ay, ax = np.nonzero(active)
        if len(ay) == 0:
            continue

        accum = np.zeros((len(ay), 3), dtype=np.float32)
        base_px = ball[ay, ax]
        for oy, ox in zip(ss_oy, ss_ox):
            slon = (ax + 0.5 + ox) * (2.0 * math.pi / w)
            slat = (0.5 - (ay + 0.5 + oy) / h) * math.pi
            scl = np.cos(slat)
            sx = scl * np.cos(slon)
            sy = np.sin(slat)
            sz = scl * np.sin(slon)

            sfacing = sx * axis
            stheta = np.arccos(np.clip(sfacing, -1.0, 1.0))
            in_ring = (stheta >= rondel_inner) & (stheta <= ring_outer)
            in_disk = stheta < rondel_inner

            sdx = sz * axis
            sdy = sy
            in_num = in_disk & (_sd_serif_one(sdx, sdy) <= 0.0)

            sample = base_px.copy()
            sample[in_disk] = ivory_rondel
            sample[in_ring] = ring_dark
            sample[in_num] = ink_dark
            accum += sample

        ball[ay, ax] = accum / 16.0

    bake("one-ball", ball, "color")


def carpet() -> None:
    """1024x1024 deep charcoal woven commercial loop-pile billiard-hall carpet tiles + depth."""
    rng = make_rng(6006)
    shape = (1024, 1024)
    y, x = np.indices(shape, dtype=np.float32)
    u = x * (2.0 * math.pi / shape[1])
    v = y * (2.0 * math.pi / shape[0])

    # Crisp modular 50 cm carpet tile seams.
    edge_x = np.minimum(x, shape[1] - 1.0 - x)
    edge_y = np.minimum(y, shape[0] - 1.0 - y)
    edge = np.minimum(edge_x, edge_y)
    seam = np.exp(-np.power(edge / 3.4, 2.0))
    seam_core = np.exp(-np.power(edge / 1.7, 2.0))

    # Commercial level-loop pile weave with crisp woven rib rows & tufts.
    wobble = 0.012 * noise(shape, 38, rng)
    rib_rows = np.cos(118.0 * (v + wobble))
    loop_tufts = np.cos(92.0 * (u + wobble) + 0.5 * np.sin(118.0 * v))
    loop_grid = 0.46 * rib_rows + 0.54 * (0.45 + 0.55 * rib_rows) * loop_tufts

    tuft_grain = noise(shape, (1.6, 2.4), rng)
    heather_subtle = noise(shape, (4.0, 26.0), rng)
    tile_tone = noise(shape, 68, rng)

    pile_h = norm_field(0.58 * loop_grid + 0.36 * tuft_grain + 0.10 * heather_subtle)
    height = 0.78 * norm_field(pile_h - 1.70 * seam)

    loop_valley = np.clip(-pile_h, 0.0, 2.2) / 2.2
    loop_crown = np.clip(pile_h, 0.0, 2.2) / 2.2

    # Deep moody slate-charcoal club carpet.
    base = np.array([38.0, 41.5, 42.5], dtype=np.float32)
    color = (
        base
        + pile_h[:, :, None] * np.array([2.8, 3.0, 3.0], dtype=np.float32)
        + tuft_grain[:, :, None] * np.array([1.5, 1.6, 1.6], dtype=np.float32)
        + heather_subtle[:, :, None] * np.array([1.2, 1.3, 1.3], dtype=np.float32)
        + tile_tone[:, :, None] * np.array([1.1, 1.2, 1.2], dtype=np.float32)
        - seam[:, :, None] * np.array([12.0, 13.0, 13.5], dtype=np.float32)
        - seam_core[:, :, None] * np.array([5.5, 6.0, 6.0], dtype=np.float32)
    )

    ao = np.clip(248.0 - 38.0 * loop_valley - 66.0 * seam, 155.0, 255.0)
    roughness = np.clip(236.0 + 12.0 * loop_valley + 10.0 * seam - 8.0 * loop_crown, 222.0, 252.0)

    bake("carpet", color, "color")
    bake("carpet-normal", normals(height, 0.62), "normal")
    bake("carpet-orm", orm_map(ao, roughness, 0.0), "data")
    bake("carpet-depth", depth_map(height, 1.5, 98.5), "data")


def plaster() -> None:
    """512x512 moody architectural Venetian mineral plaster walls."""
    rng = make_rng(7007)
    shape = (512, 512)

    cloud_broad = noise(shape, 52, rng)
    cloud_med = noise(shape, 18, rng)
    trowel_a = noise(shape, (5.5, 22.0), rng)
    trowel_b = noise(shape, (20.0, 6.0), rng)
    trowel = 0.55 * trowel_a + 0.45 * trowel_b
    mineral_grit = noise(shape, 0.95, rng)
    micro_sand = noise(shape, 0.55, rng)

    pits = np.clip(-(noise(shape, 1.25, rng) + 1.85), 0.0, 1.0)
    trowel_burnish = np.clip(trowel, -1.5, 1.5) / 1.5

    height = norm_field(
        0.28 * trowel
        + 0.44 * mineral_grit
        + 0.28 * micro_sand
        + 0.12 * cloud_med
        - 0.52 * pits
    )

    # Deeper moody tournament-hall muted sage-charcoal mineral plaster.
    base = np.array([72.0, 80.0, 78.0], dtype=np.float32)
    color = (
        base
        + cloud_broad[:, :, None] * np.array([2.8, 3.0, 2.8], dtype=np.float32)
        + cloud_med[:, :, None] * np.array([1.9, 2.0, 1.9], dtype=np.float32)
        + trowel[:, :, None] * np.array([1.7, 1.8, 1.7], dtype=np.float32)
        + mineral_grit[:, :, None] * np.array([1.4, 1.4, 1.3], dtype=np.float32)
        - pits[:, :, None] * np.array([4.5, 4.8, 4.5], dtype=np.float32)
    )

    ao = np.clip(248.0 + 5.0 * mineral_grit - 18.0 * pits - 5.0 * np.clip(-trowel, 0.0, 2.0), 218.0, 255.0)
    roughness = np.clip(
        228.0 - 12.0 * trowel_burnish + 6.5 * mineral_grit + 7.0 * pits,
        208.0, 246.0,
    )

    bake("plaster-color", color, "color")
    bake("plaster-normal", normals(height, 0.28), "normal")
    bake("plaster-orm", orm_map(ao, roughness, 0.0), "data")


def oak() -> None:
    """512x512 rich smoked architectural oak (grain along U)."""
    rng = make_rng(8008)
    shape = (512, 512)
    y, x = np.indices(shape, dtype=np.float32)
    u = x * (2.0 * math.pi / shape[1])
    v = y * (2.0 * math.pi / shape[0])

    drift = (
        0.16 * np.sin(u + 0.5 * np.sin(v))
        + 0.07 * np.sin(2.0 * u - 0.6 * v)
        + 0.14 * noise(shape, (14, 52), rng)
    )
    ring_phase = 12.0 * (v + drift)
    latewood = np.power(0.5 + 0.5 * np.sin(ring_phase), 2.9)
    secondary = np.power(0.5 + 0.5 * np.sin(2.0 * ring_phase + 0.6), 3.4)
    rings = 0.76 * latewood + 0.24 * secondary

    fibers_long = noise(shape, (1.8, 42), rng)
    fibers_fine = noise(shape, (0.65, 12), rng)
    plank_tone = noise(shape, (26, 68), rng)

    pore_raw = noise(shape, (0.55, 5.5), rng) + 0.25 * noise(shape, (0.45, 2.4), rng)
    pores = np.clip(-(pore_raw + 1.44) / 1.25, 0.0, 1.0)
    pores *= 0.40 + 0.60 * (1.0 - latewood)

    rays = np.clip(noise(shape, (1.4, 14.0), rng) - 1.50, 0.0, 1.5)

    height = norm_field(
        -0.40 * rings
        + 0.30 * fibers_fine
        + 0.16 * fibers_long
        - 1.85 * pores
    )

    # Deeper warm smoked architectural oak.
    base = np.array([94.0, 65.0, 44.0], dtype=np.float32)
    color = (
        base
        - rings[:, :, None] * np.array([28.0, 21.0, 15.0], dtype=np.float32)
        + fibers_long[:, :, None] * np.array([7.5, 5.4, 3.8], dtype=np.float32)
        + fibers_fine[:, :, None] * np.array([4.0, 3.0, 2.1], dtype=np.float32)
        + plank_tone[:, :, None] * np.array([5.5, 4.0, 2.7], dtype=np.float32)
        + rays[:, :, None] * np.array([12.0, 9.2, 6.2], dtype=np.float32)
        - pores[:, :, None] * np.array([34.0, 24.0, 17.0], dtype=np.float32)
    )

    ao = np.clip(248.0 - 62.0 * pores - 15.0 * rings + 4.0 * fibers_fine, 178.0, 255.0)
    roughness = np.clip(
        134.0 + 34.0 * pores + 13.0 * rings - 10.0 * fibers_fine + 5.0 * fibers_long,
        116.0, 172.0,
    )

    bake("oak-color", color, "color")
    bake("oak-normal", normals(height, 0.50), "normal")
    bake("oak-orm", orm_map(ao, roughness, 0.0), "data")


def upholstery() -> None:
    """512x512 deep slate-emerald woven architectural upholstery fabric."""
    rng = make_rng(9009)
    shape = (512, 512)
    y, x = np.indices(shape, dtype=np.float32)
    u = x * (2.0 * math.pi / shape[1])
    v = y * (2.0 * math.pi / shape[0])

    du = 0.010 * noise(shape, 24, rng)
    dv = 0.010 * noise(shape, 24, rng)

    k = 64.0
    px = k * (u + du)
    py = k * (v + dv)

    checker = np.sin(0.5 * px) * np.sin(0.5 * py)
    warp_top = 0.5 + 0.5 * np.tanh(2.5 * checker)

    warp_profile = np.power(np.maximum(0.5 + 0.5 * np.cos(px), 0.0), 0.62)
    weft_profile = np.power(np.maximum(0.5 + 0.5 * np.cos(py), 0.0), 0.62)
    warp_twist = noise(shape, (2.4, 0.65), rng)
    weft_twist = noise(shape, (0.65, 2.4), rng)

    yarn_h = (
        warp_top * (warp_profile * (1.0 + 0.12 * warp_twist))
        + (1.0 - warp_top) * (weft_profile * (1.0 + 0.12 * weft_twist))
    )
    slub = noise(shape, (1.4, 8.0), rng) * 0.5 + noise(shape, (8.0, 1.4), rng) * 0.5
    macro = noise(shape, 32, rng)

    height = norm_field(yarn_h + 0.15 * slub)
    crevice = np.clip(1.0 - yarn_h, 0.0, 1.0)
    crown = np.clip(yarn_h - 0.5, 0.0, 0.5) * 2.0

    base = np.array([50.0, 64.0, 60.0], dtype=np.float32)
    warp_tint = (warp_top - 0.5)[:, :, None] * np.array([8.0, 9.5, 8.5], dtype=np.float32)
    color = (
        base
        + warp_tint
        + crown[:, :, None] * np.array([6.5, 7.5, 7.0], dtype=np.float32)
        + slub[:, :, None] * np.array([2.6, 3.0, 2.8], dtype=np.float32)
        + macro[:, :, None] * np.array([2.4, 2.8, 2.5], dtype=np.float32)
        - np.power(crevice, 0.9)[:, :, None] * np.array([22.0, 26.0, 24.0], dtype=np.float32)
    )

    ao = np.clip(250.0 - 58.0 * np.power(crevice, 0.9), 186.0, 255.0)
    roughness = np.clip(
        212.0 + 26.0 * np.power(crevice, 0.9) - 9.0 * crown + 4.0 * slub,
        200.0, 240.0,
    )

    bake("upholstery-color", color, "color")
    bake("upholstery-normal", normals(height, 0.48), "normal")
    bake("upholstery-orm", orm_map(ao, roughness, 0.0), "data")


def main() -> None:
    t0 = time.perf_counter()
    OUTPUT.mkdir(parents=True, exist_ok=True)
    steps = [
        ("cloth", cloth),
        ("timber", timber),
        ("maple", maple),
        ("leather", leather),
        ("balls", balls),
        ("carpet", carpet),
        ("plaster", plaster),
        ("oak", oak),
        ("upholstery", upholstery),
    ]
    for label, fn in steps:
        ts = time.perf_counter()
        fn()
        print(f"baked {label:10s} in {time.perf_counter() - ts:.2f}s")
    print(f"total bake time: {time.perf_counter() - t0:.2f}s")


if __name__ == "__main__":
    main()
