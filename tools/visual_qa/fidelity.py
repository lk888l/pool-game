"""Measure paired 1080p GT7 renders. Run after both --same-gt7 --keep-native captures."""

import argparse
import json
import math
import re
from itertools import accumulate
from pathlib import Path

import numpy as np
from PIL import ImageChops

import baize
import gt7
from run import CLIPS, TEMP, VIEW_NAMES

BUILDS = ("studio-before", "studio-after")
PATCHES = {
    **gt7.EXCLUDED,
    "resin-ball": (645, 190, 1350, 906),
    "reflections": (500, 205, 1320, 840),
    "shaft": (530, 310, 1410, 842),
    "ferrule": (618, 286, 1390, 788),
    "corner": (534, 206, 1420, 811),
    "rack-detail": (500, 250, 1490, 827),
    "side-return": (480, 250, 1440, 840),
    "corner-return": (480, 250, 1440, 840),
}
MOUTH = (680, 165, 1240, 840)
WEAVE = (1150, 330, 1450, 637)
SEQUENCES = {
    name: count for mode in ("motion", "break", "power", "follow", "replay") for name, count, _ in CLIPS[mode]
} | {"switch": 24}


def differences(a, b):
    """Histogram of the worst absolute RGB error at each native pixel."""
    red, green, blue = ImageChops.difference(a, b).split()
    errors = ImageChops.lighter(ImageChops.lighter(red, green), blue).histogram()
    n = sum(errors)
    p95 = next(i for i, count in enumerate(accumulate(errors)) if count > math.ceil(.95 * (n - 1)))
    return dict(pixels=n, changed=n - errors[0], above_two=sum(errors[3:]), p95=p95,
                max_delta=max(i for i, count in enumerate(errors) if count))


def analyze(root):
    for build in BUILDS:
        for mode in ("views", "free", "motion", "break", "power", "follow", "replay", "switch", "opening", "repeat"):
            log = (root / build / f"{mode}.log").read_text(encoding="utf-8", errors="replace")
            if set(re.findall(r"BILLIARDS_TONEMAP active=(\w+)", log)) != {"gt7"} or re.search(
                r"BILLIARDS_TONEMAP .*fallback", log
            ):
                raise ValueError(f"GT7 must stay active in {build}/{mode}")
            if mode in ("motion", "break", "power", "follow") and "QA capture aligned" not in log:
                raise ValueError(f"Recapture {build}/{mode} with the synchronized review driver")
    cloth = baize.compare(root)
    contrast = max(abs(row["gain_pct"]) for row in cloth["regions"].values())
    patches, fixed, sequences, motion = {}, {}, {}, {}
    # A shuffled rack is intentionally random. Compare only repeatable poses.
    for name in (*VIEW_NAMES, "free-opening", "free-half", "free-zoom", "free-move",
                 "free-pocket", "free-drag", "free-return"):
        pair = [gt7.load(root, version, name) for version in BUILDS]
        fixed[name] = differences(*pair)
        boxes = {**gt7.TABLE.get(name, {}), **baize.REGIONS.get(name, {})}
        if name in PATCHES:
            boxes["detail"] = PATCHES[name]
        for label, box in boxes.items():
            metrics = gt7.measure_color(*(np.asarray(image.crop(box)) for image in pair))
            patches[f"{name}/{label}"] = dict(box=box, **metrics)
    for take, count in SEQUENCES.items():
        print(f"Checking {count} {take} frames", flush=True)
        frames = []
        changes = []
        previous = None
        for i in range(count):
            name = f"{take}-{i:03}" if count > 100 else f"{take}-{i:02}"
            pair = [gt7.load(root, version, name) for version in BUILDS]
            frames.append(differences(*pair))
            # The close camera follows the pot. A full-screen percentile can
            # otherwise miss a change confined to the cords around the ball.
            if take.startswith("replay-") and i >= 10:
                # The pocket and return presets are scripted at frames 10 and 56.
                box = MOUTH if i < 56 else WEAVE
                metrics = gt7.measure_color(*(np.asarray(image.crop(box)) for image in pair))
                patches[f"{name}/net"] = dict(box=box, **metrics)
            # Compare the strength of frame-to-frame changes in each build,
            # including pixels crossed by moving shadows and reflections.
            if previous:
                changes.append(differences(*(ImageChops.difference(a, b) for a, b in zip(previous, pair))))
            previous = pair
        sequences[take] = frames
        motion[take] = dict(transitions=len(changes), worst_p95=max(m["p95"] for m in changes),
                            above_two=sum(m["above_two"] for m in changes),
                            worst_delta=max(m["max_delta"] for m in changes))
    frames = list(fixed.values()) + [row for rows in sequences.values() for row in rows]
    return dict(
        method="Native PNG pairs at identical camera and physics steps. Per-pixel max absolute RGB error.",
        passed=all(v["passed"] for v in patches.values()) and contrast <= 5
        and all(frame["p95"] <= 2 for frame in frames)
        and all(take["worst_p95"] <= 2 for take in motion.values()),
        comparisons=len(frames), changed_pixels=sum(f["changed"] for f in frames),
        above_two=sum(f["above_two"] for f in frames),
        total_pixels=sum(f["pixels"] for f in frames), worst_p95=max(f["p95"] for f in frames),
        worst_delta=max(f["max_delta"] for f in frames), max_contrast_change_pct=contrast,
        patches=patches, cloth=cloth["regions"], stills=fixed, sequences=sequences, temporal=motion,
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=TEMP / "fps90")
    args = parser.parse_args()
    root = args.root
    report = analyze(root)
    out = root / "report"
    out.mkdir(parents=True, exist_ok=True)
    (out / "fidelity.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    (root / "fps90.html").write_bytes(Path(__file__).with_name("studio.html").read_bytes())
    for name, rows in {
        "views": gt7.VIEWS,
        "details": gt7.DETAILS,
        "cloth": [(view, None) for view in ("nap-with", "nap-against", "shaft", "side-vertical")],
    }.items():
        gt7.sheet(root, rows, BUILDS, 768).save(out / f"{name}.webp", lossless=True, method=4)
    print({k: v for k, v in report.items() if not isinstance(v, dict)})
    if not report["passed"]:
        raise SystemExit(f"Review mismatches in {out / 'fidelity.json'}")


if __name__ == "__main__":
    main()
