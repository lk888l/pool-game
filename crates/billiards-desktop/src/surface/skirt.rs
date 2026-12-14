//! Pressed leather flaps. The seam, stamp and scallops follow the length of
//! the actual cut rather than a projection onto the front of the cabinet.
use std::f32::consts::{PI, TAU};

use bevy::prelude::*;
use billiards_sim::pocket::PocketPath;

use super::{Surface, rail_height};
use crate::mesh::SurfaceMesh;

struct Section {
    p: Vec3,
    out: Vec3,
    dip: f32,
    wave: f32,
    s: f32,
}

impl Surface {
    /// Keep the crown mesh economical. Subdivide the skirt independently
    /// for the shallow scallops that sit over the top row of knots.
    pub(super) fn skirt(
        &mut self,
        path: &PocketPath,
        bed: f32,
        shoulder: &[Vec3],
    ) -> (Vec<Vec3>, Vec<Vec3>) {
        let center = path.center + Vec3::Y * bed;
        let length: f32 = shoulder.windows(2).map(|ab| ab[0].distance(ab[1])).sum();
        let lobes = (length / 0.014).round().max(1.);
        let mut sections = Vec::new();
        let mut s = 0.;
        for (i, &[a, b]) in shoulder.array_windows().enumerate() {
            let width = a.distance(b);
            let count = (width / 0.00165).ceil().max(1.) as usize;
            for j in usize::from(i > 0)..=count {
                let u = j as f32 / count as f32;
                let p = a.lerp(b, u);
                let out = (p - center).with_y(0.).normalize();
                let at = s + width * u;
                let phase = TAU * lobes * (at / length - 0.5);
                sections.push(Section {
                    p,
                    out,
                    dip: out.dot(path.outward).max(0.).powi(3) * 0.005,
                    wave: 0.00145 * (phase.cos() - 0.16 * (2. * phase).cos()),
                    s: at,
                });
            }
            s += width;
        }
        let crown = bed + rail_height(path.ball_radius);
        let row = |offset: f32, drop: f32, dip: f32, wave: f32| -> Vec<Vec3> {
            sections
                .iter()
                .map(|q| (q.p + q.out * offset).with_y(crown - drop - q.dip * dip - q.wave * wave))
                .collect()
        };
        let rim: Vec<_> = sections.iter().map(|q| q.p).collect();
        let roll = row(0.0031, 0.011, 0.10, 0.);
        let full = row(0.0038, 0.019, 0.15, 0.);
        let fold = row(0.0028, 0.025, 0.25, 0.);
        let groove = row(0.0004, 0.027, 0.25, 0.);
        let tuck = row(0.0003, 0.031, 0.25, 0.);
        let waist = row(0.0012, 0.0325, 0.34, 0.);
        let upper = row(0.0003, 0.042, 0.50, 0.);
        let lower = row(0.0070, 0.084, 0.90, 0.);
        let hem = row(0.0105, 0.094, 1., 0.75);
        let turn = row(0.0101, 0.096, 1., 1.);
        let bottom = row(0.0068, 0.097, 1., 1.);
        self.hide.wrap(
            &[
                &rim, &roll, &full, &fold, &groove, &tuck, &waist, &upper, &lower, &hem, &turn,
                &bottom,
            ],
            |a, b| ((a + b) * 0.5 - center).with_y(0.),
        );

        // A flat, segmented linen welt is pressed into the narrow groove.
        // Bury the last fraction of each section back into the leather.
        let at = |distance: f32, band: &[Vec3]| {
            let i = sections
                .partition_point(|q| q.s <= distance)
                .saturating_sub(1)
                .min(sections.len() - 2);
            let t =
                ((distance - sections[i].s) / (sections[i + 1].s - sections[i].s)).clamp(0., 1.);
            band[i].lerp(band[i + 1], t)
        };
        let pieces = (length / 0.023).round().max(1.) as usize;
        let width = length / pieces as f32;
        for i in 0..pieces {
            let band = |offset: f32, height: f32| {
                (0..=12)
                    .map(|j| {
                        let u = (j as f32 + 0.15) / 12.30;
                        let s = (i as f32 + u) * width;
                        let p = at(s, &groove);
                        let end = if j == 0 || j == 12 { -0.00065 } else { offset };
                        (p + (p - center).with_y(0.).normalize() * end).with_y(p.y + height)
                    })
                    .collect::<Vec<_>>()
            };
            self.stitches.wrap(
                &[
                    &band(0., -0.00025),
                    &band(0.00125, -0.00065),
                    &band(0.0012, -0.0034),
                    &band(0., -0.00375),
                ],
                |a, b| ((a + b) * 0.5 - center).with_y(0.),
            );
        }

        // Use the same maker as the existing enamel plate. Lay the strokes
        // in the tangent plane of the curved leather and preserve its grain.
        let right = Vec3::Y.cross(path.outward);
        let sign = (rim[rim.len() - 1] - rim[0]).dot(right).signum();
        let scale = 0.001_f32.min(length / 85.);
        stamp(&mut self.stamp, path.outward, |uv| {
            let s = length * 0.5 + sign * (uv.x - 33.) * scale;
            let p = at(s, &upper).lerp(at(s, &lower), 0.48 + (uv.y - 7.5) * scale / 0.042);
            p + (p - center).with_y(0.).normalize() * 0.00011
        });
        (fold, bottom)
    }
}

// Artwork in millimetres. Short subdivisions keep long strokes on the
// corner flap. The ink modulates the underlying hide instead of a decal quad.
fn stamp(mesh: &mut SurfaceMesh, outward: Vec3, project: impl Fn(Vec2) -> Vec3) {
    let mut ink = |uv: [Vec2; 4]| {
        mesh.quad_colored(
            uv.map(&project),
            uv.map(|v| v * 0.001),
            [[0.075, 0.045, 0.033, 1.]; 4],
            outward,
        );
    };
    // Use shared radial edges on both contours to keep the counters solid
    // even when the free camera is only a few centimetres from the surface.
    let mut arc = |center: Vec2, r: f32, end: f32| {
        let section = |i| {
            let axis = Vec2::from_angle(i as f32 * end / 36.);
            [center + axis * (r - 1.5), center + axis * (r + 1.5)]
        };
        for i in 0..36 {
            let [a, b] = section(i);
            let [d, c] = section(i + 1);
            ink([a, b, c, d]);
        }
    };
    arc(Vec2::new(4.8, 10.), 3.3, PI);
    arc(Vec2::new(19.2, 7.6), 5.95, TAU);
    let mut stroke = |x, y, u, v, width: f32| {
        let a = Vec2::new(x, y);
        let d = Vec2::new(u, v) - a;
        let side = d.normalize().perp() * (width * 0.5);
        let n = (d.length() / 1.6).ceil() as usize;
        for i in 0..n {
            let p = a + d * (i as f32 / n as f32);
            let q = a + d * ((i + 1) as f32 / n as f32);
            ink([p - side, p + side, q + side, q - side]);
        }
    };
    stroke(8.1, 0., 8.1, 10., 3.);
    stroke(27., 0.8, 33.1, 8.2, 3.);
    stroke(39.2, 0.8, 33.1, 8.2, 3.);
    stroke(33.1, 7.4, 33.1, 15., 3.);
    // 乔
    stroke(52.3, 0.5, 41.5, 2., 1.4);
    stroke(40.5, 5., 53.5, 5., 1.6);
    stroke(46.7, 1.6, 45.6, 5.5, 1.8);
    stroke(45.8, 5., 40.4, 9.8, 1.65);
    stroke(48.1, 5., 53.5, 9.5, 1.65);
    stroke(44.9, 8.7, 44.6, 12.2, 1.8);
    stroke(44.8, 11.6, 42.4, 15., 1.65);
    stroke(49.2, 8.7, 49.2, 15.2, 1.7);
    // 氏
    stroke(65., 0.5, 55.8, 2., 1.55);
    stroke(56.5, 1.4, 56.5, 14.4, 1.8);
    stroke(56., 14., 60., 12.6, 1.6);
    stroke(56.6, 7., 65.5, 6.4, 1.6);
    stroke(61., 1.2, 61.7, 8.2, 1.7);
    stroke(61.5, 7.7, 62.9, 12.3, 1.7);
    stroke(62.6, 11.9, 65.1, 14.5, 1.6);
    stroke(64.8, 14.7, 65.8, 11.6, 1.45);
    stroke(16.5, 18., 65.5, 18., 0.64);
}
