//! Rounded cloth-covered rails. Geometry is shared with the desktop mesh.
use super::*;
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

/// Sweep against the same line segments and rounded joins as the collider.
/// The stored polyline is ordered counterclockwise around the playing area.
/// A contact can be reported one substep late or inside the prediction margin.
fn first_touch(impact: &ImpactState, face: &[Point], radius: f32) -> Option<(f32, Vec3)> {
    let start = impact.start.translation.with_y(0.);
    let v = impact.incoming.linear;
    let mut first = None;
    let mut consider = |time: f32, normal: Vec3| {
        if (-DT / SUBSTEPS as f32 - 1e-6..=DT + 1e-6).contains(&time)
            && first.is_none_or(|(best, _)| time < best)
        {
            first = Some((time, normal));
        }
    };
    let vector = |p: Point| Vec3::new(p.x, 0., p.z);
    for edge in face.windows(2) {
        let a = vector(edge[0]);
        let side = vector(edge[1]) - a;
        let n = Vec3::Y.cross(side).normalize();
        let normal_speed = n.dot(v);
        if normal_speed <= 0. {
            continue;
        }
        let time = ((a - start).dot(n) - radius) / normal_speed;
        let along = (start + v * time - a).dot(side);
        if (0.0..=side.length_squared()).contains(&along) {
            consider(time, n);
        }
    }
    for &vertex in face {
        if let Some((at, n)) = sphere_touch(vector(vertex) - start, v, radius) {
            consider(at, n);
        }
    }
    first
}

/// Project the centre onto the same rounded mesh used in Rapier. Subdivide
/// the curved path and bracket the first intersection, including a possible
/// landing inside this tick. A single mean-velocity cast can miss a thin jaw
/// or return the contact normal of a neighbouring triangle at a seam.
fn air_touch(
    impact: &ImpactState,
    shape: &Collider,
    geometry: &TableGeometry,
    setup: &Setup,
) -> Option<(f32, Vec3)> {
    let r = setup.table.ball_radius_m;
    let distance = |t: f32| {
        let p = impact.sample(t, setup, geometry).pose.translation;
        shape
            .project_point(Vec3::ZERO, Quat::IDENTITY, p, false)
            .point
            - p
    };
    let r2 = r * r;
    let mut lo = 0.;
    let mut previous = distance(lo);
    for sub in 1..=SUBSTEPS {
        let mut hi = DT * (sub as f32 / SUBSTEPS as f32);
        let next = distance(hi);
        if previous.length_squared() <= r2
            && impact.sample(lo, setup, geometry).v.linear.dot(previous) > 0.
        {
            return Some((lo, previous.try_normalize()?));
        }
        if previous.length_squared() > r2 && next.length_squared() <= r2 {
            for _ in 0..15 {
                let mid = 0.5 * (lo + hi);
                if distance(mid).length_squared() > r2 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            return Some((hi, distance(hi).try_normalize()?));
        }
        lo = hi;
        previous = next;
    }
    None
}

pub(super) struct Hit {
    pub at: f32,
    /// Immediately after rubber contact, before any remaining travel.
    pub exit: Step,
    pub impulse: f32,
    pub before: Vec3,
    pub jaw: bool,
}

pub(super) fn rebound(
    impact: &ImpactState,
    rail: &RailProfile,
    collider: &Collider,
    geometry: &TableGeometry,
    setup: &Setup,
) -> Option<(Step, Hit)> {
    let radius = setup.table.ball_radius_m;
    let cloth = &setup.cloth;
    let (at, n) = if impact.support == Support::Cloth {
        first_touch(impact, &rail.face, radius)?
    } else {
        air_touch(impact, collider, geometry, setup)?
    };
    let at = at.min(DT);
    let mut step = impact.sample(at, setup, geometry);
    let p = step.pose.translation;
    let before = step.v.linear;
    let impulse = if step.support == Support::Cloth {
        supported(&mut step.v, n.with_y(0.).try_normalize()?, radius, cloth)?
    } else {
        // The rubber's effective line of action at bed height blends into
        // the actual upper bevel as a ball rises past the nose.
        let rise = ((p.y - radius) / (radius * 0.35)).clamp(0., 1.);
        let normal = (n + Vec3::Y * NOSE_LIFT * (1. - rise)).normalize();
        let speed = before.dot(normal);
        if speed <= 0. {
            return None;
        }
        let e = cloth.rail_restitution
            - cloth.rail_restitution_drop * cloth.impact_loss_fraction(speed);
        let j = speed * (1. + e);
        let slip = (before + step.v.angular.cross(normal * radius)).reject_from_normalized(normal);
        let tangent = (slip / 3.5).clamp_length_max(j * cloth.rail_friction);
        step.v.linear -= normal * j + tangent;
        step.v.angular += tangent.cross(normal) * (2.5 / radius);
        j
    };
    let [a, b] = rail.backing;
    let axis = (b - a) * (1. / (b - a).length());
    let hit = Hit {
        at,
        exit: step,
        before,
        impulse,
        jaw: point(n).dot(axis).abs() > 0.01,
    };
    step.after_contact(setup, geometry, at);
    Some((step, hit))
}

fn supported(out: &mut Velocity, n: Vec3, radius: f32, cloth: &ClothSpec) -> Option<f32> {
    let speed = out.linear.dot(n);
    if speed <= 0. {
        return None;
    }
    let e =
        cloth.rail_restitution - cloth.rail_restitution_drop * cloth.impact_loss_fraction(speed);
    let normal_change = (1. + e) * speed;
    let tangent = Vec3::Y.cross(n);
    let horizontal = (1. - NOSE_LIFT * NOSE_LIFT).sqrt();
    let arm = n * horizontal + Vec3::Y * NOSE_LIFT;
    let up = arm.cross(tangent);
    // At maximal compression the inward velocity has vanished. A unit
    // tangential impulse per mass changes surface speed by 1 + 5/2 along
    // the cushion, and by 5/2 vertically (the bed blocks vertical travel).
    let surface = out.linear - n * speed + out.angular.cross(arm * radius);
    let stick = Vec2::new(surface.dot(tangent) / 3.5, surface.dot(up) / 2.5);
    // The vertical tangent also projects onto n. Account for this in the
    // Coulomb bound while preserving the specified horizontal rebound.
    let mu = cloth.rail_friction;
    let demand = horizontal * stick.length() - mu * NOSE_LIFT * stick.y;
    let grip = if demand > mu * normal_change {
        mu * normal_change / demand
    } else {
        1.
    };
    let impulse = stick * grip;
    out.linear -= n * normal_change + tangent * impulse.x;
    out.angular -= arm.cross(tangent * impulse.x + up * impulse.y) * (2.5 / radius);
    // The slate braces the ball through compression. Only the unloading
    // fraction e/(1+e) of the imbalance at the elevated nose can launch it.
    // Downward loading rebounds off the slate; upward grip can lift directly.
    // This is a simultaneous support approximation, not two full impacts.
    let imbalance = -(NOSE_LIFT * normal_change + impulse.y) / horizontal;
    let free = imbalance * e / (1. + e);
    let lift = if free < 0. {
        -free * cloth.bed_restitution
    } else {
        free * (2.5 / 3.5)
    };
    // The vertical part must fit inside the work lost in the horizontal bounce.
    out.linear.y = lift.min(speed * (1. - e * e).sqrt());
    Some(normal_change)
}
