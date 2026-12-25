//! Snooker cue albedo. Distances along each piece of wood are in millimetres.
use bevy::prelude::*;
use std::f32::consts::TAU;

pub(super) const WIDTH: usize = 256;
pub(super) const ASH_LENGTH_MM: f32 = 917.;
pub(super) const BUTT_START: f32 = 0.930;
pub(super) const BUTT_END: f32 = 1.459;
pub(super) const BUTT_LENGTH: f32 = BUTT_END - BUTT_START;

// Start at the sRGB tint of the plain ebony finish.
const BLACKWOOD: Vec3 = Vec3::new(26., 19., 16.);
const MAPLE: Vec3 = Vec3::new(237., 206., 151.);
const PADOUK: Vec3 = Vec3::new(151., 61., 29.);

fn rgba(rgb: Vec3) -> [u8; 4] {
    [rgb.x as u8, rgb.y as u8, rgb.z as u8, 255]
}

// Elongate the same smooth, deterministic noise along the fibres at several
// scales. All inputs are positions in the wood, so the U seam stays closed.
fn noise(x: f32, z: f32) -> f32 {
    let sample = |i: i32, j: i32| {
        let h = (i as u32).wrapping_mul(0x8da6_b343) ^ (j as u32).wrapping_mul(0xd816_3841);
        let h = (h ^ (h >> 16)).wrapping_mul(0x7feb_352d);
        (h ^ (h >> 15)) as i32 as f32 / i32::MAX as f32
    };
    let i = x.floor() as i32;
    let j = z.floor() as i32;
    let smooth = |t: f32| t * t * (3. - 2. * t);
    let tx = smooth(x - i as f32);
    let tz = smooth(z - j as f32);
    let row = |j| sample(i, j).lerp(sample(i + 1, j), tx);
    row(j).lerp(row(j + 1), tz)
}

// Each of four planed faces cuts a shallow arc in the round cue. Filter the
// thin veneers over the radial depth covered by one texel, even at a tangent.
fn splice(s: f32, c: f32, radius: f32) -> (f32, f32) {
    let inset = radius * (1. - s.abs().max(c.abs()));
    let filter = radius * s.abs().min(c.abs()) * TAU / WIDTH as f32 + 0.015;
    (inset, filter)
}

// Use the butt's origin on both meshes to carry the dark grain across the join.
fn ebony(fibre: f32, z: f32) -> Vec3 {
    BLACKWOOD + noise(fibre * 1.6, z / 72.) * 8. + noise(fibre * 4., z / 22.) * 4.
}

/// Local +X (u = 0) faces the player. The taper exposes successive earlywood
/// bands here, with their two wings becoming longitudinal stripes on the sides.
pub(super) fn ash_color(u: f32, z: f32) -> [u8; 4] {
    let angle = TAU * (u - u.round());
    let radius = 4.83 + (11.21 - 4.83) * (z / ASH_LENGTH_MM);
    let roll = 0.026 * (z * 0.014 + 1.5).sin() + 0.012 * (z * 0.033).sin();
    let (s, c) = (angle + roll).sin_cos();
    let x = radius * s;
    let depth = radius * c;
    let fibre = x + 0.13 * depth + 0.095 * noise(x * 0.55, z / 43.);
    let streak = noise(fibre * 2.9, z / 34.);
    let pores = noise(fibre * 6.1, z / 5.);
    let grain = 11. * noise(fibre * 0.74, z / 84.)
        + 13. * streak
        + 7. * pores
        + 52. * (pores - 0.33).max(0.).powi(2);

    // Vary the pitch, curvature and width separately. The dark pore line has
    // a sharp leading edge and a softer, honey-coloured band on the butt side.
    let bow = (x * x + 0.016).sqrt() - 0.126;
    let layer = depth + 0.0135 * z - bow * (0.24 + 0.043 * (z * 0.017).sin())
        + 0.15 * noise(x / 3., z / 64.)
        + 0.024 * streak;
    const PITCH: f32 = 2.08;
    let ring = (layer - 5.62) / PITCH;
    let growth = ring + 0.065 * (ring * 2.37).sin() + 0.057 * (ring * 1.18 + 0.7).sin();
    let phase = growth - growth.round();
    let width = 0.067 + 0.010 * (ring * 3.7).sin() + 0.008 * streak;
    // A pore line can be finer than a texel at the sides. Broaden its profile
    // there while keeping its integrated darkness, so the wings stay continuous.
    let footprint = (s.abs() + 0.24) * radius * TAU / (WIDTH as f32 * PITCH);
    let filtered = (width * width + 0.50 * footprint * footprint).sqrt();
    let early = (1. - (phase / filtered).powi(2)).max(0.).powi(2) * width / filtered;
    let late = (1. - (phase - 0.052).abs() / 0.16).max(0.);
    let dark = early * (114. + 23. * pores) + late * (38. + 7. * streak);
    let ash =
        Vec3::new(227., 193., 142.) - grain * (1. - 0.55 * early) - Vec3::new(1., 1., 0.75) * dark;
    const SPLICE_START: f32 = 725.;
    if z < SPLICE_START - 1. {
        return rgba(ash);
    }

    // The veneer lines follow the cut, independently of the run of the ash.
    let (s, c) = angle.sin_cos();
    let (inset, filter) = splice(s, c, radius);
    let cut = (z - SPLICE_START) * 0.025 - inset;
    let edge = |offset: f32| ((cut - offset) / filter + 0.5).clamp(0., 1.);
    let ebony = ebony(radius * (s + 0.37 * c), z - ASH_LENGTH_MM);
    rgba(
        ash.lerp(ebony, edge(0.))
            .lerp(MAPLE - grain * 0.5, edge(0.40))
            .lerp(PADOUK - grain * 0.55, edge(0.63))
            .lerp(ebony, edge(1.07)),
    )
}

/// Four rosewood splices run through the brass joint. A second set of ebony
/// cuts opens into the grip, leaving an uninterrupted dark field at the heel.
pub(super) fn butt_color(u: f32, z: f32) -> [u8; 4] {
    let (s, c) = (TAU * (u - u.round())).sin_cos();
    let radius = 11.21 + (14.7 - 11.21) * z / (1000. * BUTT_LENGTH);
    let (inset, filter) = splice(s, c, radius);
    let x = radius * (s + 0.37 * c);
    let ebony = ebony(x, z);
    let cut = (z - 38.) * 0.017 - inset;
    let back = (z - 224.) * 0.029 - inset;
    let edge = |d: f32| (d / filter + 0.5).clamp(0., 1.);
    const RETURN_VENEER: f32 = 0.42;
    if cut < -filter || back > filter + RETURN_VENEER {
        return rgba(ebony);
    }

    let across = radius * s * c + 2.1 * c;
    let flow = across + 1.7 * noise(across / 4., z / 17.) + 0.53 * noise(across / 2., z / 6.);
    let figure = 54. * noise(flow * 1.26, z / 42.)
        + 29. * noise(flow * 3.1, z / 14.)
        + 14. * noise(x * 5., z / 4.);
    let rosewood = Vec3::new(144., 67., 37.) + Vec3::new(1., 0.72, 0.37) * figure;
    let maple = MAPLE + figure * 0.22;
    rgba(
        ebony
            .lerp(maple, edge(cut))
            .lerp(BLACKWOOD, edge(cut - 0.24))
            .lerp(PADOUK + figure * 0.5, edge(cut - 0.51))
            .lerp(rosewood, edge(cut - 0.79))
            .lerp(BLACKWOOD, edge(back))
            .lerp(maple, edge(back - 0.19))
            .lerp(ebony, edge(back - RETURN_VENEER)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wood_wraps_around_the_cue_and_matches_at_the_join() {
        for i in 0..=WIDTH {
            let u = i as f32 / WIDTH as f32;
            assert_eq!(ash_color(u, ASH_LENGTH_MM), butt_color(u, 0.));
        }
        for z in 720..=ASH_LENGTH_MM as i32 {
            assert_eq!(ash_color(0., z as f32), ash_color(1., z as f32));
        }
        for z in 0..=(BUTT_LENGTH * 1000.) as i32 {
            assert_eq!(butt_color(0., z as f32), butt_color(1., z as f32));
        }
    }

    #[test]
    fn four_rosewood_faces_flank_the_brass_and_return_to_ebony() {
        for i in 0..4 {
            let face = i as f32 / 4.;
            for z in [152., 166.] {
                let [red, green, _, _] = butt_color(face, z);
                assert!(red > green + 35);
                assert!(butt_color(face + 0.125, z)[0] < 45);
            }
        }
        for i in 0..WIDTH {
            assert!(butt_color(i as f32 / WIDTH as f32, 410.)[0] < 45);
        }
    }
}
