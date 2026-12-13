#!/usr/bin/env bash
# Measure startup time, idle memory and idle CPU of the release binary.
# Needs an X display (falls back to a warning) and xwininfo.
set -uo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN="$ROOT/target/release/ultra-player"
WORK=$(mktemp -d /tmp/ultra-player-measure.XXXXXX)
export HOME="$WORK/home"
export XDG_CONFIG_HOME="$HOME/.config"
export XDG_DATA_HOME="$HOME/.local/share"
export XDG_CACHE_HOME="$HOME/.cache"
mkdir -p "$HOME"

cleanup() {
    if [ -n "${PID:-}" ] && kill -0 "$PID" 2>/dev/null; then
        kill "$PID" 2>/dev/null
        wait "$PID" 2>/dev/null
    fi
    rm -rf "$WORK"
}
trap cleanup EXIT

if [ ! -x "$BIN" ]; then
    echo "Build the release binary first: cargo build --release" >&2
    exit 1
fi

NOW_MS() { date +%s%3N; }

START=$(NOW_MS)
"$BIN" >"$WORK/app.log" 2>&1 &
PID=$!

if ! kill -0 "$PID" 2>/dev/null; then
    echo "The application exited at once:" >&2
    cat "$WORK/app.log" >&2
    exit 1
fi

FOUND=0
for _ in $(seq 1 500); do
    if xwininfo -root -tree 2>/dev/null | grep -q "Ultra Player"; then
        FOUND=1
        break
    fi
    sleep 0.01
done
END=$(NOW_MS)

if [ "$FOUND" = "1" ]; then
    echo "window_ready_ms=$((END - START))"
else
    echo "window_ready_ms=unknown (no matching window found on DISPLAY=${DISPLAY:-none})"
fi

printf 'binary_bytes=%s\n' "$(stat -c %s "$BIN")"

sleep 6
if ! kill -0 "$PID" 2>/dev/null; then
    echo "The application exited during the measurement:" >&2
    cat "$WORK/app.log" >&2
    exit 1
fi

RSS_KB=$(awk '/VmRSS/ {print $2}' "/proc/$PID/status")
THREADS=$(awk '/Threads/ {print $2}' "/proc/$PID/status")
FDS=$(ls "/proc/$PID/fd" 2>/dev/null | wc -l)
echo "idle_rss_kb=$RSS_KB"
echo "threads=$THREADS"
echo "open_fds=$FDS"

CPU_A=$(awk '{print $14 + $15}' "/proc/$PID/stat")
sleep 5
CPU_B=$(awk '{print $14 + $15}' "/proc/$PID/stat")
TICKS=$((CPU_B - CPU_A))
HZ=$(getconf CLK_TCK)
echo "idle_cpu_ticks_5s=$TICKS"
echo "idle_cpu_percent=$(awk -v t="$TICKS" -v hz="$HZ" 'BEGIN {printf "%.2f", t * 100 / (hz * 5)}')"

if [ -s "$WORK/app.log" ]; then
    echo "--- application output ---"
    cat "$WORK/app.log"
fi
