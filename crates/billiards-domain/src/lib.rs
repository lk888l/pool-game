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

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ClothSpec {
    pub id: String,
    pub slide_friction: f32,
    pub roll_friction: f32,
    pub ball_restitution: f32,
    pub rail_restitution: f32,
    pub max_speed_mps: f32,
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
