//! Artwork projected along the curved pocket flaps.
use crate::mesh::SurfaceMesh;
use bevy::prelude::*;
use std::f32::consts::{PI, TAU};

// Artwork in millimetres. Short subdivisions keep long strokes on the
// corner flap. The ink modulates the underlying hide instead of a decal quad.
pub(super) fn joy_stamp(mesh: &mut SurfaceMesh, outward: Vec3, project: impl Fn(Vec2) -> Vec3) {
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

// Curved blind stamp from the KX-11 pocket artwork. Coordinates are the same
// stroke centres as the Blender inlay. Keep the shared cut and net geometry.
pub(super) fn kangxi_stamp(mesh: &mut SurfaceMesh, outward: Vec3, project: impl Fn(Vec2) -> Vec3) {
    const LINES: &[&[(f32, f32)]] = &[
        &[
            (1.4, 34.6),
            (2.6, 31.0),
            (3.1, 27.1),
            (3.1, 5.6),
            (4.0, 4.1),
            (6.1, 3.6),
            (30.7, 3.6),
        ],
        &[(18.0, 1.3), (18.0, 3.6)],
        &[
            (7.3, 8.9),
            (27.0, 8.9),
            (29.1, 9.6),
            (29.8, 11.7),
            (29.8, 15.8),
            (29.0, 17.6),
            (26.8, 18.4),
            (7.4, 18.4),
        ],
        &[(7.0, 13.6), (32.2, 13.6)],
        &[(18.0, 6.9), (18.0, 34.6)],
        &[(7.1, 27.3), (10.7, 24.9), (14.1, 21.8)],
        &[(6.8, 33.7), (10.4, 31.3), (14.4, 28.1)],
        &[
            (28.3, 21.8),
            (25.1, 22.6),
            (22.8, 24.5),
            (22.4, 26.5),
            (23.9, 28.6),
            (30.9, 33.6),
        ],
        &[(39.8, 3.1), (39.8, 11.5)],
        &[
            (45.8, 3.1),
            (45.8, 12.2),
            (45.0, 14.1),
            (40.4, 16.7),
            (39.2, 19.1),
            (39.2, 34.6),
        ],
        &[(45.2, 18.8), (44.7, 21.8), (44.7, 34.6)],
        &[
            (51.1, 8.5),
            (51.1, 6.1),
            (52.1, 4.1),
            (54.2, 3.6),
            (64.4, 3.6),
        ],
        &[
            (57.1, 3.6),
            (57.1, 6.6),
            (58.0, 8.1),
            (60.1, 8.5),
            (64.1, 8.5),
        ],
        &[
            (58.0, 11.7),
            (53.2, 11.7),
            (51.1, 12.3),
            (50.7, 13.6),
            (51.1, 15.0),
            (53.2, 15.8),
            (62.9, 15.8),
            (64.5, 15.2),
            (65.1, 13.8),
            (64.5, 12.3),
            (62.8, 11.7),
            (58.0, 11.7),
        ],
        &[
            (58.0, 18.6),
            (53.0, 18.6),
            (51.0, 19.3),
            (50.4, 20.7),
            (51.0, 22.0),
            (53.0, 22.7),
            (62.9, 22.7),
            (65.0, 22.1),
            (65.6, 20.7),
            (65.0, 19.3),
            (62.9, 18.6),
            (58.0, 18.6),
        ],
        &[
            (49.4, 28.6),
            (53.8, 26.6),
            (57.5, 26.2),
            (62.3, 26.7),
            (66.5, 28.6),
        ],
        &[
            (57.6, 22.9),
            (57.6, 26.5),
            (56.7, 29.1),
            (53.6, 32.1),
            (48.9, 34.8),
        ],
        &[(57.6, 26.5), (59.9, 29.8), (63.4, 32.8), (67.2, 34.8)],
    ];
    for line in LINES {
        for &[(x, y), (u, v)] in line.array_windows() {
            let a = Vec2::new(33.0, 7.5) + (Vec2::new(x, y) - Vec2::new(34.0, 18.0)) * 0.617;
            let delta = Vec2::new(u - x, v - y) * 0.617;
            let along = delta.normalize() * 0.68;
            let across = along.perp();
            let n = (delta.length() / 1.4).ceil() as usize;
            for i in 0..n {
                let p = a + delta * (i as f32 / n as f32) - if i == 0 { along } else { Vec2::ZERO };
                let q = a
                    + delta * ((i + 1) as f32 / n as f32)
                    + if i + 1 == n { along } else { Vec2::ZERO };
                let uv = [p - across, p + across, q + across, q - across];
                mesh.quad_colored(
                    uv.map(&project),
                    uv.map(|v| v * 0.001),
                    [[0.48, 0.34, 0.24, 1.0]; 4],
                    outward,
                );
            }
        }
    }
}
