//! Built-in presets. Custom presets and per-device profiles live in the config
//! file (see `config`), so there is one place on disk to back up.

use crate::dsp::Sound;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub sound: Sound,
}

fn eq(name: &str, preamp: f64, bands: [f64; 10], bass: (f64, f64, f64)) -> Preset {
    let mut s = Sound::default();
    s.preamp_db = preamp;
    s.bands = bands;
    (s.sub_db, s.punch_db, s.warmth_db) = bass;
    Preset { name: name.into(), sound: s }
}

/// Listening starters. Every one relies on automatic headroom, so none of them
/// can push the output past full scale.
pub fn builtin() -> Vec<Preset> {
    vec![
        eq("Flat", 0.0, [0.0; 10], (0.0, 0.0, 0.0)),
        // Broad low-end lift that falls back to flat by 1 kHz. Band values are
        // the real response wanted at each centre (bands are compensated).
        eq("Bass Booster", 0.0, [12.0, 12.0, 10.0, 7.0, 3.8, 0.7, 0.1, 0.0, 0.0, 0.0], (1.0, 0.0, 0.0)),
        eq("Deep Bass", 0.0, [1.0, 1.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 1.0], (6.0, 3.5, 1.0)),
        eq("EDM", 0.0, [4.0, 3.5, 1.5, 0.0, -1.0, -0.5, 0.5, 1.5, 2.5, 3.0], (2.0, 1.5, 0.0)),
        eq("Rock", 0.0, [3.5, 2.5, 1.0, -0.5, -1.5, -1.0, 0.5, 2.5, 3.5, 3.5], (0.0, 0.0, 0.0)),
        eq("Vocal", 0.0, [-2.0, -1.5, -1.0, 0.5, 2.0, 3.0, 3.0, 2.0, 0.5, -0.5], (0.0, 0.0, 0.0)),
        eq("Gaming", 0.0, [1.5, 1.0, 0.0, -1.0, -1.0, 0.5, 2.5, 3.5, 2.5, 1.0], (0.0, 0.0, 0.0)),
        // A customisable listening preset, not a measured headphone correction.
        eq("Warm Bass", -6.0, [4.0, 5.0, 3.0, 0.0, -1.0, 0.0, 0.0, -1.0, 0.0, 1.0], (0.0, 0.0, 0.0)),
    ]
}

pub fn is_builtin(name: &str) -> bool {
    builtin().iter().any(|p| p.name == name)
}

#[cfg(test)]
mod tests {
    /// Reference: a bass-booster curve measured on 2026-12-22 with
    /// `--measure-eq` (third-octave sine steps through another equalizer).
    #[test]
    fn bass_booster_matches_measured_reference() {
        let reference = [
            (20.0, 4.64), (25.0, 8.42), (32.0, 12.95), (40.0, 11.15), (50.0, 10.75), (63.0, 12.41), (80.0, 10.25), (101.0, 9.56),
            (127.0, 10.23), (160.0, 7.90), (202.0, 7.03), (254.0, 7.21), (320.0, 5.25), (403.0, 4.11), (508.0, 3.75), (640.0, 2.39),
            (806.0, 1.27), (1016.0, 0.69), (2032.0, 0.14), (4064.0, 0.03), (8127.0, 0.01), (16255.0, 0.0),
        ];
        let p = super::builtin().into_iter().find(|p| p.name == "Bass Booster").unwrap();
        for (f, want) in reference {
            let got = p.sound.response_curve(&[f], 48000.0)[0];
            assert!((got - want).abs() < 1.0, "{f} Hz: {got:.1} vs {want:.1}");
        }
    }

    #[test]
    fn builtins_are_named_and_within_range() {
        let b = super::builtin();
        for n in ["Flat", "Bass Booster", "Deep Bass", "EDM", "Rock", "Vocal", "Gaming", "Warm Bass"] {
            assert!(b.iter().any(|p| p.name == n), "{n}");
        }
        for p in &b {
            assert!(p.sound.bands.iter().all(|g| g.abs() <= 12.0));
        }
    }
}
