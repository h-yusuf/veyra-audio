# Architecture

## Signal path

```
 apps ──► output device D ──┐
                            │ Core Audio Process Tap on D, stream 0
                            │ (every process except Veyra Audio, muted while tapped)
                            ▼
              private aggregate device  { main subdevice D, tap }
                            │ one IO proc, one clock, one cycle
                            ▼
   preamp ► bass (3) ► tone (2) ► graphic EQ (10) ► parametric (≤16)
          ► stereo width ► crossfeed ► room
          ► dynamic bass guard (LR4 split at 150 Hz, low band only) ► limiter
                            │
                            ▼
                 aggregate output = device D  ──► speakers / headphones
```

The aggregate is created with tap auto-start off, so IO runs continuously
while processing is on. (With auto-start the HAL stops IO during silence, which
saves a little power but lets the first fraction of a second of the next sound
through unprocessed.)

The tap only captures what is headed for the device Veyra Audio plays to. An
app that captures our output and re-plays it on another device (eqMac,
loopback drivers) is therefore never tapped again: no feedback loop. A watchdog
still stops processing if the input stays far above full scale.

Tap and aggregate are private and owned by this process. If it exits or
crashes, macOS removes both and normal audio returns.

## Threads

| Thread | Runs | Touches |
|---|---|---|
| Main (AppKit) | UI, config, device policy, HAL listener callbacks (main dispatch queue), timers | `App` (thread-local `RefCell`), writes `ParamBus` |
| Core Audio IO | `engine::io_proc` only | its `Io` block (preallocated), `ParamBus` reads, `Meters` atomics |

The IO proc never allocates, locks, logs, touches files or calls into AppKit.

## Lock-free communication

- **UI → audio**: `dsp::Sound` (serde, user-facing) is flattened to a fixed
  `[f32; 161]` target and published through `ParamBus`, a single-writer seqlock
  over `AtomicU32`s. The audio thread checks one sequence number per block and
  copies the target only when it changed and no write was in progress. It never
  waits.
- **Smoothing**: the audio thread moves every parameter toward the target
  (60 ms time constant; frequencies in the log domain), recomputing only the
  biquads that moved. Gains are ramped per sample. Stages fade to 0 dB before
  switching off and are skipped entirely while inactive (flat costs ~0.05 % CPU).
- **Audio → UI**: `Meters` holds peak/limiter/clip atomics ("max since the UI
  last looked") and a 4096-sample atomic ring for the spectrum. The ring is
  written only while a display is visible (`meters.viz`).

## Device policy (`app.rs`)

HAL listeners: default output and device list (system), plus alive, nominal
rate and stream layout of the current device. Bursts are coalesced (350 ms),
then `check_route` restarts the route if the device, its rate, its channel
layout or its presence changed. Sleep stops the route; wake restarts it after
1.5 s. With per-device profiles on, each device's sound is saved and restored
on switch.

Permission: there is no public preflight API for system-audio capture, so until
real audio has been heard once, the app checks for "other processes are playing
(`kAudioProcessPropertyIsRunningOutput`) but the tap delivers pure digital
silence for 8 s". Then it stops the route (normal audio returns) and explains
how to grant access.

## Latency

IO buffer 256 frames requested on the aggregate. Core Audio's timestamps for an
IO cycle (output time − input time) are measured on every callback and shown in
Settings › Diagnostics; bass guard and limiter add 1.5 ms lookahead each.

## Output protection

With big bass boosts, loud masters push the output past the ceiling on
every kick. A full-mix limiter then ducks vocals and everything else by up to
~9 dB per kick (measured on a synthetic loud master with the Bass Booster
preset). The bass guard splits at 150 Hz (4th-order Linkwitz-Riley, bands in
phase) and turns down only the low band by just enough; on the same signal
the full-mix limiter then does nothing. Switching protection off passes peaks
through with no clamp at all.

## Files

```
src/main.rs              entry, CLI flags
src/app.rs               state, device/sleep/permission policy, save
src/bench.rs             --probe, --bench-dsp
src/audio/coreaudio.rs   typed HAL property helpers
src/audio/devices.rs     outputs, default device, volume, process objects
src/audio/routing.rs     tap + private aggregate
src/audio/engine.rs      IO proc, start/stop with fades, latency/load meters
src/dsp/biquad.rs        RBJ biquads (f64), validation, magnitude response
src/dsp/equalizer.rs     graphic bands, parametric filter type
src/dsp/bass.rs          sub / punch / warmth
src/dsp/stereo.rs        mid/side width
src/dsp/crossfeed.rs     crossfeed + room
src/dsp/limiter.rs       dynamic bass guard + lookahead limiter
src/dsp/spectrum.rs      atomic ring, FFT, display bands
src/dsp/mod.rs           Sound, ParamBus, Meters, Chain
src/presets/manager.rs   built-in presets
src/presets/autoeq.rs    AutoEQ / Equalizer APO import + export
src/config/mod.rs        JSON settings (atomic write)
src/diagnostics/mod.rs   process CPU and memory footprint
src/ui/*.rs              menu bar, popover, graph, advanced window, settings, icon
```
