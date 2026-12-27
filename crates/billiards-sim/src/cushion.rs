//! Rounded cloth-covered rails. Geometry is shared with the desktop mesh.
use super::*;
use bevy::math::DVec3;
use billiards_domain::{RailProfile, nose_rows};

/// The level deck has an analytic plane (flight::Step). Stop at the crown,
/// so a ball rolling across the deck cannot hit its own support twice.
pub(super) fn shape(rail: &RailProfile, radius: f32) -> Collider {
    let path: Vec<_> = rail.face.iter().map(|p| Vec3::new(p.x, 0., p.z)).collect();
    let count = path.len();
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for (row, &(inset, height)) in nose_rows(radius)[..8].iter().enumerate() {
        for (i, &p) in path.iter().enumerate() {
            let a = path[i.saturating_sub(1)];
            let b = path[(i + 1).min(count - 1)];
            let tangent = (p - a).normalize_or_zero() + (b - p).normalize_or_zero();
            let inward = Vec3::Y.cross(tangent.normalize());
            vertices.push((p + inward * inset).with_y(height));
            if row != 0 && i != 0 {
                let d = (row * count + i) as u32;
                let b = d - count as u32;
                triangles.extend([[b - 1, b, d], [b - 1, d, d - 1]]);
            }
        }
    }
    Collider::trimesh_with_flags(vertices, triangles, TriMeshFlags::FIX_INTERNAL_EDGES)
        .expect("rail profile is an open, connected strip")
}

struct Segment {
    a: DVec3,
    edge: DVec3,
    inv_length_sq: f64,
}

impl Segment {
    fn offset(&self, p: DVec3) -> DVec3 {
        let d = self.a - p;
        d + self.edge * (-d.dot(self.edge) * self.inv_length_sq).clamp(0., 1.)
    }
}

pub(super) struct Cushion {
    pub shape: Collider,
    segments: Vec<Segment>,
    along: DVec3,
    min: DVec3,
    max: DVec3,
}

// Only the part of a rounded face reachable in this fixed interval is
// examined at microstep frequency. A straight nose normally has one edge.
#[derive(Clone, Copy, Debug)]
pub(super) struct Span(usize, usize);

impl Cushion {
    pub fn new(profile: &RailProfile, r: f32) -> Self {
        let planar = |p: Point| DVec3::new(p.x as f64, 0., p.z as f64);
        let mut min = DVec3::splat(f64::INFINITY);
        let mut max = DVec3::splat(f64::NEG_INFINITY);
        for &p in &profile.face {
            min = min.min(planar(p));
            max = max.max(planar(p));
        }
        let segments = profile
            .face
            .windows(2)
            .map(|points| {
                let a = planar(points[0]);
                let edge = planar(points[1]) - a;
                Segment {
                    a,
                    edge,
                    inv_length_sq: edge.length_squared().recip(),
                }
            })
            .collect();
        let [a, b] = profile.backing;
        Self {
            segments,
            along: (planar(b) - planar(a)).normalize(),
            min,
            max,
            shape: shape(profile, r),
        }
    }

    pub fn nearby(&self, p: DVec3, reach: f64) -> Option<Span> {
        let p = p.with_y(0.);
        let limit = reach * reach;
        if p.distance_squared(p.clamp(self.min, self.max)) > limit {
            return None;
        }
        let mut indices = self
            .segments
            .iter()
            .enumerate()
            .filter(|(_, seg)| seg.offset(p).length_squared() <= limit)
            .map(|(i, _)| i);
        let first = indices.next()?;
        Some(Span(first, indices.next_back().unwrap_or(first) + 1))
    }

    /// Vector towards the surface, including the sloping bevel for a
    /// flying ball. The same Rapier mesh is used by spatial queries.
    pub fn offset(&self, p: DVec3, span: Span, planar: bool) -> DVec3 {
        if !planar {
            let q = self
                .shape
                .project_point(Vec3::ZERO, Quat::IDENTITY, p.as_vec3(), false)
                .point;
            return q.as_dvec3() - p;
        }
        let p = p.with_y(0.);
        let mut best = DVec3::splat(f64::INFINITY);
        for edge in &self.segments[span.0..span.1] {
            let d = edge.offset(p);
            if d.length_squared() < best.length_squared() {
                best = d;
            }
        }
        best
    }

    pub fn jaw(&self, n: DVec3) -> bool {
        n.dot(self.along).abs() > 0.01
    }
}

/// Low airborne contacts see the elevated line of action of the rubber.
/// Integrate the height-dependent tilt as well: the difference from its
/// value at impact contributes to compression. This avoids doing extra
/// work by tilting the force while using an unmodified mesh distance.
pub(super) fn nose_correction(y: f64, r: f64) -> (f64, f64) {
    let h = y - r;
    let range = 0.35 * r;
    let t = h.clamp(0., range);
    let lift = NOSE_LIFT as f64;
    (
        (h.min(0.) + t * (1. - 0.5 * t / range)) * lift,
        (1. - t / range) * lift,
    )
}
