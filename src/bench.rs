//! Headless measurement modes (used by scripts/benchmark.sh).

use crate::audio::{devices, engine::Engine};
use crate::diagnostics::Probe;
use crate::dsp::{self, Chain, Meters, ParamBus, Sound};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

/// Start the real engine on the default output and print meters twice a second.
pub fn probe(secs: f64, preset: Option<String>) {
    println!("own process object: {}", devices::own_process());
    for d in devices::outputs() {
        println!("output: {} [{}] {} Hz, {} ch, {}", d.name, d.uid, d.rate, d.out_channels, d.transport_label());
    }
    // VEYRA_PROBE_UID picks a device other than the default output.
    let pick = std::env::var("VEYRA_PROBE_UID").ok().and_then(|u| devices::outputs().into_iter().find(|d| d.uid == u));
    let Some(dev) = pick.or_else(|| devices::default_output().and_then(devices::info)) else {
        return println!("no default output");
    };
    println!("default output: {} ({} Hz)", dev.name, dev.rate);
    let mut sound = Sound::default();
    if let Some(name) = preset {
        match crate::presets::builtin().into_iter().find(|p| p.name == name) {
            Some(p) => sound.apply_tone(&p.sound),
            None => return println!("unknown preset {name}"),
        }
        println!("preset {name}: effective preamp {:+.2} dB, response peak {:+.2} dB", sound.effective_preamp(crate::dsp::Headroom::Balanced, dev.rate), sound.peak_db(dev.rate));
    }
    let mut eng = Engine::new(&sound.target(crate::dsp::Headroom::Balanced, dev.rate));
    if let Err(e) = eng.start(&dev) {
        return println!("start failed: {e}");
    }
    let run = eng.running.as_ref().unwrap();
    println!("engine running at {} Hz, IO buffer {} frames", run.rate, run.latency.buffer_frames);
    let mut probe = Probe::new(&eng.shared);
    let t = Instant::now();
    while t.elapsed().as_secs_f64() < secs {
        std::thread::sleep(Duration::from_millis(500));
        let m = &eng.shared.meters;
        let r = probe.sample(&eng.shared);
        println!(
            "callbacks={} heard={} in={:.3}/{:.3} out={:.3}/{:.3} io_delay={:.2}ms slowest_callback={:.0}us dsp={:.2}% cpu={:.2}% mem={:.1}MB others_playing={}",
            m.callbacks.load(Relaxed),
            m.heard.load(Relaxed),
            Meters::take(&m.in_peak[0]),
            Meters::take(&m.in_peak[1]),
            Meters::take(&m.out_peak[0]),
            Meters::take(&m.out_peak[1]),
            r.io_delay_ms,
            r.max_callback_us,
            r.dsp_pct,
            r.cpu_pct,
            r.footprint_mb,
            devices::others_playing(devices::own_process(), dev.id),
        );
    }
    eng.stop();
    println!("stopped; route destroyed");
}

/// Time the DSP chain alone: every stage active (worst case) and default.
pub fn dsp(secs: f64) {
    let fs = 48000.0;
    let block = 256;
    let mut worst = crate::presets::builtin().into_iter().find(|p| p.name == "Warm Bass").unwrap().sound;
    (worst.sub_db, worst.punch_db, worst.warmth_db, worst.mid_db, worst.treble_db) = (4.0, 2.0, 1.0, 1.0, 1.0);
    worst.filters = (0..16).map(|i| dsp::equalizer::Filter { freq: 40.0 * 1.4f64.powi(i), gain: 1.5, ..Default::default() }).collect();
    (worst.width_on, worst.width, worst.crossfeed_on, worst.room_on) = (true, 1.3, true, true);
    for (name, sound) in [("flat (all filters bypassed)", Sound::default()), ("worst case (31 filters + width + crossfeed + room + limiter)", worst)] {
        let bus = ParamBus::new(&sound.target(crate::dsp::Headroom::Balanced, fs));
        let m = Meters::new();
        let mut chain = Chain::new(fs, &bus);
        let mut l: Vec<f64> = (0..block).map(|i| (i as f64 * 0.05).sin() * 0.3).collect();
        let mut r = l.clone();
        let t = Instant::now();
        let mut frames = 0u64;
        let mut max_block = Duration::ZERO;
        while t.elapsed().as_secs_f64() < secs {
            let b0 = Instant::now();
            chain.process(&mut l, &mut r, &bus, &m);
            max_block = max_block.max(b0.elapsed());
            frames += block as u64;
        }
        let audio_s = frames as f64 / fs;
        let wall = t.elapsed().as_secs_f64();
        println!(
            "{name}: {:.0}x real time, {:.3}% of one core at {fs} Hz stereo, {:.2} µs per {block}-frame block (max {:.1} µs)",
            audio_s / wall,
            100.0 * wall / audio_s,
            wall / (frames / block as u64) as f64 * 1e6,
            max_block.as_secs_f64() * 1e6
        );
    }
}

/// Measure another equalizer's real response: stepped sine tones (third-octave,
/// 20 Hz - 16 kHz, -20 dBFS) are played with afplay to the current default
/// output (e.g. eqMac's device); the processed result is tapped where that app
/// plays (`tap_uid`) and the level of each tone is measured with a windowed DFT.
pub fn measure(tap_uid: &str) {
    const FS: f64 = 48000.0;
    const AMP: f64 = 0.1;
    const TONE_S: f64 = 0.6;
    const STEP_S: f64 = 0.75;
    let freqs: Vec<f64> = (0..30).map(|i| 20.0 * 2f64.powf(i as f64 / 3.0)).filter(|f| *f <= 16500.0).collect();

    // Test signal as a 16-bit stereo WAV.
    let total = (freqs.len() as f64 * STEP_S * FS) as usize;
    let mut pcm = vec![0i16; total * 2];
    for (k, f) in freqs.iter().enumerate() {
        let start = (k as f64 * STEP_S * FS) as usize;
        let n = (TONE_S * FS) as usize;
        let fade = (0.01 * FS) as usize;
        for i in 0..n {
            let env = (i.min(n - 1 - i) as f64 / fade as f64).min(1.0);
            let v = (AMP * env * (2.0 * std::f64::consts::PI * f * i as f64 / FS).sin() * 32767.0) as i16;
            pcm[(start + i) * 2] = v;
            pcm[(start + i) * 2 + 1] = v;
        }
    }
    let path = std::env::temp_dir().join("veyra-audio-tones.wav");
    let mut wav = Vec::with_capacity(44 + pcm.len() * 2);
    let data_len = (pcm.len() * 2) as u32;
    wav.extend(b"RIFF");
    wav.extend((36 + data_len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend((FS as u32).to_le_bytes());
    wav.extend((FS as u32 * 4).to_le_bytes());
    wav.extend(4u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(data_len.to_le_bytes());
    for s in &pcm {
        wav.extend(s.to_le_bytes());
    }
    if let Err(e) = std::fs::write(&path, wav) {
        return println!("cannot write test tones: {e}");
    }

    let Some(dev) = devices::outputs().into_iter().find(|d| d.uid == tap_uid) else {
        return println!("no output device with UID {tap_uid}");
    };
    let mut sound = Sound::default();
    sound.limiter_on = false;
    let mut eng = Engine::new(&sound.target(crate::dsp::Headroom::Off, dev.rate));
    if let Err(e) = eng.start(&dev) {
        return println!("start failed: {e}");
    }
    let fs = eng.running.as_ref().unwrap().rate;
    eng.shared.meters.viz.store(true, Relaxed);
    let player = std::process::Command::new("/usr/bin/afplay").arg(&path).spawn();
    let Ok(mut player) = player else { return println!("afplay failed") };

    // Wait for the first tone to arrive at the tap.
    let mut probe = vec![0.0; 1024];
    let t_wait = Instant::now();
    let t0 = loop {
        eng.shared.meters.ring.latest(&mut probe);
        if probe.iter().any(|v| v.abs() > AMP * 0.01) {
            // The detected onset is within the last 1024 samples.
            break Instant::now() - Duration::from_secs_f64(1024.0 / fs / 2.0);
        }
        if t_wait.elapsed() > Duration::from_secs(5) {
            let _ = player.kill();
            eng.stop();
            return println!("no signal reached {} - is the default output the device that app captures?", dev.name);
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let n = 16384;
    let mut buf = vec![0.0; n];
    println!("freq_hz,level_dbfs,gain_db");
    let mut rows = vec![];
    for (k, f) in freqs.iter().enumerate() {
        // Window ends 0.5 s into tone k (its steady part).
        let due = t0 + Duration::from_secs_f64(k as f64 * STEP_S + 0.5);
        if let Some(d) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(d);
        }
        eng.shared.meters.ring.latest(&mut buf);
        let win = ((TONE_S - 0.1) * fs).min(n as f64) as usize;
        let x = &buf[n - win..];
        let (mut re, mut im, mut wsum) = (0.0, 0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let w = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / win as f64).cos();
            let ph = 2.0 * std::f64::consts::PI * f * i as f64 / fs;
            re += v * w * ph.cos();
            im -= v * w * ph.sin();
            wsum += w;
        }
        let amp = 2.0 * (re * re + im * im).sqrt() / wsum;
        if std::env::var("VEYRA_MEASURE_DEBUG").is_ok() {
            let rms = (x.iter().map(|v| v * v).sum::<f64>() / x.len() as f64).sqrt();
            let nz = x.iter().filter(|v| **v != 0.0).count();
            eprintln!("dbg f={f:.0} win={win} rms={rms:.4} sine_amp_est={:.4} nonzero={nz} t={:.3}", rms * 2f64.sqrt(), t0.elapsed().as_secs_f64());
        }
        let level = 20.0 * amp.max(1e-9).log10();
        rows.push((*f, level, level - 20.0 * AMP.log10()));
        println!("{:.0},{:.2},{:+.2}", f, level, level - 20.0 * AMP.log10());
    }
    let _ = player.wait();
    eng.stop();
    let _ = std::fs::remove_file(&path);
    let ref1k = rows.iter().min_by(|a, b| (a.0 - 1000.0).abs().total_cmp(&(b.0 - 1000.0).abs())).map(|r| r.2).unwrap_or(0.0);
    println!("# gain relative to ~1 kHz:");
    for (f, _, g) in &rows {
        println!("# {:>6.0} Hz {:+6.1} dB", f, g - ref1k);
    }
}
