"""Compose the profiles pass into a slow-motion contact and sound comparison.

Run python tools/visual_qa/run.py . profiles --modes profiles first.
"""
import csv
import subprocess
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw

from compare_strokes import GOLD, MUTED, OUTPUT, RATE, WHITE, executable, label


ROOT = OUTPUT / "profiles"
MINT = "#7be7c7"
FPS = 25
GROUPS = ((7, 4, 1), (3, 4, 5))
TIPS = {"Soft": "软皮头 S", "Medium": "中皮头 M", "Hard": "硬皮头 H"}
FRAMES = [24] * 5 + [i for i in range(24, 45) for _ in range(2)] + [44] * 11


def page(title, note):
    canvas = Image.new("RGB", (1600, 900), "#0a161b")
    draw = ImageDraw.Draw(canvas)
    label(draw, (50, 68), title, 42, WHITE, True)
    label(draw, (1550, 70), note, 25, GOLD, anchor="rm")
    draw.line((50, 120, 1550, 120), "#34474c", 2)
    return canvas, draw


def settings():
    canvas, draw = page("球杆打感   /   两支杆的默认设置", "F2   ·   球杆打感")
    for x, name in [(148, "snooker"), (860, "break")]:
        with Image.open(ROOT / f"profiles-{name}.png") as view:
            canvas.paste(view.resize((592, 635), Image.Resampling.LANCZOS, (1426, 19, 1900, 528)), (x, 152))
    label(draw, (800, 837), "保存后用 S 比较同手速出球，或用 T 比较同球速下的声音和送杆。", 26, MUTED, anchor="mm")
    return canvas


def ratio(row):
    return f"{row['hardness']} 硬 {row['flex']} 弹"


def contact(rows, group, take):
    row = rows[take]
    shaft = group == GROUPS[0]
    canvas, draw = page("固定中皮头，比较杆身" if shaft else "固定 6 硬 4 弹，比较皮头",
                        "中式小头 10.5 mm    /    499 ct/s    /    中心击球")
    label(draw, (50, 185), f"{ratio(row)}     ·     {TIPS[row['tip']]}", 35, MINT, True)
    label(draw, (1046, 185), "触球慢放  0.25×     击球声原速", 23, MUTED, anchor="rm")
    for y, name, field, unit, precision in [
        (197, "出球初速", "actual_499_mps", "m/s", 4),
        (276, "送杆行程", "follow_mm", "mm", 2),
        (355, "母球停距", "stop_cm", "cm", 2),
    ]:
        label(draw, (1100, y), name, 26, MUTED)
        label(draw, (1550, y), f"{float(row[field]):.{precision}f} {unit}", 37, WHITE, True, "rm")
    draw.line((1100, 433, 1550, 433), "#34474c", 2)
    label(draw, (1100, 494), "同组停距", 26, MUTED)
    for i, other in enumerate(group):
        y = 580 + i * 82
        item = rows[other]
        color = MINT if take == other else WHITE
        if take == other:
            draw.rounded_rectangle((1080, y - 35, 1564, y + 35), radius=10, fill="#143f39")
        label(draw, (1100, y), ratio(item) if shaft else TIPS[item["tip"]], 28, color)
        label(draw, (1550, y), f"{float(item['stop_cm']):.2f} cm", 30, color, True, "rm")
    label(draw, (50, 841), "相同球位与前推速度，触球后停手。停距取自球停稳后的仿真记录。", 24, MUTED)
    return canvas


def summary(rows):
    canvas, draw = page("九组轻推的母球停距", "默认台呢    /    499 ct/s    /    单位 cm")
    for x, name in zip([256, 620, 990, 1360], ["杆身", *TIPS.values()]):
        label(draw, (x, 222), name, 33, MUTED, anchor="mm")
    for i in range(3):
        y = 366 + i * 154
        draw.rounded_rectangle((50, y - 65, 1550, y + 65), radius=14, fill="#12262e")
        label(draw, (256, y), ratio(rows[i * 3]), 38, WHITE, True, "mm")
        for j, x in enumerate([620, 990, 1360]):
            label(draw, (x, y), f"{float(rows[i * 3 + j]['stop_cm']):.2f}", 48, MINT, True, "mm")
    label(draw, (800, 826), "以上为游戏实测。真实球杆的硬弹标记与传力效率需要单独标定。", 25, MUTED, anchor="mm")
    return canvas


def main():
    with (ROOT / "profiles.csv").open(encoding="utf-8") as stream:
        rows = list(csv.DictReader(stream))
    assert [(int(row["hardness"]), row["tip"]) for row in rows] == [
        (hard, tip) for hard in (5, 6, 7) for tip in TIPS
    ]
    takes = [take for group in GROUPS for take in group]
    stride = RATE // FPS * 4
    frames = 3 * FPS + len(takes) * len(FRAMES) + 4 * FPS
    audio = bytearray(stride * frames)
    for i, take in enumerate(takes):
        pcm = (ROOT / f"profiles-{take}.f32le").read_bytes()
        assert len(pcm) == RATE * 110 // 1000 * 4
        at = (3 * FPS + i * len(FRAMES) + FRAMES.index(33)) * stride
        audio[at:at + len(pcm)] = pcm
    with tempfile.TemporaryDirectory(prefix="cue-feel-") as tmp:
        sound = Path(tmp) / "audio.f32le"
        sound.write_bytes(audio)
        command = [
            executable(), "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24",
            "-s", "1600x900", "-framerate", str(FPS), "-i", "pipe:0", "-f", "f32le",
            "-ar", str(RATE), "-ac", "1", "-i", str(sound), "-vcodec", "libx264",
            "-preset", "veryfast", "-crf", "16", "-threads", "4", "-pix_fmt", "yuv420p",
            "-acodec", "aac", "-b:a", "192k", "-movflags", "+faststart", str(ROOT / "profiles.mp4"),
        ]
        with subprocess.Popen(command, stdin=subprocess.PIPE) as encoder:
            intro, end = settings().tobytes(), summary(rows).tobytes()
            for _ in range(3 * FPS):
                encoder.stdin.write(intro)
            for group in GROUPS:
                for take in group:
                    canvas = contact(rows, group, take)
                    for frame in FRAMES:
                        with Image.open(ROOT / f"profiles-{take}-{frame:02}.png") as view:
                            canvas.paste(view.resize((996, 552), Image.Resampling.LANCZOS,
                                                     (130, 90, 1790, 1010)), (50, 230))
                        encoder.stdin.write(canvas.tobytes())
            for _ in range(4 * FPS):
                encoder.stdin.write(end)
        if encoder.returncode:
            raise subprocess.CalledProcessError(encoder.returncode, command)


if __name__ == "__main__":
    main()
