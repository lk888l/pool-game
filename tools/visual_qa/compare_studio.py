"""Alternate two prepared 1080p QA executables, retaining all samples and runs.

Use run.py with the labels studio-before and studio-after to build both first.
Windows + NVIDIA only. PDH measures game allocations, NVML measures the board.
"""

import argparse
import ctypes as c
import hashlib
import json
import os
import subprocess
import time
from contextlib import contextmanager
from statistics import median

from run import TEMP, read_trajectory, run_pass


def compare_trajectories(folder, *, require_opening=False):
    """Flag differences in full-rack shots before comparing moving scenes."""
    checks = {}
    for name in ("opening", "repeat", "break", "power", "follow"):
        paths = [folder.parent / f"studio-{v}" / f"{name}.bin" for v in ("before", "after")]
        if not all(path.is_file() for path in paths):
            if require_opening and name == "opening":
                raise FileNotFoundError("Capture --modes opening for both builds before benchmarking")
            continue
        (before, stride), (after, other_stride) = map(read_trajectory, paths)
        if stride != other_stride:
            raise ValueError(f"Different trace formats for {name}")
        matching = before == after
        checks[name] = {
            "matching": matching,
            "before_ticks": len(before) // stride,
            "after_ticks": len(after) // stride,
            "before_sha256": hashlib.sha256(before).hexdigest(),
            "after_sha256": hashlib.sha256(after).hexdigest(),
        }
        if not matching:
            first = next(
                (i for i, (a, b) in enumerate(zip(before, after)) if a != b),
                min(len(before), len(after)),
            )
            checks[name]["first_different_tick"] = first // stride + 1
        print(name, checks[name], flush=True)
    (folder / "trajectories.json").write_text(json.dumps(checks, indent=2), encoding="utf-8")
    if require_opening and not all(c["matching"] for c in checks.values()):
        raise RuntimeError("GT7 comparison changed the trajectory")


@contextmanager
def dedicated_mib(pid):
    """WDDM process counter. Aggregate all local adapters for this PID."""

    class Value(c.Structure):
        _fields_ = [("status", c.c_uint32), ("size", c.c_int64)]

    class Item(c.Structure):
        _fields_ = [("name", c.c_wchar_p), ("reading", Value)]

    pdh = c.WinDLL("pdh")
    query = c.c_void_p()
    counter = c.c_void_p()
    if pdh.PdhOpenQueryW(None, 0, c.byref(query)):
        yield lambda: None
        return
    try:
        path = rf"\GPU Process Memory(pid_{pid}_*)\Dedicated Usage"
        if pdh.PdhAddEnglishCounterW(query, path, 0, c.byref(counter)):
            yield lambda: None
            return

        def sample():
            if pdh.PdhCollectQueryData(query):
                return None
            size, count = c.c_uint32(), c.c_uint32()
            fmt = 0x400  # PDH_FMT_LARGE
            pdh.PdhGetFormattedCounterArrayW(counter, fmt, c.byref(size), c.byref(count), None)
            if not size.value:
                return None
            buffer = c.create_string_buffer(size.value)
            if pdh.PdhGetFormattedCounterArrayW(counter, fmt, c.byref(size), c.byref(count), buffer):
                return None
            data = c.cast(buffer, c.POINTER(Item))
            sizes = [data[i].reading.size for i in range(count.value) if data[i].reading.status in (0, 1)]
            return round(sum(sizes) / 2**20, 1) if sizes else None

        yield sample
    finally:
        pdh.PdhCloseQuery(query)


def processor_times():
    idle, kernel, user = c.c_uint64(), c.c_uint64(), c.c_uint64()
    if not c.WinDLL("kernel32").GetSystemTimes(c.byref(idle), c.byref(kernel), c.byref(user)):
        raise c.WinError()
    return idle.value, kernel.value + user.value


@contextmanager
def nvidia(adapter):
    lib = c.WinDLL("nvml.dll")
    if lib.nvmlInit_v2():
        raise RuntimeError("Cannot start NVML")
    try:
        count = c.c_uint()
        lib.nvmlDeviceGetCount_v2(c.byref(count))
        handle, name = c.c_void_p(), c.create_string_buffer(128)
        for i in range(count.value):
            if lib.nvmlDeviceGetHandleByIndex_v2(i, c.byref(handle)):
                continue
            if not lib.nvmlDeviceGetName(handle, name, len(name)) and (
                adapter.lower() in name.value.decode().lower()
            ):
                break
        else:
            raise RuntimeError(f"Adapter {adapter} not found")

        def sample():
            memory = (c.c_uint64 * 3)()  # total, free, used
            load = (c.c_uint * 2)()
            temp = c.c_uint()
            clock = c.c_uint()
            power = c.c_uint()
            if (
                lib.nvmlDeviceGetMemoryInfo(handle, c.byref(memory))
                or lib.nvmlDeviceGetUtilizationRates(handle, c.byref(load))
                or lib.nvmlDeviceGetTemperature(handle, 0, c.byref(temp))
            ):
                raise RuntimeError("NVML sampling failed")
            mhz = None if lib.nvmlDeviceGetClockInfo(handle, 0, c.byref(clock)) else clock.value
            watts = None if lib.nvmlDeviceGetPowerUsage(handle, c.byref(power)) else power.value / 1000
            return {"board_mib": round(memory[2] / 2**20), "gpu_pct": load[0], "gpu_c": temp.value,
                    "graphics_mhz": mhz, "power_w": watts}

        yield sample
    finally:
        lib.nvmlShutdown()


def observe(process, sample_board, samples, timeout=150):
    start = time.monotonic()
    # Wait for WDDM to register this PID before creating the query.
    try:
        process.wait(timeout=5)
        return
    except subprocess.TimeoutExpired:
        pass
    with dedicated_mib(process.pid) as game_memory:
        idle, total = processor_times()
        while process.poll() is None:
            elapsed = time.monotonic() - start
            if elapsed > timeout:
                raise TimeoutError(f"Benchmark exceeded {timeout} s")
            idle_now, total_now = processor_times()
            if total_now > total:
                busy = 100 * (1 - (idle_now - idle) / (total_now - total))
                samples.append(
                    dict(
                        t=round(elapsed, 3),
                        cpu_pct=round(busy, 1),
                        game_mib=game_memory(),
                        **sample_board(),
                    )
                )
            idle, total = idle_now, total_now
            try:
                process.wait(timeout=0.5)
            except subprocess.TimeoutExpired:
                pass


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--adapter", default="RTX 3050")
    parser.add_argument("--pairs", default=3, type=int)
    mapping = parser.add_mutually_exclusive_group()
    mapping.add_argument("--gt7", action="store_true", help="use Tony and GT7 review builds")
    mapping.add_argument("--same-gt7", action="store_true", help="verify active GT7 on both builds")
    parser.add_argument("--soak", action="store_true", help="follow the comparison with 15 minutes of bench16")
    parser.add_argument("--modes", choices=["bench", "bench16", "benchplay"], nargs="+",
                        default=["bench", "bench16"])
    args = parser.parse_args()
    if args.same_gt7:
        os.environ["WGPU_BACKEND"] = "vulkan"
    if args.pairs < 0 or (args.pairs == 0 and (not args.soak or args.gt7)):
        parser.error("use at least one pair or run --same-gt7 --pairs 0 --soak")
    root = TEMP / "gt7" if args.gt7 else TEMP / "fps90" if args.same_gt7 else TEMP
    folder = root / "studio-bench"
    folder.mkdir(exist_ok=True, parents=True)
    compare_trajectories(folder, require_opening=args.gt7 or args.same_gt7)
    executables = {
        version: root / f"studio-{version}-workspace" / "review.exe" for version in ("before", "after")
    }
    for exe in executables.values():
        if not exe.exists():
            raise FileNotFoundError(exe)
    results = {}
    with nvidia(args.adapter) as sample_board:
        if args.pairs:
            (folder / "initial.json").write_text(json.dumps(sample_board(), indent=2), encoding="utf-8")
        for i in range(1, args.pairs + 1):
            for mode in args.modes:
                order = list(executables.items())
                if args.same_gt7 and i % 2 == 0:
                    order.reverse()
                for version, exe in order:
                    name = f"{mode}-{version}"
                    out = folder / f"{i}-{name}"
                    samples = []
                    print(out.name, flush=True)
                    run_pass(
                        exe,
                        out,
                        mode,
                        args.adapter,
                        monitor=lambda p, series=samples: observe(p, sample_board, series),
                        mapping="gt7" if args.same_gt7 else (
                            ("gt7" if version == "after" else "before") if args.gt7 else None
                        ),
                    )
                    (out / "device.json").write_text(json.dumps(samples, indent=2))
                    filename = {"bench": "perf.json", "bench16": "perf-16.json", "benchplay": "perf-play.json"}[mode]
                    frame = json.loads((out / filename).read_text())
                    if args.same_gt7 and frame.get("backend") != "Vulkan":
                        raise RuntimeError(f"Expected Vulkan in {out}")
                    frame["run"] = i
                    for field, reduce in [
                        ("cpu_pct", median),
                        ("gpu_pct", median),
                        ("board_mib", max),
                        ("game_mib", max),
                        ("gpu_c", max),
                        ("graphics_mhz", median),
                        ("power_w", median),
                    ]:
                        data = [s[field] for s in samples if s[field] is not None]
                        frame[field] = reduce(data) if data else None
                    group = results.setdefault(name, {"runs": []})
                    group["runs"].append(frame)
                    group["median"] = {
                        key: round(median(r[key] for r in group["runs"]), 3)
                        for key in ("average_fps", "p50_ms", "p95_ms", "p99_ms")
                    }
                    for section in ("periods", "views"):
                        if section not in frame:
                            continue
                        group["median"][section] = {
                            period: {
                                key: round(median(r[section][period][key] for r in group["runs"]), 3)
                                for key in ("average_fps", "p50_ms", "p95_ms", "p99_ms")
                            } for period in frame[section]
                        }
                    if "active_replay" in frame:
                        group["median"]["active_replay"] = {
                            key: round(median(r["active_replay"][key] for r in group["runs"]), 3)
                            for key in ("average_fps", "p50_ms", "p95_ms", "p99_ms")
                        }
                    if all(r["game_mib"] is not None for r in group["runs"]):
                        group["median"]["game_mib"] = median(r["game_mib"] for r in group["runs"])
                    (folder / "summary.json").write_text(json.dumps(results, indent=2))
        if args.soak:
            samples = []
            out = folder / "soak"
            run_pass(executables["after"], out, "bench16", args.adapter, cycles=30,
                     mapping="gt7" if args.gt7 or args.same_gt7 else None,
                     monitor=lambda p: observe(p, sample_board, samples, timeout=1050))
            (out / "device.json").write_text(json.dumps(samples, indent=2))
    if args.gt7:
        passed = True
        for mode in args.modes:
            old, new = (results[f"{mode}-{version}"]["median"] for version in ("before", "after"))
            fps_loss = (1 - new["average_fps"] / old["average_fps"]) * 100
            p95_cost = (new["p95_ms"] / old["p95_ms"] - 1) * 100
            if "game_mib" not in new or "game_mib" not in old:
                raise RuntimeError("WDDM process memory unavailable, cannot verify GT7 VRAM budget")
            memory = new["game_mib"] - old["game_mib"]
            print(f"{mode}: FPS loss {fps_loss:+.2f}%, P95 cost {p95_cost:+.2f}%, VRAM {memory:+.1f} MiB")
            passed &= fps_loss <= 5 and p95_cost <= 5 and memory <= 20
        if not passed:
            raise SystemExit("GT7 performance budget exceeded. See " + str(folder / "summary.json"))


if __name__ == "__main__":
    main()
