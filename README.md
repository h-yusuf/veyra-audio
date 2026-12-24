# Veyra Audio

A free, open-source, native macOS menu bar equalizer for **all system audio**.
Rust DSP, AppKit UI, Apple's Core Audio Process Taps. No kernel extension, no
virtual audio driver, no BlackHole, no Electron, no web server, no accounts and
no telemetry.

Built for Apple Silicon (tested on a MacBook Air M2, 8 GB). Requires macOS 14.4 or newer.

## Features

- **System-wide processing** of real audio: Core Audio Process Tap on the
  current output device + a private aggregate device. Follows default-output
  changes, device disconnects, Bluetooth switches, sample-rate changes, sleep
  and wake. Quitting (or a crash) restores normal audio instantly.
- **Menu bar popover** (360 pt, everything in one panel): Volume / Bass /
  Width / Balance dials; the 10 EQ faders standing inside the live spectrum with
  the real response curve and stereo meters (drag, scroll, double-click to
  reset, Option for fine steps); preset menu with save/delete; preamp with
  Auto headroom; collapsible Bass & tone, Stereo & space and Limiter sections
  with their own switches; output device, sample rate and engine status.
- **10-band graphic EQ** (32 Hz – 16 kHz, ±12 dB) with the response curve
  computed from the same biquad coefficients the audio thread runs.
- **Parametric EQ**: up to 16 filters, Peak / Low shelf / High shelf / Low pass
  / High pass / Notch, frequency, gain, Q; add, delete, enable, disable.
- **Bass enhancement** with real filters: sub-bass low shelf (20–60 Hz), punch
  (60–120 Hz) and warmth (120–250 Hz); one conservative Bass Boost slider.
- **Sound enhancer**: mid/side stereo width, headphone crossfeed, subtle virtual
  room (early reflections). Each bypassable. These are stereo effects, not Dolby
  Atmos or Apple Spatial Audio, and there is no head tracking.
- **Audio safety**: automatic preamp headroom (from the real combined response),
  peak monitoring, clip indicator, dynamic bass protection (on loud peaks
  only the band below 150 Hz is turned down, so boosts never duck vocals)
  followed by a stereo-linked lookahead limiter; switch it off to let peaks
  pass through untouched,
  parameter smoothing (no clicks or level jumps on preset switches), fade in/out
  on start/stop.
- **Presets**: Flat, Bass Booster (broad +12 dB lift below 130 Hz, flat again
  by 1 kHz), Deep Bass, EDM, Rock, Vocal, Gaming, Warm Bass (gentle low-end
  lift with a -6 dB preamp).
  Custom presets, per-device profiles restored on output switch, AutoEQ /
  Equalizer APO parametric import and export.

## Install

1. Open `dist/VeyraAudio-1.0.0-arm64.dmg` and drag **Veyra Audio** to Applications.
2. The app is ad-hoc signed (no paid Developer ID). The first time, right-click
   the app › **Open** › Open.
3. Click the slider icon in the menu bar, then **Continue**. macOS asks for
   **System Audio Recording** permission (Privacy & Security › Screen & System
   Audio Recording). Audio is processed in memory only; nothing is recorded,
   stored or sent. If you decline, your normal audio keeps working.

If eqMac or another system equalizer is also running, both will process the
sound. Quit the other one for a clean comparison.

## Build from source

```sh
rustup target add aarch64-apple-darwin   # once
cargo test                               # DSP, presets, AutoEQ, config tests
./scripts/package.sh                     # -> dist/Veyra Audio.app + dist/VeyraAudio-<ver>-arm64.dmg
./scripts/benchmark.sh 60                # real measurements -> docs/BENCHMARK.md
```

Needs Rust 1.85+ (edition 2024) and the Xcode command line tools (`codesign`,
`iconutil`, `hdiutil`).

### Developer flags

| Flag | Purpose |
|---|---|
| `--probe [secs] [preset]` | Headless: process real system audio on the default output and print meters, HAL IO delay, DSP load |
| `--bench-dsp [secs]` | Time the DSP chain alone, flat and worst case |
| `--screenshots DIR` | Render the popover and window tabs to PNG and quit |
| `--config PATH` | Use another settings file |
| `--write-iconset DIR` | Export the app icon |

Settings live in `~/Library/Application Support/Veyra Audio/config.json`.

## Measured performance

See [docs/BENCHMARK.md](docs/BENCHMARK.md) (regenerate with `scripts/benchmark.sh`).
On the M2 test machine (60 s per phase, popover closed): processing off
0.12 % CPU / 22 MB; processing on 0.40 % CPU / 23 MB; processing with the
equalizer window open (30 fps spectrum) 3.9 % / 44 MB. Core Audio reports
10.67 ms from tap capture to playback, plus 3.0 ms protection lookahead.

## Known limits

- Only the output device's first stream is tapped. Channels beyond left/right
  pass through unprocessed (3 ms earlier than L/R, the protection lookahead).
- Ad-hoc signed only; distributing to other Macs without Gatekeeper prompts
  needs a Developer ID signature and notarization.
- Not yet exercised on this machine: Bluetooth headsets with a microphone in
  the same device (handled by switching off all aggregate inputs except the tap),
  sleep/wake, an actual permission denial, launch at login.
- Acoustic latency and battery impact were not measured.

## Architecture

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## License

MIT. Veyra Audio is an independent project. eqMac was used only as a functional
reference; no eqMac code, assets or branding are used.
