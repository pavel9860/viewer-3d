#!/bin/sh
# Native vs WASM decode parity: scene hash and warning count of every corpus file under 1 MB must match.
# usage: wasm/parity.sh [SAMPLES_DIR]   (needs build/cadcli, build-wasm/cadcore.js and node)
# Errors compare by "both failed", not by message text.
# Known exceptions: wasm/parity.known (paths whose hash differs by 1 ulp because glibc and Emscripten's musl
# round sin/cos differently for some angles).
set -e
cd "$(dirname "$0")/.."
dir=${1:-../samples}
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
find "$dir" -type f -size -1024k -size +0 \( -iname '*.stl' -o -iname '*.obj' -o -iname '*.ply' -o -iname '*.off' -o -iname '*.glb' -o -iname '*.gltf' -o -iname '*.3mf' -o -iname '*.dxf' -o -iname '*.3dxml' -o -iname '*.catpart' -o -iname '*.catproduct' \) | sort > "$tmp/files"
norm() { awk -F'\t' '$1=="error"{print "error\t-\t"$3; next}{print}' | sort; }
xargs -a "$tmp/files" -d '\n' build/cadcli scenehash --threads 1 2>/dev/null | norm > "$tmp/native" || true
xargs -a "$tmp/files" -d '\n' node wasm/check.mjs build-wasm 2>/dev/null | norm > "$tmp/wasm" || true
diff "$tmp/native" "$tmp/wasm" | grep '^<' | cut -f3 | sort > "$tmp/diff" || true
sort wasm/parity.known 2>/dev/null | grep -v '^#' > "$tmp/known" || true
unexpected=$(comm -23 "$tmp/diff" "$tmp/known")
echo "files $(wc -l < "$tmp/files"), differing $(wc -l < "$tmp/diff"), known $(comm -12 "$tmp/diff" "$tmp/known" | wc -l)"
[ -z "$unexpected" ] || { echo "UNEXPECTED:"; echo "$unexpected"; exit 1; }
