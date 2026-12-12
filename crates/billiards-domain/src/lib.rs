//! Engine-independent equipment, practice setups and shot facts. Distances are metres.

mod catalog;
mod geometry;

pub use catalog::{Catalog, CatalogError};
pub use geometry::{Pocket, RailProfile, TableGeometry};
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

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ClothSpec {
    pub id: String,
    pub slide_friction: f32,
    pub roll_friction: f32,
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
    /// Relative normal speeds at which the two restitution drops start and finish.
    #[serde(default = "impact_range")]
    pub impact_range_mps: [f32; 2],
    pub max_speed_mps: f32,
}

impl ClothSpec {
    /// Smooth transitions keep a small change in stroke speed from producing a
    /// kink in the rebound. Grazing shots use only the normal closing speed.
    pub fn impact_loss_fraction(&self, normal_mps: f32) -> f32 {
        let [start, full] = self.impact_range_mps;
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

#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub table: TableSpec,
    pub cloth: ClothSpec,
    pub practice: PracticeSpec,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShotCommand {
    pub direction: Point,
    pub speed_mps: f32,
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
    Settled,
}
