"""Bake original, seamless PBR billiards & studio finishes.

Run with Python 3.10+, numpy, scipy, and zstandard:
    python art/materials/bake.py [subset...]

Outputs full-mip-pyramid Zstandard-compressed KTX2 RGBA8 (ball normals: RGBA16F) into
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
import sys
import time

import numpy as np
from scipy.ndimage import gaussian_filter, zoom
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
    """Write a full KTX2 mip chain; legacy inputs are 0..255, normal16 is 0..1.

    normal16 stores linear, unsigned-encoded tangent normals in RGBA16F.
    ball-orm alone averages G in perceptual-roughness^4 space: an RMS GGX
    width proxy that retains subpixel scuffs, not an exact GGX mixture fit.
    The existing color/normal/data paths retain their original filtering.
    """
    normal16 = kind == "normal16"
    rgb = np.clip(np.asarray(rgb, dtype=np.float32) / (1.0 if normal16 else 255.0), 0.0, 1.0)
    if normal16:
        n = 2.0 * rgb - 1.0
        rgb = 0.5 + 0.5 * n / np.maximum(np.linalg.norm(n, axis=-1, keepdims=True), 1e-8)
    h, w, _ = rgb.shape
    srgb = kind == "color"
    dfd = struct.pack(
        "<IIHH4B4B8B",
        92, 0, 2, 88, 1, 1, 2 if srgb else 1, 0,
        0, 0, 0, 0, 8 if normal16 else 4, 0, 0, 0, 0, 0, 0, 0,
    )
    for i, channel in enumerate((0, 1, 2, 15)):
        if normal16:
            dfd += struct.pack("<HBBIff", i * 16, 15, 0xC0 | channel, 0, -1.0, 1.0)
        else:
            dfd += struct.pack("<HBBIII", i * 8, 7, channel | (16 if srgb and i == 3 else 0), 0, 0, 255)

    levels = []
    compressor = zstandard.ZstdCompressor(level=9)
    while True:
        lh, lw = rgb.shape[:2]
        if normal16:
            rgba = np.ones((lh, lw, 4), dtype="<f2")
            rgba[:, :, :3] = rgb
        else:
            rgba = np.empty((lh, lw, 4), dtype=np.uint8)
            rgba[:, :, :3] = np.rint(rgb * 255.0).astype(np.uint8)
            rgba[:, :, 3] = 255
        raw = rgba.tobytes()
        levels.append((compressor.compress(raw), len(raw)))
        if lh == 1 and lw == 1:
            break
        if srgb:
            linear = np.where(rgb <= 0.04045, rgb / 12.92, ((rgb + 0.055) / 1.055) ** 2.4)
        elif kind == "ball-orm":
            linear = rgb.copy()
            linear[:, :, 1] **= 4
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
        elif kind in ("normal", "normal16"):
            n = 2.0 * reduced - 1.0
            rgb = 0.5 + 0.5 * n / np.maximum(np.linalg.norm(n, axis=-1, keepdims=True), 1e-3)
        elif kind == "ball-orm":
            rgb = reduced
            rgb[:, :, 1] = np.maximum(rgb[:, :, 1], 0.0) ** 0.25
        else:
            rgb = reduced

    index_end = 80 + len(levels) * 24
    header = b"\xabKTX 20\xbb\r\n\x1a\n" + struct.pack(
        "<13I2Q",
        97 if normal16 else (43 if srgb else 37), 2 if normal16 else 1,
        w, h, 0, 0, 1, len(levels), 2,
        index_end, len(dfd), 0, 0, 0, 0,
    )
    offset = index_end + len(dfd)
    data, indices = bytearray(), []
    for encoded, length in reversed(levels):
        indices.append(struct.pack("<3Q", offset + len(data), len(encoded), length))
        data.extend(encoded)
    target = OUTPUT / f"{name}.ktx2"
    tmp = OUTPUT / f"{name}.ktx2.tmp"
    tmp.write_bytes(header + b"".join(reversed(indices)) + dfd + data)
    for attempt in range(8):
        try:
            tmp.replace(target)
            break
        except PermissionError:
            if attempt == 7:
                raise
            time.sleep(0.06 * (attempt + 1))


def cloth() -> None:
    """A 96 mm swatch of fulled and cropped, directional wool (Liber Win 8848)."""
    rng = make_rng(108848)
    shape = (2048, 2048)
    # Approximately 47 microns per texel. The visible features are little
    # bundles and cut fibre ends; the backing yarn is buried under the nap.
    fibres = noise(shape, (0.85, 8.0), rng)
    bundles = noise(shape, (2.4, 21.0), rng)
    ends = noise(shape, (0.65, 1.45), rng)
    # Deflect neighbouring bundles together without introducing a weave grid.
    # Periodic interpolation keeps the swatch seamless through the mip chain.
    row, column = np.ogrid[:shape[0], :shape[1]]
    drift = 3.2 * noise((128, 128), (2.0, 3.5), rng)
    drift = zoom(drift, 16, order=1, mode="grid-wrap", grid_mode=True)
    coord = row + drift
    i = np.floor(coord).astype(np.int32)
    frac = (coord - i).astype(np.float32)
    pile = fibres * 0.56 + bundles * 0.44
    pile = pile[i % shape[0], column] * (1-frac) + pile[(i+1) % shape[0], column] * frac
    pile = norm_field(pile)
    hollows = np.clip((-pile - 0.25) * 0.42, 0, 1)
    tips = np.clip((ends + 0.3 * pile - 0.72) * 0.55, 0, 1)
    tone = pile * 0.47 + ends * 0.25 + tips * 0.9 - hollows * 0.42
    color = (np.array([20, 112, 42], dtype=np.float32)
             + tone[:, :, None] * np.array([4.8, 8.2, 4.7], dtype=np.float32))
    relief = 0.48 * pile + 0.24 * ends + 0.35 * tips
    bake("baize-color", color, "color")
    bake("baize-normal", normals(relief, 0.17), "normal")
    bake("baize-orm", orm_map(252 - 13*hollows, 226 + 12*hollows - 9*tips), "data")


def timber() -> None:
    """1024x2048 JOY Q8 deep dark mahogany / oxblood-rosewood satin-lacquered maple rail timber.

    Calibrated to joy147.com/newsinfo/106285.html:
    - Deep, rich oxblood-mahogany / dark rosewood tone (no noisy grey/pale streaks)
    - Smooth satin-rubbed hardwood lacquer roughness (0.43..0.53) so grazing studio
      window light never turns the rails into milky grey plastic!
    """
    rng = make_rng(208848)
    shape = (1024, 2048)
    y, x = np.indices(shape, dtype=np.float32)
    u = x * (2.0 * math.pi / shape[1])
    v = y * (2.0 * math.pi / shape[0])

    # Refined, gentle mahogany cathedral grain arches along U.
    arch = (
        0.18 * np.sin(u + 0.45 * np.sin(v))
        + 0.09 * np.sin(2.0 * u - 0.52 * v + 0.4)
        + 0.04 * np.cos(3.0 * u + v)
    )
    organic_warp = 0.14 * noise(shape, (48, 168), rng) + 0.04 * noise(shape, (16, 56), rng)
    ring_phase = 8.0 * v + 8.0 * (arch + organic_warp)

    ring_s = 0.5 + 0.5 * np.sin(ring_phase)
    latewood = np.power(ring_s, 3.0)
    fine_ring = np.power(0.5 + 0.5 * np.sin(2.0 * ring_phase + 0.8), 3.6)
    ring_pattern = 0.78 * latewood + 0.22 * fine_ring

    long_grain = noise(shape, (5.5, 164), rng)
    fine_fibers = noise(shape, (1.5, 44), rng)
    chatoyancy = noise(shape, (96, 40), rng)
    heartwood = noise(shape, (64, 240), rng)

    # Subtle filled hardwood pores beneath smooth hand-rubbed satin lacquer.
    pore_field = noise(shape, (1.1, 16.0), rng) + 0.22 * noise(shape, (0.85, 6.5), rng)
    pores = np.clip(-(pore_field + 1.65) / 1.30, 0.0, 1.0)
    pores *= 0.35 + 0.65 * (1.0 - latewood)

    height = norm_field(
        -0.28 * ring_pattern
        + 0.18 * fine_fibers
        + 0.12 * long_grain
        - 0.85 * pores
    )

    # Rich deep burgundy-mahogany / rosewood rail finish (matches Joy Q8 official photos)
    # with clear visible grain modulation under TonyMcMapface tonemapping.
    base = np.array([82.0, 34.0, 35.0], dtype=np.float32)
    color = (
        base
        - ring_pattern[:, :, None] * np.array([18.5, 8.0, 7.8], dtype=np.float32)
        + long_grain[:, :, None] * np.array([4.8, 2.0, 1.8], dtype=np.float32)
        + fine_fibers[:, :, None] * np.array([2.5, 1.05, 0.92], dtype=np.float32)
        + chatoyancy[:, :, None] * np.array([3.8, 1.5, 1.3], dtype=np.float32)
        + heartwood[:, :, None] * np.array([5.5, 2.2, 1.8], dtype=np.float32)
        - pores[:, :, None] * np.array([12.0, 5.0, 4.5], dtype=np.float32)
    )

    ao = np.clip(253.0 - 20.0 * pores - 8.0 * ring_pattern + 2.0 * fine_fibers, 226.0, 255.0)
    # Satin-rubbed hardwood lacquer roughness (0.46..0.56) — deep tone, zero harsh glare.
    roughness = np.clip(
        98.0 + 14.0 * pores + 6.0 * ring_pattern - 4.0 * fine_fibers + 2.0 * long_grain,
        88.0, 118.0,
    )

    bake("timber-color", color, "color")
    bake("timber-normal", normals(height, 0.055), "normal")
    bake("timber-orm", orm_map(ao, roughness, 0.0), "data")
    bake("timber-depth", depth_map(height, 1.5, 98.5), "data")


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
    """1024x1024 JOY Q8 warm champagne-tan / light-camel mechanically molded calfskin cowhide.

    Matches joy147.com/newsinfo/106285.html (机械一体模压袋口):
    - Warm light tan / sand-beige molded calfskin leather with fine supple grain
    - Calm matte-satin roughness (0.58..0.76) with zero dusty specular glare
    """
    rng = make_rng(408848)
    shape = (1024, 1024)

    # Fine supple calfskin pebble grain (~72x72 cells -> delicate molded cowhide texture).
    d1, edge, cell_id, n_cells = periodic_voronoi(shape, grid_n=72, jitter=0.42, warp_amp=0.0032, rng=rng)
    cell_var = rng.normal(0.0, 1.0, size=n_cells).astype(np.float32)[cell_id]
    cell_var = gaussian_filter(cell_var, 2.2, mode="wrap")

    pebble_body = 1.0 - np.exp(-np.power(np.maximum(edge, 0.0) / 0.16, 1.28))
    pebble_body = gaussian_filter(pebble_body, 0.95, mode="wrap")
    crown_dome = np.clip(1.0 - np.power(d1 * 0.68, 2.0), 0.0, 1.0)
    crease = np.clip(1.0 - pebble_body, 0.0, 1.0)

    micro_grain = noise(shape, 1.25, rng)
    hide_fold = noise(shape, (36.0, 12.0), rng) * 0.55 + noise(shape, (12.0, 36.0), rng) * 0.45
    pores = np.clip(-(noise(shape, 1.4, rng) + 1.72) / 1.10, 0.0, 1.0)
    pores *= 0.35 + 0.65 * np.clip(crease * 1.4, 0.0, 1.0)
    burnish = 0.60 * noise(shape, 64, rng) + 0.40 * noise(shape, 24, rng)

    relief = 0.72 * norm_field(
        1.10 * pebble_body
        + 0.38 * crown_dome
        + 0.12 * cell_var
        + 0.14 * hide_fold
        + 0.10 * micro_grain
        - 0.32 * pores
    )

    # Authentic JOY Q8 warm light-tan / champagne-sand molded cowhide pocket leather.
    base = np.array([210.0, 189.0, 163.0], dtype=np.float32)
    color = (
        base
        + crown_dome[:, :, None] * np.array([7.0, 6.0, 4.6], dtype=np.float32)
        + burnish[:, :, None] * np.array([2.2, 1.9, 1.5], dtype=np.float32)
        + cell_var[:, :, None] * np.array([2.0, 1.7, 1.3], dtype=np.float32)
        + hide_fold[:, :, None] * np.array([1.8, 1.5, 1.1], dtype=np.float32)
        + micro_grain[:, :, None] * np.array([1.2, 1.0, 0.8], dtype=np.float32)
        - np.power(crease, 0.95)[:, :, None] * np.array([14.0, 12.0, 9.5], dtype=np.float32)
        - pores[:, :, None] * np.array([6.5, 5.5, 4.2], dtype=np.float32)
    )

    ao = np.clip(253.0 - 44.0 * np.power(crease, 0.92) - 12.0 * pores, 198.0, 255.0)
    # Supple matte-satin calfskin (0.58..0.76) — completely eliminates dusty grey glare!
    roughness = np.clip(
        162.0
        - 10.0 * crown_dome
        - 6.0 * burnish
        + 32.0 * np.power(crease, 0.85)
        + 10.0 * pores
        + 3.0 * micro_grain,
        146.0, 196.0,
    )

    bake("pocket-hide-color", color, "color")
    bake("pocket-hide-normal", normals(relief, 0.23), "normal")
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
    """Analytic SDF for the crisp Aramith Tournament TV Pro-Cup (Duramith) '1'."""
    cx = 0.014
    top_y = 0.194
    bot_y = -0.184

    stem = _sd_box(dx, dy, cx, 0.005, 0.043, 0.186) - 0.004
    foot = _sd_box(dx, dy, 0.012, bot_y + 0.022, 0.104, 0.021) - 0.004
    body = _smin(stem, foot, 0.042)
    body = np.maximum(body, bot_y - dy)

    x0 = -0.102
    x1 = cx + 0.012
    t = np.clip((dx - x0) / (x1 - x0), 0.0, 1.0)
    upper_y = 0.124 + (top_y - 0.124) * (0.42 * t + 0.58 * t * t)
    lower_y = 0.086 + (0.148 - 0.086) * (0.35 * t + 0.65 * t * t)

    mid_y = 0.5 * (upper_y + lower_y)
    half_h = 0.5 * (upper_y - lower_y)
    flag_y = np.abs(dy - mid_y) - half_h
    beak_left = (x0 - dx) - 0.28 * (dy - 0.106)
    beak_right = dx - (cx + 0.038)
    flag = np.maximum.reduce((flag_y, beak_left, beak_right, dy - top_y))

    glyph = np.minimum(body, flag)
    return np.maximum(glyph, dy - top_y)


def _smoothstep(edge0: float, edge1: float, x: np.ndarray) -> np.ndarray:
    t = np.clip((x - edge0) / (edge1 - edge0), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def _ball_microfinish(h: int = 1024, w: int = 2048, seed: int = 5017) -> tuple[np.ndarray, np.ndarray]:
    """Original lightly used phenolic finish, sampled on the ball's lat/long UVs.

    Returns 0..1 encoded +Y tangent normals and absolute perceptual roughness.
    Strokes live on the sphere, not a repeating UV tile. All dimensions below
    are angular/art-directed, not measured or extracted from a reference game.
    """
    rng = make_rng(seed)
    lon = (np.arange(w, dtype=np.float32)[None, :] + 0.5) * (2.0 * math.pi / w)
    lat = (0.5 - (np.arange(h, dtype=np.float32)[:, None] + 0.5) / h) * math.pi
    sl, cl, sp, cp = np.sin(lon), np.cos(lon), np.sin(lat), np.cos(lat)
    xyz = np.stack((cp * cl, np.broadcast_to(sp, (h, w)), cp * sl), axis=-1)
    du, dv = 2.0 * math.pi / w, math.pi / h
    polar = _smoothstep(0.045, 0.14, cp)

    clean = 0.065 + 0.006 * np.tanh(
        np.sin(12.0 * xyz[..., 0] + 5.0 * xyz[..., 1] - 9.0 * xyz[..., 2])
        + 0.5 * np.cos(8.0 * xyz[..., 0] - 11.0 * xyz[..., 1] + 14.0 * xyz[..., 2])
    )
    rough4 = clean ** 4
    slope_u = np.zeros((h, w), dtype=np.float32)
    slope_v = np.zeros_like(slope_u)

    # Isotropic, band-limited micro-polish: no low-frequency dents or UV-axis
    # brushing. Different 3D wave directions/frequencies do not repeat at U=1.
    for _ in range(24):
        direction = rng.standard_normal(3).astype(np.float32)
        direction /= np.linalg.norm(direction)
        frequency = rng.uniform(150.0, 420.0)
        phase = rng.uniform(0.0, 2.0 * math.pi)
        along_u = -direction[0] * sl + direction[2] * cl
        along_v = -sp * (direction[0] * cl + direction[2] * sl) + direction[1] * cp
        footprint = ((along_u * du * cp) ** 2 + (along_v * dv) ** 2) / 12.0
        wave = (0.00125 * math.sqrt(2.0 / 24.0)
                * np.cos(frequency * (xyz @ direction) + phase)
                * np.exp(-0.5 * frequency ** 2 * footprint))
        slope_u += wave * along_u
        slope_v += wave * along_v

    # Short, independent curved contacts. Uniform sphere centers and random
    # tangent headings avoid a lat/long grid or a common polishing direction.
    for _ in range(850):
        center_lat = math.asin(rng.uniform(-1.0, 1.0))
        center_lon = rng.uniform(0.0, 2.0 * math.pi)
        heading = rng.uniform(0.0, 2.0 * math.pi)
        half_length = rng.uniform(0.012, 0.040)
        curvature = rng.uniform(-5.0, 5.0)
        width = rng.uniform(0.0012, 0.0023)
        rough_peak = rng.uniform(0.11, 0.155)
        slope_peak = rng.uniform(0.0018, 0.0048)
        east = np.array((-math.sin(center_lon), 0.0, math.cos(center_lon)), dtype=np.float32)
        north = np.array((-math.sin(center_lat) * math.cos(center_lon), math.cos(center_lat),
                          -math.sin(center_lat) * math.sin(center_lon)), dtype=np.float32)
        tangent = math.cos(heading) * east + math.sin(heading) * north
        across = -math.sin(heading) * east + math.cos(heading) * north

        # Bound each stroke by a spherical cap; wrapped column indices let an
        # arc cross the meridian without duplication or a truncated endpoint.
        radius = half_length + abs(curvature) * half_length ** 2 + 5.0 * width + 3.0 * max(du, dv)
        y0 = max(0, math.floor((0.5 - (center_lat + radius) / math.pi) * h - 0.5))
        y1 = min(h, math.ceil((0.5 - (center_lat - radius) / math.pi) * h - 0.5) + 1)
        rows = np.arange(y0, y1)
        if abs(center_lat) + radius >= math.pi * 0.5:
            columns = np.arange(w)
        else:
            reach = math.asin(min(1.0, math.sin(radius) / math.cos(center_lat)))
            x0 = math.floor((center_lon - reach) / du - 0.5)
            x1 = math.ceil((center_lon + reach) / du - 0.5) + 1
            columns = np.arange(x0, x1) % w
        ix = np.ix_(rows, columns)
        points = xyz[ix]
        x, y = points @ tangent, points @ across
        bend = 2.0 * curvature * x
        stretch = np.sqrt(1.0 + bend * bend)
        distance = (y - curvature * x * x) / stretch
        ddx = -bend / stretch - distance * (4.0 * curvature ** 2 * x) / (stretch * stretch)
        ddy = 1.0 / stretch
        local_sl, local_cl = sl[:, columns], cl[:, columns]
        local_sp, local_cp = sp[rows], cp[rows]
        tu = -tangent[0] * local_sl + tangent[2] * local_cl
        tv = -local_sp * (tangent[0] * local_cl + tangent[2] * local_sl) + tangent[1] * local_cp
        bu = -across[0] * local_sl + across[2] * local_cl
        bv = -local_sp * (across[0] * local_cl + across[2] * local_sl) + across[1] * local_cp
        grad_u, grad_v = ddx * tu + ddy * bu, ddx * tv + ddy * bv

        # Approximate a pixel box by its Gaussian variance. Widening the
        # profile AND reducing its amplitude preserves subpixel coverage.
        footprint = ((grad_u * du * local_cp) ** 2 + (grad_v * dv) ** 2) / 12.0
        sigma2 = width * width + footprint
        profile = width / np.sqrt(sigma2) * np.exp(-0.5 * distance * distance / sigma2)
        end_t = np.clip((np.abs(x) / half_length - 0.65) / 0.35, 0.0, 1.0)
        end = 1.0 - end_t * end_t * (3.0 - 2.0 * end_t)
        density = profile * end
        rough4[ix] += density * (rough_peak ** 4 - clean[ix] ** 4)

        # A very shallow groove, never pigment relief. Include the taper's
        # derivative so its ends don't become discontinuous normal stamps.
        depth = slope_peak * width * math.exp(0.5)
        cross_slope = depth * density * distance / sigma2
        end_derivative = -6.0 * end_t * (1.0 - end_t) * np.sign(x) / (0.35 * half_length)
        end_slope = -depth * profile * end_derivative
        slope_u[ix] += cross_slope * grad_u + end_slope * tu
        slope_v[ix] += cross_slope * grad_v + end_slope * tv

    # The UV tangent frame is singular at each pole; fade only these tiny
    # caps to an exactly flat, clean finish, rather than stretching scratches.
    roughness = (0.065 ** 4 + polar * (rough4 - 0.065 ** 4)) ** 0.25
    roughness = np.clip(roughness, 0.055, 0.16)
    slope_u *= polar
    slope_v *= polar
    # Preserve coherent lamp reflections: reduce both polish and groove slopes.
    limit = 0.85 * np.minimum(1.0, 0.0055 / np.maximum(np.hypot(slope_u, slope_v), 1e-8))
    n = np.stack((-slope_u * limit, -slope_v * limit, np.ones((h, w), dtype=np.float32)), axis=-1)
    n /= np.linalg.norm(n, axis=-1, keepdims=True)
    return 0.5 + 0.5 * n, roughness


def balls() -> None:
    """2048x1024 original pigment layout and lightly used polished phenolic finish."""
    h, w = 1024, 2048
    y_idx, x_idx = np.indices((h, w), dtype=np.float32)

    lon = (x_idx + 0.5) * (2.0 * math.pi / w)
    lat = (0.5 - (y_idx + 0.5) / h) * math.pi
    cos_lat = np.cos(lat)
    xyz = np.stack((cos_lat * np.cos(lon), np.sin(lat), cos_lat * np.sin(lon)), axis=-1)

    # Sub-LSB resin tint stays uniform after RGBA8 quantization. The spherical
    # field is continuous at the meridian/poles; no scuffs are drawn in albedo.
    resin_cue = 0.5 * np.sin(5.0 * xyz[..., 0] + 3.0 * xyz[..., 2] + 2.0 * xyz[..., 1])
    resin_one = 0.5 * np.sin(3.0 * xyz[..., 2] - 4.0 * xyz[..., 1] + 0.3)

    sub_offsets = (np.arange(4, dtype=np.float32) + 0.5) / 4.0 - 0.5
    ss_oy, ss_ox = np.meshgrid(sub_offsets, sub_offsets, indexing="ij")
    ss_oy = ss_oy.ravel()
    ss_ox = ss_ox.ravel()

    # --- 1. Six-red-dot cue ball: near-neutral ivory ---
    cue_ivory = np.array([248.0, 246.0, 237.0], dtype=np.float32)
    cue_dot = np.array([204.0, 16.0, 20.0], dtype=np.float32)
    cue = cue_ivory + resin_cue[:, :, None] * np.array([0.30, 0.28, 0.24], dtype=np.float32)

    dot_radius = 0.136
    dot_feather = 0.0045
    max_abs = np.max(np.abs(xyz), axis=-1)
    dot_theta = np.arccos(np.clip(max_abs, -1.0, 1.0))

    cue[dot_theta < dot_radius - 0.015] = cue_dot
    edge_mask = (dot_theta >= dot_radius - 0.015) & (dot_theta <= dot_radius + 0.015)
    ey, ex = np.nonzero(edge_mask)
    if len(ey) > 0:
        cov = np.zeros(len(ey), dtype=np.float32)
        for oy, ox in zip(ss_oy, ss_ox):
            slon = (ex + 0.5 + ox) * (2.0 * math.pi / w)
            slat = (0.5 - (ey + 0.5 + oy) / h) * math.pi
            scl = np.cos(slat)
            smax = np.maximum.reduce((np.abs(scl * np.cos(slon)), np.abs(np.sin(slat)), np.abs(scl * np.sin(slon))))
            stheta = np.arccos(np.clip(smax, -1.0, 1.0))
            # Soft sub-surface phenolic pigment inlay boundary under vitrified skin.
            cov += 1.0 - _smoothstep(dot_radius - dot_feather, dot_radius + dot_feather, stheta)
        cov /= 16.0
        cue[ey, ex] = cue[ey, ex] * (1.0 - cov[:, None]) + cue_dot * cov[:, None]

    bake("cue-ball", cue, "color")

    # --- 2. Original double-ring medallion and serif numeral layout, unchanged ---
    gold_base = np.array([255.0, 195.0, 4.0], dtype=np.float32)
    ivory_rondel = np.array([248.0, 246.0, 237.0], dtype=np.float32)
    ink_dark = np.array([12.0, 11.0, 11.0], dtype=np.float32)
    ring_dark = np.array([14.0, 13.0, 13.0], dtype=np.float32)

    ball = gold_base + resin_one[:, :, None] * np.array([0.30, 0.28, 0.16], dtype=np.float32)

    inner_ivory_r = 0.336
    black_ring_outer = 0.384
    outer_ivory_r = 0.432
    inlay_soft = 0.0028

    for axis in (1.0, -1.0):
        facing = xyz[:, :, 0] * axis
        theta = np.arccos(np.clip(facing, -1.0, 1.0))
        active = theta <= outer_ivory_r + 0.018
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

            # Smooth embedded-resin transitions across outer ivory halo, black ring,
            # inner ivory medallion, and crisp '1' numeral.
            medallion_cov = 1.0 - _smoothstep(outer_ivory_r - inlay_soft, outer_ivory_r + inlay_soft, stheta)
            ring_outer_cov = 1.0 - _smoothstep(black_ring_outer - inlay_soft, black_ring_outer + inlay_soft, stheta)
            ring_inner_cov = _smoothstep(inner_ivory_r - inlay_soft, inner_ivory_r + inlay_soft, stheta)
            ring_cov = ring_outer_cov * ring_inner_cov

            # Bevy Sphere::uv maps sin(lat) -> world Z and cos(lat)*sin(lon) -> world Y (up).
            sdx = -sy * axis
            sdy = sz
            num_sd = _sd_serif_one(sdx, sdy)
            num_cov = (1.0 - _smoothstep(-0.0022, 0.0022, num_sd)) * (1.0 - ring_inner_cov)

            sample = base_px * (1.0 - medallion_cov[:, None]) + ivory_rondel * medallion_cov[:, None]
            sample = sample * (1.0 - ring_cov[:, None]) + ring_dark * ring_cov[:, None]
            sample = sample * (1.0 - num_cov[:, None]) + ink_dark * num_cov[:, None]
            accum += sample

        ball[ay, ax] = accum / 16.0

    bake("one-ball", ball, "color")

    # Pigments never enter this shared finish. G is absolute roughness and
    # expects StandardMaterial.perceptual_roughness = 1.0, not a multiplier.
    ball_normal, ball_rough = _ball_microfinish(h, w)
    bake("ball-normal", ball_normal, "normal16")
    bake("ball-orm", orm_map(np.full((h, w), 255.0, dtype=np.float32), ball_rough * 255.0), "ball-orm")


def cue() -> None:
    """Burnished carbon shaft, pressed chalk and longitudinally brushed hardware."""
    rng = make_rng(3519)
    shape = (1024, 256)
    fibres = noise(shape, (24.0, 0.61), rng)
    lap = noise(shape, (72.0, 6.0), rng)
    sanded = noise(shape, (0.75, 13.0), rng)
    finish = noise(shape, (1.2, 1.5), rng)
    carbon = 2.3 * fibres + 1.8 * lap + 0.85 * sanded + 1.1 * finish
    tint = np.array([41.0, 45.0, 48.0], dtype=np.float32)
    bake("graphite-color", tint + carbon[:, :, None], "color")
    relief = fibres + 0.35 * sanded + 0.25 * finish
    bake("graphite-normal", normals(relief, 0.026), "normal")
    bake("graphite-orm", orm_map(252 + fibres, 99 + 7*fibres + 5*lap + 4*sanded), "data")

    # A chalked tip has tiny pits in the leather where powder has worn away.
    shape = (128, 512)
    grain = noise(shape, (0.9, 1.0), rng)
    powder = noise(shape, (3.1, 6.8), rng) + 0.68 * grain
    worn = np.clip((-powder - 0.9) * 0.55, 0., 1.)
    dye = np.array([49., 100., 126.]) + grain[:, :, None] * np.array([8., 13., 15.])
    chalk = dye + (np.array([62., 43., 30.]) - dye) * worn[:, :, None]
    bake("chalk-color", chalk, "color")
    bake("chalk-normal", normals(grain - worn, 0.18), "normal")

    turning = noise(shape, (0.65, 18.0), rng)
    hairline = noise(shape, (1.5, 5.), rng)
    roughness = 74. + 8. * turning + 3. * hairline
    bake("satin-orm", orm_map(253 + hairline, roughness, 235.), "data")
    bake("satin-normal", normals(turning + 0.38 * hairline, 0.019), "normal")


def carpet() -> None:
    """1024x1024 medium dove-grey woven commercial loop-pile billiard-gallery carpet tiles + depth."""
    rng = make_rng(6006)
    shape = (1024, 1024)
    y, x = np.indices(shape, dtype=np.float32)
    u = x * (2.0 * math.pi / shape[1])
    v = y * (2.0 * math.pi / shape[0])

    # Crisp modular 58 cm carpet tile seams.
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

    # Refined medium architectural dove-grey / heathered slate carpet.
    base = np.array([124.0, 127.0, 132.0], dtype=np.float32)
    color = (
        base
        + pile_h[:, :, None] * np.array([5.6, 5.8, 6.0], dtype=np.float32)
        + tuft_grain[:, :, None] * np.array([3.4, 3.5, 3.6], dtype=np.float32)
        + heather_subtle[:, :, None] * np.array([2.6, 2.7, 2.8], dtype=np.float32)
        + tile_tone[:, :, None] * np.array([2.0, 2.1, 2.2], dtype=np.float32)
        - seam[:, :, None] * np.array([26.0, 27.0, 28.0], dtype=np.float32)
        - seam_core[:, :, None] * np.array([11.0, 11.5, 12.0], dtype=np.float32)
    )

    ao = np.clip(248.0 - 38.0 * loop_valley - 62.0 * seam, 160.0, 255.0)
    roughness = np.clip(236.0 + 12.0 * loop_valley + 10.0 * seam - 8.0 * loop_crown, 222.0, 252.0)

    bake("carpet", color, "color")
    bake("carpet-normal", normals(height, 0.60), "normal")
    bake("carpet-orm", orm_map(ao, roughness, 0.0), "data")
    bake("carpet-depth", depth_map(height, 1.5, 98.5), "data")


def plaster() -> None:
    """512x512 light off-white / pale mineral-grey Venetian architectural plaster walls."""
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

    # Refined architectural white-grey / gallery alabaster lime plaster (never clipped pure white).
    base = np.array([224.0, 226.0, 229.0], dtype=np.float32)
    color = (
        base
        + cloud_broad[:, :, None] * np.array([3.8, 3.9, 4.1], dtype=np.float32)
        + cloud_med[:, :, None] * np.array([2.4, 2.5, 2.6], dtype=np.float32)
        + trowel[:, :, None] * np.array([2.2, 2.3, 2.4], dtype=np.float32)
        + mineral_grit[:, :, None] * np.array([1.7, 1.8, 1.9], dtype=np.float32)
        - pits[:, :, None] * np.array([5.5, 5.8, 6.0], dtype=np.float32)
    )

    ao = np.clip(250.0 + 3.5 * mineral_grit - 12.0 * pits - 3.5 * np.clip(-trowel, 0.0, 2.0), 226.0, 255.0)
    roughness = np.clip(
        228.0 - 10.0 * trowel_burnish + 5.0 * mineral_grit + 5.5 * pits,
        210.0, 246.0,
    )

    bake("plaster-color", color, "color")
    bake("plaster-normal", normals(height, 0.21), "normal")
    bake("plaster-orm", orm_map(ao, roughness, 0.0), "data")


def oak() -> None:
    """1024x1024 staggered pale weathered grey-ash architectural planks (grain along U)."""
    rng = make_rng(8008)
    shape = (1024, 1024)
    h, w = shape
    y, x = np.indices(shape, dtype=np.float32)

    # 6 staggered hardwood planks across V (~14 cm plank width at 0.84 m tile),
    # with staggered cross-grain butt joints along U.
    n_rows = 6
    row_f = y * (n_rows / h)
    row_idx = np.floor(row_f).astype(np.int32) % n_rows
    row_local = row_f - np.floor(row_f)

    butt_offsets = np.array([0.14, 0.58, 0.31, 0.79, 0.45, 0.88], dtype=np.float32)
    u_norm = x / w
    u_shifted = (u_norm - butt_offsets[row_idx]) % 1.0
    col_idx = (u_norm >= butt_offsets[row_idx]).astype(np.int32)
    plank_id = row_idx * 2 + col_idx

    # Subtle v-groove seams between planks (longitudinal + staggered butt joints).
    dist_row_edge = np.minimum(row_local, 1.0 - row_local) * (h / n_rows)
    dist_butt_edge = np.minimum(u_shifted, 1.0 - u_shifted) * w
    seam_long = np.exp(-np.power(dist_row_edge / 2.2, 2.0))
    seam_butt = np.exp(-np.power(dist_butt_edge / 1.9, 2.0))
    seam = np.maximum(seam_long, 0.85 * seam_butt)

    # Per-plank random grain shift and natural tonal variation.
    plank_shift_u = rng.uniform(0.0, 2.0 * math.pi, size=n_rows * 2).astype(np.float32)[plank_id]
    plank_shift_v = rng.uniform(0.0, 2.0 * math.pi, size=n_rows * 2).astype(np.float32)[plank_id]
    plank_tone_val = rng.uniform(-1.0, 1.0, size=n_rows * 2).astype(np.float32)[plank_id]
    plank_warmth = rng.uniform(-1.0, 1.0, size=n_rows * 2).astype(np.float32)[plank_id]

    u = x * (2.0 * math.pi / w) + plank_shift_u
    v = y * (2.0 * math.pi / h) + plank_shift_v

    drift = (
        0.15 * np.sin(u + 0.5 * np.sin(v))
        + 0.06 * np.sin(2.0 * u - 0.6 * v)
        + 0.13 * noise(shape, (24, 96), rng)
    )
    ring_phase = 14.0 * (v + drift)
    latewood = np.power(0.5 + 0.5 * np.sin(ring_phase), 2.9)
    secondary = np.power(0.5 + 0.5 * np.sin(2.0 * ring_phase + 0.6), 3.4)
    rings = 0.76 * latewood + 0.24 * secondary

    fibers_long = noise(shape, (3.2, 76), rng)
    fibers_fine = noise(shape, (1.1, 22), rng)
    board_flow = noise(shape, (44, 120), rng)

    pore_raw = noise(shape, (0.95, 10.5), rng) + 0.25 * noise(shape, (0.75, 4.4), rng)
    pores = np.clip(-(pore_raw + 1.48) / 1.25, 0.0, 1.0)
    pores *= 0.38 + 0.62 * (1.0 - latewood)

    rays = np.clip(noise(shape, (2.4, 24.0), rng) - 1.55, 0.0, 1.4)

    height = norm_field(
        -0.38 * rings
        + 0.26 * fibers_fine
        + 0.16 * fibers_long
        - 1.55 * pores
        - 2.60 * seam
    )

    # Modern Nordic/architectural pale weathered grey-ash timber planks.
    base = np.array([164.0, 165.0, 166.0], dtype=np.float32)
    color = (
        base
        + plank_tone_val[:, :, None] * np.array([10.5, 10.6, 10.8], dtype=np.float32)
        + plank_warmth[:, :, None] * np.array([2.6, 1.2, -1.6], dtype=np.float32)
        - rings[:, :, None] * np.array([24.0, 24.5, 25.0], dtype=np.float32)
        + fibers_long[:, :, None] * np.array([7.0, 7.1, 7.2], dtype=np.float32)
        + fibers_fine[:, :, None] * np.array([3.8, 3.9, 4.0], dtype=np.float32)
        + board_flow[:, :, None] * np.array([5.2, 5.3, 5.4], dtype=np.float32)
        + rays[:, :, None] * np.array([9.5, 9.6, 9.6], dtype=np.float32)
        - pores[:, :, None] * np.array([28.0, 28.5, 29.0], dtype=np.float32)
        - seam[:, :, None] * np.array([66.0, 67.0, 68.0], dtype=np.float32)
    )

    ao = np.clip(250.0 - 52.0 * pores - 14.0 * rings - 96.0 * seam + 4.0 * fibers_fine, 132.0, 255.0)
    roughness = np.clip(
        128.0 + 28.0 * pores + 12.0 * rings + 52.0 * seam - 8.0 * fibers_fine + 4.0 * fibers_long,
        108.0, 204.0,
    )

    bake("oak-color", color, "color")
    bake("oak-normal", normals(height, 0.44), "normal")
    bake("oak-orm", orm_map(ao, roughness, 0.0), "data")


def upholstery() -> None:
    """512x512 light-to-mid heathered grey architectural wool banquette upholstery."""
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

    # Refined heathered cool dove-grey woven architectural fabric.
    base = np.array([150.0, 153.0, 158.0], dtype=np.float32)
    warp_tint = (warp_top - 0.5)[:, :, None] * np.array([12.0, 12.2, 12.6], dtype=np.float32)
    color = (
        base
        + warp_tint
        + crown[:, :, None] * np.array([10.0, 10.2, 10.5], dtype=np.float32)
        + slub[:, :, None] * np.array([4.0, 4.1, 4.2], dtype=np.float32)
        + macro[:, :, None] * np.array([3.6, 3.7, 3.8], dtype=np.float32)
        - np.power(crevice, 0.9)[:, :, None] * np.array([34.0, 35.0, 36.0], dtype=np.float32)
    )

    ao = np.clip(250.0 - 58.0 * np.power(crevice, 0.9), 186.0, 255.0)
    roughness = np.clip(
        214.0 + 26.0 * np.power(crevice, 0.9) - 9.0 * crown + 4.0 * slub,
        200.0, 240.0,
    )

    bake("upholstery-color", color, "color")
    bake("upholstery-normal", normals(height, 0.46), "normal")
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
        ("cue", cue),
        ("carpet", carpet),
        ("plaster", plaster),
        ("oak", oak),
        ("upholstery", upholstery),
    ]
    requested = set(sys.argv[1:])
    for label, fn in steps:
        if requested and label not in requested:
            continue
        ts = time.perf_counter()
        fn()
        print(f"baked {label:10s} in {time.perf_counter() - ts:.2f}s")
    print(f"total bake time: {time.perf_counter() - t0:.2f}s")


if __name__ == "__main__":
    main()
