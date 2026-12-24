//! A contact wave can cross several touching balls in one Rapier substep.
//! Reconstruct those impacts from the tick's incoming states with
//! finite contact duration. Independent pairs keep their exact impulse solve.
use super::*;
use bevy::math::DVec3;

#[derive(Clone, Copy)]
struct Sphere {
    entity: Entity,
    p: DVec3,
    v: DVec3,
    w: DVec3,
    angle: DVec3,
    contacted: bool,
    landing: Option<Landing>,
    departure: Option<Departure>,
}

struct Pair {
    i: usize,
    j: usize,
    touching: bool,
    start: Option<Start>,
    outgoing: [Vec3; 2],
    impulse: f64,
}

struct Start {
    at: f32,
    positions: [Vec3; 2],
    incoming: [Vec3; 2],
}

pub(super) fn resolve(
    table: Option<Res<ActiveTable>>,
    mut state: ResMut<SimState>,
    mut events: MessageReader<ContactForceEvent>,
    mut balls: Query<(
        Entity,
        &Ball,
        &mut ImpactState,
        &mut Transform,
        &mut Velocity,
    )>,
    mut compressed: Local<BTreeMap<(Entity, Entity), f64>>,
) {
    if !state.cloth_moving || state.tick == 1 {
        compressed.clear();
    }
    let Some(table) = table.filter(|_| state.cloth_moving) else {
        events.clear();
        return;
    };
    let r = table.setup.table.ball_radius_m;
    let mut impacted = BTreeSet::new();
    let mut rail_hits = BTreeSet::new();
    for event in events.read() {
        let (a, b) = (event.collider1, event.collider2);
        if balls.contains(a) && balls.contains(b) {
            impacted.extend([a, b]);
        } else {
            rail_hits.extend([a, b]);
        }
    }
    let pending = std::mem::take(&mut *compressed);
    if balls.iter().len() < 3 && pending.is_empty() {
        return;
    }
    let mut bodies = balls
        .iter()
        .map(|(entity, _, impact, _, _)| {
            let initial = if impact.support == Support::Air {
                impact.initial
            } else {
                impact.incoming
            };
            Sphere {
                entity,
                p: impact.start.translation.as_dvec3(),
                v: initial.linear.as_dvec3(),
                w: initial.angular.as_dvec3(),
                angle: DVec3::ZERO,
                contacted: false,
                landing: None,
                departure: None,
            }
        })
        .collect::<Vec<_>>();
    let d = 2. * r as f64;
    swept_hits(&bodies, d, &mut impacted);
    if impacted.is_empty() && pending.is_empty() {
        return;
    }
    bodies.sort_unstable_by_key(|b| &balls.get(b.entity).unwrap().1.id);
    // Bound relative travel using kinetic energy plus any spring energy
    // carried across the tick boundary. Both are divided by m/2.
    let energy = bodies
        .iter()
        .map(|b| b.v.length_squared() + 0.4 * (r as f64).powi(2) * b.w.length_squared())
        .sum::<f64>()
        + pending.values().sum::<f64>();
    let reach = DT as f64 * (2. * energy).sqrt() + 0.0005;
    let range_sq = (d + reach).powi(2);
    for mut members in connected_groups(&bodies, range_sq) {
        let ongoing = members
            .iter()
            .any(|b| pending.keys().any(|&(a, _)| a == b.entity));
        if !ongoing && (members.len() < 3 || !members.iter().any(|b| impacted.contains(&b.entity)))
        {
            continue;
        }
        // A cushion can supply an external impulse. Keep the complete
        // coupled Rapier result if any member can reach a rail this step.
        let spec = &table.setup.table;
        if members.iter().any(|b| {
            rail_hits.contains(&b.entity)
                || b.p.x.abs() + r as f64 + reach >= 0.5 * spec.length_m as f64
                || b.p.z.abs() + r as f64 + reach >= 0.5 * spec.width_m as f64
        }) {
            continue;
        }
        let mut pairs = Vec::new();
        for (i, a) in members.iter().enumerate() {
            for (j, b) in members.iter().enumerate().skip(i + 1) {
                if a.p.distance_squared(b.p) <= range_sq {
                    pairs.push(Pair {
                        i,
                        j,
                        touching: pending.contains_key(&(a.entity, b.entity)),
                        start: None,
                        outgoing: [Vec3::ZERO; 2],
                        impulse: 0.,
                    });
                }
            }
        }
        let k = stiffness_per_mass(&table.setup);
        integrate(&mut members, &mut pairs, &table.setup, k);
        let tick = state.tick;
        for pair in &pairs {
            let (a, b) = (members[pair.i].entity, members[pair.j].entity);
            if pair.touching {
                let compression = (d - members[pair.i].p.distance(members[pair.j].p)).max(0.);
                compressed.insert((a, b), 0.8 * k * compression.powf(2.5));
            }
            if let Some(start) = &pair.start {
                let [(_, one, ..), (_, two, ..)] = balls.get_many([a, b]).unwrap();
                state.facts.push(ShotFact {
                    tick,
                    kind: ball_contact(&one.id, &two.id),
                });
                let (from, to, side) = if two.cue
                    || (!one.cue
                        && start.incoming[1].length_squared() > start.incoming[0].length_squared())
                {
                    (two, one, 1)
                } else {
                    (one, two, 0)
                };
                state.impacts.push(Impact {
                    tick,
                    time_in_tick: start.at,
                    ball: from.id.clone(),
                    kind: ImpactKind::Ball(to.id.clone()),
                    position: start.positions[side],
                    incoming: start.incoming[side],
                    outgoing: pair.outgoing[side],
                    impulse_ns: pair.impulse as f32 * table.setup.table.ball_mass_kg,
                });
            }
        }
        for b in &members {
            let (_, _, mut impact, mut pose, mut velocity) = balls.get_mut(b.entity).unwrap();
            impact.coupled = true;
            if b.contacted {
                impact.sliding = false;
                impact.free_end = None;
                impact.landing = b.landing;
                if impact.support != Support::Air && b.p.y > r as f64 {
                    impact.departure = b.departure;
                }
                impact.end_support = if b.p.y > r as f64 || b.v.y != 0. {
                    Support::Air
                } else {
                    Support::Cloth
                };
            }
            pose.translation = b.p.as_vec3();
            pose.rotation =
                (Quat::from_scaled_axis(b.angle.as_vec3()) * impact.start.rotation).normalize();
            velocity.linear = b.v.as_vec3();
            velocity.angular = b.w.as_vec3();
        }
    }
    state.compression_j =
        0.5 * table.setup.table.ball_mass_kg as f64 * compressed.values().sum::<f64>();
}

fn swept_hits(bodies: &[Sphere], d: f64, impacted: &mut BTreeSet<Entity>) {
    // The last few microns before a hit can fall past the last discrete
    // sample. Catch that sweep even when Rapier has not reported a hit yet.
    let dt = DT as f64;
    for (i, a) in bodies.iter().enumerate() {
        for b in &bodies[i + 1..] {
            let dv = a.v - b.v;
            let p = b.p - a.p;
            let closing = p.dot(dv);
            if closing > 0.
                && (p - dv * (closing / dv.length_squared()).min(dt)).length_squared() <= d * d
            {
                impacted.extend([a.entity, b.entity]);
            }
        }
    }
}

/// Disjoint sets of balls which could exchange momentum during this tick.
/// Keep a stable order inside each set, including when bodies were re-spawned.
fn connected_groups(bodies: &[Sphere], range_sq: f64) -> Vec<Vec<Sphere>> {
    let mut groups = Vec::new();
    let mut unseen = (0..bodies.len()).collect::<BTreeSet<_>>();
    while let Some(seed) = unseen.pop_first() {
        let mut group = vec![seed];
        let mut row = 0;
        while row < group.len() {
            let a = bodies[group[row]];
            unseen.retain(|&i| {
                if a.p.distance_squared(bodies[i].p) > range_sq {
                    return true;
                }
                group.push(i);
                false
            });
            row += 1;
        }
        if group.len() >= 2 {
            group.sort_unstable();
            groups.push(group.into_iter().map(|i| bodies[i]).collect());
        }
    }
    groups
}

// For two identical phenolic spheres K = (2/3) E sqrt(R/2) / (1-nu²).
// Material data and Hertz exponent from doi:10.1007/s11071-021-07117-4.
fn stiffness_per_mass(setup: &Setup) -> f64 {
    let r = setup.table.ball_radius_m as f64;
    (2. / 3.) * 3.8e9 * (r * 0.5).sqrt()
        / ((1. - 0.375_f64.powi(2)) * setup.table.ball_mass_kg as f64)
}

// Use a stiffer loading than unloading branch. At constant restitution
// the area under the unloading curve is e² times the stored work.
fn integrate(balls: &mut [Sphere], pairs: &mut [Pair], setup: &Setup, k: f64) {
    let r = setup.table.ball_radius_m as f64;
    let cloth = &setup.cloth;
    // Half drift, simultaneous impulse, half drift. Work in f64 because the
    // compression increments are much smaller than the world coordinates.
    let steps = (DT as f64 / 0.000005).ceil() as usize;
    let h = DT as f64 / steps as f64;
    let mut changes = vec![(DVec3::ZERO, DVec3::ZERO); balls.len()];
    for step in 0..steps {
        for b in &mut *balls {
            b.p += b.v * (h * 0.5);
            b.angle += b.w * (h * 0.5);
        }
        changes.fill((DVec3::ZERO, DVec3::ZERO));
        for pair in &mut *pairs {
            let (i, j) = (pair.i, pair.j);
            let separation = balls[j].p - balls[i].p;
            let distance_sq = separation.length_squared();
            if distance_sq >= 4. * r * r {
                pair.touching = false;
                continue;
            }
            balls[i].contacted = true;
            balls[j].contacted = true;
            let (a, b) = (&balls[i], &balls[j]);
            let distance = distance_sq.sqrt();
            let compression = 2. * r - distance;
            if !pair.touching && pair.start.is_none() {
                pair.start = Some(Start {
                    at: ((step as f64 + 0.5) * h) as f32,
                    positions: [a.p.as_vec3(), b.p.as_vec3()],
                    incoming: [a.v.as_vec3(), b.v.as_vec3()],
                });
            }
            pair.touching = true;
            let n = separation / distance;
            let relative = a.v - b.v;
            let closing = relative.dot(n);
            let loading = k * compression * compression.sqrt();
            let mut impulse = loading * h;
            if closing < 0. {
                // Reconstruct an equivalent incident speed from the
                // relative kinetic energy plus the Hertz spring energy
                // (2/5) K δ^(5/2), for reduced mass m/2.
                let speed = (closing * closing + 1.6 * loading * compression).sqrt();
                let e = ball_restitution(cloth, speed as f32) as f64;
                impulse *= e * e;
            }
            let surface = relative + (a.w + b.w).cross(n * r);
            let slip = surface - n * surface.dot(n);
            let friction = ball_grip(cloth, slip.length() as f32) as f64;
            let tangent = (slip / 7.).clamp_length_max(impulse * friction);
            pair.impulse += impulse;
            let delta = n * impulse + tangent;
            let spin = tangent.cross(n) * (2.5 / r);
            changes[i].0 -= delta;
            changes[j].0 += delta;
            changes[i].1 += spin;
            changes[j].1 += spin;
        }
        for (ball, (dv, dw)) in balls.iter_mut().zip(&changes) {
            let airborne = ball.p.y > r + 1e-9 || ball.v.y != 0.;
            ball.v += *dv;
            ball.w += *dw;
            if airborne {
                ball.v.y -= GRAVITY as f64 * h;
            }
            // Report velocity at release, after the last force in the
            // contact wave. A tick-end velocity already includes gravity.
            if *dv != DVec3::ZERO && ball.v.y > 0. {
                ball.departure = Some(Departure {
                    at: ((step as f64 + 0.5) * h) as f32,
                    p: ball.p.as_vec3(),
                    velocity: ball.v.as_vec3(),
                });
            }
            ball.p += ball.v * (h * 0.5);
            ball.angle += ball.w * (h * 0.5);
            // Solve slate support once after summing all incident impulses.
            // Never clamp an outward impulse while contact is still loading.
            if ball.p.y <= r && ball.v.y < 0. {
                ball.p.y = r;
                ball.departure = None;
                let before = ball.v;
                let up = -ball.v.y * cloth.bed_restitution as f64;
                ball.v.y = if airborne && flight::rises(up as f32) {
                    up
                } else {
                    0.
                };
                let arm = -DVec3::Y * r;
                let slip = (ball.v + ball.w.cross(arm)).with_y(0.);
                let drag = (-slip * (2. / 7.))
                    .clamp_length_max(cloth.bed_friction as f64 * (ball.v.y - before.y));
                ball.v += drag;
                ball.w += arm.cross(drag) * (2.5 / (r * r));
                if airborne && ball.landing.is_none() {
                    ball.landing = Some(Landing {
                        at: (step as f64 * h) as f32,
                        p: ball.p.as_vec3(),
                        before: before.as_vec3(),
                        after: ball.v.as_vec3(),
                        support: Support::Cloth,
                    });
                }
            }
        }
        // Snapshot separation velocities before gravity and any later
        // collisions on the remaining part of the 240 Hz tick.
        for pair in pairs.iter_mut().filter(|p| p.touching && p.start.is_some()) {
            pair.outgoing = [balls[pair.i].v.as_vec3(), balls[pair.j].v.as_vec3()];
        }
    }
    for ball in balls {
        if ball.p.y - r + ball.v.y.max(0.).powi(2) / (2. * GRAVITY as f64) < MIN_HOP_M as f64
            && !flight::rises(-ball.v.y as f32)
        {
            ball.p.y = r;
            ball.v.y = 0.;
        }
    }
}
