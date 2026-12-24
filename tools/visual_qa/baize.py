"""Check two 1080p GT7 cloth captures from run.py (views, free and opening).

Run with Python 3.10+, Pillow, NumPy and SciPy. Use the same tone mapping for
both builds. The --gt7 switch in run.py deliberately changes the baseline.
"""
import argparse
import hashlib
import json
import re
from pathlib import Path

import numpy as np
from scipy.ndimage import gaussian_filter

from gt7 import load
from run import TEMP, read_trajectory


# Native pixels, away from balls, chalk, the shaft and cushion silhouettes.
AIM_MIDDLE = (420, 490, 800, 580)
REGIONS = {
    "free-opening": {
        "far": (530, 415, 820, 460),
        "middle": AIM_MIDDLE,
        "bed": (250, 720, 730, 805),
        "near": (250, 915, 730, 1000),
    },
    "aim": {"middle": AIM_MIDDLE},
    "free-zoom": {"middle": AIM_MIDDLE},
    "free-half": {"middle": (550, 500, 842, 565)},
    "nap-with": {"bed": (360, 810, 950, 965)},
    "nap-against": {"bed": (360, 810, 950, 965)},
    "resin-cue": {"bed": (100, 385, 500, 670)},
    "resin-ball": {"bed": (228, 520, 598, 843)},
    "inlay": {"bed": (105, 252, 338, 504)},
    "shaft": {"bed": (990, 748, 1390, 930)},
    "overview": {"bed": (690, 260, 1218, 460)},
    "corner": {"bed": (805, 680, 1150, 900)},
    "lip": {"cushion": (1320, 653, 1460, 716)},
    "side-vertical": {"cushion": (210, 500, 705, 590)},
}


def measure(image, box):
    rgb = np.asarray(image.crop(box))
    y = rgb @ [0.2126, 0.7152, 0.0722]
    # Remove pixel-scale dither and broad gradients from the overhead lights.
    band = gaussian_filter(y, 0.8) - gaussian_filter(y, 3.0)
    return np.median(rgb, axis=(0, 1)), float(band.std())


def compare(root):
    builds = ("studio-before", "studio-after")
    for build in builds:
        for mode in ("views", "free", "opening"):
            log = (root / build / f"{mode}.log").read_text(encoding="utf-8")
            active = set(re.findall(r"BILLIARDS_TONEMAP active=(\w+)", log))
            if active != {"gt7"} or re.search(r"BILLIARDS_TONEMAP .*fallback", log):
                raise ValueError(f"Expected GT7 in {build}/{mode}.log")
    (old, stride), (new, other_stride) = (read_trajectory(root / build / "opening.bin") for build in builds)
    if stride != other_stride or old != new:
        raise ValueError("Opening trajectory incomplete or changed")
    samples = {}
    for view, boxes in REGIONS.items():
        images = [load(root, build, view) for build in builds]
        for name, box in boxes.items():
            (a, x), (b, y) = (measure(image, box) for image in images)
            if min(x, y) == 0:
                raise ValueError(f"Missing cloth detail in {view}/{name}")
            samples[f"{view}/{name}"] = dict(
                box=box, rgb=[a.tolist(), b.tolist()], contrast=[round(x, 4), round(y, 4)],
                gain_pct=round(100 * (y / x - 1), 2), max_channel_shift=float(np.abs(a - b).max()),
            )
    return {
        "opening_steps": len(old) // stride,
        "opening_sha256": hashlib.sha256(old).hexdigest(),
        "regions": samples,
        "passed": (samples["free-opening/bed"]["max_channel_shift"] <= 3
                   and 30 <= samples["free-opening/middle"]["gain_pct"] <= 60),
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=TEMP)
    args = parser.parse_args()
    result = compare(args.root)
    print(json.dumps(result, indent=2))
    if not result["passed"]:
        raise SystemExit("Check the cloth colour and aiming-view contrast")
