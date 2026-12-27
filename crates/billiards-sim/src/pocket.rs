//! The cloth solver ends at the jaws. Below them, the ball can move vertically,
//! hit the pocket iron, flex the net and roll down the two return rails.
//! Everything here is in metres relative to the bed, including the mesh guides.

use bevy::prelude::*;
use billiards_domain::{BallId, Pocket, Point, ShelfEdge, TableGeometry, TableSpec};
use std::f32::consts::FRAC_PI_2;

use super::{BallState, DT, Impact, ImpactKind, Step};

const G: f32 = super::GRAVITY;
const SUBSTEPS: usize = 4;
const CAPACITY: usize = 6;
// The compressible edge can support a ball resting a fraction of a millimetre
// beyond the cloth. Once handed off, it must stay on the falling side of the arc.
const EDGE_TOLERANCE: f32 = 0.0005;
// The leather rolls over the top of the iron and recedes towards the laces.
// This is the radial run per metre of drop on its inside face.
const LINING_SLOPE: f32 = 0.15;

/// Common dimensions for the cloth cut, bag, outlet and curved ball return.
#[derive(Clone, Copy, Debug)]
pub struct PocketPath {
    pub center: Vec3,
    pub outward: Vec3,
    pub tangent: Vec3,
    pub radius: f32,
    shelf: ShelfEdge,
    pub depth: f32,
    pub ball_radius: f32,
    pub neck: Vec3,
    pub neck_radius: f32,
    pub along: Vec3,
    pub across: Vec3,
    straight: f32,
    bend: f32,
}

fn horizontal(point: Point) -> Vec3 {
    Vec3::new(point.x, 0., point.z)
}

pub(super) enum RimContact {
    Capture,
    Rebound {
        at: f32,
        p: Vec3,
        before: Vec3,
        after: Vec3,
    },
}

impl PocketPath {
    /// A flight can cross the entire opening. Only contact with the back
    /// lining below the lip commits it to the bag. A strike on the top roll
    /// can still send the ball back out. Scan both ends of the swept arc.
    pub(super) fn rim(&self, start: Vec3, end: &mut Step) -> Option<RimContact> {
        let r = self.ball_radius;
        let lip = Self::lining_heights(r)[1];
        let finish = end.pose.translation;
        if start.y.min(finish.y) > lip + r
            || (finish - self.center).xz().length() > self.radius + r + start.distance(finish)
        {
            return None;
        }
        let gap = |t: f32| {
            let rel =
                start.lerp(finish, t) - self.center + Vec3::Y * (0.5 * G * DT * DT * t * (1. - t));
            let radial = rel.with_y(0.).normalize_or_zero();
            let d = rel - (radial * self.radius + Vec3::Y * lip);
            (d.length_squared() - r * r, d, radial)
        };
        let mut lo = 0.;
        for i in 1..=8 {
            let mut hi = i as f32 / 8.;
            if gap(hi).0 > 0. {
                lo = hi;
                continue;
            }
            for _ in 0..12 {
                let mid = (lo + hi) * 0.5;
                if gap(mid).0 > 0. {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let (_, d, radial) = gap(hi);
            let n = d.try_normalize()?;
            let tail = DT * (1. - hi);
            let before = end.v.linear + Vec3::Y * (G * tail);
            if radial.dot(self.outward) < 0. || before.dot(n) >= 0. {
                return None;
            }
            // A few millimetres of wrapping around the equator still
            // deflect the ball down into the pocket.
            if d.y <= 0.12 * r && d.dot(radial) < 0. {
                return Some(RimContact::Capture);
            }
            let p = self.center + radial * self.radius + Vec3::Y * lip + n * r;
            let after = before - n * (1.18 * before.dot(n));
            end.pose.translation = p + after * tail - Vec3::Y * (0.5 * G * tail * tail);
            end.v.linear = after - Vec3::Y * (G * tail);
            return Some(RimContact::Rebound {
                at: DT * hi,
                p,
                before,
                after,
            });
        }
        None
    }

    pub fn new(table: &TableSpec, pocket: &Pocket) -> Self {
        let [a, b] = pocket.capture.map(horizontal);
        let center = (a + b) * 0.5;
        let outward = horizontal(pocket.outward);
        let side = outward.x == 0.;
        let r = table.ball_radius_m;
        let neck = center + outward * (if side { -0.15 } else { 0.25 } * r) - Vec3::Y * (5.8 * r);
        let bend = 2.0 * r;
        let along = if outward.x < 0. { Vec3::X } else { Vec3::NEG_X };
        Self {
            center,
            outward,
            tangent: (a - b).normalize(),
            radius: a.distance(b) * 0.5,
            shelf: pocket.shelf_edge,
            depth: (pocket.capture[0] - pocket.shelf_edge.ends[0]).dot(pocket.outward),
            ball_radius: r,
            neck,
            neck_radius: 1.21 * r,
            along,
            across: Vec3::Z * outward.z.signum(),
            straight: (table.width_m * 0.5 + billiards_domain::SIDE_RAIL_RUN + 1.18 * r
                - neck.z.abs()
                - bend)
                .max(0.),
            bend,
        }
    }

    /// The bag flares a little below the binding and gathers at the brass ring.
    /// t = 0 is at the bed, t = 1 is the centre of the outlet.
    pub fn section(&self, t: f32) -> (Vec3, f32) {
        let t = t.clamp(0., 1.);
        let ease = |a: f32| a * a * (3. - 2. * a);
        let center = self.center.lerp(self.neck, ease(t)).with_y(t * self.neck.y);
        let widest = self.radius.max(1.88 * self.ball_radius);
        let radius = if t < 0.45 {
            self.radius.lerp(widest, ease(t / 0.45))
        } else {
            widest.lerp(self.neck_radius, ease((t - 0.45) / 0.55))
        };
        (center, radius)
    }

    /// Heights above the bed of the bottom binding and the turned leather lip.
    pub fn lining_heights(ball_radius: f32) -> [f32; 2] {
        [0.38, 1.15].map(|h| h * ball_radius)
    }

    /// Inside of the sloping back panel between the binding and lip.
    pub fn lining_radius(&self, height: f32) -> f32 {
        self.radius + (Self::lining_heights(self.ball_radius)[1] - height) * LINING_SLOPE
    }

    /// How much of the shape at the binding remains at a given net depth.
    pub fn binding_weight(&self, t: f32) -> f32 {
        (1. - t / 0.54).clamp(0., 1.).powi(2)
    }

    // The lowest contact on the inclined panel is still above the equator.
    fn lining_exit(&self) -> f32 {
        Self::lining_heights(self.ball_radius)[0]
            - self.ball_radius * LINING_SLOPE / LINING_SLOPE.hypot(1.)
    }

    // Offset the panel along its normal by one ball radius.
    fn back_clearance(&self, y: f32) -> f32 {
        self.lining_radius(y) - self.ball_radius * LINING_SLOPE.hypot(1.)
    }

    // The front of the D follows the slate at the bed, then rounds out
    // towards the outlet. Above the bed only a slice of the ball meets it.
    fn bag_wall(&self, at: Vec3, t: f32) -> (Vec3, f32) {
        let r = self.ball_radius;
        let (center, radius) = self.section(t);
        let weight = self.binding_weight(t);
        let slice = (r * r - at.y.max(0.).powi(2)).max(0.).sqrt();
        let length =
            (self.depth + self.shelf.sag - self.shelf.half_width).max(0.) * weight + (r - slice);
        let rel = (at - center).with_y(0.);
        let along = rel.dot(self.outward).clamp(-length, 0.);
        let radial = rel - self.outward * along;
        let distance = radial.length();
        let normal = -radial.normalize_or_zero();
        let flare = self.back_clearance(self.lining_exit()) - (self.radius - r);
        let width = (self.shelf.half_width - self.radius) * (-along / self.depth).min(1.);
        let back = (-normal.dot(self.outward) * 3.).clamp(0., 1.);
        let clearance = (radius - r + width.lerp(flare, back) * weight).max(0.);
        (normal, distance - clearance)
    }

    pub fn rail_length(&self) -> f32 {
        self.straight + self.bend * FRAC_PI_2 + 2. * CAPACITY as f32 * self.ball_radius
    }

    pub fn wire_radius(&self) -> f32 {
        self.ball_radius * 0.115
    }

    // The landing ramp is steeper than the long run. s is horizontal arc length.
    fn grade(&self, s: f32) -> f32 {
        0.067 + 0.24 * (1. - s / (3. * self.ball_radius)).max(0.)
    }

    /// Ball centre on the rails and horizontal direction at distance s. The
    /// quarter turn must clear the leg and the pilasters before heading inboard.
    pub fn rail(&self, s: f32) -> (Vec3, Vec3) {
        let r = self.ball_radius;
        let turn = ((s - self.straight) / self.bend).clamp(0., FRAC_PI_2);
        let (sin, cos) = turn.sin_cos();
        let u = s.min(self.straight) + self.bend * sin;
        let v = self.bend * (1. - cos) + (s - self.straight - self.bend * FRAC_PI_2).max(0.);
        let ramp = s.min(3. * r);
        let down = 8.1 * r + 0.067 * s + 0.24 * ramp * (1. - ramp / (6. * r));
        let center = (self.neck + self.across * u + self.along * v).with_y(-down);
        (center, self.across * cos + self.along * sin)
    }

    /// Contact with both round wires places the centre at exactly rail(s).
    pub fn wires(&self, s: f32) -> [Vec3; 2] {
        let (center, direction) = self.rail(s);
        let side = self.ball_radius * 0.70;
        let lift = ((self.ball_radius + self.wire_radius()).powi(2) - side * side).sqrt();
        let offset = direction.cross(Vec3::Y) * side;
        let base = center - Vec3::Y * lift;
        [base - offset, base + offset]
    }

    /// Distance beyond the curved cloth edge, positive towards the pocket.
    fn overhang(&self, at: Vec3) -> f32 {
        let rel = at - self.center;
        rel.dot(self.outward) + self.depth + self.shelf.inset(rel.dot(self.tangent))
    }

    /// Horizontal vector to the centre of the circular cut in the slate.
    fn towards_shelf_center(&self, at: Vec3) -> Vec3 {
        let origin =
            self.center + self.outward * (self.shelf.radius() - self.depth - self.shelf.sag);
        (origin - at).with_y(0.)
    }

    /// Hand off to gravity once the centre crosses the shelf chord in line
    /// with the throat. Also catch a dead-slow ball on the curved lip.
    /// Leave glancing shots on the cloth solver until they clear a jaw.
    pub(super) fn captures(&self, ball: &BallState, geometry: &TableGeometry) -> bool {
        let p = horizontal(ball.position);
        let d = p - self.center;
        let across = d.dot(self.tangent);
        let along = d.dot(self.outward) + self.depth;
        if along < -self.shelf.sag || across.abs() > self.shelf.half_width + self.ball_radius {
            return false;
        }
        let advance = horizontal(ball.velocity).dot(self.outward);
        if advance > 0. && along >= 0. {
            // While the centre has fallen less than 2 mm the ball still
            // presents essentially its full diameter to the cushion nose.
            // Keep the body in Rapier for an imminent impact on either jaw.
            let time = ((self.depth - along).max(0.) / advance).min((0.004 / G).sqrt());
            let ahead = ball.position + ball.velocity * time;
            if geometry.clears_cushions(ahead, self.ball_radius) {
                return true;
            }
        }
        if ball.velocity.length() >= 0.18
            || across.abs() >= self.shelf.half_width - 0.9 * self.ball_radius
        {
            return false;
        }
        let gap = self.overhang(p);
        if gap <= EDGE_TOLERANCE {
            return false;
        }
        // An apparent stop just beyond the lip can be the turning point of
        // a draw shot. Use the same no-slip limit as the cloth solver.
        let spin = Vec3::from_array(ball.angular_velocity);
        let v = horizontal(ball.velocity);
        let slip = v + spin.cross(-Vec3::Y * self.ball_radius);
        let rolling = v - slip * (2. / 7.);
        gap >= self.ball_radius * 0.35 || rolling.dot(self.towards_shelf_center(p)) >= 0.
    }
}

/// A pose on the table, in the net, or on a return wire. Orientation is
/// relative to the originally racked ball. The desktop supplies its markings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BallPose {
    pub position: Vec3,
    pub rotation: Quat,
}

impl BallPose {
    pub fn interpolate(self, other: Self, t: f32) -> Self {
        if t <= 0. {
            self
        } else if t >= 1. {
            other
        } else {
            Self {
                position: self.position.lerp(other.position, t),
                rotation: self.rotation.slerp(other.rotation, t),
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Motion {
    Falling,
    Rolling {
        s: f32,
        speed: f32,
        hop: f32,
        rise: f32,
    },
    Parked {
        s: f32,
    },
}

#[derive(Clone, Debug)]
pub struct ReturnedBall {
    pub id: BallId,
    pub pocket: usize,
    pub previous: BallPose,
    pub pose: BallPose,
    velocity: Vec3,
    spin: Vec3,
    motion: Motion,
}

/// The capture fact precedes these contacts, sometimes by many ticks.
/// Report only actual impacts, without turning them into rule events.
pub(super) struct Contact {
    kind: ImpactKind,
    tail: f32,
    position: Vec3,
    normal: Vec3,
    before: Vec3,
    after: Vec3,
}

impl Contact {
    pub(super) fn impact(self, ball: &str, tick: u64, end: f32, mass: f32) -> Impact {
        Impact {
            kind: self.kind,
            tick,
            time_in_tick: end - self.tail,
            ball: ball.into(),
            position: self.position,
            incoming: self.before,
            outgoing: self.after,
            impulse_ns: mass * (self.after - self.before).dot(self.normal).max(0.),
        }
    }
}

impl ReturnedBall {
    pub(super) fn at_rest(&self) -> Self {
        debug_assert!(self.parked());
        Self {
            previous: self.pose,
            velocity: Vec3::ZERO,
            spin: Vec3::ZERO,
            ..self.clone()
        }
    }

    /// The part of a descending ball above the slate is still solid. Resolve
    /// the normal impulse in 3D so a following ball can rise off its shoulder.
    pub(super) fn meet_near_mouth(
        &mut self,
        path: &PocketPath,
        position: &mut Vec3,
        velocity: &mut Vec3,
    ) -> Option<f32> {
        let d = 2. * path.ball_radius;
        let delta = self.pose.position - *position;
        if delta.length_squared() >= d * d || !matches!(self.motion, Motion::Falling) {
            return None;
        }
        // Separate horizontally at fixed elevation. Only an impulse can
        // give the incoming ball gravitational potential.
        let plane = delta.with_y(0.);
        let radius = (d * d - delta.y * delta.y).max(0.).sqrt();
        let toward = plane.try_normalize().unwrap_or(path.outward);
        *position += plane - toward * radius;
        let normal = (self.pose.position - *position) / d;
        let closing = (*velocity - self.velocity).dot(normal);
        if closing <= 0. {
            return None;
        }
        let impulse = 0.89 * closing;
        *velocity -= normal * impulse;
        self.velocity += normal * impulse;
        Some(impulse)
    }

    pub fn parked(&self) -> bool {
        matches!(self.motion, Motion::Parked { .. })
    }

    pub(super) fn enter(
        id: BallId,
        pocket: usize,
        ball: &BallState,
        path: &PocketPath,
    ) -> (Self, Option<Contact>) {
        let r = path.ball_radius;
        let previous = BallPose {
            position: horizontal(ball.previous_position).with_y(r + ball.previous_height),
            rotation: Quat::from_array(ball.previous_rotation),
        };
        let pose = BallPose {
            position: horizontal(ball.position).with_y(r + ball.height),
            rotation: Quat::from_array(ball.rotation),
        };
        let mut returned = Self {
            id,
            pocket,
            previous,
            pose,
            velocity: horizontal(ball.velocity).with_y(ball.vertical_speed),
            spin: Vec3::from_array(ball.angular_velocity),
            motion: Motion::Falling,
        };
        // A hard shot can clear the jaws and reach the leather in the same
        // cloth tick. Never publish the unconstrained endpoint to the replay.
        let lining = returned.hit_lining(path, DT);
        (returned, lining)
    }
}

impl ReturnedBall {
    // Sweep the last part of the incoming flight against the rear half of
    // the lining. Use the outgoing velocity from any earlier jaw collision.
    fn hit_lining(&mut self, path: &PocketPath, dt: f32) -> Option<Contact> {
        let rel = self.pose.position - path.center;
        let beyond = |p: Vec3| {
            p.dot(path.outward) >= 0. && p.xz().length_squared() > path.back_clearance(p.y).powi(2)
        };
        if !beyond(rel) {
            return None;
        }
        // Search backwards from the penetrated endpoint. At 12 m/s even a
        // full 240 Hz tick is resolved to less than 0.013 mm in 12 halvings.
        let (mut tail, mut hi) = (0., dt);
        for _ in 0..12 {
            let t = (tail + hi) * 0.5;
            if beyond(rel - self.velocity * t) {
                tail = t;
            } else {
                hi = t;
            }
        }
        let hit = rel - self.velocity * tail;
        let radial = hit.with_y(0.).normalize();
        let normal = -(radial + Vec3::Y * LINING_SLOPE).normalize();
        if self.velocity.dot(normal) >= 0. {
            // A neighbouring ball can push a separating ball into the wall.
            // Only restore clearance, without rewinding its free flight.
            let direction = rel.with_y(0.).normalize();
            self.pose.position =
                (path.center + direction * path.back_clearance(rel.y)).with_y(rel.y);
            return None;
        }
        self.pose.position = (path.center + radial * path.back_clearance(hit.y)).with_y(hit.y);
        let position = self.pose.position;
        let before = self.velocity;
        let spin = self.spin;
        // The overhang directs the impulse down. Leather wrapped around the
        // ball springs back slightly in shear too. Leaving the full tangent
        // velocity here would send a hard cut around the rim.
        let speed = self.velocity.xz().length();
        let rebound = 0.18 / (1. + 0.5 * speed);
        self.contact(normal, path.ball_radius, rebound, 0.055);
        let tangent = Vec3::Y.cross(radial);
        let shear = self.velocity.dot(tangent);
        self.velocity -= tangent * (shear * (1. + rebound));
        self.spin *= 1. - 0.48 * speed / (0.30 + speed);
        self.pose.position += self.velocity * tail;
        self.pose.rotation = (Quat::from_scaled_axis(self.spin * tail)
            * Quat::from_scaled_axis(-spin * tail)
            * self.pose.rotation)
            .normalize();
        Some(Contact {
            kind: ImpactKind::PocketLining,
            tail,
            position,
            normal,
            before,
            after: self.velocity,
        })
    }

    // Impulse per unit mass for a solid sphere against a fixed surface. The
    // tangential impulse is Coulomb-limited and cannot reverse contact slip.
    fn contact(&mut self, normal: Vec3, r: f32, rebound: f32, grip: f32) {
        let incoming = -self.velocity.dot(normal);
        if incoming <= 0. {
            return;
        }
        self.impulse(normal, r, (1. + rebound) * incoming, grip);
    }

    fn impulse(&mut self, normal: Vec3, r: f32, impulse: f32, grip: f32) {
        let arm = -r * normal;
        let slip = (self.velocity + self.spin.cross(arm)).reject_from_normalized(normal);
        let friction = (-slip / 3.5).clamp_length_max(grip * impulse);
        self.velocity += normal * impulse + friction;
        self.spin += arm.cross(friction) * (2.5 / (r * r));
    }

    fn meet_bag(&mut self, path: &PocketPath, dt: f32) -> Option<Contact> {
        let p = self.pose.position;
        if p.y >= path.lining_exit() && (p - path.center).dot(path.outward) >= 0. {
            return self.hit_lining(path, dt);
        }
        let r = path.ball_radius;
        let t = (p.y / path.neck.y).clamp(0., 1.);
        let (normal, compression) = path.bag_wall(p, t);
        if compression > 0. {
            if p.y > PocketPath::lining_heights(r)[0] {
                // Short side of the channel between the jaws.
                self.pose.position += normal * compression;
                self.contact(normal, r, 0.18, 0.055);
            } else {
                // A damped spring models slack in the cotton. The binding and
                // brass ring are fixed. Taut strands limit any further travel.
                let give = 0.15 * r * (4. * t * (1. - t));
                let closing = -self.velocity.dot(normal);
                let rate = 160.;
                let load = rate * (rate * compression.min(give) + 1.6 * closing) * dt;
                let mut impulse = load.max(0.);
                if compression > give {
                    self.pose.position += normal * (compression - give);
                    impulse = impulse.max(1.04 * closing);
                }
                self.impulse(normal, r, impulse, 0.22);
                self.spin *= 1. - 5. * dt;
            }
        }
        if t > 0. {
            // Distributed drag as the mesh closes around the ball.
            self.velocity *= 1. - dt * (0.45 + 2.1 * t);
            self.spin *= 1. - dt * (1.6 + 4.5 * t);
        }
        None
    }

    fn fall(&mut self, path: &PocketPath, dt: f32, leader: Option<&Self>) -> Option<Contact> {
        let r = path.ball_radius;
        self.pose.position += self.velocity * dt - Vec3::Y * (0.5 * G * dt * dt);
        self.velocity.y -= G * dt;
        self.pose.rotation =
            (Quat::from_scaled_axis(self.spin * dt) * self.pose.rotation).normalize();

        // A slow ball initially rolls over the curved edge of the slate. A
        // fast one clears that edge entirely and strikes the back of the iron.
        let y = self.pose.position.y;
        if (0.0..r).contains(&y) {
            let radius = path.shelf.radius();
            let radial = path.towards_shelf_center(self.pose.position);
            let gap = if radial.dot(path.outward) > 0. {
                radius - radial.length()
            } else {
                // Past the centre of curvature the slate is behind us.
                r
            };
            let inward = radial.try_normalize().unwrap_or(path.outward);
            if gap < EDGE_TOLERANCE {
                // A rebound or residual backspin can load the front binding.
                // Resolve that contact without allowing the sphere to acquire
                // a flat, purely vertical support normal above the hole.
                self.pose.position += inward * (EDGE_TOLERANCE - gap);
                self.contact(inward, r, 0.04, 0.08);
            }
            let delta = inward * gap.max(EDGE_TOLERANCE) + Vec3::Y * y;
            if delta.length_squared() < r * r {
                let normal = delta.normalize();
                self.pose.position += normal * r - delta;
                self.contact(normal, r, 0.04, 0.23);
            }
        }

        let lining = self.meet_bag(path, dt);

        // The vertical guides below the ring narrow onto the inclined seat.
        let (seat, _) = path.rail(0.);
        if self.pose.position.y < path.neck.y {
            let a = ((self.pose.position.y - seat.y) / (path.neck.y - seat.y)).clamp(0., 1.);
            let offset = (self.pose.position - seat).with_y(0.);
            let limit = (path.neck_radius - r) * a;
            self.pose.position += offset.clamp_length_max(limit) - offset;
        }
        // Resolve the contact *before* switching to the one-dimensional
        // track. A ball waiting in the outlet must remain free to bounce
        // until the previous one clears the landing point.
        if let Some(other) = leader {
            let delta = self.pose.position - other.pose.position;
            let diameter = 2. * r;
            if delta.length_squared() < diameter * diameter {
                let normal = delta.try_normalize().unwrap_or(Vec3::Y);
                self.pose.position = other.pose.position + normal * diameter;
                self.velocity -= other.velocity;
                self.contact(normal, r, 0.16, 0.08);
                self.velocity += other.velocity;
            }
            if self.pose.position.y <= seat.y && seat.distance(other.pose.position) < diameter {
                let flat = (seat - other.pose.position).with_y(0.);
                let height = (diameter * diameter - flat.length_squared()).max(0.).sqrt();
                self.pose.position = seat.with_y(other.pose.position.y + height);
                self.velocity.y = self.velocity.y.max(0.);
                return lining;
            }
        }
        if self.pose.position.y <= seat.y {
            let grade = path.grade(0.);
            let normal = (Vec3::Y + path.across * grade).normalize();
            let before = self.velocity;
            self.contact(normal, r, 0.23, 0.12);
            let speed = self.velocity.dot(path.across).max(0.);
            self.pose.position = seat;
            self.motion = Motion::Rolling {
                s: 0.,
                speed,
                hop: 0.,
                rise: (self.velocity.y + grade * speed).max(0.),
            };
            return Some(Contact {
                kind: ImpactKind::ReturnRail,
                tail: 0.,
                position: seat,
                normal,
                before,
                after: self.velocity,
            });
        }
        lining
    }

    fn roll(&mut self, path: &PocketPath, dt: f32, stop: f32, blocked: bool) {
        let Motion::Rolling {
            mut s,
            mut speed,
            mut hop,
            mut rise,
        } = self.motion
        else {
            return;
        };
        let r = path.ball_radius;
        if hop > 0. || rise > 0. {
            hop += rise * dt - 0.5 * G * dt * dt;
            rise -= G * dt;
            if hop <= 0. {
                hop = 0.;
                rise = if rise < -0.14 { -0.22 * rise } else { 0. };
            }
        } else {
            // Solid-sphere rolling acceleration, with drag from the two wires.
            let slope = path.grade(s);
            let gravity = G * (5. / 7.) * slope / (1. + slope * slope);
            speed += (gravity - 0.09 * speed.signum() - 0.40 * speed.abs() * speed) * dt;
        }
        s = (s + speed * dt).max(0.);
        if s >= stop {
            s = stop;
            speed = -0.19 * speed.max(0.);
            if speed.abs() < 0.045 && hop <= 0. {
                speed = 0.;
                if !blocked {
                    self.motion = Motion::Parked { s };
                }
            }
        }
        let (center, dir) = path.rail(s);
        self.pose.position = center + Vec3::Y * hop;
        self.velocity = dir * speed + Vec3::Y * (rise - path.grade(s) * speed);
        let roll = Vec3::Y.cross(dir) * (speed / r);
        self.spin = self.spin.lerp(roll, 1. - (-dt * 32.).exp());
        self.pose.rotation =
            (Quat::from_scaled_axis(self.spin * dt) * self.pose.rotation).normalize();
        if !self.parked() {
            self.motion = Motion::Rolling {
                s,
                speed,
                hop,
                rise,
            };
        }
    }
}

/// A full tray transfers its oldest ball to the practice inventory.
pub(super) fn receive(balls: &mut Vec<ReturnedBall>, ball: ReturnedBall) {
    let mut lane = balls
        .iter()
        .enumerate()
        .filter(|(_, b)| b.pocket == ball.pocket);
    if let Some((index, _)) = lane.next()
        && lane.count() >= CAPACITY - 1
    {
        balls.remove(index);
    }
    // An earlier ball may have been taken from the tray between shots.
    // Release the row to roll into any vacant space before the new arrival.
    for old in balls.iter_mut().filter(|b| b.pocket == ball.pocket) {
        if let Motion::Parked { s } = old.motion {
            old.motion = Motion::Rolling {
                s,
                speed: 0.,
                hop: 0.,
                rise: 0.,
            };
        }
    }
    balls.push(ball);
}

/// Rows are ordered by arrival, so close pairs cannot overtake inside the bag
/// or pass through a ball already resting at the end of the return.
pub(super) fn advance(
    balls: &mut [ReturnedBall],
    paths: &[PocketPath],
    tick: u64,
    mass: f32,
    impacts: &mut Vec<Impact>,
) {
    for ball in &mut *balls {
        ball.previous = ball.pose;
    }
    for step in 1..=SUBSTEPS {
        let dt = DT / SUBSTEPS as f32;
        for i in 0..balls.len() {
            let (earlier, current) = balls.split_at_mut(i);
            let ball = &mut current[0];
            if ball.parked() {
                continue;
            }
            let path = &paths[ball.pocket];
            let diameter = 2. * path.ball_radius;
            let leader = earlier
                .iter()
                .rev()
                .find(|other| other.pocket == ball.pocket);
            match ball.motion {
                Motion::Falling => {
                    if let Some(contact) = ball.fall(path, dt, leader) {
                        impacts.push(contact.impact(&ball.id, tick, step as f32 * dt, mass));
                    }
                }
                Motion::Rolling { .. } => {
                    let mut stop = path.rail_length();
                    let mut blocked = false;
                    if let Some(other) = leader {
                        match other.motion {
                            Motion::Parked { s } => stop = s - diameter,
                            Motion::Rolling { s, .. } => {
                                // On the bend, the arc between centres is longer
                                // than their chord. Solve for the actual separation.
                                stop = (s - diameter).max(0.);
                                blocked = true;
                                if path.rail(stop).0.distance(other.pose.position) < diameter {
                                    let mut lo = (s - 1.2 * diameter).max(0.);
                                    for _ in 0..8 {
                                        let mid = (lo + stop) * 0.5;
                                        if path.rail(mid).0.distance(other.pose.position) < diameter
                                        {
                                            stop = mid;
                                        } else {
                                            lo = mid;
                                        }
                                    }
                                    stop = lo;
                                }
                            }
                            Motion::Falling => {}
                        }
                    }
                    ball.roll(path, dt, stop, blocked);
                }
                Motion::Parked { .. } => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use billiards_domain::Catalog;
    use std::path::Path;

    fn pockets() -> Vec<PocketPath> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/catalog.ron");
        let table = Catalog::load(&path).unwrap().setup(0).unwrap().table;
        table
            .geometry()
            .pockets
            .iter()
            .map(|p| PocketPath::new(&table, p))
            .collect()
    }

    fn entering(path: PocketPath, speed: f32, offset: f32, spin: f32) -> ReturnedBall {
        let p = path.center - path.outward * path.depth + path.tangent * offset;
        let mut ball = BallState::at_rest(Point::new(p.x, p.z), Quat::IDENTITY.to_array());
        let v = path.outward * speed;
        ball.velocity = Point::new(v.x, v.z);
        ball.angular_velocity = (Vec3::Y.cross(v) / path.ball_radius + spin * Vec3::Y).to_array();
        ReturnedBall::enter("test".into(), 0, &ball, &path).0
    }

    fn advance(balls: &mut [ReturnedBall], paths: &[PocketPath]) {
        super::advance(balls, paths, 1, 0.165, &mut Vec::new());
    }

    #[test]
    fn a_lining_hit_during_capture_is_timed_once_inside_the_cloth_tick() {
        for path in pockets() {
            let depth = 0.005;
            let speed = 6.5;
            let p = path.center + path.outward * (path.back_clearance(path.ball_radius) + depth);
            let mut ball = BallState::at_rest(Point::new(p.x, p.z), Quat::IDENTITY.to_array());
            let v = path.outward * speed;
            ball.velocity = Point::new(v.x, v.z);
            let (mut returned, contact) = ReturnedBall::enter("9".into(), 0, &ball, &path);
            let hit = contact.unwrap().impact("9", 17, DT, 0.165);
            assert_eq!(hit.kind, ImpactKind::PocketLining);
            assert_eq!(hit.tick, 17);
            assert!((hit.time_in_tick - (DT - depth / speed)).abs() < 0.000002);
            assert!(hit.impulse_ns > 0.9);
            let mut hits = Vec::new();
            super::advance(
                std::slice::from_mut(&mut returned),
                &[path],
                18,
                0.165,
                &mut hits,
            );
            assert!(hits.is_empty());
        }
    }

    #[test]
    fn a_slow_drop_misses_the_lining_but_both_speeds_land_on_the_return() {
        for path in pockets() {
            for speed in [0.08, 3.] {
                let mut balls = [entering(path, speed, 0., 0.)];
                let mut hits = Vec::new();
                for tick in 1..=480 {
                    super::advance(&mut balls, &[path], tick, 0.165, &mut hits);
                }
                let landing = hits.last().unwrap();
                assert_eq!(landing.kind, ImpactKind::ReturnRail);
                assert_eq!(landing.position, path.rail(0.).0);
                assert!(landing.incoming.y < -1. && landing.outgoing.y > 0.);
                assert!(hits.iter().all(|h| {
                    h.ball == "test" && (0.0..=DT).contains(&h.time_in_tick) && h.impulse_ns > 0.
                }));
                if speed < 1. {
                    assert_eq!(hits.len(), 1, "{hits:?}");
                } else {
                    assert_eq!(hits.len(), 2, "{hits:?}");
                    assert_eq!(hits[0].kind, ImpactKind::PocketLining);
                    assert!(hits[0].impulse_ns > 0.4);
                    assert!(hits[0].time_secs() + 0.1 < landing.time_secs());
                }
            }
        }
    }

    #[test]
    fn the_rear_lip_captures_low_balls_deflects_grazes_and_clears_high_arcs() {
        for path in pockets() {
            let r = path.ball_radius;
            let lip = PocketPath::lining_heights(r)[1];
            let fire = |rise: f32| {
                let start = path.center
                    + path.outward * (path.radius - r - 0.005)
                    + Vec3::Y * (lip + rise * r);
                let initial = path.outward * 6.;
                let fall = Vec3::NEG_Y * G * DT;
                let mut end = Step::new(
                    Transform::from_translation(start + (initial + 0.5 * fall) * DT),
                    bevy_rapier3d::prelude::Velocity::linear(initial + fall),
                    crate::Support::Air,
                );
                path.rim(start, &mut end)
            };
            assert!(matches!(fire(0.), Some(RimContact::Capture)));
            assert!(fire(1.1).is_none());
            let Some(RimContact::Rebound {
                at,
                p,
                before,
                after,
            }) = fire(0.6)
            else {
                panic!("a ball brushing the lip should deflect");
            };
            assert!((0.0..DT).contains(&at));
            assert!(after.y > 0. && after.length() < before.length());
            let edge = path.center + path.outward * path.radius + Vec3::Y * lip;
            assert!((p.distance(edge) - r).abs() < 1e-6);
        }
    }

    #[test]
    fn hard_shots_drop_after_hitting_the_back_of_the_pocket() {
        let dt = DT / SUBSTEPS as f32;
        for path in pockets().into_iter().take(2) {
            let r = path.ball_radius;
            for speed in [2., 5., 6.5, 12.] {
                for (offset, slope) in [
                    (-0.012, 0.),
                    (-0.008, 0.),
                    (0., 0.),
                    (0.008, 0.),
                    (0.012, 0.),
                    (-0.004, 0.28),
                    (0.004, -0.28),
                ] {
                    for spin in [-120., 0., 120.] {
                        for roll in [-0.4, 0., 1.] {
                            let mut b = entering(path, speed, offset, spin);
                            b.velocity += path.tangent * slope * speed;
                            b.spin = Vec3::Y.cross(b.velocity) * (roll / r) + Vec3::Y * spin;
                            for _ in 0..50 {
                                b.fall(&path, dt, None);
                                if b.velocity.dot(path.outward) < 0.95 * speed {
                                    break;
                                }
                            }
                            assert!(b.velocity.y < 0. && b.velocity.xz().length() < 0.5, "{b:?}");
                            // Bound the full length of the path, since an orbit can
                            // finish close to where it started. Allow a small recoil.
                            let mut travel = 0.;
                            for _ in 0..100 {
                                let pos = b.pose.position;
                                b.fall(&path, dt, None);
                                assert!(b.pose.position.y < pos.y, "{b:?}");
                                travel += pos.xz().distance(b.pose.position.xz());
                                if b.pose.position.y < -r {
                                    break;
                                }
                            }
                            assert!(b.pose.position.y < -r && travel < r, "{travel} m: {b:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn cotton_yields_under_load_and_guides_the_ball_back_inward() {
        let dt = DT / SUBSTEPS as f32;
        for path in pockets().into_iter().take(2) {
            let (center, radius) = path.section(0.45);
            let mut b = entering(path, 0., 0., 0.);
            b.pose.position = center + path.tangent * (radius - path.ball_radius);
            b.velocity = path.tangent * 0.55 - Vec3::Y * 0.3;
            let mut stretch = 0_f32;
            for i in 0..30 {
                b.fall(&path, dt, None);
                let at = b.pose.position;
                stretch = stretch.max(path.bag_wall(at, at.y / path.neck.y).1);
                assert!(b.velocity.y < 0.);
                if i == 0 {
                    // The yarn takes up the load over several substeps.
                    assert!((0.0..0.55).contains(&b.velocity.dot(path.tangent)));
                }
            }
            assert!((0.0005..0.0043).contains(&stretch), "{stretch}");
            assert!(b.velocity.dot(path.tangent) < 0.);
        }
    }

    #[test]
    fn slow_and_fast_spinning_balls_land_bounce_and_stop_on_both_wires() {
        for path in pockets() {
            let r = path.ball_radius;
            for speed in [0.02, 0.16, 0.55, 2., 5.] {
                for (offset, spin) in [(-0.012, -110.), (0., 0.), (0.012, 110.)] {
                    let mut balls = [entering(path, speed, offset, spin)];
                    let mut hop = 0_f32;
                    let mut bounced_back = false;
                    let mut rebounded = false;
                    for _ in 0..720 {
                        advance(&mut balls, &[path]);
                        let b = &balls[0];
                        let travel = b.pose.position.distance(b.previous.position);
                        assert!(
                            travel <= speed.max(2.6) * DT + 0.002,
                            "step {travel} at {speed}: {b:?}"
                        );
                        assert!(b.pose.rotation.is_normalized());
                        if let Motion::Rolling {
                            hop: height, speed, ..
                        } = b.motion
                        {
                            hop = hop.max(height);
                            bounced_back |= speed < 0.;
                        }
                        rebounded |= b.velocity.dot(path.outward) < -0.1;
                        if b.parked() {
                            break;
                        }
                    }
                    let b = &balls[0];
                    assert!(b.parked(), "{speed}, {offset}, {spin}: {b:?}");
                    assert!((0.001..0.024).contains(&hop) && bounced_back, "{hop} {b:?}");
                    if speed >= 2. {
                        assert!(rebounded, "speed={speed} offset={offset} spin={spin}");
                    }
                    for wire in path.wires(path.rail_length()) {
                        let distance = b.pose.position.distance(wire);
                        assert!((distance - r - path.wire_radius()).abs() < 1e-5);
                    }
                }
            }
        }
    }

    #[test]
    fn a_ball_committed_at_the_rim_never_balances_there_forever() {
        for path in pockets().into_iter().take(2) {
            for speed in [0., 0.07, 0.17, 0.7, 3.8] {
                for offset in [-0.012, 0., 0.012] {
                    for side in [-1., 0., 1.] {
                        for spin in [-120., 0., 120.] {
                            let mut b = entering(path, speed, offset, 0.);
                            if speed < 0.18 {
                                // Just beyond the curved shelf, still riding the lip.
                                b.pose.position -=
                                    path.outward * (path.shelf.inset(offset) - 0.00051);
                            }
                            b.velocity += path.tangent * side * speed * 0.32;
                            b.spin = Vec3::Y.cross(path.outward) * spin + Vec3::Y * spin * side;
                            for _ in 0..720 {
                                advance(std::slice::from_mut(&mut b), &[path]);
                                if b.parked() {
                                    break;
                                }
                            }
                            assert!(
                                b.parked(),
                                "speed {speed} across {offset} spin {spin}, {side}: {b:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn balls_arriving_at_a_busy_mouth_contact_before_handing_off_to_gravity() {
        for path in pockets() {
            for delay in [8, 12, 18, 24] {
                let mut first = [entering(path, 2., 0., 0.)];
                let mut velocity = path.outward * 2.;
                let mut at = first[0].pose.position - velocity * (delay as f32 * DT);
                let mut hit = false;
                for _ in 0..delay + 1 {
                    let previous = at;
                    advance(&mut first, &[path]);
                    at += velocity * DT;
                    hit |= first[0]
                        .meet_near_mouth(&path, &mut at, &mut velocity)
                        .is_some();
                    assert!(at.distance(previous) < 0.012);
                    assert!(at.y >= path.ball_radius);
                    assert!(at.distance(first[0].pose.position) >= 2. * path.ball_radius - 1e-6);
                }
                if path.outward.x == 0. && delay == 12 {
                    assert!(hit);
                }
            }
        }
    }

    #[test]
    fn consecutive_balls_keep_their_separation_through_the_neck_and_bend() {
        for path in pockets().into_iter().take(2) {
            for delay in [28, 32, 36, 44, 64, 120] {
                let mut balls = vec![entering(path, 2., 0., 0.)];
                for tick in 0..900 {
                    if tick == delay {
                        receive(&mut balls, entering(path, 2., 0., 0.));
                    }
                    advance(&mut balls, &[path]);
                    if balls.len() == 2 {
                        let separation = balls[0].pose.position.distance(balls[1].pose.position);
                        assert!(
                            separation >= 2. * path.ball_radius - 1e-5,
                            "overlap {separation} at {tick} after {delay}: {balls:?}"
                        );
                        let travel = balls[1].pose.position.distance(balls[1].previous.position);
                        assert!(
                            travel < 0.014,
                            "jump {travel} at {tick} after {delay}: {balls:?}"
                        );
                        if balls.iter().all(ReturnedBall::parked) {
                            break;
                        }
                    }
                }
                assert!(balls.iter().all(ReturnedBall::parked), "{balls:?}");
            }
        }
    }
}
