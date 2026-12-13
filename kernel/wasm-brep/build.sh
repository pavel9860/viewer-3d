#!/bin/sh
# Build kbrep (STEP import and friends in the page) -> ../web/kbrep.wasm. Sequential for now (par::map runs inline on wasm32).
set -e
cd "$(dirname "$0")"
RUSTFLAGS="-C target-feature=+simd128,+bulk-memory,+mutable-globals" cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/kbrep.wasm ../web/kbrep.wasm
