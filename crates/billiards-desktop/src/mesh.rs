use std::collections::HashMap;

use bevy::{asset::RenderAssetUsages, prelude::*, render::render_resource::PrimitiveTopology};

const SMOOTH_ANGLE_DEG: f32 = 52.0;

/// Each material uses one batched mesh. UV distances are metres; the material
/// chooses a physical repeat distance for each finish.
#[derive(Default)]
pub struct SurfaceMesh {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Option<Vec<[f32; 4]>>,
}

impl SurfaceMesh {
    pub(crate) fn triangles(&self) -> impl Iterator<Item = [Vec3; 3]> + '_ {
        self.positions
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| t.map(Vec3::from))
    }

    /// Bake the drop-off in light from the mouth down into a stationary cavity.
    pub fn shade_well(&mut self, top: f32, lip: f32, bottom: f32) {
        self.shade_by_height(|y| {
            let depth = ((top - y) / (top - bottom)).clamp(0.0, 1.0);
            let well = (1.0 - depth * depth * (3.0 - 2.0 * depth)).max(0.028);
            // The roll shades a narrow strip of the recessed leather below it.
            let under = (lip - y) / (top - lip);
            well * (1. - 0.66 * (-2. * (under - 0.38).powi(2)).exp())
        });
    }

    pub fn shade_by_height(&mut self, attenuation: impl Fn(f32) -> f32) {
        self.colors = Some(
            self.positions
                .iter()
                .map(|p| {
                    let light = attenuation(p[1]);
                    [light, light, light, 1.0]
                })
                .collect(),
        );
    }

    /// An uncapped length of cord. Adjacent strands hide the tiny open ends.
    pub fn cord(&mut self, start: Vec3, end: Vec3, radius: f32) {
        let axis = (end - start).normalize();
        let u = axis.any_orthonormal_vector() * radius;
        let v = axis.cross(u);
        const SIDES: usize = 6;
        for i in 0..SIDES {
            let radial = |j: usize| {
                let t = std::f32::consts::TAU * (j % SIDES) as f32 / SIDES as f32;
                u * t.cos() + v * t.sin()
            };
            let a = radial(i);
            let b = radial(i + 1);
            self.quad(
                [start + a, end + a, end + b, start + b],
                [Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y],
                a + b,
            );
        }
    }

    fn triangle(&mut self, mut p: [Vec3; 3], mut uv: [Vec2; 3], outward: Vec3) {
        let mut n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        if n == Vec3::ZERO {
            return;
        }
        if n.dot(outward) < 0.0 {
            p.swap(1, 2);
            uv.swap(1, 2);
            n = -n;
        }
        self.positions.extend(p.map(|v| v.to_array()));
        self.normals.extend([n.to_array(); 3]);
        self.uvs.extend(uv.map(|v| v.to_array()));
    }

    fn triangle_colored(
        &mut self,
        mut p: [Vec3; 3],
        mut uv: [Vec2; 3],
        mut colors: [[f32; 4]; 3],
        outward: Vec3,
    ) {
        let mut n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        if n == Vec3::ZERO {
            return;
        }
        if n.dot(outward) < 0.0 {
            p.swap(1, 2);
            uv.swap(1, 2);
            colors.swap(1, 2);
            n = -n;
        }
        self.positions.extend(p.map(|v| v.to_array()));
        self.normals.extend([n.to_array(); 3]);
        self.uvs.extend(uv.map(|v| v.to_array()));
        self.colors.get_or_insert_with(Vec::new).extend(colors);
    }

    pub fn quad(&mut self, p: [Vec3; 4], uv: [Vec2; 4], outward: Vec3) {
        for indices in [[0, 1, 2], [0, 2, 3]] {
            self.triangle(indices.map(|i| p[i]), indices.map(|i| uv[i]), outward);
        }
    }

    pub fn quad_colored(
        &mut self,
        p: [Vec3; 4],
        uv: [Vec2; 4],
        colors: [[f32; 4]; 4],
        outward: Vec3,
    ) {
        for indices in [[0, 1, 2], [0, 2, 3]] {
            self.triangle_colored(
                indices.map(|i| p[i]),
                indices.map(|i| uv[i]),
                indices.map(|i| colors[i]),
                outward,
            );
        }
    }

    /// Join successive profiles without closing the ends. The accumulated U
    /// coordinate and the profile distance V are valid on vertical walls too.
    pub fn band(&mut self, a: &[Vec3], b: &[Vec3], facing: impl Fn(Vec3, Vec3) -> Vec3) {
        self.band_at(a, b, 0.0, facing);
    }

    pub fn band_at(&mut self, a: &[Vec3], b: &[Vec3], v: f32, facing: impl Fn(Vec3, Vec3) -> Vec3) {
        let mut u = 0.0;
        for (a, b) in a.windows(2).zip(b.windows(2)) {
            let length = a[0].distance(a[1]);
            let uv = [
                Vec2::new(u, v),
                Vec2::new(u + length, v),
                Vec2::new(u + length, v + b[1].distance(a[1])),
                Vec2::new(u, v + b[0].distance(a[0])),
            ];
            self.quad([a[0], a[1], b[1], b[0]], uv, facing(a[0], a[1]));
            u += length;
        }
    }

    /// Unroll a bent strip in metres. A shared U runs along the centre row.
    /// Each column advances by its own arc length around the roll, so there
    /// is just one UV at a joint even when the leather stretches at the jaws.
    pub fn wrap(&mut self, rows: &[&[Vec3]], facing: impl Fn(Vec3, Vec3) -> Vec3) {
        let centre = rows[rows.len() / 2];
        let mut uv = vec![Vec2::ZERO; centre.len()];
        for i in 1..uv.len() {
            uv[i].x = uv[i - 1].x + centre[i].distance(centre[i - 1]);
        }
        for &[a, b] in rows.array_windows() {
            assert_eq!(a.len(), b.len());
            let mut next = uv.clone();
            for i in 0..a.len() {
                next[i].y += b[i].distance(a[i]);
            }
            for i in 1..a.len() {
                self.quad(
                    [a[i - 1], a[i], b[i], b[i - 1]],
                    [uv[i - 1], uv[i], next[i], next[i - 1]],
                    facing(a[i - 1], a[i]),
                );
            }
            uv = next;
        }
    }

    /// Ear clipping keeps the concave cuts at each pocket mouth.
    pub fn cap(&mut self, ring: &[Vec3], uv: impl Fn(Vec3) -> Vec2) {
        self.cap_facing(ring, uv, Vec3::Y);
    }

    pub fn cap_facing(&mut self, ring: &[Vec3], uv: impl Fn(Vec3) -> Vec2, normal: Vec3) {
        let coords: Vec<_> = ring.iter().flat_map(|p| [p.x as f64, p.z as f64]).collect();
        let indices = earcutr::earcut(&coords, &[], 2).expect("valid table polygon");
        for &[a, b, c] in indices.as_chunks::<3>().0 {
            let positions = [a, b, c].map(|i| ring[i]);
            self.triangle(positions, positions.map(&uv), normal);
        }
    }

    /// Gently crown the moulded leather between its rolled edges while staying
    /// sleek and flush with the flat Chinese 8-ball mahogany rail top.
    pub fn leather_cap(&mut self, ring: &[Vec3]) {
        let coords: Vec<_> = ring.iter().flat_map(|p| [p.x as f64, p.z as f64]).collect();
        let indices = earcutr::earcut(&coords, &[], 2).expect("valid leather cap");
        let crown = |p: Vec3| {
            let mut distance = f32::INFINITY;
            for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                let edge = b.xz() - a.xz();
                let delta = p.xz() - a.xz();
                let t = (delta.dot(edge) / edge.length_squared().max(1e-10)).clamp(0., 1.);
                distance = distance.min((delta - edge * t).length());
            }
            let t = (distance / 0.022).min(1.0);
            p + Vec3::Y * (0.0011 * t * (2.0 - t))
        };
        const N: usize = 5;
        for &[a, b, c] in indices.as_chunks::<3>().0 {
            let point = |u: usize, v: usize| {
                crown(
                    ring[a]
                        + ((ring[b] - ring[a]) * u as f32 + (ring[c] - ring[a]) * v as f32)
                            / N as f32,
                )
            };
            let mut triangle = |p: [Vec3; 3]| self.triangle(p, p.map(|v| v.xz()), Vec3::Y);
            for u in 0..N {
                for v in 0..N - u {
                    triangle([point(u, v), point(u + 1, v), point(u, v + 1)]);
                    if u + v + 1 < N {
                        triangle([point(u + 1, v), point(u + 1, v + 1), point(u, v + 1)]);
                    }
                }
            }
        }
    }

    /// Angle-weighted smooth normals across coincident vertices whose face
    /// normals meet within `max_angle_rad`, preserving crisp hard creases.
    fn smooth_normals(&mut self, max_angle_rad: f32) {
        let n = self.positions.len();
        if n == 0 {
            return;
        }
        let cos_limit = max_angle_rad.cos();
        let mut weights = vec![0.0_f32; n];
        for t in 0..(n / 3) {
            let i0 = t * 3;
            let p0 = Vec3::from(self.positions[i0]);
            let p1 = Vec3::from(self.positions[i0 + 1]);
            let p2 = Vec3::from(self.positions[i0 + 2]);
            let angle = |a: Vec3, b: Vec3, c: Vec3| {
                let u = (b - a).normalize_or_zero();
                let v = (c - a).normalize_or_zero();
                u.dot(v).clamp(-1.0, 1.0).acos()
            };
            weights[i0] = angle(p0, p1, p2);
            weights[i0 + 1] = angle(p1, p2, p0);
            weights[i0 + 2] = angle(p2, p0, p1);
        }

        const CELL: f32 = 1e-3;
        const EPS: f32 = 1e-5;
        const EPS_SQ: f32 = EPS * EPS;
        let cell_of = |x: f32| (x / CELL).floor() as i32;

        let mut grid: HashMap<[i32; 3], Vec<usize>> = HashMap::with_capacity(n / 3);
        for (i, p) in self.positions.iter().enumerate() {
            grid.entry([cell_of(p[0]), cell_of(p[1]), cell_of(p[2])])
                .or_default()
                .push(i);
        }

        let mut smoothed = Vec::with_capacity(n);
        for i in 0..n {
            let pi = Vec3::from(self.positions[i]);
            let ni = Vec3::from(self.normals[i]);
            let mut acc = Vec3::ZERO;
            for cx in cell_of(pi.x - EPS)..=cell_of(pi.x + EPS) {
                for cy in cell_of(pi.y - EPS)..=cell_of(pi.y + EPS) {
                    for cz in cell_of(pi.z - EPS)..=cell_of(pi.z + EPS) {
                        if let Some(bucket) = grid.get(&[cx, cy, cz]) {
                            for &j in bucket {
                                let pj = Vec3::from(self.positions[j]);
                                if pi.distance_squared(pj) <= EPS_SQ {
                                    let nj = Vec3::from(self.normals[j]);
                                    if ni.dot(nj) >= cos_limit {
                                        acc += nj * weights[j];
                                    }
                                }
                            }
                        }
                    }
                }
            }
            smoothed.push(acc.try_normalize().unwrap_or(ni).to_array());
        }
        self.normals = smoothed;
    }

    pub fn finish(mut self) -> Mesh {
        self.smooth_normals(SMOOTH_ANGLE_DEG.to_radians());
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        if let Some(colors) = self.colors {
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
        }
        mesh.with_generated_tangents()
            .expect("surface mesh has triangle positions, normals and UVs")
    }
}

/// Smooth, indexed tubes for the laces and bent pocket hardware. Transporting
/// the cross-section avoids a twist at the apex of a bend. Unlike milled
/// surfaces, yarn needs neither crease detection nor tangent-space textures.
#[derive(Default)]
pub struct Tubes {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Tubes {
    pub fn shade(&mut self, attenuation: impl Fn(Vec3, Vec3) -> f32) {
        for ((color, &p), &n) in self
            .colors
            .iter_mut()
            .zip(&self.positions)
            .zip(&self.normals)
        {
            let light = color[0] * attenuation(p.into(), n.into());
            *color = [light, light, light, 1.];
        }
    }

    /// Each sample is (centre, radius, local light level).
    pub fn strand(&mut self, samples: &[(Vec3, f32, f32)], sides: u32) {
        self.sweep(samples, sides, false);
    }

    pub fn cotton(&mut self, samples: &[(Vec3, f32, f32)]) {
        self.sweep(samples, 8, true);
    }

    fn sweep(&mut self, samples: &[(Vec3, f32, f32)], sides: u32, cotton: bool) {
        let mut u = (samples[1].0 - samples[0].0)
            .normalize()
            .any_orthonormal_vector();
        for (i, &(p, radius, light)) in samples.iter().enumerate() {
            let prev = samples[i.saturating_sub(1)].0;
            let next = samples[(i + 1).min(samples.len() - 1)].0;
            let axis =
                ((p - prev).normalize_or_zero() + (next - p).normalize_or_zero()).normalize();
            u = u
                .reject_from_normalized(axis)
                .try_normalize()
                .unwrap_or_else(|| axis.any_orthonormal_vector());
            let v = axis.cross(u);
            let base = self.positions.len() as u32;
            for j in 0..sides {
                let angle = std::f32::consts::TAU * j as f32 / sides as f32;
                let (s, c) = angle.sin_cos();
                let radial = u * c + v * s;
                // The two plies turn as the strand weaves through the mesh.
                let (radius, normal, light) = if cotton {
                    let (slope, ridge) = (angle * 2. + i as f32 * 2.14).sin_cos();
                    let groove = axis.cross(radial) * 0.21 + axis * 0.14;
                    (
                        radius * (1. + 0.09 * ridge),
                        (radial + groove * slope).normalize(),
                        light * (0.96 + 0.20 * ridge),
                    )
                } else {
                    (radius, radial, light)
                };
                self.positions.push((p + radial * radius).to_array());
                self.normals.push(normal.to_array());
                self.colors.push([light, light, light, 1.]);
                if i > 0 {
                    let a = base + j;
                    let b = base + (j + 1) % sides;
                    self.indices
                        .extend([a - sides, b - sides, b, a - sides, b, a]);
                }
            }
        }
    }

    pub fn tube(&mut self, points: &[Vec3], radius: f32) {
        let samples: Vec<_> = points.iter().map(|&p| (p, radius, 1.)).collect();
        let first = self.positions.len();
        self.strand(&samples, 12);
        if points[0].distance_squared(*points.last().unwrap()) < 1e-10 {
            return;
        }
        // The free camera can look down on the open ends of the stop irons.
        let n = points.len() - 1;
        for (i, j) in [(0, 1), (n, n - 1)] {
            let normal = (points[i] - points[j]).normalize();
            let base = self.positions.len() as u32;
            let start = first + i * 12;
            self.positions.extend_from_within(start..start + 12);
            self.normals.extend([normal.to_array(); 12]);
            self.colors.extend([[1.; 4]; 12]);
            for k in 1..11 {
                let p = base + k;
                self.indices.extend(if i == 0 {
                    [base, p + 1, p]
                } else {
                    [base, p, p + 1]
                });
            }
        }
    }

    pub fn finish(self) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors)
        .with_inserted_indices(bevy::mesh::Indices::U32(self.indices))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    #[test]
    fn leather_roll_has_one_uv_per_join_even_with_different_column_lengths() {
        let bottom = [Vec3::ZERO, Vec3::X];
        let bend = [Vec3::Y, Vec3::new(1.1, 0.8, 0.)];
        let top = [Vec3::Y + Vec3::Z, Vec3::new(1.2, 1.0, 0.9)];
        let mut surface = SurfaceMesh::default();
        surface.wrap(&[&bottom, &bend, &top], |_, _| Vec3::Z - Vec3::Y);
        for (a, b) in bottom.into_iter().zip(bend) {
            let joint: Vec<_> = surface
                .positions
                .iter()
                .zip(&surface.uvs)
                .filter_map(|(p, uv)| (*p == b.to_array()).then_some(uv))
                .collect();
            assert!(joint.len() >= 2);
            assert!(joint.iter().all(|uv| *uv == joint[0]));
            assert!((joint[0][1] - a.distance(b)).abs() < 1e-6);
        }
    }

    #[test]
    fn the_cloth_top_preserves_a_concave_cutout_and_faces_up() {
        let ring = [[0., 0.], [2., 0.], [2., 1.], [1., 1.], [1., 2.], [0., 2.]]
            .map(|[x, z]| Vec3::new(x, 1., z));
        let mut mesh = SurfaceMesh::default();
        mesh.cap(&ring, |p| p.xz());
        let mesh = mesh.finish();
        let Some(VertexAttributeValues::Float32x3(vertices)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("slab has no positions")
        };
        let mut area = 0.;
        for [a, b, c] in vertices.as_chunks::<3>().0 {
            let normal = (Vec3::from(*b) - Vec3::from(*a)).cross(Vec3::from(*c) - Vec3::from(*a));
            assert!(normal.y > 0.);
            area += normal.length() * 0.5;
        }
        assert!((area - 3.).abs() < 1e-6);
        assert!(mesh.contains_attribute(Mesh::ATTRIBUTE_TANGENT));
    }

    #[test]
    fn smooth_normals_blend_shallow_bevels_and_keep_hard_creases() {
        let mut mesh = SurfaceMesh::default();
        let uv = [Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y];
        // Horizontal quad on X in [0, 1], Z in [0, 1].
        mesh.quad(
            [
                Vec3::new(0., 0., 0.),
                Vec3::new(1., 0., 0.),
                Vec3::new(1., 0., 1.),
                Vec3::new(0., 0., 1.),
            ],
            uv,
            Vec3::Y,
        );
        // 30-degree bevel attached along X = 1.
        let tilt = 30_f32.to_radians();
        mesh.quad(
            [
                Vec3::new(1., 0., 0.),
                Vec3::new(1. + tilt.cos(), -tilt.sin(), 0.),
                Vec3::new(1. + tilt.cos(), -tilt.sin(), 1.),
                Vec3::new(1., 0., 1.),
            ],
            uv,
            Vec3::new(tilt.sin(), tilt.cos(), 0.),
        );
        // 90-degree hard wall attached along X = 0.
        mesh.quad(
            [
                Vec3::new(0., 0., 0.),
                Vec3::new(0., 0., 1.),
                Vec3::new(0., -1., 1.),
                Vec3::new(0., -1., 0.),
            ],
            uv,
            -Vec3::X,
        );
        let built = mesh.finish();
        let Some(VertexAttributeValues::Float32x3(positions)) =
            built.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("missing positions");
        };
        let Some(VertexAttributeValues::Float32x3(normals)) =
            built.attribute(Mesh::ATTRIBUTE_NORMAL)
        else {
            panic!("missing normals");
        };
        let bevel_normals: Vec<Vec3> = positions
            .iter()
            .zip(normals)
            .filter(|(p, _)| (p[0] - 1.0).abs() < 1e-5 && p[1].abs() < 1e-5)
            .map(|(_, &n)| Vec3::from(n))
            .collect();
        assert!(!bevel_normals.is_empty());
        for n in &bevel_normals {
            assert!(
                n.x > 0.1 && n.y > 0.9,
                "expected blended bevel normal, got {n}"
            );
        }
        let crease_normals: Vec<Vec3> = positions
            .iter()
            .zip(normals)
            .filter(|(p, _)| p[0].abs() < 1e-5 && p[1].abs() < 1e-5)
            .map(|(_, &n)| Vec3::from(n))
            .collect();
        assert!(crease_normals.iter().any(|n| n.dot(Vec3::Y) > 0.999));
        assert!(crease_normals.iter().any(|n| n.dot(-Vec3::X) > 0.999));
        assert!(built.contains_attribute(Mesh::ATTRIBUTE_TANGENT));
    }
}
