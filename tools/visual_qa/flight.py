"""Encode the five recorded Bevy shots. Requires imageio-ffmpeg and a CJK font."""
import os
import subprocess
from pathlib import Path

from PIL import Image
from imageio_ffmpeg import get_ffmpeg_exe

FRAMES = 120
SIZE = (1920, 1080)
SHOTS = (
    ("越过目标球", "30°   ·   4.5 m/s   ·   球心距 20 cm"),
    ("擦到目标球", "30°   ·   4.5 m/s   ·   球心距 15 cm"),
    ("中杆开球", "3.7°   ·   11 m/s   ·   碰堆后母球弹起"),
    ("擦过袋角上沿", "14°   ·   4.5 m/s   ·   撞击圆弧库边"),
    ("从空中入袋", "30°   ·   4.5 m/s   ·   落点在中袋"),
)


def captions():
    font = Path(os.getenv("BILLIARDS_QA_FONT", "C:/Windows/Fonts/msyhbd.ttc"))
    if not font.is_file():
        raise ValueError("Set BILLIARDS_QA_FONT to a Chinese TrueType font")
    path = font.as_posix().replace(":", r"\:")
    filters = [
        "drawbox=42:42:630:133:0x071e22@0.85:t=fill",
        "drawbox=42:42:6:133:0xe3ba71:t=fill",
    ]
    for i, (title, detail) in enumerate(SHOTS):
        active = f"enable='between(n,{i*FRAMES},{(i+1)*FRAMES-1})'"
        for text, size, x, y, color in [
            (title, 42, 78, 59, "0xfffcf0"),
            (detail, 26, 78, 122, "0xdde8e2"),
            ("1/16 ×" if i == 3 else "1/8 ×", 26, 554, 68, "0xeac889"),
        ]:
            filters.append(f"drawtext=fontfile='{path}':text='{text}':fontsize={size}:fontcolor={color}:x={x}:y={y}:{active}")
    return ",".join(filters)


def export(output, keep_native=False):
    previews = {"flight-angle", "flight-0-055", "flight-1-055", "flight-2-047",
                "flight-3-077", "flight-4-045"}
    samples = b"".join((output / f"flight-{i}.f32le").read_bytes() for i in range(len(SHOTS)))
    assert len(samples) == FRAMES*len(SHOTS)*1600*4
    audio = output / "flight-mix.f32le"
    audio.write_bytes(samples)
    args = [
        get_ffmpeg_exe(), "-v", "warning", "-y",
        "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "1920x1080", "-r", "30", "-i", "-",
        "-f", "f32le", "-ar", "48000", "-ac", "1", "-i", str(audio),
        "-vf", captions(), "-c:v", "libx264", "-crf", "17", "-pix_fmt", "yuv420p",
        "-threads", "6", "-preset", "fast", "-c:a", "aac", "-b:a", "160k",
        "-movflags", "+faststart", str(output / "flight.mp4"),
    ]
    frames = [output / f"flight-{i}-{f:03}.rgba" for i in range(len(SHOTS)) for f in range(FRAMES)]
    controls = [output / f"flight-{view}.rgba" for view in ["angle", "aligned", "steep", "options", "help"]]
    for raw in [*controls, *frames]:
        if raw in controls or raw.stem in previews or keep_native:
            img = Image.frombytes("RGBA", SIZE, raw.read_bytes()).convert("RGB")
            img.save(raw.with_suffix(".png"), compress_level=2)
    with subprocess.Popen(args, stdin=subprocess.PIPE) as encoder:
        for raw in frames:
            data = raw.read_bytes()
            assert len(data) == SIZE[0]*SIZE[1]*4
            encoder.stdin.write(data)
        encoder.stdin.close()
        if encoder.wait() != 0:
            raise RuntimeError("Flight video export failed")
    for raw in [*controls, *frames]:
        raw.unlink()


if __name__ == "__main__":
    export(Path(__file__).resolve().parents[2] / "target/visual-qa/flight")
