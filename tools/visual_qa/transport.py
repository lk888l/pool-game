"""Check paired native GT7 captures of ball-to-cloth light and secondary highlights.

Run after run.py --same-gt7 --modes views transport on studio-before and
studio-after. Include lighting on the new build. See docs/visual-review/transport.md
for the other captures used by the slider. Requires Pillow and NumPy.
"""

import argparse
import json
import re
import shutil
from pathlib import Path

import numpy as np

from gt7 import load
from run import TEMP

# Fixed 1920x1080 camera in driver::transport_view. No cloth samples include
# the ball or its antialiased edge. The lowest ball pixel is on row 652.
FIELD = (680, 300, 1240, 730)
FOOT = (876, 568, 1040, 624)
CLOTH = (860, 658, 1060, 689)
GLINTS = {"red": (610, 282, 650, 310), "blue": (484, 425, 555, 479)}


def verify_log(folder, name, cache):
    text = (folder / f"{name}.log").read_text(encoding="utf-8")
    if (set(re.findall(r"BILLIARDS_TONEMAP active=(\w+)", text)) != {"gt7"}
            or re.search(r"BILLIARDS_TONEMAP .*fallback", text)):
        raise ValueError(f"Expected GT7 in {folder}/{name}")
    if cache and ("BILLIARDS_LIGHTING active=surface-cache" not in text
                  or "BILLIARDS_LIGHTING Balanced, bed" not in text):
        raise ValueError(f"Missing balanced lighting in {folder}/{name}")


def steps(images):
    """Adjacent frame deltas in 8-bit display values. Never subtract uint8."""
    delta = np.abs(np.diff(np.asarray(images, dtype=np.int16), axis=0)).max(axis=-1)
    return dict(mean=round(float(delta.mean()), 4), p95=int(np.percentile(delta, 95, method="higher")),
                peak=int(delta.max()))


def receivers(root, build):
    empty, foot, cloth = [], [], []
    for i in range(64):
        image = load(root, build, f"transport-{i:02}")
        if i in (0, 33, 62, 63):
            pixels = np.asarray(image.crop(FIELD))
            if pixels[:, :, 1].mean() < 100:
                raise ValueError(f"Missing slate in {build}, frame {i}")
            empty.append(pixels)
        if 1 <= i <= 32 or 34 <= i <= 37:
            patch = np.asarray(image.crop(FOOT))
            if patch[:, :, 0].mean() < 55:
                raise ValueError(f"Missing cue ball in {build}, frame {i}")
            foot.append(patch)
        cloth.append(np.asarray(image.crop(CLOTH)))
    stripe = np.asarray(cloth[40:59], dtype=np.int16)
    green = stripe[:, :, :, 1].mean(axis=(1, 2))
    return {
        "empty": steps(empty),
        "cue_settle": steps(foot[:8]),
        "cue_translate": steps(foot[7:32]),
        "cue_restore": steps([foot[0], foot[32]]),
        "cloth_translate": steps(cloth[8:33]),
        "cloth_rotate": steps(stripe),
        "cloth_green_start_end": [round(float(g), 3) for g in green[[0, -1]]],
        "cloth_green_drop": round(float(green[0] - green[-1]), 3),
    }


def glints(root, build):
    # Each box is on the *reflected* cue ball, away from the first lamp hit.
    # A white reflection must raise the weakest channel even over a dyed ball.
    image = load(root, build, "reflections")
    return {name: int(np.percentile(np.asarray(image.crop(box)).min(axis=-1), 99, method="higher"))
            for name, box in GLINTS.items()}


def switch(root):
    # Avoid the settings panel, but check the balls, cloth and shaft during
    # each rebind, including the first frame of a preview, cancel and save.
    peak = 0
    for i in range(43):
        image = load(root, "studio-after", f"lighting-{i:02}")
        frame = np.asarray(image.crop((400, 250, 1400, 875)), dtype=np.int16)
        if i == 0:
            base = frame
            if base[277:317, 532:580, 1].mean() < 160 or base[128:228, 100:620, 1].mean() < 100:
                raise ValueError("Missing scene at the start of the lighting preview")
        peak = max(peak, int(np.abs(frame - base).max()))
    return peak


def compare(root):
    metrics = {}
    for build in ("studio-before", "studio-after"):
        for name in ("transport", "views"):
            verify_log(root / build, name, build == "studio-after")
        metrics[build] = dict(receivers(root, build), highlight_p99=glints(root, build))
    verify_log(root / "studio-after", "lighting", True)
    metrics["preview_peak"] = switch(root)
    old, new = metrics["studio-before"], metrics["studio-after"]
    metrics["checks"] = {
        "no_residue": new["empty"]["peak"] <= 1 and new["cue_restore"]["peak"] <= 1,
        "stable_receiver": all(new[k]["p95"] <= 1 and new[k]["peak"] <= 4
                               for k in ("cue_settle", "cue_translate")),
        "cloth_sees_rotating_stripe": new["cloth_green_drop"] > old["cloth_green_drop"] + 2,
        "stable_cloth": (new["cloth_rotate"]["peak"] <= 5 and
                         new["cloth_translate"]["p95"] <= old["cloth_translate"]["p95"] + 1),
        "secondary_highlights": all(new["highlight_p99"][k] >= old["highlight_p99"][k] + 8 for k in GLINTS),
        "no_preview_flash": metrics["preview_peak"] <= 24,
    }
    return metrics


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", nargs="?", type=Path, default=TEMP / "fps90")
    root = parser.parse_args().root
    results = compare(root)
    report = root / "report"
    report.mkdir(exist_ok=True)
    (report / "transport.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    shutil.copyfile(Path(__file__).with_name("studio.html"), root / "transport.html")
    print(json.dumps(results, indent=2))
    if not all(results["checks"].values()):
        raise SystemExit("Light transport regression. Check " + str(report / "transport.json"))


if __name__ == "__main__":
    main()
