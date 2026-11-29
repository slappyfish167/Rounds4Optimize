#!/usr/bin/env bash
# One-shot performance report: system info + sim stress + GPU frame cost + rollback soak.
# Writes bench_report_<timestamp>.txt next to this script; send that file back.
#
#   ./run.sh           full run (about 3-5 minutes)
#   ./run.sh --quick   tiny counts, just to check the script works
#
# Works from a prebuilt bundle (stackshot, stress, soak next to this script) or from a
# repo checkout (builds with cargo on first use).
set -u
cd "$(dirname "$0")"
HERE="$PWD"
QUICK=0
[ "${1:-}" = "--quick" ] && QUICK=1

BIN="$HERE"
if [ ! -x "$HERE/stackshot" ]; then
  ROOT="$(cd ../.. && pwd)"
  if ! command -v cargo >/dev/null 2>&1; then
    echo "No prebuilt binaries here and cargo is not installed. Install Rust (https://rustup.rs) or use the bundle." >&2
    exit 1
  fi
  echo "Building (release). First time takes several minutes..."
  (cd "$ROOT" && cargo build --release -p stackshot && cargo build --release -p ss_sim --example stress && cargo build --release -p ss_net --example soak) || { echo "build failed" >&2; exit 1; }
  BIN="$ROOT/target/release"
  EXBIN="$ROOT/target/release/examples"
else
  EXBIN="$HERE"
fi

OUT="$HERE/bench_report_$(date +%Y%m%d_%H%M%S).txt"
TMP="bench_tmp"; mkdir -p "$TMP"
trap 'rm -rf "$TMP"' EXIT

section() { { echo; echo "=================== $1"; } | tee -a "$OUT"; }
run() { echo "\$ $*" | tee -a "$OUT"; "$@" 2>&1 | tee -a "$OUT"; echo "(exit ${PIPESTATUS[0]})" | tee -a "$OUT"; }

: > "$OUT"
section "SYSTEM"
{
  echo "date: $(date -u +%FT%TZ)"
  echo "os: $(uname -srm)"
  echo "cpu: $(lscpu 2>/dev/null | sed -n 's/^Model name:[[:space:]]*//p')"
  echo "logical cores: $(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null)"
  echo "ram: $(free -h 2>/dev/null | awk '/Mem:/{print $2}')"
  echo "gpu: $(nvidia-smi --query-gpu=name,driver_version,memory.total --format=csv,noheader 2>/dev/null || lspci 2>/dev/null | grep -i -E 'vga|3d' )"
  echo "power plan/governor: $(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null || echo n/a)"
} | tee -a "$OUT"

if [ "$QUICK" = 1 ]; then BULLETS="2000"; PART=20000; SHOTSZ=640x360; SOAKS=3; else BULLETS="10000 50000 250000"; PART=1000000; SHOTSZ=1920x1080; SOAKS=15; fi

section "SIM STRESS (ms per tick; budget 8.33 ms at 120 Hz)"
run "$EXBIN/stress" $BULLETS

section "GPU FRAME COST, 50k bullets + particle flood, headless ($SHOTSZ)"
for q in low high insane; do
  run "$BIN/stackshot" --mute --no-steam --no-mods --shot "$TMP/$q.png" --stress 50000 --particles $PART --quality $q --size $SHOTSZ --ticks 600 --shot-frames 24
done

section "GPU FRAME COST on the low-power GPU (integrated, if any; same adapter otherwise) ($SHOTSZ)"
for q in low high; do
  run "$BIN/stackshot" --mute --no-steam --no-mods --adapter low-power --shot "$TMP/lp_$q.png" --stress 50000 --particles $PART --quality $q --size $SHOTSZ --ticks 600 --shot-frames 24
done

section "GPU FRAME COST, plain 2-player scene, headless ($SHOTSZ)"
run "$BIN/stackshot" --mute --no-steam --no-mods --shot "$TMP/duel.png" --quality high --size $SHOTSZ --ticks 600 --shot-frames 24

section "ROLLBACK SOAK (per-peer update ms; budget 8.33 ms)"
run "$EXBIN/soak" 10000 60 0.05 $SOAKS 2
run "$EXBIN/soak" 50000 60 0.05 $SOAKS 2
[ "$QUICK" = 1 ] || run "$EXBIN/soak" 20000 60 0.05 $SOAKS 2 16

section "DONE"
echo "Report written to: $OUT"
