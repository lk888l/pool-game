"""Bake the ShootersPool-style modern white-grey & grey billiards gallery HDR cubemaps.

Run with Python, NumPy and zstandard:
    python art/bake_studio_probe.py

Linear RGB is relative to the EnvironmentMapLight intensity in cd/m².
Both diffuse irradiance and specular reflections model a bright, refined
modern architectural billiards studio finished in off-white mineral plaster,
cool mid-grey acoustic panels, weathered grey-ash timber, dove-grey carpet,
and soft overcast daylight gallery windows, paired with blazing twin overhead
tournament LED light bars so phenolic balls, satin-gloss walnut rails, dark
saddle leather, and brushed champagne-gold Q8 legs gleam with photorealistic
contrast.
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


def wall_panel(directions, axis, half_width, half_height, softness=0.25):
    """A feathered rectangular architectural window or light-washed wall bay."""
    axis = unit(np.array(axis, dtype=np.float32))
    right = unit(np.cross(np.array([0.0, 1.0, 0.0], dtype=np.float32), axis))
    up = np.cross(axis, right)
    proj = directions @ axis
    depth = np.maximum(proj, np.float32(0.001))
    u = np.abs(directions @ right) / (depth * half_width)
    v = np.abs(directions @ up) / (depth * half_height)
    edge = np.power(u ** 6 + v ** 6, np.float32(1.0 / 6.0))
    return (1.0 - smoothstep(1.0 - softness, 1.0 + softness, edge)) * (proj > 0.05)


def overhead_strip(directions, z_offset, half_x, half_z, softness=0.18):
    """Crisp overhead tournament luminaire diffuser strip on the ceiling plane."""
    y = directions[..., 1]
    depth = np.maximum(y, np.float32(0.001))
    u = np.abs(directions[..., 0]) / (depth * half_x)
    v = np.abs(directions[..., 2] / depth - z_offset) / half_z
    edge = np.power(u ** 8 + v ** 8, np.float32(0.125))
    return (1.0 - smoothstep(1.0 - softness, 1.0 + softness, edge)) * (y > 0.12)


def overhead_canopy(directions, half_x, half_z):
    """Soft coffered ceiling light pool directly above the billiard table."""
    y = directions[..., 1]
    depth = np.maximum(y, np.float32(0.001))
    u = np.abs(directions[..., 0]) / (depth * half_x)
    v = np.abs(directions[..., 2]) / (depth * half_z)
    edge = np.power(u ** 4 + v ** 4, np.float32(0.25))
    return (1.0 - smoothstep(0.42, 1.45, edge)) * (y > 0)


def room(directions, is_specular=True):
    x = directions[..., 0]
    height = directions[..., 1]

    ceiling = smoothstep(0.06, 0.68, height)[..., None]
    floor = smoothstep(0.02, 0.48, -height)[..., None]
    floor_deep = smoothstep(0.30, 0.86, -height)[..., None]

    if is_specular:
        # Clean architectural white-grey & slate-grey gallery specular envelope:
        # preserves dark-to-bright specular contrast on phenolic balls, walnut
        # rails, and champagne-gold Q8 legs while reflecting a bright grey room.
        mid_wall = np.array([0.34, 0.35, 0.37], dtype=np.float32)
        upper_ceiling = np.array([0.24, 0.25, 0.27], dtype=np.float32)
        floor_mid = np.array([0.20, 0.205, 0.215], dtype=np.float32)
        floor_low = np.array([0.11, 0.115, 0.12], dtype=np.float32)
    else:
        # Bright, airy architectural off-white & cool stone-grey diffuse bounce
        # so plaster walls, grey dado panels, grey-ash planks, and dove-grey rug
        # stay crisp and luminous without washing out table contrast.
        mid_wall = np.array([0.58, 0.595, 0.62], dtype=np.float32)
        upper_ceiling = np.array([0.54, 0.555, 0.58], dtype=np.float32)
        floor_mid = np.array([0.36, 0.37, 0.39], dtype=np.float32)
        floor_low = np.array([0.24, 0.25, 0.265], dtype=np.float32)

    light = mid_wall + ceiling * (upper_ceiling - mid_wall)
    light = light + floor * (floor_mid - mid_wall)
    light = light + floor_deep * (floor_low - floor_mid)

    # Subtle cool-grey stone dado & weathered grey-ash horizon band.
    dado = np.exp(-((height + 0.05) / 0.13) ** 2)[..., None]
    east_bias = (0.70 + 0.30 * smoothstep(-0.1, 0.85, x))[..., None]
    dado_gain = (
        np.array([0.10, 0.105, 0.112], dtype=np.float32)
        if is_specular
        else np.array([0.12, 0.125, 0.132], dtype=np.float32)
    )
    light = light + dado * east_bias * dado_gain

    # Saturated tournament emerald baize bounce band in the shallow lower hemisphere.
    baize_band = np.exp(-((height + 0.30) / 0.21) ** 2)[..., None]
    baize_gain = (
        np.array([0.022, 0.165, 0.098], dtype=np.float32)
        if is_specular
        else np.array([0.032, 0.180, 0.110], dtype=np.float32)
    )
    light = light + baize_band * baize_gain

    # Clean architectural warm-neutral ceiling cove ring around the coffer lip.
    cove = np.exp(-((height - 0.36) / 0.11) ** 2)[..., None]
    cove_gain = (
        np.array([0.28, 0.27, 0.25], dtype=np.float32)
        if is_specular
        else np.array([0.26, 0.255, 0.245], dtype=np.float32)
    )
    light = light + cove * cove_gain

    # Overhead luminaire canopy bounce directly above the table.
    canopy_wide = overhead_canopy(directions, 1.42, 0.82)[..., None]
    canopy_core = overhead_canopy(directions, 0.92, 0.38)[..., None]
    if is_specular:
        light = light + canopy_wide * np.array([0.18, 0.185, 0.19], dtype=np.float32)
        light = light + canopy_core * np.array([0.36, 0.36, 0.35], dtype=np.float32)
    else:
        light = light + canopy_wide * np.array([0.34, 0.345, 0.35], dtype=np.float32)
        light = light + canopy_core * np.array([0.48, 0.48, 0.47], dtype=np.float32)

    # Blazing twin overhead tournament LED light bars in the specular probe:
    # creates ShootersPool's unmistakable razor-sharp reflections on phenolic balls,
    # satin-gloss walnut rail chamfers, and brushed gold cabinet trim.
    if is_specular:
        housing = overhead_strip(directions, 0.0, 0.68, 0.20, 0.14)[..., None]
        light = light * (1.0 - 0.56 * housing)

        bar_a = overhead_strip(directions, -0.115, 0.62, 0.033, 0.20)[..., None]
        bar_b = overhead_strip(directions, 0.115, 0.62, 0.033, 0.20)[..., None]
        bar_halo = (
            overhead_strip(directions, -0.115, 0.67, 0.068, 0.58)
            + overhead_strip(directions, 0.115, 0.67, 0.068, 0.58)
        )[..., None]
        light = light + (bar_a + bar_b) * np.array([15.5, 15.2, 14.5], dtype=np.float32)
        light = light + bar_halo * np.array([0.92, 0.90, 0.86], dtype=np.float32)

    # Soft overcast daylight architectural window bays along -Z (airy cool white-grey fill).
    win_c = wall_panel(directions, [0.0, 0.16, -0.98], 0.22, 0.30, 0.14)[..., None]
    win_l = wall_panel(directions, [-0.52, 0.16, -0.83], 0.20, 0.30, 0.14)[..., None]
    win_r = wall_panel(directions, [0.52, 0.16, -0.83], 0.20, 0.30, 0.14)[..., None]
    daylight = (
        np.array([2.25, 2.38, 2.58], dtype=np.float32)
        if is_specular
        else np.array([0.52, 0.55, 0.60], dtype=np.float32)
    )
    light = light + (win_c + win_l + win_r) * daylight

    # Clean architectural vertical wall-washer pools around the gallery perimeter
    # so metallic Q8 legs show realistic bright-dark-bright brushed specular bands.
    sconce_specs = [
        ([0.94, 0.12, -0.34], 0.085, 0.24),
        ([0.94, 0.12, 0.34], 0.085, 0.24),
        ([-0.94, 0.14, -0.36], 0.085, 0.24),
        ([-0.94, 0.14, 0.36], 0.085, 0.24),
        ([-0.38, 0.14, 0.92], 0.090, 0.24),
        ([0.38, 0.14, 0.92], 0.090, 0.24),
    ]
    sconce_col = (
        np.array([1.55, 1.48, 1.38], dtype=np.float32)
        if is_specular
        else np.array([0.28, 0.275, 0.27], dtype=np.float32)
    )
    for axis, hw, hh in sconce_specs:
        light = light + wall_panel(directions, axis, hw, hh, 0.36)[..., None] * sconce_col

    # Broad soft bounce from the light off-white/grey east & south gallery walls.
    east_bounce = wall_panel(directions, [0.95, 0.10, 0.0], 0.68, 0.32, 0.55)[..., None]
    south_bounce = wall_panel(directions, [0.0, 0.12, 0.96], 0.72, 0.34, 0.55)[..., None]
    if is_specular:
        light = light + east_bounce * np.array([0.24, 0.245, 0.255], dtype=np.float32)
        light = light + south_bounce * np.array([0.22, 0.225, 0.235], dtype=np.float32)
    else:
        light = light + east_bounce * np.array([0.26, 0.265, 0.275], dtype=np.float32)
        light = light + south_bounce * np.array([0.24, 0.245, 0.255], dtype=np.float32)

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
    is_specular = roughness is not None
    if roughness == 0:
        return room(normals, is_specular=True)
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
        radiance[start:start + len(n)] = (room(incoming, is_specular=is_specular) * weights[:, None]).sum(axis=1)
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
    print('baked modern white-grey & grey architectural gallery cubemaps')
