//! Ballistic free motion and unilateral contact with the slate and rail deck.
//! Rapier sweeps the mean velocity. On a free step we restore the exact end
//! state, and on contact we sample the trajectory at the time of impact.
use super::*;
use billiards_domain::{END_RAIL_RUN, SIDE_RAIL_RUN, TableSpec, rail_height};

pub const GRAVITY: f32 = 9.81;
pub const MIN_HOP_M: f32 = 0.00005;
const MIN_RISE: f32 = 2. * GRAVITY * MIN_HOP_M;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Support {
    #[default]
    Cloth,
    Air,
    RailTop,
}

/// The first impulse that releases a supported ball can belong to either
/// side of a contact pair. Keep the departing velocity before free fall.
#[derive(Clone, Copy, Debug)]
pub(super) struct Departure {
    pub at: f32,
    pub p: Vec3,
    pub velocity: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Landing {
    pub at: f32,
    pub p: Vec3,
    pub before: Vec3,
    pub after: Vec3,
    pub support: Support,
}

impl Landing {
    pub fn impact(self, tick: u64, ball: &str, mass: f32) -> Impact {
        Impact {
            tick,
            time_in_tick: self.at,
            ball: ball.into(),
            kind: if self.support == Support::RailTop {
                ImpactKind::RailTop
            } else {
                ImpactKind::Bed
            },
            position: self.p,
            incoming: self.before,
            outgoing: self.after,
            impulse_ns: mass * (self.after.y - self.before.y),
        }
    }
}

pub(super) fn rises(speed: f32) -> bool {
    speed > 0. && speed * speed >= MIN_RISE
}

/// Horizontal impulse per unit mass is bounded by both Coulomb friction and
/// the impulse required to roll. For a solid sphere the effective mass is 2m/7.
pub(super) fn bounce(v: &mut Velocity, radius: f32, cloth: &ClothSpec) -> Support {
    let down = -v.linear.y;
    let up = down * cloth.bed_restitution;
    v.linear.y = if rises(up) { up } else { 0. };
    let arm = Vec3::NEG_Y * radius;
    let slip = (v.linear + v.angular.cross(arm)).with_y(0.);
    // Collapse only the invisible vertical motion. Keeping the tangential
    // response continuous avoids a backwards step in launch speed at cutoff.
    let impulse = (-slip * (2. / 7.)).clamp_length_max(cloth.bed_friction * (down + up));
    v.linear += impulse;
    v.angular += arm.cross(impulse) * (2.5 / radius.powi(2));
    if v.linear.y > 0. {
        Support::Air
    } else {
        Support::Cloth
    }
}

pub(super) fn beyond(p: Vec3, table: &TableSpec) -> bool {
    p.x.abs() > 0.5 * table.length_m + END_RAIL_RUN
        || p.z.abs() > 0.5 * table.width_m + SIDE_RAIL_RUN
}

/// The rear half of the pocket is round, in front of that it follows the
/// opening between the two facings. The rubber takes precedence at the jaws.
pub(super) fn opening(geometry: &TableGeometry, p: Point) -> Option<usize> {
    geometry.pockets.iter().position(|pocket| {
        let [a, b] = pocket.capture;
        let rel = p - (a + b) * 0.5;
        let along = rel.dot(pocket.outward);
        let side = Point::new(-pocket.outward.z, pocket.outward.x);
        let half = 0.5 * (b - a).length();
        if along >= 0. {
            rel.length() <= half
        } else {
            let width = pocket.shelf_edge.half_width;
            let depth = (a - pocket.shelf_edge.ends[0]).dot(pocket.outward);
            rel.dot(side).abs() <= width && along >= -depth - pocket.shelf_edge.sag
        }
    })
}

fn deck(p: Vec3, table: &TableSpec, geometry: &TableGeometry) -> bool {
    if beyond(p, table) || (p.x.abs() < 0.5 * table.length_m && p.z.abs() < 0.5 * table.width_m) {
        return false;
    }
    let at = point(p);
    geometry.over_cushion(at) || (opening(geometry, at).is_none() && !geometry.on_slate(at))
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Step {
    pub pose: Transform,
    pub v: Velocity,
    pub support: Support,
    pub landing: Option<Landing>,
    pub departure: Option<Departure>,
}

impl Step {
    pub fn new(pose: Transform, v: Velocity, support: Support) -> Self {
        Self {
            pose,
            v,
            support,
            landing: None,
            departure: None,
        }
    }

    fn drift(&mut self, mean: Velocity, dt: f32) {
        self.pose.translation += mean.linear * dt;
        self.pose.rotation =
            (Quat::from_scaled_axis(mean.angular * dt) * self.pose.rotation).normalize();
    }

    /// The old on-cloth analytic integrator still advances only the supported
    /// interval. No friction or spin decay is applied to a ball in free flight.
    pub fn supported(&mut self, setup: &Setup, dt: f32, after_rail: bool) -> (Velocity, bool) {
        let (mean, sliding) = cloth::advance(
            &mut self.v,
            setup.table.ball_radius_m,
            &setup.cloth,
            dt,
            after_rail,
        );
        self.drift(mean, dt);
        (mean, sliding)
    }

    fn ballistic(&mut self, dt: f32) {
        let mut mean = self.v;
        mean.linear.y -= 0.5 * GRAVITY * dt;
        self.drift(mean, dt);
        self.v.linear.y -= GRAVITY * dt;
    }

    /// Descending root, using the conjugate to avoid cancellation on approach.
    fn crosses(&self, y: f32, dt: f32) -> Option<f32> {
        let h = self.pose.translation.y - y;
        let u = self.v.linear.y;
        let disc = u * u + 2. * GRAVITY * h;
        if disc < 0. || (h < 0. && u <= 0.) {
            return None;
        }
        let t = if u < 0. {
            2. * h / (disc.sqrt() - u)
        } else {
            (u + disc.sqrt()) / GRAVITY
        };
        (0.0..=dt).contains(&t).then_some(t)
    }

    pub fn air(&mut self, setup: &Setup, geometry: &TableGeometry, dt: f32, offset: f32) {
        let r = setup.table.ball_radius_m;
        let crown = r + rail_height(r);
        let at = |t| self.pose.translation + self.v.linear * t;
        let hit = self
            .crosses(crown, dt)
            .filter(|&t| deck(at(t), &setup.table, geometry))
            .map(|t| (t, crown, Support::RailTop))
            .or_else(|| {
                self.crosses(r, dt)
                    .filter(|&t| geometry.on_slate(point(at(t))))
                    .map(|t| (t, r, Support::Cloth))
            });
        let Some((t, y, support)) = hit else {
            self.ballistic(dt);
            return;
        };
        self.ballistic(t);
        self.pose.translation.y = y;
        self.land(setup, support, offset + t);
        // Even the smallest retained rebound takes >6 ms to return, longer
        // than a 240 Hz tick. There can only be one free landing here.
        let tail = dt - t;
        if self.support == Support::Air {
            self.ballistic(tail);
        } else if tail > 0. {
            self.supported(setup, tail, false);
        }
    }

    fn land(&mut self, setup: &Setup, support: Support, at: f32) {
        let before = self.v.linear;
        self.support =
            if bounce(&mut self.v, setup.table.ball_radius_m, &setup.cloth) == Support::Air {
                Support::Air
            } else {
                support
            };
        self.landing = Some(Landing {
            at,
            p: self.pose.translation,
            before,
            after: self.v.linear,
            support,
        });
    }

    /// Finish an impact on a supported ball. The support can push upwards
    /// but must never cancel an outward impulse. Contact on a descending
    /// ball over a pocket has no floor reaction.
    pub fn after_contact(&mut self, setup: &Setup, geometry: &TableGeometry, at: f32) {
        self.after_contact_until(setup, geometry, at, DT);
    }

    /// Evaluate the outgoing path up to a possible second contact in this tick.
    pub fn after_contact_until(
        &mut self,
        setup: &Setup,
        geometry: &TableGeometry,
        at: f32,
        until: f32,
    ) {
        let r = setup.table.ball_radius_m;
        let supported = self.support != Support::Air;
        let floor = if self.support == Support::RailTop {
            r + rail_height(r)
        } else {
            r
        };
        if self.pose.translation.y <= floor + 1e-6
            && (self.support != Support::Air || geometry.on_slate(point(self.pose.translation)))
        {
            self.pose.translation.y = floor;
            let support = if self.support == Support::RailTop {
                Support::RailTop
            } else {
                Support::Cloth
            };
            if self.v.linear.y < 0. {
                self.land(setup, support, at);
            } else if rises(self.v.linear.y) {
                self.support = Support::Air;
            } else {
                self.v.linear.y = 0.;
                self.support = support;
            }
        } else {
            self.support = Support::Air;
        }
        if supported && self.support == Support::Air && self.v.linear.y > 0. {
            self.departure = Some(Departure {
                at: at.max(0.),
                p: self.pose.translation,
                velocity: self.v.linear,
            });
        }
        let tail = until - at;
        if self.support == Support::Air {
            self.air(setup, geometry, tail, at);
        } else {
            // As in the original first-touch solver, the sweep already
            // accounted for the cloth traction of this step.
            self.drift(self.v, tail);
        }
    }

    pub fn check_edge(&mut self, setup: &Setup, geometry: &TableGeometry) {
        if self.support == Support::RailTop && !deck(self.pose.translation, &setup.table, geometry)
        {
            self.support = Support::Air;
        }
    }
}
