#!/bin/sh
# The speed target table: every format's decode time over the baseline files against the recorded baseline
# (tests/fixtures/bench_baseline.tsv: commit 774acb4 timed by tools/bench_old_new.py; keyed by file content,
# scaled by the calibration line), goal 10x.
#
#   speed_target.sh CADCLI SAMPLES_DIR [SPEEDUP]
#
# Always prints the table; the exit status is 0 (a tracked target, not a gate) unless SPEED_STRICT=1.
# Exit 77 (skipped) when the samples are missing.
cadcli=$1
samples=$2
speedup=${3:-10}
baseline="$(dirname "$0")/../fixtures/bench_baseline.tsv"
if [ ! -d "$samples" ]; then
    echo "speed target skipped: no samples at $samples"
    exit 77
fi
"$cadcli" benchsuite "$samples" --check "$baseline" --speedup "$speedup"
status=$?
[ "${SPEED_STRICT:-0}" = 1 ] && exit $status
exit 0
