//! Cue clearance for aiming and rendering. Nothing here is added to the physics world.
use super::{CueLine, Finish, Section, ShaftBend, bending, sections};
use crate::{
    controls::ADDRESS_GAP_M,
    delivery::MAX_TRAVEL_M,
    flex::SnookerFlex,
    settings::{CueKind, CueProfile},
    surface,
};
use bevy::prelude::*;
use bevy_rapier3d::parry::{
    bounding_volume::Aabb,
    math::Pose,
    partitioning::{Bvh, BvhBuildStrategy, BvhNode},
    query::{ClosestPoints, details::closest_points_support_map_support_map},
    shape::{SupportMap, Triangle},
};
use billiards_domain::{BallRole, CueTipOffset, MAX_ELEVATION_RAD, TableSpec};
use billiards_game::Session;
use billiards_sim::SimState;
use std::collections::BTreeMap;

const MARGIN: f32 = 0.0002;
// Allow three micrometres for f32 witness error on thin pocket triangles.
const TABLE_MARGIN: f32 = MARGIN + 0.000003;
const LIFT_LIMIT: f32 = 7_f32.to_radians();
const ANGLE_TOLERANCE: f32 = 0.005_f32.to_radians();
const TIP_TOLERANCE_M: f32 = 0.00001;
const MOTION_TOLERANCE_M: f32 = 0.000005;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CueAim {
    pub tip: CueTipOffset,
    pub angle: f32,
}

/// The same setup is used by the live preview and by all strike shortcuts.
#[derive(Clone, Copy, PartialEq)]
struct Address {
    origin: Vec3,
    direction: Vec3,
    kind: CueKind,
    requested: CueAim,
}

#[derive(Resource, Default)]
pub(crate) struct Clearance {
    deck: Option<Deck>,
    balls: Vec<Vec3>,
    last: Option<(Address, Option<CueAim>)>,
}

impl Clearance {
    pub fn resolve(
        &mut self,
        session: &Session,
        sim: &SimState,
        origin: Vec3,
        direction: Vec3,
        kind: CueKind,
        requested: CueAim,
    ) -> Option<CueAim> {
        let setup = session.setup();
        let table = &setup.table;
        if self.deck.as_ref().is_none_or(|d| d.table != *table) {
            self.deck = Some(Deck::new(table));
            self.last = None;
        }
        let address = Address {
            origin,
            direction,
            kind,
            requested,
        };
        // A reset can be followed by a shot before the first new fixed tick.
        // In that case the published poses still describe the previous rack.
        let balls = setup.practice.balls.iter().filter_map(|spec| {
            if spec.role == BallRole::Cue {
                return None;
            }
            let (p, h) = if session.reset_pending() {
                (spec.position, 0.)
            } else {
                let ball = sim.balls.get(&spec.id).filter(|b| !b.removed())?;
                (ball.position, ball.height)
            };
            Some(Vec3::new(
                p.x,
                table.height_m + table.ball_radius_m + h,
                p.z,
            ))
        });
        if let Some((last, result)) = self.last
            && last == address
            && balls.clone().eq(self.balls.iter().copied())
        {
            return result;
        }
        self.balls.clear();
        self.balls.extend(balls);
        let result = self.deck.as_ref().unwrap().solve(address, &self.balls);
        self.last = Some((address, result));
        result
    }

    /// Called once when S locks the resolved line. Do not lift the player's
    /// tip or move their aim to make room for an optional bend.
    pub fn snooker_room(&self, profile: CueProfile) -> f32 {
        let Some((address, Some(aim))) = self.last else {
            return 0.;
        };
        if address.kind != CueKind::Snooker {
            return 0.;
        }
        let limit = SnookerFlex::capacity(profile, aim.angle);
        self.deck
            .as_ref()
            .unwrap()
            .flex_room(address, aim, &self.balls, limit)
    }

    /// Keep the straight tip out of a cushion before adding sideways motion.
    /// This is a limit for the visual follow-through, never for the strike.
    pub fn follow_room(&self, anchor: Vec3, line: &CueLine) -> f32 {
        self.deck.as_ref().map_or(MAX_TRAVEL_M, |deck| {
            deck.follow_room(anchor + line.apex(0.), line.axis)
        })
    }

    /// Only the table geometry is shared with aiming. Use the current tip
    /// pose and the visible balls (including replay tracks) during delivery.
    pub fn side_room(
        &self,
        apex: Vec3,
        axis: Vec3,
        bend: ShaftBend,
        balls: impl Iterator<Item = Vec3>,
    ) -> f32 {
        let Some(deck) = &self.deck else { return 0. };
        deck.side_room(apex, axis, bend, balls)
    }
}

struct Deck {
    table: TableSpec,
    triangles: Vec<Triangle>,
    index: Bvh,
    profiles: BTreeMap<CueKind, Vec<Section>>,
}

impl Deck {
    fn new(table: &TableSpec) -> Self {
        let triangles: Vec<_> = surface::cue_obstacles(table)
            .into_iter()
            .map(Triangle::from)
            .collect();
        let index = Bvh::from_iter(
            BvhBuildStrategy::Binned,
            triangles.iter().map(Triangle::local_aabb).enumerate(),
        );
        let profiles = CueKind::PLAYABLE.map(|kind| {
            let mut pieces = sections(kind);
            // The six rendered chalk rings approximate a spherical cap.
            // Join it to the leather and use its exact sphere for queries.
            pieces.retain(|p| !matches!(p.finish, Finish::Chalk));
            pieces[0].start = 0.;
            (kind, pieces)
        });
        Self {
            table: table.clone(),
            triangles,
            index,
            profiles: profiles.into(),
        }
    }

    fn solve(&self, address: Address, balls: &[Vec3]) -> Option<CueAim> {
        // With draw, lifting can clear the rail but move the shaft *towards*
        // a glancing ball's equator. Solve the current obstruction only, then
        // check the whole scene again so a low, clear window isn't skipped.
        let mut aim = address.requested;
        loop {
            if !self.clears_table(address, aim) {
                aim = self.raise(aim, |trial| self.clears_table(address, trial))?;
            }
            let Some(ball) = self.blocking_ball(address, balls, aim) else {
                return Some(aim);
            };
            aim = self.raise(aim, |trial| {
                self.blocking_ball(address, &[ball], trial).is_none()
            })?;
        }
    }

    fn raise(&self, requested: CueAim, clear: impl Fn(CueAim) -> bool) -> Option<CueAim> {
        // A deliberately elevated shot (e.g. a jump) never comes down to 7°.
        let pivot = requested.angle.max(LIFT_LIMIT);
        let at_angle = |angle| CueAim { angle, ..requested };
        if let Some(aim) = first_clear(requested.angle, pivot, ANGLE_TOLERANCE, at_angle, &clear) {
            return Some(aim);
        }
        let side = requested.tip.side;
        let max_height = (CueTipOffset::MAX_RADIUS.powi(2) - side * side)
            .max(0.)
            .sqrt()
            .max(requested.tip.height);
        let at_height = |height| CueAim {
            angle: pivot,
            tip: CueTipOffset { side, height },
        };
        if let Some(aim) = first_clear(
            requested.tip.height,
            max_height,
            TIP_TOLERANCE_M / self.table.ball_radius_m,
            at_height,
            &clear,
        ) {
            return Some(aim);
        }
        let highest = at_height(max_height);
        first_clear(
            pivot,
            MAX_ELEVATION_RAD,
            ANGLE_TOLERANCE,
            |angle| CueAim { angle, ..highest },
            clear,
        )
    }

    fn sweeps(&self, address: Address, aim: CueAim) -> impl Iterator<Item = Sweep<'_>> {
        let Address {
            origin,
            direction,
            kind,
            ..
        } = address;
        let radius = self.table.ball_radius_m;
        let line = CueLine::new(direction, radius, aim.tip, kind, aim.angle);
        let apex = origin + line.apex(0.);
        let back = -line.axis;
        let pieces = &self.profiles[&kind];
        pieces.iter().enumerate().map(move |(i, piece)| {
            // Radii only increase until the bumper. Sliding a section back
            // covers space already occupied by a wider part of the shaft.
            // Only the last (narrowing) section adds to the swept volume.
            let pull = if i + 1 == pieces.len() {
                kind.backswing_m() + ADDRESS_GAP_M
            } else {
                0.
            };
            Sweep {
                start: apex + back * piece.start,
                end: apex + back * piece.end,
                back,
                piece,
                pull,
                crown: if i == 0 { kind.crown_radius() } else { 0. },
            }
        })
    }

    fn blocking_ball(&self, address: Address, balls: &[Vec3], aim: CueAim) -> Option<Vec3> {
        if balls.is_empty() {
            return None;
        }
        let radius = self.table.ball_radius_m;
        for shape in self.sweeps(address, aim) {
            let bounds = shape.bounds();
            for &ball in balls {
                if ball.distance_squared(ball.clamp(bounds.mins, bounds.maxs)) <= radius * radius
                    && shape.hits_ball(ball, radius + MARGIN)
                {
                    return Some(ball);
                }
            }
        }
        None
    }

    fn clears_table(&self, address: Address, aim: CueAim) -> bool {
        let side = address.direction.cross(Vec3::Y).normalize();
        self.clear_shapes(side, self.sweeps(address, aim))
    }

    /// Bound the entire moving ash section in axial coordinates at address.
    /// At a fixed depth the taper is widest at zero withdrawal, while the
    /// greatest possible flex goes from zero at the bridge to a plateau and
    /// falls to zero at the furthest possible splice. Pad by one mesh ring
    /// for interpolation. Monotone radial envelopes permit safe bisection.
    fn flex_room(&self, a: Address, aim: CueAim, balls: &[Vec3], limit: f32) -> f32 {
        if limit <= 0. {
            return 0.;
        }
        let ash = self.profiles[&a.kind]
            .iter()
            .find(|s| s.is_snooker_shaft(a.kind))
            .expect("snooker shaft between ferrule and splice");
        let r = self.table.ball_radius_m;
        let line = CueLine::new(a.direction, r, aim.tip, a.kind, aim.angle);
        let side = a.direction.cross(Vec3::Y).normalize();
        let bridge = line.bridge_depth();
        let rear = ash.end + a.kind.backswing_m() + ADDRESS_GAP_M;
        let radius = |depth: f32| {
            let t = ((depth - ash.start) / (ash.end - ash.start)).clamp(0., 1.);
            ash.radius.lerp(ash.bottom, t)
        };
        let apex = a.origin + line.apex(0.);
        let pad = bending::RING_STEP_M;
        let mut allowed = limit;
        let mut start = bridge - pad;
        while start < rear {
            let end = (start + 0.032).min(if start < ash.end { ash.end } else { rear });
            let rise = (end + pad - bridge) / bending::FRONT_M;
            let fall = (rear - start + pad) / bending::BACK_MIN_M;
            let t = rise.min(fall).clamp(0., 1.);
            let weight = t * t * (3. - 2. * t);
            let fits = |amount: f32| {
                let extra = amount * weight;
                let piece = Section {
                    start,
                    end,
                    radius: radius(start) + extra,
                    bottom: radius(end) + extra,
                    finish: ash.finish,
                };
                let shape = Sweep {
                    start: apex - line.axis * start,
                    end: apex - line.axis * end,
                    back: -line.axis,
                    piece: &piece,
                    pull: 0.,
                    crown: 0.,
                };
                !balls.iter().any(|&ball| shape.hits_ball(ball, r + MARGIN))
                    && self.clear_shapes(side, std::iter::once(shape))
            };
            allowed = limit_motion(allowed, MOTION_TOLERANCE_M, fits);
            if allowed == 0. {
                return 0.;
            }
            start = end;
        }
        allowed
    }

    /// Only test the newly occupied space beyond the original contact.
    /// Extending the ash taper to the apex encloses the narrower brass,
    /// leather and chalk throughout the stroke. The limit stays constant
    /// across all replay frames, so delivery can brake smoothly before it.
    fn follow_room(&self, apex: Vec3, axis: Vec3) -> f32 {
        let side = axis.cross(Vec3::Y).normalize();
        let ash = self.profiles[&CueKind::Snooker]
            .iter()
            .find(|s| s.is_snooker_shaft(CueKind::Snooker))
            .unwrap();
        let slope = (ash.bottom - ash.radius) / (ash.end - ash.start);
        limit_motion(MAX_TRAVEL_M, MOTION_TOLERANCE_M, |travel| {
            let front = Section {
                start: 0.,
                end: travel,
                bottom: ash.radius + travel * slope,
                ..*ash
            };
            let sweep = Sweep {
                start: apex + axis * travel,
                end: apex,
                back: -axis,
                piece: &front,
                pull: 0.,
                crown: 0.,
            };
            self.clear_shapes(side, std::iter::once(sweep))
        })
    }

    /// Limit the new horizontal motion only. A short frustum enlarged by
    /// half the local excursion and translated halfway towards the bend
    /// contains every intermediate position, for either sign of the swing.
    /// Pad the bridge by a mesh ring to include the last interpolated chord.
    fn side_room(
        &self,
        apex: Vec3,
        axis: Vec3,
        bend: ShaftBend,
        balls: impl Iterator<Item = Vec3>,
    ) -> f32 {
        let right = axis.cross(Vec3::Y).normalize();
        let pad = bending::RING_STEP_M;
        let length = bend.bridge + pad;
        let radius = self.table.ball_radius_m + MARGIN;
        let pieces = &self.profiles[&CueKind::Snooker];
        let front = &pieces[..=pieces.partition_point(|piece| piece.end < length)];
        let reach = radius + bend.side_m.abs() + front.last().unwrap().bottom;
        let near: Vec<_> = balls
            .filter(|&ball| {
                let v = apex - ball;
                // Every moving ring travels in the same direction. A ball
                // on the opposite side can only get farther from the wood.
                // In particular, let the tip leave the cue ball immediately
                // instead of sticking until it clears the margin.
                v.dot(right) * bend.side_m < 0.
                    && (v - axis * v.dot(axis).clamp(0., length)).length_squared() <= reach * reach
            })
            .collect();
        let mut fraction = 1.;
        for piece in front {
            let r = |d| {
                piece
                    .radius
                    .lerp(piece.bottom, (d - piece.start) / (piece.end - piece.start))
            };
            let mut start = piece.start;
            while start < piece.end.min(length) {
                let end = (start + 0.032).min(piece.end).min(length);
                let half = 0.5 * bend.side_at(start - pad).0;
                let fits = |scale: f32| {
                    let offset = half * scale;
                    let center = apex + right * offset;
                    let part = Section {
                        start,
                        end,
                        radius: r(start) + offset.abs(),
                        bottom: r(end) + offset.abs(),
                        finish: piece.finish,
                    };
                    let shape = Sweep {
                        start: center - axis * start,
                        end: center - axis * end,
                        back: -axis,
                        piece: &part,
                        pull: 0.,
                        crown: 0.,
                    };
                    !near.iter().any(|&ball| shape.hits_ball(ball, radius))
                        && self.clear_shapes(right, std::iter::once(shape))
                };
                fraction = limit_motion(fraction, MOTION_TOLERANCE_M / bend.side_m.abs(), fits);
                if fraction == 0. {
                    return 0.;
                }
                start = end;
            }
        }
        bend.side_m * fraction
    }

    fn clear_shapes<'a>(&self, side: Vec3, shapes: impl Iterator<Item = Sweep<'a>>) -> bool {
        for shape in shapes {
            let bounds = shape.bounds();
            // A diagonal shaft's AABB can cover an entire pocket. Also prune
            // against the two sides of the shaft and its lower tangent plane
            // before querying the many small triangles in the leather roll.
            let query = BvhNode::leaf(bounds, 0);
            let piece = shape.piece;
            let lateral = shape.start.dot(side);
            let reach = shape.reach();
            let slope = (piece.bottom - piece.radius).max(0.) / (piece.end - piece.start);
            let normal = shape.back.cross(side) + shape.back * slope;
            let floor = shape.start.dot(normal) - piece.radius - TABLE_MARGIN * normal.length();
            for id in self.index.leaves(|node| {
                if !node.intersects(&query) {
                    return false;
                }
                let aabb = node.aabb();
                let (lo, hi) = aabb.project_on_axis(side);
                lo <= lateral + reach
                    && hi >= lateral - reach
                    && aabb.project_on_axis(normal).1 >= floor
            }) {
                let tri = &self.triangles[id as usize];
                // Long diagonal faces often cross the box but stay below
                // the shaft. Their actual projections cheaply separate them.
                let (lo, hi) = tri.extents_on_dir(side);
                if lo > lateral + reach
                    || hi < lateral - reach
                    || tri.extents_on_dir(normal).1 < floor
                {
                    continue;
                }
                // GJK can terminate at a pair of witnesses farther apart
                // than its prediction, especially on long, nearly flat faces.
                match closest_points_support_map_support_map(
                    &Pose::IDENTITY,
                    &shape,
                    tri,
                    TABLE_MARGIN,
                ) {
                    ClosestPoints::Intersecting => return false,
                    ClosestPoints::WithinMargin(a, b)
                        if a.distance_squared(b) < TABLE_MARGIN * TABLE_MARGIN =>
                    {
                        return false;
                    }
                    _ => {}
                }
            }
        }
        true
    }
}

/// All three swept envelopes grow monotonically. Most of the time the
/// complete motion fits and no intermediate geometry needs to be tested.
fn limit_motion(mut hi: f32, tolerance: f32, fits: impl Fn(f32) -> bool) -> f32 {
    if fits(hi) {
        return hi;
    }
    let mut lo = 0.;
    while hi - lo > tolerance {
        let mid = (lo + hi) * 0.5;
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

/// Search one stage, keeping the upper endpoint on the safe side even for
/// contacts that fall between two representable floats. The start is blocked.
fn first_clear(
    mut lo: f32,
    mut hi: f32,
    tolerance: f32,
    pose: impl Fn(f32) -> CueAim,
    clear: impl Fn(CueAim) -> bool,
) -> Option<CueAim> {
    if lo >= hi || !clear(pose(hi)) {
        return None;
    }
    while hi - lo > tolerance {
        let mid = (lo + hi) * 0.5;
        if clear(pose(mid)) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Some(pose(hi))
}

/// A circular frustum extruded along the backswing, including the curved
/// chalk crown on the first piece and the bumper sweep on the last.
struct Sweep<'a> {
    start: Vec3,
    end: Vec3,
    back: Vec3,
    piece: &'a Section,
    pull: f32,
    crown: f32,
}

impl Sweep<'_> {
    fn reach(&self) -> f32 {
        self.piece.radius.max(self.piece.bottom) + TABLE_MARGIN
    }

    fn bounds(&self) -> Aabb {
        let end = self.end + self.back * self.pull;
        Aabb::new(
            self.start.min(end) - self.reach(),
            self.start.max(end) + self.reach(),
        )
    }

    /// By rotational symmetry the closest point is in the plane of the
    /// ball centre and the shaft. Work in axial/radial coordinates, including
    /// the flat end faces, even when a ball lies exactly on the axis.
    fn hits_ball(&self, center: Vec3, radius: f32) -> bool {
        let delta = center - self.start;
        let axial = delta.dot(self.back);
        let radial = delta.cross(self.back).length();
        let r = self.piece.radius;
        let mut from = 0.;
        if self.crown > 0. {
            let inset = (self.crown.powi(2) - r * r).sqrt();
            let offset = self.crown - axial;
            if r * offset >= radial * inset {
                return offset.hypot(radial) < self.crown + radius;
            }
            from = self.crown - inset;
        }
        // The narrowing bumper sweeps a cylinder followed by its taper.
        let x = axial - axial.clamp(0., self.pull);
        let length = self.piece.end - self.piece.start;
        let p = Vec2::new(x, radial);
        let a = Vec2::new(from, r);
        let edge = Vec2::new(length, self.piece.bottom) - a;
        let t = ((p - a).dot(edge) / edge.length_squared()).clamp(0., 1.);
        let nearest = a + edge * t;
        if radial < nearest.y {
            (x - x.clamp(from, length)).abs() < radius
        } else {
            p.distance_squared(nearest) < radius * radius
        }
    }
}

impl SupportMap for Sweep<'_> {
    fn local_support_point(&self, dir: Vec3) -> Vec3 {
        let axial = dir.dot(self.back);
        // A double cross keeps the rim offset in its own plane even for
        // queries almost exactly parallel to the shaft.
        let radial = self.back.cross(dir.cross(self.back)).normalize_or_zero();
        let end = self.end + radial * self.piece.bottom;
        let start = if self.crown > 0. {
            // Clamp the sphere's support to the rim of the chalked cap.
            let inset = (self.crown * self.crown - self.piece.radius.powi(2)).sqrt();
            let unit = dir.normalize_or_zero();
            let center = self.start + self.back * self.crown;
            if unit.dot(self.back) * self.crown < -inset {
                center + unit * self.crown
            } else {
                center - self.back * inset + radial * self.piece.radius
            }
        } else {
            self.start + radial * self.piece.radius
        };
        let point = if (end - start).dot(dir) > 0. {
            end
        } else {
            start
        };
        if axial > 0. {
            point + self.back * self.pull
        } else {
            point
        }
    }
}

#[cfg(test)]
mod tests;
