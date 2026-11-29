#!/bin/sh
# Line coverage of src/ with gcov: builds the instrumented variant, runs the cases, prints the report.
#
#   tests/tools/coverage.sh BUILD_DIR [LABEL] [report options...]
#
# The instrumented build is slow (-O0): minutes.
# LABEL: a harness label (unit, grammar, fuzz, corpus) or "all" (default). Report options are those
# of coverage_report.py (--functions, --lines MODULE, --json FILE). Needs -j2 at most.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cadcore=$(cd "$here/../.." && pwd)
build=$1
label=${2:-all}
[ $# -ge 2 ] && shift 2 || shift 1
cmake -S "$cadcore" -B "$build" -G Ninja -DCMAKE_BUILD_TYPE=Debug -DCADCORE_COVERAGE=ON ${CADCORE_SAMPLES_DIR:+-DCADCORE_SAMPLES_DIR=$CADCORE_SAMPLES_DIR} >/dev/null
ninja -C "$build" -j2 cadcore_tests >/dev/null
find "$build" -name '*.gcda' -delete
[ "$label" = all ] && sel="" || sel="--label $label"
# COVERAGE_TEST_ARGS: extra cadcore_tests arguments, e.g. "--exclude writer" (words only, no spaces inside)
"$build/tests/cadcore_tests" --timeout 3600 $sel ${COVERAGE_TEST_ARGS:-} >/dev/null 2>&1 || true
python3 -I "$here/coverage_report.py" "$build" "$cadcore/src" "$@"
