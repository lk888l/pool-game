//! Cue artwork in sRGB. U makes one turn from the top of the cue. Z is the
//! distance in millimetres from the first section carrying the pattern.
use super::{CueKind, Finish, snooker};
use bevy::prelude::*;
use std::f32::consts::TAU;

pub(super) struct Pattern {
    pub width: usize,
    pub height: usize,
    pub color: fn(f32, f32) -> [u8; 4],
}

pub(super) fn pattern(kind: CueKind, finish: Finish) -> Pattern {
    use CueKind::*;
    use Finish::*;
    let map = |width, height, color: fn(f32, f32) -> [u8; 4]| Pattern {
        width,
        height,
        color,
    };
    match (kind, finish) {
        (Snooker, Inlay) => map(snooker::WIDTH, 4096, snooker::color),
        (Chinese, Inlay) => map(512, 1024, chinese),
        (Chinese, Grip) => map(256, 512, hide),
        (American, Maple) => map(256, 2048, |u, z| maple(American, u, z)),
        (American, Inlay) => map(512, 1024, american),
        (American, Grip) => map(256, 1024, linen),
        (Break, Inlay) => map(512, 1024, carbon),
        (Break, Grip) => map(256, 512, rubber),
        (Jump, Maple) => map(256, 2048, |u, z| maple(Jump, u, z)),
        (Jump, Inlay) => map(512, 1024, jump),
        (Jump, Grip) => map(256, 512, knurl),
        _ => unreachable!("no artwork for {kind:?} {finish:?}"),
    }
}

const DARK: Vec3 = Vec3::new(24., 19., 17.);
const GOLD: Vec3 = Vec3::new(221., 175., 96.);
const SILVER: Vec3 = Vec3::new(199., 205., 207.);
const IVORY: Vec3 = Vec3::new(240., 229., 198.);
const COPPER: Vec3 = Vec3::new(219., 111., 54.);

pub(super) fn rgba(rgb: Vec3) -> [u8; 4] {
    // Rust saturates out-of-range floats when casting to u8.
    [rgb.x as u8, rgb.y as u8, rgb.z as u8, 255]
}

fn hash(i: i32, j: i32) -> f32 {
    let h = (i as u32).wrapping_mul(0x8da6_b343) ^ (j as u32).wrapping_mul(0xd816_3841);
    let h = (h ^ (h >> 16)).wrapping_mul(0x7feb_352d);
    (h ^ (h >> 15)) as i32 as f32 / i32::MAX as f32
}

pub(super) fn noise(x: f32, z: f32) -> f32 {
    let i = x.floor() as i32;
    let j = z.floor() as i32;
    let smooth = |t: f32| t * t * (3. - 2. * t);
    let tx = smooth(x - i as f32);
    let tz = smooth(z - j as f32);
    let row = |j| hash(i, j).lerp(hash(i + 1, j), tx);
    row(j).lerp(row(j + 1), tz)
}

// Distance to the centreline of the nearest face, in turns of that face.
fn fold(x: f32) -> f32 {
    (x - x.round()).abs()
}

// All cut depths are positive inside. Feather over the footprint of a texel
// (narrower across the shaft than along it).
fn edge(depth: f32) -> f32 {
    (0.5 + depth / 0.20).clamp(0., 1.)
}

fn band(z: f32, half_width: f32) -> f32 {
    (0.5 + (half_width - z.abs()) / 0.65).clamp(0., 1.)
}

fn diamond(x: f32, z: f32, width: f32, length: f32) -> f32 {
    width * (1. - z.abs() / length) - x.abs()
}

// Two fine parallel lines enclosing a row of indexed blocks.
fn ring(base: Vec3, u: f32, z: f32, metal: Vec3, fill: Vec3) -> Vec3 {
    let block = edge(1.0 - fold(u * 16.) * 4.7) * band(z, 1.35);
    base.lerp(metal, band(z.abs() - 2.85, 0.52))
        .lerp(fill, block)
}

fn wood(u: f32, z: f32, radius: f32) -> f32 {
    let (s, c) = (TAU * (u - u.round())).sin_cos();
    let x = (s + 0.21 * c) * radius;
    let fibre = x + 0.19 * noise(x * 0.42, z / 62.);
    0.7 * noise(fibre * 1.1, z / 86.)
        + 0.45 * noise(fibre * 3.4, z / 29.)
        + 0.3 * noise(fibre * 6.2, z / 6.)
}

fn jump_rings(z: f32) -> Vec3 {
    DARK.lerp(GOLD, band(z.abs() - 2.15, 0.45))
        .lerp(IVORY, band(z, 0.7))
}

// The two tapers share the grain. A black collar backs the joint's metal ring.
fn maple(kind: CueKind, u: f32, z: f32) -> [u8; 4] {
    let (length, joint, base) = if kind == CueKind::Jump {
        (669., 11.2, Vec3::new(236., 212., 170.))
    } else {
        (722., 10.4, Vec3::new(230., 198., 145.))
    };
    let end = length - z;
    if end < 11. {
        return rgba(if kind == CueKind::Jump {
            jump_rings(end - 5.5)
        } else {
            ring(DARK, u, end - 5.5, SILVER, IVORY)
        });
    }
    let t = z / length;
    let r = (kind.tip_mm() * 0.5).lerp(joint, t);
    let grain = wood(u, z, r);
    let curl = (z * 0.34 + (TAU * u).sin() * 1.6 + 2. * noise(r, z / 26.)).sin();
    let maple =
        base - Vec3::new(8., 13., 18.) * t + Vec3::new(1., 1., 0.83) * (21. * grain + 3.5 * curl);
    rgba(maple)
}

fn shell(x: f32, z: f32) -> Vec3 {
    let swirl = noise(x * 0.62, z * 0.22);
    let layer = (2.4 * x + 0.6 * z + 4.2 * swirl).sin();
    let flecks = noise(x * 3.6, z * 0.81);
    Vec3::new(28., 126., 126.)
        + Vec3::new(18., 48., 16.) * swirl
        + Vec3::new(19., 32., 35.) * layer
        + 15. * flecks
}

// Three long and three short shell spears, each with a separate pearl drop.
fn chinese(u: f32, z: f32) -> [u8; 4] {
    let radius = 11.04 + 3.86 * z / 589.;
    let angle = TAU * (u - u.round());
    let shell_x = radius * (angle.sin() - 0.65 * angle.cos());
    let x = fold(u * 6.) * TAU * radius / 6.;
    let main = fold(u * 3.) < 0.25;
    let mut color = Vec3::new(21., 18., 18.) + 8. * wood(u, z, radius);
    let pearl = IVORY + Vec3::new(-10., 2., 17.) * noise(x * 0.68, z * 0.16);
    if z < 208. {
        let (tip, half) = if main { (16., 4.95) } else { (68., 3.85) };
        let d = half * ((z - tip) / (142. - tip)).min((166. - z) / 24.) - x;
        if d > -0.2 {
            color = color
                .lerp(GOLD, edge(d))
                .lerp(DARK, edge(d - 0.42))
                .lerp(pearl, edge(d - 0.93))
                .lerp(DARK, edge(d - 1.77))
                .lerp(shell(shell_x, z), edge(d - 2.16));
        }
        let key = diamond(x, z - 181., 2.9, 10.4);
        color = color
            .lerp(GOLD, edge(key))
            .lerp(DARK, edge(key - 0.5))
            .lerp(
                if main { pearl } else { shell(shell_x, z) },
                edge(key - 1.0),
            );
        color = ring(color, u, z.min(208. - z) - 7., GOLD, pearl);
    } else if z >= 511. {
        let d = diamond(x, z - 546., 5.6, 22.);
        color = color
            .lerp(GOLD, edge(d))
            .lerp(DARK, edge(d - 0.56))
            .lerp(pearl, edge(d - 1.2))
            .lerp(DARK, edge(d - 2.27))
            .lerp(shell(shell_x, z), edge(d - 2.76));
        color = ring(color, u, (z - 511.).min(581. - z) - 6., GOLD, pearl);
    }
    rgba(color)
}

// Staggered rows of rounded pebbles on the pressed hide.
fn hide(u: f32, z: f32) -> [u8; 4] {
    let (s, c) = (TAU * u).sin_cos();
    let x = u * 42. + 0.36 * noise(19. * s + 5. * c, z * 0.78);
    let y = z * 0.39 + 0.26 * noise(17. * c - 8. * s, z * 0.72);
    let d = |offset| fold(x + offset).powi(2) + fold(y + offset).powi(2);
    let cell = (1. - 6. * d(0.).min(d(0.5))).clamp(0., 1.);
    let grain = noise(61. * c + 12. * s, z * 1.32);
    rgba(Vec3::new(19., 18., 19.) + 15. * cell + 4. * grain)
}

// Small eyes interrupt the curl of the maple. Jitter their positions within
// periodic cells, keeping each eye clear of all four cell boundaries.
fn birds_eye(u: f32, z: f32, radius: f32) -> Vec3 {
    let x = u * 8.;
    let y = z / 24.;
    let i = (x.floor() as i32).rem_euclid(8);
    let j = y.floor() as i32;
    let seed = hash(i, j);
    let dx = (x - x.floor() - 0.5 - 0.21 * seed) * 8.;
    let dz = (y - y.floor() - 0.5 - 0.28 * hash(i, j + 17)) * 12.;
    let r = (dx * dx + dz * dz).sqrt() * (1. + 0.36 * seed);
    let eye = (1. - r).max(0.) - 0.48 * (1. - (r - 1.23).abs() * 2.5).max(0.);
    let curl = (0.52 * z + 1.8 * (TAU * u).sin() + 2.5 * noise(radius, z / 12.)).sin();
    let figure = 24. * wood(u, z, radius) + 10. * curl - 72. * eye;
    Vec3::new(212., 152., 86.) + Vec3::new(0.82, 0.98, 0.68) * figure
}

fn notched_diamond(x: f32, dz: f32) -> f32 {
    let notch = (1. - (dz.abs() - 4.4).abs() * 0.42).max(0.);
    diamond(x, dz, 4.1, 16.) - 1.18 * notch
}

fn american(u: f32, z: f32) -> [u8; 4] {
    let r = 10.8 + z * (15.22 - 10.8) / 648.;
    let x = fold(u * 4.) * TAU * r / 4.;
    let ebony = DARK + 7. * wood(u, z, r);
    let mut color = ebony;
    if (14.0..240.0).contains(&z) {
        // Four long ebony points with black, blue, maple and red veneers.
        let d = (z - 23.) * 0.043 - x;
        color = birds_eye(u, z, r)
            .lerp(DARK, edge(d))
            .lerp(Vec3::new(43., 82., 118.), edge(d - 0.52))
            .lerp(IVORY, edge(d - 1.10))
            .lerp(Vec3::new(166., 63., 28.), edge(d - 1.67))
            .lerp(ebony, edge(d - 2.34));
        let dz = z - 185.;
        let pip = 1.05 - x.hypot(dz.abs() - 24.);
        color = color
            .lerp(IVORY, edge(notched_diamond(x, dz).max(pip)))
            .lerp(ebony, edge(diamond(x, dz, 1.26, 5.6)));
    } else if (566.0..636.0).contains(&z) {
        let dz = z - 601.;
        let window = (5.75 - x)
            .min(0.32 * (27. - dz.abs()))
            .min(0.60 * (30. - x - dz.abs()));
        color = color
            .lerp(IVORY, edge(window))
            .lerp(ebony, edge(window - 0.66))
            .lerp(birds_eye(u, z, r), edge(window - 1.23))
            .lerp(ebony, edge(diamond(x, dz, 2.85, 14.)));
        let between = fold(u * 4. + 0.5) * TAU * r / 4.;
        let pip = 1.15 - between.hypot(dz.abs() - 23.);
        color = color
            .lerp(IVORY, edge(notched_diamond(between, dz).max(pip)))
            .lerp(ebony, edge(diamond(between, dz, 1.26, 5.6)));
    } else {
        let end = if z < 254. {
            z.min(254. - z)
        } else {
            (z - 554.).min(648. - z)
        };
        color = ring(color, u, end - 6., SILVER, IVORY);
    }
    rgba(color)
}

// A single helical thread, with flecks carried along the windings.
fn linen(u: f32, z: f32) -> [u8; 4] {
    let turn = z * 1.15 + u;
    let thread = 1. - 2. * fold(turn);
    let along = turn.round() - u;
    let speck = noise(64. * along, along * 0.7);
    let white = (speck - 0.27).max(0.) * (0.38 + thread);
    rgba(Vec3::new(21., 22., 23.) + 16. * thread + Vec3::new(110., 107., 98.) * white)
}

fn carbon(u: f32, z: f32) -> [u8; 4] {
    // Two over, two under. Keep the bundles low-contrast under the existing
    // graphite normal map so the insert remains legible at grazing angles.
    let a = u * 32. + z * 0.36;
    let b = u * 32. - z * 0.36;
    let over = (a.floor() + b.floor()).rem_euclid(4.) < 2.;
    let weave = if over {
        11. - 22. * fold(a)
    } else {
        5. - 22. * fold(b)
    };
    let graphite = Vec3::new(35., 39., 43.) + weave;
    let titanium = Vec3::new(121., 132., 138.) + weave;
    let x = fold(u * 4.) * 20.;
    let mut color = graphite;
    if z < 247. {
        // Split forward chevrons. The leading edge tapers into the weave.
        let blade = ((z - 15.) * 0.068 - x).min((233. - z) * 0.16).min(8.25 - x);
        let tail = x - (z - 53.) * 0.045;
        let copper = COPPER + Vec3::new(18., 24., 15.) * (1. - x / 6.);
        let line = blade.min(tail);
        color = color
            .lerp(copper, edge(line))
            .lerp(graphite, edge(line - 0.56))
            .lerp(titanium, edge(line - 1.22));
        let stripe = (0.69 - (x - (z - 98.) * 0.042).abs()).min((228. - z) * 0.13);
        color = color.lerp(copper, edge(stripe.min(x - 0.35)));
        for offset in [0., 8., 16.] {
            let tick = x
                .min(3.3 - x)
                .min(0.28 * (1.9 - (z - offset - 201. - x * 4.).abs()));
            color = color.lerp(titanium, edge(tick));
        }
    } else if z > 616. {
        let dz = z - 656.;
        let mark = (3.3 - (dz + 8. - x * 2.).abs()).min(6.8 - x);
        let second = (2.0 - (dz - 4. - x * 2.).abs()).min(5.3 - x);
        color = color
            .lerp(COPPER, edge(mark))
            .lerp(titanium, edge(second))
            .lerp(titanium, band(dz.abs() - 30., 0.75))
            .lerp(COPPER, band(dz.abs() - 34., 1.32));
    }
    rgba(color)
}

fn rubber(u: f32, z: f32) -> [u8; 4] {
    // Hexagonal pads separated by four narrow longitudinal channels.
    let hex = |off| {
        let x = fold(u * 20. + off);
        let y = fold(z * 0.135 + off);
        x.max(0.5 * x + 1.5 * y)
    };
    let pad = ((0.48 - hex(0.).min(hex(0.5))) * 9.).clamp(0., 1.);
    let channel = fold(u * 4. + 0.5) * 22.;
    let rubber = Vec3::new(18., 20., 22.) + 17. * pad;
    rgba(
        rubber
            .lerp(Vec3::splat(13.), edge(1.15 - channel))
            .lerp(Vec3::new(96., 57., 39.), edge(0.18 - (channel - 1.4).abs())),
    )
}

fn jump(u: f32, z: f32) -> [u8; 4] {
    let x = fold(u * 4.) * 19.;
    let grain = wood(u, z, 12.);
    let flame = (z * 0.82 + 0.75 * x + noise(x * 0.45, z / 12.) * 2.).sin();
    let maple =
        Vec3::new(231., 173., 91.) + Vec3::new(0.80, 1., 0.68) * (25. * grain + 23. * flame);
    let redwood = Vec3::new(72., 24., 22.) + Vec3::new(30., 13., 7.) * grain;
    let ebony = DARK + 7. * grain;
    let mut color = redwood;
    if z < 136. {
        // Short forked points in flame maple, with the redwood visible
        // between the two flights of each dart.
        let d = ((z - 14.) * 0.083 - x).min((121. - z) * 0.28).min(7.45 - x);
        let notch = x - 0.105 * (z - 56.);
        color = color
            .lerp(ebony, edge(d))
            .lerp(GOLD, edge(d - 0.51))
            .lerp(ebony, edge(d - 1.03))
            .lerp(maple, edge((d - 1.62).min(notch)))
            .lerp(GOLD, edge((0.32 - (notch + 0.96).abs()).min(d - 1.62)));
        let tip = diamond(x, z - 103., 2.05, 11.);
        color = color.lerp(IVORY, edge(tip));
        if !(10.0..124.0).contains(&z) {
            color = jump_rings(z.min(136. - z) - 5.);
        }
    } else if z > 286. {
        let dz = z - 308.;
        let key = diamond(x, dz, 4.15, 10.6);
        color = color
            .lerp(GOLD, edge(key))
            .lerp(ebony, edge(key - 0.5))
            .lerp(maple, edge(key - 1.1))
            .lerp(ebony, band(dz.abs() - 16., 3.6))
            .lerp(GOLD, band(dz.abs() - 14.5, 0.51))
            .lerp(GOLD, band(dz.abs() - 17.5, 0.88));
    }
    rgba(color)
}

fn knurl(u: f32, z: f32) -> [u8; 4] {
    let groove = fold(u * 32. + z * 0.36).min(fold(u * 32. - z * 0.36));
    let raised = ((groove - 0.04) * 5.).clamp(0., 1.);
    rgba(Vec3::new(24., 20., 18.) + 18. * raised)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forearms_have_their_own_points_on_each_face() {
        for i in 0..6 {
            let face = i as f32 / 6.;
            let [red, green, blue, _] = chinese(face, 140.);
            assert!(green > red && blue > red, "shell on face {i}");
            // Only the three long points reach the front of the forearm.
            assert_eq!(chinese(face, 55.)[0] > 180, i % 2 == 0);
        }
        for i in 0..4 {
            let face = i as f32 / 4.;
            assert!(american(face, 150.)[0] < 40);
            assert!(american(face + 0.125, 150.)[0] > 140);
            let [r, g, b, _] = carbon(face, 20.);
            assert!(r > 180 && g > b && g < 160);
            assert!(jump(face, 45.)[0] > 160);
            assert!(jump(face + 0.125, 45.)[0] < 120);
        }
    }

    #[test]
    fn grips_keep_detail_below_the_brightness_of_the_inlays() {
        for kind in [
            CueKind::Chinese,
            CueKind::American,
            CueKind::Break,
            CueKind::Jump,
        ] {
            let grip = pattern(kind, Finish::Grip);
            let mut min = u8::MAX;
            let mut max = 0;
            let mut total = 0_u32;
            for i in 0..64 {
                for j in 0..64 {
                    let value = (grip.color)((i as f32 + 0.5) / 64., j as f32 * 0.61)[0];
                    min = min.min(value);
                    max = max.max(value);
                    total += u32::from(value);
                }
            }
            assert!(max - min > 10 && total / 4096 < 50, "{kind:?}");
        }
    }
}
