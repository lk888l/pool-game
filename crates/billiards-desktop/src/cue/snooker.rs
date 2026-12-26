//! One-piece snooker cue. Grain and veneer dimensions are in millimetres.
use super::styles::{noise, rgba};
use bevy::prelude::*;
use std::f32::consts::{FRAC_1_SQRT_2, TAU};

pub(super) const WIDTH: usize = 512;
pub(super) const FERRULE_END: f32 = 0.013;
pub(super) const BUTT_START: f32 = 0.930;
pub(super) const BUTT_END: f32 = 1.459;
const ASH_LENGTH_MM: f32 = (BUTT_START - FERRULE_END) * 1000.;
const BUTT_LENGTH_MM: f32 = (BUTT_END - BUTT_START) * 1000.;

// Start at the sRGB tint of the plain ebony finish.
const BLACKWOOD: Vec3 = Vec3::new(26., 19., 16.);
const MAPLE: Vec3 = Vec3::new(241., 214., 162.);
const GOLD_VENEER: Vec3 = Vec3::new(209., 162., 84.);
const PADOUK: Vec3 = Vec3::new(158., 56., 28.);
const BRASS_INLAY: Vec3 = Vec3::new(218., 176., 104.);
const IVORY_INLAY: Vec3 = Vec3::new(236., 227., 202.);

pub(super) fn color(u: f32, z: f32) -> [u8; 4] {
    if z < ASH_LENGTH_MM {
        ash_color(u, z)
    } else {
        butt_color(u, z - ASH_LENGTH_MM)
    }
}

// Each of four planed faces cuts a shallow arc in the round cue. Filter the
// thin veneers over the radial depth covered by one texel, even at a tangent.
fn splice(s: f32, c: f32, radius: f32) -> (f32, f32) {
    let inset = radius * (1. - s.abs().max(c.abs()));
    let filter = radius * s.abs().min(c.abs()) * TAU / WIDTH as f32 + 0.015;
    (inset, filter)
}

// Measure both sides of the splice from the same origin in the ebony.
fn ebony(fibre: f32, z: f32) -> Vec3 {
    let band = noise(fibre * 1.45, z / 82.);
    let fine = noise(fibre * 4.2, z / 24.);
    let warm_streak = (band - 0.12).max(0.).powf(1.6) * Vec3::new(22., 12., 7.);
    BLACKWOOD + Vec3::new(9.5, 7.5, 6.2) * band + Vec3::new(4.2, 3.6, 3.2) * fine + warm_streak
}

/// Local +X (u = 0) faces the player. The taper exposes successive earlywood
/// chevron bands here, with their two wings becoming longitudinal stripes on the sides.
pub(super) fn ash_color(u: f32, z: f32) -> [u8; 4] {
    let angle = TAU * (u - u.round());
    let radius = 4.83 + (11.21 - 4.83) * (z / ASH_LENGTH_MM);
    let roll = 0.024 * (z * 0.014 + 1.5).sin() + 0.011 * (z * 0.033).sin();
    let (s, c) = (angle + roll).sin_cos();
    let x = radius * s;
    let depth = radius * c;
    let fibre = x + 0.13 * depth + 0.095 * noise(x * 0.55, z / 43.);
    let streak = noise(fibre * 2.9, z / 34.);
    let pores = noise(fibre * 6.1, z / 5.);
    let ray_fleck = (noise(fibre * 8.5, z / 11.) - 0.42).max(0.);
    let grain = 11. * noise(fibre * 0.74, z / 84.)
        + 15. * streak
        + 8. * pores
        + 52. * (pores - 0.34).max(0.).powi(2);

    // Vary the pitch, curvature and width separately. The dark pore chevron has
    // a crisp leading crest and a silky warm honey band trailing toward the butt.
    let bow = (x * x + 0.016).sqrt() - 0.126;
    let layer = depth + 0.0135 * z - bow * (0.24 + 0.042 * (z * 0.017).sin())
        + 0.145 * noise(x / 3., z / 64.)
        + 0.022 * streak;
    const PITCH: f32 = 2.08;
    let ring = (layer - 5.62) / PITCH;
    let growth = ring + 0.064 * (ring * 2.37).sin() + 0.056 * (ring * 1.18 + 0.7).sin();
    let phase = growth - growth.round();
    let width = 0.066 + 0.010 * (ring * 3.7).sin() + 0.008 * streak;
    // Broaden sub-texel side wings while preserving integrated darkness.
    let footprint = (s.abs() + 0.24) * radius * TAU / (WIDTH as f32 * PITCH);
    let filtered = (width * width + 0.50 * footprint * footprint).sqrt();
    let early = (1. - (phase / filtered).powi(2)).max(0.).powi(2) * width / filtered;
    let late = (1. - (phase - 0.055).abs() / 0.18).max(0.);
    let dark = early * (112. + 22. * pores) + late * (36. + 7. * streak);

    // Subtle hand-rubbed linseed-oil warmth progressing toward the splice.
    let patina = ((z - 260.) / 620.).clamp(0., 1.);
    let base_ash = Vec3::new(233., 199., 146.) - Vec3::new(3., 5.5, 9.5) * patina;
    let sheen = Vec3::new(8.5, 6.5, 3.0) * ray_fleck;
    let ash = base_ash + sheen - grain * (1. - 0.54 * early) - Vec3::new(1.00, 0.96, 0.74) * dark;

    const SPLICE_START: f32 = 720.;
    if z < SPLICE_START - 1. {
        return rgba(ash);
    }

    // Classic bespoke four-point hand splice with multi-ply English veneers.
    let (s, c) = angle.sin_cos();
    let (inset, filter) = splice(s, c, radius);
    let cut = (z - SPLICE_START) * 0.025 - inset;
    let edge = |offset: f32| ((cut - offset) / filter + 0.5).clamp(0., 1.);
    let ebony = ebony(radius * (s + 0.37 * c), z - ASH_LENGTH_MM);
    rgba(
        ash.lerp(BLACKWOOD, edge(0.00))
            .lerp(MAPLE - grain * 0.42, edge(0.22))
            .lerp(GOLD_VENEER - grain * 0.35, edge(0.50))
            .lerp(PADOUK - grain * 0.48, edge(0.76))
            .lerp(ebony, edge(1.16)),
    )
}

/// Four rosewood points alternate with four shorter burl points.
fn butt_color(u: f32, z: f32) -> [u8; 4] {
    let angle = TAU * (u - u.round());
    let (s, c) = angle.sin_cos();
    let radius = 11.21 + (14.7 - 11.21) * z / BUTT_LENGTH_MM;
    let x = radius * (s + 0.37 * c);
    let ebony_col = ebony(x, z);
    let mut color = ebony_col;

    // The veneers follow each cut, independent of the run of the grain.
    let (inset_main, filter_main) = splice(s, c, radius);
    let cut1 = (z - 26.) * 0.018 - inset_main;
    let back1 = (z - 176.) * 0.038 - inset_main;
    const RETURN1: f32 = 0.50;
    if cut1 > -filter_main && back1 < filter_main + RETURN1 {
        let edge = |d: f32| (d / filter_main + 0.5).clamp(0., 1.);
        let across = radius * s * c + 2.1 * c;
        let flow = across + 1.8 * noise(across / 3.8, z / 16.) + 0.55 * noise(across / 1.9, z / 6.);
        let figure = 56. * noise(flow * 1.32, z / 38.)
            + 30. * noise(flow * 3.2, z / 13.)
            + 14. * noise(x * 5., z / 4.2);
        let rosewood = Vec3::new(137., 58., 33.) + Vec3::new(1.0, 0.64, 0.32) * figure;
        let maple = MAPLE + figure * 0.18;
        let gold = GOLD_VENEER + figure * 0.22;
        color = color
            .lerp(maple, edge(cut1))
            .lerp(BLACKWOOD, edge(cut1 - 0.22))
            .lerp(gold, edge(cut1 - 0.40))
            .lerp(PADOUK + figure * 0.45, edge(cut1 - 0.62))
            .lerp(rosewood, edge(cut1 - 0.90))
            .lerp(BLACKWOOD, edge(back1))
            .lerp(gold, edge(back1 - 0.16))
            .lerp(maple, edge(back1 - 0.32))
            .lerp(ebony_col, edge(back1 - RETURN1));
    }

    // Rotate the second set 45°. Its return closes before the veneers
    // can wrap back onto the main faces and leave a stripe on the grip.
    let s_diag = (s - c) * FRAC_1_SQRT_2;
    let c_diag = (s + c) * FRAC_1_SQRT_2;
    let (inset_diag, filter_diag) = splice(s_diag, c_diag, radius);
    let cut2 = (z - 155.) * 0.016 - inset_diag;
    let back2 = (z - 294.) * 0.048 - inset_diag;
    const RETURN2: f32 = 0.46;
    if cut2 + 0.14 > -filter_diag && back2 < filter_diag + RETURN2 {
        let edge = |d: f32| (d / filter_diag + 0.5).clamp(0., 1.);
        let bx = radius * s_diag * 1.15;
        let swirl = 1.6 * noise(bx / 2.6, z / 14.) + 0.7 * noise(bx / 1.1, z / 5.5);
        let burl_eye = (1. - (noise(bx * 0.85 + swirl, z / 9.5 + swirl) * 2.4).abs()).max(0.);
        let burl_fig = 42. * noise(bx * 1.7 + swirl, z / 24.) + 26. * noise(bx * 4.2, z / 8.5)
            - 38. * burl_eye.powi(2);
        let amboyna = Vec3::new(189., 127., 57.) + Vec3::new(0.83, 0.66, 0.37) * burl_fig;
        let maple = MAPLE + burl_fig * 0.15;
        let inlay = BLACKWOOD
            .lerp(maple, edge(cut2))
            .lerp(BLACKWOOD, edge(cut2 - 0.22))
            .lerp(PADOUK + burl_fig * 0.35, edge(cut2 - 0.42))
            .lerp(amboyna, edge(cut2 - 0.68))
            .lerp(BLACKWOOD, edge(back2))
            .lerp(maple, edge(back2 - 0.18))
            .lerp(ebony_col, edge(back2 - RETURN2));
        color = color.lerp(inlay, edge(cut2 + 0.14));
    }

    // Chamfered nameplate on the player-facing heel (u = 0).
    if (434.0..=490.0).contains(&z) {
        let arc_x = angle * radius;
        let dz = z - 462.0;
        let ax = arc_x.abs();
        let az = dz.abs();
        let aa = 0.35;
        // Chamfered rectangular plaque: 7.4 mm wide x 46 mm long.
        let rect = (ax - 3.7).max(az - 23.0);
        let bevel = (ax + az) * FRAC_1_SQRT_2 - 18.2;
        let d_outer = rect.max(bevel);
        if d_outer < aa {
            let mask = |d: f32| (0.5 - d / aa).clamp(0., 1.);
            let plaque_ebony = BLACKWOOD * 0.82 + Vec3::splat(3. * noise(arc_x * 3., z / 12.));
            color = color
                .lerp(BRASS_INLAY, mask(d_outer))
                .lerp(plaque_ebony, mask(d_outer + 0.48))
                .lerp(IVORY_INLAY, mask(d_outer + 0.82))
                .lerp(plaque_ebony, mask(d_outer + 1.24));
            // Subtle centered golden diamond-and-bar hallmark inside the plaque.
            let diamond = (ax * 1.15 + az * 0.36) - 1.95;
            let mid_bar = (ax - 0.22).max(az - 14.5);
            let pip = (ax - 0.72).max((az - 16.5).abs() - 0.72);
            let emblem = diamond.min(mid_bar).min(pip);
            color = color.lerp(BRASS_INLAY, mask(emblem));
        }
    }

    // Flank the brass heel band (514..517.5 mm) with maple and gold.
    let ring_aa = 0.35;
    let ring = |center: f32, half: f32| (0.5 - ((z - center).abs() - half) / ring_aa).clamp(0., 1.);
    color = color
        .lerp(MAPLE, ring(512.0, 0.55))
        .lerp(GOLD_VENEER, ring(513.2, 0.40))
        .lerp(GOLD_VENEER, ring(518.3, 0.40))
        .lerp(MAPLE, ring(519.5, 0.55));

    rgba(color)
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
        for z in 0..=BUTT_LENGTH_MM as i32 {
            assert_eq!(butt_color(0., z as f32), butt_color(1., z as f32));
        }
    }

    #[test]
    fn primary_and_secondary_splices_interlock_cleanly_into_ebony_heel() {
        // Four primary rosewood splices on the main faces.
        for i in 0..4 {
            let face = i as f32 / 4.;
            let [red, green, _, _] = butt_color(face, 140.);
            assert!(red > green + 35, "primary rosewood missing on face {face}");
            for z in 315..424 {
                assert!(butt_color(face, z as f32)[0] < 55, "stray veneer at {z} mm");
            }
        }
        // The rosewood return must finish before the burl opens into ebony.
        for i in 0..4 {
            let diag = i as f32 / 4. + 0.125;
            let [red, green, blue, _] = butt_color(diag, 275.);
            assert!(
                red > 140 && green > 85 && red > blue + 55,
                "secondary burl missing on diagonal {diag}: [{red}, {green}, {blue}]"
            );
            for z in 305..424 {
                assert!(
                    butt_color(diag, z as f32)[0] < 55,
                    "exposed splice at {z} mm"
                );
            }
        }
        // Clean dark ebony field above the nameplate on the non-badge sides.
        for i in 0..WIDTH {
            assert!(butt_color(i as f32 / WIDTH as f32, 422.)[0] < 55);
        }
    }
}
