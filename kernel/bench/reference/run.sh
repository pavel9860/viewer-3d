#!/usr/bin/env bash
# Usage: run.sh OUT.tsv [STEP_LIST.tsv]      (env: BASELINES = dir holding py/ and truck-target/; default <repo>/samples/baselines)
# Runs OCCT, Manifold and Truck on the suite in kernel/bench/CASES.md and appends TSV rows to OUT.tsv.
set -euo pipefail
out=${1:?output tsv}; steps=${2:-}
here=$(cd "$(dirname "$0")" && pwd)
BASELINES=${BASELINES:-$(git -C "$here" rev-parse --show-toplevel)/samples/baselines}
ulimit -v 8388608                                  # 8 GB per process
py=$BASELINES/py/bin/python
stepargs=(); [ -n "$steps" ] && stepargs=(--steps "$steps")
rm -f "$out"
export PYTHONPATH=$here
export TRUCK_BIN=$BASELINES/truck-target/release/truck-bench
CARGO_TARGET_DIR=$BASELINES/truck-target cargo build --release -j2 --manifest-path "$here/truck/Cargo.toml" >&2
for k in occt manifold truck; do
  "$py" "$here/$k.py" --out "$out" "${stepargs[@]}" 2>&1 | sed "s/^/[$k] /" >&2
done
