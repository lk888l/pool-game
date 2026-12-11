"""Run: python -B -m unittest discover -s art/materials -p test_balls.py -v."""

import hashlib
import math
import struct
import unittest
from itertools import pairwise
from unittest import mock

import bake as baker
import numpy as np
import zstandard
from scipy.ndimage import find_objects, label

WRITE_KTX = baker.bake


def bake_bytes(rgb, kind):
    """Exercise the real writer without creating any test files."""
    with mock.patch.object(baker, "OUTPUT") as output:
        WRITE_KTX("fixture", rgb, kind)
        return output.__truediv__.return_value.write_bytes.call_args.args[0]


class Ktx:
    def __init__(self, data):
        self.data = data
        self.header = struct.unpack_from("<13I2Q", data, 12)
        fmt, _, width, height = self.header[:4]
        count, offset, length = self.header[7], self.header[9], self.header[10]
        self.dfd = data[offset:offset + length]
        self.levels, self.raw, self.spans = [], [], []
        decoder = zstandard.ZstdDecompressor()
        for mip in range(count):
            offset, size, raw_size = struct.unpack_from("<3Q", data, 80 + mip * 24)
            raw = decoder.decompress(data[offset:offset + size], max_output_size=raw_size)
            self.raw.append(raw)
            self.spans.append((offset, offset + size, raw_size))
            shape = (max(1, height >> mip), max(1, width >> mip), 4)
            self.levels.append(np.frombuffer(raw, dtype="<f2" if fmt == 97 else "u1").reshape(shape))


class WriterTests(unittest.TestCase):
    def test_legacy_color_normal_and_data_are_unchanged(self):
        # Captured from the pre-extension writer, hashing decompressed mip
        # bytes so the fixture is independent of the installed Zstd version.
        expected = {
            "color": "c265fb1cdad2b527d60dfece31e36d6b1ca91f37b3e09fa577f6d6229242fa3c",
            "normal": "d97d500cde990c38fa22e1e84c09ebea224818bd9647cc59bf21ef2764f72017",
            "data": "881a86874a3f57cecffc3b91c4f7d934ffd031a439b069f6e8d3a60cf974b5f1",
        }
        source = np.arange(96, dtype=np.float32).reshape(4, 8, 3) * 2.5 + 0.25
        for kind, digest in expected.items():
            with self.subTest(kind=kind):
                image = Ktx(bake_bytes(source, kind))
                self.assertEqual(hashlib.sha256(b"".join(image.raw)).hexdigest(), digest)
                self.assertEqual(image.header[:4], (43 if kind == "color" else 37, 1, 8, 4))
                self.assertEqual(image.dfd[12:15], bytes((1, 1, 2 if kind == "color" else 1)))
                self.assertEqual(image.dfd[20:28], bytes((4, 0, 0, 0, 0, 0, 0, 0)))
                for i, channel in enumerate((0, 1, 2, 15)):
                    self.assertEqual(struct.unpack_from("<HBBIII", image.dfd, 28 + 16 * i),
                                     (8 * i, 7, channel | (16 if kind == "color" and i == 3 else 0),
                                      0, 0, 255))

    def test_normal16_renormalizes_base_and_every_mip_without_srgb(self):
        source = np.empty((4, 8, 3), dtype=np.float32)
        source[..., 0] = np.linspace(-0.7, 0.6, 8)
        source[..., 1] = np.linspace(-0.3, 0.5, 4)[:, None]
        source[..., 2] = 0.6
        image = Ktx(bake_bytes(source * 0.5 + 0.5, "normal16"))
        n = source / np.linalg.norm(source, axis=-1, keepdims=True)
        for mip, rgba in enumerate(image.levels):
            with self.subTest(mip=mip):
                np.testing.assert_allclose(rgba[..., :3].astype(np.float32) * 2 - 1, n, atol=0.001)
                np.testing.assert_array_equal(rgba[..., 3], 1.0)
            h, w = n.shape[:2]
            if h == 1 and w == 1:
                break
            n = n.reshape(max(1, h // 2), min(2, h), max(1, w // 2), min(2, w), 3).mean(axis=(1, 3))
            n /= np.linalg.norm(n, axis=-1, keepdims=True)
        self.assertEqual(image.header[:4], (97, 2, 8, 4))

    def test_subpixel_roughness_retains_ggx_width_proxy(self):
        rough = np.full((4, 8), 0.065, dtype=np.float32)
        rough[1, 3] = 0.21
        orm = baker.orm_map(np.full_like(rough, 255.0), rough * 255.0)
        data = bake_bytes(orm, "ball-orm")
        self.assertEqual(data, bake_bytes(orm, "ball-orm"))
        image = Ktx(data)
        moment = rough ** 4
        for rgba in image.levels:
            np.testing.assert_allclose(rgba[..., 1] / 255.0, moment ** 0.25, atol=0.5 / 255 + 1e-7)
            np.testing.assert_array_equal(rgba[..., 0], 255)
            np.testing.assert_array_equal(rgba[..., 2], 0)
            h, w = moment.shape
            if h == 1 and w == 1:
                break
            moment = moment.reshape(max(1, h // 2), min(2, h), max(1, w // 2), min(2, w)).mean(axis=(1, 3))
        self.assertGreater(image.levels[-1][0, 0, 1] / 255.0, float(rough.mean()) + 0.02)


class BallAssetTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.assets = {}
        for name in ("cue-ball", "one-ball", "ball-normal", "ball-orm"):
            path = baker.OUTPUT / (name + ".ktx2")
            if not path.is_file():
                raise AssertionError("run python -B art/materials/bake.py balls first")
            cls.assets[name] = Ktx(path.read_bytes())
        cls.normal = cls.assets["ball-normal"].levels[0][..., :3].astype(np.float32) * 2 - 1
        cls.rough = cls.assets["ball-orm"].levels[0][..., 1].astype(np.float32) / 255.0

    def test_complete_ktx2_chains_and_linear_float_dfd(self):
        for name, image in self.assets.items():
            with self.subTest(name=name):
                normal = name == "ball-normal"
                srgb = name in ("cue-ball", "one-ball")
                self.assertEqual(image.data[:12], b"\xabKTX 20\xbb\r\n\x1a\n")
                self.assertEqual(image.header[:9], (97 if normal else (43 if srgb else 37),
                                                   2 if normal else 1, 2048, 1024, 0, 0, 1, 12, 2))
                self.assertEqual(image.header[9:11], (80 + 24 * 12, 92))
                self.assertEqual(image.header[11:], (0, 0, 0, 0))
                self.assertEqual(struct.unpack_from("<IIHH", image.dfd), (92, 0, 2, 88))
                self.assertEqual(image.dfd[12:16], bytes((1, 1, 2 if srgb else 1, 0)))
                self.assertEqual(image.dfd[16:20], bytes(4))
                self.assertEqual(image.dfd[20:28], bytes((8 if normal else 4, 0, 0, 0, 0, 0, 0, 0)))
                if normal:
                    for i, channel in enumerate((0, 1, 2, 15)):
                        self.assertEqual(struct.unpack_from("<HBBIff", image.dfd, 28 + 16 * i),
                                         (16 * i, 15, 0xC0 | channel, 0, -1.0, 1.0))
                for mip, (rgba, span, raw) in enumerate(zip(image.levels, image.spans, image.raw)):
                    h, w = max(1, 1024 >> mip), max(1, 2048 >> mip)
                    self.assertEqual(len(raw), h * w * (8 if normal else 4))
                    self.assertEqual(span[2], len(raw))
                    self.assertGreaterEqual(span[0], 80 + 24 * 12 + 92)
                    self.assertLessEqual(span[1], len(image.data))
                    self.assertTrue(np.isfinite(rgba).all())
                    np.testing.assert_array_equal(rgba[..., 3], 1.0 if normal else 255)
                spans = sorted(image.spans)
                for first, second in pairwise(spans):
                    self.assertLessEqual(first[1], second[0])
                self.assertEqual(image.levels[-1].shape, (1, 1, 4))

    def test_bevy_decoded_normals_are_unit_and_very_shallow(self):
        for mip, rgba in enumerate(self.assets["ball-normal"].levels):
            with self.subTest(mip=mip):
                self.assertGreaterEqual(float(rgba.min()), 0.0)
                self.assertLessEqual(float(rgba.max()), 1.0)
                n = rgba[..., :3].astype(np.float32) * 2.0 - 1.0
                np.testing.assert_allclose(np.linalg.norm(n, axis=-1), 1.0, atol=1.5e-5)
                self.assertTrue(np.all(n[..., 2] > 0.9999))
        slope = np.linalg.norm(self.normal[..., :2], axis=-1) / self.normal[..., 2]
        self.assertGreater(float(np.sqrt(np.mean(slope ** 2))), 0.00088)
        self.assertLess(float(np.sqrt(np.mean(slope ** 2))), 0.00098)
        self.assertLess(float(slope.max()), 0.0051)
        self.assertGreater(float(np.mean(slope > 0.0005)), 0.52)
        self.assertLess(float(np.mean(slope > 0.0005)), 0.60)
        encoded = self.assets["ball-normal"].levels[0][..., 0].astype(np.float32)
        self.assertGreaterEqual(np.unique(encoded).size, 14)
        self.assertLessEqual(np.unique(encoded).size, 16)
        self.assertGreater(np.unique(encoded).size, 4 * np.unique(np.rint(encoded * 255)).size)

    def test_sparse_absolute_roughness_and_nonmetal_ao_at_all_mips(self):
        r = self.rough
        self.assertAlmostEqual(float(r.min()), 15 / 255, delta=1e-7)
        self.assertLessEqual(float(r.max()), 0.16 + 0.5 / 255)
        self.assertGreater(float(r.max()), 0.15)
        self.assertGreater(float(np.mean(r <= 0.075)), 0.970)
        self.assertLess(float(np.mean(r <= 0.075)), 0.977)
        self.assertGreater(float(r.mean()), 0.0657)
        self.assertLess(float(r.mean()), 0.0668)
        weights = np.sin((np.arange(r.shape[0]) + 0.5) * math.pi / r.shape[0])[:, None]
        # The 850 shorter, softer strokes resolve to ~1.85% mild wear and
        # ~0.335% strong cores by sphere area, not the former ~3.86% cores.
        for threshold, lower, upper in ((0.095, 0.017, 0.0205), (0.13, 0.0028, 0.0039)):
            coverage = float(np.sum((r > threshold) * weights) / (r.shape[1] * weights.sum()))
            with self.subTest(threshold=threshold):
                self.assertGreater(coverage, lower)
                self.assertLess(coverage, upper)
        brightest = float(np.sum((r > 0.15) * weights) / (r.shape[1] * weights.sum()))
        self.assertLess(brightest, 0.00015)
        for rgba in self.assets["ball-orm"].levels:
            np.testing.assert_array_equal(rgba[..., 0], 255)
            np.testing.assert_array_equal(rgba[..., 2], 0)
            self.assertGreaterEqual(float(rgba[..., 1].min()) / 255, 0.055 - 0.5 / 255)
            self.assertLessEqual(float(rgba[..., 1].max()) / 255, 0.16 + 0.5 / 255)
        coarse = self.assets["ball-orm"].levels[7][..., 1] / 255.0
        self.assertGreater(float(coarse.std()), 0.0020)
        self.assertLess(float(coarse.std()), 0.0028)
        self.assertLess(float(coarse.max()), 0.075)
        last = self.assets["ball-orm"].levels[-1][0, 0, 1] / 255.0
        self.assertAlmostEqual(last, float(np.mean(r ** 4) ** 0.25), delta=0.0022)
        self.assertAlmostEqual(last, 0.065, delta=0.5 / 255)

    def test_scuffs_are_elongated_without_a_preferred_uv_heading(self):
        # Measure resolved cores near the equator; correct X distances for
        # latitude so a UV projection cannot masquerade as directional wear.
        h, _ = self.rough.shape
        cores = self.rough[h // 4:3 * h // 4] > 0.10
        components = np.zeros(cores.shape, dtype=np.int32)
        label(cores, np.ones((3, 3)), output=components)
        aspects, headings, spans = [], [], []
        for number, box in enumerate(find_objects(components), 1):
            if box is None:
                continue
            y, x = np.nonzero(components[box] == number)
            if len(x) < 12:
                continue
            latitude = (0.5 - (h // 4 + box[0].start + y.mean() + 0.5) / h) * math.pi
            coordinates = np.stack((x, y), axis=0).astype(np.float64)
            coordinates[0] *= math.cos(latitude)
            values, vectors = np.linalg.eigh(np.cov(coordinates))
            aspects.append(math.sqrt(values[1] / max(values[0], 0.1)))
            headings.append(math.atan2(vectors[1, 1], vectors[0, 1]))
            spans.append(float(np.ptp(vectors[:, 1] @ coordinates)))
        self.assertGreater(len(aspects), 480)
        self.assertLess(len(aspects), 590)
        self.assertGreater(float(np.median(aspects)), 6.0)
        self.assertLess(float(np.median(aspects)), 9.0)
        self.assertLess(abs(np.mean(np.exp(2j * np.array(headings)))), 0.15)
        # Equatorial-texel spans keep the marks short, rather than merely
        # lowering their contrast while retaining long highlight streaks.
        self.assertGreater(float(np.median(spans)), 12.0)
        self.assertLess(float(np.median(spans)), 16.0)
        self.assertLess(float(np.percentile(spans, 95)), 24.0)
        self.assertLess(max(spans), 35.0)

    def test_meridian_wrap_and_polar_caps(self):
        for field in (self.normal, self.rough):
            seam = float(np.mean(np.abs(field[:, 0] - field[:, -1])))
            interior = float(np.mean(np.abs(np.diff(field, axis=1))))
            self.assertLess(seam, 1.5 * interior + 1e-7)
        flat = np.broadcast_to((0.0, 0.0, 1.0), self.normal[[0, -1]].shape)
        np.testing.assert_array_equal(self.normal[[0, -1]], flat)
        np.testing.assert_array_equal(self.rough[[0, -1]], np.float32(round(0.065 * 255) / 255))
        for rgba in self.assets["ball-normal"].levels:
            self.assertLess(float(np.abs(rgba[[0, -1], :, :2].astype(np.float32) * 2 - 1).max()), 0.0015)

    def test_original_pigments_remain_uniform_and_have_no_drawn_scuffs(self):
        h, w = self.rough.shape
        lon = (np.arange(w)[None, :] + 0.5) * (2 * math.pi / w)
        lat = (0.5 - (np.arange(h)[:, None] + 0.5) / h) * math.pi
        x, y, z = np.cos(lat) * np.cos(lon), np.broadcast_to(np.sin(lat), (h, w)), np.cos(lat) * np.sin(lon)
        dot_theta = np.arccos(np.maximum.reduce((np.abs(x), np.abs(y), np.abs(z))))
        cue = self.assets["cue-ball"].levels[0][..., :3]
        one = self.assets["one-ball"].levels[0][..., :3]
        for mask, pixels, color in (
            (dot_theta > 0.156, cue, (248, 246, 237)),
            (dot_theta < 0.116, cue, (204, 16, 20)),
            (np.abs(x) < math.cos(0.452), one, (255, 195, 4)),
        ):
            np.testing.assert_array_equal(pixels[mask], np.broadcast_to(color, pixels[mask].shape))
            self.assertGreater(np.count_nonzero(mask & (self.rough > 0.11)), 100)
        theta = np.arccos(np.abs(x))
        for inner, outer, color in ((0.394, 0.422, (248, 246, 237)), (0.346, 0.374, (14, 13, 13))):
            pixels = one[(theta > inner) & (theta < outer)]
            np.testing.assert_array_equal(pixels, np.broadcast_to(color, pixels.shape))
        for side in (x > 0, x < 0):
            self.assertGreater(np.count_nonzero(side & (theta < 0.326) & np.all(one == (12, 11, 11), axis=-1)), 1000)

    def test_seeded_finish_is_reproducible(self):
        first = baker._ball_microfinish(128, 256)
        second = baker._ball_microfinish(128, 256)
        for a, b in zip(first, second):
            np.testing.assert_array_equal(a, b)
        different = baker._ball_microfinish(128, 256, seed=5018)
        self.assertFalse(np.array_equal(first[1], different[1]))

    def test_rebake_matches_all_shipped_mip_payloads(self):
        calls = []

        def check(name, rgb, kind):
            calls.append(name)
            rebuilt = Ktx(bake_bytes(rgb, kind))
            expected = self.assets[name]
            self.assertEqual(rebuilt.header[:11], expected.header[:11])
            self.assertEqual(rebuilt.dfd, expected.dfd)
            self.assertEqual(hashlib.sha256(b"".join(rebuilt.raw)).digest(),
                             hashlib.sha256(b"".join(expected.raw)).digest(), name)

        with mock.patch.object(baker, "bake", side_effect=check):
            baker.balls()
        self.assertEqual(calls, ["cue-ball", "one-ball", "ball-normal", "ball-orm"])


if __name__ == "__main__":
    unittest.main()
