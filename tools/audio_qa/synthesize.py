"""Rebuild the mono impact bank from spectral envelopes (NumPy only).

No recordings, decoder or network required. The broad bands and timing are
tuned against the shot pairs listed in docs/audio-review. The game adds the
shared stereo room, gain, positional filtering and interpolation at runtime.
"""
import argparse
from pathlib import Path

import numpy as np

RATE = 48_000
LENGTH = RATE * 110 // 1000
VARIANTS = 4
BANK = Path(__file__).resolve().parents[2] / "assets/audio"
TIME = np.arange(LENGTH) * 1000 / RATE
# Frequency in Hz, magnitude in dB. Links between points are linear in Hz.
# These are smoothed source spectra, not Fourier coefficients of any shot.
# For the cue this describes the tip only. The shaft rings independently.
# Ball contact is strongest around 2 kHz with a shorter, brighter front.
SPECTRA = {
    "cue": [
        (0, -70), (140, -14), (340, -5), (570, -1), (780, 0), (1110, -3), (1500, -6),
        (1880, -1), (2420, -1), (2860, -3), (3300, -7), (3870, -9), (4550, -12),
        (5250, -17), (6500, -24), (8300, -31), (11000, -36), (14600, -43), (19000, -65),
    ],
    "ball": [
        (0, -70), (180, -27), (550, -25), (870, -20), (1200, -11), (1520, -5),
        (1810, -1), (2030, 0), (2260, -0.5), (2540, -1.7), (2960, -2.6), (3190, -5),
        (3500, -10), (3870, -15), (4300, -23), (5060, -30), (6700, -37), (8200, -39),
        (11000, -43), (15000, -49), (19200, -66),
    ],
    "cushion": [
        (0, -65), (95, -15), (190, -4), (310, 0), (540, -4), (780, -9), (1040, -13),
        (1440, -18), (1900, -20), (2440, -19), (2900, -22), (3650, -38), (7000, -60),
    ],
    "cloth": [
        (0, -60), (115, -13), (260, 0), (500, -6), (900, -18), (1500, -24), (2100, -26),
        (3800, -29), (5900, -34), (9800, -55),
    ],
    "jaw": [
        (0, -62), (170, -15), (290, -8), (480, -3), (810, 0), (990, -3), (1330, -6), (1700, -9),
        (2030, -16), (2700, -23), (4200, -35), (7900, -50),
    ],
    "lip": [
        (0, -65), (170, -16), (360, -7), (590, 0), (950, -5), (1300, -9), (1640, -13),
        (2350, -16), (3030, -24), (4420, -38), (8500, -54),
    ],
    "bed": [
        (0, -70), (95, -10), (170, -2), (285, 0), (410, -6), (520, -13), (780, -16),
        (1000, -20), (1450, -32), (2400, -36), (5000, -55),
    ],
    "lining": [
        (0, -65), (120, -14), (280, -4), (490, 0), (745, -1), (980, -4), (1200, -6),
        (1520, -4), (1730, -7), (2050, -16), (2450, -25), (3500, -29), (5500, -41), (9800, -58),
    ],
    "return": [
        (0, -65), (100, -16), (295, 0), (435, -3), (760, -10), (1250, -14), (1730, -14),
        (2600, -20), (3900, -23), (5900, -25), (8200, -28), (11000, -32), (12400, -38),
        (14900, -54),
    ],
}

# Contact pulse, first scattered reflections and resonant body have independent
# amplitudes. The last two columns shift the spectrum and tilt it per layer.
#                pulse   first   body   body decay (ms)   shift    tilt (dB)
PARAMS = {
    "cue":       (0.68,  0.24,  0.43,    15.5,            0.041,    3.2),
    "ball":      (0.81,  0.31,  0.37,    12.0,            0.085,    1.1),
    "cushion":   (0.38,  0.39,  0.85,    20.0,            0.056,    2.8),
    "cloth":     (0.15,  0.23,  0.98,    18.0,            0.050,    2.8),
    "jaw":       (0.39,  0.46,  0.81,    16.0,            0.060,    3.3),
    "lip":       (0.47,  0.43,  0.75,    15.0,            0.049,    3.4),
    "bed":       (0.41,  0.37,  0.88,    11.0,            0.055,    3.1),
    "lining":    (0.30,  0.38,  0.88,    22.0,            0.046,    2.5),
    "return":    (0.08,  0.11,  0.98,    21.0,            0.036,    1.5),
}


def unit(x):
    return x / np.linalg.norm(x)


def response(name, layer, variant, rng):
    """A causal minimum-phase filter retains the pressure pulse's sharp edge."""
    freq = np.fft.rfftfreq(2048, 1 / RATE)
    hz, db = np.array(SPECTRA[name]).T
    shift, tilt = PARAMS[name][-2:]
    f = freq / (1 + shift * layer + (variant - 1.5) * 0.011)
    gain = np.interp(f, hz, db, right=-85)
    # Retain a little variation within each broad band, especially in the wood.
    bands = np.arange(0, 25000, 180)
    gain += np.interp(f, bands, rng.normal(0, 1.25, len(bands)))
    gain += layer * tilt * np.clip(np.log2((f + 100) / 1250), -1.5, 2.0)
    if name == "cue" and layer > 0:
        # The break has a distinct crack from the harder, faster tip.
        gain += 2.2 * np.exp(-0.5 * ((f - 4650) / 960) ** 2)
    # Fold the real cepstrum onto positive quefrencies, preserving DC and Nyquist.
    cepstrum = np.fft.irfft(gain * (np.log(10) / 20))
    half = len(cepstrum) // 2
    cepstrum[1:half] *= 2
    cepstrum[half + 1:] = 0
    kernel = np.fft.irfft(np.exp(np.fft.rfft(cepstrum)))[:480]
    kernel[-120:] *= np.linspace(1, 0, 120)
    return unit(kernel)


def shaft(layer, variant, rng):
    """Damped wood modes. Keep their pitch and phase across velocity layers."""
    hz = np.array([324, 494, 561, 692, 849, 936, 1055, 1180, 1380, 1660, 1930, 2390, 2930])
    weight = np.array([1., .49, .51, .48, .62, .55, .62, .74, .96, .86, .80, .41, .38])
    hz = hz * rng.uniform(.97, 1.03, len(hz))
    weight *= rng.uniform(.68, 1.32, len(hz))
    weight *= (hz / 900) ** (layer * .38 + (variant - 1.5) * .12)
    decay = rng.uniform(22, 31, len(hz)) / (1 + (hz / 3130) ** 2)
    phase = rng.uniform(-np.pi, np.pi, len(hz))
    # Stagger the modes slightly. Higher modes settle before the lower ones.
    t = np.maximum(0, TIME[:, None] - rng.uniform(1.05, 2.55, len(hz)))
    envelope = -np.expm1(-t / .85) * np.exp(-t / decay)
    modes = np.sin(2 * np.pi * hz * t / 1000 + phase)
    return unit(np.sum(weight * modes * envelope, axis=1))


def tip(layer, variant, h):
    """One pressure cycle under a short, harder contact click."""
    # A Ricker pulse has a smooth compression and release with no DC step.
    # Anchor the peak across layers, so interpolating force doesn't smear it.
    centre = 1.15
    hz = (665, 826, 1160)[layer + 1] * (1 + (variant - 1.5) * .058)
    a = (np.pi * hz * (TIME - centre) / 1000) ** 2
    pressure = (1 - 2 * a) * np.exp(-a)
    pressure *= np.clip(TIME / .30, 0, 1)
    # Separate the faster surface click from the pressure pulse. Its peak
    # sits on the first lobe of the pulse at every cue speed.
    h = unit(np.diff(h, prepend=0))
    click = np.zeros(LENGTH)
    peak = np.argmax(abs(h))
    start = round((centre - .36) * RATE / 1000) - peak
    click[start:start + len(h)] = -h * np.sign(h[peak])
    bite = (.11, .39, .91)[layer + 1] * (1 + .145 * (variant - 1.5))
    return unit(unit(pressure) + bite * click)


def synthesize(name, layer, variant):
    # Adjacent layers share paths and polarity for a smooth crossfade.
    rng = np.random.default_rng(2387 + 29 * list(SPECTRA).index(name) + variant)
    h = response(name, layer, variant, rng)
    pulse, first, body, decay, _, _ = PARAMS[name]
    path_scale = rng.uniform(0.80, 1.20)
    reflected = np.zeros(LENGTH)
    # Keep the first wavefront intact. Early paths arrive after the
    # tip or resin pulse. They are never additional contact events.
    if name == "cue":
        direct = tip(layer, variant, h)
        paths = [(3.15, .52), (4.9, .44), (6.8, .4), (8.6, .3), (13.3, .23)]
    else:
        attack = {"ball": .08, "lining": 2.5, "return": 4.0}.get(name, 1.0)
        onset = round(attack * path_scale * RATE / 1000)
        direct = np.zeros(LENGTH)
        direct[onset:onset + len(h)] = h
        if name == "ball":
            paths = [(0.52, .61), (2.22, .34), (3.76, .31), (6.8, .35), (9.6, .38), (13.9, .24)]
        else:
            reflected[3] = 1 if onset > RATE // 1000 else 0.22
            paths = [(0.69, 0.36), (1.33, 0.43), (3.58, 0.63), (5.6, 0.36), (8.7, 0.26)]
    for ms, gain in paths:
        i = round(ms * rng.uniform(0.84, 1.16) * RATE / 1000)
        reflected[i] = gain * rng.uniform(0.75, 1.25) * rng.choice([-1, 1])
    noise = rng.standard_normal(LENGTH)
    env = -np.expm1(-TIME / 0.7) * np.exp(-TIME / decay)
    if name == "cue":
        env *= np.clip((TIME - 1.55) / 2.1, 0, 1)
    if name == "ball":
        env *= np.clip(TIME / 3., 0, 1)
    if name == "cloth":
        env *= 1 - np.exp(-TIME / 5)
    if name == "lining":
        # A small low-frequency swell in the leather after the main knock.
        env += 0.12 * np.exp(-np.abs(TIME - rng.uniform(62, 78)) / 14)
    if name == "return":
        # Small rattles of the wire and binding follow the first landing.
        env *= 1 - np.exp(-TIME / 4)
        env += 0.42 * np.exp(-np.abs(TIME - rng.uniform(14, 24)) / 5)
        env += 0.35 * np.exp(-np.abs(TIME - rng.uniform(40, 63)) / 9)
    # Let the high end die first. The leather/shaft band continues briefly
    # after the hard leading edge, even on soft rolls.
    resonant = np.convolve(noise * env, h, mode="full")[:LENGTH]
    cutoff = {"ball": 1450, "cue": 2800, "cushion": 900, "lining": 980}.get(name, 1800)
    taps = np.exp(-np.arange(96) * (2 * np.pi * cutoff / RATE))
    filtered = np.convolve(resonant, taps / taps.sum())[:LENGTH]
    late = np.clip(TIME / (6 if name in ("ball", "cushion") else 15), 0, 1)
    body_signal = resonant * (1 - late) + filtered * late
    # A bounce off the cloth loses some of the very top of the ball click.
    bounce = unit(np.convolve(h, taps)) if name == "ball" else h
    strikes = pulse * direct + first * np.convolve(unit(reflected), bounce)[:LENGTH]
    y = strikes + body * unit(body_signal)
    if name == "cue":
        y += (.71 - .22 * layer) * shaft(layer, variant, rng)
    y[:3] = 0
    y *= np.clip((110 - TIME) / 35, 0, 1)
    y[-1] = 0
    return y * (0.89 / np.max(np.abs(y)))


def build(directory):
    directory.mkdir(parents=True, exist_ok=True)
    for name in SPECTRA:
        samples = np.stack([synthesize(name, layer, variant)
                            for layer in (-1, 0, 1) for variant in range(VARIANTS)])
        assert np.isfinite(samples).all() and abs(samples).max() < 1
        np.rint(samples * 32767).astype("<i2").tofile(directory / f"{name}.pcm")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=BANK)
    build(parser.parse_args().output)
