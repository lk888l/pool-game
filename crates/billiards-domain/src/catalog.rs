use crate::{BallRole, ClothSpec, PracticeSpec, Setup, TableSpec, geometry::PLACEMENT_TOLERANCE};
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, fs,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct CatalogError(String);

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CatalogError {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    tables: Vec<PathBuf>,
    cloths: Vec<PathBuf>,
    practices: Vec<PathBuf>,
}

/// Fully validated, ordered practice setups. File paths are relative to the manifest.
#[derive(Clone, Debug)]
pub struct Catalog {
    setups: Vec<Setup>,
}

impl Catalog {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, CatalogError> {
        let path = path.as_ref();
        let manifest: Manifest = read(path)?;
        let root = path.parent().unwrap_or_else(|| Path::new("."));
        let mut tables = BTreeMap::new();
        for file in manifest.tables {
            let file = root.join(file);
            let table: TableSpec = read(&file)?;
            table.validate().map_err(|e| file_error(&file, e))?;
            if tables.insert(table.id.clone(), table).is_some() {
                return Err(file_error(&file, "duplicate table ID"));
            }
        }
        let mut cloths = BTreeMap::new();
        for file in manifest.cloths {
            let file = root.join(file);
            let cloth: ClothSpec = read(&file)?;
            cloth.validate().map_err(|e| file_error(&file, e))?;
            if cloths.insert(cloth.id.clone(), cloth).is_some() {
                return Err(file_error(&file, "duplicate cloth ID"));
            }
        }
        let mut setups = Vec::new();
        let mut ids = BTreeSet::new();
        for file in manifest.practices {
            let file = root.join(file);
            let mut practice: PracticeSpec = read(&file)?;
            if !ids.insert(practice.id.clone()) {
                return Err(file_error(&file, "duplicate practice ID"));
            }
            let table = tables
                .get(&practice.table)
                .ok_or_else(|| file_error(&file, format!("unknown table '{}'", practice.table)))?;
            let cloth = cloths
                .get(&practice.cloth)
                .ok_or_else(|| file_error(&file, format!("unknown cloth '{}'", practice.cloth)))?;
            practice.validate(table).map_err(|e| file_error(&file, e))?;
            setups.push(Setup {
                table: table.clone(),
                cloth: cloth.clone(),
                practice,
            });
        }
        if setups.is_empty() {
            return Err(file_error(path, "catalog must include a practice"));
        }
        Ok(Self { setups })
    }

    pub fn practice_count(&self) -> usize {
        self.setups.len()
    }

    pub fn setup(&self, index: usize) -> Option<Setup> {
        self.setups.get(index).cloned()
    }
}

fn file_error(path: &Path, message: impl fmt::Display) -> CatalogError {
    CatalogError(format!("{}: {message}", path.display()))
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<T, CatalogError> {
    let contents = fs::read_to_string(path).map_err(|e| file_error(path, e))?;
    ron::from_str(&contents).map_err(|e| file_error(path, e))
}

fn positive(value: f32) -> bool {
    value.is_finite() && value > 0.0
}

impl TableSpec {
    fn validate(&self) -> Result<(), &'static str> {
        if self.id.trim().is_empty() {
            return Err("empty table ID");
        }
        if ![
            self.length_m,
            self.width_m,
            self.height_m,
            self.ball_radius_m,
            self.ball_mass_kg,
            self.corner_mouth_m,
            self.side_mouth_m,
        ]
        .into_iter()
        .all(positive)
        {
            return Err("table dimensions and ball mass must be finite and positive");
        }
        let diameter = 2.0 * self.ball_radius_m;
        if self.corner_mouth_m.min(self.side_mouth_m) <= diameter {
            return Err("pocket mouths must be wider than the ball diameter");
        }
        // Each straight rail must fit the adjacent openings and their rounded jaws.
        let (corner, side) = self.nose_offsets();
        if self.length_m < self.width_m
            || self.length_m / 2.0 <= corner + side
            || self.width_m <= 2.0 * corner
        {
            return Err("pockets and jaws must fit on the long and short rails");
        }
        Ok(())
    }
}

impl ClothSpec {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.id.trim().is_empty() {
            return Err("empty cloth ID");
        }
        if ![self.slide_friction, self.roll_friction, self.max_speed_mps]
            .into_iter()
            .all(positive)
        {
            return Err("friction coefficients and maximum speed must be finite and positive");
        }
        if ![self.ball_restitution, self.rail_restitution]
            .into_iter()
            .all(|v| (0.0..=1.0).contains(&v))
        {
            return Err("restitution coefficients must lie between zero and one");
        }
        if !(0.0..=self.rail_restitution).contains(&self.rail_restitution_drop) {
            return Err("rail restitution drop must lie between zero and rail restitution");
        }
        if !(0.0..1.0).contains(&self.bed_restitution) || !(0.0..=1.0).contains(&self.bed_friction)
        {
            return Err("bed restitution must be in [0, 1) and bed friction in [0, 1]");
        }
        if !(0.0..=self.ball_restitution).contains(&self.ball_restitution_drop) {
            return Err("ball restitution drop must lie between zero and ball restitution");
        }
        if !self.ball_friction_scale.is_finite() || self.ball_friction_scale < 0.0 {
            return Err("ball friction scale must be finite and nonnegative");
        }
        if !positive(self.spin_decel_rad_s2) {
            return Err("spin deceleration must be finite and positive");
        }
        for [start, full] in [self.impact_range_mps, self.ball_impact_range()] {
            if !(0.0..full).contains(&start) || !full.is_finite() {
                return Err("impact speed range must be finite, nonnegative and increasing");
            }
        }
        let material = self.material;
        if !positive(material.ball_modulus_gpa)
            || !positive(material.rubber_modulus_mpa)
            || !(0.0..=0.5).contains(&material.ball_poisson)
            || !(0.0..=1.0).contains(&material.ball_friction_floor)
        {
            return Err("invalid contact material modulus, Poisson ratio or friction floor");
        }
        if !self.rail_friction.is_finite() || self.rail_friction < 0.0 {
            return Err("rail friction must be finite and nonnegative");
        }
        if !(0.1..=2.0).contains(&self.rail_roll_loss_scale) {
            return Err("rail roll loss scale must be in the range 0.1 to 2.0");
        }
        Ok(())
    }
}

impl PracticeSpec {
    /// Check every ball against the rails and other balls, and normalize the aim.
    pub fn validate(&mut self, table: &TableSpec) -> Result<(), String> {
        if self.id.trim().is_empty() || self.name.trim().is_empty() {
            return Err("empty practice ID or name".into());
        }
        let length = self.aim.length();
        if !positive(length) {
            return Err("initial aim must be finite and nonzero".into());
        }
        self.aim.x /= length;
        self.aim.z /= length;
        if self
            .balls
            .iter()
            .filter(|b| b.role == BallRole::Cue)
            .count()
            != 1
        {
            return Err("a practice requires exactly one cue ball".into());
        }
        let mut ball_ids = BTreeSet::new();
        let geometry = table.geometry();
        for (i, ball) in self.balls.iter().enumerate() {
            if ball.id.trim().is_empty() || !ball_ids.insert(&ball.id) {
                return Err(format!("empty or duplicate ball ID '{}'", ball.id));
            }
            let p = ball.position;
            let r = table.ball_radius_m;
            if !geometry.supports_ball(p, r) {
                return Err(format!(
                    "ball '{}' must start on the cloth without intersecting a cushion",
                    ball.id
                ));
            }
            if let Some(other) = self.balls[..i]
                .iter()
                .find(|other| (p - other.position).length() + PLACEMENT_TOLERANCE < 2.0 * r)
            {
                return Err(format!("balls '{}' and '{}' overlap", ball.id, other.id));
            }
        }
        Ok(())
    }
}
