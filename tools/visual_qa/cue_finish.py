"""Compare 1080p cue-finish captures from run.py. Requires NumPy and Pillow."""

import argparse
import csv
import shutil
from pathlib import Path

import numpy as np
from PIL import Image


CUES = ("Snooker", "American", "Break", "Jump")
VIEWS = ("switch", "window", "away", "oblique", "address", "close", "lamp", "high")
SHAFT = (955, 555, 965, 599)
ANGLES = range(-180, 180)
ZOOMS = tuple(round(.45 + .025 * step, 3) for step in range(63))


def luma(rgb):
    # Display code values, matching the original screenshot measurement.
    return np.asarray(rgb) @ [0.2126, 0.7152, 0.0722]


def export(output, open_frame, quick_views):
    names = [f"cue-{cue}-{view}" for cue in CUES for view in VIEWS]
    for name in names + ["cue-raised", "cue-draw", "cue-strike"]:
        raw = output / (name + ".rgba")
        open_frame(raw).save(raw.with_suffix(".png"), compress_level=2)
        raw.unlink()
    if not quick_views:
        export_sweep(output, "yaw", ANGLES, 0)
        export_sweep(output, "zoom", ZOOMS, len(ANGLES))
    for cue in CUES:
        print(cue, "window/away", levels_at_window(output, cue).round(1))


def levels_at_window(output, cue):
    levels = []
    for view in ("window", "away"):
        with Image.open(output / f"cue-{cue}-{view}.png") as frame:
            levels.append(np.median(luma(frame.crop(SHAFT))))
    return np.array(levels)


def export_sweep(output, key, positions, offset):
    x, y, right, bottom = SHAFT
    with (output / f"cue-{key}.csv").open("w", newline="") as file:
        writer = csv.writer(file)
        writer.writerow(["cue", key, "median", "p99"])
        for cue in CUES:
            for step, position in enumerate(positions, start=offset):
                path = output / f"cue-{cue}-{step:03}.strip"
                strip = np.fromfile(path, dtype=np.uint8).reshape(bottom - y, right - x, 3)
                # Stay inside the shortest, narrowest shaft even at 0.45x.
                if key == "zoom":
                    strip = strip[:14, 2:8]
                levels = np.percentile(luma(strip), [50, 99])
                writer.writerow([cue, position, *levels.round(3)])
                path.unlink()


def read_sweep(output, key, positions):
    with (output / f"cue-{key}.csv").open(newline="") as file:
        rows = [row for row in csv.DictReader(file) if row["cue"] in CUES]
    if [(r["cue"], float(r[key])) for r in rows] != [
        (cue, pos) for cue in CUES for pos in positions
    ]:
        raise ValueError(f"Incomplete {key} sweep in {output}")
    return np.array([float(r["median"]) for r in rows]).reshape(len(CUES), len(positions))


def compare(before, after, quick_views=False):
    if not quick_views:
        old_sweep = read_sweep(before, "yaw", ANGLES)
        sweep = read_sweep(after, "yaw", ANGLES)
        zoom = read_sweep(after, "zoom", ZOOMS)
    for i, cue in enumerate(CUES):
        old, new = (levels_at_window(directory, cue) for directory in (before, after))
        gap, new_gap = abs(old[0] - old[1]), abs(new[0] - new[1])
        if gap == 0 or new_gap > gap / 2:
            raise ValueError(f"{cue}: window/away spread {gap:.2f} -> {new_gap:.2f}")
        print(f"{cue}: {old.round(1)} -> {new.round(1)}, spread down {1-new_gap/gap:.1%}")
        carbon = cue == "Break"
        if carbon and not 70 <= new[0] <= 90:
            raise ValueError(f"{cue}: carbon shaft outside 70–90 at the window")
        # Check first-frame pipeline readiness and compare untouched parts of
        # the ball, cloth, rail and room. Leave headroom for GPU rounding.
        with (
            Image.open(before / f"cue-{cue}-window.png") as original,
            Image.open(after / f"cue-{cue}-window.png") as settled,
            Image.open(after / f"cue-{cue}-switch.png") as first,
        ):
            if not carbon:
                red, _, blue = np.median(np.asarray(settled.crop(SHAFT)), axis=(0, 1))
                if red - blue < 30:
                    raise ValueError(f"{cue}: loss of warm wood colour at the window")
            for reference, region in (
                (first, (880, 500, 1040, 1030)),
                (original, (943, 509, 977, 531)),
                (original, (400, 550, 800, 660)),
                (original, (430, 716, 850, 838)),
                (original, (300, 200, 1620, 390)),
            ):
                delta = np.asarray(reference.crop(region), dtype=np.int16) - settled.crop(region)
                if np.abs(delta).mean() > 0.25:
                    raise ValueError(f"{cue}: unexpected change in {reference.filename} at {region}")
        if not quick_views:
            # Include the wrap from +179 to -180 degrees.
            values = sweep[i]
            step = np.max(np.abs(np.diff(values, append=values[0])))
            zoom_step = np.max(np.abs(np.diff(zoom[i])))
            print(f"  peak {old_sweep[i].max():.1f} -> {values.max():.1f}, "
                  f"largest steps (yaw, zoom) {step:.2f}, {zoom_step:.2f}")
            if not (step <= 3 and zoom_step <= 5) or (carbon and values.max() > 90):
                raise ValueError(f"{cue}: jump or excess reflection during the sweep")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--quick-views", action="store_true", help="compare stills without angle sweeps")
    args = parser.parse_args()
    compare(args.before, args.after, args.quick_views)
    if args.before.name == "before" and args.after == args.before.with_name("after"):
        viewer = args.before.parent / "cue-finish.html"
        shutil.copyfile(Path(__file__).with_name("studio.html"), viewer)
        print(viewer)
