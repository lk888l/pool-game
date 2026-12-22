"""Compose synchronized 50 fps and 1/5 speed views from the delivery and contact passes.

Run run.py against the two source trees with labels stroke-before / stroke-after first.
Requires Pillow and either ffmpeg on PATH or imageio-ffmpeg. The audio is captured from
the new game's Bevy player before the hidden review window's global mute.
"""
import csv
import math
import shutil
import subprocess
import tempfile
from functools import lru_cache
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

OUTPUT = Path(__file__).resolve().parents[2] / "target/visual-qa"
TAKES = [
    ("轻杆走位", 0.5, "中杆"),
    ("自然推杆", 1.0, "中杆"),
    ("大力出杆", 2.0, "中杆"),
    ("低杆", 1.5, "最低打点"),
    ("开球", 2.0, "开球杆"),
]
FPS, RATE, HIT = 50, 48000, 33
PASSES = [("delivery", range(100), 1), ("contact", range(24, 55), 5)]
PANELS = [(44, "旧版", "#ced6db"), (972, "新版", "#7be7c7")]
WHITE, MUTED, GOLD = "#f6f8f5", "#b5c5c8", "#f1c575"


def executable():
    if name := shutil.which("ffmpeg"):
        return name
    from imageio_ffmpeg import get_ffmpeg_exe
    return get_ffmpeg_exe()


@lru_cache(maxsize=None)
def font(size, bold=False):
    filename = "msyhbd.ttc" if bold else "msyh.ttc"
    return ImageFont.truetype(str(Path("C:/Windows/Fonts") / filename), size)


def label(draw, xy, text, size, color=WHITE, bold=False, anchor="lm"):
    draw.text(xy, text, font=font(size, bold), fill=color, anchor=anchor)


def metrics(folder):
    with (folder / "delivery.csv").open(encoding="utf8") as stream:
        rows = list(csv.DictReader(stream))
    assert len(rows) == len(TAKES) * 100
    for take, (title, _, _) in enumerate(TAKES):
        seq = rows[100 * take:100 * (take + 1)]
        assert all(int(r["frame"]) == i and int(r["take"]) == take for i, r in enumerate(seq))
        first = seq[HIT]
        assert all(float(r["speed_mps"]) == 0 for r in seq[:HIT])
        assert all(r["speed_mps"] == first["speed_mps"] for r in seq[HIT:])
        assert all(int(r["visible"]) == 1 for r in seq[HIT:55])
        assert int(seq[55]["visible"]) == 0
        positions = [float(r["cue_x"]) for r in seq]
        assert all(a <= b + 1e-6 for a, b in zip(positions[24:54], positions[25:55]))
        assert len(set(positions[46:55])) == 1
        distance = math.hypot(positions[50] - positions[6], float(seq[50]["cue_y"]) - float(seq[6]["cue_y"]))
        yield dict(take=title, speed_mps=float(first["speed_mps"]), ticks=int(first["tick"]),
                   first_mm=round((float(first["ball_x"]) - float(seq[32]["ball_x"])) * 1000, 3),
                   follow_mm=round(distance * 1000 - 9, 3))


def backdrop(take, measurements, slow):
    title, ratio, tip = TAKES[take]
    canvas = Image.new("RGB", (1920, 1080), "#0a161b")
    draw = ImageDraw.Draw(canvas)
    label(draw, (44, 62), f"0{take + 1} / 05", 30, GOLD, True)
    label(draw, (222, 58), title, 49, WHITE, True)
    label(draw, (520, 64), f"{tip}    ·    {ratio:.1f} 倍自然手速", 29, MUTED)
    label(draw, (1876, 64), "相同鼠标输入    /    新版击球声", 26, MUTED, anchor="rm")
    draw.line((44, 116, 1876, 116), "#34474c", 2)
    for (x, version, color), info in zip(PANELS, measurements):
        draw.rounded_rectangle((x, 143, x + 9, 192), radius=4, fill=color)
        label(draw, (x + 29, 165), version, 36, color, True)
        label(draw, (x + 592, 168), "出球初速", 25, MUTED, anchor="rm")
        label(draw, (x + 793, 165), f"{info['speed_mps']:.2f}", 43, color, True, "rm")
        label(draw, (x + 904, 170), "m/s", 29, color, anchor="rm")
        draw.rectangle((x, 748, x + 903, 850), fill="#12262e")
        label(draw, (x + 24, 798), "触球帧白球位移", 25, MUTED)
        label(draw, (x + 425, 796), f"{info['first_mm']:.1f} mm", 31, color, True, "rm")
        draw.line((x + 462, 774, x + 462, 826), "#395059", 2)
        label(draw, (x + 501, 798), "送杆距离", 25, MUTED)
        label(draw, (x + 876, 796), f"{info['follow_mm']:.1f} mm", 31, color, True, "rm")
    label(draw, (44, 910), "触球近景     × 0.2" if slow else "杆后视角     × 1.0", 32, WHITE, True)
    return canvas


def compose(plate, folders, take, mode, frames, frame):
    canvas = plate.copy()
    box = (160, 76, 1784, 1032) if mode == "contact" else (258, 170, 1662, 996)
    for (x, _, _), folder in zip(PANELS, folders):
        with Image.open(folder / f"{mode}-{take}-{frame:03}.png") as source:
            canvas.paste(source.resize((904, 532), Image.Resampling.LANCZOS, box), (x, 216))
    draw = ImageDraw.Draw(canvas)
    phase = "触球帧" if frame == HIT else f"相对触球帧   {(frame - HIT) * 20:+d} ms"
    label(draw, (1876, 910), phase, 31, GOLD if frame == HIT else MUTED, True, "rm")
    start, end = frames.start, frames.stop - 1

    def x_at(n):
        return round(114 + (n - start) / (end - start) * 1692)

    draw.line((114, 975, 1806, 975), "#365059", 5)
    draw.line((114, 975, x_at(frame), 975), "#7be7c7", 5)
    stages = [(7, "后拉"), (24, "前推"), (HIT, "触球"), (40, "送杆"), (47, "停杆"), (55, "松开 S")]
    for n, name in stages:
        if start <= n <= end:
            x = x_at(n)
            color = GOLD if n == HIT else MUTED
            draw.line((x, 965, x, 985), color, 3)
            label(draw, (x, 1020), name, 25, color, anchor="mm")
    x = x_at(frame)
    draw.ellipse((x - 10, 965, x + 10, 985), fill=WHITE)
    return canvas


def main():
    folders = [OUTPUT / ("stroke-" + suffix) for suffix in ("before", "after")]
    before, after = [list(metrics(folder)) for folder in folders]
    assert all(b["first_mm"] > a["first_mm"] and a["ticks"] == 1 for b, a in zip(before, after))
    report = OUTPUT / "stroke-comparison.csv"
    with report.open("w", encoding="utf-8-sig", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=["version", *before[0].keys()])
        writer.writeheader()
        for b, a in zip(before, after):
            writer.writerow(dict(version="旧版", **b))
            writer.writerow(dict(version="新版", **a))
    audio = bytearray()
    for take in range(len(TAKES)):
        strike = (folders[1] / f"impact-{take}.f32le").read_bytes()
        assert len(strike) == 4 * RATE * 110 // 1000
        for _, frames, repeat in PASSES:
            stride = 4 * (RATE // FPS) * repeat
            part = bytearray(stride * len(frames))
            onset = (HIT - frames.start) * stride
            part[onset:onset + len(strike)] = strike
            audio.extend(part)
    output = OUTPUT / "stroke-comparison.mp4"
    with tempfile.TemporaryDirectory(prefix="pool-audio-") as tmp:
        path = Path(tmp) / "strikes.f32le"
        path.write_bytes(audio)
        command = [
            executable(), "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24",
            "-s", "1920x1080", "-framerate", str(FPS), "-i", "pipe:0",
            "-f", "f32le", "-ar", str(RATE), "-ac", "1", "-i", str(path),
            "-vcodec", "libx264", "-preset", "veryfast", "-crf", "16", "-threads", "4",
            "-pix_fmt", "yuv420p", "-acodec", "aac", "-b:a", "192k", "-movflags", "+faststart", str(output),
        ]
        with subprocess.Popen(command, stdin=subprocess.PIPE) as encoder:
            for take, pair in enumerate(zip(before, after)):
                for mode, frames, repeat in PASSES:
                    plate = backdrop(take, pair, mode == "contact")
                    for frame in frames:
                        scene = compose(plate, folders, take, mode, frames, frame)
                        if mode == "contact" and frame == HIT:
                            scene.save(OUTPUT / f"stroke-impact-{take}.png")
                        pixels = scene.tobytes()
                        for _ in range(repeat):
                            encoder.stdin.write(pixels)
                print(TAKES[take][0], "complete", flush=True)
        if encoder.returncode:
            raise subprocess.CalledProcessError(encoder.returncode, command)
    print(output)


if __name__ == "__main__":
    main()
