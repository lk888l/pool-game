"""Check 16-ball AutoVsync borderless presentation with PresentMon Console 2.x."""

import argparse
import csv
import ctypes as c
import json
import math
import os
import re
import subprocess
import time
from collections import Counter
from datetime import datetime
from pathlib import Path

from run import TEMP, frame_stats, run_pass


def clock_offset():
    """Map the UTC markers in the review log to Windows performance counter milliseconds."""
    counter = c.c_longlong()
    frequency = c.c_longlong()
    kernel = c.WinDLL("kernel32")
    if not kernel.QueryPerformanceFrequency(c.byref(frequency)):
        raise c.WinError()
    now = time.time_ns()
    if not kernel.QueryPerformanceCounter(c.byref(counter)):
        raise c.WinError()
    return 1000 * counter.value / frequency.value - (now + time.time_ns()) / 2e6


def capture(game, console, out):
    with (out / "presentmon.log").open("w", encoding="utf-8") as log:
        args = [console, "--process_id", str(game.pid), "--session_name", f"BilliardsQA{game.pid}",
                "--timed", "55", "--terminate_after_timed", "--terminate_on_proc_exit",
                "--qpc_time_ms", "--no_console_stats", "--output_file", out / "presentmon.csv"]
        with subprocess.Popen(args, stdout=log, stderr=subprocess.STDOUT,
                              creationflags=subprocess.CREATE_NO_WINDOW) as trace:
            try:
                game.wait(timeout=60)
                trace.wait(timeout=20)
            except BaseException:
                trace.kill()
                raise
            if trace.returncode:
                raise RuntimeError(f"PresentMon failed, see {log.name}")


def summarize(out):
    with (out / "presentmon.csv").open(encoding="utf-8-sig", newline="") as f:
        rows = list(csv.DictReader(f))
    if not rows:
        raise ValueError("PresentMon did not capture the game")
    time_column = next(key for key in rows[0] if key.startswith("CPUStart"))
    # The console can emit either the current frame's duration or the
    # interval since the previous display change. Both measure the display.
    duration = next((key for key in ("DisplayedTime", "MsBetweenDisplayChange") if key in rows[0]), None)
    if duration is None:
        raise ValueError("PresentMon must capture display changes")
    log = (out / "bench16.log").read_text(encoding="utf-8")
    offset = float((out / "clock-offset-ms.txt").read_text())

    def marker(name):
        stamp = re.search(r"(?m)^(\S+).*QA measurement " + name, log)[1]
        return 1000 * datetime.fromisoformat(stamp.replace("Z", "+00:00")).timestamp() + offset

    start, end = marker("start"), marker("end")
    if abs(end - start - 30000) > 500:
        raise ValueError("Invalid 30-second measurement markers")
    chain = Counter(row["SwapChainAddress"] for row in rows).most_common(1)[0][0]
    measured = [r for r in rows if r["SwapChainAddress"] == chain and r[time_column] not in ("NA", "")
                and start <= float(r[time_column]) < end]
    if not measured:
        raise ValueError(f"No presents inside the measurement window ({time_column})")
    visible = [r for r in measured if r[duration] not in ("NA", "") and float(r[duration]) > 0.]
    intervals = [float(r[duration]) for r in visible]
    if abs(sum(intervals) - 30000) > 500:
        raise ValueError(f"Incomplete PresentMon display coverage: {sum(intervals)} ms")
    (out / "displayed.csv").write_text("\n".join(str(v) for v in intervals) + "\n")
    periods = ("break", "spread", "overhead-break", "overhead-spread")
    windows = {p: [] for p in periods}
    for row, interval in zip(visible, intervals):
        i = min(3, int((float(row[time_column]) - start) / 7500))
        windows[periods[i]].append(interval)
    result = {
        "method": f"PresentMon {duration} in ms, game PID, primary swap chain, 30s after warmup",
        "api": dict(Counter(r["PresentRuntime"] for r in measured)),
        "present_mode": dict(Counter(r["PresentMode"] for r in measured)),
        "sync_interval": dict(Counter(r["SyncInterval"] for r in measured if "SyncInterval" in r)),
        "presented": len(measured), "without_display_interval": len(measured) - len(intervals),
        "displayed": frame_stats(intervals),
        "periods": {p: frame_stats(v) for p, v in windows.items()},
        "views": {
            "cue": frame_stats(windows["break"] + windows["spread"]),
            "overhead": frame_stats(windows["overhead-break"] + windows["overhead-spread"]),
        },
        "displayed_ms": sum(intervals),
    }
    # Some Vulkan drivers omit ETW fields. Keep counts and zero values
    # separate from frame intervals, and do not infer input latency from them.
    result["timings_ms"] = {}
    for key in ("CPUWait", "GPULatency", "GPUTime", "GPUWait", "DisplayLatency",
                "MsCPUWait", "MsGPULatency", "MsGPUTime", "MsGPUBusy", "MsGPUWait",
                "MsInPresentAPI", "MsUntilDisplayed"):
        values = sorted(float(row[key]) for row in visible if row.get(key, "") not in ("NA", ""))
        if values:
            result["timings_ms"][key] = {
                "samples": len(values),
                "p50": values[math.ceil(.50 * len(values)) - 1],
                "p95": values[math.ceil(.95 * len(values)) - 1],
            }
    (out / "display.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result, indent=2))


def measure(root, version, adapter, console, prefix=""):
    out = root / "studio-bench" / (prefix + "fullscreen-" + version)
    exe = root / f"studio-{version}-workspace" / "review.exe"
    if not exe.is_file():
        raise FileNotFoundError(exe)
    out.mkdir(parents=True, exist_ok=True)
    (out / "presentmon.csv").unlink(missing_ok=True)
    (out / "clock-offset-ms.txt").write_text(str(clock_offset()))
    run_pass(exe, out, "bench16", adapter, vsync=True, mapping="gt7", fullscreen=True,
             monitor=lambda p: capture(p, console, out))
    summarize(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("presentmon", type=Path)
    parser.add_argument("--adapter", default="RTX 3050")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--version", default="after", choices=("before", "after"))
    mode.add_argument("--pairs", type=int, help="run both versions, reversing order on even rounds")
    args = parser.parse_args()
    if args.pairs is not None and args.pairs < 1:
        parser.error("provide a positive number of pairs")
    os.environ["WGPU_BACKEND"] = "vulkan"
    if not args.presentmon.is_file():
        raise FileNotFoundError(args.presentmon)
    root = TEMP / "fps90"
    console = args.presentmon.resolve()
    if not args.pairs:
        measure(root, args.version, args.adapter, console)
        return
    for i in range(1, args.pairs + 1):
        versions = ("before", "after") if i % 2 else ("after", "before")
        for version in versions:
            measure(root, version, args.adapter, console, f"{i}-")


if __name__ == "__main__":
    main()
