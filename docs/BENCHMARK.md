# Veyra Audio benchmark

Measured 2026-12-22 11:41 on Apple M2, 8 GB, macOS 27.2.1, output: External Headphones (48000 Hz).
Release build (1.0M app bundle). Each phase: 60 s, popover closed, after 8 s settle.
Produced by `scripts/benchmark.sh`; numbers are copied from the tools named below, not estimated.

## Whole app (ps TIME delta / footprint)

| Phase | CPU (one core) | Memory footprint | RSS | Threads |
|---|---|---|---|---|
| off | 0.12 % | 22 MB | 24.4 MB | 4 |
| on | 0.40 % | 23 MB | 22.6 MB | 5 |
| on+window | 3.88 % | 44 MB | 22.5 MB | 5 |

- off: processing switched off. No tap, no aggregate device, no audio thread.
- on: processing real system audio with the Warm Bass preset (popover closed, no spectrum work).
- on+window: same, with the equalizer window open in front (30 fps spectrum, meters, FFT).

## DSP chain alone (`--bench-dsp`, synthetic audio, 48 kHz stereo, 256-frame blocks)

```
flat (all filters bypassed): 1817x real time, 0.055% of one core at 48000 Hz stereo, 2.94 µs per 256-frame block (max 36111.5 µs)
worst case (31 filters + width + crossfeed + room + limiter): 151x real time, 0.664% of one core at 48000 Hz stereo, 35.42 µs per 256-frame block (max 8181.0 µs)
```

`max` above is the slowest block on an ordinary (not real-time) thread, so it includes the OS
preempting the benchmark; the real audio thread's slowest callback is shown in the live route below.

## Live route (`--probe`, real system audio, HAL timestamps)

```
callbacks=668 heard=true in=0.599/0.599 out=0.455/0.455 io_delay=12.71ms slowest_callback=49us dsp=0.22% cpu=0.43% mem=4.8MB others_playing=true
callbacks=762 heard=true in=0.593/0.593 out=0.459/0.459 io_delay=12.71ms slowest_callback=49us dsp=0.21% cpu=0.48% mem=4.8MB others_playing=true
stopped; route destroyed
```

`io_delay` is the IO cycle's output time minus its input time as reported by Core Audio
(tap capture to playback). The limiter adds a further 1.5 ms lookahead. Acoustic
end-to-end latency was not measured (it needs a loopback microphone setup).
Battery impact was not measured.
