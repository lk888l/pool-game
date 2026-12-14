//! Isolated cushion contact on a sphere constrained to the bed.
use super::*;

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

pub(super) fn rebound(
    impact: &ImpactState,
    face: &[Point],
    radius: f32,
    cloth: &ClothSpec,
) -> Option<(Velocity, Transform)> {
    let (at, n) = first_touch(impact, face, radius)?;
    let mut out = impact.incoming;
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
    Some((out, impact.pose_after(at, &out)))
}
