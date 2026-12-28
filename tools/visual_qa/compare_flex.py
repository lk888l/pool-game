"""Compose real S captures and in-game R seeks. Run after run.py . flex --modes flex."""
import csv
import math
import subprocess
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw

from compare_strokes import FPS, GOLD, MUTED, OUTPUT, RATE, WHITE, executable, label

SIZE = 1920, 1080
INK, PANEL, GRID = "#07171c", "#102931", "#335057"
HARDNESS = (7, 6, 5)
COLORS = {7: "#9acbfe", 6: "#79e6c1", 5: GOLD}
SHOTS = ("centre", "draw", "follow", "right")
NAMES = ("侧面慢放", "低杆回拉", "高杆跟进", "右塞回弯与碰库")
TIPS = ("中杆", "低杆 0.40 R", "高杆 0.40 R", "右塞 0.50 R")


def rows(path):
    with path.open(encoding="utf8") as src:
        return list(csv.DictReader(src))


def profile(hard):
    return f"{hard} 硬 {10-hard} 弹"


def raw(folder, name):
    return Image.frombytes("RGBA", SIZE, (folder / f"flex-{name}.rgba").read_bytes()).convert("RGB")


def heading(draw, n, title, detail, rate, total=6):
    label(draw, (54, 60), f"0{n} / 0{total}", 29, GOLD, True)
    label(draw, (216, 55), title, 46, WHITE, True)
    label(draw, (690, 60), detail, 27, MUTED)
    label(draw, (1862, 59), rate, 30, WHITE, True, "rm")
    draw.line((54, 112, 1866, 112), GRID, 2)


def timing(draw, i, length, hit, ms):
    pos = lambda n: round(56 + n * (1352 / (length - 1)))
    draw.line((56, 1020, 1408, 1020), GRID, 6)
    draw.line((56, 1020, pos(i), 1020), COLORS[6], 6)
    draw.line((pos(hit), 1005, pos(hit), 1035), GOLD, 4)
    x = pos(i)
    draw.ellipse((x - 9, 1011, x + 9, 1029), fill=WHITE)
    stamp = "触球" if i == hit else f"触球{('前' if i < hit else '后')}   {abs(i-hit)*ms} ms"
    label(draw, (1864, 1016), stamp, 30, GOLD if i == hit else MUTED, True, "rm")


def intro(folder, data):
    page = Image.new("RGB", SIZE, INK)
    page.paste(raw(folder, "centre-6-050").crop((0, 286, 1920, 770)), (0, 342))
    d = ImageDraw.Draw(page)
    label(d, (62, 72), "斯诺克小头杆     /     9.5 mm     /     中皮头", 32, COLORS[6], True)
    label(d, (56, 190), "压杆、回弹与母球走位", 84, WHITE, True)
    label(d, (62, 292), "三档硬弹使用相同的鼠标输入     ·     实时出杆与逐帧回放", 32, MUTED)
    for index, hard in enumerate(HARDNESS):
        x = 62 + 624 * index
        d.rectangle((x, 905, x + 8, 997), COLORS[hard])
        label(d, (x + 38, 920), profile(hard) + ("    默认" if hard == 6 else ""), 36, COLORS[hard], True)
        bend = float(data[hard, "centre"]["bend_mm"])
        label(d, (x + 38, 981), f"最大下弯   {bend:.1f} mm", 27, MUTED)
    return page


def live(folder, hard, r, i, single):
    page = raw(folder, f"live-{hard}-{i:03}")
    d = ImageDraw.Draw(page)
    d.rectangle((0, 0, 1920, 114), INK)
    heading(d, 1, "杆后原速", "中杆    /    2 倍自然手速    /    各档独立击球声", "S    × 1.0",
            5 if single else 6)
    d.rectangle((0, 870, 1920, 1080), INK)
    label(d, (56, 929), profile(hard), 47, COLORS[hard], True)
    for x, title, val in [(410, "下弯峰值", f"{float(r['bend_mm']):.1f} mm"),
                          (850, "输入", f"{float(r['input_mps']):.3f} m/s"),
                          (1360, "母球初速", f"{float(r['launch_mps']):.3f} m/s")]:
        label(d, (x, 930), title, 27, MUTED)
        label(d, (x + 152, 927), val, 37, WHITE, True)
    timing(d, i, 75, 34, 20)
    return page


def rail_track(capture, track, i, color):
    # Same top camera as flex_camera. Project the past ball centres onto
    # the cloth at ball-centre height. Keep the current ball unobscured.
    px = 540 / (math.tan(math.radians(12.5)) * (2.4 - 0.028575))
    points = [(round(960 + px * (float(t["x_m"]) - 0.46)),
               round(540 + px * float(t["z_m"]))) for t in track[16:i+1]]
    if len(points) < 2:
        return
    path = [point for point in points if math.dist(point, points[-1]) > 32]
    if len(path) > 1:
        d = ImageDraw.Draw(capture, "RGBA")
        d.line(path, color+"ba", 4, joint="curve")
        for x, y in path[::10]:
            d.ellipse((x-5, y-5, x+5, y+5), color+"dc")


def compare(folder, name, data, tracks, i):
    n = SHOTS.index(name)
    page = Image.new("RGB", SIZE, INK)
    d = ImageDraw.Draw(page)
    rate = "0.25" if n == 0 else "0.5"
    heading(d, 2 if n == 0 else n + 3, NAMES[n],
            f"{TIPS[n]}    /    {data[6, name]['hand_ratio']} 倍手速    /    声音取自 6 硬 4 弹",
            "R    × " + rate)
    for index, h in enumerate(HARDNESS):
        r = data[h, name]
        t = tracks[h, name][i]
        y = 134 + index * 280
        d.rectangle((54, y, 457, y + 263), PANEL)
        d.rectangle((54, y, 60, y + 263), COLORS[h])
        label(d, (88, y + 47), profile(h), 37, COLORS[h], True)
        if n == 0:
            stats = [("当前下弯", f"{float(t['bend_mm']):+.2f} mm"),
                     ("输入", f"{float(r['input_mps']):.3f} m/s"),
                     ("初速", f"{float(r['launch_mps']):.3f} m/s")]
        elif n == 3:
            stats = [("侧旋", f"{float(r['side_rad_s']):.2f} rad/s"),
                     ("50 cm 横移", f"{float(r['lateral_50cm_mm']):.2f} mm"),
                     ("50 cm 回弯", f"{float(r['turn_50cm_deg']):.3f}°"),
                     ("出库角", f"{float(r['bank_deg']):.3f}°")]
        else:
            stats = [("后旋" if n == 1 else "前旋", f"{abs(float(r['roll_rad_s'])):.2f} rad/s"),
                     ("碰后 0.20 s", f"{float(r['travel_200ms_mm']):+.2f} mm"),
                     ("碰后 0.55 s", f"{float(r['travel_550ms_mm']):+.2f} mm")]
        for k, (key, value) in enumerate(stats):
            line_y = y + (99 + k * 44 if n == 3 else 111 + k * 54)
            label(d, (88, line_y), key, 24, MUTED)
            label(d, (432, line_y), value, 27, WHITE, True, "rm")
        top = [332, 360, 360, 424][n]
        capture = raw(folder, f"{name}-{h}-{i:03}")
        if n == 3:
            rail_track(capture, tracks[h, name], i, COLORS[h])
        strip = capture.resize((1408, 264), Image.Resampling.LANCZOS, (0, top, 1920, top + 360))
        page.paste(strip, (458, y))
    timing(d, i, len(tracks[6, name]), 100 if n == 0 else 16, 5 if n == 0 else 10)
    return page


def detail(folder, track, i):
    page = Image.new("RGB", SIZE, INK)
    d = ImageDraw.Draw(page)
    heading(d, 3, "杆身局部与余振", "6 硬 4 弹    /    侧面局部放大    /    下弯为正", "R    × 0.125")
    # Keep both axes at the same scale. Graph ordinates come directly from Clip.
    capture = raw(folder, f"centre-6-{i:03}")
    page.paste(capture.resize((1812, 453), Image.Resampling.LANCZOS, (60, 362, 1060, 612)), (54, 140))
    bend = float(track[i]["bend_mm"])
    label(d, (54, 661), "杆身位移", 33, WHITE, True)
    label(d, (320, 658), f"{bend:+.3f} mm", 38, COLORS[6], True)
    label(d, (1864, 663), "虚拟手架与乌木接缝之间的最大位移", 26, MUTED, anchor="rm")
    x = lambda j: round(148 + 1708 * j / (len(track)-1))
    y = lambda v: round(864 - 34 * v)
    for v in (4, 2, 0, -2):
        label(d, (112, y(v)), f"{v:+d}", 24, MUTED, anchor="rm")
        d.line((148, y(v), 1856, y(v)), GRID, 2)
    pts = [(x(j), y(float(t["bend_mm"]))) for j, t in enumerate(track)]
    d.line(pts, "#426875", 4)
    d.line(pts[:i+1], COLORS[6], 6)
    d.line((x(100), 702, x(100), 944), GOLD, 3)
    d.line((x(i), 702, x(i), 944), WHITE, 2)
    d.ellipse((x(i)-10, y(bend)-10, x(i)+10, y(bend)+10), fill=WHITE)
    timing(d, i, len(track), 100, 5)
    return page


def full_view(folder, name, hard, r, track, i):
    page = raw(folder, f"{name}-{hard}-{i:03}")
    d = ImageDraw.Draw(page)
    n = SHOTS.index(name)
    d.rectangle((0, 0, 1920, 114), INK)
    heading(d, n + 2, NAMES[n], f"{TIPS[n]}    /    {r['hand_ratio']} 倍自然手速",
            "R    × 0.25" if n == 0 else "R    × 0.5", 5)
    d.rectangle((0, 870, 1920, 1080), INK)
    label(d, (56, 929), profile(hard), 47, COLORS[hard], True)
    if name == "centre":
        stats = [("当前下弯", f"{float(track[i]['bend_mm']):+.3f} mm"),
                 ("峰值", f"{float(r['bend_mm']):.1f} mm"),
                 ("母球初速", f"{float(r['launch_mps']):.3f} m/s")]
    elif name == "right":
        stats = [("50 cm 横移", f"{float(r['lateral_50cm_mm']):.2f} mm"),
                 ("50 cm 回弯", f"{float(r['turn_50cm_deg']):.3f}°"),
                 ("出库角", f"{float(r['bank_deg']):.3f}°")]
    else:
        stats = [("后旋" if name == "draw" else "前旋", f"{abs(float(r['roll_rad_s'])):.2f} rad/s"),
                 ("碰后 0.20 s", f"{float(r['travel_200ms_mm']):+.2f} mm"),
                 ("碰后 0.55 s", f"{float(r['travel_550ms_mm']):+.2f} mm")]
    for x, (title, val) in zip([408, 904, 1396], stats):
        label(d, (x, 930), title, 27, MUTED)
        label(d, (x + 164, 927), val, 35, WHITE, True)
    timing(d, i, len(track), 100 if n == 0 else 16, 5 if n == 0 else 10)
    return page


def export(output, keep_native=False):
    data = {(int(r["hardness"]), r["shot"]): r for r in rows(output / "flex.csv")}
    assert len(data) == 12
    tracks = {}
    for (h, name), r in data.items():
        track = rows(output / f"flex-{name}-{h}.csv")
        tracks[h, name] = track
        hit = 100 if name == "centre" else 16
        assert len(track) == (144 if name == "centre" else 100)
        assert float(r["bend_mm"]) == 10.5 - h
        assert float(track[hit]["shot_s"]) == float(track[hit]["bend_mm"]) == 0
        assert float(track[hit + 1]["x_m"]) > float(track[hit]["x_m"])
        assert float(track[-1]["bend_mm"]) == 0
    for h in HARDNESS:
        t = tracks[h, "centre"]
        assert max(float(row["bend_mm"]) for row in t) == 10.5 - h
        assert float(t[103]["bend_mm"]) < 0 < float(t[109]["bend_mm"])
        # All takes share the same time, gap and contact. Verify the
        # actual cue attack before the first independently timed slate sound.
        assert [r["gap_before_contact_mm"] for r in t] == [
            r["gap_before_contact_mm"] for r in tracks[6, "centre"]]
        stride = 4 * RATE // FPS
        live_pcm = (output / f"flex-live-{h}.f32le").read_bytes()
        attack = live_pcm[34 * stride:36 * stride]
        assert not any(live_pcm[:34 * stride]) and any(attack)
        side_pcm = (output / f"flex-centre-{h}.f32le").read_bytes()
        assert side_pcm[100 * stride:102 * stride] == attack
        raw(output, f"panel-{h}").save(output / f"flex-panel-{h}.png")
        raw(output, f"adjusted-{h}").save(output / f"flex-adjusted-{h}.png")
    encode(output, data, tracks)
    if keep_native:
        for h in HARDNESS:
            encode(output, data, tracks, h)
    else:
        for path in output.glob("flex-*.rgba"):
            path.unlink()


def encode(output, data, tracks, single=None):
    path = output / ("flex.mp4" if single is None else f"flex-{single}-{10-single}.mp4")
    # Each frame is paired with one 20 ms chunk. On holds no voice is retriggered.
    audio = bytearray()
    scenes = []

    def scene(name, h, count, before, after, repeat=1):
        scenes.append((name, h, count, before, after, repeat))
        stride = 4 * RATE // FPS
        part = bytearray(stride * (before + count * repeat + after))
        if name != "intro":
            pcm = (output / f"flex-{name}-{h}.f32le").read_bytes()
            assert len(pcm) == stride * count * repeat
            offset = stride * before
            part[offset:offset+len(pcm)] = pcm
        audio.extend(part)

    if single is None:
        scene("intro", 6, 1, 0, 99)
    for hard in HARDNESS if single is None else (single,):
        scene("live", hard, 75, 18, 30)
    scene("centre", single or 6, 144, 20, 32)
    if single is None:
        scene("detail", 6, 144, 15, 35, 2)
    for name in SHOTS[1:]:
        scene(name, single or 6, 100, 25, 65)
    with tempfile.TemporaryDirectory() as tmp:
        pcm = Path(tmp) / "shots.f32le"
        pcm.write_bytes(audio)
        cmd = [executable(), "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24",
               "-s", "1920x1080", "-r", str(FPS), "-i", "-", "-f", "f32le", "-ac", "1",
               "-ar", str(RATE), "-i", str(pcm), "-c:v", "libx264", "-crf", "16",
               "-preset", "fast", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "160k",
               "-movflags", "+faststart", str(path)]
        with subprocess.Popen(cmd, stdin=subprocess.PIPE) as proc:
            for name, h, count, before, after, repeat in scenes:
                for i in range(count):
                    if name == "intro":
                        frame = intro(output, data)
                    elif name == "live":
                        frame = live(output, h, data[h, "centre"], i, single)
                    elif name == "detail":
                        frame = detail(output, tracks[6, "centre"], i)
                    elif single is not None:
                        frame = full_view(output, name, h, data[h, name], tracks[h, name], i)
                    else:
                        frame = compare(output, name, data, tracks, i)
                    rgb = frame.tobytes()
                    for _ in range(repeat + (before if i == 0 else 0) + (after if i == count-1 else 0)):
                        proc.stdin.write(rgb)
            proc.stdin.close()
            if proc.wait():
                raise RuntimeError("Failed to encode the snooker review")
    print(f"Snooker comparison: {len(audio) / (4 * RATE):.2f} s, {path}", flush=True)


if __name__ == "__main__":
    export(OUTPUT / "flex", True)
