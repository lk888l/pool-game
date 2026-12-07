"""Bake the training room's high-contrast HDR reflected light. Run with Python, NumPy and zstandard.

Linear RGB is relative to the EnvironmentMapLight intensity in cd/m². A deeply
grounded architectural ceiling, crisp twin overhead luminaire specular bars,
warm architectural wall washers, a walnut/oak dado horizon, a subtle green baize
table bounce band, and a dark slate lower hemisphere form rich reflections for
phenolic resin balls, lacquered walnut rails, and brushed champagne-gold legs.
"""

import math
import struct
from pathlib import Path

import numpy as np
import zstandard


OUTPUT = Path(__file__).resolve().parents[1] / 'assets' / 'studio'
SPECULAR_SIZE = 512
DIFFUSE_SIZE = 32


def unit(a):
    a = np.asarray(a, dtype=np.float32)
    return a / np.linalg.norm(a, axis=-1, keepdims=True)


def smoothstep(low, high, value):
    t = np.clip((value - low) / (high - low), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def wall_bounce(directions, axis, half_width, half_height):
    """A feathered rectangle in the tangent plane of the upward-lit plaster."""
    axis = unit(np.array(axis, dtype=np.float32))
    right = unit(np.cross(np.array([0.0, 1.0, 0.0], dtype=np.float32), axis))
    up = np.cross(axis, right)
    proj = directions @ axis
    depth = np.maximum(proj, np.float32(0.001))
    u = np.abs(directions @ right) / (depth * half_width)
    v = np.abs(directions @ up) / (depth * half_height)
    edge = np.power(u ** 4 + v ** 4, np.float32(0.25))
    return (1.0 - smoothstep(0.48, 1.32, edge)) * (proj > 0)


def overhead_strip(directions, z_offset, half_x, half_z, softness=0.22):
    """Crisp overhead tournament luminaire reflection strip on the ceiling plane."""
    y = directions[..., 1]
    depth = np.maximum(y, np.float32(0.001))
    # Luminaire sits ~1.58m above the playing bed; normalize angular projection.
    u = np.abs(directions[..., 0]) / (depth * half_x)
    v = np.abs(directions[..., 2] / depth - z_offset) / half_z
    edge = np.power(u ** 6 + v ** 6, np.float32(1.0 / 6.0))
    return (1.0 - smoothstep(1.0 - softness, 1.0 + softness, edge)) * (y > 0.12)


def overhead_canopy(directions, half_x, half_z):
    """Soft studio canopy bounce elongated along the tournament luminaire axis."""
    y = directions[..., 1]
    depth = np.maximum(y, np.float32(0.001))
    u = np.abs(directions[..., 0]) / (depth * half_x)
    v = np.abs(directions[..., 2]) / (depth * half_z)
    edge = np.power(u ** 4 + v ** 4, np.float32(0.25))
    return (1.0 - smoothstep(0.45, 1.45, edge)) * (y > 0)


def room(directions, include_fixture_bars=True):
    x = directions[..., 0]
    height = directions[..., 1]

    # High-contrast dark billiard-club architectural envelope: deep blacks make
    # clearcoat walnut, phenolic resin balls, and champagne gold truly gleam.
    ceiling = smoothstep(0.02, 0.72, height)[..., None]
    floor = smoothstep(0.02, 0.52, -height)[..., None]
    floor_deep = smoothstep(0.32, 0.88, -height)[..., None]

    mid = np.array([0.095, 0.106, 0.104], dtype=np.float32)
    dark_ceiling = np.array([0.042, 0.048, 0.054], dtype=np.float32)
    carpet_low = np.array([0.028, 0.031, 0.032], dtype=np.float32)
    carpet_deep = np.array([0.018, 0.020, 0.021], dtype=np.float32)

    light = mid + ceiling * (dark_ceiling - mid)
    light = light + floor * (carpet_low - mid)
    light = light + floor_deep * (carpet_deep - carpet_low)

    # Rich warm walnut/oak dado horizon band, strongest toward the +X fluted oak wall.
    wood = np.exp(-((height + 0.035) / 0.085) ** 2)[..., None]
    oak_bias = (1.0 + 0.52 * smoothstep(0.05, 0.85, x))[..., None]
    light = light + wood * oak_bias * np.array([0.46, 0.185, 0.048], dtype=np.float32)

    # Subtle rich emerald table-cloth bounce band in the shallow lower hemisphere
    # so curved rails and specular underside rims stay organically grounded.
    baize_band = np.exp(-((height + 0.30) / 0.22) ** 2)[..., None]
    light = light + baize_band * np.array([0.018, 0.115, 0.068], dtype=np.float32)

    # Architectural warm cove wash around the upper perimeter.
    cove = np.exp(-((height - 0.36) / 0.13) ** 2)[..., None]
    light = light + cove * np.array([0.11, 0.082, 0.056], dtype=np.float32)

    # Soft studio canopy spill around the overhead luminaire.
    canopy_wide = overhead_canopy(directions, 1.35, 0.72)[..., None]
    canopy_core = overhead_canopy(directions, 0.92, 0.34)[..., None]
    light = light + canopy_wide * np.array([0.28, 0.265, 0.235], dtype=np.float32)
    light = light + canopy_core * np.array([0.52, 0.49, 0.43], dtype=np.float32)

    # Crisp twin overhead tournament light-bar highlights for sharp glossy specular
    # catches on balls, lacquered rails, and diamond-cut champagne gold facets.
    if include_fixture_bars:
        bar_a = overhead_strip(directions, -0.115, 0.62, 0.036, 0.28)[..., None]
        bar_b = overhead_strip(directions, 0.115, 0.62, 0.036, 0.28)[..., None]
        bar_glow = (
            overhead_strip(directions, -0.115, 0.68, 0.075, 0.65)
            + overhead_strip(directions, 0.115, 0.68, 0.075, 0.65)
        )[..., None]
        light = light + (bar_a + bar_b) * np.array([5.8, 5.45, 4.85], dtype=np.float32)
        light = light + bar_glow * np.array([0.85, 0.80, 0.72], dtype=np.float32)

    # Architectural wall-washer bounce patches for dramatic warm/cool metallic separation.
    main = wall_bounce(directions, [-0.18, 0.34, -0.92], 0.78, 0.30)[..., None]
    oak_bench = wall_bounce(directions, [0.88, 0.24, -0.38], 0.42, 0.32)[..., None]
    oak_rack = wall_bounce(directions, [0.88, 0.24, 0.38], 0.38, 0.32)[..., None]
    cool_fill = wall_bounce(directions, [-0.52, 0.30, 0.79], 0.68, 0.40)[..., None]
    player_rim = wall_bounce(directions, [-0.90, 0.18, -0.22], 0.58, 0.24)[..., None]

    light = light + main * np.array([3.10, 2.86, 2.45], dtype=np.float32)
    light = light + oak_bench * np.array([2.25, 1.48, 0.80], dtype=np.float32)
    light = light + oak_rack * np.array([1.95, 1.28, 0.70], dtype=np.float32)
    light = light + cool_fill * np.array([0.68, 0.84, 0.98], dtype=np.float32)
    light = light + player_rim * np.array([1.25, 1.04, 0.82], dtype=np.float32)
    return light


def face_directions(size):
    # KTX face order +X,-X,+Y,-Y,+Z,-Z. Raster rows start at the top.
    coord = ((np.arange(size, dtype=np.float32) + 0.5) / size * 2.0 - 1.0).astype(np.float32)
    u, v = np.meshgrid(coord, coord)
    one = np.ones_like(u)
    faces = [(one, -v, -u), (-one, -v, u), (u, one, v), (u, -one, -v),
             (u, -v, one), (-u, -v, -one)]
    # Bevy negates world Z when looking up an environment on the camera.
    return unit(np.stack([np.stack(face, axis=-1) for face in faces])) * np.array([1, 1, -1], dtype=np.float32)


def hemisphere_samples(count, perceptual_roughness):
    idx = np.arange(count, dtype=np.uint32)
    radical_inverse = np.zeros(count, dtype=np.float64)
    for bit in range(int(math.log2(count))):
        radical_inverse += ((idx >> bit) & 1) * 2.0 ** (-bit - 1)
    azimuth = 2 * math.pi * radical_inverse
    u = (idx + 0.5) / count
    if perceptual_roughness is None:
        cosine = np.sqrt(1.0 - u)
        weights = np.ones(count)
    else:
        alpha2 = perceptual_roughness ** 4
        h_squared = (1.0 - u) / (1 + (alpha2 - 1) * u)
        cosine = np.maximum(2 * h_squared - 1, 0)
        smith = 2 * cosine / (cosine + np.sqrt(alpha2 + (1 - alpha2) * cosine ** 2))
        weights = cosine * smith
    sine = np.sqrt(1 - cosine ** 2)
    samples = np.stack((sine * np.cos(azimuth), sine * np.sin(azimuth), cosine), axis=-1)
    valid = weights > 0
    return samples[valid].astype(np.float32), (weights[valid] / weights.sum()).astype(np.float32)


def filtered(size, roughness):
    normals = face_directions(size)
    # Keep diffuse irradiance free of double-counted direct luminaire bar energy
    # (RectLights already supply direct diffuse lighting on the table).
    include_bars = roughness is not None
    if roughness == 0:
        return room(normals, include_fixture_bars=True)
    samples, weights = hemisphere_samples(1024 if roughness is None else 256, roughness)
    flat = normals.reshape(-1, 3)
    radiance = np.empty_like(flat)
    chunk = 512
    for start in range(0, len(flat), chunk):
        n = flat[start:start + chunk]
        sign = np.where(n[:, 2] < 0, np.float32(-1.0), np.float32(1.0))
        a = np.float32(-1.0) / (sign + n[:, 2])
        b = n[:, 0] * n[:, 1] * a
        tx = np.stack((1.0 + sign * n[:, 0] ** 2 * a, sign * b, -sign * n[:, 0]), axis=-1)
        ty = np.stack((b, sign + n[:, 1] ** 2 * a, -n[:, 1]), axis=-1)
        frame = np.stack((tx, ty, n), axis=-2)
        incoming = samples @ frame
        radiance[start:start + len(n)] = (room(incoming, include_fixture_bars=include_bars) * weights[:, None]).sum(axis=1)
    return radiance.reshape(normals.shape)


def write_cubemap(filename, maps):
    """KTX2 linear RGBA16F with independent Zstandard-compressed mip levels."""
    compressor = zstandard.ZstdCompressor(level=12)
    levels = []
    for rgb in maps:
        rgba = np.ones((*rgb.shape[:-1], 4), dtype='<f2')
        rgba[..., :3] = rgb
        levels.append((compressor.compress(rgba.tobytes()), rgba.nbytes))
    dfd = struct.pack('<IIHH4B4B8B', 92, 0, 2, 88, 1, 1, 1, 0, 0, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0)
    for i, channel in enumerate((0, 1, 2, 15)):
        dfd += struct.pack('<HBBIff', i * 16, 15, 0xC0 | channel, 0, -1.0, 1.0)
    header_end = 80 + 24 * len(levels)
    size = maps[0].shape[1]
    header = b'\xabKTX 20\xbb\r\n\x1a\n' + struct.pack('<13I2Q', 97, 2, size, size, 0, 0, 6, len(levels),
                                                2, header_end, len(dfd), 0, 0, 0, 0)
    offset = header_end + len(dfd)
    data = bytearray()
    entries = []
    for encoded, decoded_size in reversed(levels):
        entries.append(struct.pack('<3Q', offset + len(data), len(encoded), decoded_size))
        data.extend(encoded)
    filename.write_bytes(header + b''.join(reversed(entries)) + dfd + data)


if __name__ == '__main__':
    OUTPUT.mkdir(parents=True, exist_ok=True)
    last = int(math.log2(SPECULAR_SIZE))
    levels = [filtered(SPECULAR_SIZE >> mip, mip / last) for mip in range(last + 1)]
    write_cubemap(OUTPUT / 'training-room-specular.ktx2', levels)
    write_cubemap(OUTPUT / 'training-room-diffuse.ktx2', [filtered(DIFFUSE_SIZE, None)])
    print('baked 512px specular and 32px diffuse studio cubemaps')
