"""Check the GT7 captures and make comparison sheets (Python 3.10+, Pillow, NumPy).

Run python -B tools/visual_qa/gt7.py after collecting views and free for all
three builds, plus switch, motion and replay with --keep-native for both looks.
Measurements use the original 1080p PNGs. WebP sheets are for inspection only.
Use --probe to verify the GT7 lookup on both sides of the table mask. This
also requires the LUT baker's SciPy and zstandard dependencies.
"""
import argparse
import json
import shutil
import sys
import tempfile
from itertools import groupby
from pathlib import Path

import numpy as np
from PIL import Image

from run import SIZE, TEMP, VIEW_NAMES, run_pass


ROOT = TEMP / "gt7"
BUILDS = ("studio-before", "studio-after", "studio-mask")

# Predetermined native-pixel boxes, excluding UI and silhouette edges. Never
# select the colour-graded pixels from the very mask we are trying to validate.
TABLE = {
    "free-opening": {
        "bed": (250, 720, 730, 805),
        "cushion face": (506, 319, 800, 336),
    },
    "nap-with": {"bed": (360, 810, 950, 965)},
    "nap-against": {"bed": (360, 810, 950, 965)},
    "overview": {
        "bed": (690, 260, 1218, 460),
        "cushion top": (620, 138, 820, 158),
        "dark timber": (131, 212, 153, 328),
        "lacquer reflection": (620, 112, 820, 126),
    },
    "side-vertical": {
        "cushion top": (210, 500, 705, 590),
        "dark timber": (265, 315, 733, 365),
        "lacquer reflection": (265, 426, 733, 466),
    },
    "lip": {
        "dark timber": (1370, 488, 1520, 556),
        "cushion top": (1320, 653, 1460, 716),
    },
}
MIDTONES = {
    "resin-cue": (820, 336, 1100, 748),
    "inlay": (768, 370, 1776, 495),
    "club": (16, 86, 1760, 520),
}
EXCLUDED = {
    **MIDTONES,
    "free-opening": (950, 795, 968, 985),  # cue shaft in front of the bed
    "lip": (955, 362, 1120, 432),  # leather
    "side-vertical": (946, 440, 974, 488),  # pocket opening
}
CLIP_BOX = (160, 82, 1780, 1000)


def load(root, build, view):
    path = root / build / f"{view}.png"
    with Image.open(path) as image:
        if image.size != SIZE:
            raise ValueError(f"{path} must be a native {SIZE} screenshot")
        return image.convert("RGB")


def measure_color(before, after):
    medians = np.median([before, after], axis=(1, 2))
    changes = np.abs(medians[1] - medians[0])
    error = np.abs(before.astype(np.int16) - after).max(axis=2)
    p95 = int(np.percentile(error, 95, method="higher"))
    return dict(rgb=medians.tolist(), median_delta=changes.tolist(), p95=p95,
                pixels=int(error.size), changed_pixels=int(np.count_nonzero(error)),
                max_delta=int(error.max()),
                passed=bool(changes.max() <= 1 and p95 <= 2))


def measure_luma(before, after):
    # Match the same pixels on both sides. Selecting midtones again in the
    # second capture would discard the pixels that shifted out of the band.
    old, new = (image @ [0.2126, 0.7152, 0.0722] for image in (before, after))
    selected = (old >= 96) & (old <= 160)
    if not selected.any():
        raise ValueError("No baseline midtones. Check the camera and exposure.")
    means = [float(y[selected].mean()) for y in (old, new)]
    delta = 100 * (means[1] / means[0] - 1)
    changed = int(np.any(before != after, axis=2).sum())
    return dict(pixels=int(selected.sum()), mean_y=[round(y, 4) for y in means],
                delta_pct=round(delta, 4), changed_in_box=changed,
                passed=abs(delta) <= 5 and changed > 0)


def clipping(before, after, mask):
    # Ignore fractional MSAA coverage, UI and table materials. "White"
    # tracks three-channel clipping separately from saturated single channels.
    included = (mask <= 1).all(axis=2)
    count = int(included.sum())
    result = {"pixels": count}
    if count:
        full = [rgb[included] == 255 for rgb in (before, after)]
        for name, test in (("white", np.all), ("any_channel", np.any)):
            rates = [float(test(pixels, axis=1).mean()) * 100 for pixels in full]
            result[name + "_pct"] = [round(rate, 6) for rate in rates]
            result[name + "_delta_pp"] = round(rates[1] - rates[0], 6)
    return result


def analyze(root):
    checks = []
    peaks = {}
    edge_levels = {}
    # F3 randomizes free-shuffle. The deterministic spread fixture exposes
    # the same pigments in the same places for each build.
    views = [v for v in VIEW_NAMES if v not in ("settings", "mouse")]
    for view in views + ["free-opening", "free-half", "free-zoom"]:
        frames = [load(root, build, view) for build in BUILDS]

        def patch(box):
            return [np.asarray(image.crop(box)) for image in frames]

        for name, box in TABLE.get(view, {}).items():
            before, after, mask = patch(box)
            stats = measure_color(before, after)
            stats["min_mask"] = int(mask.min())
            stats["passed"] &= stats["min_mask"] >= 254
            checks.append(dict(view=view, surface=name, box=box, **stats))
        if view in EXCLUDED:
            box = EXCLUDED[view]
            before, after, mask = patch(box)
            stats = measure_luma(before, after) if view in MIDTONES else {}
            stats["max_mask"] = int(mask.max())
            stats["passed"] = stats.get("passed", True) and stats["max_mask"] <= 1
            checks.append(dict(view=view, surface="outside table grade", box=box, **stats))
        before, after, mask = patch(CLIP_BOX)
        peaks[view] = clipping(before, after, mask)
        if view in ("shaft", "inlay", "corner-vertical", "overview", "resin-cue"):
            counts = np.bincount(mask[:, :, 0].ravel())
            edge_levels[view] = {int(i): int(counts[i]) for i in np.flatnonzero(counts)}

    # A binary mask can pass all the flat colour patches while breaking the
    # anti-aliased silhouette. Allow for R8 resolve and sRGB rounding.
    expected = np.array([0, 137, 188, 225, 255])
    coverage_ok = {
        view: len(levels) == 5 and bool(np.all(np.abs(np.array(list(levels)) - expected) <= 1))
        for view, levels in edge_levels.items()
    }
    return {
        "passed": all(c["passed"] for c in checks) and all(coverage_ok.values()),
        "method": {
            "order": BUILDS[:2],
            "size": SIZE,
            "boxes": "x0 y0 x1 y1, top left origin, exclusive right and bottom",
            "table": "RGB median delta <= 1 per channel, P95(max |dRGB|) <= 2",
            "mask": "RGB >= 254 on graded table surfaces, <= 1 elsewhere. Both use GT7.",
            "luma": "Encoded sRGB Y' = .2126 R' + .7152 G' + .0722 B'. Mean over baseline "
                    "96..160 inclusive, relative change within 5%, at least one changed pixel in box.",
            "clipping_box": CLIP_BOX,
            "clipping": "Black mask only. All vs any RGB channel at 255. Reported as "
                        "percent and percentage point changes, for review.",
            "mask_histograms": "sRGB code to pixel count in clipping_box. Expect five "
                               "levels for zero to four covered MSAA samples, within "
                               "one code of 0, 137, 188, 225 and 255.",
        },
        "checks": checks,
        "clipping": peaks,
        "mask_histograms": edge_levels,
        "coverage_passed": coverage_ok,
    }


def probe_lut(root, checks, adapter):
    """Matching the old colours alone would also pass with a Tony bypass."""
    sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "art"))
    try:
        from bake_gt7 import SIZE as LUT_SIZE, encode_ktx2
    finally:
        sys.path.pop(0)

    # Use a disposable copy. Never replace the game's or the review's real LUT.
    with tempfile.TemporaryDirectory(prefix="gt7-probe-") as folder:
        work = Path(folder) / "work"
        shutil.copytree(root / "studio-after-workspace", work,
                        ignore=shutil.ignore_patterns("*.player.ron"))
        rgba = np.full((LUT_SIZE, LUT_SIZE, LUT_SIZE, 4), 0.25, dtype="<f2")
        rgba[..., 3] = 1
        (work / "assets/studio/gt7.ktx2").write_bytes(encode_ktx2(rgba))
        exe = work / ("review.exe" if sys.platform == "win32" else "review")
        for mode in ("views", "free"):
            run_pass(exe, Path(folder) / "probe", mode, adapter, quick_views=True, mapping="gt7")
        # Linear 0.25 is sRGB 137. Allow a code for the final dither.
        for view, patches in groupby(checks, key=lambda c: c["view"]):
            frame = load(Path(folder), "probe", view)
            for check in patches:
                rgb = np.asarray(frame.crop(check["box"]), dtype=np.int16)
                error = int(np.abs(rgb - 137).max())
                check["probe_max_delta"] = error
                check["passed"] &= error <= 1


# Each row uses identical 16:9 crops across builds.
VIEWS = [(view, None) for view in ("free-opening", "switch-10", "spread", "club")]
DETAILS = [
    ("inlay", (420, 80, 1796, 854)),
    ("reflections", (144, 6, 1664, 861)),
    ("lip", (144, 80, 1776, 998)),
    ("roll-03", (576, 216, 1344, 648)),
    ("replay-corner-039", (144, 80, 1776, 998)),
]
MASK = [(view, None) for view in ("shaft", "inlay", "corner-vertical")]


def sheet(root, rows, builds, width):
    height = width * 9 // 16
    gap = 6
    size = ((width + gap) * len(builds) - gap, (height + gap) * len(rows) - gap)
    canvas = Image.new("RGB", size, "#222324")
    for i, (view, box) in enumerate(rows):
        for column, build in enumerate(builds):
            frame = load(root, build, view)
            tile = frame.resize((width, height), Image.Resampling.LANCZOS, box=box)
            canvas.paste(tile, (column * (width + gap), i * (height + gap)))
    return canvas


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--metrics-only", action="store_true")
    parser.add_argument("--probe", action="store_true", help="test all swatches with a constant GT7 LUT")
    parser.add_argument("--adapter", help="require this GPU for --probe")
    args = parser.parse_args()
    results = analyze(args.root)
    if args.probe:
        probe_lut(args.root, results["checks"], args.adapter)
        results["method"]["probe"] = "Constant 0.25 linear GT7 LUT. All swatches must be sRGB 137 +/- 1."
        results["passed"] &= all(check["passed"] for check in results["checks"])
    out = args.root / "report"
    out.mkdir(parents=True, exist_ok=True)
    (out / "gt7.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    if not args.metrics_only:
        # Reuse the native PNG slider beside the three review directories.
        (args.root / "gt7.html").write_bytes(Path(__file__).with_name("studio.html").read_bytes())
        for name, rows, builds, width in (
            ("views", VIEWS, BUILDS[:2], 768),
            ("details", DETAILS, BUILDS[:2], 768),
            ("mask", MASK, BUILDS[1:], 576),
        ):
            image = sheet(args.root, rows, builds, width)
            image.save(out / f"gt7-{name}.webp", quality=94, method=5)
    for check in results["checks"]:
        if not check["passed"] or "delta_pct" in check:
            print(check)
    for view, passed in results["coverage_passed"].items():
        if not passed:
            print("Unexpected mask levels:", view, results["mask_histograms"][view])
    if not results["passed"]:
        raise SystemExit(f"GT7 image checks failed. See {out / 'gt7.json'}")
    print(f"{len(results['checks'])} GT7 image checks and "
          f"{len(results['coverage_passed'])} MSAA checks passed. See {out}")


if __name__ == "__main__":
    main()
