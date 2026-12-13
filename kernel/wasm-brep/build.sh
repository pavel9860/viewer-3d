#!/bin/sh
# Build kbrep (STEP import and meshing in the page) -> ../web/kbrep.wasm. Shared imported memory and real atomics (nightly
# -Zbuild-std), as kernel/wasm/build.sh; helper threads are host workers (see par.rs, host.mjs).
set -e
cd "$(dirname "$0")"
RUSTFLAGS="-C target-feature=+atomics,+bulk-memory,+mutable-globals,+simd128 -C link-arg=--shared-memory -C link-arg=--import-memory -C link-arg=--max-memory=4294967296 -C link-arg=--export=__stack_pointer -C link-arg=--export=__wasm_init_tls -C link-arg=--export=__tls_size -C link-arg=--export=__tls_align" \
  cargo +nightly build -j2 --release --target wasm32-unknown-unknown -Zbuild-std=std,panic_abort
cp target/wasm32-unknown-unknown/release/kbrep.wasm ../web/kbrep.wasm
