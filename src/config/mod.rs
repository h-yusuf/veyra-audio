//! Local settings: ~/Library/Application Support/Veyra Audio/config.json.
//! Written atomically (temp file + rename) from the main thread only.

use crate::dsp::Sound;
use crate::presets::Preset;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Processing on (system audio routed through Veyra).
    pub enabled: bool,
    pub sound: Sound,
    pub custom: Vec<Preset>,
    /// How far the preamp is lowered automatically for boosts.
    pub headroom: crate::dsp::Headroom,
    /// Remember the sound per output device and restore it on switch.
    pub per_device: bool,
    /// Output device UID -> sound.
    pub profiles: BTreeMap<String, Sound>,
    /// Permission onboarding was shown.
    pub onboarded: bool,
    /// Real system audio has been received at least once (permission works).
    pub audio_verified: bool,
    /// Popover sections that are expanded (Bass & tone, Stereo, Limiter).
    pub sections_open: [bool; 3],
}

impl Default for Config {
    fn default() -> Self {
        Config {
            enabled: false,
            sound: Sound::default(),
            custom: Vec::new(),
            headroom: Default::default(),
            per_device: true,
            profiles: BTreeMap::new(),
            onboarded: false,
            audio_verified: false,
            sections_open: [true, false, false],
        }
    }
}

pub fn default_path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join("Library/Application Support/Veyra Audio/config.json")
}

impl Config {
    /// Missing or unreadable file -> defaults (a broken file is kept aside).
    pub fn load(path: &Path) -> Config {
        match std::fs::read_to_string(path) {
            Ok(s) => serde_json::from_str(&s).unwrap_or_else(|e| {
                eprintln!("veyra-audio: config unreadable ({e}), using defaults");
                let _ = std::fs::rename(path, path.with_extension("json.bad"));
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_partial_files() {
        let dir = std::env::temp_dir().join(format!("veyra-audio-test-{}", std::process::id()));
        let p = dir.join("config.json");
        let mut c = Config::default();
        c.sound.bands[3] = 2.5;
        c.profiles.insert("BuiltInSpeakerDevice".into(), c.sound.clone());
        c.save(&p).unwrap();
        assert_eq!(Config::load(&p), c);
        // Older/partial files fill in defaults.
        std::fs::write(&p, r#"{"enabled": true, "sound": {"preamp_db": -3.0}}"#).unwrap();
        let c = Config::load(&p);
        assert!(c.enabled && c.headroom == crate::dsp::Headroom::Balanced && c.sound.preamp_db == -3.0 && c.sound.limiter_on);
        std::fs::remove_dir_all(dir).ok();
    }
}
