//! Per-catalog profile I/O. Never overwrite an unreadable or invalid player file.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use super::Preferences;

pub(super) struct ProfileStore {
    path: PathBuf,
    pub(super) protected: bool,
}

impl ProfileStore {
    pub(super) fn open(catalog: &Path) -> (Self, Preferences) {
        let path = catalog.with_extension("player.ron");
        let loaded = Preferences::read(&path);
        if let Err(error) = &loaded {
            eprintln!(
                "{}: {error}. Using defaults and preserving this file.",
                path.display()
            );
        }
        (
            Self {
                path,
                protected: loaded.is_err(),
            },
            loaded.unwrap_or_default(),
        )
    }

    pub(super) fn save(&self, prefs: &Preferences) -> bool {
        if self.protected {
            return false;
        }
        match prefs.write(&self.path) {
            Ok(()) => true,
            Err(error) => {
                bevy::log::warn!("Cannot write {}: {error}", self.path.display());
                false
            }
        }
    }
}

impl Preferences {
    pub(super) fn read(path: &Path) -> io::Result<Self> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        let mut prefs: Self = ron::de::from_bytes(&bytes)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        // Retired cues keep their own tuning but cannot be equipped.
        prefs.cue = prefs.cue.playable();
        // An old profile only has one gain. Derive its reference once, before
        // any edits, so moving the travel slider never changes shot power.
        if prefs.aim.natural_cps == 0. {
            prefs.aim.natural_cps = 1000. / prefs.aim.stroke_scale;
        }
        if !prefs.valid() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid calibration",
            ));
        }
        Ok(prefs)
    }

    pub(super) fn write(&self, path: &Path) -> io::Result<()> {
        let text = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(io::Error::other)?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let result = fs::write(&tmp, text).and_then(|()| fs::rename(&tmp, path));
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }
}
