"""Material inputs and shipping assets for the Cycles room (see bake_gallery.py).

Run once with --surfaces before Blender, then without flags after the bake.
All textures are synthesized here or in Cycles. No external photos are needed.
"""

import argparse
import json
import math
import shutil
import struct
from pathlib import Path

import numpy as np
from bake_ball_probe import (
    DirectionAtlas,
    diffuse_convolution,
    face_directions,
    prefilter,
)
from bake_studio_probe import write_cubemap
from materials.bake import bake
from PIL import Image
from scipy.ndimage import gaussian_filter, gaussian_filter1d, median_filter

ROOT = Path(__file__).resolve().parents[1]
WORK = ROOT / "target/gallery"
STUDIO = ROOT / "assets/studio"


def lithograph(rng, width, height, index):
    """A small series of ink landscapes on flecked, warm paper."""
    y, x = np.indices((height, width), dtype=np.float32)
    y, x = (y + 0.5) / height, (x + 0.5) / width
    grain = rng.standard_normal(x.shape, dtype=np.float32)
    paper = (grain * 0.019 + gaussian_filter(grain, (1.0, 5.0)) * 0.11 + 0.98)[:, :, None]
    ink = np.array([210.0, 201.0, 177.0], np.float32) * paper
    if index == 0:
        disk = ((x - 0.656) * 0.8) ** 2 + (y - 0.32) ** 2 < 0.061**2
        ink[disk] = [191, 88, 48]
    for i in range(6):
        ridge = np.zeros(width, np.float32)
        for scale in (1, 4, 9, 16, 47, 93):
            r = gaussian_filter1d(rng.standard_normal(width, dtype=np.float32), scale)
            ridge += r / r.std() * 0.004 * math.sqrt(scale)
        sweep = 0.062 * np.sin(x * 4 + index * 2.0 + i * 0.6)
        h = 0.347 + i * 0.104 + ridge + sweep
        delta = (y - h)[:, :, None]
        mountain = np.array([123.0, 139.0, 128.0], np.float32) - i * np.array(
            [18.0, 19.0, 14.0], np.float32
        )
        alpha = 0.91 - 0.74 * np.clip(delta * 4.0, 0.0, 1.0)
        ink = np.where(delta > 0, ink * (1.0 - alpha) + mountain * alpha, ink)
    ink *= paper
    seal = (x > 0.115) & (x < 0.151) & (y > 0.75) & (y < 0.781)
    ink[seal] = [153.0, 62.0, 35.0]
    ink[seal & (np.sin(x * 579) * np.sin(y * 422) > 0.25)] = [204.0, 157.0, 118.0]
    return ink


def skyline(rng):
    """Individual apartment towers, softened by haze and diffusing glass."""
    n, width = 1024, 2048
    y = np.arange(n, dtype=np.float32)[:, None, None] / n
    blue = np.array([119.0, 158.0, 203.0], np.float32)
    glow = np.array([246.0, 219.0, 171.0], np.float32)
    sky = blue + (glow - blue) * np.minimum(y * 1.62, 1.0)
    sky = np.repeat(sky, width, axis=1)
    # At the far horizon tonal differences almost disappear into the air.
    for i in range(3):
        px = 0
        while px < width:
            w = int(rng.integers(38, 127))
            roof = int(n * (0.50 + i * 0.175 + rng.uniform(-0.095, 0.083)))
            tint = (
                np.array([153.0, 163.0, 174.0], np.float32)
                - i * np.array([29.0, 25.0, 19.0])
                + rng.uniform(-6, 6)
            )
            edge = int(w * rng.uniform(0.57, 0.85))
            sky[roof:, px : px + w] = tint
            sky[roof:, px + edge : px + w] = tint * 0.91
            lift = int(rng.integers(4, 24))
            sky[roof - lift : roof, px + 7 : px + edge - 4] = tint
            if rng.random() < 0.38:
                sky[roof - lift - 36 : roof - lift, px + 12 : px + 14] = tint
            pitch = int(rng.integers(11, 17))
            for cy in range(roof + 7, n, pitch):
                for cx in range(px + 5, px + w - 7, 9):
                    lit = rng.random() < 0.048
                    sky[cy : cy + 6, cx : cx + 4] = [227, 194, 139] if lit else tint * 0.79
            px += w
    sky = gaussian_filter(sky, (4.3, 3.0, 0))
    sky += rng.standard_normal((n, width, 1), dtype=np.float32) * 0.56
    return sky


def surfaces():
    WORK.mkdir(exist_ok=True, parents=True)
    STUDIO.mkdir(exist_ok=True, parents=True)
    rng = np.random.default_rng(1408)
    ink = np.concatenate([lithograph(rng, w, 1024, i) for i, w in enumerate((683, 682, 683))], axis=1)
    for key, rgb in (("print", ink), ("glass", skyline(rng))):
        arr = np.clip(rgb, 0, 255).astype("uint8")
        Image.fromarray(arr).save(WORK / (key + ".png"))
        bake("club-" + key, arr, "color")


def lightmap():
    raw = np.load(WORK / "light.npy")
    assert np.isfinite(raw).all()
    # Islands have three texels of padding. Denoise each independently and
    # dilate its edges, never mixing the two sides of a wall or a mullion.
    rgb = np.zeros_like(raw)
    size = len(raw)
    for x, y, w, h in np.load(WORK / "rects.npy").astype(int):
        y = size - y - h - 1
        block = raw[y : y + h + 1, x : x + w + 1]
        mid = median_filter(block, size=(3, 3, 1), mode="nearest")
        clean = np.clip(block, 0, mid * 2.3 + 0.25)
        smooth = gaussian_filter(clean, (1.24, 1.24, 0), mode="nearest")
        # Preserve contact edges where the local median and mean disagree.
        fine = gaussian_filter(clean, (0.58, 0.58, 0), mode="nearest")
        weight = np.minimum(np.abs(mid - smooth) / (0.18 + smooth), 1.0)
        result = smooth + weight * (fine - smooth)
        rgb[y - 2 : y + h + 3, x - 2 : x + w + 3] = np.pad(result, ((2, 2), (2, 2), (0, 0)), mode="edge")
    # Exposure of 800 restores radiance in cd/m² after GPU sRGB decoding.
    linear = np.clip(rgb / 8.0, 0.0, 1.0)
    srgb = np.where(linear < 0.0031308, 12.92 * linear, 1.055 * linear ** (1 / 2.4) - 0.055)
    Image.fromarray(np.rint(srgb * 255).astype("uint8")).save(STUDIO / "gallery-light.png")


def environment():
    # The Cycles capture has no visible table, cue, balls or canopy.
    pano = np.maximum(np.load(WORK / "panorama.npy"), 0.0) * 100.0
    assert np.isfinite(pano).all()
    atlas = DirectionAtlas(pano)
    size = 512
    last = int(math.log2(size))
    levels = [atlas.sample(face_directions(size))]
    for i in range(1, last + 1):
        count = min(1024, 128 << (i - 1))
        levels.append(prefilter(face_directions(size >> i), i / last, atlas, count))
        print(f"GGX {i}/{last}", flush=True)
    diffuse = diffuse_convolution(face_directions(32), radiance=atlas.sample)
    write_cubemap(STUDIO / "training-room-specular.ktx2", levels)
    write_cubemap(STUDIO / "training-room-diffuse.ktx2", [diffuse])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--surfaces", action="store_true")
    parser.add_argument(
        "--light-only", action="store_true", help="cabinet-only rebake, keep the empty probe"
    )
    opts = parser.parse_args()
    if opts.surfaces:
        surfaces()
        return
    data = (WORK / "gallery.glb").read_bytes()
    doc = json.loads(data[20 : 20 + struct.unpack_from("<I", data, 12)[0]])
    for p in doc["meshes"][0]["primitives"]:
        assert {"TEXCOORD_0", "TEXCOORD_1", "TANGENT"} <= p["attributes"].keys()
        assert doc["materials"][p["material"]]["name"].startswith("Club_")
    shutil.copyfile(WORK / "gallery.glb", STUDIO / "gallery.glb")
    lightmap()
    if not opts.light_only:
        environment()


if __name__ == "__main__":
    main()
