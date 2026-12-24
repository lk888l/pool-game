"""Unit checks for the paired visual/performance review. No renderer required."""

import json
import tempfile
import unittest
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
from unittest.mock import patch

from present import main as measure_display, summarize as summarize_display
from run import frame_stats, read_trajectory, summarize


class ReviewTests(unittest.TestCase):
    def test_fullscreen_pairs_reverse_order_and_keep_separate_files(self):
        with (
            patch("sys.argv", ["present.py", __file__, "--pairs", "3"]),
            patch.dict("os.environ"),
            patch("present.measure") as measure,
        ):
            measure_display()
        self.assertEqual(
            [(call.args[1], call.args[-1]) for call in measure.call_args_list],
            [("before", "1-"), ("after", "1-"), ("after", "2-"),
             ("before", "2-"), ("before", "3-"), ("after", "3-")],
        )

    def test_slow_frames_and_mean_are_based_on_elapsed_time(self):
        intervals = [10., 11.11, 16.67, 33.33, 50.]
        result = frame_stats(intervals)
        self.assertAlmostEqual(result["average_fps"], 5000 / sum(intervals))
        self.assertEqual(result["p50_ms"], 16.67)
        self.assertEqual(result["p95_ms"], 50.)
        self.assertEqual([r["count"] for r in result["over_budget"].values()], [3, 2, 1])
        self.assertEqual(result["over_budget"]["30"]["percent"], 20)
        for invalid in ([], [0.], [-1.], [float("nan")], [float("inf")]):
            with self.assertRaises(ValueError):
                frame_stats(invalid)

    def test_periods_in_repeated_runs_are_time_weighted(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            cycle = [5.] * 1500 + [10.] * 750 + [15.] * 500 + [20.] * 375
            (folder / "frame-ms-16.csv").write_text("\n".join(map(str, cycle * 2)))
            log = ('AdapterInfo { name: "Test GPU" }\n'
                   'QA measurement start font_pages=12\n'
                   'QA cycle 1 font_pages=14\n'
                   'QA measurement end font_pages=14\n')
            summarize(folder, log, "bench16", cycles=2)
            result = json.loads((folder / "perf-16.json").read_text())
            self.assertEqual(result["font_pages"], [12, 14, 14])
            self.assertEqual([r["p95_ms"] for r in result["periods"].values()], [5., 10., 15., 20.])
            self.assertEqual([r["samples"] for r in result["cycles"]], [len(cycle)] * 2)
            with self.assertRaises(ValueError):
                summarize(folder, log.split("QA measurement end")[0], "bench16", cycles=2)
            with self.assertRaises(ValueError):
                summarize(folder, log.split("QA measurement start")[0], "bench16", cycles=3)

    def test_recording_marker_disambiguates_old_and_spatial_traces(self):
        # Both strides divide this length. Inferring the format from size
        # alone would silently compare the wrong tick numbers.
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "opening.bin"
            data = bytes(16 * 55 * 9)
            for log, size in [("", 45), ("QA spatial trajectory", 55)]:
                path.with_suffix(".log").write_text(log)
                path.write_bytes(data)
                self.assertEqual(read_trajectory(path), (data, 16 * size))
                path.write_bytes(data[:-1])
                with self.assertRaises(ValueError):
                    read_trajectory(path)

    def test_actual_display_intervals_exclude_warmup_other_chains_and_dropped_frames(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "clock-offset-ms.txt").write_text("100")
            (root / "bench16.log").write_text(
                "1970-01-01T00:00:08Z INFO QA measurement start\n"
                "1970-01-01T00:00:38Z INFO QA measurement end\n"
            )
            csv_path = root / "presentmon.csv"
            data = "CPUStartTime,SwapChainAddress,DisplayedTime,PresentRuntime,PresentMode\n"
            data += "8090,A,10,Other,Flip\n8100,B,10,Other,Flip\n8101,A,NA,Other,Flip\n"
            data += "".join(f"{t},A,10,Other,Flip\n" for t in range(8100, 38110, 10))
            csv_path.write_text(data)
            with redirect_stdout(StringIO()):
                summarize_display(root)
            result = json.loads((root / "display.json").read_text())
            self.assertEqual(result["presented"], 3001)
            self.assertEqual(result["without_display_interval"], 1)
            self.assertEqual(result["displayed"]["average_fps"], 100)
            self.assertEqual(result["views"]["overhead"]["samples"], 1500)
            # Console 2.6.1 may expose intervals ending at a display change.
            alternate = data.replace("CPUStartTime", "CPUStartQPCTimeInMs")
            alternate = alternate.replace("DisplayedTime", "MsBetweenDisplayChange")
            alternate = alternate.replace("PresentMode\n", "PresentMode,MsInPresentAPI\n")
            csv_path.write_text(alternate.replace(",Flip\n", ",Flip,0.35\n"))
            with redirect_stdout(StringIO()):
                summarize_display(root)
            other = json.loads((root / "display.json").read_text())
            self.assertEqual(other["displayed"], result["displayed"])
            self.assertEqual(other["timings_ms"]["MsInPresentAPI"]["p95"], .35)
            csv_path.write_text(data[:len(data) // 2])
            with self.assertRaises(ValueError):
                summarize_display(root)


if __name__ == "__main__":
    unittest.main()
