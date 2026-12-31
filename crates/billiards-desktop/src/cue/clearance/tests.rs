use super::*;
use billiards_domain::{DEFAULT_ELEVATION_RAD, nose_rows};
use std::sync::OnceLock;

fn deck() -> &'static Deck {
    static DECK: OnceLock<Deck> = OnceLock::new();
    DECK.get_or_init(|| {
        let table = ron::from_str(include_str!(
            "../../../../../assets/tables/chinese-nine-foot.ron"
        ))
        .unwrap();
        Deck::new(&table)
    })
}

fn from_rail(kind: CueKind, distance: f32) -> Address {
    let t = &deck().table;
    Address {
        origin: Vec3::new(
            distance - t.length_m * 0.5,
            t.height_m + t.ball_radius_m,
            0.,
        ),
        direction: Vec3::X,
        kind,
        requested: CueAim {
            tip: CueTipOffset::CENTER,
            angle: DEFAULT_ELEVATION_RAD,
        },
    }
}

/// Independent side view at a straight cushion. Project the cloth profile
/// onto the shaft normal and compare it with the taper at that depth.
fn rail_gap(a: Address, aim: CueAim) -> f32 {
    let t = &deck().table;
    let line = CueLine::new(a.direction, t.ball_radius_m, aim.tip, a.kind, aim.angle);
    let axis = line.axis.xy();
    let up = Vec2::new(-axis.y, axis.x).normalize();
    let apex = a.origin + line.apex(0.);
    nose_rows(t.ball_radius_m)
        .into_iter()
        .filter_map(|(x, y)| {
            let p = Vec3::new(-t.length_m * 0.5 - x, t.height_m + y, 0.) - apex;
            let z = -p.xy().dot(axis) / axis.length_squared();
            let r = crate::cue::shaft_radius_at(a.kind, z)?;
            Some(-p.xy().dot(up) - r)
        })
        .fold(f32::INFINITY, f32::min)
}

#[test]
fn snooker_pressure_fits_the_gap_to_an_obstructing_ball_on_the_entire_draw() {
    let d = deck();
    let a = from_rail(CueKind::Snooker, 1.);
    let r = d.table.ball_radius_m;
    let aim = a.requested;
    let line = CueLine::new(a.direction, r, aim.tip, a.kind, aim.angle);
    let up = a.direction.cross(Vec3::Y).cross(line.axis);
    let limit = SnookerFlex::MAX_M;
    assert_eq!(d.flex_room(a, aim, &[], limit), limit);
    let peak = line.bridge_depth() + bending::FRONT_M;
    let taper = crate::cue::shaft_radius_at(a.kind, peak).unwrap();
    for room in [0.00005, 0.0015, 0.0035, 0.0065] {
        let ball = a.origin + line.apex(-peak) - up * (r + MARGIN + taper + room);
        assert_eq!(d.solve(a, &[ball]), Some(aim));
        let allowed = d.flex_room(a, aim, &[ball], limit);
        assert!(
            (allowed - room.min(limit)).abs() < 0.00001,
            "{allowed} vs {room}"
        );
        // Sample rings and the interpolated edges, including a draw that
        // pulls the whole front of the cue behind the virtual bridge.
        for step in 0..=50 {
            let gap = (a.kind.backswing_m() + ADDRESS_GAP_M) * step as f32 / 50.;
            let bend = bending::ShaftBend::new(&line, -gap, allowed, 0.);
            let ash = d.profiles[&a.kind]
                .iter()
                .find(|p| p.is_snooker_shaft(a.kind))
                .unwrap();
            for i in 0..=4 * bending::RINGS {
                let t = i as f32 / (4 * bending::RINGS) as f32;
                let depth = ash.start.lerp(ash.end, t);
                let radius = ash.radius.lerp(ash.bottom, t);
                let surface = a.origin + line.apex(-gap - depth) - up * (radius + bend.at(depth).0);
                assert!(surface.distance(ball) - r >= MARGIN - 1e-6);
            }
        }
    }
}

#[test]
fn snooker_side_swing_is_limited_by_the_front_ball_and_cushion_only() {
    let d = deck();
    let r = d.table.ball_radius_m;
    let line = CueLine::new(Vec3::X, r, CueTipOffset::CENTER, CueKind::Snooker, 0.);
    let apex = Vec3::new(-0.40, d.table.height_m + r, 0.);
    assert_eq!(d.follow_room(apex, line.axis), MAX_TRAVEL_M);
    let ash = d.profiles[&line.kind]
        .iter()
        .find(|s| s.is_snooker_shaft(line.kind))
        .unwrap();
    let taper = |depth| {
        ash.radius
            .lerp(ash.bottom, (depth - ash.start) / (ash.end - ash.start))
    };
    for sign in [-1., 1.] {
        let offset = sign * 0.0026;
        let side = Vec3::Z * sign;
        let bend = ShaftBend::new(&line, 0., 0., offset);
        let room = |tip, balls: &[Vec3]| d.side_room(tip, line.axis, bend, balls.iter().copied());
        assert_eq!(room(apex, &[]), offset);
        let behind = apex - line.axis * (bend.bridge + 0.10);
        assert_eq!(room(apex, &[behind]), offset);
        let at_rail = apex + side * (0.5 * d.table.width_m - 0.007);
        let reduced = room(at_rail, &[]) * sign;
        assert!(reduced > 0. && reduced < offset.abs(), "rail {reduced}");
        for depth in [0.008, 0.065, 0.12] {
            let radius = crate::cue::shaft_radius_at(line.kind, depth).unwrap();
            let center = apex - line.axis * depth;
            let across = side * (r + MARGIN + radius + 0.00055);
            assert_eq!(room(apex, &[center - across]), offset);
            let block = center + across;
            let allowed = room(apex, &[block]);
            assert!(
                allowed * sign > 0. && allowed.abs() < offset.abs(),
                "{depth}: {allowed}"
            );
            let curve = ShaftBend::new(&line, 0., 0., allowed);
            for i in 0..=400 {
                let z = ash.start.lerp(curve.bridge, i as f32 / 400.);
                let surface = apex - line.axis * z + side * (taper(z) + curve.side_at(z).0.abs());
                assert!(surface.distance(block) >= r + MARGIN - 1e-6);
            }
            // Even when normal follow-through has reached the ball, do
            // not add any new motion through it.
            assert_eq!(room(apex, &[center + side * (r + radius)]), 0.);
            assert_eq!(room(apex, &[center - side * (r + radius)]), offset);
        }
    }
}

#[test]
fn snooker_pressure_near_the_rail_keeps_the_resolved_line_and_the_margin() {
    let d = deck();
    let mut restricted = 0;
    for cm in 12..=80 {
        let mut a = from_rail(CueKind::Snooker, cm as f32 * 0.01);
        a.requested.tip.height = -0.4;
        let aim = d.solve(a, &[]).unwrap();
        let line = CueLine::new(
            a.direction,
            d.table.ball_radius_m,
            aim.tip,
            a.kind,
            aim.angle,
        );
        let amount = d.flex_room(a, aim, &[], 0.006);
        restricted += usize::from(amount < 0.006);
        for gap in [0., 0.01, 0.04, 0.08, 0.18, 0.32, 0.459] {
            let curve = bending::ShaftBend::new(&line, -gap, amount, 0.);
            let apex = a.origin + line.apex(-gap);
            for (x, y) in nose_rows(d.table.ball_radius_m) {
                let point = Vec3::new(-d.table.length_m * 0.5 - x, d.table.height_m + y, 0.) - apex;
                let depth = -point.dot(line.axis);
                let Some(radius) = crate::cue::shaft_radius_at(a.kind, depth) else {
                    continue;
                };
                let height = -point.dot(Vec3::Z.cross(line.axis));
                let room = height - radius - curve.at(depth).0;
                assert!(
                    room >= MARGIN - 1e-5,
                    "rail {cm} cm gap {gap} m clearance {room} m"
                );
            }
        }
    }
    assert!(restricted > 0 && restricted < 69, "{restricted}");
}

#[test]
fn straight_rail_keeps_centre_then_lifts_the_tip_at_seven_degrees() {
    let d = deck();
    for kind in CueKind::PLAYABLE {
        let mut previous = from_rail(kind, 0.35).requested;
        for distance in [
            0.35,
            0.24,
            0.20,
            0.16,
            0.13,
            0.11,
            0.08,
            0.04,
            d.table.ball_radius_m,
        ] {
            let a = from_rail(kind, distance);
            let aim = d.solve(a, &[]).unwrap();
            let gap = rail_gap(a, aim);
            assert!(aim.angle >= previous.angle && aim.tip.height >= previous.tip.height);
            assert!(aim.tip.side == 0. && aim.tip.is_valid());
            if distance == 0.35 {
                assert_eq!(aim, a.requested);
            } else if rail_gap(
                a,
                CueAim {
                    angle: LIFT_LIMIT,
                    ..a.requested
                },
            ) >= MARGIN
            {
                assert!((DEFAULT_ELEVATION_RAD..=LIFT_LIMIT).contains(&aim.angle));
                if distance <= 0.20 {
                    assert!(aim.angle > DEFAULT_ELEVATION_RAD);
                }
                assert_eq!(aim.tip, CueTipOffset::CENTER);
            } else {
                assert_eq!(aim.angle, LIFT_LIMIT);
                assert!(aim.tip.height > 0.);
            }
            assert!(gap > MARGIN - 0.00001, "{gap}");
            if aim != a.requested {
                assert!(gap < MARGIN + 0.00003, "{gap}");
            }
            if kind == CueKind::Snooker && distance == d.table.ball_radius_m {
                assert!((aim.tip.height - 0.28).abs() < 0.01);
            }
            previous = aim;
        }
    }
}

#[test]
fn turning_away_from_a_straight_rail_brings_the_contact_down_continuously() {
    let d = deck();
    let mut a = from_rail(CueKind::Snooker, 0.05);
    let mut previous = d.solve(a, &[]).unwrap();
    for degrees in 0..=78 {
        let (sin, cos) = (degrees as f32).to_radians().sin_cos();
        a.direction = Vec3::new(cos, 0., sin);
        let aim = d.solve(a, &[]).unwrap();
        let gap = rail_gap(a, aim);
        assert!(gap > MARGIN - 0.00001, "{degrees}°, {aim:?}, {gap}");
        if aim != a.requested {
            assert!(gap < MARGIN + 0.00003, "{degrees}°, {aim:?}, {gap}");
        }
        assert!(aim.tip.height <= previous.tip.height && aim.angle <= previous.angle);
        previous = aim;
    }
    assert_eq!(previous, a.requested);
}

#[test]
fn a_low_contact_can_pass_between_the_rail_and_a_grazing_ball_before_seven_degrees() {
    let d = deck();
    let mut a = from_rail(CueKind::Snooker, 0.36);
    a.requested.tip.height = -0.45;
    let grazing = [a.origin + Vec3::new(-0.095, 0., 0.0333)];
    let rail = d.solve(a, &[]).unwrap();
    assert!(rail.angle > a.requested.angle && rail.angle < LIFT_LIMIT);
    assert_eq!(d.blocking_ball(a, &grazing, rail), None);
    // At 7° the low shaft is closer to the side ball's equator. Checking
    // only the far endpoint of this stage would unnecessarily lose the draw.
    assert!(
        d.blocking_ball(
            a,
            &grazing,
            CueAim {
                angle: LIFT_LIMIT,
                ..rail
            }
        )
        .is_some()
    );
    assert_eq!(d.solve(a, &grazing), Some(rail));
}

#[test]
fn a_nearby_ball_can_exhaust_the_follow_limit_without_consuming_english() {
    let d = deck();
    let r = d.table.ball_radius_m;
    for kind in CueKind::PLAYABLE {
        let mut a = from_rail(kind, 1.);
        let behind = |distance| [a.origin - Vec3::X * distance];
        let middle = d.solve(a, &behind(0.21)).unwrap();
        assert_eq!(middle.angle, LIFT_LIMIT);
        assert!((0.1..0.4).contains(&middle.tip.height));
        let touching = behind(2. * r);
        let close = d.solve(a, &touching).unwrap();
        assert_eq!(close.tip.height, CueTipOffset::MAX_RADIUS);
        assert!((14.9..15.7).contains(&close.angle.to_degrees()));
        for side in [-0.5, -0.3, 0.3, 0.5] {
            a.requested.tip.side = side;
            let aim = d.solve(a, &touching).unwrap();
            assert_eq!(aim.tip.side, side);
            assert!(aim.tip.is_valid() && (aim.tip.side.hypot(aim.tip.height) - 0.5).abs() < 1e-6);
            assert!(aim.angle > LIFT_LIMIT);
            assert_eq!(d.solve(a, &[]), Some(a.requested));
        }
    }
}

#[test]
fn aiming_across_an_open_mouth_clears_the_jaws_but_respects_the_rear_lip() {
    let d = deck();
    let t = &d.table;
    let mut a = from_rail(CueKind::Snooker, t.ball_radius_m);
    let direct = d.solve(a, &[]).unwrap();
    a.origin.x = 0.;
    a.origin.z = -t.width_m * 0.5 + t.ball_radius_m;
    a.direction = Vec3::Z;
    let side = d.solve(a, &[]).unwrap();
    assert!((DEFAULT_ELEVATION_RAD..LIFT_LIMIT).contains(&side.angle));
    assert!(side.angle > DEFAULT_ELEVATION_RAD);
    assert_eq!(side.tip, CueTipOffset::CENTER);
    // The identical distance to the nominal nose is quite different
    // at a rounded jaw, and different again along the straight cushion.
    a.origin.x = 0.065;
    let jaw = d.solve(a, &[]).unwrap();
    assert!(jaw.tip.height > side.tip.height && jaw.tip.height < direct.tip.height);
    a.origin.x = -t.length_m * 0.5 + t.ball_radius_m;
    a.direction = (Vec3::X + Vec3::Z).normalize();
    let corner = d.solve(a, &[]).unwrap();
    assert!(corner.tip.height < direct.tip.height);
    assert!(corner.angle > DEFAULT_ELEVATION_RAD);
    for angle in [0.12_f32, 0.35, 0.785, 1.1, 1.4] {
        a.direction = Vec3::new(angle.cos(), 0., angle.sin());
        let aim = d.solve(a, &[]).unwrap();
        assert!(d.clears_table(a, aim));
        assert!(aim.tip.is_valid() && aim.angle <= LIFT_LIMIT);
    }
}

#[test]
fn every_mouth_and_both_jaws_clear_the_full_surface_without_tangent_plane_pruning() {
    use bevy_rapier3d::parry::query::PointQuery;
    let d = deck();
    for pocket in d.table.geometry().pockets {
        let middle = (pocket.mouth[0] + pocket.mouth[1]) * 0.5;
        let p = middle - pocket.outward * 0.055;
        let inward = Vec3::new(-pocket.outward.x, 0., -pocket.outward.z);
        for (kind, degrees) in CueKind::PLAYABLE
            .into_iter()
            .cycle()
            .zip([0_f32, -28., 28., -42., 42.])
        {
            let mut a = from_rail(kind, 1.);
            a.origin.x = p.x;
            a.origin.z = p.z;
            a.direction = Quat::from_rotation_y(degrees.to_radians()) * inward;
            let aim = d.solve(a, &[]).unwrap();
            // The distance to a triangle along a straight segment is convex.
            // Subtracting the taper's linear radius preserves convexity. The
            // resulting row of spheres encloses every cross-section.
            let mut gap = f32::INFINITY;
            for s in d.sweeps(a, aim) {
                let b = s.bounds();
                let query = BvhNode::leaf(Aabb::new(b.mins - 0.001, b.maxs + 0.001), 0);
                for id in d.index.leaves(|node| node.intersects(&query)) {
                    let tri = &d.triangles[id as usize];
                    let distance = |t| {
                        tri.distance_to_local_point(s.start.lerp(s.end, t), true)
                            - s.piece.radius.lerp(s.piece.bottom, t)
                    };
                    let (mut lo, mut hi) = (0., 1.);
                    for _ in 0..24 {
                        let third = (hi - lo) / 3.;
                        if distance(lo + third) < distance(hi - third) {
                            hi -= third;
                        } else {
                            lo += third;
                        }
                    }
                    gap = gap.min(distance((lo + hi) * 0.5));
                }
            }
            assert!(
                gap >= MARGIN - 0.000001,
                "{:?} {degrees}° {aim:?} {gap}",
                pocket.id
            );
            if aim != a.requested {
                assert!(
                    gap < MARGIN + 0.00003,
                    "{:?} {degrees}° {aim:?} {gap}",
                    pocket.id
                );
            }
        }
    }
}

#[test]
fn a_low_tip_clears_the_cloth_by_the_same_margin_as_the_rail() {
    let d = deck();
    for kind in CueKind::PLAYABLE {
        let mut a = from_rail(kind, 1.);
        a.requested.tip.height = -CueTipOffset::MAX_RADIUS;
        assert_eq!(d.solve(a, &[]), Some(a.requested));
        // Lower the fixture enough to exercise the bed in isolation. Even
        // maximum draw on the standard 57.15 mm ball normally clears it.
        a.origin.y -= 0.008;
        let gap = |aim| {
            d.sweeps(a, aim)
                .map(|s| s.local_support_point(Vec3::NEG_Y).y - d.table.height_m)
                .fold(f32::INFINITY, f32::min)
        };
        assert!(gap(a.requested) < 0.);
        let aim = d.solve(a, &[]).unwrap();
        assert!(
            (gap(aim) - MARGIN).abs() < 0.00002,
            "{kind:?} {aim:?} {}",
            gap(aim)
        );
    }
}

#[test]
fn the_swept_volume_reaches_the_bumper_at_full_draw_plus_the_address_gap() {
    let d = deck();
    for kind in CueKind::PLAYABLE {
        let a = from_rail(kind, 1.);
        let pieces = sections(kind);
        let (last, shaft) = pieces.split_last().unwrap();
        assert!(shaft.iter().all(|p| p.bottom >= p.radius));
        assert!(last.radius >= last.bottom);
        let r = d.table.ball_radius_m;
        let line = CueLine::new(a.direction, r, a.requested.tip, kind, a.requested.angle);
        let butt = a.origin + line.apex(-last.end - kind.backswing_m() - ADDRESS_GAP_M);
        // A synthetic elevated obstacle just beyond the bumper isolates
        // the very last millimetre of the sweep from the rest of the cue.
        let at = |offset| [butt - line.axis * (r + offset)];
        assert!(d.blocking_ball(a, &at(-0.001), a.requested).is_some());
        assert!(d.blocking_ball(a, &at(0.001), a.requested).is_none());
        let front = a.origin + Vec3::X * (2. * r);
        assert_eq!(d.solve(a, &[front]), Some(a.requested));
    }
}

#[test]
fn hand_elevation_and_side_are_preserved_and_unreachable_contacts_fail_closed() {
    let d = deck();
    let mut a = from_rail(CueKind::Snooker, d.table.ball_radius_m);
    a.requested = CueAim {
        tip: CueTipOffset {
            side: 0.2,
            height: -0.3,
        },
        angle: 12_f32.to_radians(),
    };
    let raised = d.solve(a, &[]).unwrap();
    assert_eq!(raised.angle, a.requested.angle);
    assert_eq!(raised.tip.side, a.requested.tip.side);
    assert!(raised.tip.height > 0.);
    a.direction = Vec3::NEG_X;
    assert_eq!(d.solve(a, &[]), Some(a.requested));
    // A forced overlap with a synthetic blocker exercises the no-solution path.
    assert_eq!(d.solve(a, &[a.origin]), None);
}

#[test]
#[ignore = "release measurement for continuous aiming, including dense pocket geometry"]
fn clearance_rotation_cost() {
    let d = deck();
    let table = &d.table;
    let r = table.ball_radius_m;
    for (case, x, z) in [
        ("open", 0., 0.),
        ("rail", r - table.length_m * 0.5, 0.),
        ("jaw", 0.065, r - table.width_m * 0.5),
        ("corner", r - table.length_m * 0.5, r - table.width_m * 0.5),
    ] {
        let mut samples = vec![];
        let mut bends = vec![];
        let mut rebounds = vec![];
        let mut a = from_rail(CueKind::Snooker, 1.);
        a.origin.x = x;
        a.origin.z = z;
        for i in 0..720 {
            let (sin, cos) = (std::f32::consts::TAU * i as f32 / 720.).sin_cos();
            a.direction = Vec3::new(cos, 0., sin);
            let start = std::time::Instant::now();
            let aim = d.solve(a, &[]).unwrap();
            samples.push(start.elapsed().as_secs_f64() * 1e6);
            assert!(aim.angle <= LIFT_LIMIT);
            let start = std::time::Instant::now();
            let allowed = d.flex_room(a, aim, &[], 0.006);
            bends.push(start.elapsed().as_secs_f64() * 1e6);
            assert!((0. ..=0.006).contains(&allowed));
            let line = CueLine::new(a.direction, r, aim.tip, a.kind, aim.angle);
            let start = std::time::Instant::now();
            let room = d.follow_room(a.origin + line.apex(0.), line.axis);
            let advance = room.min(0.02);
            let apex = a.origin + line.apex(advance);
            let bend = ShaftBend::new(&line, advance, -0.001, 0.0026);
            let allowed = d.side_room(apex, line.axis, bend, std::iter::empty());
            rebounds.push(start.elapsed().as_secs_f64() * 1e6);
            assert!((0. ..=MAX_TRAVEL_M).contains(&room));
            assert!((0. ..=bend.side_m).contains(&allowed));
        }
        samples.sort_by(f64::total_cmp);
        bends.sort_by(f64::total_cmp);
        rebounds.sort_by(f64::total_cmp);
        eprintln!(
            "{case} median={:.1} p95={:.1} max={:.1} us",
            samples[360], samples[684], samples[719]
        );
        eprintln!(
            "{case} S flex median={:.1} p95={:.1} max={:.1} us",
            bends[360], bends[684], bends[719]
        );
        eprintln!(
            "{case} side rebound median={:.1} p95={:.1} max={:.1} us",
            rebounds[360], rebounds[684], rebounds[719]
        );
    }
}
