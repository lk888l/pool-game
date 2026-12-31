//! Integrate only the loaded intervals of a contact island. Drift to the
//! midpoint, solve the entire set of forces there, then finish the drift.
//! Impulses are divided by m. All balls share I = 2 m R² / 5.
use super::*;
use bevy::math::DVec3;
use billiards_domain::rail_height;
use contacts::{Active, Body, Events, Frame, Link, Other};

#[derive(Default)]
pub(super) struct Workspace {
    #[cfg(test)]
    pub trace: Option<Vec<calibration::Sample>>,
    rows: Vec<Row>,
    beds: Vec<Bed>,
}

#[derive(Default, Clone, Copy)]
struct Bed {
    impulse: DVec3,
    contacts: usize,
    speed: f64,
    before: DVec3,
}

impl Bed {
    // The slate is unilateral. Reproject the total impulse, allowing
    // pressure to decrease during iteration without ever pulling down.
    fn solve(&mut self, b: &mut Body, r: f64, mu: f64) {
        let load = (self.impulse.y - b.v.y).max(0.);
        if load == 0. && self.impulse == DVec3::ZERO {
            return;
        }
        let arm = -DVec3::Y * r;
        let slip = (b.v + b.w.cross(arm)).with_y(0.);
        let drag = (self.impulse.with_y(0.) - slip * (2. / 7.)).clamp_length_max(mu * load);
        let next = drag.with_y(load);
        let change = next - self.impulse;
        b.v += change;
        b.w += arm.cross(change) * (2.5 / (r * r));
        self.impulse = next;
    }
}

struct Row {
    link: usize,
    n: DVec3,
    start_speed: f64,
    load: f64,
    normal: f64,
    tangent: DVec3,
}

// Relative velocity in an orthonormal contact frame. On a level nose the
// normal compression is horizontal and the effective friction arm is raised.
fn slip(link: &Link, bodies: &[Body], n: DVec3, r: f64, planar: bool) -> DVec3 {
    let a = &bodies[link.a];
    if let Some(b) = link.second(bodies) {
        let v = a.v - b.v + (a.w + b.w).cross(n * r);
        return v - n * v.dot(n);
    }
    if planar {
        let t = DVec3::Y.cross(n);
        let arm = nose_arm(n) * r;
        t * (a.v + a.w.cross(arm)).dot(t) + DVec3::Y * (a.v.y - r * a.w.dot(t))
    } else {
        let v = a.v + a.w.cross(n * r);
        v - n * v.dot(n)
    }
}

fn nose_arm(n: DVec3) -> DVec3 {
    let lift = NOSE_LIFT as f64;
    n * (1. - lift * lift).sqrt() + DVec3::Y * lift
}

impl Row {
    fn solve(&mut self, link: &Link, balls: &mut [Body], r: f64, h: f64) {
        let state = link.active.as_ref().unwrap();
        let n = self.n;
        let i = link.a;
        let (other, inv) = match link.other {
            Other::Ball(j) => (balls[j].v, 2.),
            Other::Rail(..) => (DVec3::ZERO, 1.),
        };
        // Evaluate max(0, K δ^(3/2) (1 + α δ')) with the midpoint
        // speed. Remove this row's previous iterate from the free term.
        let u = (balls[i].v - other).dot(n) + inv * self.normal;
        let j = (self.load * (1. + 0.5 * state.alpha * (self.start_speed + u))
            / (1. + 0.5 * inv * state.alpha * self.load))
            .max(0.);
        let dn = j - self.normal;
        self.normal = j;
        balls[i].v -= n * dn;
        if let Other::Ball(b) = link.other {
            balls[b].v += n * dn;
        }
        if state.planar {
            // The high nose presses into the slate during compression.
            balls[i].v.y -= NOSE_LIFT as f64 * dn;
        }
        if state.mu == 0. {
            return;
        }
        let mass_inv = 3.5 * inv;
        let trial = slip(link, balls, n, r, state.planar) + self.tangent * mass_inv;
        let next = state
            .shear
            .trial(trial, h, mass_inv)
            .clamp_length_max(state.mu * j);
        let change = next - self.tangent;
        self.tangent = next;
        let torque = if state.planar {
            change.with_y(0.).cross(nose_arm(n)) + DVec3::Y.cross(n) * change.y
        } else {
            change.cross(n)
        };
        let spin = torque * (2.5 / r);
        balls[i].v -= change;
        balls[i].w += spin;
        if let Other::Ball(b) = link.other {
            balls[b].v += change;
            balls[b].w += spin;
        }
    }
}

impl Workspace {
    pub fn prepare(&mut self, bodies: usize, candidates: usize) {
        self.beds.resize(bodies, Bed::default());
        self.rows.clear();
        self.rows.reserve(candidates);
    }

    pub fn step(
        &mut self,
        f: &Frame,
        ids: &[usize],
        balls: &mut [Body],
        links: &mut [Link],
        events: &mut Events,
        window: std::ops::Range<f64>,
    ) -> f64 {
        self.rows.clear();
        let now = window.start;
        let h = self.midpoint(f, ids, balls, links, window.end - now);
        self.load_contacts(f, balls, links, events, now, h);
        self.solve_constraints(f, ids, balls, links, h);
        for &i in ids {
            let b = &mut balls[i];
            if b.v == DVec3::ZERO && b.w == DVec3::ZERO && b.support != Support::Air && !b.lifting {
                continue;
            }
            let bed = self.beds[i];
            b.finish(f, h, now, bed);
        }
        #[cfg(test)]
        if let Some(samples) = &mut self.trace {
            let mut force = [0., 0.];
            for row in &self.rows {
                let rail = matches!(links[row.link].other, Other::Rail(..));
                force[usize::from(rail)] += row.normal * f.materials.mass / h;
            }
            samples.push(calibration::Sample {
                time: (f.tick - 1) as f64 / HZ + now + h,
                force,
                x: balls.iter().map(|b| b.p.x).collect(),
            });
        }
        h
    }

    // Select the local resolution before advancing any position. Store
    // incident speed scales from the previous step, never partial values
    // from links that happened to be visited first in this step.
    fn midpoint(
        &mut self,
        f: &Frame,
        ids: &[usize],
        balls: &mut [Body],
        links: &[Link],
        remaining: f64,
    ) -> f64 {
        let mut fast = false;
        for &i in ids {
            let b = &balls[i];
            self.beds[i] = Bed {
                before: b.w,
                ..Bed::default()
            };
        }
        let mut count = 0;
        for l in links.iter() {
            if let Some(c) = &l.active {
                count += 1;
                fast |= balls[l.a].v.length_squared() > 4.5 * 4.5
                    || l.second(balls)
                        .is_some_and(|b| b.v.length_squared() > 4.5 * 4.5);
                fast |= c.speed > 4.5;
                self.beds[l.a].speed = self.beds[l.a].speed.max(c.speed);
                if let Other::Ball(j) = l.other {
                    self.beds[j].speed = self.beds[j].speed.max(c.speed);
                }
            }
        }
        if count == 0 {
            // At a new onset, use only pairs within the next microstep.
            // A fast bystander elsewhere in this island has no vote.
            fast = links.iter().any(|l| {
                let a = &balls[l.a];
                let b = l.second(balls);
                let v = a.v - b.map_or(DVec3::ZERO, |b| b.v);
                if v.length_squared() <= 4.5 * 4.5
                    && a.v.length_squared() <= 4.5 * 4.5
                    && !b.is_some_and(|b| b.v.length_squared() > 4.5 * 4.5)
                {
                    return false;
                }
                let (d, rest) = l.offset(f, balls);
                d.dot(v) > 0. && d.length_squared() <= (rest + v.length() * f.max_step).powi(2)
            });
        }
        let h = remaining.min(if fast || count > 1 {
            f.max_step * 0.5
        } else {
            f.max_step
        });
        for &i in ids {
            let b = &mut balls[i];
            b.p += b.v * (0.5 * h);
            if b.support == Support::Cloth && !f.on_slate(b.p) {
                b.support = Support::Air;
            }
        }
        h
    }

    fn load_contacts(
        &mut self,
        f: &Frame,
        balls: &mut [Body],
        links: &mut [Link],
        events: &mut Events,
        now: f64,
        h: f64,
    ) {
        let r = f.materials.radius;
        let cloth = &f.table.setup.cloth;
        for (index, link) in links.iter_mut().enumerate() {
            let (offset, d) = link.offset(f, balls);
            let gap2 = offset.length_squared();
            if gap2 >= d * d || gap2 <= 1e-24 {
                if let Some(active) = link.active.take() {
                    release(f, balls, link, active, events);
                }
                continue;
            }
            let a = &balls[link.a];
            let distance = gap2.sqrt();
            let delta = d - distance;
            let mut n = offset / distance;
            let second = link.second(balls);
            let planar = second.is_none()
                && link
                    .active
                    .as_ref()
                    .map_or(a.support == Support::Cloth, |c| c.planar);
            let (nose_at_start, gradient) = if second.is_none() && !planar {
                let (value, tilt) = cushion::nose_correction(a.p.y, r);
                n.y += tilt;
                let length = n.length();
                n /= length;
                (value, length)
            } else {
                (0., 1.)
            };
            let approach = (a.v - second.map_or(DVec3::ZERO, |b| b.v)).dot(n);
            if link.active.is_none() {
                // Round-off in an authored frozen rack is not an impact.
                if approach <= 0. {
                    continue;
                }
                // A pre-loaded neighbour can begin to compress with almost
                // zero relative speed. Use the driving contact's velocity
                // scale in this case to avoid a singular damping coefficient.
                let drive = match link.other {
                    Other::Ball(j) => self.beds[j].speed.max(self.beds[link.a].speed),
                    Other::Rail(..) => self.beds[link.a].speed,
                };
                // Transmit the incident scale along a loaded chain. Repeatedly
                // halving it at each frozen link would make damping grow
                // exponentially with the number of touching balls.
                let speed = approach.max(drive);
                let (source, mu, peak_slip, e, jaw) = match link.other {
                    Other::Ball(j) => {
                        let b = &balls[j];
                        let source = if link.a != 0 && b.v.length_squared() > a.v.length_squared() {
                            j
                        } else {
                            link.a
                        };
                        let s = slip(link, balls, n, r, false).length();
                        let mu = material::grip(cloth, s);
                        let e = cloth.ball_restitution
                            - cloth.ball_restitution_drop * cloth.ball_loss_fraction(speed as f32);
                        (source, mu, s, e, false)
                    }
                    Other::Rail(k, _) => {
                        let e = cloth.rail_restitution
                            - cloth.rail_restitution_drop
                                * cloth.impact_loss_fraction(speed as f32);
                        (
                            link.a,
                            cloth.rail_friction as f64,
                            0.,
                            e,
                            f.table.cushions[k].jaw(n),
                        )
                    }
                };
                let back = (delta / approach).min(0.5 * h);
                let b = &balls[source];
                let active = Active {
                    tick: f.tick,
                    at: (now + 0.5 * h - back) as f32,
                    source,
                    position: (b.p - b.v * back).as_vec3(),
                    incoming: b.v.as_vec3(),
                    jaw,
                    planar,
                    nose_at_start,
                    speed,
                    alpha: material::damping(e as f64, speed),
                    mu,
                    peak_slip,
                    shear: default(),
                    impulse: 0.,
                    peak: 0.,
                    initial_spin: b.w,
                    shared: false,
                };
                let centre = |body: &Body| (body.p - body.v * back).as_vec3();
                events.started.push(contacts::Onset {
                    at: active.at,
                    a: link.a,
                    other: link.other,
                    positions: [centre(a), second.map_or(Vec3::ZERO, centre)],
                });
                link.active = Some(active);
            }
            let ball_slip = matches!(link.other, Other::Ball(_))
                .then(|| slip(link, balls, n, r, false).length());
            let mat = match link.other {
                Other::Ball(j) => {
                    self.beds[j].contacts += 1;
                    balls[link.a].after_rail = false;
                    balls[j].after_rail = false;
                    f.materials.resin
                }
                Other::Rail(..) => f.materials.rubber,
            };
            self.beds[link.a].contacts += 1;
            let c = link.active.as_mut().unwrap();
            // Track the peak tangential slip reached during this contact.
            // Isolated pairs peak at onset (matching TP A.14's incident-slip
            // fit), while frozen neighbours in a rack start near zero slip and
            // must release from the static peak once the wave accelerates them.
            if let Some(s) = ball_slip {
                c.peak_slip = c.peak_slip.max(s);
                c.mu = material::grip(cloth, c.peak_slip);
            }
            c.peak = c.peak.max(delta);
            let stiffness = mat.k * delta.sqrt();
            if c.mu != 0. {
                c.shear.transport(n, stiffness * mat.shear_ratio);
            }
            self.rows.push(Row {
                link: index,
                n,
                start_speed: approach,
                load: h * stiffness * delta * gradient,
                normal: 0.,
                tangent: DVec3::ZERO,
            });
        }
    }

    fn solve_constraints(
        &mut self,
        f: &Frame,
        ids: &[usize],
        balls: &mut [Body],
        links: &mut [Link],
        h: f64,
    ) {
        let r = f.materials.radius;
        let cloth = &f.table.setup.cloth;
        // Symmetric projected Gauss-Seidel sweeps. Apply differences of
        // iterates, never the full friction or restitution more than once.
        let passes = if self.rows.len() > 1 { 4 } else { 2 };
        for pass in 0..passes {
            for j in 0..self.rows.len() {
                let k = if pass % 2 == 0 {
                    j
                } else {
                    self.rows.len() - 1 - j
                };
                let row = &mut self.rows[k];
                row.solve(&links[row.link], balls, r, h);
            }
            for &i in ids {
                if self.beds[i].contacts > 0 && balls[i].support != Support::Air {
                    self.beds[i].solve(&mut balls[i], r, cloth.bed_friction as f64);
                }
            }
        }
        for row in &self.rows {
            let link = &mut links[row.link];
            let c = link.active.as_ref().unwrap();
            let v = slip(link, balls, row.n, r, c.planar);
            let c = link.active.as_mut().unwrap();
            c.impulse += row.normal;
            if c.mu != 0. {
                c.shear.advance(v, h, row.normal * c.mu);
            }
            c.shared |= self.beds[link.a].contacts > 1;
        }
    }
}

fn release(f: &Frame, balls: &mut [Body], link: &Link, c: Active, events: &mut Events) {
    let b = &mut balls[c.source];
    if let Other::Rail(..) = link.other
        && c.planar
        && !c.shared
    {
        b.after_rail = true;
        let scale = f.table.setup.cloth.rail_roll_loss_scale as f64;
        if scale != 1. && c.mu > 0. {
            let t = DVec3::Y.cross(c.shear.normal());
            let old = c.initial_spin.dot(t);
            let loss = old - b.w.dot(t);
            if old * loss > 0. {
                let scaled = (scale * loss.abs())
                    .min(old.abs().max(loss.abs()))
                    .copysign(loss);
                b.w += t * (loss - scaled);
            }
        }
    }
    events.released.push((link.a, link.other, c, b.v.as_vec3()));
}

impl Body {
    // Gravity-loaded cloth friction is separate from the instantaneous
    // pressure reaction in Bed::solve. Bound the rolling transition even
    // if it occurs inside this short step.
    fn traction(&mut self, cloth: &ClothSpec, r: f64, h: f64) {
        let arm = -DVec3::Y * r;
        let slip = self.v + self.w.cross(arm);
        let speed = slip.length();
        let mut roll = h;
        if speed > 1e-12 {
            let scale = if self.after_rail {
                cloth.rail_roll_loss_scale as f64
            } else {
                1.
            };
            let accel = cloth.slide_friction as f64 * GRAVITY as f64 * scale;
            let duration = (2. / 7.) * speed / accel;
            let change = slip * (-accel * h.min(duration) / speed);
            self.v += change;
            self.w += arm.cross(change) * (2.5 / (r * r));
            roll -= duration;
        }
        self.w.y = (self.w.y.abs() - cloth.spin_decel_rad_s2 as f64 * h)
            .max(0.)
            .copysign(self.w.y);
        if roll > 0. {
            self.after_rail = false;
            let speed = self.v.length();
            if speed > 0. {
                let a0 = cloth::roll_decel_f64(cloth, speed);
                let drag = cloth::roll_decel_f64(cloth, (speed - 0.5 * a0 * roll).max(0.));
                self.v *= (1. - roll * drag / speed).max(0.);
            }
            self.w = (DVec3::Y.cross(self.v) / r).with_y(self.w.y);
        }
    }

    fn finish(&mut self, f: &Frame, h: f64, now: f64, bed: Bed) {
        let r = f.materials.radius;
        let setup = &f.table.setup;
        let was_air = self.support == Support::Air;
        let gravity = GRAVITY as f64 * h;
        // The upward contact impulse first unloads the weight carried by
        // the cloth. A smaller impulse cannot start a flight, even briefly.
        if !was_air && self.v.y > gravity {
            self.lifting = true;
            self.support = Support::Air;
        }
        if self.support == Support::Air {
            self.v.y -= gravity;
            self.after_rail = false;
        } else {
            let supported_time = h - self.v.y.max(0.) / GRAVITY as f64;
            self.v.y = 0.;
            self.traction(&setup.cloth, r, supported_time.max(0.));
        }
        self.p += self.v * (0.5 * h);
        let rot = ((bed.before + self.w) * (0.25 * h)).as_vec3();
        self.rotation = (Quat::from_xyzw(rot.x, rot.y, rot.z, 1.) * self.rotation).normalize();

        if self.support != Support::Air {
            return;
        }
        let top = r + rail_height(r as f32) as f64;
        let deck = self.p.y <= top
            && self.p.y > top - 0.002
            && flight::deck(self.p.as_vec3(), &setup.table, f.geometry);
        let floor = if deck { top } else { r };
        if self.p.y <= floor && self.v.y <= 0. && (deck || f.on_slate(self.p)) {
            self.p.y = floor;
            let support = if deck {
                Support::RailTop
            } else {
                Support::Cloth
            };
            if self.lifting {
                // Tiny displacement while still under load is not a free fall.
                self.v.y = 0.;
                self.support = support;
                self.lifting = false;
            } else {
                let mut v = self.velocity();
                let before = v.linear;
                self.support = if flight::bounce(&mut v, r as f32, &setup.cloth) == Support::Air {
                    Support::Air
                } else {
                    support
                };
                self.v = v.linear.as_dvec3();
                self.w = v.angular.as_dvec3();
                self.landing = Some(Landing {
                    at: (now + h) as f32,
                    p: self.p.as_vec3(),
                    before,
                    after: v.linear,
                    support,
                });
            }
        }
        if self.lifting && bed.contacts == 0 {
            self.lifting = false;
            let height = self.p.y - r + self.v.y.max(0.).powi(2) / (2. * GRAVITY as f64);
            if height < MIN_HOP_M as f64 && f.on_slate(self.p) {
                self.p.y = r;
                self.v.y = 0.;
                self.support = Support::Cloth;
            } else if self.v.y > 0. {
                self.departure = Some(Departure {
                    at: (now + h) as f32,
                    p: self.p.as_vec3(),
                    velocity: self.v.as_vec3(),
                });
            }
        }
    }
}
