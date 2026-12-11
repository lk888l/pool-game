"""Run without writing bytecode: python -B -m unittest discover -s art -p test_ball_probe.py."""

import math
import struct

import unittest
from itertools import pairwise


import numpy as np
import zstandard
from bake_ball_probe import (
    BOX_MAX,
    BOX_MIN,
    DIFFUSE_OUTPUT,
    DIFFUSE_SIZE,
    LUMA,
    OUTPUT,
    PROBE_ORIGIN,
    DirectionAtlas,
    bake,
    diffuse_convolution,
    face_directions,
    prefilter,
    room_hit,
    room_radiance,
)


def unit(directions):
    directions = np.asarray(directions, dtype=np.float32)
    return directions / np.linalg.norm(directions, axis=-1, keepdims=True)


def at(points):
    return room_radiance(np.asarray(points, dtype=np.float32) - PROBE_ORIGIN)


class RoomTests(unittest.TestCase):
    def test_box_origin_and_axis_intersections(self):
        np.testing.assert_allclose(PROBE_ORIGIN, (0, 0.826575, 0), atol=1e-7)
        np.testing.assert_allclose(BOX_MIN, (-4.6, 0, -3.8), atol=1e-6)
        np.testing.assert_allclose(BOX_MAX, (4.6, 3.55, 3.8), atol=1e-6)
        rays = np.array(((1, 0, 0), (-1, 0, 0), (0, 1, 0),
                         (0, -1, 0), (0, 0, 1), (0, 0, -1)), dtype=np.float32)
        points, axes = room_hit(rays * 3.0)
        expected = ((4.6, 0.826575, 0), (-4.6, 0.826575, 0), (0, 3.55, 0),
                    (0, 0, 0), (0, 0.826575, 3.8), (0, 0.826575, -3.8))
        np.testing.assert_allclose(points, expected, atol=1e-6)
        np.testing.assert_array_equal(axes, (0, 0, 1, 1, 2, 2))
        for invalid in ((0, 0, 0), (float('nan'), 0, 1), (0, float('inf'), 1)):
            with self.assertRaises(ValueError):
                room_hit(invalid)

    def test_cube_face_order_and_single_z_flip(self):
        np.testing.assert_array_equal(face_directions(1)[:, 0, 0],
                                      ((1, 0, 0), (-1, 0, 0), (0, 1, 0),
                                       (0, -1, 0), (0, 0, -1), (0, 0, 1)))
        cube = room_radiance(face_directions(96)) @ LUMA
        self.assertGreater(cube[4].mean(), cube[5].mean() * 4.0)
        self.assertLess(cube[5].max(), 60.0)

    def test_actual_windows_dark_mullions_and_ordinary_walls(self):
        windows = at(((-2.05, 1.8, -3.8), (0.35, 1.8, -3.8),
                      (2.75, 2.7, -3.8), (-4.6, 2.6, 0))) @ LUMA
        self.assertTrue(np.all((windows >= 400.0) & (windows <= 1000.0)))
        frames = at(((-2.4, 1.8, -3.8), (0, 1.8, -3.8), (2.4, 1.8, -3.8),
                     (0.35, 2.38, -3.8), (-4.6, 2.6, 0.70), (-3.44, 1.8, -3.8))) @ LUMA
        self.assertTrue(np.all((frames >= 1.0) & (frames <= 5.0)))
        walls = at(((0, 1.0, 3.8), (0, 0.4, 3.8), (4.6, 3.2, 0),
                    (-4.6, 3.2, 0), (1.2, 1.8, -3.8))) @ LUMA
        self.assertTrue(np.all((walls >= 15.0) & (walls <= 60.0)))

    def test_finite_nonnegative_hdr_and_no_light_or_baize(self):
        directions = face_directions(128)
        rgb = room_radiance(directions)
        self.assertEqual(rgb.dtype, np.float32)
        self.assertTrue(np.isfinite(rgb).all())
        self.assertGreaterEqual(float(rgb.min()), 0.0)
        self.assertGreater(float(rgb.max()), 700.0)
        self.assertLess(float(rgb.max()), 1000.0)
        points, axis = room_hit(directions)
        ceiling = (axis == 1) & (points[..., 1] > 3.0)
        floor = (axis == 1) & (points[..., 1] < 0.01)
        self.assertLess(float(rgb[ceiling].max()), 30.0)
        self.assertLess(float(rgb[2].max()), 30.0)
        self.assertLess(float(rgb[floor].max()), 25.0)
        # No green cloth band anywhere, including downward rays through the table.
        self.assertTrue(np.all(rgb[..., 1] <= np.maximum(rgb[..., 0], rgb[..., 2]) * 1.03))
        np.testing.assert_allclose(at(((0, 0, 0),))[0] @ LUMA, 8.0, atol=0.001)


class FilteringTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.atlas = DirectionAtlas.from_room(256)

    def test_atlas_orientation_and_longitude_wrap(self):
        directions = unit(np.array(((0.35, 1.8, -3.8), (-4.6, 2.6, 0),
                                    (0, 1.0, 3.8), (0, 3.55, 0)), dtype=np.float32) - PROBE_ORIGIN)
        expected = room_radiance(directions)
        np.testing.assert_allclose(self.atlas.sample(directions), expected, atol=2.0, rtol=0.01)
        seam = unit(((1e-7, 0.3, -1), (-1e-7, 0.3, -1)))
        np.testing.assert_allclose(self.atlas.sample(seam)[0], self.atlas.sample(seam)[1], atol=0.01)

    def test_all_cube_edges_share_directional_filter(self):
        before, after = [], []
        for first, second in ((0, 1), (0, 2), (1, 2)):
            third = 3 - first - second
            for a in (-1.0, 1.0):
                for b in (-1.0, 1.0):
                    for t in (-0.63, 0.21, 0.58):
                        ray = np.zeros(3, dtype=np.float32)
                        ray[first], ray[second], ray[third] = a, b, t
                        left, right = ray.copy(), ray.copy()
                        left[first] *= 1.000001
                        right[second] *= 1.000001
                        before.append(left)
                        after.append(right)
        before, after = unit(before), unit(after)
        np.testing.assert_allclose(self.atlas.sample(before), self.atlas.sample(after), atol=0.02)
        np.testing.assert_allclose(prefilter(before, 0.45, self.atlas),
                                   prefilter(after, 0.45, self.atlas), atol=0.02)

    def test_ggx_preserves_constant_radiance(self):
        expected = np.array((12.0, 34.0, 56.0), dtype=np.float32)
        atlas = DirectionAtlas(np.broadcast_to(expected, (32, 64, 3)).copy())
        directions = face_directions(4)
        for roughness in (1 / 9, 0.5, 1.0):
            filtered = prefilter(directions, roughness, atlas, sample_count=128)
            np.testing.assert_allclose(filtered, np.broadcast_to(expected, filtered.shape), atol=0.001)
        for invalid_count in (0, 3, 127):
            with self.assertRaises(ValueError):
                prefilter(directions, 0.5, atlas, invalid_count)

    def test_complete_small_bake_and_deadline(self):
        maps = bake(size=16, max_seconds=15.0)
        self.assertEqual(len(maps), 5)
        for mip, rgb in enumerate(maps):
            self.assertEqual(rgb.shape, (6, 16 >> mip, 16 >> mip, 3))
            self.assertTrue(np.isfinite(rgb).all())
            self.assertGreaterEqual(float(rgb.min()), 0.0)
        self.assertLess(float(maps[-1].std()), float(maps[0].std()) * 0.5)
        with self.assertRaises(TimeoutError):
            bake(size=16, max_seconds=1e-9)
        with self.assertRaises(ValueError):
            bake(size=15)


class DiffuseTests(unittest.TestCase):
    def test_finite_nonnegative_and_no_synthetic_green(self):
        rgb = diffuse_convolution(face_directions(8), sample_count=512)
        self.assertEqual(rgb.shape, (6, 8, 8, 3))
        self.assertEqual(rgb.dtype, np.float32)
        self.assertTrue(np.isfinite(rgb).all())
        self.assertGreaterEqual(float(rgb.min()), 0.0)
        self.assertLess(float(rgb.max()), 1000.0)
        self.assertTrue(np.all(rgb[..., 1] <= np.maximum(rgb[..., 0], rgb[..., 2]) * 1.03))

    def test_cosine_integral_preserves_constant_hdr_without_pi(self):
        expected = np.array((0.0, 34.0, 1300.0), dtype=np.float32)
        directions = face_directions(3)
        for count in (64, 2048):
            filtered = diffuse_convolution(
                directions,
                radiance=lambda incoming: np.broadcast_to(expected, incoming.shape),
                sample_count=count,
            )
            np.testing.assert_allclose(filtered, np.broadcast_to(expected, filtered.shape), atol=0.001)

    def test_cosine_weighted_directional_moment(self):
        # For L(w)=base+slope*w, the cosine hemisphere mean is
        # base+(2/3)*slope*N. Constants alone cannot detect an incorrect PDF.
        base = np.array((50.0, 80.0, 110.0), dtype=np.float32)
        slope = np.array((20.0, 30.0, 40.0), dtype=np.float32)
        directions = face_directions(3)
        filtered = diffuse_convolution(directions, radiance=lambda incoming: base + slope * incoming)
        np.testing.assert_allclose(filtered, base + (2.0 / 3.0) * slope * directions, atol=0.02)

    def test_sample_count_and_deadline(self):
        directions = face_directions(1)
        for count in (0, 3, 127):
            with self.assertRaises(ValueError):
                diffuse_convolution(directions, sample_count=count)
        with self.assertRaises(TimeoutError):
            diffuse_convolution(directions, deadline=0.0)


class AssetTests(unittest.TestCase):
    def test_generated_ktx2_full_linear_rgba16f_zstd_chain(self):
        self.assertTrue(OUTPUT.is_file(), 'run python -B art/bake_ball_probe.py first')
        data = OUTPUT.read_bytes()
        self.assertEqual(data[:12], b'\xabKTX 20\xbb\r\n\x1a\n')
        header = struct.unpack_from('<13I2Q', data, 12)
        fmt, scalar_size, width, height, depth, layers, faces, count, compression = header[:9]
        self.assertEqual((fmt, scalar_size, depth, layers, faces, compression), (97, 2, 0, 0, 6, 2))
        self.assertIn(width, (512, 1024))
        self.assertEqual(width, height)
        self.assertEqual(count, int(math.log2(width)) + 1)
        dfd_offset, dfd_length = header[9:11]
        self.assertEqual((dfd_offset, dfd_length), (80 + 24 * count, 92))
        self.assertEqual(data[dfd_offset + 12:dfd_offset + 15], bytes((1, 1, 1)))
        spans = []
        for mip in range(count):
            offset, encoded_size, decoded_size = struct.unpack_from('<3Q', data, 80 + mip * 24)
            size = width >> mip
            self.assertEqual(decoded_size, 6 * size * size * 8)
            self.assertGreaterEqual(offset, dfd_offset + dfd_length)
            self.assertLessEqual(offset + encoded_size, len(data))
            spans.append((offset, offset + encoded_size))
            raw = zstandard.ZstdDecompressor().decompress(data[offset:offset + encoded_size], max_output_size=decoded_size)
            self.assertEqual(len(raw), decoded_size)
            rgba = np.frombuffer(raw, dtype='<f2').reshape(6, size, size, 4)
            self.assertTrue(np.isfinite(rgba).all())
            self.assertGreaterEqual(float(rgba[..., :3].min()), 0.0)
            self.assertLess(float(rgba[..., :3].max()), 1000.0)
            np.testing.assert_array_equal(rgba[..., 3], 1.0)
            if mip == 0:
                self.assertGreater(float(rgba[4, ..., :3].max()), 700.0)
                self.assertLess(float(rgba[5, ..., :3].max()), 60.0)
                self.assertLess(float(rgba[2, ..., :3].max()), 30.0)
        spans.sort()
        for earlier, later in pairwise(spans):
            self.assertLessEqual(earlier[1], later[0])
        self.assertEqual(spans[-1][1], len(data))

    def test_generated_diffuse_single_level_linear_rgba16f_zstd(self):
        self.assertTrue(DIFFUSE_OUTPUT.is_file(), 'run python -B art/bake_ball_probe.py first')
        data = DIFFUSE_OUTPUT.read_bytes()
        self.assertEqual(data[:12], b'\xabKTX 20\xbb\r\n\x1a\n')
        header = struct.unpack_from('<13I2Q', data, 12)
        self.assertEqual(header[:9], (97, 2, 32, 32, 0, 0, 6, 1, 2))
        dfd_offset, dfd_length = header[9:11]
        self.assertEqual((dfd_offset, dfd_length), (104, 92))
        self.assertEqual(data[dfd_offset + 12:dfd_offset + 15], bytes((1, 1, 1)))
        offset, encoded_size, decoded_size = struct.unpack_from('<3Q', data, 80)
        self.assertEqual(offset, dfd_offset + dfd_length)
        self.assertEqual(offset + encoded_size, len(data))
        self.assertEqual(decoded_size, 6 * 32 * 32 * 8)
        raw = zstandard.ZstdDecompressor().decompress(data[offset:], max_output_size=decoded_size)
        self.assertEqual(len(raw), decoded_size)
        rgba = np.frombuffer(raw, dtype='<f2').reshape(6, 32, 32, 4)
        np.testing.assert_array_equal(rgba[..., 3], 1.0)
        rgb = rgba[..., :3].astype(np.float32)
        self.assertTrue(np.isfinite(rgb).all())
        self.assertGreaterEqual(float(rgb.min()), 0.0)
        self.assertLess(float(rgb.max()), 1000.0)
        self.assertTrue(np.all(rgb[..., 1] <= np.maximum(rgb[..., 0], rgb[..., 2]) * 1.03))
        # Catch an output-only pi/exposure scale or a different room source.
        expected = diffuse_convolution(face_directions(DIFFUSE_SIZE)[:, 15, 15])
        np.testing.assert_allclose(rgb[:, 15, 15], expected, rtol=0.001)


if __name__ == '__main__':
    unittest.main()
