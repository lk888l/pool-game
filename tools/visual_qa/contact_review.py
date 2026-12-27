"""Refresh the offline replay from two contact_lab captures and calibration.

Usage: python tools/visual_qa/contact_review.py target/collision-review
Also refresh the two CSV tables if the corresponding captures are present.
"""
import csv
import json
from pathlib import Path
import re
import sys

OUTPUT = Path(__file__).resolve().parents[2] / "docs/visual-review/contact-motion.html"
CASES = ("kiss-6", "kiss-1", "kiss-0", "chain-0.6", "power-11")
BALLS = ("cue", "1", "10")
BREAK_FIELDS = {
    "n": "shots", "at_least_one": "second_row_middle_either",
    "both": "second_row_middle_both", "scratches": "scratches",
    "distinct_spreads": "distinct_spreads", "projected_x_median": "projected_x_median_mm",
    "second_row_jaws": "second_row_jaws", "intercepted": "intercepted",
    "projections": "projections", "object_pots": "object_pots",
    "max_step_energy_gain": "max_step_energy_gain_J", "energy": "retention_pct",
    "row1": "row1_mps", "row2": "row2_mps", "cue_dx_back": "cue_retreat_m",
    "cue_peak": "cue_peak_mm", "travel": "object_travel_m", "outside": "outside_count",
    "fixed_steps": "steps", "mean": "mean_ms", "p95": "p95_ms",
    "p99": "p99_ms", "max": "max_ms", "over_budget": "over_budget_steps",
    "wave_mean": "wave_peak_mean_ms", "wave_p95": "wave_peak_p95_ms",
    "wave_p99": "wave_peak_p99_ms", "wave_max": "wave_peak_max_ms",
    "shot_mean": "shot_mean_ms", "shot_p95": "shot_p95_ms",
    "shot_p99": "shot_p99_ms", "shot_max": "shot_max_ms",
}


def read(path):
    with path.open(encoding="utf-8-sig", newline="") as f:
        yield from csv.DictReader(f)


def snapshot(directory, version):
    samples = {name: {} for name in CASES}
    events = {name: [] for name in CASES}
    for row in read(directory / (version + ".csv")):
        name = row["case"]
        if name not in samples:
            continue
        tick = int(row["tick"])
        samples[name].setdefault(tick, {})[row["ball"]] = round(float(row["x"]) * 1e6)
    for row in read(directory / (version + "-events.csv")):
        name = row["case"]
        if name in events:
            events[name].append([float(row["time_ms"]), row["ball"], row["other"],
                                 round(float(row["impulse_ns"]), 5)])
    out = {}
    for name in CASES:
        assert samples[name] and events[name]
        ids = BALLS[:3 if name.startswith("chain") else 2]
        track = [[round(t * 1000 / 240, 7), *(positions[i] for i in ids)]
                 for t, positions in sorted(samples[name].items())]
        out[name] = {"track": track, "events": events[name]}
    return out


def payload(directory):
    old, new = (snapshot(directory, v) for v in ("before", "after"))
    for name in CASES:
        assert old[name]["track"][0] == new[name]["track"][0]
        new[name]["force"] = []
    for row in read(directory / "micro.csv"):
        shot = new[row["case"]]
        time = round(float(row["time_ms"]), 7)
        positions = ["cue_x", "first_x", "last_x"][:len(shot["track"][0]) - 1]
        shot["track"].append([time, *(round(float(row[k]) * 1e6) for k in positions)])
        shot["force"].append([time, round(float(row["ball_N"]), 1), round(float(row["rail_N"]), 1)])
    for shot in new.values():
        assert shot["force"]
        shot["track"].sort()
        times = [r[0] for r in shot["force"]]
        assert all(a < b for a, b in zip(times, times[1:]))
    assert len(new["kiss-6"]["events"]) == 3 and len(old["kiss-6"]["events"]) == 1
    return {key: [old[key], new[key]] for key in CASES}


def break_rows(path):
    # The report labels and units are stable across the two example builds.
    # Split on the shot count so the h= and s= inputs stay in the launch label.
    for section in re.split(r"(?=^(?:game|tight-\d+)\s)", path.read_text(encoding="utf-8-sig"),
                            flags=re.MULTILINE):
        if not section.strip():
            continue
        title, values = section.split(" n=", 1)
        layout, launch = title.split(maxsplit=1)
        fields = dict(re.findall(r"(\w+)=(-?\d+\.?\d*)", "n=" + values))
        yield [layout, launch.strip(), *(fields[k] for k in BREAK_FIELDS)]


def tables(directory):
    if (directory / "before-breaks.log").exists() and (directory / "after-breaks.log").exists():
        old, new = (list(break_rows(directory / f"{v}-breaks.log")) for v in ("before", "after"))
        assert old and [x[:3] for x in old] == [x[:3] for x in new]
        with OUTPUT.with_name("contact-breaks.csv").open("w", newline="", encoding="utf-8") as f:
            writer = csv.writer(f, lineterminator="\n")
            writer.writerow(["version", "layout", "launch", *BREAK_FIELDS.values()])
            for version, rows in (("before", old), ("after", new)):
                writer.writerows([version, *row] for row in rows)
    cuts = directory / "contact-cuts.csv"
    if cuts.exists():
        rows = list(read(cuts))
        assert len(rows) == 900 and max(float(r["step_error_deg"]) for r in rows) < 0.08
        OUTPUT.with_name(cuts.name).write_text(cuts.read_text(encoding="utf-8-sig"),
                                               encoding="utf-8", newline="\n")


def main():
    directory = Path(sys.argv[1])
    data = json.dumps(payload(directory), separators=(",", ":"))
    tables(directory)
    text = OUTPUT.read_text(encoding="utf-8")
    start = text.index("/*start-data*/") + len("/*start-data*/")
    end = text.index("/*end-data*/", start)
    OUTPUT.write_text(text[:start] + data + text[end:], encoding="utf-8", newline="\n")
    print(f"Updated {OUTPUT.name}, {len(data)} bytes of measured motion")


if __name__ == "__main__":
    main()
