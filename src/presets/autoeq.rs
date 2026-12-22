//! AutoEQ "ParametricEQ.txt" and Equalizer APO parametric text.
//!
//!   Preamp: -6.4 dB
//!   Filter 1: ON LSC Fc 105 Hz Gain 6.2 dB Q 0.70
//!   Filter: ON PK Fc 1000 Hz Gain -3 dB BW Oct 1.0
//!
//! Supported types: PK/PEQ/Modal, LS/LSC/LSQ, HS/HSC/HSQ, LP/LPQ, HP/HPQ, NO.
//! Other APO commands (Channel, Include, GraphicEQ, Device...) are skipped.

use crate::dsp::biquad::Kind;
use crate::dsp::equalizer::{Filter, MAX_FILTERS};
use crate::dsp::{Sound, Stage};

#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub preamp: Option<f64>,
    pub filters: Vec<Filter>,
    /// Filter lines that could not be used (unknown type, over the limit...).
    pub skipped: usize,
}

fn kind_of(tok: &str) -> Option<Kind> {
    Some(match tok.to_ascii_uppercase().as_str() {
        "PK" | "PEQ" | "MODAL" => Kind::Peak,
        "LS" | "LSC" | "LSQ" => Kind::LowShelf,
        "HS" | "HSC" | "HSQ" => Kind::HighShelf,
        "LP" | "LPQ" => Kind::LowPass,
        "HP" | "HPQ" => Kind::HighPass,
        "NO" => Kind::Notch,
        _ => return None,
    })
}

fn num(s: &str) -> Option<f64> {
    s.trim_end_matches(|c: char| c.is_ascii_alphabetic()).replace(',', ".").parse().ok().filter(|v: &f64| v.is_finite())
}

pub fn parse(text: &str) -> Parsed {
    let mut out = Parsed::default();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        let Some((head, rest)) = line.split_once(':') else { continue };
        let head = head.trim().to_ascii_lowercase();
        let toks: Vec<&str> = rest.split_whitespace().collect();
        if head == "preamp" {
            if let Some(v) = toks.first().and_then(|t| num(t)) {
                out.preamp = Some(out.preamp.unwrap_or(0.0) + v);
            }
            continue;
        }
        if !(head == "filter" || head.starts_with("filter ")) {
            continue;
        }
        let mut i = 0;
        let enabled = match toks.first().map(|t| t.to_ascii_uppercase()) {
            Some(t) if t == "ON" => {
                i = 1;
                true
            }
            Some(t) if t == "OFF" => {
                i = 1;
                false
            }
            _ => true,
        };
        let Some(kind) = toks.get(i).and_then(|t| kind_of(t)) else {
            out.skipped += 1;
            continue;
        };
        i += 1;
        // Optional slope token after shelf type, e.g. "LS 12dB" (slope ignored, Q used).
        if toks.get(i).is_some_and(|t| t.to_ascii_lowercase().ends_with("db")) {
            i += 1;
        }
        let (mut fc, mut gain, mut q) = (None, 0.0, None);
        while i < toks.len() {
            let key = toks[i].to_ascii_lowercase();
            match key.as_str() {
                "fc" => fc = toks.get(i + 1).and_then(|t| num(t)),
                "gain" => gain = toks.get(i + 1).and_then(|t| num(t)).unwrap_or(0.0),
                "q" => q = toks.get(i + 1).and_then(|t| num(t)),
                "bw" => {
                    // "BW Oct 1.0"
                    if let Some(bw) = toks.get(i + 2).and_then(|t| num(t)) {
                        let p = 2f64.powf(bw);
                        q = Some(p.sqrt() / (p - 1.0));
                    }
                    i += 1;
                }
                _ => {}
            }
            i += 1;
        }
        let Some(freq) = fc else {
            out.skipped += 1;
            continue;
        };
        if out.filters.len() >= MAX_FILTERS {
            out.skipped += 1;
            continue;
        }
        let q = q.unwrap_or(if kind == Kind::Peak { 1.41 } else if kind == Kind::Notch { 30.0 } else { 0.707 });
        out.filters.push(Filter { enabled, kind, freq, gain, q });
    }
    out
}

fn code(k: Kind) -> &'static str {
    match k {
        Kind::Peak => "PK",
        Kind::LowShelf => "LSC",
        Kind::HighShelf => "HSC",
        Kind::LowPass => "LPQ",
        Kind::HighPass => "HPQ",
        Kind::Notch => "NO",
    }
}

/// Export the whole active chain (bass, tone, graphic and parametric stages) as
/// one parametric list, so other equalizers reproduce the same curve.
pub fn export(sound: &Sound, preamp_db: f64) -> String {
    let mut s = format!("Preamp: {preamp_db:.1} dB\n");
    let stages: Vec<Stage> = sound.stages(48000.0).into_iter().filter(|s| s.active).collect();
    for (i, st) in stages.iter().enumerate() {
        s += &format!("Filter {}: ON {} Fc {:.0} Hz Gain {:.1} dB Q {:.2}\n", i + 1, code(st.kind), st.freq, st.gain, st.q);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_autoeq_file() {
        let t = "Preamp: -6.4 dB\nFilter 1: ON LSC Fc 105 Hz Gain 6.2 dB Q 0.70\nFilter 2: ON PK Fc 152 Hz Gain -3.1 dB Q 0.47\nFilter 3: OFF HSC Fc 10000 Hz Gain -1.4 dB Q 0.70\n";
        let p = parse(t);
        assert_eq!(p.preamp, Some(-6.4));
        assert_eq!(p.filters.len(), 3);
        assert_eq!(p.filters[0], Filter { enabled: true, kind: Kind::LowShelf, freq: 105.0, gain: 6.2, q: 0.70 });
        assert_eq!(p.filters[1].kind, Kind::Peak);
        assert!(!p.filters[2].enabled);
        assert_eq!(p.skipped, 0);
    }

    #[test]
    fn parses_apo_variants() {
        let t = "Device: all\nChannel: all\nPreamp: -3 dB\nFilter: ON PK Fc 1000 Hz Gain 3 dB BW Oct 1.0\nFilter: ON LP Fc 15000 Hz\nFilter: ON LS 12dB Fc 80 Hz Gain 4 dB\nFilter: ON BP Fc 1000 Hz\nFilter: ON NO Fc 60 Hz\nGraphicEQ: 20 0; 30 1\n";
        let p = parse(t);
        assert_eq!(p.preamp, Some(-3.0));
        assert_eq!(p.filters.len(), 4);
        assert!((p.filters[0].q - 1.414).abs() < 0.01);
        assert_eq!(p.filters[1].kind, Kind::LowPass);
        assert_eq!(p.filters[2].kind, Kind::LowShelf);
        assert_eq!(p.filters[2].gain, 4.0);
        assert_eq!(p.filters[3].kind, Kind::Notch);
        assert_eq!(p.skipped, 1); // BP
    }

    #[test]
    fn export_roundtrips_response() {
        let mut s = Sound::default();
        s.bands[2] = 4.0;
        s.sub_db = 3.0;
        s.treble_db = -2.0;
        let txt = export(&s, -5.0);
        let p = parse(&txt);
        assert_eq!(p.preamp, Some(-5.0));
        let mut back = Sound::default();
        back.filters = p.filters;
        for f in [30.0, 125.0, 1000.0, 10000.0] {
            assert!((back.response_db(f, 48000.0) - s.response_db(f, 48000.0)).abs() < 0.05, "{f}");
        }
    }
}
