//! Pressed leather flaps. The seam, stamp and scallops follow the length of
//! the actual cut rather than a projection onto the front of the cabinet.
mod stamps;
use std::f32::consts::TAU;

use bevy::prelude::*;
use billiards_sim::pocket::PocketPath;

use super::{Finish, Surface, rail_height};
use stamps::{joy_stamp, kangxi_stamp};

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
        finish: Finish,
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
        let project = |uv: Vec2| {
            let s = length * 0.5 + sign * (uv.x - 33.) * scale;
            let p = at(s, &upper).lerp(at(s, &lower), 0.48 + (uv.y - 7.5) * scale / 0.042);
            p + (p - center).with_y(0.).normalize() * 0.00011
        };
        match finish {
            Finish::Q8 => joy_stamp(&mut self.stamp, path.outward, project),
            Finish::Kx11 => kangxi_stamp(&mut self.stamp, path.outward, project),
            Finish::Duya => {}
        }
        (fold, bottom)
    }
}
