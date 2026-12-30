"""Compare a saved workspace and the current workspace using identical Release review systems.

    python tools/visual_qa/run.py target/visual-qa/baseline-src before
    python tools/visual_qa/run.py . after

Requires Rust, Python 3.10+ and Pillow. Output is saved in target/visual-qa/<label>.
All instrumentation and reference trajectories are installed in an isolated copy.
"""
import argparse
import hashlib
import json
import math
import os
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
TEMP = ROOT / "target/visual-qa"
SIZE = (1920, 1080)
MODES = ("views", "bench", "shots", "motion")
# Capture counts and frame durations in milliseconds.
CLIPS = {
    "motion": (("pan", 16, 100), ("roll", 20, 100)),
    "break": (("break", 30, 80),),
    "power": (("power", 125, 40),),
    "follow": (("follow", 125, 40),),
    # One frame per 240 Hz tick, played back at 40 fps.
    "power-slow": (("power-slow", 180, 25),),
    "follow-slow": (("follow-slow", 180, 25),),
    "spin-demo": (("tip", 125, 40),),
    "stroke": (("stroke", 205, 20),),
    "delivery": tuple((f"delivery-{take}", 100, 20) for take in range(5)),
    "contact": tuple((f"contact-{take}", 31, 20) for take in range(5)),
    "replay": tuple((name, 138, 40) for name in ("replay-side", "replay-corner")),
}
FREE_VIEWS = ("opening", "half", "zoom", "move", "pocket", "drag", "return", "shuffle")
RACK_VIEWS = ("nine", "six", "four", "eight", "cue", "draw", "observe", "settings",
              "detail", "scatter", "template", "settled", "next-cue",
              "template-nine", "template-six", "no-template-four")
SPIN_VIEWS = ("center", "high-right", "locked", "low-left", "limit", "backswing", "strike", "settings", "help")
ORBIT_VIEWS = (
    "address", "enter", "pan", "rotate", "help", "exit", "exit-held", "rolling",
    "replay", "replay-help", "manual", "restored", "wide", "rerack",
)
VIEW_NAMES = (
    "aim", "overview", "pocket", "corner", "side",
    "nap-with", "nap-against", "resin-ball", "resin-cue",
    "snooker", "snooker-detail", "american", "settings", "mouse", "spread", "rack", "rack-detail",
    "inlay", "lip", "club", "shaft",
    "ferrule", "reflections", "side-vertical", "corner-vertical",
    "side-bed", "corner-bed", "side-return", "corner-return",
    "corner-flap", "side-flap", "corner-end",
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
        ("corner-pocket", (0.99, 0.355), (1.155, 0.52), (0.70710678, 0.70710678)),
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
        if layout == "corner-pocket":
            fixture = fixture.replace('id: "object"', 'id: "10"')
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
    (folder / "optics.ron").write_text("""(
    id: "optics", name: "optics",
    table: "chinese-nine-foot", cloth: "chinese-cloth",
    balls: [
        (id: "cue", role: Cue, position: (x: -0.64, z: 0.0)),
        (id: "10", role: Object, position: (x: -0.573, z: -0.004)),
        (id: "3", role: Object, position: (x: -0.605, z: 0.058)),
        (id: "8", role: Object, position: (x: -0.664, z: 0.075)),
    ],
    aim: (x: 1.0, z: 0.0),
)""", encoding="utf-8")
    names = ["straight", "cut", "cushion", "jaw", "side-pocket", opening, "spread", "optics", "corner-pocket"]
    paths = ", ".join(f'"practices/{name}.ron"' for name in names)
    catalog = (assets / "catalog.ron").read_text(encoding="utf-8")
    catalog = re.sub(r"practices:\s*\[[^\]]*\]", f"practices: [{paths}]", catalog)
    (assets / "qa-catalog.ron").write_text(catalog, encoding="utf-8")


def prepare(source, work, binary="billiards-visual-review", *, vsync=False):
    for name in ("Cargo.toml", "Cargo.lock"):
        shutil.copy2(source / name, work / name)
    shutil.copytree(source / "crates", work / "crates", copy_function=shutil.copy)
    shutil.copytree(source / "assets", work / "assets", ignore=shutil.ignore_patterns("*.player.ron"))
    # The review shares Bevy's expensive build cache with the game. Cargo
    # otherwise gives the local libraries in these copied workspaces the
    # same filenames as the real ones, even when their APIs differ. A
    # marker on the common domain crate separates all three local rlibs.
    domain = work / "crates/billiards-domain/Cargo.toml"
    with domain.open("a", encoding="utf-8") as manifest:
        manifest.write(f'\n[features]\ndefault=["{binary}"]\n{binary}=[]\n')
    desktop = work / "crates/billiards-desktop"
    entry = (desktop / "src/main.rs").read_text(encoding="utf-8")
    # Separate invocations of opening/repeat/break must start from the same rack.
    if "with_rack_seed" in (work / "crates/billiards-game/src/lib.rs").read_text(encoding="utf-8"):
        entry = entry.replace("GamePlugin::new(catalog)", "GamePlugin::new(catalog).with_rack_seed(42)")
    entry, plugin_count = re.subn(
        r"\.run\(\);", ".add_plugins(visual_review::VisualReview)\n        .run();", entry
    )
    entry = entry.replace("window.set_maximized(true);", """window.set_maximized(false);
    if std::env::var_os("BILLIARDS_QA_PRESENT").is_some() {
        window.visible = true;
        window.window_level = bevy::window::WindowLevel::Normal;
        window.mode = bevy::window::WindowMode::BorderlessFullscreen(bevy::window::MonitorSelection::Current);
        window.present_mode = bevy::window::PresentMode::AutoVsync;
    }""")
    entry = re.sub(r"^[ \t]*present_mode:[^\n]*,\n", "", entry, flags=re.MULTILINE)
    settings = WINDOW_SETTINGS.replace("AutoNoVsync", "AutoVsync") if vsync else WINDOW_SETTINGS
    entry, window_count = re.subn(r"resolution: [^\n]+", settings, entry, count=1)
    assert (plugin_count, window_count) == (1, 1), "check the desktop entry point"
    (desktop / "src/review.rs").write_text("mod visual_review;\n" + entry, encoding="utf-8")
    shutil.copy2(Path(__file__).with_name("driver.rs"), desktop / "src/visual_review.rs")
    shutil.copy2(Path(__file__).with_name("stroke_review.rs"), desktop / "src/stroke_review.rs")
    shutil.copy2(Path(__file__).with_name("flight_review.rs"), desktop / "src/flight_review.rs")
    shutil.copy2(Path(__file__).with_name("clearance_review.rs"), desktop / "src/clearance_review.rs")
    shutil.copy2(Path(__file__).with_name("flex_review.rs"), desktop / "src/flex_review.rs")
    shutil.copy2(Path(__file__).with_name("cue_review.rs"), desktop / "src/cue_review.rs")
    with (desktop / "Cargo.toml").open("a", encoding="utf-8") as manifest:
        manifest.write(f'\n[[bin]]\nname="{binary}"\npath="src/review.rs"\n')
        # The comparative view and timing passes also build pre-spin versions.
        manifest.write('\n[features]\nreview-spin=[]\nreview-replay=[]\nreview-racks=[]\nreview-snakes=[]\nreview-stroke=[]\nreview-delivery=[]\nreview-profiles=[]\nreview-flight=[]\nreview-clearance=[]\n')
        manifest.write('review-sampled=[]\nreview-flex=[]\nreview-orbit=[]\nreview-playable-cues=[]\n')
        features = []
        settings = desktop / "src/settings.rs"
        if settings.is_file() and 'pub const PLAYABLE:' in settings.read_text(encoding="utf-8"):
            features.append("review-playable-cues")
        if (desktop / "src/controls/observer.rs").is_file():
            features.append("review-orbit")
        if (desktop / "src/strike_audio/mixer.rs").is_file():
            features.append("review-sampled")
        controls = (desktop / "src/controls.rs").read_text(encoding="utf-8")
        if 'fn auto_adjusted(' in controls:
            features.append("review-clearance")
        if (desktop / "src/flex.rs").is_file():
            features.append("review-flex")
        if 'fn adjusting_angle(' in controls:
            features.append("review-flight")
        if 'fn adjusting_tip(' in controls:
            features.append("review-spin")
        if 'fn holding_cue(' in controls:
            features.append("review-stroke")
        if (desktop / "src/strike_audio.rs").is_file():
            features.append("review-delivery")
        if (desktop / "src/impact.rs").is_file():
            features.append("review-profiles")
        if (desktop / "src/replay.rs").is_file():
            features.append("review-replay")
        if (desktop / "src/hud/racks.rs").is_file():
            features.append("review-racks")
            if "SnakeHorizontal" in (desktop / "src/hud/racks.rs").read_text(encoding="utf-8"):
                features.append("review-snakes")
        manifest.write(f'default={json.dumps(features)}\n')
    add_review_layouts(work / "assets")


def check_orbit_views(output):
    """Check the rendered play area as well as the driver's camera transforms."""
    from PIL import ImageChops, ImageStat

    def play_area(name):
        with Image.open(output / f"orbit-{name}.png") as image:
            return image.crop((0, 200, SIZE[0], 950))

    # The HUD changes between modes. Below it the same table, balls, cue
    # and lights should be visible even on the first frame of a camera cut.
    for reference, views in [
        ("address", ("enter", "exit", "exit-held")),
        ("wide", ("replay", "restored", "rerack")),
    ]:
        expected = play_area(reference)
        for view in views:
            error = ImageChops.difference(expected, play_area(view))
            # Allow sub-level differences from GPU rounding and dithering.
            if max(ImageStat.Stat(error).mean) > 0.25:
                raise RuntimeError(f"Orbit view differs from {reference} on {view}")


def export_frames(output, mode, keep_native=False, quick_views=False):
    def open_frame(raw):
        return Image.frombytes("RGBA", SIZE, raw.read_bytes()).convert("RGB")

    if mode == "flight":
        from flight import export
        export(output, keep_native)
        return
    if mode == "flex":
        from compare_flex import export
        export(output, keep_native)
        return
    if mode == "cue-finish":
        from cue_finish import export
        export(output, open_frame, quick_views)
        return
    if mode in ("transport", "lighting"):
        for i in range(64 if mode == "transport" else 43):
            raw = output / f"{mode}-{i:02}.rgba"
            open_frame(raw).save(raw.with_suffix(".png"), compress_level=2)
            raw.unlink()
        return
    if mode == "switch":
        for i in range(24):
            raw = output / f"switch-{i:02}.rgba"
            im = open_frame(raw)
            # Unobstructed cloth in both views of the free-play opening.
            r, g, b = im.crop((680, 695, 775, 745)).resize((1, 1)).getpixel((0, 0))
            if g < 70 or g - max(r, b) < 30:
                im.save(raw.with_suffix(".png"))
                raise RuntimeError(f"Missing cloth on camera transition frame {i}: {(r, g, b)}")
            if keep_native or i in (3, 4, 15, 16):
                im.save(raw.with_suffix(".png"), compress_level=2)
            raw.unlink()
        return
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
            for index, raw in enumerate(sequence):
                if (keep_native or mode in ("delivery", "contact")
                        or (mode == "stroke" and index in (6, 25, 30, 31, 32, 35, 185, 186))
                        or (mode == "replay" and index in (0, 9, 28, 34, 39, 44, 51, 70, 81, 93, 115, 137))):
                    open_frame(raw).save(raw.with_suffix(".png"), compress_level=2)
            for raw in sequence:
                raw.unlink()
        return
    if mode == "profiles":
        names = ["snooker", "break", "hud"]
        for take in range(9):
            names.extend([f"panel-{take}", f"stop-{take}"])
            names.extend(f"{take}-{i:02}" for i in range(24, 45))
        for name in names:
            raw = output / f"profiles-{name}.rgba"
            open_frame(raw).save(raw.with_suffix(".png"), compress_level=2)
            raw.unlink()
        return
    if mode in ("calibrate", "free", "spin", "racks", "orbit", "dry-run", "clearance"):
        names = {
            "calibrate": ("bank-default", "bank-softer"),
            "clearance": [f"clearance-{s}" for s in (
                "lift", "rail", "ball", "mouth", "rail-contact", "rail-follow", "ball-contact", "ball-follow",
            )],
            "free": [f"free-{s}" for s in FREE_VIEWS],
            "racks": [f"racks-{s}" for s in RACK_VIEWS],
            "orbit": [f"orbit-{s}" for s in ORBIT_VIEWS],
            "spin": [f"spin-{s}" for s in SPIN_VIEWS],
            "dry-run": ["dry-run-panel", "dry-run-pull", "dry-run-hit", "dry-run-result"],
        }[mode]
        if mode == "racks" and (output / "racks-snake-vertical.rgba").exists():
            names.extend(["racks-snake-horizontal", "racks-snake-vertical"])
        for key in names:
            raw = output / (key + ".rgba")
            open_frame(raw).save(raw.with_suffix(".png"), compress_level=2)
            raw.unlink()
        if mode == "orbit":
            check_orbit_views(output)
        return
    captures = (
        [output / (name + ".rgba") for name in VIEW_NAMES]
        if mode == "views"
        else sorted(output.glob("shot-*.rgba"))
    )
    if mode == "shots":
        assert len(captures) == 18, "five trajectories and the pocket descent must be captured"
    for raw in captures:
        open_frame(raw).save(raw.with_suffix(".png"), compress_level=2)
        raw.unlink()


def clear_outputs(output, mode):
    # Retain other passes when e.g. re-measuring only the frame time.
    if mode == "views":
        names = [view + extension for view in VIEW_NAMES for extension in (".rgba", ".png")]
    elif mode in ("opening", "repeat"):
        names = []
    elif mode == "bench":
        names = ["perf.json", "frame-ms.csv"]
    elif mode == "bench16":
        names = ["perf-16.json", "frame-ms-16.csv"]
    elif mode == "benchplay":
        names = ["perf-play.json", "frame-ms-play.csv"]
    elif mode == "benchcue":
        names = ["perf-cue.json", "frame-ms-cue.csv"]
    elif mode == "cue-finish":
        names = ["cue-*.rgba", "cue-*.strip", "cue-*.png", "cue-yaw.csv", "cue-zoom.csv"]
    elif mode == "shots":
        names = ["shot-*.rgba", "shot-*.png"]
    elif mode in CLIPS:
        names = [take + suffix for take, _, _ in CLIPS[mode] for suffix in ("-*.rgba", "-*.png", ".webp")]
    elif mode == "flight":
        names = ["flight-*.rgba", "flight-*.png", "flight-*.f32le", "flight-*.csv", "flight.mp4"]
    elif mode == "flex":
        names = ["flex-*.rgba", "flex-*.png", "flex-*.f32le", "flex*.csv", "flex.mp4", "flex-?-?.mp4"]
    elif mode == "calibrate":
        names = ["bank-*.rgba", "bank-*.png"]
    elif mode in ("free", "spin", "switch", "racks", "orbit", "resize", "dry-run", "profiles", "clearance", "transport", "lighting"):
        names = [f"{mode}-*.rgba", f"{mode}-*.png"]
    else:
        raise ValueError(mode)
    if mode in ("opening", "repeat", "break", "power", "follow", "power-slow", "follow-slow"):
        names.append(mode + ".bin")
    if mode == "delivery":
        names.extend(["delivery.csv", "impact-*.f32le"])
    if mode == "profiles":
        names.extend(["profiles.csv", "profiles-*.f32le"])
    for pattern in names:
        for path in output.glob(pattern):
            path.unlink()


def read_trajectory(path):
    """The flight recorder adds height, vertical speed, support and out-of-bounds."""
    log = path.with_suffix(".log").read_text(encoding="utf-8", errors="replace")
    stride = 16 * (55 if "QA spatial trajectory" in log else 45)
    data = path.read_bytes()
    if not data or len(data) % stride:
        raise ValueError(f"Incomplete 16-ball trace: {path}")
    return data, stride


def frame_stats(series):
    values = sorted(series)
    n = len(values)
    if not n or values[0] <= 0 or not all(map(math.isfinite, values)):
        raise ValueError("Invalid frame intervals")
    over = {}
    for hz, threshold in ((90, 11.11), (60, 16.67), (30, 33.33)):
        count = sum(ms > threshold for ms in values)
        over[str(hz)] = dict(ms=threshold, count=count, percent=round(100 * count / n, 4))
    return dict(samples=n, average_fps=1000 * n / sum(values),
                p50_ms=values[math.ceil(.50 * n) - 1], p95_ms=values[math.ceil(.95 * n) - 1],
                p99_ms=values[math.ceil(.99 * n) - 1], max_ms=values[-1], over_budget=over)


def summarize(output, log, mode, *, vsync=False, cycles=1, fullscreen=False):
    suffix = {"bench": "", "bench16": "-16", "benchplay": "-play", "benchcue": "-cue"}[mode]
    raw = list(map(float, (output / f"frame-ms{suffix}.csv").read_text().splitlines()))
    adapter = re.search(r'AdapterInfo \{ name: "([^"]+)"', log)
    if not adapter:
        raise RuntimeError("missing adapter in renderer startup log")
    presentation = "AutoVsync" if vsync else "AutoNoVsync"
    scenario = {"bench": "pan/stroke/rolling", "bench16": "16 balls, four 7.5s periods",
                "benchplay": "aim/pan/place/replay, four 7.5s periods",
                "benchcue": "low break cue facing the windows"}[mode]
    window = "borderless fullscreen" if fullscreen else "hidden window"
    summary = {
        "width": SIZE[0],
        "height": SIZE[1],
        "adapter": adapter.group(1),
        **frame_stats(raw),
        "method": (
            f"{presentation} {window}, update-to-update wall time, 8s warmup plus {cycles * 30}s "
            f"{scenario}. No screenshot readbacks during measurement."
        ),
    }
    if backend := re.search(r"backend: (\w+)", log):
        summary["backend"] = backend[1]
    if mapping := re.search(r"BILLIARDS_TONEMAP active=(\w+)", log):
        summary["tonemap"] = mapping[1]
    if preset := re.search(r"BILLIARDS_LIGHTING (\w+), bed", log):
        summary["lighting"] = preset[1]
    # One count after warmup and one after every 30-second cycle.
    if pages := re.findall(r"\bfont_pages=(\d+)", log):
        if len(pages) != cycles + 1:
            raise ValueError(f"Incomplete font atlas measurements for {mode}")
        summary["font_pages"] = list(map(int, pages))
    if abs(sum(raw) - 30000 * cycles) > 2 * max(raw):
        raise ValueError(f"Incomplete {mode} run")
    if mode in ("bench16", "benchplay"):
        elapsed = 0.
        periods = (["break", "spread", "overhead-break", "overhead-spread"] if mode == "bench16"
                   else ["aim", "fast-pan", "placement", "pocket-replay"])
        if mode == "benchplay":
            onset = re.search(r"QA replay active at ([0-9.]+)", log)
            if not onset:
                raise ValueError("Missing replay timing")
            summary["replay_start_s"] = float(onset[1])
        groups = {p: [] for p in periods}
        windows = [[] for _ in range(cycles)]
        for ms in raw:
            period = min(4 * cycles - 1, int(elapsed / 7500))
            groups[periods[period % 4]].append(ms)
            windows[period // 4].append(ms)
            elapsed += ms
        summary["periods"] = {key: frame_stats(series) for key, series in groups.items()}
        if mode == "bench16":
            summary["views"] = {
                "cue": frame_stats(groups["break"] + groups["spread"]),
                "overhead": frame_stats(groups["overhead-break"] + groups["overhead-spread"]),
            }
        else:
            remaining = summary["replay_start_s"] * 1000.
            for i, ms in enumerate(raw):
                if remaining <= 0.:
                    summary["active_replay"] = frame_stats(raw[i:])
                    break
                remaining -= ms
        if cycles > 1:
            summary["cycles"] = [frame_stats(series) for series in windows]
    (output / f"perf{suffix}.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    print(output.name, round(summary["average_fps"], 2), "FPS, P95", summary["p95_ms"], "ms", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("label", choices=["before", "after", "review", "control", "feel", "physics", "free", "spin", "racks", "template", "stroke", "studio-before", "studio-after", "studio-test", "pockets", "pockets-test", "stroke-before", "stroke-after", "profiles", "flight", "clearance", "flex"])
    parser.add_argument(
        "--modes", nargs="+", default=MODES,
        choices=(*MODES, "bench16", "benchplay", "benchcue", "cue-finish", "break", "power", "follow", "power-slow", "follow-slow", "opening", "repeat", "calibrate", "free", "racks", "orbit", "spin", "spin-demo", "stroke", "switch", "replay", "resize", "delivery", "contact", "dry-run", "profiles", "flight", "clearance", "flex", "transport", "lighting"),
    )
    parser.add_argument("--keep-native", action="store_true", help="save unscaled, lossless PNG motion sequences")
    parser.add_argument("--quick-views", action="store_true", help="shorten views pauses or omit cue angle and zoom sweeps")
    parser.add_argument("--reuse-exe", action="store_true", help="rerun a previously prepared copy")
    parser.add_argument("--vsync", action="store_true", help="test game presentation in a separate <label>-vsync copy")
    parser.add_argument("--adapter", help="require a specific GPU name or substring")
    parser.add_argument("--lighting", choices=("performance", "balanced", "cinematic"),
                        help="start with a lighting preset in the isolated player profile")
    mapping_modes = parser.add_mutually_exclusive_group()
    mapping_modes.add_argument("--gt7", action="store_true", help="compare Tony with GT7")
    mapping_modes.add_argument("--same-gt7", action="store_true", help="require active GT7 in both versions")
    parser.add_argument("--mask", action="store_true", help="capture coverage from the existing GT7 review build")
    args = parser.parse_args()
    if "lighting" in args.modes and args.lighting not in (None, "balanced"):
        parser.error("the lighting switch test starts on balanced")
    if args.same_gt7:
        os.environ["WGPU_BACKEND"] = "vulkan"
    if args.gt7 and args.label not in ("studio-before", "studio-after"):
        parser.error("--gt7 requires studio-before or studio-after")
    if args.mask:
        if not args.gt7 or args.label != "studio-after" or not set(args.modes) <= {"views", "free"}:
            parser.error("--mask requires --gt7 studio-after and --modes views and/or free")
        args.reuse_exe = True
    root = TEMP / "gt7" if args.gt7 else TEMP / "fps90" if args.same_gt7 else TEMP
    label = args.label + ("-vsync" if args.vsync else "")
    work = root / (label + "-workspace")
    output = root / ("studio-mask" if args.mask else label)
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
            # Distinct Cargo targets keep one comparison build from reusing
            # the other executable if both wait on the same target-dir lock.
            binary = "billiards-visual-review-" + label
            prepare(args.source.resolve(), src, binary, vsync=args.vsync)
            subprocess.run(
                ["cargo", "build", "--release", "--locked", "--bin", binary,
                 "--target-dir", str(ROOT / "target")], cwd=src, check=True,
            )
            shutil.copy2(ROOT / "target/release" / (binary + suffix), exe)
            shutil.copytree(src / "assets", work / "assets", dirs_exist_ok=True)
    for mode in args.modes:
        mapping = "gt7" if args.same_gt7 else None
        if args.gt7:
            mapping = "before" if args.label == "studio-before" else ("mask" if args.mask else "gt7")
        run_pass(exe, output, mode, args.adapter, args.keep_native, args.quick_views,
                 vsync=args.vsync, mapping=mapping, lighting=args.lighting)
    for mode in ("power", "follow"):
        slow = mode + "-slow"
        if {mode, slow}.issubset(args.modes):
            if (output / (mode + ".bin")).read_bytes() != (output / (slow + ".bin")).read_bytes():
                raise RuntimeError(f"Slow motion changed the {mode} trajectory")
    if {"opening", "repeat", "break"}.issubset(args.modes):
        reference = (output / "opening.bin").read_bytes()
        for name in ("repeat", "break"):
            if (output / f"{name}.bin").read_bytes() != reference:
                raise RuntimeError(f"Opening trajectory changed in {name}")


def run_pass(exe, output, mode, adapter=None, keep_native=False, quick_views=False, monitor=None, *,
             vsync=False, mapping=None, cycles=1, fullscreen=False, lighting=None):
    work = exe.parent
    output.mkdir(parents=True, exist_ok=True)
    # C cycles save a profile. An earlier interrupted pass must not change initial settings.
    for profile in ("catalog.player.ron", "qa-catalog.player.ron"):
        (work / "assets" / profile).unlink(missing_ok=True)
    clear_outputs(output, mode)
    env = dict(
        os.environ,
        BILLIARDS_QA_MODE=mode,
        BILLIARDS_QA_CYCLES=str(cycles),
        BILLIARDS_QA_OUT=str(output),
        BEVY_ASSET_ROOT=str(work),
        RUST_LOG="warn,bevy_render::renderer=info,billiards_visual_review=info",
    )
    env.pop("BILLIARDS_QA_PRESENT", None)
    if fullscreen:
        if not vsync or mode != "bench16":
            raise ValueError("Fullscreen validation requires vsync bench16")
        env["BILLIARDS_QA_PRESENT"] = "1"
    if mapping:
        env["BILLIARDS_TONEMAP"] = {"mask": "gt7", "before": "tony"}.get(mapping, mapping)
        env["BILLIARDS_QA_MASK"] = "1" if mapping == "mask" else "0"
    if adapter:
        env["WGPU_ADAPTER_NAME"] = adapter
    if quick_views and mode in ("views", "cue-finish"):
        env["BILLIARDS_QA_QUICK"] = "1"
    log_path = output / (mode + ".log")
    native_layout = mode in ("free", "racks", "orbit", "spin", "spin-demo", "stroke", "switch", "opening", "repeat", "power", "follow", "power-slow", "follow-slow", "delivery", "contact", "dry-run", "profiles", "flight", "clearance", "transport", "lighting", "cue-finish", "benchcue")
    catalog = "catalog.ron" if native_layout else "qa-catalog.ron"
    profile = (work / "assets" / catalog).with_suffix(".player.ron")
    if lighting:
        profile.write_text(f"(lighting: {lighting.title()})", encoding="utf-8")
    with log_path.open("w", encoding="utf-8") as log, subprocess.Popen(
        [str(exe), str(work / "assets" / catalog)], cwd=work,
        env=env, stdout=log, stderr=log,
    ) as result:
        try:
            if monitor:
                monitor(result)
            result.wait(timeout=600 if mode in ("flight", "flex") else 200 + 30 * (cycles - 1))
        except BaseException:
            result.kill()
            raise
    text = log_path.read_text(encoding="utf-8", errors="replace")
    if result.returncode or re.search(r"\bERROR\b", text):
        raise RuntimeError(text[-4500:])
    presets = re.findall(r"BILLIARDS_LIGHTING (\w+), bed", text)
    if (lighting or presets) and "BILLIARDS_LIGHTING active=surface-cache" not in text:
        raise RuntimeError(f"Missing lighting dispatch, see {log_path}")
    if lighting and presets[:1] != [lighting.title()]:
        raise RuntimeError(f"Wrong lighting preset, see {log_path}")
    if mode == "lighting":
        if presets != ["Balanced", "Performance", "Balanced", "Cinematic", "Balanced", "Performance"]:
            raise RuntimeError(f"Incorrect lighting preview or cancellation: {presets}")
        if text.count("BILLIARDS_LIGHTING active=surface-cache") < len(presets):
            raise RuntimeError("A preview did not reach the renderer")
        if "lighting: Performance" not in profile.read_text(encoding="utf-8"):
            raise RuntimeError("F2 did not save the selected lighting preset")
    if mapping:
        # A pre-GT7 baseline has no activation log. A new baseline must use
        # the native bypass even if the application now defaults to GT7.
        active = set(re.findall(r"BILLIARDS_TONEMAP active=(\w+)", text))
        valid = active <= {"tony"} if mapping == "before" else active == {mapping}
        if not valid or re.search(r"BILLIARDS_TONEMAP .*fallback", text):
            raise RuntimeError("Required tone mapping did not remain active, see " + str(log_path))
    if adapter:
        chosen = re.search(r'AdapterInfo \{ name: "([^"]+)"', text)
        if not chosen or adapter.casefold() not in chosen.group(1).casefold():
            raise RuntimeError("requested GPU was unavailable, see " + str(log_path))
    if mode in ("bench", "bench16", "benchplay", "benchcue"):
        summarize(output, text, mode, vsync=vsync, cycles=cycles, fullscreen=fullscreen)
    elif mode not in ("opening", "repeat", "resize"):
        export_frames(output, mode, keep_native, quick_views)
    if mode in ("break", "opening", "repeat", "power", "follow", "power-slow", "follow-slow"):
        data, stride = read_trajectory(output / (mode + ".bin"))
        print(mode, len(data) // stride, "steps, SHA-256", hashlib.sha256(data).hexdigest(), flush=True)
    print(mode, "complete", output, flush=True)


if __name__ == "__main__":
    main()
