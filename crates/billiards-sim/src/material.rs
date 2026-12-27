//! Hertz–Hunt–Crossley normal force and a history-dependent, capped
//! tangential spring. Forces, energies and impulses here are per ball mass.
use bevy::math::DVec3;
use billiards_domain::{BallFriction, ClothSpec, Setup};
use std::sync::LazyLock;

// In an isolated frictionless compression, integrate the force law in
// relative-speed space. At separation ln((1+x)/(1-e*x)) = (1+e)*x,
// x = alpha * approach. Solve the nonzero root once per 0.001 of COR.
// The inverse is independent of radius, stiffness, mass and impact speed.
static DAMPING: LazyLock<[f64; 1001]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        if i == 1000 {
            return 0.;
        }
        let e = (i.max(1) as f64) / 1000.;
        let (mut lo, mut hi) = (0., 1. / e);
        for _ in 0..52 {
            let x = (lo + hi) * 0.5;
            if x.ln_1p() - (-e * x).ln_1p() < (1. + e) * x {
                lo = x;
            } else {
                hi = x;
            }
        }
        (lo + hi) * 0.5
    })
});

#[derive(Clone, Copy, Debug)]
pub(super) struct Material {
    pub k: f64,
    pub shear_ratio: f64,
}

#[derive(Clone, Copy)]
pub(super) struct Materials {
    pub resin: Material,
    pub rubber: Material,
    pub radius: f64,
    pub mass: f64,
}

impl Materials {
    pub fn new(setup: &Setup) -> Self {
        let params = setup.cloth.material;
        let r = setup.table.ball_radius_m as f64;
        let mass = setup.table.ball_mass_kg as f64;
        let nu = params.ball_poisson as f64;
        let resin = (1. - nu * nu) / (params.ball_modulus_gpa as f64 * 1e9);
        let rubber = 0.75 / (params.rubber_modulus_mpa as f64 * 1e6);
        Self {
            resin: Material {
                k: (2. / 3.) * (0.5 * r).sqrt() / (resin * mass),
                // Incremental Mindlin stiffness for like isotropic spheres.
                shear_ratio: 3. * (1. - nu) / (2. - nu),
            },
            rubber: Material {
                k: (4. / 3.) * r.sqrt() / ((resin + rubber) * mass),
                shear_ratio: 1.,
            },
            radius: r,
            mass,
        }
    }
}

pub(super) fn prepare() {
    LazyLock::force(&DAMPING);
}

pub(super) fn damping(restitution: f64, speed: f64) -> f64 {
    let x = restitution.clamp(0., 1.) * 1000.;
    let i = (x as usize).min(999);
    let f = x - i as f64;
    (DAMPING[i] * (1. - f) + DAMPING[i + 1] * f) / speed.max(1e-3)
}

pub(super) fn grip(cloth: &ClothSpec, slip: f64) -> f64 {
    match cloth.ball_friction {
        BallFriction::Frictionless => 0.,
        BallFriction::Alciatore => {
            cloth.ball_friction_scale as f64
                * (0.009951 + 0.108 * (-1.088 * slip).exp())
                    .max(cloth.material.ball_friction_floor as f64)
        }
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct Shear {
    displacement: DVec3,
    k: f64,
    n: DVec3,
}

impl Shear {
    pub fn normal(&self) -> DVec3 {
        self.n
    }
    pub fn energy(self) -> f64 {
        0.5 * self.k * self.displacement.length_squared()
    }

    /// Rotate the old tangent frame by the change in the line of centres.
    /// During loading, increasing stiffness alone must not add stored work.
    pub fn transport(&mut self, normal: DVec3, k: f64) {
        if self.k > 0. {
            let sum = self.n + normal;
            if sum.length_squared() > 1e-16 {
                self.displacement -=
                    sum * (2. * self.displacement.dot(normal) / sum.length_squared());
            } else {
                self.displacement = DVec3::ZERO;
            }
            if k > self.k {
                self.displacement *= (self.k / k).sqrt();
            }
        }
        self.k = k;
        self.n = normal;
    }

    /// Implicit spring/dashpot solve. The two compliance eigenvalues differ
    /// at a supported cushion. The slate reaction is iterated separately.
    pub fn trial(&self, slip: DVec3, h: f64, inv_mass: f64) -> DVec3 {
        // Overdamped micro-slip limits spin reversal as the Coulomb
        // bound collapses at separation (TP A.14 gearing sweep).
        let rate = self.k * h + 4. * (self.k / inv_mass).sqrt();
        (self.displacement * self.k + slip * rate) * (h / (1. + h * rate * inv_mass))
    }

    pub fn advance(&mut self, slip: DVec3, h: f64, limit: f64) {
        // Discard plastic slip. A sliding contact cannot store unbounded
        // elastic strain which would reappear as a kick on unloading.
        self.displacement = (self.displacement + slip * h).clamp_length_max(limit / (h * self.k));
    }
}
