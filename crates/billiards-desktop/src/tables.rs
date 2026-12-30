//! Desktop table content. A physical table ID can have several appearances.
//! Resolve the active style once at startup, independently of subsequent saves.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

use bevy::prelude::Resource;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
pub enum Finish {
    #[default]
    Q8,
    Kx11,
    /// Static rail caps and pocket linings come with the cabinet.
    Duya,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Style {
    pub id: String,
    pub name: [String; 2],
    pub description: [String; 2],
    pub preview: String,
    pub cabinet: String,
    pub finish: Finish,
    /// Override the shared gallery bake and contact points for a different base.
    #[serde(default)]
    pub rug_lightmap: Option<String>,
    #[serde(default)]
    feet_xz_m: Option<Vec<[f32; 2]>>,
}

#[derive(Deserialize)]
pub struct FloorShadow {
    pub image: String,
    pub size_xz_m: [f32; 2],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableSet {
    pub reference_m: [f32; 3],
    #[serde(default)]
    feet_xz_m: Vec<[f32; 2]>,
    #[serde(default)]
    pub floor_shadow: Option<FloorShadow>,
    #[serde(default)]
    default_style: String,
    #[serde(default)]
    styles: Vec<Style>,
    // Pre-selector installations specified a single cabinet directly.
    #[serde(default)]
    cabinet: String,
    #[serde(skip)]
    active: usize,
}

impl TableSet {
    pub fn styles(&self) -> &[Style] {
        &self.styles
    }

    pub fn active(&self) -> &Style {
        &self.styles[self.active]
    }

    pub fn feet_xz_m(&self) -> &[[f32; 2]] {
        self.active()
            .feet_xz_m
            .as_deref()
            .unwrap_or(&self.feet_xz_m)
    }

    pub fn resolve(&self, preferred: Option<&str>) -> usize {
        let find = |id: &str| self.styles.iter().position(|s| s.id == id);
        preferred
            .and_then(find)
            .or_else(|| find(&self.default_style))
            .unwrap_or(0)
    }

    fn prepare(&mut self, root: &Path, preferred: Option<&str>) -> io::Result<()> {
        let invalid = |reason| io::Error::new(io::ErrorKind::InvalidData, reason);
        let positive = |&x: &f32| x.is_finite() && x > 0.;
        if !self.reference_m.iter().all(positive)
            || !self.feet_xz_m.iter().flatten().all(|x| x.is_finite())
        {
            return Err(invalid("invalid table dimensions or foot positions"));
        }
        if let Some(shadow) = &self.floor_shadow {
            if !shadow.size_xz_m.iter().all(positive) {
                return Err(invalid("invalid floor shadow size"));
            }
            if !root.join(&shadow.image).is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("missing floor shadow {}", shadow.image),
                ));
            }
        }
        if !self.cabinet.is_empty() {
            if !self.styles.is_empty() || !self.default_style.is_empty() {
                return Err(invalid("use either a single cabinet or a list of styles"));
            }
            self.default_style = "original".into();
            self.styles.push(Style {
                id: self.default_style.clone(),
                name: ["原版".into(), "Original".into()],
                description: Default::default(),
                preview: String::new(),
                cabinet: std::mem::take(&mut self.cabinet),
                finish: Finish::Q8,
                rug_lightmap: None,
                feet_xz_m: None,
            });
        }
        let mut ids = BTreeSet::new();
        for style in &self.styles {
            if style.id.trim().is_empty() || !ids.insert(&style.id) {
                return Err(invalid("empty or duplicate table style ID"));
            }
            if let Some(feet) = &style.feet_xz_m
                && !feet.iter().flatten().all(|x| x.is_finite())
            {
                return Err(invalid("invalid style foot positions"));
            }
        }
        if !ids.contains(&self.default_style) {
            return Err(invalid("default_style must refer to a listed style"));
        }
        // An incomplete optional style should not prevent use of the other tables.
        self.styles.retain(|s| {
            for asset in std::iter::once(&s.cabinet).chain(&s.rug_lightmap) {
                let file = root.join(asset);
                if !file.is_file() {
                    eprintln!("Skipping table style {}: missing {}", s.id, file.display());
                    return false;
                }
            }
            true
        });
        if self.styles.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no installed cabinets",
            ));
        }
        self.active = self.resolve(preferred);
        Ok(())
    }
}

#[derive(Resource, Default)]
pub struct TableCatalog(BTreeMap<String, TableSet>);

impl TableCatalog {
    pub fn load(path: &Path, preferences: &BTreeMap<String, String>) -> io::Result<Self> {
        let mut tables: BTreeMap<String, TableSet> = ron::de::from_bytes(&fs::read(path)?)
            .map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{}: {e}", path.display()),
                )
            })?;
        let root = path.parent().unwrap_or(Path::new("."));
        for (id, table) in &mut tables {
            table
                .prepare(root, preferences.get(id).map(String::as_str))
                .map_err(|e| io::Error::new(e.kind(), format!("{}: {id}: {e}", path.display())))?;
        }
        Ok(Self(tables))
    }

    pub fn selectable(&self, id: &str) -> Option<&TableSet> {
        self.get(id).filter(|set| set.styles().len() > 1)
    }

    pub fn get(&self, id: &str) -> Option<&TableSet> {
        self.0.get(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "chinese-nine-foot";

    #[test]
    fn shipped_styles_have_distinct_previews_and_the_expected_cabinets() {
        let path = crate::bundled_file("table-visuals.ron");
        let catalog = TableCatalog::load(&path, &BTreeMap::new()).unwrap();
        let set = catalog.get(ID).unwrap();
        assert_eq!(set.reference_m, [2.54, 0.812, 1.27]);
        assert_eq!(set.feet_xz_m().len(), 6);
        assert!(set.active().rug_lightmap.is_none());
        assert_eq!(set.active().id, "kx11");
        assert_eq!(set.active().finish, Finish::Kx11);
        assert_eq!(set.active().cabinet, "models/kx11-cabinet.glb");
        let q8 = &set.styles()[set.resolve(Some("q8"))];
        assert_eq!(q8.finish, Finish::Q8);
        assert_eq!(q8.cabinet, "models/q8-cabinet.glb");
        assert!(q8.rug_lightmap.is_none());
        let mut previews = BTreeSet::new();
        for style in set.styles() {
            assert!(previews.insert(&style.preview));
            assert!(path.parent().unwrap().join(&style.preview).is_file());
            assert!(style.name.iter().all(|s| !s.is_empty()));
        }
        assert!(catalog.get("custom-stand").is_none());
    }

    fn shipped() -> TableSet {
        let mut sets: BTreeMap<String, TableSet> =
            ron::from_str(include_str!("../../../assets/table-visuals.ron")).unwrap();
        sets.remove(ID).unwrap()
    }

    #[test]
    fn the_default_and_saved_ids_do_not_depend_on_order_or_file_names() {
        let root = crate::bundled_file("catalog.ron")
            .parent()
            .unwrap()
            .to_owned();
        let mut set = shipped();
        set.styles.reverse();
        set.prepare(&root, Some("discontinued")).unwrap();
        assert_eq!(set.active().id, "kx11");
        assert_eq!(set.styles[set.resolve(Some("q8"))].finish, Finish::Q8);
        // Test a missing default with Q8 as the only surviving choice.
        for style in &mut set.styles {
            if style.id != "q8" {
                style.cabinet = "missing.glb".into();
            }
        }
        set.prepare(&root, Some("kx11")).unwrap();
        assert_eq!(set.active().finish, Finish::Q8);
        assert_eq!(set.styles.len(), 1);
    }

    #[test]
    fn duya_is_a_saved_style_of_the_same_physical_table() {
        let path = crate::bundled_file("table-visuals.ron");
        let mut set = shipped();
        set.prepare(path.parent().unwrap(), Some("duya")).unwrap();
        assert_eq!(set.active().finish, Finish::Duya);
        assert_eq!(set.active().cabinet, "models/duya-trim.glb");
        assert_eq!(set.active().preview, "models/duya-preview.png");
        assert_eq!(
            set.active().rug_lightmap.as_deref(),
            Some("models/duya-rug.png")
        );
        assert_eq!(set.feet_xz_m().len(), 8);
        assert_eq!(set.styles[set.resolve(None)].id, "kx11");
        assert!(set.styles.iter().any(|s| s.id == "q8"));
    }

    #[test]
    fn an_incomplete_duya_install_keeps_the_default_and_its_shadows() {
        let path = crate::bundled_file("table-visuals.ron");
        for missing_model in [true, false] {
            let mut set = shipped();
            let duya = set.styles.iter_mut().find(|s| s.id == "duya").unwrap();
            if missing_model {
                duya.cabinet = "missing.glb".into();
            } else {
                duya.rug_lightmap = Some("missing.png".into());
            }
            set.prepare(path.parent().unwrap(), Some("duya")).unwrap();
            assert_eq!(set.active().id, "kx11");
            assert_eq!(set.feet_xz_m().len(), 6);
            assert!(set.active().rug_lightmap.is_none());
            assert!(set.styles.iter().any(|s| s.id == "q8"));
        }
    }

    #[test]
    fn malformed_sets_are_rejected_before_rendering() {
        let root = crate::bundled_file("catalog.ron")
            .parent()
            .unwrap()
            .to_owned();
        let mut set = shipped();
        set.styles[1].id = set.styles[0].id.clone();
        assert!(set.prepare(&root, None).is_err());
        let mut set = shipped();
        set.default_style = "absent".to_owned();
        assert!(set.prepare(&root, None).is_err());
        let mut set = shipped();
        set.reference_m[0] = 0.;
        assert!(set.prepare(&root, None).is_err());
        let mut set = shipped();
        set.styles[0].feet_xz_m = Some(vec![[f32::NAN, 0.]]);
        assert!(set.prepare(&root, None).is_err());
    }

    #[test]
    fn a_legacy_manifest_still_loads_its_single_cabinet() {
        let path = crate::bundled_file("table-visuals.ron");
        let mut set: TableSet = ron::from_str(
            r#"(cabinet: "models/q8-cabinet.glb", reference_m: (2.54, 0.812, 1.27))"#,
        )
        .unwrap();
        set.prepare(path.parent().unwrap(), Some("kx11")).unwrap();
        assert_eq!(set.active().finish, Finish::Q8);
        assert_eq!(set.styles.len(), 1);
    }
}
