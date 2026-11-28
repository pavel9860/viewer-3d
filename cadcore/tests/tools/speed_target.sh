#!/bin/sh
# The speed target table: every format's decode time over the baseline files against the recorded baseline
# (samples/local/bench_baseline.tsv, per machine, untracked; keyed by file content), goal 10x.
#
#   speed_target.sh CADCLI SAMPLES_DIR [SPEEDUP]
#
# Always prints the table; the exit status is 0 (a tracked target, not a gate) unless SPEED_STRICT=1.
# Exit 77 (skipped) when the baseline is missing.
cadcli=$1
samples=$2
speedup=${3:-10}
baseline="$samples/local/bench_baseline.tsv"
if [ ! -f "$baseline" ]; then
    echo "speed target skipped: no baseline at samples/local/bench_baseline.tsv"
    exit 77
fi
cd "$(dirname "$samples")" || exit 2
"$cadcli" benchsuite "$(basename "$samples")" --check "$baseline" --speedup "$speedup"
status=$?
[ "${SPEED_STRICT:-0}" = 1 ] && exit $status
exit 0
