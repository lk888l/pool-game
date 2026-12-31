//! Engine-independent equipment, practice setups and shot facts. Distances are metres.

mod catalog;
mod geometry;

pub use catalog::{Catalog, CatalogError};
pub use geometry::{
    END_RAIL_RUN, Pocket, RailProfile, SIDE_RAIL_RUN, ShelfEdge, TableGeometry, nose_rows,
    rail_height,
};
use serde::{Deserialize, Serialize};
use std::ops::{Add, Mul, Sub};

pub type BallId = String;
pub type RailId = String;
pub type PocketId = String;

/// Coordinates on the cloth. X is the long axis and Z is the short axis.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub x: f32,
    pub z: f32,
}

impl Point {
    pub const fn new(x: f32, z: f32) -> Self {
        Self { x, z }
    }

    pub fn length(self) -> f32 {
        self.x.hypot(self.z)
    }

    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.z * other.z
    }
}

impl Add for Point {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.z + rhs.z)
    }
}

impl Sub for Point {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.z - rhs.z)
    }
}

impl Mul<f32> for Point {
    type Output = Self;

    fn mul(self, factor: f32) -> Self {
        Self::new(self.x * factor, self.z * factor)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TableSpec {
    pub id: String,
    /// Playing area measured between opposite cushion noses.
    pub length_m: f32,
    pub width_m: f32,
    /// Floor to the upper surface of the cloth. A resting ball centre is one radius higher.
    pub height_m: f32,
    pub ball_radius_m: f32,
    pub ball_mass_kg: f32,
    /// Clear distance across the rounded jaws of a corner pocket.
    pub corner_mouth_m: f32,
    pub side_mouth_m: f32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum BallFriction {
    #[default]
    Frictionless,
    /// Alciatore's TP A-14 fit to the relative tangential surface speed.
    Alciatore,
}

fn unit_scale() -> f32 {
    1.0
}

fn spin_deceleration() -> f32 {
    10.9
}

fn impact_range() -> [f32; 2] {
    [2.0, 5.0]
}

fn bed_restitution() -> f32 {
    0.60
}

fn bed_friction() -> f32 {
    0.20
}

/// Effective elastic properties of the ball and cushion in the contact model.
/// The two moduli use different units to keep equipment files legible.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct ContactMaterial {
    pub ball_modulus_gpa: f32,
    pub ball_poisson: f32,
    pub rubber_modulus_mpa: f32,
    /// Lower bound on the Alciatore coefficient, before applying the grip slider.
    pub ball_friction_floor: f32,
}

impl Default for ContactMaterial {
    fn default() -> Self {
        Self {
            ball_modulus_gpa: 12.4,
            ball_poisson: 0.375,
            rubber_modulus_mpa: 2.8,
            ball_friction_floor: 0.025,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ClothSpec {
    pub id: String,
    pub slide_friction: f32,
    pub roll_friction: f32,
    /// Normal speed ratio on impact with the cloth-covered slate.
    #[serde(default = "bed_restitution")]
    pub bed_restitution: f32,
    /// Grip during a short impact, separate from sustained cloth traction.
    #[serde(default = "bed_friction")]
    pub bed_friction: f32,
    #[serde(default = "spin_deceleration")]
    pub spin_decel_rad_s2: f32,
    pub ball_restitution: f32,
    #[serde(default)]
    pub ball_restitution_drop: f32,
    #[serde(default)]
    pub ball_friction: BallFriction,
    /// Multiplier on the speed-dependent sliding coefficient, before the grip limit.
    #[serde(default = "unit_scale")]
    pub ball_friction_scale: f32,
    /// Normal speed ratio for light and medium cushion impacts.
    pub rail_restitution: f32,
    /// Absolute reduction in that ratio at high normal impact speeds.
    #[serde(default)]
    pub rail_restitution_drop: f32,
    /// Coulomb friction between the ball and the cloth covering the cushion.
    #[serde(default)]
    pub rail_friction: f32,
    /// Multiplier for topspin and backspin loss at a cushion and during the
    /// subsequent slide. A value of 1.0 preserves the original response.
    #[serde(default = "unit_scale")]
    pub rail_roll_loss_scale: f32,
    /// Normal speeds at which cushion restitution starts and finishes falling.
    #[serde(default = "impact_range")]
    pub impact_range_mps: [f32; 2],
    /// Legacy catalogs used a common speed range for resin and rubber.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ball_impact_range_mps: Option<[f32; 2]>,
    #[serde(default)]
    pub material: ContactMaterial,
    pub max_speed_mps: f32,
}

impl ClothSpec {
    pub fn ball_impact_range(&self) -> [f32; 2] {
        self.ball_impact_range_mps.unwrap_or(self.impact_range_mps)
    }

    pub fn ball_loss_fraction(&self, normal_mps: f32) -> f32 {
        Self::loss(self.ball_impact_range(), normal_mps)
    }

    /// Smooth transitions keep a small change in stroke speed from producing a
    /// kink in the rebound. Grazing shots use only the normal closing speed.
    pub fn impact_loss_fraction(&self, normal_mps: f32) -> f32 {
        Self::loss(self.impact_range_mps, normal_mps)
    }

    fn loss([start, full]: [f32; 2], normal_mps: f32) -> f32 {
        let t = ((normal_mps - start) / (full - start)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, PartialEq)]
pub enum BallRole {
    Cue,
    Object,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BallSpec {
    pub id: BallId,
    pub role: BallRole,
    pub position: Point,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PracticeSpec {
    pub id: String,
    pub name: String,
    pub table: String,
    pub cloth: String,
    pub balls: Vec<BallSpec>,
    /// Unit direction of the initial shot, measured in table coordinates.
    pub aim: Point,
}

impl PracticeSpec {
    pub fn cue_ball(&self) -> &BallSpec {
        self.balls
            .iter()
            .find(|ball| ball.role == BallRole::Cue)
            .expect("a validated practice has a cue ball")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub table: TableSpec,
    pub cloth: ClothSpec,
    pub practice: PracticeSpec,
}

/// Rise of the butt per metre in the ordinary cue position.
pub const CUE_SLOPE: f32 = 0.065;
pub const DEFAULT_ELEVATION_RAD: f32 = 0.06490869; // atan(0.065)
pub const MAX_ELEVATION_RAD: f32 = 65.0_f32.to_radians();

/// Effective shaft and butt mass shared by shot calibration and cue recoil.
pub const CUE_MASS_KG: f32 = 0.567;

/// Contact point on the ball, viewed down the shaft, in units of ball radius.
/// Positive values mean right english and follow respectively.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CueTipOffset {
    pub side: f32,
    pub height: f32,
}

impl CueTipOffset {
    pub const CENTER: Self = Self {
        side: 0.,
        height: 0.,
    };
    pub const MAX_RADIUS: f32 = 0.5;

    pub fn is_valid(self) -> bool {
        // Normalizing a diagonal mouse movement to the circle can round up one ulp.
        self.side.hypot(self.height) <= Self::MAX_RADIUS + f32::EPSILON
    }

    /// At equal shaft speed, an off-centre hit puts more work into spin and
    /// leaves less translational speed. A purely rigid, elastically rebounding
    /// tangential model (`2.5 * r²`) over-penalises draw/follow by ~33% at 0.5R;
    /// real leather-tip compliance and shaft follow-through lose ~15–18% there.
    /// Normalize to the existing centre-ball calibration. Fixed-speed shots bypass this.
    pub fn speed_factor(self, ball_mass_kg: f32) -> f32 {
        self.speed_factor_for_cue(ball_mass_kg, CUE_MASS_KG)
    }

    pub fn speed_factor_for_cue(self, ball_mass_kg: f32, cue_mass_kg: f32) -> f32 {
        let center = 1.0 + ball_mass_kg / cue_mass_kg;
        center / (center + (self.side * self.side + self.height * self.height))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShotCommand {
    /// Horizontal shaft direction before squirt.
    pub direction: Point,
    /// Ball speed delivered along the shaft before the first slate reaction.
    pub speed_mps: f32,
    /// Angle of the shaft above the cloth. Zero is useful for level-shot calibration.
    pub elevation_rad: f32,
    pub tip: CueTipOffset,
    /// Fraction of the fully chalked spin impulse transmitted at this contact.
    /// The geometric offset stays intact for the shaft, squirt and replay.
    pub tip_grip: f32,
    /// Scales the initial deflection angle only.
    pub squirt_scale: f32,
}

impl ShotCommand {
    pub const MAX_SQUIRT_SCALE: f32 = 2.0;

    /// Prepare the exact shaft direction used by the simulator and replay.
    pub fn normalized(mut self) -> Option<Self> {
        if !self.is_valid() {
            return None;
        }
        let length = self.direction.length();
        self.direction.x /= length;
        self.direction.z /= length;
        Some(self)
    }

    pub const fn centered(direction: Point, speed_mps: f32) -> Self {
        Self {
            direction,
            speed_mps,
            elevation_rad: DEFAULT_ELEVATION_RAD,
            tip: CueTipOffset::CENTER,
            tip_grip: 1.0,
            squirt_scale: 1.0,
        }
    }

    pub fn is_valid(self) -> bool {
        let length = self.direction.length();
        length.is_finite()
            && length > f32::EPSILON
            && self.speed_mps.is_finite()
            && self.speed_mps > 0.0
            && (0.0..=MAX_ELEVATION_RAD).contains(&self.elevation_rad)
            && self.tip.is_valid()
            && (0.0..=1.0).contains(&self.tip_grip)
            && (0.0..=Self::MAX_SQUIRT_SCALE).contains(&self.squirt_scale)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShotFact {
    pub tick: u64,
    pub kind: FactKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FactKind {
    BallContact { first: BallId, second: BallId },
    RailContact { ball: BallId, rail: RailId },
    Pocketed { ball: BallId, pocket: PocketId },
    OutOfBounds { ball: BallId },
    Settled,
}
