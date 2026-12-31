//! Continuous collision scheduling. A broad-phase island only bounds the
//! work: every actual contact uses the very same force law, even at a rail.
use super::*;
use bevy::math::DVec3;
use material::{Materials, Shear};

pub(super) struct Frame<'a> {
    pub table: &'a ActiveTable,
    pub geometry: &'a TableGeometry,
    pub materials: Materials,
    pub tick: u64,
    pub max_step: f64,
}

impl<'a> Frame<'a> {
    fn new(table: &'a ActiveTable, state: &'a SimState) -> Self {
        Self {
            table,
            geometry: &state.bed.as_ref().unwrap().0,
            materials: Materials::new(&table.setup),
            tick: state.tick,
            max_step: 5e-6,
        }
    }
    pub fn on_slate(&self, p: DVec3) -> bool {
        let [x, z] = self.table.inner_slate;
        (p.x.abs() < x && p.z.abs() < z) || self.geometry.on_slate(point(p.as_vec3()))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Body {
    pub p: DVec3,
    pub v: DVec3,
    pub w: DVec3,
    pub rotation: Quat,
    pub support: Support,
    pub after_rail: bool,
    pub lifting: bool,
    pub landing: Option<Landing>,
    pub departure: Option<Departure>,
}

impl Body {
    fn new(pose: &Transform, v: Velocity, state: &ImpactState, r: f64) -> Self {
        let p = pose.translation.as_dvec3() + state.residual;
        let support = if v.linear.y != 0. || (p.y > r + 1e-6 && state.end_support == Support::Cloth)
        {
            Support::Air
        } else {
            state.end_support
        };
        Self {
            p,
            v: v.linear.as_dvec3(),
            w: v.angular.as_dvec3(),
            rotation: pose.rotation,
            support,
            after_rail: state.sliding,
            lifting: state.lifting,
            landing: None,
            departure: None,
        }
    }

    pub fn velocity(self) -> Velocity {
        Velocity {
            linear: self.v.as_vec3(),
            angular: self.w.as_vec3(),
        }
    }

    fn moving(&self) -> bool {
        self.v != DVec3::ZERO || self.w != DVec3::ZERO || self.support == Support::Air
    }

    /// Use the same analytic sliding/rolling/flight transition for both
    /// time-of-impact queries and the real motion. Keep small displacements
    /// relative to the starting position until the end of the interval.
    fn advance(&mut self, f: &Frame, at: f64, dt: f64) {
        if dt <= 0. || !self.moving() {
            return;
        }
        let setup = &f.table.setup;
        let mut step = Step::new(
            Transform::from_rotation(self.rotation),
            self.velocity(),
            self.support,
        );
        if self.support == Support::Air {
            step.pose.translation = self.p.as_vec3();
            step.air(setup, f.geometry, dt as f32, at as f32);
            self.p = step.pose.translation.as_dvec3();
            self.after_rail = false;
            if step.landing.is_some() {
                self.landing = step.landing;
            }
        } else {
            let (_, sliding) = step.supported(setup, dt as f32, self.after_rail);
            self.after_rail &= sliding;
            self.p += step.pose.translation.as_dvec3();
        }
        self.v = step.v.linear.as_dvec3();
        self.w = step.v.angular.as_dvec3();
        self.rotation = step.pose.rotation;
        self.support = step.support;
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Other {
    Ball(usize),
    Rail(usize, cushion::Span),
}

#[derive(Clone, Copy)]
pub(super) struct Link {
    pub a: usize,
    pub other: Other,
    pub active: Option<Active>,
}

/// One episode from true onset to separation. Neither the damping law
/// nor the accumulated impulse is reset on crossing a snapshot boundary.
#[derive(Clone, Copy)]
pub(super) struct Active {
    pub tick: u64,
    pub at: f32,
    pub source: usize,
    pub position: Vec3,
    pub incoming: Vec3,
    pub jaw: bool,
    pub planar: bool,
    pub nose_at_start: f64,
    pub speed: f64,
    pub alpha: f64,
    pub mu: f64,
    pub peak_slip: f64,
    pub shear: Shear,
    pub impulse: f64,
    pub peak: f64,
    pub initial_spin: DVec3,
    pub shared: bool,
}

impl Link {
    pub fn geometry(&self, f: &Frame, a: &Body, b: Option<&Body>) -> (DVec3, f64) {
        let r = f.materials.radius;
        match self.other {
            Other::Ball(_) => (b.unwrap().p - a.p, 2. * r),
            Other::Rail(i, span) => {
                let planar = self
                    .active
                    .map_or(a.support == Support::Cloth, |c| c.planar);
                let offset = f.table.cushions[i].offset(a.p, span, planar);
                let reference = self.active.as_ref().filter(|c| !c.planar);
                let correction = reference.map_or(0., |c| {
                    cushion::nose_correction(a.p.y, r).0 - c.nose_at_start
                });
                (offset, r + correction)
            }
        }
    }

    pub fn offset(&self, f: &Frame, bodies: &[Body]) -> (DVec3, f64) {
        self.geometry(f, &bodies[self.a], self.second(bodies))
    }

    pub fn second<'a>(&self, bodies: &'a [Body]) -> Option<&'a Body> {
        match self.other {
            Other::Ball(b) => Some(&bodies[b]),
            _ => None,
        }
    }

    pub fn key(&self) -> (usize, usize) {
        (
            self.a,
            match self.other {
                Other::Ball(j) => j,
                Other::Rail(i, _) => usize::MAX - i,
            },
        )
    }

    fn compressed_energy(&self, f: &Frame, bodies: &[Body]) -> f64 {
        let Some(c) = self.active else { return 0. };
        let (offset, r) = self.offset(f, bodies);
        let delta = (r - offset.length()).max(0.);
        let k = match self.other {
            Other::Ball(_) => f.materials.resin.k,
            Other::Rail(..) => f.materials.rubber.k,
        };
        (0.4 * k * delta.powf(2.5) + c.shear.energy()) * f.materials.mass
    }

    /// Solve the approaching root on short chords of a curved trajectory,
    /// then refine against the actual free path. A chord also detects a
    /// thin cut that exits again before the next sample.
    fn first(&self, f: &Frame, bodies: &[Body], now: f64, dt: f64) -> Option<f64> {
        let a = bodies[self.a];
        let b = self.second(bodies).copied();
        let mut speed = a.v.length() + b.map_or(0., |b| b.v.length());
        if speed == 0. && !a.moving() && !b.is_some_and(|b| b.moving()) {
            return None;
        }
        speed += 2. * GRAVITY as f64 * dt;
        let (mut offset, r) = self.geometry(f, &a, b.as_ref());
        if offset.length_squared() > (r + speed * dt).powi(2) {
            return None;
        }
        let sample = |t: f64| {
            let mut a = a;
            let mut b = b;
            a.advance(f, now, t);
            if let Some(q) = &mut b {
                q.advance(f, now, t);
            }
            self.geometry(f, &a, b.as_ref()).0
        };
        // 1/1920 s at most, with a sub-micron ballistic chord error.
        let count = (dt * 1920.).ceil().max(1.) as usize;
        let h = dt / count as f64;
        for k in 0..count {
            let t = k as f64 * h;
            let next = sample(t + h);
            let travel = offset - next;
            let dot = offset.dot(travel);
            let gap = offset.length_squared() - r * r;
            let disc = dot * dot - travel.length_squared() * gap;
            if dot > 0. && disc >= 0. {
                let frac = gap / (dot + disc.sqrt());
                if frac <= 1. {
                    let mut at = t + h * frac.max(0.);
                    // Correct acceleration and curved jaw normals, limiting
                    // the iteration to this segment and approaching root.
                    for _ in 0..4 {
                        let d = sample(at);
                        let dr = d.length() - r;
                        if dr.abs() < 1e-8 || (at == t && dr < 0.) {
                            break;
                        }
                        let slope = d.normalize_or_zero().dot(travel) / h;
                        if slope <= 1e-10 {
                            break;
                        }
                        at = (at + dr / slope).clamp(t, t + h);
                    }
                    return Some(at);
                }
            }
            offset = next;
        }
        None
    }
}

#[derive(Default)]
struct Island {
    bodies: Vec<usize>,
    links: Vec<Link>,
}

impl Island {
    /// A layout may round two touching positions into a small overlap. Do
    /// not turn that tolerance into elastic energy. The same projection
    /// unloads a completely arrested contact against rolling resistance.
    /// It is never applied to a live compression.
    fn relax(&self, f: &Frame, bodies: &mut [Body], resting_only: bool) {
        for _ in 0..128 {
            let mut corrected = false;
            for link in &self.links {
                let fixed = |b: &Body| b.support != Support::Cloth || (resting_only && b.moving());
                if fixed(&bodies[link.a]) || link.second(bodies).is_some_and(fixed) {
                    continue;
                }
                let (offset, rest) = link.offset(f, bodies);
                let length = offset.length();
                if length >= rest - 1e-10 || length < 1e-12 {
                    continue;
                }
                let correction = offset * ((rest - length) / length);
                if let Other::Ball(j) = link.other {
                    bodies[link.a].p -= 0.5 * correction;
                    bodies[j].p += 0.5 * correction;
                } else {
                    bodies[link.a].p -= correction;
                }
                corrected = true;
            }
            if !corrected {
                break;
            }
        }
    }

    fn solve(
        &mut self,
        f: &Frame,
        bodies: &mut [Body],
        work: &mut cluster::Workspace,
        events: &mut Events,
    ) {
        if self.links.is_empty() {
            for &i in &self.bodies {
                bodies[i].advance(f, 0., DT as f64);
            }
            return;
        }
        work.prepare(bodies.len(), self.links.len());
        if f.tick == 1 {
            self.relax(f, bodies, false);
        }
        let mut now = 0.;
        let end = DT as f64;
        let mut loaded = self.links.iter().any(|l| l.active.is_some());
        let mut stopped = false;
        while now < end {
            if !loaded {
                let next = self
                    .links
                    .iter()
                    .filter_map(|link| link.first(f, bodies, now, end - now))
                    .min_by(f64::total_cmp);
                let duration = next.unwrap_or(end - now);
                for &i in &self.bodies {
                    bodies[i].advance(f, now, duration);
                }
                now += duration;
                if next.is_none() || now >= end {
                    break;
                }
            }
            let h = work.step(f, &self.bodies, bodies, &mut self.links, events, now..end);
            now += h;
            loaded = self.links.iter().any(|l| l.active.is_some());
            // At the very end of a roll the remaining elastic load can
            // be smaller than static resistance. Require a whole force
            // step at rest, so an instantaneous turning point still springs
            // back. An unrelated free-moving neighbour must not block rest,
            // but never relax a resting ball into a closely adjacent mover.
            let active_still =
                loaded
                    && self.links.iter().filter(|l| l.active.is_some()).all(|l| {
                        !bodies[l.a].moving() && !l.second(bodies).is_some_and(Body::moving)
                    });
            let still = active_still
                && self.links.iter().filter(|l| l.active.is_none()).all(|l| {
                    let moving = bodies[l.a].moving() || l.second(bodies).is_some_and(Body::moving);
                    if !moving {
                        return true;
                    }
                    let (offset, rest) = l.offset(f, bodies);
                    offset.length_squared() > (rest + 0.002).powi(2)
                });
            if stopped && still {
                for link in &mut self.links {
                    if let Some(c) = link.active.take() {
                        events.released.push((link.a, link.other, c, Vec3::ZERO));
                    }
                }
                self.relax(f, bodies, true);
                loaded = false;
            }
            stopped = still && loaded;
        }
    }
}

/// Centre positions at first touch, before either ball compresses. A single
/// fixed step can contain more than one change of direction.
pub(super) struct Onset {
    pub at: f32,
    pub a: usize,
    pub other: Other,
    pub positions: [Vec3; 2],
}

pub(super) struct Touch<'a> {
    pub first: (&'a str, Vec3),
    pub second: Option<(&'a str, Vec3)>,
}

#[derive(Default)]
pub(super) struct Events {
    pub started: Vec<Onset>,
    pub released: Vec<(usize, Other, Active, Vec3)>,
}

#[derive(Resource, Default)]
pub(super) struct Solver {
    // Stable for a whole shot. Captured balls leave holes instead of
    // reindexing the contacts of other balls.
    ids: Vec<(Entity, BallId)>,
    bodies: Vec<Body>,
    roots: Vec<usize>,
    islands: Vec<Island>,
    pending: Vec<Link>,
    pub(super) work: cluster::Workspace,
    events: Events,
    mass: f32,
}

impl Solver {
    pub fn touches(&self) -> impl Iterator<Item = Touch<'_>> {
        self.events.started.iter().map(|event| Touch {
            first: (&self.ids[event.a].1, event.positions[0]),
            second: match event.other {
                Other::Ball(b) => Some((&self.ids[b].1, event.positions[1])),
                Other::Rail(..) => None,
            },
        })
    }

    pub fn in_contact(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn finish_removed(&mut self, state: &mut SimState, table: &ActiveTable) {
        if self.pending.is_empty() {
            return;
        }
        let before = self.pending.len();
        for i in (0..self.pending.len()).rev() {
            let link = self.pending[i];
            let removed = |i: usize| state.balls[&self.ids[i].1].removed();
            if removed(link.a) || matches!(link.other, Other::Ball(j) if removed(j)) {
                let c = link.active.unwrap();
                self.events.released.push((
                    link.a,
                    link.other,
                    c,
                    self.bodies[c.source].v.as_vec3(),
                ));
                self.pending.swap_remove(i);
            }
        }
        if self.pending.len() != before {
            let f = Frame::new(table, state);
            state.compression_j = self
                .pending
                .iter()
                .map(|l| l.compressed_energy(&f, &self.bodies))
                .sum();
            self.emit_impacts(state);
        }
    }

    fn emit_starts(&mut self, state: &mut SimState) {
        let geometry = &state.bed.as_ref().unwrap().0;
        self.events.started.sort_by(|a, b| a.at.total_cmp(&b.at));
        for start in &self.events.started {
            let id = &self.ids[start.a].1;
            let kind = match start.other {
                Other::Ball(b) => ball_contact(id, &self.ids[b].1),
                Other::Rail(i, _) => FactKind::RailContact {
                    ball: id.clone(),
                    rail: geometry.rails[i].id.clone(),
                },
            };
            state.facts.push(ShotFact {
                tick: state.tick,
                kind,
            });
        }
    }

    fn emit_impacts(&mut self, state: &mut SimState) {
        for (a, other, c, outgoing) in self.events.released.drain(..) {
            let kind = match other {
                Other::Ball(b) => {
                    ImpactKind::Ball(self.ids[if a == c.source { b } else { a }].1.clone())
                }
                Other::Rail(..) if c.jaw => ImpactKind::Jaw,
                Other::Rail(..) => ImpactKind::Cushion,
            };
            state.impacts.push(Impact {
                tick: c.tick,
                time_in_tick: c.at,
                ball: self.ids[c.source].1.clone(),
                kind,
                position: c.position,
                incoming: c.incoming,
                outgoing,
                impulse_ns: (c.impulse * self.mass as f64) as f32,
            });
        }
    }

    /// Conservative per-tick bound from all kinetic and stored energy.
    /// Rails are static boundaries, never edges joining unrelated islands.
    fn schedule(&mut self, f: &Frame, compression: f64) {
        let r = f.materials.radius;
        let mut energy = 2. * compression / f.materials.mass;
        for (i, b) in self.bodies.iter().enumerate() {
            if self.roots[i] != usize::MAX {
                energy += b.v.length_squared() + 0.4 * r * r * b.w.length_squared();
            }
        }
        let dt = DT as f64;
        let travel = (2. * energy).sqrt() * dt + GRAVITY as f64 * dt * dt + 1e-6;
        let pairs = (2. * r + travel).powi(2);
        self.islands
            .resize_with(self.bodies.len(), Default::default);
        for group in &mut self.islands {
            group.links.clear();
            group.bodies.clear();
        }
        for i in 0..self.bodies.len() {
            if self.roots[i] == usize::MAX {
                continue;
            }
            for j in i + 1..self.bodies.len() {
                if self.roots[j] == usize::MAX
                    || self.bodies[i].p.distance_squared(self.bodies[j].p) > pairs
                {
                    continue;
                }
                let (a, b) = (self.roots[i], self.roots[j]);
                if a != b {
                    for id in &mut self.roots {
                        if *id == b {
                            *id = a;
                        }
                    }
                }
            }
        }
        for (i, &root) in self.roots.iter().enumerate() {
            if root == usize::MAX {
                continue;
            }
            let group = &mut self.islands[root];
            group.bodies.push(i);
            let p = self.bodies[i].p;
            let mut add = |other| {
                let mut link = Link {
                    a: i,
                    other,
                    active: None,
                };
                if let Some(k) = self.pending.iter().position(|old| old.key() == link.key()) {
                    link.active = self.pending.swap_remove(k).active;
                }
                group.links.push(link);
            };
            for j in i + 1..self.bodies.len() {
                if self.roots[j] == root && p.distance_squared(self.bodies[j].p) <= pairs {
                    add(Other::Ball(j));
                }
            }
            let spec = &f.table.setup.table;
            let reach = r + travel + 0.006; // mesh inset on the top bevel
            if p.x.abs() + reach >= spec.length_m as f64 * 0.5
                || p.z.abs() + reach >= spec.width_m as f64 * 0.5
            {
                for (k, rail) in f.table.cushions.iter().enumerate() {
                    if let Some(span) = rail.nearby(p, reach) {
                        add(Other::Rail(k, span));
                    }
                }
            }
        }
        // A pair that separated on the exact boundary still needs a release.
        for mut link in self.pending.drain(..) {
            let c = link.active.take().unwrap();
            self.events
                .released
                .push((link.a, link.other, c, self.bodies[c.source].v.as_vec3()));
        }
    }
}

pub(super) fn resolve(
    table: Option<Res<ActiveTable>>,
    mut state: ResMut<SimState>,
    mut solver: ResMut<Solver>,
    mut balls: Query<(
        Entity,
        &Ball,
        &mut ImpactState,
        &mut Transform,
        &mut Velocity,
    )>,
) {
    let Some(table) = table else { return };
    let solver = &mut *solver;
    let state = &mut *state;
    solver.events.started.clear();
    if !state.cloth_moving {
        solver.pending.clear();
        return;
    }
    let f = Frame::new(&table, state);
    if state.tick == 1 {
        solver.pending.clear();
        solver.ids.clear();
        solver
            .ids
            .extend(balls.iter().map(|(entity, b, ..)| (entity, b.id.clone())));
        let cue = &table.setup.practice.cue_ball().id;
        // Iterate simultaneous constraints by initial geometry, independent
        // of ball numbers and ECS allocation order. Keep the cue at index 0.
        solver.ids.sort_unstable_by(|(_, a), (_, b)| {
            let p = state.balls[a].position;
            let q = state.balls[b].position;
            (a != cue)
                .cmp(&(b != cue))
                .then_with(|| p.x.total_cmp(&q.x))
                .then_with(|| p.z.total_cmp(&q.z))
                .then_with(|| a.cmp(b))
        });
        solver.mass = f.materials.mass as f32;
        let n = solver.ids.len();
        solver.events.started.reserve(6 * n);
        solver.events.released.reserve(6 * n);
    }
    solver.roots.clear();
    for (i, (entity, _)) in solver.ids.iter().enumerate() {
        let Ok((_, _, mut result, pose, velocity)) = balls.get_mut(*entity) else {
            solver.roots.push(usize::MAX);
            continue;
        };
        if state.tick == 1 {
            *result = default();
        }
        result.start = *pose;
        result.initial = *velocity;
        let body = Body::new(&pose, *velocity, &result, f.materials.radius);
        if i < solver.bodies.len() {
            solver.bodies[i] = body;
        } else {
            solver.bodies.push(body);
        }
        solver.roots.push(i);
    }
    solver.bodies.truncate(solver.ids.len());
    solver.schedule(&f, state.compression_j);
    let mut compression = 0.;
    for island in &mut solver.islands {
        if island.bodies.is_empty() {
            continue;
        }
        island.solve(&f, &mut solver.bodies, &mut solver.work, &mut solver.events);
        for &link in &island.links {
            if link.active.is_some() {
                solver.pending.push(link);
                compression += link.compressed_energy(&f, &solver.bodies);
            }
        }
    }
    for (i, (entity, _)) in solver.ids.iter().enumerate() {
        let Ok((_, _, mut result, mut pose, mut velocity)) = balls.get_mut(*entity) else {
            continue;
        };
        let b = solver.bodies[i];
        pose.translation = b.p.as_vec3();
        pose.rotation = b.rotation;
        *velocity = b.velocity();
        result.end_support = b.support;
        result.residual = if solver.pending.is_empty() {
            DVec3::ZERO
        } else {
            b.p - pose.translation.as_dvec3()
        };
        result.sliding = b.after_rail;
        result.lifting = b.lifting;
        result.landing = b.landing;
        result.departure = b.departure;
    }
    state.compression_j = compression;
    solver.emit_starts(state);
    solver.emit_impacts(state);
}
