//! Per-catalog player preferences. Bundled defaults are never rewritten.
use std::{collections::BTreeMap, path::Path};

mod storage;
use bevy::prelude::*;
use billiards_domain::{ClothSpec, ShotCommand};
use billiards_game::Session;
use serde::{Deserialize, Serialize};
use storage::ProfileStore;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LightingQuality {
    Performance,
    #[default]
    Balanced,
    Cinematic,
}

impl LightingQuality {
    pub const ALL: [Self; 3] = [Self::Performance, Self::Balanced, Self::Cinematic];
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Component,
)]
pub enum CueKind {
    // Keep the old profile keys and per-cue storage indices readable.
    Chinese,
    #[default]
    Snooker,
    American,
    Break,
    Jump,
}

impl CueKind {
    pub const ALL: [Self; 5] = [
        Self::Chinese,
        Self::Snooker,
        Self::American,
        Self::Break,
        Self::Jump,
    ];

    /// Selection order shared by gameplay, the settings panel and the scene.
    pub const PLAYABLE: [Self; 4] = [Self::Snooker, Self::American, Self::Break, Self::Jump];

    pub fn playable_index(self) -> Option<usize> {
        Self::PLAYABLE.iter().position(|&cue| cue == self)
    }

    fn playable(self) -> Self {
        if self.playable_index().is_some() {
            self
        } else {
            Self::default()
        }
    }

    pub fn next(self) -> Self {
        self.playable_index().map_or(Self::default(), |i| {
            Self::PLAYABLE[(i + 1) % Self::PLAYABLE.len()]
        })
    }

    pub fn name(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::Chinese, true) => "中式小头",
            (Self::Snooker, true) => "斯诺克小头",
            (Self::American, true) => "美式大头",
            (Self::Break, true) => "开球杆",
            (Self::Jump, true) => "跳杆",
            (Self::Chinese, false) => "Chinese",
            (Self::Snooker, false) => "Snooker",
            (Self::American, false) => "American",
            (Self::Break, false) => "Break",
            (Self::Jump, false) => "Jump",
        }
    }

    pub fn tip_mm(self) -> f32 {
        match self {
            Self::Chinese => 10.5,
            Self::Snooker => 9.5,
            Self::American => 12.5,
            Self::Break | Self::Jump => 13.0,
        }
    }

    pub fn backswing_m(self) -> f32 {
        match self {
            Self::Break => 0.55,
            Self::Jump => 0.28,
            _ => 0.45,
        }
    }

    pub fn mass_kg(self) -> f32 {
        if self == Self::Jump {
            0.30
        } else {
            billiards_domain::CUE_MASS_KG
        }
    }

    pub fn hard_test_mps(self) -> f32 {
        if self == Self::Break { 11.0 } else { 4.5 }
    }

    pub const fn default_profile(self) -> CueProfile {
        match self {
            Self::Chinese | Self::Snooker | Self::American => {
                CueProfile::new(6, TipHardness::Medium)
            }
            Self::Break | Self::Jump => CueProfile::new(9, TipHardness::Hard),
        }
    }

    /// Radius of curvature in units of the leather tip's radius. Both the
    /// rendered crown and chalk contact map use this spherical cap.
    pub const CROWN_RATIO: f32 = 1.8;

    pub fn crown_radius(self) -> f32 {
        Self::CROWN_RATIO * self.tip_mm() * 0.0005
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TipHardness {
    Soft,
    Medium,
    Hard,
}

impl TipHardness {
    pub const ALL: [Self; 3] = [Self::Soft, Self::Medium, Self::Hard];

    pub fn label(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::Soft, true) => "软 S",
            (Self::Medium, true) => "中 M",
            (Self::Hard, true) => "硬 H",
            (Self::Soft, false) => "Soft S",
            (Self::Medium, false) => "Medium M",
            (Self::Hard, false) => "Hard H",
        }
    }
}

/// One ten-part feel scale. Flex is always the complement of stiffness.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CueProfile {
    pub hardness: u8,
    pub tip: TipHardness,
    /// Full draw on a clear, low line. An absent setting follows shaft stiffness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bend_mm: Option<f32>,
}

impl CueProfile {
    pub const MIN: u8 = 3;
    pub const MAX: u8 = 9;
    pub const MAX_BEND_MM: f32 = 6.;

    pub const fn new(hardness: u8, tip: TipHardness) -> Self {
        Self {
            hardness,
            tip,
            bend_mm: None,
        }
    }

    pub fn snooker_bend_mm(self) -> f32 {
        self.bend_mm
            .unwrap_or(f32::from(10 - self.hardness) + 0.5)
            .clamp(0., Self::MAX_BEND_MM)
    }

    #[cfg(test)]
    pub fn all() -> impl Iterator<Item = Self> {
        (Self::MIN..=Self::MAX)
            .flat_map(|hardness| TipHardness::ALL.map(|tip| Self::new(hardness, tip)))
    }

    pub fn ratio_label(self, chinese: bool) -> String {
        let hard = self.hardness;
        let flex = 10 - hard;
        if chinese {
            format!("{hard}硬{flex}弹")
        } else {
            format!("{hard} / {flex}")
        }
    }

    pub fn description(self, cue: CueKind, chinese: bool) -> String {
        let kind = cue.name(chinese);
        let mm = cue.tip_mm();
        let ratio = self.ratio_label(chinese);
        let tip = self.tip.label(chinese);
        if chinese {
            format!("{kind}  {mm:.1} mm   ·   {ratio}   ·   皮头 {tip}")
        } else {
            format!("{kind}  {mm:.1} mm   ·   {ratio} stiff/flex   ·   {tip} tip")
        }
    }
}

/// Missing entries, including pre-profile saves, inherit the cue's own defaults.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CueProfiles(BTreeMap<CueKind, CueProfile>);

impl CueProfiles {
    pub fn get(&self, cue: CueKind) -> CueProfile {
        self.0
            .get(&cue)
            .copied()
            .unwrap_or_else(|| cue.default_profile())
    }

    pub fn edit(&mut self, cue: CueKind) -> &mut CueProfile {
        self.0.entry(cue).or_insert_with(|| cue.default_profile())
    }

    fn valid(&self) -> bool {
        self.0.iter().all(|(&cue, p)| {
            (CueProfile::MIN..=CueProfile::MAX).contains(&p.hardness)
                && p.bend_mm.is_none_or(|mm| {
                    cue == CueKind::Snooker && (0. ..=CueProfile::MAX_BEND_MM).contains(&mm)
                })
        })
    }
}

/// Only edited cues need entries. Keep their limits when switching to a slower cloth.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CueSpeeds(BTreeMap<CueKind, f32>);

impl CueSpeeds {
    pub fn limit(&self, cue: CueKind, cloth_limit: f32) -> f32 {
        let default = if cue == CueKind::Break { 12.0 } else { 6.5 };
        self.0
            .get(&cue)
            .copied()
            .unwrap_or(default)
            .min(cloth_limit)
    }

    pub fn set(&mut self, cue: CueKind, speed_mps: f32) {
        self.0.insert(cue, speed_mps);
    }

    fn valid(&self) -> bool {
        self.0.values().all(|s| s.is_finite() && *s > 0.)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SideSpinMode {
    #[default]
    BridgePivot,
    Parallel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StrokePowerMode {
    #[default]
    MouseSpeed,
    Strict,
}

// Some saved profiles include a plain FOV number. Retain it across edits
// without adding a field to new profiles or changing the current camera.
mod legacy_fov {
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f32>, D::Error> {
        f32::deserialize(d).map(Some)
    }

    pub(super) fn serialize<S: Serializer>(value: &Option<f32>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_f32(value.expect("missing FOV is skipped"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Aim {
    pub yaw_mrad: f32,
    pub pitch_mrad: f32,
    pub fine_scale: f32,
    pub smoothing_ms: f32,
    pub stroke_scale: f32,
    pub stroke_power_mode: StrokePowerMode,
    /// Natural push in raw mouse counts per second, independent of cue travel.
    #[serde(default)]
    pub natural_cps: f32,
    pub strike_volume: f32,
    pub squirt_scale: f32,
    pub side_spin_mode: SideSpinMode,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "legacy_fov")]
    pub camera_fov_deg: Option<f32>,
}

impl Default for Aim {
    fn default() -> Self {
        Self {
            yaw_mrad: 0.85,
            pitch_mrad: 0.70,
            fine_scale: 0.16,
            smoothing_ms: 12.0,
            stroke_scale: 1.0,
            stroke_power_mode: StrokePowerMode::default(),
            natural_cps: 1085.089,
            strike_volume: 0.65,
            squirt_scale: 1.0,
            side_spin_mode: SideSpinMode::default(),
            camera_fov_deg: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Preferences {
    lighting: LightingQuality,
    cue: CueKind,
    cue_speeds_mps: CueSpeeds,
    cue_profiles: CueProfiles,
    aim: Aim,
    cloths: BTreeMap<String, ClothSpec>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    table_styles: BTreeMap<String, String>,
}

impl Preferences {
    fn valid(&self) -> bool {
        let a = self.aim;
        (0.1..=3.0).contains(&a.yaw_mrad)
            && (0.1..=3.0).contains(&a.pitch_mrad)
            && (0.02..=1.0).contains(&a.fine_scale)
            && (0.0..=60.0).contains(&a.smoothing_ms)
            && (0.25..=2.0).contains(&a.stroke_scale)
            && a.natural_cps.is_finite()
            && a.natural_cps > 0.
            && (0.0..=1.0).contains(&a.strike_volume)
            && (0.0..=ShotCommand::MAX_SQUIRT_SCALE).contains(&a.squirt_scale)
            && a.camera_fov_deg.is_none_or(|deg| deg > 0. && deg < 180.)
            && self.cue_speeds_mps.valid()
            && self.cue_profiles.valid()
            && self
                .cloths
                .iter()
                .all(|(id, c)| *id == c.id && c.validate().is_ok())
    }
}

pub struct Draft {
    pub table_style: Option<String>,
    pub lighting: LightingQuality,
    pub cue: CueKind,
    pub cue_speeds_mps: CueSpeeds,
    pub cue_profiles: CueProfiles,
    pub aim: Aim,
    pub cloth: ClothSpec,
    pub page: usize,
    pub row: usize,
    pub dragging: Option<usize>,
    pub calibrated: bool,
}

/// A dry run belongs to the settings editor. A completed set updates only
/// the draft, so Esc can still discard it along with the other changes.
#[derive(Default)]
pub struct Calibration {
    speeds: [f32; 3],
    pub count: usize,
    pub retry: bool,
    pub waiting_for_release: bool,
}

impl Calibration {
    pub fn record(&mut self, speed: f32, seconds: f64) {
        self.waiting_for_release = true;
        // Reject brief jabs. A natural push should cover most of the
        // velocity window, however low the player's mouse sensitivity.
        self.retry = seconds < 0.048 || !speed.is_finite() || speed <= 0.;
        if !self.retry {
            self.speeds[self.count] = speed;
            self.count += 1;
        }
    }

    pub fn median(&self) -> Option<f32> {
        (self.count == self.speeds.len()).then(|| {
            let mut speeds = self.speeds;
            speeds.sort_by(f32::total_cmp);
            speeds[1]
        })
    }
}

#[derive(Resource)]
pub struct Settings {
    store: ProfileStore,
    saved: Preferences,
    pub draft: Option<Draft>,
    pub calibration: Option<Calibration>,
    // A second tap of B before contact cancels the temporary selection.
    borrowed_break: bool,
    pub consumed: bool,
    pub save_failed: bool,
}

impl Settings {
    pub fn load(catalog: &Path) -> Self {
        let (store, saved) = ProfileStore::open(catalog);
        Self {
            save_failed: store.protected,
            store,
            saved,
            draft: None,
            calibration: None,
            borrowed_break: false,
            consumed: false,
        }
    }

    pub fn table_styles(&self) -> &BTreeMap<String, String> {
        &self.saved.table_styles
    }

    pub fn lighting(&self) -> LightingQuality {
        self.draft
            .as_ref()
            .map_or(self.saved.lighting, |d| d.lighting)
    }

    pub fn cue(&self) -> CueKind {
        if let Some(d) = &self.draft {
            d.cue
        } else if self.borrowed_break {
            CueKind::Break
        } else {
            self.saved.cue
        }
    }

    pub fn break_shortcut(&mut self, striking: bool) {
        // B+S and B+T always break. Only a standalone tap can cancel.
        if striking && self.cue() == CueKind::Break {
            return;
        }
        if self.saved.cue == CueKind::Break {
            self.select_cue(CueKind::Snooker);
        } else {
            self.borrowed_break = !self.borrowed_break;
        }
    }

    /// F1 restores the original cue for another attempt without saving it.
    pub fn restore_cue(&mut self, cue: CueKind) {
        self.borrowed_break = cue == CueKind::Break;
        if !self.borrowed_break {
            self.saved.cue = cue.playable();
        }
    }

    /// Consume a break only at live contact, regardless of how it was selected.
    pub fn on_strike(&mut self, cue: CueKind) {
        if cue == CueKind::Break && self.cue() == cue {
            self.select_cue(CueKind::Snooker);
        }
    }

    pub fn aim(&self) -> Aim {
        self.saved.aim
    }

    /// Preview the shaft in the editor without committing other input settings.
    pub fn side_spin_mode(&self) -> SideSpinMode {
        self.draft
            .as_ref()
            .map_or(self.saved.aim.side_spin_mode, |d| d.aim.side_spin_mode)
    }

    pub fn profile(&self) -> CueProfile {
        self.draft
            .as_ref()
            .map_or(&self.saved.cue_profiles, |d| &d.cue_profiles)
            .get(self.cue())
    }

    pub fn speed_limit(&self, cloth_limit: f32) -> f32 {
        self.saved.cue_speeds_mps.limit(self.cue(), cloth_limit)
    }

    pub fn cycle_cue(&mut self) {
        self.select_cue(self.cue().next());
    }

    fn select_cue(&mut self, cue: CueKind) {
        self.borrowed_break = false;
        if self.saved.cue != cue {
            self.saved.cue = cue;
            self.save_failed = !self.store.save(&self.saved);
        }
    }

    pub fn apply_to(&self, session: &mut Session) {
        if let Some(cloth) = self.saved.cloths.get(&session.setup().cloth.id) {
            // This limit belongs to the catalog, not a calibration slider.
            // Legacy profiles include the old 5 m/s limit in their snapshot.
            let mut tuned = cloth.clone();
            tuned.max_speed_mps = session.original_cloth().max_speed_mps;
            session.set_cloth(tuned);
        }
    }

    pub fn open(&mut self, session: &Session) {
        self.draft = Some(Draft {
            table_style: self
                .saved
                .table_styles
                .get(&session.setup().table.id)
                .cloned(),
            lighting: self.saved.lighting,
            cue: self.cue(),
            cue_speeds_mps: self.saved.cue_speeds_mps.clone(),
            cue_profiles: self.saved.cue_profiles.clone(),
            aim: self.saved.aim,
            cloth: session.setup().cloth.clone(),
            page: 0,
            row: 0,
            dragging: None,
            calibrated: false,
        });
    }

    pub fn accept(&mut self, session: &mut Session) {
        self.commit(session, None);
    }

    /// A table change has no useful session-only fallback. Keep both the open
    /// draft and the old settings if writing fails, and never request a restart.
    pub fn accept_table(&mut self, session: &mut Session, style: &str) -> bool {
        self.commit(session, Some(style))
    }

    fn commit(&mut self, session: &mut Session, selection: Option<&str>) -> bool {
        let Some(draft) = &self.draft else {
            return false;
        };
        let previous_cloth = session.setup().cloth.clone();
        if !session.set_cloth(draft.cloth.clone()) {
            return false;
        }
        let mut next = self.saved.clone();
        next.lighting = draft.lighting;
        next.cue = draft.cue.playable();
        next.cue_speeds_mps = draft.cue_speeds_mps.clone();
        next.cue_profiles = draft.cue_profiles.clone();
        next.aim = draft.aim;
        if draft.cloth == session.original_cloth() {
            next.cloths.remove(&draft.cloth.id);
        } else {
            next.cloths
                .insert(draft.cloth.id.clone(), draft.cloth.clone());
        }
        let table = &session.setup().table.id;
        if let Some(id) = selection.or(draft.table_style.as_deref()) {
            next.table_styles.insert(table.clone(), id.to_owned());
        } else {
            next.table_styles.remove(table);
        }
        self.save_failed = !self.store.save(&next);
        if selection.is_some() && self.save_failed {
            session.set_cloth(previous_cloth);
            return false;
        }
        self.saved = next;
        self.borrowed_break = false;
        self.draft = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn retired_cue_selection_preserves_both_cues_tuning_and_other_preferences() {
        let path = std::env::temp_dir().join(format!("pool-retired-{}.ron", std::process::id()));
        let file = path.with_extension("player.ron");
        let legacy = "(cue: Chinese, aim: (natural_cps: 1350.), cue_speeds_mps: {Chinese: 4., Snooker: 5.5}, cue_profiles: {Chinese: (hardness: 7, tip: Hard), Snooker: (hardness: 5, tip: Soft)})";
        fs::write(&file, legacy).unwrap();
        let mut settings = Settings::load(&path);
        assert!(!settings.save_failed);
        assert_eq!(settings.cue(), CueKind::Snooker);
        assert_eq!(settings.aim().natural_cps, 1350.);
        assert_eq!(settings.speed_limit(12.), 5.5);
        assert_eq!(settings.profile(), CueProfile::new(5, TipHardness::Soft));
        assert_eq!(fs::read_to_string(&file).unwrap(), legacy);
        settings.restore_cue(CueKind::Chinese);
        assert_eq!(settings.cue(), CueKind::Snooker);
        settings.cycle_cue();
        let saved = Preferences::read(&file).unwrap();
        assert_eq!(saved.cue, CueKind::American);
        assert_eq!(saved.cue_speeds_mps.limit(CueKind::Chinese, 12.), 4.);
        assert_eq!(
            saved.cue_profiles.get(CueKind::Chinese),
            CueProfile::new(7, TipHardness::Hard)
        );
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn legacy_player_calibration_keeps_the_catalog_speed_limit_and_new_cue_round_trips() {
        let catalog = billiards_domain::Catalog::load(crate::bundled_file("catalog.ron")).unwrap();
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, billiards_game::GamePlugin::new(catalog)));
        let mut session = app.world_mut().resource_mut::<Session>();
        let mut legacy = session.original_cloth();
        legacy.max_speed_mps = 5.;
        legacy.roll_friction = 0.017;
        let path = std::env::temp_dir().join(format!("pool-break-{}.ron", std::process::id()));
        let mut settings = Settings::load(&path);
        settings.saved.cloths.insert(legacy.id.clone(), legacy);
        settings.apply_to(&mut session);
        assert_eq!(session.setup().cloth.max_speed_mps, 12.0);
        assert_eq!(session.setup().cloth.roll_friction, 0.017);
        assert_eq!(settings.cue(), CueKind::Snooker);
        for cue in [
            CueKind::American,
            CueKind::Break,
            CueKind::Jump,
            CueKind::Snooker,
        ] {
            settings.cycle_cue();
            assert_eq!(Settings::load(&path).cue(), cue);
        }
        fs::remove_file(path.with_extension("player.ron")).unwrap();
    }

    #[test]
    fn legacy_camera_field_survives_a_snooker_bend_edit() {
        let path = std::env::temp_dir().join(format!("pool-fov-{}.ron", std::process::id()));
        fs::write(&path, "(cue: Snooker, aim: (camera_fov_deg: 20.0, stroke_scale: 0.6), cue_profiles: {Snooker: (hardness: 5, tip: Medium)})").unwrap();
        let mut prefs = Preferences::read(&path).unwrap();
        assert_eq!(prefs.lighting, LightingQuality::Balanced);
        prefs.lighting = LightingQuality::Cinematic;
        assert_eq!(prefs.aim.camera_fov_deg, Some(20.));
        assert_eq!(prefs.aim.stroke_scale, 0.6);
        assert_eq!(prefs.cue_profiles.get(prefs.cue).snooker_bend_mm(), 5.5);
        prefs.cue_profiles.edit(prefs.cue).bend_mm = Some(2.5);
        prefs.write(&path).unwrap();
        assert_eq!(Preferences::read(&path).unwrap(), prefs);
        assert!(
            !ron::to_string(&Aim::default())
                .unwrap()
                .contains("camera_fov_deg")
        );
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn player_file_round_trips_and_rejects_invalid_controls() {
        let path = std::env::temp_dir().join(format!("billiards-{}-prefs.ron", std::process::id()));
        let mut prefs = Preferences::default();
        fs::write(&path, "(cue: Snooker, aim: (stroke_scale: 1.4))").unwrap();
        let legacy = Preferences::read(&path).unwrap();
        assert!(legacy.valid());
        assert_eq!(legacy.aim.natural_cps, 1000. / 1.4);
        assert_eq!(legacy.aim.strike_volume, 0.65);
        assert_eq!(legacy.aim.squirt_scale, 1.);
        assert_eq!(legacy.aim.side_spin_mode, SideSpinMode::BridgePivot);
        assert_eq!(legacy.aim.stroke_power_mode, StrokePowerMode::MouseSpeed);
        assert_eq!(legacy.aim.stroke_scale, 1.4);
        assert_eq!(legacy.cue, CueKind::Snooker);
        for (cue, hardness, tip) in [
            (CueKind::Chinese, 6, TipHardness::Medium),
            (CueKind::Snooker, 6, TipHardness::Medium),
            (CueKind::American, 6, TipHardness::Medium),
            (CueKind::Break, 9, TipHardness::Hard),
            (CueKind::Jump, 9, TipHardness::Hard),
        ] {
            assert_eq!(legacy.cue_profiles.get(cue), CueProfile::new(hardness, tip));
            let expected = if cue == CueKind::Break { 12. } else { 6.5 };
            assert_eq!(legacy.cue_speeds_mps.limit(cue, 15.), expected);
        }
        let cloth: ClothSpec =
            ron::from_str(include_str!("../../../assets/cloths/chinese-cloth.ron")).unwrap();
        prefs.cloths.insert(cloth.id.clone(), cloth);
        prefs.write(&path).unwrap();
        prefs.cue = CueKind::Snooker;
        prefs.aim.natural_cps = 1712.;
        prefs.aim.strike_volume = 0.;
        prefs.aim.squirt_scale = 1.25;
        prefs.aim.side_spin_mode = SideSpinMode::Parallel;
        prefs.aim.stroke_power_mode = StrokePowerMode::Strict;
        *prefs.cue_profiles.edit(CueKind::Snooker) = CueProfile {
            hardness: 5,
            tip: TipHardness::Soft,
            bend_mm: Some(5.1),
        };
        prefs.cue_profiles.edit(CueKind::Break).tip = TipHardness::Medium;
        prefs.write(&path).unwrap();
        assert_eq!(Preferences::read(&path).unwrap(), prefs);
        fs::write(&path, "(aim: (squirt_scale: 2.5))").unwrap();
        assert!(Preferences::read(&path).is_err());
        fs::write(&path, "(aim: (yaw_mrad: NaN))").unwrap();
        assert!(Preferences::read(&path).is_err());
        for invalid in [
            "natural_cps: NaN",
            "natural_cps: -1.",
            "strike_volume: 1.2",
            "strike_volume: -0.1",
            "camera_fov_deg: NaN",
            "unrecognized_setting: 20.0",
        ] {
            fs::write(&path, format!("(aim: ({invalid}))")).unwrap();
            assert!(Preferences::read(&path).is_err());
        }
        for invalid in ["0.0", "-1.0", "NaN", "inf"] {
            fs::write(&path, format!("(cue_speeds_mps: {{Break: {invalid}}})")).unwrap();
            assert!(Preferences::read(&path).is_err());
        }
        for invalid in ["0", "2", "10", "100"] {
            fs::write(
                &path,
                format!("(cue_profiles: {{Break: (hardness: {invalid}, tip: Hard)}})"),
            )
            .unwrap();
            assert!(Preferences::read(&path).is_err());
        }
        for invalid in ["-0.1", "6.1", "NaN", "inf"] {
            fs::write(
                &path,
                format!("(cue_profiles: {{Snooker: (hardness: 6, tip: Medium, bend_mm: Some({invalid}))}})"),
            )
            .unwrap();
            assert!(Preferences::read(&path).is_err());
        }
        fs::write(&path, "(cue_profiles: {Snooker: (hardness: 7, tip: Hard)})").unwrap();
        let saved = Preferences::read(&path)
            .unwrap()
            .cue_profiles
            .get(CueKind::Snooker);
        assert_eq!(saved, CueProfile::new(7, TipHardness::Hard));
        assert_eq!(saved.snooker_bend_mm(), 3.5);
        fs::remove_file(&path).unwrap();
    }
}
