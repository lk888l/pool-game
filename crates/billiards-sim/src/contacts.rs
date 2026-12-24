//! Reconstruct exact first contact for a single pair. A whole group that
//! simultaneously hits rubber and other balls keeps Rapier's coupled result.
use super::*;

type Body<'a> = (
    Entity,
    &'a Ball,
    &'a mut ImpactState,
    &'a mut Velocity,
    &'a mut Transform,
);

fn first_pair(
    a: &ImpactState,
    b: &ImpactState,
    setup: &Setup,
    geometry: &TableGeometry,
) -> Option<PairHit> {
    let d = 2. * setup.table.ball_radius_m;
    let delta = b.start.translation - a.start.translation;
    let approach = a.incoming.linear - b.incoming.linear;
    if a.support != Support::Air && b.support != Support::Air {
        let (time, normal) = sphere_touch(delta, approach, d)?;
        if !(-DT / SUBSTEPS as f32 - 1e-6..=DT + 1e-6).contains(&time) {
            return None;
        }
        let time = time.min(DT);
        return pair(
            time,
            normal,
            a.sample(time, setup, geometry),
            b.sample(time, setup, geometry),
            setup,
            geometry,
        );
    }
    swept_pair(
        0.,
        delta,
        |t| (a.sample(t, setup, geometry), b.sample(t, setup, geometry)),
        setup,
        geometry,
    )
}

fn swept_pair(
    start: f32,
    mut separation: Vec3,
    sample: impl Fn(f32) -> (Step, Step),
    setup: &Setup,
    geometry: &TableGeometry,
) -> Option<PairHit> {
    // Split a curved sweep into 1/1920 s chords (max gravity sag 0.34 µm).
    // Sample the velocities at contact, not at the middle of the tick.
    let d = 2. * setup.table.ball_radius_m;
    let dt = (DT - start) / SUBSTEPS as f32;
    if dt <= 0. {
        return None;
    }
    for i in 0..SUBSTEPS {
        let t = start + i as f32 * dt;
        let (a, b) = sample(t + dt);
        let next = b.pose.translation - a.pose.translation;
        let dv = (separation - next) / dt;
        if let Some((at, _)) = sphere_touch(separation, dv, d)
            && (-dt..=dt + 1e-6).contains(&at)
        {
            let time = (t + at).clamp(start, DT);
            let (first, second) = sample(time);
            let n = (second.pose.translation - first.pose.translation).try_normalize()?;
            return pair(time, n, first, second, setup, geometry);
        }
        separation = next;
    }
    None
}

fn after_rail(
    hit: &cushion::Hit,
    other: &ImpactState,
    setup: &Setup,
    geometry: &TableGeometry,
) -> Option<PairHit> {
    let start = hit.at.max(0.);
    let reach = 2. * setup.table.ball_radius_m
        + (hit.exit.v.linear.length() + other.initial.linear.length() + GRAVITY * DT) * DT;
    if other
        .start
        .translation
        .distance_squared(hit.exit.pose.translation)
        > reach * reach
    {
        return None;
    }
    let sample = |t| {
        let mut step = hit.exit;
        step.after_contact_until(setup, geometry, hit.at, t);
        (step, other.sample(t, setup, geometry))
    };
    let (a, b) = sample(start);
    swept_pair(
        start,
        b.pose.translation - a.pose.translation,
        sample,
        setup,
        geometry,
    )
}

struct PairHit {
    one: Step,
    two: Step,
    at: f32,
    impulse: f32,
    p: Vec3,
    before: Vec3,
    after: Vec3,
}

fn pair(
    at: f32,
    n: Vec3,
    mut one: Step,
    mut two: Step,
    setup: &Setup,
    geometry: &TableGeometry,
) -> Option<PairHit> {
    let r = setup.table.ball_radius_m;
    let before = one.v.linear;
    let approach = before - two.v.linear;
    let closing = approach.dot(n);
    if closing <= 0. {
        return None;
    }
    let normal_speed = 0.5 * closing * (1. + ball_restitution(&setup.cloth, closing));
    let relative = approach + (one.v.angular + two.v.angular).cross(n * r);
    let slip = relative.reject_from_normalized(n);
    let limit = normal_speed * ball_grip(&setup.cloth, slip.length());
    // Both linear and angular effects of the same tangential impulse are
    // required. The slate reacts only after resolving the two spheres.
    let tangent = (slip / 7.).clamp_length_max(limit);
    let delta = n * normal_speed + tangent;
    let spin = tangent.cross(n) * (2.5 / r);
    one.v.linear -= delta;
    two.v.linear += delta;
    one.v.angular += spin;
    two.v.angular += spin;
    let p = one.pose.translation;
    let after = one.v.linear;
    one.after_contact(setup, geometry, at);
    two.after_contact(setup, geometry, at);
    Some(PairHit {
        one,
        two,
        at,
        impulse: normal_speed,
        p,
        before,
        after,
    })
}

pub(super) fn resolve(
    table: Option<Res<ActiveTable>>,
    mut state: ResMut<SimState>,
    rails: Query<(Entity, &Rail, &Collider)>,
    mut events: MessageReader<ContactForceEvent>,
    mut balls: Query<Body>,
) {
    let Some(table) = table else { return };
    let setup = &table.setup;
    let state = &mut *state;
    let Some((geometry, _)) = &state.bed else {
        return;
    };
    let tick = state.tick;
    let mass = setup.table.ball_mass_kg;
    if !state.cloth_moving {
        events.clear();
        return;
    }
    // Rapier can warm-start a pair in the prediction margin one substep
    // early or keep sending a tiny residual force after it has separated.
    // Match isolated spheres by their geometric sweep on this tick. A change
    // to Rapier's handle order on re-rack must not change their collision.
    let mut partners = BTreeMap::<Entity, usize>::new();
    let mut pairs = Vec::new();
    let mut bodies = balls
        .iter()
        .filter(|(_, _, hit, ..)| !hit.coupled)
        .map(|(id, ball, hit, ..)| (id, ball, hit))
        .collect::<Vec<_>>();
    bodies.sort_unstable_by_key(|(_, ball, _)| (!ball.cue, &ball.id));
    for (i, &(a, _, x)) in bodies.iter().enumerate() {
        for &(b, _, y) in &bodies[i + 1..] {
            let reach = 2. * setup.table.ball_radius_m
                + (x.initial.linear.length() + y.initial.linear.length() + GRAVITY * DT) * DT;
            if x.start.translation.distance_squared(y.start.translation) <= reach * reach
                && let Some(hit) = first_pair(x, y, setup, geometry)
            {
                *partners.entry(a).or_default() += 1;
                *partners.entry(b).or_default() += 1;
                pairs.push((a, b, hit, false));
            }
        }
    }
    let mut rail_hits = BTreeMap::new();
    for event in events.read() {
        let (a, b) = if rails.contains(event.collider1) {
            (event.collider2, event.collider1)
        } else if rails.contains(event.collider2) {
            (event.collider1, event.collider2)
        } else {
            continue;
        };
        if let Ok((_, _, impact, ..)) = balls.get(a)
            && !impact.coupled
            && !rail_hits.contains_key(&(a, b))
        {
            let (_, rail, shape) = rails.get(b).unwrap();
            let profile = &geometry.rails[rail.1];
            let solution = cushion::rebound(impact, profile, shape, geometry, setup);
            if solution.is_some() || partners.contains_key(&a) {
                *partners.entry(a).or_default() += 1;
                rail_hits.insert(
                    (a, b),
                    (event.total_force_magnitude * DT / SUBSTEPS as f32, solution),
                );
            }
        }
    }
    // A landing can kink the path enough for a straight substep to miss
    // the rubber or to detect it one tick later. Restrict extra mesh queries
    // to the short list of rails the ball could actually reach.
    for &(a, _, impact) in &bodies {
        if impact.support != Support::Air {
            continue;
        }
        let p = impact.start.translation;
        let reach =
            setup.table.ball_radius_m + (impact.initial.linear.length() + GRAVITY * DT) * DT;
        if p.y > reach + billiards_domain::rail_height(setup.table.ball_radius_m)
            || (p.x.abs() + reach < setup.table.length_m * 0.5
                && p.z.abs() + reach < setup.table.width_m * 0.5)
        {
            continue;
        }
        for (b, rail, shape) in &rails {
            if !rail_hits.contains_key(&(a, b))
                && shape
                    .project_point_with_max_dist(Vec3::ZERO, Quat::IDENTITY, p, false, reach)
                    .is_some()
                && let Some(solution) =
                    cushion::rebound(impact, &geometry.rails[rail.1], shape, geometry, setup)
            {
                *partners.entry(a).or_default() += 1;
                rail_hits.insert((a, b), (solution.1.impulse * mass, Some(solution)));
            }
        }
    }
    // The incoming sweep cannot see a ball behind a rebounding one. Check
    // the remaining fraction of the tick before an isolated rail correction
    // can overwrite the second collision. Leave simultaneous groups coupled.
    let outgoing = pairs.len();
    for (&(a, _), (_, solution)) in &rail_hits {
        let Some((_, rail)) = solution else { continue };
        if partners[&a] != 1 {
            continue;
        }
        let next = bodies
            .iter()
            .filter(|(b, ..)| !partners.contains_key(b))
            .filter_map(|&(b, _, other)| {
                after_rail(rail, other, setup, geometry).map(|hit| (b, hit))
            })
            .min_by(|x, y| x.1.at.total_cmp(&y.1.at));
        if let Some((b, hit)) = next {
            pairs.push((a, b, hit, true));
        }
    }
    // Count after collecting: two rebounds reaching the same ball must
    // stay coupled regardless of which rail event was reported first.
    for &(a, b, ..) in &pairs[outgoing..] {
        *partners.entry(a).or_default() += 1;
        *partners.entry(b).or_default() += 1;
    }
    for (a, b, hit, follows_rail) in pairs {
        let Ok(
            [
                (_, one, mut x, mut va, mut pa),
                (_, two, mut y, mut vb, mut pb),
            ],
        ) = balls.get_many_mut([a, b])
        else {
            continue;
        };
        let isolated = partners[&a] == 1 + usize::from(follows_rail) && partners[&b] == 1;
        if isolated {
            x.finish(hit.one, &mut pa, &mut va);
            y.finish(hit.two, &mut pb, &mut vb);
            x.corrected = true;
            y.corrected = true;
        }
        x.sliding = false;
        y.sliding = false;
        state.facts.push(ShotFact {
            tick,
            kind: ball_contact(&one.id, &two.id),
        });
        state.impacts.push(Impact {
            tick,
            time_in_tick: hit.at.max(0.),
            ball: one.id.clone(),
            kind: ImpactKind::Ball(two.id.clone()),
            position: hit.p,
            incoming: hit.before,
            outgoing: if isolated { hit.after } else { va.linear },
            impulse_ns: hit.impulse * mass,
        });
    }
    for ((a, b), (estimated_impulse, solution)) in rail_hits {
        let (_, rail, _) = rails.get(b).unwrap();
        let Ok((_, ball, mut impact, mut v, mut pose)) = balls.get_mut(a) else {
            continue;
        };
        let mut contact = Impact {
            tick,
            time_in_tick: 0.,
            ball: ball.id.clone(),
            kind: ImpactKind::Cushion,
            position: pose.translation,
            incoming: impact.incoming.linear,
            outgoing: v.linear,
            impulse_ns: estimated_impulse,
        };
        if (partners[&a] == 1 || impact.corrected)
            && let Some((end, hit)) = solution
        {
            contact.time_in_tick = hit.at.max(0.);
            contact.position = hit.exit.pose.translation;
            contact.incoming = hit.before;
            contact.outgoing = hit.exit.v.linear;
            contact.impulse_ns = hit.impulse * mass;
            if hit.jaw {
                contact.kind = ImpactKind::Jaw;
            }
            // A later ball contact has already advanced the outgoing path.
            if !impact.corrected {
                impact.finish(end, &mut pose, &mut v);
                impact.corrected = true;
            }
        }
        let kind = FactKind::RailContact {
            ball: ball.id.clone(),
            rail: rail.0.clone(),
        };
        state.facts.push(ShotFact { tick, kind });
        state.impacts.push(contact);
    }
    // Multiple contacts or a persistent contact: keep Rapier's joint solve.
    // Its sweep used mean flight velocity, so finish the other half of gravity
    // and enforce unilateral support once, without rail or pair re-correction.
    for (id, _) in partners {
        let Ok((_, _, mut impact, mut v, mut pose)) = balls.get_mut(id) else {
            continue;
        };
        if impact.corrected || impact.coupled {
            continue;
        }
        let mut end = Step::new(*pose, *v, impact.support);
        if impact.support == Support::Air {
            end.v.linear.y -= 0.5 * GRAVITY * DT;
        }
        end.after_contact(setup, geometry, DT);
        impact.finish(end, &mut pose, &mut v);
    }
}
