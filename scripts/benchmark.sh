#!/bin/sh
# Measure the real app on this Mac and write docs/BENCHMARK.md.
#   ./scripts/benchmark.sh [seconds-per-phase]
# Phases (popover closed, menu bar app running normally):
#   off  - processing switched off (idle utility)
#   on   - processing system audio with the Warm Bass preset
# The binary is started directly (not via `open`) so it inherits this
# terminal's System Audio Recording permission.
set -eu
cd "$(dirname "$0")/.."
SECS=${1:-60}
BIN="dist/Veyra Audio.app/Contents/MacOS/veyra-audio"
[ -x "$BIN" ] || ./scripts/package.sh
TMP=$(mktemp -d)
OUT=docs/BENCHMARK.md

cpu_s() { # cumulative CPU seconds of a pid, from ps TIME ([[dd-]hh:]mm:ss.cc)
  ps -o time= -p "$1" | awk '{n=split($1,a,":"); s=0; for(i=1;i<=n;i++) s=s*60+a[i]; print s}'
}
footprint_mb() {
  /usr/bin/footprint -p "$1" 2>/dev/null | awk '/phys_footprint:/ {v=$2; u=$3; if (u=="KB") v/=1024; if (u=="GB") v*=1024; print v; exit}'
}

phase() { # name enabled [extra args]
  cat > "$TMP/config.json" <<JSON
{"enabled": $2, "onboarded": true, "audio_verified": true, "auto_headroom": true,
 "sound": {"preamp_db": -6.0, "bands": [4,5,3,0,-1,0,0,-1,0,1]}}
JSON
  "$BIN" --config "$TMP/config.json" ${3:-} >"$TMP/$1.log" 2>&1 &
  PID=$!
  sleep 8   # launch + engine start settle
  C0=$(cpu_s $PID); T0=$(date +%s)
  sleep "$SECS"
  C1=$(cpu_s $PID); T1=$(date +%s)
  MEM=$(footprint_mb $PID); RSS=$(ps -o rss= -p $PID | awk '{printf "%.1f", $1/1024}')
  THREADS=$(ps -M -p $PID | tail -n +2 | wc -l | tr -d ' ')
  kill $PID; wait $PID 2>/dev/null || true
  echo "$1 $(echo "$C0 $C1 $T0 $T1" | awk '{printf "%.2f", 100*($2-$1)/($4-$3)}') ${MEM:-?} $RSS $THREADS"
}

# Only one instance may run (two would tap each other): pause the user's copy.
WAS_RUNNING=""
if pgrep -f "Veyra Audio.app/Contents/MacOS/veyra-audio" >/dev/null; then
  WAS_RUNNING=$(ps -o comm= -p "$(pgrep -f 'Veyra Audio.app/Contents/MacOS/veyra-audio' | head -1)" | sed 's|/Contents/MacOS/veyra-audio||')
  osascript -e 'tell application id "app.veyra.audio" to quit' >/dev/null 2>&1 || true
  sleep 2
fi

DSP=$("$BIN" --bench-dsp 5)
PROBE=$("$BIN" --probe 4 "Warm Bass" | tail -3)
R_OFF=$(phase off false)
R_ON=$(phase on true)
R_VIS=$(phase on+window true --open-window)
DEV=$("$BIN" --probe 0.1 | sed -n 's/^default output: //p')
HW=$(sysctl -n machdep.cpu.brand_string); MEMGB=$(($(sysctl -n hw.memsize)/1073741824)); OS=$(sw_vers -productVersion)

row() { echo "$1" | awk '{printf "| %s | %s %% | %s MB | %s MB | %s |\n", $1, $2, $3, $4, $5}'; }
{
echo "# Veyra Audio benchmark"
echo
echo "Measured $(date '+%Y-%m-%d %H:%M') on $HW, ${MEMGB} GB, macOS $OS, output: $DEV."
echo "Release build ($(du -sh "dist/Veyra Audio.app" | cut -f1) app bundle). Each phase: ${SECS} s, popover closed, after 8 s settle."
echo "Produced by \`scripts/benchmark.sh\`; numbers are copied from the tools named below, not estimated."
echo
echo "## Whole app (ps TIME delta / footprint)"
echo
echo "| Phase | CPU (one core) | Memory footprint | RSS | Threads |"
echo "|---|---|---|---|---|"
row "$R_OFF"
row "$R_ON"
row "$R_VIS"
echo
echo "- off: processing switched off. No tap, no aggregate device, no audio thread."
echo "- on: processing real system audio with the Warm Bass preset (popover closed, no spectrum work)."
echo "- on+window: same, with the equalizer window open in front (30 fps spectrum, meters, FFT)."
echo
echo "## DSP chain alone (\`--bench-dsp\`, synthetic audio, 48 kHz stereo, 256-frame blocks)"
echo
echo '```'
echo "$DSP"
echo '```'
echo
echo "\`max\` above is the slowest block on an ordinary (not real-time) thread, so it includes the OS"
echo "preempting the benchmark; the real audio thread's slowest callback is shown in the live route below."
echo
echo "## Live route (\`--probe\`, real system audio, HAL timestamps)"
echo
echo '```'
echo "$PROBE"
echo '```'
echo
echo "\`io_delay\` is the IO cycle's output time minus its input time as reported by Core Audio"
echo "(tap capture to playback). Output protection (bass guard + limiter) adds a further 3.0 ms lookahead. Acoustic"
echo "end-to-end latency was not measured (it needs a loopback microphone setup)."
echo "Battery impact was not measured."
} > "$OUT"
cat "$OUT"
rm -rf "$TMP"
[ -n "$WAS_RUNNING" ] && open "$WAS_RUNNING" || true
