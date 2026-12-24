//! Open cotton bags and the actual hardware followed by the return solver.
use std::f32::consts::{FRAC_PI_2, TAU};

use bevy::{mesh::VertexAttributeValues, prelude::*};
use billiards_domain::Pocket;
use billiards_sim::pocket::PocketPath;

use super::{LINING_DROP, Surface, point, rail_height};
use crate::{mesh::Tubes, scene::BallVisual};

const KNOTS: usize = 36;
const ROWS: usize = 10;

// Follow the D-shaped upper binding, then blend towards the circular
// sections. Keeping the front knots below the slate leaves a clean cut edge.
fn binding(pocket: &Pocket, back: &[Vec3], bed: f32, phase: f32) -> Vec3 {
    let t = phase.rem_euclid(1.);
    let last = back.len() - 1;
    let [a, b] = pocket.shelf_edge.ends.map(|p| point(p, bed - 0.008));
    if t <= 0.5 {
        let u = t * 2. * last as f32;
        let i = (u as usize).min(last - 1);
        back[i].lerp(back[i + 1], u - i as f32)
    } else if t < 0.625 {
        back[last].lerp(b, (t - 0.5) * 8.)
    } else if t <= 0.875 {
        point(pocket.shelf((0.875 - t) * 4.), bed - 0.008)
    } else {
        a.lerp(back[0], (t - 0.875) * 8.)
    }
}

fn basket(path: &PocketPath, pocket: &Pocket, bed: f32, back: &[Vec3], close: bool) -> Tubes {
    let mut mesh = Tubes::default();
    let height = Vec3::Y * bed;
    // At table scale a strand covers about one pixel. Keep all knots and
    // openings, but omit the individual plies and correct for the square tube.
    let samples_per_row = if close { 6 } else { 1 };
    let yarn = path.ball_radius * if close { 0.053 } else { 0.061 };
    let lace = |phase: f32, t: f32| {
        let upper = binding(pocket, back, bed, phase);
        let (sin, cos) = (phase * TAU).sin_cos();
        let radial = path.outward * sin + path.tangent * cos;
        let (center, radius) = path.section(t);
        let offset = (upper - height - path.center - radial * path.radius).with_y(0.);
        let p = height + center + radial * (radius + yarn) + offset * path.binding_weight(t);
        p.with_y(p.y + (upper.y - bed) * (1. - t))
    };

    // Two continuous sets of strands cross at alternating heights. Bunch and
    // turn the strands at each knot instead of making a rectangular wire grid.
    for direction in [-1., 1.] {
        for i in 0..KNOTS {
            let mut samples = Vec::with_capacity(ROWS * samples_per_row + 1);
            for j in 0..=ROWS * samples_per_row {
                let row = j as f32 / samples_per_row as f32;
                let t = row / ROWS as f32;
                let (s, c) = (TAU * row).sin_cos();
                let phase = (i as f32 + 0.5 * direction * (row - 0.152 * s)) / KNOTS as f32;
                let point = lace(phase, t);
                let knot = if close { 0.5 + 0.5 * c } else { 0.48 };
                let radial = (point - height - path.section(t).0).with_y(0.).normalize();
                let twist = direction * (FRAC_PI_2 * row * 2.).cos() * knot;
                let at = point
                    + radial * (yarn * 0.76 * twist)
                    + Vec3::Y * (yarn * s * direction * knot);
                let light = (2.20 - 0.35 * (t * 4.).min(1.)) * (1. - 0.22 * knot);
                samples.push((at, yarn * (1. + 0.24 * knot), light));
            }
            if close {
                mesh.cotton(&samples);
            } else {
                mesh.strand(&samples, 4);
            }
        }
    }
    // Short diagonal turns bind each pair of crossing cords. The crossings
    // move half a mesh horizontally on alternate rows.
    if close {
        for row in 1..ROWS {
            let t = row as f32 / ROWS as f32;
            for i in 0..KNOTS {
                let phase = (i as f32 + 0.5 * row as f32) / KNOTS as f32;
                let p = lace(phase, t);
                let out = (p - height - path.section(t).0).with_y(0.).normalize();
                let side = Vec3::Y.cross(out);
                let turn: [_; 11] = std::array::from_fn(|j| {
                    let u = j as f32 / 10. - 0.5;
                    let (s, c) = (u * TAU).sin_cos();
                    let wrap = out * (c * 1.55) + side * s + Vec3::Y * (1.45 * u + 0.48 * s);
                    (p + wrap * yarn, yarn * 0.72, 1.65)
                });
                mesh.strand(&turn, 5);
            }
        }
    }
    for t in [0., 1.] {
        let n = if close { KNOTS * 4 } else { KNOTS };
        let hem: Vec<_> = (0..=n)
            .map(|i| {
                let p = lace(i as f32 / n as f32, t);
                (p, yarn * 1.64, 0.70)
            })
            .collect();
        mesh.strand(&hem, if close { 8 } else { 4 });
    }
    // Inside the weave the aperture subtends a smaller angle near the collar.
    // Keep the outward-facing fibres exposed to the room. Bake this once on
    // both levels of detail, before applying the moving ball's contact shade.
    mesh.shade(|p, normal| {
        let depth = (bed - p.y).max(0.);
        let center = path.section(depth / -path.neck.y).0;
        let radial = (p - center).with_y(0.).normalize_or_zero();
        let inside = (0.55 - 0.78 * normal.dot(radial)).clamp(0., 1.);
        let aperture = path.radius.powi(2) / (path.radius.powi(2) + depth.powi(2));
        1. - 0.83 * inside * (1. - aperture)
    });
    mesh
}

impl Surface {
    /// Five flat linen ties thread through slots in the inclined back panel.
    /// Each end turns into the leather, leaving a narrow shadow between ties.
    fn pocket_lacing(&mut self, path: &PocketPath, bed: f32) {
        let [hem, crest] = PocketPath::lining_heights(path.ball_radius);
        let center = path.center + Vec3::Y * bed;
        for i in -2..=2 {
            let row = |height: f32, thickness: f32| {
                let y = hem.lerp(crest, height);
                std::array::from_fn::<_, 13, _>(|j| {
                    // Cluster the samples at the slots so the tie turns sharply.
                    let u = -0.5 * (j as f32 * TAU / 24.).cos();
                    let (s, c) = ((i as f32 + u * 0.98) * 0.36).sin_cos();
                    let radial = path.outward * c + path.tangent * s;
                    let rise = if j == 0 || j == 12 {
                        -0.00045
                    } else {
                        thickness
                    };
                    center + radial * (path.lining_radius(y) - rise) + Vec3::Y * y
                })
            };
            self.stitches.wrap(
                &[
                    &row(0.26, -0.0001),
                    &row(0.28, 0.00045),
                    &row(0.41, 0.00045),
                    &row(0.43, -0.0001),
                ],
                |a, b| (center - (a + b) * 0.5).with_y(0.),
            );
        }
    }

    pub(super) fn pocket_hardware(
        &mut self,
        path: PocketPath,
        pocket: &Pocket,
        bed: f32,
        back: &[Vec3],
        fold: &[Vec3],
        bottom: &[Vec3],
    ) {
        let height = Vec3::Y * bed;
        let r = path.ball_radius;
        let wire = path.wire_radius();
        self.nets.push((
            path,
            basket(&path, pocket, bed, back, true),
            basket(&path, pocket, bed, back, false),
        ));
        self.pocket_lacing(&path, bed);
        // Fold the leather around the wooden backing so the free camera
        // cannot see through the rear face of the skirt inside the net.
        let crown = bed + rail_height(r);
        let inside: Vec<_> = fold
            .iter()
            .map(|&p| {
                let radial = (p - height - path.center).with_y(0.).normalize();
                (p - radial * 0.007).with_y(crown - 0.015)
            })
            .collect();
        let turn: Vec<_> = inside
            .iter()
            .map(|p| p.with_y(crown - LINING_DROP))
            .collect();
        self.lining.wrap(&[bottom, &turn, &inside], |a, b| {
            (path.center - (a + b) * 0.5).with_y(0.)
        });
        let underside: Vec<_> = back.iter().chain(&inside).copied().collect();
        self.lining.cap_facing(&underside, |p| p.xz(), Vec3::NEG_Y);
        let ring = height + path.neck;
        for (y, radius) in [(0., 0.0021), (-0.0043, 0.0027)] {
            let points: Vec<_> = (0..=64)
                .map(|i| {
                    let (s, c) = (TAU * i as f32 / 64.).sin_cos();
                    ring + Vec3::Y * y + Vec3::new(c, 0., s) * (path.neck_radius + 0.002)
                })
                .collect();
            self.collar.tube(&points, radius);
        }

        // The two guide irons turn smoothly underneath the outlet. Their
        // horizontal parts and the ball trajectory use the same cross section.
        let length = path.rail_length();
        for side in 0..2 {
            let seat = path.wires(0.)[side] + height;
            let offset = (seat - ring).with_y(0.);
            let radius = ((path.neck_radius + 0.002).powi(2) - offset.length_squared()).sqrt();
            let mount = ring + offset - path.across * radius;
            let mut points = vec![mount];
            for i in 0..=10 {
                let (s, c) = (FRAC_PI_2 * i as f32 / 10.).sin_cos();
                points.push(seat - path.across * (radius * c) + Vec3::Y * (radius * (1. - s)));
            }
            for j in 1..=96 {
                points.push(height + path.wires(length * j as f32 / 96.)[side]);
            }
            let end = *points.last().unwrap();
            points.push(end + path.along * (0.75 * r) + Vec3::Y * 0.003);
            points.push(end + path.along * (1.05 * r) + Vec3::Y * 0.014);
            points.push(end + path.along * (1.12 * r) + Vec3::Y * 0.034);
            self.steel.tube(&points, wire);
            self.collar.strand(
                &[
                    (mount, wire * 1.85, 0.9),
                    (mount - Vec3::Y * 0.006, wire * 1.85, 1.),
                    (mount - Vec3::Y * 0.009, wire * 1.53, 0.85),
                    (mount - Vec3::Y * 0.016, wire * 1.53, 1.),
                    (mount - Vec3::Y * 0.018, wire, 0.85),
                ],
                12,
            );
        }
        let (end, _) = path.rail(length);
        let post = height + end + path.along * (r + wire);
        let span = path.across * (0.70 * r);
        let support = (post - path.across * 0.050).with_y(bed - 0.114);
        self.steel.tube(
            &[
                post + span,
                post - span,
                post - path.across * 0.034 + Vec3::Y * 0.012,
                support,
            ],
            wire,
        );
        self.collar.strand(
            &[
                (support - path.across * 0.007, wire * 3.9, 0.8),
                (support + path.across * 0.003, wire * 3.9, 1.),
                (support + path.across * 0.005, wire * 3.4, 0.9),
                (support + path.across * 0.0051, wire * 2.6, 0.75),
                (support + path.across * 0.008, wire * 2.6, 1.),
                (support + path.across * 0.009, wire * 2.1, 0.9),
                (support + path.across * 0.0098, wire * 0.04, 0.6),
            ],
            20,
        );
    }
}

/// Base positions are immutable. Deformation depends only on visible ball poses,
/// so pausing, rewinding or viewing the same frame at 1/4 speed gives the same net.
#[derive(Component)]
pub struct Net {
    path: PocketPath,
    bed: f32,
    near: Handle<Mesh>,
    far: Handle<Mesh>,
    rest: Vec<[f32; 3]>,
    light: Vec<f32>,
    last: Vec<Vec3>,
}

impl Net {
    pub(super) fn new(
        path: PocketPath,
        bed: f32,
        mesh: Mesh,
        far: Handle<Mesh>,
        meshes: &mut Assets<Mesh>,
    ) -> Self {
        let Some(VertexAttributeValues::Float32x3(rest)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            unreachable!()
        };
        let Some(VertexAttributeValues::Float32x4(color)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            unreachable!()
        };
        Self {
            path,
            bed,
            rest: rest.clone(),
            light: color.iter().map(|v| v[0]).collect(),
            near: meshes.add(mesh),
            far,
            last: Vec::new(),
        }
    }

    fn deform(&mut self, nearby: Vec<Vec3>, meshes: &mut Assets<Mesh>) {
        let r = self.path.ball_radius;
        if self.last == nearby {
            return;
        }
        let Some(mut mesh) = meshes.get_mut(&self.near) else {
            return;
        };
        let Some(VertexAttributeValues::Float32x3(vertices)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
        else {
            return;
        };
        for (vertex, &rest) in vertices.iter_mut().zip(&self.rest) {
            let p = Vec3::from(rest);
            let t = ((p.y - self.bed) / self.path.neck.y).clamp(0., 1.);
            let mut at = p;
            for &center in &nearby {
                let delta = p - center;
                let distance = delta.length();
                let proximity = (1. - distance / (r * 2.4)).max(0.);
                let weight = 4. * t * (1. - t) * proximity * proximity;
                at += (delta.with_y(0.).normalize_or_zero() * 0.68 - Vec3::Y * 0.50) * (r * weight);
                let contact = at - center;
                if contact.length_squared() < r * r {
                    at = center + contact.normalize_or_zero() * (r * 1.002);
                }
            }
            *vertex = at.to_array();
        }
        // Contact occlusion stays on the moving weave instead of leaving
        // the ball brightly lit through the threads just above its surface.
        if let Some(VertexAttributeValues::Float32x4(colours)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_COLOR)
        {
            for ((c, &light), &p) in colours.iter_mut().zip(&self.light).zip(&self.rest) {
                let mut value = light;
                for &center in &nearby {
                    let d = Vec3::from(p).distance_squared(center) / (r * r);
                    value *= 0.32 + 0.68 * ((d - 1.) / 2.7).clamp(0., 1.);
                }
                *c = [value, value, value, 1.];
            }
        }
        self.last = nearby;
    }
}

pub fn flex_nets(
    mut nets: Query<(&mut Net, &mut Mesh3d)>,
    camera: Single<(&Transform, &Projection), With<Camera3d>>,
    balls: Query<(&Transform, &Visibility), With<BallVisual>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let (view, projection) = *camera;
    let fov = match projection {
        Projection::Custom(lens) => lens.get::<PerspectiveProjection>().map(|p| p.fov),
        Projection::Perspective(lens) => Some(lens.fov),
        _ => None,
    };
    for (mut net, mut handle) in &mut nets {
        let r = net.path.ball_radius;
        let at = net.path.center + Vec3::Y * net.bed;
        let cutoff = if handle.0 == net.near { 16. } else { 14. };
        if !fov
            .is_some_and(|angle| view.translation.distance(at) * (0.5 * angle).tan() < r * cutoff)
        {
            if handle.0 != net.far {
                handle.0 = net.far.clone();
            }
            continue;
        }
        if handle.0 != net.near {
            handle.0 = net.near.clone();
        }
        let mut nearby = Vec::new();
        for (pose, visible) in &balls {
            let p = pose.translation;
            if *visible != Visibility::Hidden
                && p.y < net.bed + r
                && p.y > net.bed + net.path.neck.y - r
                && p.xz().distance_squared(net.path.center.xz()) < (3.2 * r).powi(2)
            {
                nearby.push(p);
            }
        }
        net.deform(nearby, &mut meshes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use billiards_domain::TableSpec;

    #[test]
    fn both_weaves_keep_the_inside_in_shade_near_the_outlet() {
        let table: TableSpec = ron::from_str(include_str!(
            "../../../../assets/tables/chinese-nine-foot.ron"
        ))
        .unwrap();
        let g = table.geometry();
        for i in [0, 1] {
            let mut surface = Surface::default();
            surface.pocket(
                &g.pockets[i],
                &g.rails[(i + 5) % 6],
                &g.rails[i],
                &table,
                true,
            );
            let (path, near, far) = surface.nets.pop().unwrap();
            for mesh in [near.finish(), far.finish()] {
                let points = mesh
                    .attribute(Mesh::ATTRIBUTE_POSITION)
                    .unwrap()
                    .as_float3()
                    .unwrap();
                let normals = mesh
                    .attribute(Mesh::ATTRIBUTE_NORMAL)
                    .unwrap()
                    .as_float3()
                    .unwrap();
                let Some(VertexAttributeValues::Float32x4(colors)) =
                    mesh.attribute(Mesh::ATTRIBUTE_COLOR)
                else {
                    unreachable!()
                };
                let mut light = [0., 0.];
                let mut count = [0., 0.];
                for ((&p, &n), color) in points.iter().zip(normals).zip(colors) {
                    let p = Vec3::from(p);
                    let t = (p.y - table.height_m) / path.neck.y;
                    let facing = (p - path.section(t).0).with_y(0.).normalize().dot(n.into());
                    if (0.6..0.95).contains(&t) && facing.abs() > 0.7 {
                        let outside = usize::from(facing > 0.);
                        light[outside] += color[0];
                        count[outside] += 1.;
                    }
                }
                assert!(light[0] / count[0] < 0.5 * light[1] / count[1]);
            }
        }
    }

    #[test]
    fn pause_seek_and_rewind_restore_the_same_weave_and_contact_shadows() {
        let table: TableSpec = ron::from_str(include_str!(
            "../../../../assets/tables/chinese-nine-foot.ron"
        ))
        .unwrap();
        let geometry = table.geometry();
        for i in [0, 1] {
            let mut surface = Surface::default();
            surface.pocket(
                &geometry.pockets[i],
                &geometry.rails[(i + 5) % 6],
                &geometry.rails[i],
                &table,
                true,
            );
            let (path, near, far) = surface.nets.pop().unwrap();
            let mut meshes = Assets::<Mesh>::default();
            let far = meshes.add(far.finish());
            let mut net = Net::new(path, table.height_m, near.finish(), far, &mut meshes);
            let handle = net.near.clone();
            let snapshot = |meshes: &Assets<Mesh>| {
                let mesh = meshes.get(&handle).unwrap();
                let Some(VertexAttributeValues::Float32x3(vertices)) =
                    mesh.attribute(Mesh::ATTRIBUTE_POSITION)
                else {
                    unreachable!()
                };
                let Some(VertexAttributeValues::Float32x4(colors)) =
                    mesh.attribute(Mesh::ATTRIBUTE_COLOR)
                else {
                    unreachable!()
                };
                (vertices.clone(), colors.clone())
            };
            let (centre, radius) = path.section(0.45);
            let at = Vec3::Y * table.height_m + centre + path.outward * (radius - path.ball_radius);
            let rest = snapshot(&meshes);
            net.deform(vec![at], &mut meshes);
            let loaded = snapshot(&meshes);
            assert_ne!(rest.0, loaded.0);
            assert_ne!(rest.1, loaded.1);
            assert!(
                loaded
                    .0
                    .iter()
                    .all(|p| Vec3::from(*p).distance(at) >= path.ball_radius)
            );
            net.deform(vec![at], &mut meshes);
            assert_eq!(loaded, snapshot(&meshes));
            net.deform(vec![at - Vec3::Y * 0.05], &mut meshes);
            net.deform(vec![at], &mut meshes);
            assert_eq!(loaded, snapshot(&meshes));
            net.deform(vec![], &mut meshes);
            assert_eq!(rest, snapshot(&meshes));
        }
    }
}
