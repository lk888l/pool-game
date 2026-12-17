"""Bake the calibrated GT7 SDR volume with Python 3.10+, NumPy, SciPy and zstandard.

Run python -B art/bake_gt7.py. Both ends are linear sRGB. The renderer applies
grading, dithering and the display transfer function outside this table.

The SDR ICtCp path below is adapted from Polyphony Digital's v1.0 sample.
https://blog.selfshadow.com/publications/s2025-shading-course/pdi/supplemental/gt7_tone_mapping.cpp

MIT License

Copyright (c) 2025 Polyphony Digital Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
"""

from pathlib import Path
import struct

import numpy as np
from scipy.interpolate import PchipInterpolator
import zstandard


OUTPUT = Path(__file__).resolve().parents[1] / "assets/studio/gt7.ktx2"
SIZE = 65
DOMAIN = 128.0
REFERENCE_NITS = 100.0
SDR_WHITE = 250.0 / REFERENCE_NITS
LUMA = np.array([0.2126, 0.7152, 0.0722])

# Neutral stimuli and their luminance in Bevy 0.20.1's Tony McMapface table.
# Sample linear RGB9E5 at 47*x/(1+x) on each axis, then take Rec.709 Y.
# Pin these values so that a rebake never requires a Cargo cache.
STIMULI = np.array([0.03, 0.18, 1.0, 2.0])
TARGETS = np.array([0.0325915466, 0.170039684, 0.554111768, 0.730416175])
HIGHLIGHT_KNEE = 0.24

# D65 primaries. NumPy stores the RGB vectors as rows.
TO_2020 = np.array([
    [0.627403896, 0.329283038, 0.043313066],
    [0.069097289, 0.919540395, 0.011362316],
    [0.016391439, 0.088013308, 0.895595253],
])
FROM_2020 = np.linalg.inv(TO_2020)
RGB_TO_LMS = np.array([
    [1688, 2146, 262],
    [683, 2951, 462],
    [99, 309, 3688],
]) / 4096
LMS_PQ_TO_ICTCP = np.array([
    [2048, 2048, 0],
    [6610, -13613, 7003],
    [17933, -17390, -543],
]) / 4096
ICTCP_TO_LMS_PQ = np.array([
    [1, 0.00860904, 0.11103],
    [1, -0.00860904, -0.11103],
    [1, 0.560031, -0.320627],
])
LMS_TO_RGB = np.array([
    [3.43661, -2.50645, 0.0698454],
    [-0.79133, 1.9836, -0.192271],
    [-0.0259499, -0.0989137, 1.12486],
])
M1, M2 = 0.1593017578125, 78.84375
C1, C2, C3 = 0.8359375, 18.8515625, 18.6875


def pq_encode(light):
    y = (light * (REFERENCE_NITS / 10000.0)) ** M1
    return ((C1 + C2 * y) / (1 + C3 * y)) ** M2


def pq_decode(code):
    p = np.clip(code, 0, 1) ** (1 / M2)
    y = np.maximum(p - C1, 0) / (C2 - C3 * p)
    return (10000.0 / REFERENCE_NITS) * y ** (1 / M1)


def smoothstep(low, high, x):
    t = np.clip((x - low) / (high - low), 0, 1)
    return t * t * (3 - 2 * t)


def curve(x):
    """GTToneMappingCurveV2 with the reference SDR shoulder and toe."""
    alpha, gray, linear, toe = 0.25, 0.538, 0.444, 1.280
    k = (linear - 1) / (alpha - 1)
    shoulder = SDR_WHITE * (linear + k - k * np.exp((linear - x / SDR_WHITE) / k))
    weight = smoothstep(0, gray, x)
    low = gray * (x / gray) ** toe * (1 - weight) + x * weight
    return np.where(x < linear * SDR_WHITE, low, shoulder)


def gt7_sdr(rgb2020):
    """Official ICtCp operator in linear Rec.2020, before project calibration."""
    rgb = np.maximum(np.asarray(rgb2020, dtype=np.float64), 0)
    ictcp = pq_encode(rgb @ RGB_TO_LMS.T) @ LMS_PQ_TO_ICTCP.T
    skewed = curve(rgb)
    new_intensity = pq_encode(skewed @ RGB_TO_LMS.T) @ LMS_PQ_TO_ICTCP[0]
    fade = smoothstep(0.98, 1.16, ictcp[..., 0] / pq_encode(SDR_WHITE))
    ictcp[..., 0] = new_intensity
    ictcp[..., 1:] *= (1 - fade)[..., None]
    restored = np.maximum(pq_decode(ictcp @ ICTCP_TO_LMS_PQ.T) @ LMS_TO_RGB.T, 0)
    return np.minimum(0.4 * skewed + 0.6 * restored, SDR_WHITE) / SDR_WHITE


def make_calibration(targets=TARGETS):
    """Interpolate the log of a single RGB gain over log output luminance."""
    neutral = np.repeat(STIMULI[:, None], 3, axis=1)
    measured = (gt7_sdr(neutral) @ FROM_2020.T) @ LUMA
    # Return to unity gain at SDR white so the shoulder can reach its peak.
    return PchipInterpolator(np.log2(np.r_[measured, 1.0]),
                             np.log2(np.r_[targets / measured, 1.0]))


CALIBRATION = make_calibration()


def extend_highlights(rgb):
    """Fit the scene highlights just below the SDR curve's hard white limit."""
    # RMS avoids a crease at equal channels when trilinearly interpolating the
    # cube. Log compression has unit slope at the last anchor and still separates
    # bright strips at 64 and 128. Leave two sRGB codes for the display dither.
    level = np.sqrt(np.mean(rgb * rgb, axis=-1, keepdims=True))
    excess = np.maximum(level - STIMULI[-1], 0)
    compressed = STIMULI[-1] + HIGHLIGHT_KNEE * np.log1p(excess / HIGHLIGHT_KNEE)
    return rgb * (compressed / np.maximum(level, STIMULI[-1]))


def reference(linear_srgb, calibration=CALIBRATION):
    """Evaluate the full transform at float64 precision, without LUT sampling."""
    rgb = np.clip(np.asarray(linear_srgb, dtype=np.float64), 0, DOMAIN)
    if calibration is not None:
        rgb = extend_highlights(rgb)
    mapped = np.maximum(gt7_sdr(rgb @ TO_2020.T) @ FROM_2020.T, 0)
    if calibration is None:
        return mapped

    # Continue the tangent below the first knot to keep shadow detail. Avoid
    # extrapolating the cubic into the blacks, where its slope can reverse.
    log_y = np.log2(np.clip(mapped @ LUMA, 1e-12, 1))
    first = calibration.x[0]
    log_gain = calibration(np.maximum(log_y, first))
    log_gain += np.minimum(log_y - first, 0) * calibration(first, nu=1)
    corrected = mapped * np.exp2(log_gain)[..., None]
    # A hard max at the gamut boundary makes bright red and blue abruptly
    # flatten between adjacent LUT samples. Approximate max(1, R, G, B) by
    # applying a sixth norm to the excursions above the common grey level.
    # This leaves neutrals unchanged and keeps the same scale for all channels.
    grey = corrected.min(axis=-1, keepdims=True)
    headroom = np.maximum(1 - grey, 0)
    scale = grey + (headroom**6 + ((corrected - grey)**6).sum(axis=-1, keepdims=True)) ** (1 / 6)
    return corrected / scale


def bake():
    """KTX2 with R along the contiguous X axis, G along Y, B along Z."""
    axis = DOMAIN * np.linspace(0, 1, SIZE) ** 4
    blue, green, red = np.meshgrid(axis, axis, axis, indexing="ij")
    rgba = np.ones((SIZE, SIZE, SIZE, 4), dtype="<f2")
    rgba[..., :3] = reference(np.stack((red, green, blue), axis=-1))
    if not np.isfinite(rgba).all():
        raise ValueError("Non-finite LUT value")
    return rgba


def encode_ktx2(rgba):
    """One linear VK_FORMAT_R16G16B16A16_SFLOAT level with Zstd compression."""
    dfd = struct.pack("<IIHH4B4B8B", 92, 0, 2, 88, 1, 1, 1, 0,
                      0, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0)
    for i, channel in enumerate((0, 1, 2, 15)):
        dfd += struct.pack("<HBBIff", i * 16, 15, 0xC0 | channel, 0, -1.0, 1.0)
    index_end = 80 + 24
    header = b"\xabKTX 20\xbb\r\n\x1a\n" + struct.pack(
        "<13I2Q", 97, 2, SIZE, SIZE, SIZE, 0, 1, 1, 2, index_end, len(dfd), 0, 0, 0, 0
    )
    data = zstandard.ZstdCompressor(level=12).compress(rgba.tobytes())
    index = struct.pack("<3Q", index_end + len(dfd), len(data), rgba.nbytes)
    return header + index + dfd + data


if __name__ == "__main__":
    OUTPUT.write_bytes(encode_ktx2(bake()))
    print(f"Wrote {OUTPUT} ({OUTPUT.stat().st_size:,} bytes)")
