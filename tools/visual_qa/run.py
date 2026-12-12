"""Compare a saved workspace and the current workspace using identical Release review systems.

    python tools/visual_qa/run.py target/visual-qa/baseline-src before
    python tools/visual_qa/run.py . after

Requires Rust, Python 3.10+ and Pillow. Output is saved in target/visual-qa/<label>.
All instrumentation and reference trajectories are installed in an isolated copy.
"""
import argparse
import json
import math
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from PIL import Image


ROOT = Path(__file__).resolve().parents[2]
TEMP = ROOT / "target/visual-qa"
SIZE = (1920, 1080)
MODES = ("views", "bench", "shots", "motion")
# Capture counts and frame durations in milliseconds.
CLIPS = {
    "motion": (("pan", 16, 100), ("roll", 20, 100)),
    "break": (("break", 30, 80),),
    "spin-demo": (("tip", 125, 40),),
}
FREE_VIEWS = ("opening", "zoom", "move", "pocket", "drag", "return", "shuffle")
SPIN_VIEWS = ("center", "high-right", "locked", "low-left", "limit", "backswing", "strike", "settings", "help")
VIEW_NAMES = (
    "aim", "overview", "pocket", "corner", "side",
    "nap-with", "nap-against", "resin-ball", "resin-cue",
    "snooker", "snooker-detail", "american", "settings", "mouse", "spread", "rack", "rack-detail",
)
WINDOW_SETTINGS = """resolution: bevy::window::WindowResolution::new(1920, 1080).with_scale_factor_override(1.),
                focused: false,
                visible: false,
                decorations: false,
                window_level: bevy::window::WindowLevel::AlwaysOnBottom,
                position: bevy::window::WindowPosition::At(IVec2::ZERO),
                present_mode: bevy::window::PresentMode::AutoNoVsync,"""


def add_review_layouts(assets):
    # Reference trajectories belong to the isolated QA workspace. The game
    # ships only its free-play opening and has no practice selection keys.
    folder = assets / "practices"
    for layout, cue, target, aim in [
        ("straight", (-0.64, 0.0), (0.24, 0.0), (1.0, 0.0)),
        ("cut", (-0.64, 0.0), (0.24, 0.033), (1.0, 0.0)),
        ("cushion", (-0.56, -0.14), (0.56, -0.30), (0.8, 0.6)),
        ("jaw", (0.0435, 0.475), (-0.8, -0.42), (0.0, 1.0)),
        ("side-pocket", (0.0, 0.475), (-0.8, -0.42), (0.0, 1.0)),
    ]:
        fixture = f"""(
    id: "{layout}", name: "{layout}",
    table: "chinese-nine-foot", cloth: "chinese-cloth",
    balls: [
        (id: "cue", role: Cue, position: (x: {cue[0]}, z: {cue[1]})),
        (id: "object", role: Object, position: (x: {target[0]}, z: {target[1]})),
    ],
    aim: (x: {aim[0]}, z: {aim[1]}),
)"""
        (folder / f"{layout}.ron").write_text(fixture, encoding="utf-8")
    opening = "free" if (folder / "free.ron").is_file() else "rack"
    if not (folder / "spread.ron").is_file():
        # Expose all 15 pigments to the camera for the material review.
        layout = (folder / "free.ron").read_text(encoding="utf-8")
        layout = layout.replace('id: "free"', 'id: "spread"')
        def scatter(match):
            i = int(match[2]) - 1
            return f"{match[1]}(x: {-0.35 + 0.31 * (i % 5):.3f}, z: {-0.38 + 0.19 * ((i * 3 + i // 5) % 5):.3f})"
        layout = re.sub(r'(id: "(\d+)", role: Object, position: )\([^)]+\)', scatter, layout)
        (folder / "spread.ron").write_text(layout, encoding="utf-8")
    names = ["straight", "cut", "cushion", "jaw", "side-pocket", opening, "spread"]
    paths = ", ".join(f'"practices/{name}.ron"' for name in names)
    catalog = (assets / "catalog.ron").read_text(encoding="utf-8")
    catalog = re.sub(r"practices:\s*\[[^\]]*\]", f"practices: [{paths}]", catalog)
    (assets / "qa-catalog.ron").write_text(catalog, encoding="utf-8")


def prepare(source, work):
    for name in ("Cargo.toml", "Cargo.lock"):
        shutil.copy2(source / name, work / name)
    shutil.copytree(source / "crates", work / "crates", copy_function=shutil.copy)
    shutil.copytree(source / "assets", work / "assets", ignore=shutil.ignore_patterns("*.player.ron"))
    desktop = work / "crates/billiards-desktop"
    entry = (desktop / "src/main.rs").read_text(encoding="utf-8")
    entry, plugin_count = re.subn(
        r"\.run\(\);", ".add_plugins(visual_review::VisualReview)\n        .run();", entry
    )
    entry = entry.replace("window.set_maximized(true);", "window.set_maximized(false);")
    entry = re.sub(r"^[ \t]*present_mode:[^\n]*,\n", "", entry, flags=re.MULTILINE)
    entry, window_count = re.subn(r"resolution: [^\n]+", WINDOW_SETTINGS, entry, count=1)
    assert (plugin_count, window_count) == (1, 1), "check the desktop entry point"
    (desktop / "src/review.rs").write_text("mod visual_review;\n" + entry, encoding="utf-8")
    shutil.copy2(Path(__file__).with_name("driver.rs"), desktop / "src/visual_review.rs")
    with (desktop / "Cargo.toml").open("a", encoding="utf-8") as manifest:
        manifest.write('\n[[bin]]\nname="billiards-visual-review"\npath="src/review.rs"\n')
        # The comparative view and timing passes also build pre-spin versions.
        manifest.write('\n[features]\nreview-spin=[]\n')
        if 'fn adjusting_tip(' in (desktop / "src/controls.rs").read_text(encoding="utf-8"):
            manifest.write('default=["review-spin"]\n')
    add_review_layouts(work / "assets")


def export_frames(output, mode):
    def open_frame(raw):
        return Image.frombytes("RGBA", SIZE, raw.read_bytes()).convert("RGB")

    if mode in CLIPS:
        for take, count, duration in CLIPS[mode]:
            sequence = sorted(output.glob(take + "-*.rgba"))
            assert len(sequence) == count, "missing motion frames"
            frames = [
                open_frame(raw).resize((960, 540), Image.Resampling.LANCZOS) for raw in sequence
            ]
            frames[0].save(
                output / (take + ".webp"), save_all=True, append_images=frames[1:],
                duration=duration, loop=0, quality=88,
            )
            for raw in sequence:
                raw.unlink()
        return
    if mode in ("calibrate", "free", "spin"):
        names = {
            "calibrate": ("bank-default", "bank-softer"),
            "free": [f"free-{s}" for s in FREE_VIEWS],
            "spin": [f"spin-{s}" for s in SPIN_VIEWS],
        }[mode]
        for key in names:
            raw = output / (key + ".rgba")
            open_frame(raw).save(raw.with_suffix(".png"))
            raw.unlink()
        return
    captures = (
        [output / (name + ".rgba") for name in VIEW_NAMES]
        if mode == "views"
        else sorted(output.glob("shot-*.rgba"))
    )
    if mode == "shots":
        assert len(captures) == 18, "five trajectories and the pocket descent must be captured"
    for raw in captures:
        open_frame(raw).save(raw.with_suffix(".png"))
        raw.unlink()


def clear_outputs(output, mode):
    # Retain other passes when e.g. re-measuring only the frame time.
    if mode == "views":
        names = [view + extension for view in VIEW_NAMES for extension in (".rgba", ".png")]
    elif mode == "bench":
        names = ["perf.json", "frame-ms.csv"]
    elif mode == "shots":
        names = ["shot-*.rgba", "shot-*.png"]
    elif mode in CLIPS:
        names = [take + suffix for take, _, _ in CLIPS[mode] for suffix in ("-*.rgba", ".webp")]
    elif mode == "calibrate":
        names = ["bank-*.rgba", "bank-*.png"]
    elif mode in ("free", "spin"):
        names = [f"{mode}-*.rgba", f"{mode}-*.png"]
    else:
        raise ValueError(mode)
    for pattern in names:
        for path in output.glob(pattern):
            path.unlink()


def summarize(output, log):
    values = sorted(map(float, (output / "frame-ms.csv").read_text().splitlines()))
    n = len(values)
    adapter = re.search(r'AdapterInfo \{ name: "([^"]+)"', log)
    if not adapter:
        raise RuntimeError("missing adapter in renderer startup log")
    summary = {
        "width": SIZE[0],
        "height": SIZE[1],
        "adapter": adapter.group(1),
        "samples": n,
        "p50_ms": values[math.ceil(.50 * n) - 1],
        "p95_ms": values[math.ceil(.95 * n) - 1],
        "p99_ms": values[math.ceil(.99 * n) - 1],
        "average_fps": 1000 * n / sum(values),
        "method": "Uncapped update-to-update wall time, 8s warmup plus 30s pan/stroke/rolling. No screenshot readbacks during measurement.",
    }
    (output / "perf.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    print(summary, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("label", choices=["before", "after", "review", "control", "feel", "free", "spin"])
    parser.add_argument("--modes", nargs="+", default=MODES, choices=(*MODES, "break", "calibrate", "free", "spin", "spin-demo"))
    parser.add_argument("--reuse-exe", action="store_true", help="rerun a previously prepared copy")
    parser.add_argument("--adapter", help="require a specific GPU name or substring")
    args = parser.parse_args()
    work = TEMP / (args.label + "-workspace")
    output = TEMP / args.label
    work.mkdir(parents=True, exist_ok=True)
    output.mkdir(parents=True, exist_ok=True)
    suffix = ".exe" if os.name == "nt" else ""
    exe = work / ("review" + suffix)
    if not args.reuse_exe:
        # Cargo excludes its target directory when tracking Rust source changes.
        # Build the review sources outside that directory, then keep only the
        # executable and runtime content in the persistent capture workspace.
        with tempfile.TemporaryDirectory(prefix="billiards-review-") as tmp:
            src = Path(tmp)
            prepare(args.source.resolve(), src)
            subprocess.run(
                ["cargo", "build", "--release", "--locked", "--bin", "billiards-visual-review",
                 "--target-dir", str(ROOT / "target")], cwd=src, check=True,
            )
            shutil.copy2(ROOT / "target/release" / ("billiards-visual-review" + suffix), exe)
            shutil.copytree(src / "assets", work / "assets", dirs_exist_ok=True)
    for mode in args.modes:
        # C cycles save a profile. An earlier interrupted pass must not change initial settings.
        for profile in ("catalog.player.ron", "qa-catalog.player.ron"):
            (work / "assets" / profile).unlink(missing_ok=True)
        clear_outputs(output, mode)
        env = dict(
            os.environ,
            BILLIARDS_QA_MODE=mode,
            BILLIARDS_QA_OUT=str(output),
            BEVY_ASSET_ROOT=str(work),
            RUST_LOG="warn,bevy_render::renderer=info,billiards_visual_review=info",
        )
        if args.adapter:
            env["WGPU_ADAPTER_NAME"] = args.adapter
        log_path = output / (mode + ".log")
        catalog = "catalog.ron" if mode in ("free", "spin", "spin-demo") else "qa-catalog.ron"
        with log_path.open("w", encoding="utf-8") as log:
            result = subprocess.run(
                [str(exe), str(work / "assets" / catalog)], cwd=work,
                env=env, stdout=log, stderr=log, timeout=200,
            )
        text = log_path.read_text(encoding="utf-8", errors="replace")
        if result.returncode or re.search(r"\bERROR\b", text):
            raise RuntimeError(text[-4500:])
        if args.adapter:
            chosen = re.search(r'AdapterInfo \{ name: "([^"]+)"', text)
            if not chosen or args.adapter.casefold() not in chosen.group(1).casefold():
                raise RuntimeError("requested GPU was unavailable, see " + str(log_path))
        if mode == "bench":
            summarize(output, text)
        else:
            export_frames(output, mode)
        print(mode, "complete", output, flush=True)


if __name__ == "__main__":
    main()
