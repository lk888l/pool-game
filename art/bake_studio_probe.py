"""Shared KTX2 and hemispherical sampling helpers for studio and ball probes.

The shipping probes both come from the Cycles bake. The old script entry
point invokes the same packer so it cannot reinstall the retired twin lamps.
"""

import math
import struct

import numpy as np
import zstandard


def unit(a):
    a = np.asarray(a, dtype=np.float32)
    return a / np.linalg.norm(a, axis=-1, keepdims=True)


def smoothstep(low, high, value):
    t = np.clip((value - low) / (high - low), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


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


if __name__ == "__main__":
    from pack_gallery import main

    main()
