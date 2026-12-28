"""Build an isolated A/B renderer and export stereo previews (Python 3.10+, numpy)."""
import argparse
import shutil
import subprocess
import tempfile
import wave
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parents[2]
HERE = Path(__file__).resolve().parent
OUTPUT = ROOT / "target/audio-qa/render"
OLD = "be1d211994ce3491ef066b8af5089ac6f668efd2"
RATE = 48000
CASES = ("soft", "normal", "power", "cut", "one", "three", "kiss", "break", "pot")


def render(revision, debug):
    previous = subprocess.check_output(
        ["git", "show", f"{revision}:crates/billiards-desktop/src/strike_audio.rs"], cwd=ROOT
    )
    with tempfile.TemporaryDirectory(prefix="pool-audio-") as temp:
        work = Path(temp)
        for name in ("Cargo.toml", "Cargo.lock"):
            shutil.copy2(ROOT / name, work / name)
        shutil.copytree(ROOT / "crates", work / "crates")
        shutil.copytree(ROOT / "assets", work / "assets", ignore=shutil.ignore_patterns("*.player.ron"))
        desktop = work / "crates/billiards-desktop"
        src = desktop / "src"
        with (desktop / "Cargo.toml").open("a", encoding="utf-8") as f:
            f.write('\n[[bin]]\nname="pool-audio-review"\npath="src/review.rs"\n')
        code = (src / "main.rs").read_text(encoding="utf-8")
        code = code.replace("fn main()", "fn game_main()")
        entry = "#![allow(dead_code)]\nmod previous;\nmod compare;\nfn main(){compare::run();}\n"
        (src / "review.rs").write_text(entry + code, encoding="utf-8")
        (src / "previous.rs").write_bytes(previous)
        shutil.copy2(HERE / "compare.rs", src / "compare.rs")
        profile = [] if debug else ["--release"]
        subprocess.run(
            ["cargo", "run", "--locked", *profile, "--bin", "pool-audio-review",
             "--target-dir", str(ROOT / "target"), "--", str(OUTPUT)], cwd=work, check=True,
        )


def export(before_render=None):
    if before_render:
        saved = (before_render / "contacts.csv").read_bytes()
        if saved != (OUTPUT / "contacts.csv").read_bytes():
            raise ValueError("A and B must use identical physics contacts")

    def take(name, folder=OUTPUT):
        frames = np.fromfile(folder / (name + ".f32le"), "<f4").reshape(-1, 2)
        # The review excerpts cut a continuous stream. Ease the last 12 ms
        # of room decay into the gap to avoid clicks at the edit points.
        n = RATE * 12 // 1000
        frames[-n:] *= np.linspace(1, 0, n)[:, None]
        return frames

    def gap(ms):
        return np.zeros((ms * RATE // 1000, 2), np.float32)

    def write(name, parts):
        # Exactly the game's default volume for both versions. No per-hit
        # normalization, gating, added ambience or peak processing.
        pcm = np.concatenate(parts) * 0.65
        assert np.isfinite(pcm).all() and np.max(np.abs(pcm)) < 1
        with wave.open(str(OUTPUT / (name + ".wav")), "wb") as out:
            out.setparams((2, 2, RATE, 0, "NONE", "NONE"))
            out.writeframes(np.rint(pcm * 32767).astype("<i2").tobytes())

    ab = []
    for name in CASES:
        a = take(name + "-b", before_render) if before_render else take(name + "-a")
        b = take(name + "-b")
        if a.shape != b.shape:
            raise ValueError(f"Different A/B durations for {name}")
        start = sum(len(x) for x in ab) / RATE + 0.20
        print(f"{name}   A {start:.3f}   B {start+len(a)/RATE+0.25:.3f}")
        ab.extend([gap(200), a, gap(250), b, gap(350)])
    write("comparison", ab)
    write("table", [item for name in ("pot-b", "drop-b1", "punch-b2", "normal-b3",
                                      "snooker-b3", "one-b1", "graze-b2", "jaw-b3",
                                      "three-b", "kiss-b", "kiss-slow", "break-b2")
                    for item in (gap(200), take(name), gap(150))])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    baseline = parser.add_mutually_exclusive_group()
    baseline.add_argument("--baseline", default=OLD)
    baseline.add_argument("--before-render", type=Path, help="use the B takes of a saved render as A")
    parser.add_argument("--output", type=Path, default=OUTPUT, help="directory for the new render")
    parser.add_argument("--debug", action="store_true")
    args = parser.parse_args()
    OUTPUT = args.output.resolve()
    if args.before_render and args.before_render.resolve() == OUTPUT:
        parser.error("--before-render and --output must be different directories")
    OUTPUT.mkdir(parents=True, exist_ok=True)
    render(args.baseline, args.debug)
    export(args.before_render)
