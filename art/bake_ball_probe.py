"""Bake ball-only room specular and diffuse probes; no external images or scene imports.

    python -B art/bake_ball_probe.py
    python -B -m unittest discover -s art -p test_ball_probe.py

Sampling contract:
* World-space origin (0, 0.826575, 0), box (-4.6, 0, -3.8)..(4.6, 3.55, 3.8).
* Linear Rec.709 RGB, absolute scene radiance in cd/m^2. Do NOT multiply by
  the shared EnvironmentMapLight intensity, exposure, or an extra pi factor.
  Fresnel/BRDF response and exposure remain the ball shader's responsibility.
* KTX faces +X,-X,+Y,-Y,+Z,-Z, top-down rows. face_directions already applies
  world -> cube (x, y, -z); the shader must apply that flip exactly once to the
  box-projected reflection (specular) or world normal (diffuse). The main world
  -Z windows therefore occupy KTX face +Z.
* Specular: full RGBA16F/Zstd mip chain; roughness = mip / (level_count - 1).
  Mip 0 has 2x2 analytic coverage. Other mips use the shared GGX/Smith sampling
  kernel, with V=N, and an area-filtered direction atlas to bound bake time.
* Diffuse: 32x32, one RGBA16F/Zstd level, irradiance/pi from the same room.
  Cosine-weighted samples have normalized weights: E/pi = mean(L), matching
  Bevy compute_radiances. No extra cosine or pi, exposure, or synthetic cloth
  bounce is baked into either map.

Coordinates follow studio.rs, not the shared probe's angular light panels.
Shallow wall details are flattened onto the room box for box-projected lookup.
Only architectural surfaces and windows are present: no luminaires, emissive
coves, fixture silhouettes, table, balls, or green cloth/bounce band.
"""

import argparse
import math
import time
from pathlib import Path

import numpy as np
from bake_studio_probe import (
    face_directions,
    hemisphere_samples,
    smoothstep,
    write_cubemap,
)

PROBE_ORIGIN = np.array((0.0, 0.826575, 0.0), dtype=np.float32)
BOX_MIN = np.array((-4.6, 0.0, -3.8), dtype=np.float32)
BOX_MAX = np.array((4.6, 3.55, 3.8), dtype=np.float32)
OUTPUT = Path(__file__).resolve().parents[1] / 'assets/studio/ball-room-specular.ktx2'
DIFFUSE_OUTPUT = OUTPUT.with_name('ball-room-diffuse.ktx2')
DIFFUSE_SIZE = 32
LUMA = np.array((0.2126, 0.7152, 0.0722), dtype=np.float32)
PLASTER = (1.008, 1.0, 0.990)
WOOD = (1.055, 1.0, 0.930)
DAYLIGHT = (0.985, 1.0, 1.025)


def color(luminance, tint=(1.0, 1.0, 1.0)):
    """Tint without changing photometric luminance (all values stay linear)."""
    tint = np.asarray(tint, dtype=np.float32)
    return np.asarray(luminance, dtype=np.float32)[..., None] * (tint / (tint @ LUMA))


def room_hit(directions):
    """Exit points/axis of rays from the fixed interior origin; no Z flip here."""
    directions = np.asarray(directions, dtype=np.float32)
    if (directions.shape[-1:] != (3,) or not np.isfinite(directions).all()
            or np.any(np.all(directions == 0, axis=-1))):
        raise ValueError('directions must be finite, nonzero XYZ vectors')
    planes = np.where(directions >= 0, BOX_MAX, BOX_MIN)
    exits = np.full_like(directions, np.inf)
    np.divide(planes - PROBE_ORIGIN, directions, out=exits, where=directions != 0)
    axis = np.argmin(exits, axis=-1)
    distance = np.min(exits, axis=-1)
    return PROBE_ORIGIN + directions * distance[..., None], axis


def _window(rgb, wall, u, y, left, right, bottom, top, mullions, transoms=(), gain=1.0):
    opening = wall & (u >= left) & (u <= right) & (y >= bottom) & (y <= top)
    # Sky above a distant, stepped masonry silhouette in the lowest panes.
    # This breaks up glazing without inventing luminous rectangles in midair.
    sky = (445.0 + 365.0 * smoothstep(0.60, 3.02, y[opening]))
    sky *= 0.97 + 0.03 * np.cos(u[opening] * 0.73)
    horizon = 0.98 + 0.13 * (np.floor((u[opening] + 4.6) / 1.15) % 3)
    masonry = 105.0 + 42.0 * smoothstep(0.56, 1.30, y[opening])
    rgb[opening] = color(gain * np.where(y[opening] < horizon, masonry, sky), DAYLIGHT)
    frame = opening & ((u < left + 0.038) | (u > right - 0.038)
                       | (y < bottom + 0.038) | (y > top - 0.038))
    for center in mullions:
        frame |= opening & (np.abs(u - center) < 0.014)
    for height in transoms:
        frame |= opening & (np.abs(y - height) < 0.014)
    rgb[frame] = color(2.6 + 0.6 * smoothstep(bottom, top, y[frame]))


def _slats(rgb, wall, u, y, left, right, bottom, top, first, pitch, count, width):
    backing = wall & (u >= left) & (u <= right) & (y >= bottom) & (y <= top)
    rgb[backing] = color(6.0)
    index = np.rint((u - first) / pitch)
    distance = np.abs(u - (first + index * pitch))
    slat = (backing & (index >= 0) & (index < count) & (distance < width * 0.5)
            & (y > bottom + 0.020) & (y < top - 0.040))
    bevel = 1.0 - 0.25 * smoothstep(width * 0.32, width * 0.50, distance[slat])
    rgb[slat] = color((25.0 + 6.0 * smoothstep(bottom, top, y[slat])) * bevel, WOOD)


def _panel(rgb, wall, u, y, cx, cy, width, height):
    du, dy = np.abs(u - cx), np.abs(y - cy)
    panel = wall & (du <= width * 0.5) & (dy <= height * 0.5)
    rgb[panel] = color(3.0)
    inner = panel & (du < width * 0.5 - 0.028) & (dy < height * 0.5 - 0.028)
    rgb[inner] = color(7.5)
    span = (width - 0.056) * 0.8
    for center in np.linspace(cx - span * 0.5, cx + span * 0.5, 7):
        rib = inner & (np.abs(u - center) < 0.018) & (dy < (height - 0.056) * 0.45)
        rgb[rib] = color(26.0, WOOD)
    rgb[inner & (dy < 0.005)] = color(19.0)
    # The source panel's cove emitter is deliberately absent.


def room_radiance(directions):
    """Original, deterministic room surfaces in absolute linear cd/m^2."""
    points, axis = room_hit(directions)
    shape = points.shape
    x, y, z = points.reshape(-1, 3).T
    axis = axis.reshape(-1)
    wall = axis != 1
    north = (axis == 2) & (z < 0)
    south = (axis == 2) & (z > 0)
    east = (axis == 0) & (x > 0)
    west = (axis == 0) & (x < 0)
    daylight = (3.8 - z) / 7.6
    rgb = color(25.0 + 14.0 * daylight + 5.0 * smoothstep(0.8, 3.55, y), PLASTER)

    dado = wall & (y < 0.79)
    rgb[dado] = color(16.0 + 6.0 * daylight[dado], (0.985, 1.0, 1.020))
    rgb[wall & (y < 0.095)] = color(3.0)
    rgb[wall & (y >= 0.785) & (y < 0.796)] = color(29.0)
    rgb[wall & (y >= 0.796) & (y < 0.836)] = color(24.0, WOOD)

    # North window wall: three 2.10 m bays, central mullions, 2.38 m transom.
    for left, right in ((-3.45, -1.35), (-1.05, 1.05), (1.35, 3.45)):
        _window(rgb, north, x, y, left, right, 0.56, 3.02,
                ((left + right) * 0.5,), (2.38,))
    rgb[north & (y >= 0.56) & (y < 0.602)] = color(29.0, WOOD)

    _slats(rgb, east, z, y, -3.05, -0.41, 0.83, 3.05, -2.94, 0.073, 34, 0.042)
    _slats(rgb, west, z, y, -1.65, 1.65, 0.85, 2.07, -1.52, 0.074, 42, 0.044)
    # The real west wall has a high window, not a mirrored copy of the north bays.
    _window(rgb, west, z, y, -2.1, 2.1, 2.22, 2.98, (-0.70, 0.70), gain=0.78)

    # East banquette: two backs, continuous seat and two separated support legs.
    bench = east & (z >= -2.82) & (z <= -0.64)
    rgb[bench & (y >= 0.333) & (y < 0.417)] = color(19.0, WOOD)
    seat = bench & (y >= 0.417) & (y < 0.50)
    rgb[seat] = color(11.0 + 2.0 * daylight[seat])
    for center in (-2.24, -1.22):
        back = east & (np.abs(z - center) < 0.48) & (y >= 0.50) & (y < 0.82)
        rgb[back] = color(8.0 + 3.0 * smoothstep(0.50, 0.82, y[back]))
    for center in (-2.60, -0.86):
        rgb[east & (np.abs(z - center) < 0.034) & (y < 0.333)] = color(4.5)

    _panel(rgb, east, z, y, 0.48, 1.62, 1.04, 1.08)
    for center in (-1.55, 1.55):
        _panel(rgb, south, x, y, center, 1.78, 1.02, 1.16)
    for height in (0.18, 1.24):
        rgb[east & (np.abs(z - 1.92) < 0.41) & (np.abs(y - height) < 0.036)] = color(25.0, WOOD)
    for center in (1.69, 1.84, 1.99, 2.14):
        cue = east & (np.abs(z - center) < 0.012) & (y >= 0.21) & (y < 1.66)
        rgb[cue] = color(np.where(y[cue] < 0.73, 7.0, 35.0), WOOD)
    rgb[wall & (np.abs(x) > 4.46) & (np.abs(z) > 3.66)] = color(3.2)

    floor = (axis == 1) & (y < 1.0)
    rgb[floor] = color(10.0 + 3.0 * daylight[floor], WOOD)
    board_row = np.floor(z / 0.18)
    joint = ((z % 0.18 < 0.006) | ((x + (board_row % 2) * 0.72) % 1.44 < 0.009))
    rgb[floor & joint] = color(5.5, WOOD)
    carpet = floor & (np.abs(x) <= 2.50) & (np.abs(z) <= 1.775)
    rgb[carpet] = color(7.0 + 2.0 * daylight[carpet], (0.995, 1.0, 1.010))
    border = floor & (((np.abs(np.abs(x) - 2.50) < 0.011) & (np.abs(z) < 1.786))
                      | ((np.abs(np.abs(z) - 1.775) < 0.011) & (np.abs(x) < 2.511)))
    rgb[border] = color(18.0)

    ceiling = (axis == 1) & (y > 1.0)
    rgb[ceiling] = color(14.0 + 4.0 * daylight[ceiling])
    coffer = ceiling & (np.abs(x) < 2.8) & (np.abs(z) < 2.1)
    rgb[coffer] = color(18.0 + 4.0 * daylight[coffer])
    reveal = ceiling & (((np.abs(np.abs(x) - 2.8) < 0.035) & (np.abs(z) < 2.135))
                       | ((np.abs(np.abs(z) - 2.1) < 0.035) & (np.abs(x) < 2.835)))
    rgb[reveal] = color(7.0)
    return rgb.reshape(shape).astype(np.float32, copy=False)


def _check_deadline(deadline):
    if deadline is not None and time.monotonic() >= deadline:
        raise TimeoutError('ball probe bake exceeded its time budget; output was not written')


def analytic_cubemap(size, deadline=None):
    directions = face_directions(size * 2)
    result = np.empty((6, size, size, 3), dtype=np.float32)
    for face in range(6):
        for start in range(0, size * 2, 64):
            _check_deadline(deadline)
            rgb = room_radiance(directions[face, start:start + 64])
            rows = rgb.shape[0] // 2
            result[face, start // 2:start // 2 + rows] = rgb.reshape(rows, 2, size, 2, 3).mean(axis=(1, 3))
    return result


class DirectionAtlas:
    """Periodic longitude, clamped poles, solid-angle-weighted source mips.

    The convolution never clamps to individual cube faces, so filter footprints
    cross all cube edges. Source LOD covers each GGX sample's solid angle rather
    than repeatedly querying thin frames with isolated point samples.
    """

    def __init__(self, image):
        self.levels = [np.asarray(image, dtype=np.float32)]
        while self.levels[-1].shape[0] > 1:
            image = self.levels[-1]
            height, width = image.shape[:2]
            area = np.sin((np.arange(height, dtype=np.float32) + 0.5) * (math.pi / height))
            pairs = image.reshape(height // 2, 2, width // 2, 2, 3).mean(axis=3)
            weighted = pairs * area.reshape(height // 2, 2, 1, 1)
            self.levels.append(weighted.sum(axis=1) / area.reshape(-1, 2).sum(axis=1)[:, None, None])

    @classmethod
    def from_room(cls, height, deadline=None):
        width = height * 2
        phi = ((np.arange(width, dtype=np.float32) + 0.5) / width - 0.5) * (2 * math.pi)
        image = np.empty((height, width, 3), dtype=np.float32)
        for start in range(0, height, 32):
            _check_deadline(deadline)
            theta = (np.arange(start, min(start + 32, height), dtype=np.float32) + 0.5) * (math.pi / height)
            directions = np.empty((len(theta), width, 3), dtype=np.float32)
            directions[..., 0] = np.sin(theta)[:, None] * np.sin(phi)
            directions[..., 1] = np.cos(theta)[:, None]
            directions[..., 2] = np.sin(theta)[:, None] * np.cos(phi)
            image[start:start + len(theta)] = room_radiance(directions)
        return cls(image)

    def sample(self, directions, level=0):
        """Bilinear lookup of unit world directions (no cube-space Z flip)."""
        image = self.levels[level]
        height, width = image.shape[:2]
        u = (np.arctan2(directions[..., 0], directions[..., 2]) / (2 * math.pi) + 0.5) * width - 0.5
        v = np.clip(np.arccos(np.clip(directions[..., 1], -1.0, 1.0)) * (height / math.pi) - 0.5, 0, height - 1)
        x0, y0 = np.floor(u).astype(np.int32), np.floor(v).astype(np.int32)
        fx, fy = (u - x0)[..., None].astype(np.float32), (v - y0)[..., None].astype(np.float32)
        x1, y1 = (x0 + 1) % width, np.minimum(y0 + 1, height - 1)
        x0 %= width
        a, b = image[y0, x0], image[y1, x0]
        a = a + fx * (image[y0, x1] - a)
        b = b + fx * (image[y1, x1] - b)
        return a + fy * (b - a)


def prefilter(directions, roughness, atlas, sample_count=256, deadline=None):
    """Normalized GGX/Smith convolution using the shared perceptual-roughness law."""
    if not 0.0 < roughness <= 1.0:
        raise ValueError('prefilter roughness must be in (0, 1]')
    if sample_count < 2 or sample_count & (sample_count - 1):
        raise ValueError('the shared Hammersley sequence needs a power-of-two sample count')
    samples, weights = hemisphere_samples(sample_count, roughness)
    half_cos2 = (samples[:, 2] + 1.0) * 0.5
    alpha2 = roughness ** 4
    # p(L)=D(H)/4 when V=N. Use the mean source texel solid angle; exact latitude
    # variation is unnecessary for the low-frequency, non-emissive floor/ceiling.
    sample_area = 4 * math.pi * (1.0 + (alpha2 - 1.0) * half_cos2) ** 2 / (sample_count * alpha2)
    height, width = atlas.levels[0].shape[:2]
    texel_area = 4 * math.pi / (height * width)
    lod = np.clip(np.rint(0.5 * np.log2(sample_area / texel_area)), 0, len(atlas.levels) - 1).astype(np.int32)
    groups = [(int(level), samples[lod == level], weights[lod == level]) for level in np.unique(lod)]
    flat = directions.reshape(-1, 3)
    result = np.empty_like(flat)
    for start in range(0, len(flat), 512):
        _check_deadline(deadline)
        n = flat[start:start + 512]
        tx = np.stack((n[:, 2], np.zeros(len(n), dtype=np.float32), -n[:, 0]), axis=-1)
        length = np.linalg.norm(tx, axis=-1, keepdims=True)
        np.divide(tx, length, out=tx, where=length > 1e-7)
        tx[length[:, 0] <= 1e-7] = (1.0, 0.0, 0.0)
        # A world-space frame, never a face-local frame: identical edge directions
        # have identical quadrature on either side of every cubemap boundary.
        frame = np.stack((tx, np.cross(n, tx), n), axis=-2)
        total = np.zeros_like(n)
        for level, local, weight in groups:
            radiance = atlas.sample(local @ frame, level)
            total += np.einsum('nsc,s->nc', radiance, weight)
        result[start:start + len(n)] = total
    return result.reshape(directions.shape)


def diffuse_convolution(directions, radiance=room_radiance, sample_count=2048, deadline=None):
    """Cosine-weighted hemisphere mean: E/pi, not E or GGX at roughness 1.

    With p(omega) = cos(theta)/pi the integrand's cosine and pi cancel the
    sampling PDF. The shared sample weights sum to one, preserving constant
    radiance exactly (up to float roundoff). Use the analytic room directly;
    at 32x32 no additional source blur or shared-probe color is needed.
    """
    if sample_count < 2 or sample_count & (sample_count - 1):
        raise ValueError('the shared Hammersley sequence needs a power-of-two sample count')
    samples, weights = hemisphere_samples(sample_count, None)
    flat = directions.reshape(-1, 3)
    result = np.empty_like(flat)
    for start in range(0, len(flat), 64):
        _check_deadline(deadline)
        n = flat[start:start + 64]
        tx = np.stack((n[:, 2], np.zeros(len(n), dtype=np.float32), -n[:, 0]), axis=-1)
        length = np.linalg.norm(tx, axis=-1, keepdims=True)
        np.divide(tx, length, out=tx, where=length > 1e-7)
        tx[length[:, 0] <= 1e-7] = (1.0, 0.0, 0.0)
        frame = np.stack((tx, np.cross(n, tx), n), axis=-2)
        result[start:start + len(n)] = np.einsum('nsc,s->nc', radiance(samples @ frame), weights)
    return result.reshape(directions.shape)


def bake(size=512, max_seconds=110.0, progress=False):
    """Build the unchanged specular mip chain; main also bakes diffuse."""
    if size < 2 or size > 1024 or size & (size - 1):
        raise ValueError('size must be a power of two in [2, 1024]')
    if not math.isfinite(max_seconds) or max_seconds <= 0:
        raise ValueError('max_seconds must be positive and finite')
    deadline = time.monotonic() + max_seconds
    last = int(math.log2(size))
    maps = [analytic_cubemap(size, deadline)]
    if progress:
        print(f'mip 0: {size}x{size}, analytic 2x2 coverage', flush=True)
    atlas = DirectionAtlas.from_room(size * 2, deadline)
    for mip in range(1, last + 1):
        count = min(1024, 128 << (mip - 1))
        maps.append(prefilter(face_directions(size >> mip), mip / last, atlas, count, deadline))
        if progress:
            print(f'mip {mip}: {size >> mip}x{size >> mip}, roughness {mip / last:.6f}, {count} GGX samples', flush=True)
    _check_deadline(deadline)
    return maps


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--size', type=int, choices=(512, 1024), default=512)
    parser.add_argument('--max-seconds', type=float, default=110.0, help='combined compute budget; timeout leaves the previous assets untouched')
    args = parser.parse_args()
    start = time.monotonic()
    maps = bake(args.size, args.max_seconds, progress=True)
    deadline = start + args.max_seconds
    diffuse = diffuse_convolution(face_directions(DIFFUSE_SIZE), deadline=deadline)
    _check_deadline(deadline)
    print(f'diffuse: {DIFFUSE_SIZE}x{DIFFUSE_SIZE}, normalized cosine hemisphere, 2048 samples', flush=True)
    # Finish both convolutions before replacing either previous asset.
    for output, levels in ((OUTPUT, maps), (DIFFUSE_OUTPUT, [diffuse])):
        write_cubemap(output, levels)
        luminance = levels[0] @ LUMA
        print(f'{output.name}: {len(levels)} levels, {output.stat().st_size:,} bytes; '
              f'base luminance {luminance.min():.2f}..{luminance.max():.2f} cd/m^2')
    print(f'baked specular + diffuse in {time.monotonic() - start:.2f}s')


if __name__ == '__main__':
    main()
