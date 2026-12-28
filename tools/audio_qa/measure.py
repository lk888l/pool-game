"""Measure the bundled strikes, offline renders or local match audio. No network access."""
import argparse
import csv
import math
import sys
from pathlib import Path

import numpy as np

RATE = 48000
MS = RATE // 1000
HERE = Path(__file__).resolve().parent
BANK = HERE.parents[1] / "assets/audio"
FIELDS = ("source", "shot", "event", "peak_s", "peak_dbfs", "rise_ms", "early_rms_dbfs",
          "low_pct", "mid_pct", "high_pct", "centroid_hz", "t95_ms", "late_db")


def db(amp):
    return 20 * np.log10(max(amp, 1e-9))


def describe(x, peak):
    # Measure the attack before the reflections or the next contact dominate.
    i = peak - 3 * MS
    if i < 0 or peak + 65 * MS > len(x):
        raise ValueError("Include 3 ms before and 65 ms after each peak")
    early = x[i:peak + 12 * MS]
    late = x[peak + 35 * MS:peak + 65 * MS]
    gate = x[i:peak + 40 * MS]
    level = abs(x[peak])
    if not level or not np.isfinite(gate).all():
        raise ValueError("Expected a non-silent, finite attack")
    onset = np.argmax(np.abs(gate[:3 * MS + 1]) >= level * 0.1)
    rise = (3 * MS - onset) / MS
    integral = np.cumsum(gate ** 2)
    t95 = (np.searchsorted(integral, integral[-1] * 0.95) - 3 * MS) / MS
    energy = np.abs(np.fft.rfft(early, n=4096)) ** 2
    energy /= energy.sum()
    hz = np.fft.rfftfreq(4096, 1 / RATE)
    bands = [100 * energy[(hz >= lo) & (hz < hi)].sum()
             for lo, hi in ((0, 400), (400, 2000), (2000, RATE / 2 + 1))]
    rms = db(np.mean(early ** 2) ** 0.5)
    tail = db(np.mean(late ** 2) ** 0.5) - rms
    return (f"{db(level):.2f}", f"{rise:.2f}", f"{rms:.2f}",
            *(f"{v:.1f}" for v in bands), f"{energy @ hz:.0f}", f"{t95:.1f}", f"{tail:.1f}")


def at_peak(source, shot, event, x, peak, padding=0):
    return (source, shot, event, f"{(peak - padding) / RATE:.5f}", *describe(x, peak))


def read_audio(path, start_s, duration_s):
    import soundfile as sf
    with sf.SoundFile(path) as audio:
        rate = audio.samplerate
        audio.seek(start_s * rate)
        channels = audio.read(duration_s * rate, always_2d=True)
    x = channels.mean(axis=1)
    if rate == RATE:
        return x
    from scipy.signal import resample_poly
    d = math.gcd(rate, RATE)
    return resample_poly(x, RATE // d, rate // d)


def marked_peak(path, shot, event, seconds, search_ms=0):
    # Seek into long match recordings. Whole seconds keep both sample grids
    # aligned, with space for resampling on either side of the measurement.
    start_s = max(0, int(seconds) - 1)
    x = read_audio(path, start_s, 3)
    offset = start_s * RATE
    peak = round(seconds * RATE) - offset
    if search_ms:
        radius = search_ms * MS
        start = max(0, peak - radius)
        peak = start + np.abs(x[start:peak + radius]).argmax()
    return at_peak(path.stem, shot, event, x, peak, -offset)


def matches(folder, markers):
    with markers.open(encoding="utf-8") as f:
        for row in csv.DictReader(f):
            path = folder / (row["source"] + ".wav")
            for event in ("cue", "ball", "pocket"):
                if marker := row[event + "_s"]:
                    yield marked_peak(path, row["shot"], event, float(marker), search_ms=2)


def renders(folder):
    # Do not label the combined levels of the break or double kiss as
    # individual strikes. Keep the rest of the actual mix, including tails.
    events = {"Ball": "ball", "Cushion": "cushion", "Jaw": "jaw",
              "PocketLining": "pocket", "ReturnRail": "return"}
    shots = {}
    with (folder / "contacts.csv").open(encoding="utf-8") as f:
        for row in csv.DictReader(f):
            case = row["case"]
            if case not in ("kiss", "break") and row["kind"] in events:
                shot = shots.setdefault(case, [("cue", 0.)])
                shot.append((events[row["kind"]], float(row["first_s"])))
    for case, contacts in shots.items():
        for path in sorted(folder.glob(f"{case}-b*.f32le")):
            pcm = np.fromfile(path, "<f4").astype(float).reshape(-1, 2)
            x = np.pad(pcm.mean(axis=1) * 0.65, (3 * MS, 0))
            for event, t in contacts:
                start = round(t * RATE) + 3 * MS
                peak = start + np.abs(x[start:start + 10 * MS]).argmax()
                yield at_peak(case, path.stem.split("-")[-1], event, x, peak, 3 * MS)


def bank():
    for path in sorted(BANK.glob("*.pcm")):
        takes = np.fromfile(path, "<i2").reshape(3, 4, 5280).astype(float) / 32768
        for layer, samples in zip(("soft", "medium", "hard"), takes):
            for i, take in enumerate(samples):
                x = np.pad(take, (3 * MS, 0))
                yield at_peak(path.stem, i + 1, layer, x, np.abs(x).argmax(), 3 * MS)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--matches", type=Path, help="directory of WAVs named in the marker table")
    parser.add_argument("--markers", type=Path, help="marker CSV for --matches (default markers.csv)")
    group.add_argument("--render", type=Path, help="directory written by run.py")
    group.add_argument("audio", type=Path, nargs="?")
    parser.add_argument("peaks", type=float, nargs="*", help="peak positions in seconds")
    parser.add_argument("--output", type=Path, help="CSV destination (default stdout)")
    args = parser.parse_args()
    if args.markers and not args.matches:
        parser.error("--markers requires --matches")
    if args.audio:
        if not args.peaks:
            parser.error("give at least one peak position in seconds")
        rows = (marked_peak(args.audio, i, "custom", t)
                for i, t in enumerate(args.peaks, 1))
    elif args.matches:
        rows = matches(args.matches, args.markers or HERE / "markers.csv")
    elif args.render:
        rows = renders(args.render)
    else:
        rows = bank()
    table = [FIELDS, *rows]
    if args.output:
        with args.output.open("w", encoding="utf-8", newline="") as f:
            csv.writer(f, lineterminator="\n").writerows(table)
    else:
        csv.writer(sys.stdout, lineterminator="\n").writerows(table)


if __name__ == "__main__":
    main()
