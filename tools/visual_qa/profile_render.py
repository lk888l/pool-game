"""Run CPU and GPU diagnostics in a disposable Release build, separate from the FPS tests."""

import argparse
import json
import os
import shutil
import subprocess
import tempfile
from collections import defaultdict
from pathlib import Path
from statistics import median

from run import ROOT, TEMP, prepare, run_pass


def insert_metrics(src):
    def replace(path, old, new):
        text = path.read_text(encoding="utf-8")
        if text.count(old) != 1:
            raise RuntimeError(f"Check profiling hook for {old!r} in {path}")
        path.write_text(text.replace(old, new), encoding="utf-8")

    shutil.copy2(Path(__file__).with_name("diagnostics.rs"), src / "diagnostics.rs")
    replace(src / "visual_review.rs", "pub struct VisualReview;", '#[path = "diagnostics.rs"]\nmod diagnostics;\npub struct VisualReview;')
    start = "app.insert_resource(WinitSettings::continuous())"
    replace(src / "visual_review.rs", start, "diagnostics::install(app);\n        " + start)
    replace(src / "review.rs", "std::num::NonZeroU32::new(1)",
            'std::env::var("BILLIARDS_QA_QUEUE").unwrap().parse().ok()')
    # Bevy instruments the main passes. Add equivalent timestamp pairs around
    # our two custom passes, ending the mask span even if a mesh is not ready.
    for name, filename, end in (
        ("gt7_map", "gt7.rs", "// Only the extracted camera"),
        ("gt7_mask", "gt7/mask.rs", "coverage.0 = Some(resolved.default_view);"),
    ):
        path = src / filename
        text = path.read_text(encoding="utf-8")
        i = text.index("    let mut pass = ctx")
        j = text.index(end, i)
        block = text[i:j].replace("return;", "drop(pass); span.end(ctx.command_encoder()); return;")
        if name == "gt7_map":
            block += "drop(pass);\n    "
        timed = f'''    use bevy::render::diagnostic::RecordDiagnostics;
    let rec = ctx.diagnostic_recorder();
    let recorder = rec.as_deref();
    let span = recorder.time_span(ctx.command_encoder(), "{name}");
{block}span.end(ctx.command_encoder());
    '''
        path.write_text(text[:i] + timed + text[j:], encoding="utf-8")

    transport = src / "transport.rs"
    if transport.exists():
        # Keep the normal executable free of GPU timestamp queries. Tag the
        # individual dispatches so an idle cache does not count as a sample.
        replace(transport, "    let mut pass = ctx", """    use bevy::render::diagnostic::RecordDiagnostics;
    let rec = ctx.diagnostic_recorder();
    let recorder = rec.as_deref();
    let names = ["slate", "trace", "resolve", "gather"];
    let mut pass = ctx""")
        dispatch = "        pass.dispatch_workgroups(grid.x, grid.y, grid.z);"
        replace(transport, dispatch, """        let span = recorder.time_span(&mut pass, names[i]);
        pass.dispatch_workgroups(grid.x, grid.y, grid.z);
        span.end(&mut pass);""")


def summarize(out):
    buckets = defaultdict(lambda: [[], [], [], []])
    kernels = ("slate", "trace", "resolve", "gather")
    updates = []
    for line in (out / "bench16.log").read_text(encoding="utf-8").splitlines():
        if not line.startswith("PROFILE "):
            continue
        _, elapsed, *fields = line.split()
        if not 0 <= float(elapsed) < 30:
            continue
        measurements = dict(field.split("=", 1) for field in fields)
        for key, value in measurements.items():
            buckets[key][int(float(elapsed) // 7.5)].append(float(value))
        # Only time full updates. Idle frames or a refinement without the slate
        # pass must not contribute zeros or inherit an earlier GPU timestamp.
        if all(f"render/{k}/elapsed_gpu" in measurements for k in kernels):
            updates.append([float(measurements[f"render/{k}/elapsed_gpu"]) for k in kernels])
    metrics = {k: [round(median(series), 6) if series else None for series in v]
               for k, v in sorted(buckets.items())}
    for required in ("render/main_opaque_pass_3d/elapsed_gpu", "render/gt7_map/elapsed_gpu",
                     "render/gt7_mask/elapsed_gpu", "render/main_opaque_pass_3d/fragment_shader_invocations"):
        if not all(metrics.get(required, [False])):
            raise RuntimeError(f"Missing {required} in {out}")
    (out / "medians.json").write_text(json.dumps(metrics, indent=2), encoding="utf-8")
    summary = out / "transport.json"
    if updates:
        times = {name: median(values) for name, values in zip(kernels, zip(*updates))}
        times["total"] = median(sum(row) for row in updates)
        summary.write_text(json.dumps({"updates": len(updates), "median_ms": times}, indent=2),
                           encoding="utf-8")
    else:
        summary.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("label", choices=("before", "after"))
    parser.add_argument("--adapter", default="RTX 3050")
    parser.add_argument("--queues", type=int, choices=(1, 2), nargs="+", default=[1, 2])
    parser.add_argument("--lighting", nargs="+", choices=("performance", "balanced", "cinematic"),
                        help="profile one or more lighting presets with the same binary")
    args = parser.parse_args()
    os.environ["WGPU_BACKEND"] = "vulkan"
    root = TEMP / "fps90" / "profiles"
    binary = "billiards-visual-review-profile-" + args.label
    with tempfile.TemporaryDirectory(prefix="billiards-profile-") as tmp:
        work = Path(tmp)
        prepare(args.source.resolve(), work, binary)
        insert_metrics(work / "crates/billiards-desktop/src")
        subprocess.run(["cargo", "build", "--release", "--locked", "--bin", binary,
                        "--target-dir", str(ROOT / "target")], cwd=work, check=True)
        exe = work / ("review.exe" if os.name == "nt" else "review")
        shutil.copy2(ROOT / "target/release" / (binary + exe.suffix), exe)
        for queue in args.queues:
            os.environ["BILLIARDS_QA_QUEUE"] = str(queue)
            for preset in args.lighting or [None]:
                suffix = f"-{preset}" if preset else ""
                out = root / f"{args.label}-{queue}{suffix}"
                run_pass(exe, out, "bench16", args.adapter, mapping="gt7", lighting=preset)
                summarize(out)
                if preset and not (out / "transport.json").exists():
                    raise RuntimeError(f"Missing lighting timestamps in {out}")


if __name__ == "__main__":
    main()
