"""Run python -B -m unittest discover -s art -p test_gt7.py."""

import struct
import unittest

import numpy as np
from scipy.ndimage import map_coordinates
import zstandard

from bake_gt7 import DOMAIN, LUMA, OUTPUT, STIMULI, TARGETS, bake, extend_highlights, gt7_sdr, reference


def greys(values):
    return np.repeat(np.asarray(values)[:, None], 3, axis=1)


class GT7Tests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.ktx = OUTPUT.read_bytes()
        offset, length, count = struct.unpack_from("<3Q", cls.ktx, 80)
        raw = zstandard.ZstdDecompressor().decompress(cls.ktx[offset:offset + length])
        if len(raw) != count or offset + length != len(cls.ktx):
            raise ValueError("Unexpected length of GT7 LUT")
        cls.volume = np.frombuffer(raw, dtype="<f2").reshape(65, 65, 65, 4)
        cls.channels = cls.volume[..., :3].astype(np.float64).transpose(3, 0, 1, 2)

    def sample(self, inputs):
        # Emulate level-zero trilinear sampling. The shader's half-texel
        # offset places integer grid coordinates at texel centres.
        t = np.sqrt(np.sqrt(np.clip(inputs, 0, 128) / 128))
        uvw = (64 * t + 0.5) / 65
        zyx = (65 * uvw - 0.5).T[::-1]
        return np.stack([map_coordinates(c, zyx, order=1, mode="nearest")
                         for c in self.channels], axis=-1)

    def test_polyphony_sdr_ictcp(self):
        # Results of GT7ToneMapping::initializeAsSDR / applyToneMapping
        # from the v1.0 C++ sample in Rec.2020. Its ST 2084 uses float32.
        inputs = [
            (0.5, 1.23, 0.75), (12.3, 34.3, 56.9), (150.47, 64.51, 0.5),
            (0.01, 0.02, 0.03), (0.1, 0.5, 0.2), (2.8, 1.0, 0.45),
            (2.0, 3.0, 1.0), (5.0, 0.2, 0.01),
        ]
        expected = [
            (0.19962250, 0.49070296, 0.29956776), (1, 1, 1), (1, 1, 0.73875117),
            (0.00129836, 0.00321952, 0.00533359), (0.03338701, 0.19559416, 0.07274023),
            (0.95495147, 0.37283134, 0.16674276), (0.68081015, 0.94526207, 0.35979128),
            (1.0, 0.04744760, 0.00052531),
        ]
        np.testing.assert_allclose(gt7_sdr(inputs), expected, atol=5e-5)

    def test_linear_rgba16f_volume_matches_bake(self):
        self.assertEqual(self.ktx[:12], b"\xabKTX 20\xbb\r\n\x1a\n")
        self.assertEqual(struct.unpack_from("<9I", self.ktx, 12),
                         (97, 2, 65, 65, 65, 0, 1, 1, 2))
        dfd_offset = struct.unpack_from("<I", self.ktx, 48)[0]
        self.assertEqual(self.ktx[dfd_offset + 14], 1)  # Linear transfer
        self.assertTrue(np.isfinite(self.volume).all())
        self.assertTrue(((self.volume >= 0) & (self.volume <= 1)).all())
        np.testing.assert_array_equal(self.volume[..., 3], 1)
        np.testing.assert_array_equal(self.volume, bake())

    def test_neutral_calibration_and_intermediate_tones(self):
        np.testing.assert_allclose(reference(greys(STIMULI)) @ LUMA, TARGETS, atol=1e-7)
        np.testing.assert_allclose(self.sample(greys(STIMULI)) @ LUMA, TARGETS, rtol=0.01)
        # Independent samples between the four anchors from Bevy's Tony LUT.
        x = greys([0.05, 0.10, 0.30, 0.50, 0.70, 1.25, 1.55, 1.75])
        tony = [0.05320366, 0.10134857, 0.25739071, 0.37077270,
                0.45738269, 0.61612825, 0.66979433, 0.70328157]
        np.testing.assert_allclose(self.sample(x) @ LUMA, tony, rtol=0.05)

    def test_continuous_grey_ramp_and_highlight_rolloff(self):
        ramp = greys(np.linspace(0, 4.5, 16385))
        values = self.sample(ramp)
        steps = np.diff(values @ LUMA)
        self.assertGreaterEqual(steps.min(), -1e-8)
        self.assertLess(steps.max(), 0.0005)
        self.assertLess(np.ptp(values, axis=1).max(), 0.008)
        self.assertLess(np.abs(values - reference(ramp)).max(), 0.019)
        highlights = self.sample(greys([2.0, 2.5, 3.0, 3.5])) @ LUMA
        self.assertTrue(np.all(np.diff(highlights) > 0))
        self.assertTrue(np.all(np.diff(highlights, n=2) < 0))
        self.assertLess(highlights[-1], 1)

    def test_bright_lamps_and_reflections(self):
        values = self.sample(greys([2, 4, 8, 16, 32, 64, 128])) @ LUMA
        self.assertTrue(np.all(np.diff(values) > 0.01))
        self.assertTrue(0.98 < values[-1] < 0.99)
        ramp = greys(np.geomspace(2, 128, 4096))
        y = self.sample(ramp) @ LUMA
        self.assertLess(np.abs(y - reference(ramp) @ LUMA).max(), 0.004)
        # Limit interpolation ripples in nearly white pixels to < 0.4 sRGB code.
        self.assertLess((np.maximum.accumulate(y) - y).max(), 0.003)
        rgb = np.array([[4, 3.5, 3.1], [16, 8, 7], [128, 105, 86]])
        np.testing.assert_allclose(np.cross(rgb, extend_highlights(rgb)), 0, atol=1e-12)
        np.testing.assert_array_equal(extend_highlights(greys(STIMULI)), greys(STIMULI))

    def test_blacks_and_domain_limits(self):
        dark = greys(np.geomspace(1e-9, 0.01, 400))
        self.assertLess(np.abs(self.sample(dark) - reference(dark)).max(), 0.001)
        self.assertGreater((self.sample(greys([0.001])) @ LUMA).item(), 0.001)
        np.testing.assert_array_equal(self.sample(greys([-1, 0])), greys([0, 0]))
        np.testing.assert_array_equal(self.sample(greys([65504])), self.sample(greys([DOMAIN])))
        np.testing.assert_array_equal(self.sample([[65504, -5, 1]]),
                                      self.sample([[128, 0, 1]]))

    def test_primaries_secondaries_and_saturated_colours(self):
        hues = np.vstack((np.eye(3), 1 - np.eye(3), (0.98, 0.01, 0.12),
                          (0.01, 0.15, 0.95), (1, 0.59, 0.01)))
        inputs = np.concatenate([np.outer(np.geomspace(0.0001, 128, 1500), h) for h in hues])
        uncalibrated = reference(extend_highlights(inputs), calibration=None)
        calibrated = reference(inputs)
        # A scalar calibration leaves the directions of all RGB vectors intact.
        np.testing.assert_allclose(np.cross(uncalibrated, calibrated), 0, atol=1e-14)
        error = np.abs(self.sample(inputs) - calibrated)
        self.assertLess(error.max(), 0.03)
        self.assertLess(np.quantile(error, 0.99), 0.008)

    def test_off_grid_interpolation(self):
        rng = np.random.default_rng(2025)
        for limit in (1, 4, 128):
            inputs = limit * rng.random((32768, 3)) ** 4
            error = np.abs(self.sample(inputs) - reference(inputs))
            self.assertLess(error.mean(), 0.002)
            self.assertLess(np.quantile(error, 0.99), 0.01)
            self.assertLess(error.max(), 0.03)


if __name__ == "__main__":
    unittest.main()
