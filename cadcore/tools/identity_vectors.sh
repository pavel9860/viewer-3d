#!/bin/sh
# sh identity_vectors.sh CADCLI OUT_DIR: the native side of the decode identity check (needs no sample files).
# Writes the generated test parts (cadcli gen --small: every format variant of the canonical models) to OUT_DIR/parts, decodes each
# on 1 and on 4 threads (the hashes must agree), and writes OUT_DIR/native.tsv ("path<TAB>scene hash<TAB>warnings", paths relative
# to OUT_DIR/parts) and the display file of each part next to it (OUT_DIR/parts/PATH.kin2). `node cadcore/wasm/identity.mjs
# cadcore.js OUT_DIR` then decodes the same files in WASM and compares (CI: job cadcore-wasm).
set -e
cli=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
out=$2
rm -rf "$out"
mkdir -p "$out"
cd "$out"
"$cli" gen parts --small > /dev/null
# the main files: a glTF's buffer (.bin) and an OBJ's materials (.mtl) are read through their main file
files=$(cd parts && find . -type f ! -name '*.bin' ! -name '*.mtl' ! -name '*.kin2' | sed 's|^\./||' | sort)
for t in 1 4; do
  (cd parts && for f in $files; do "$cli" scenehash --threads $t "$f" || true; done) > "threads$t.tsv"
done
if ! cmp -s threads1.tsv threads4.tsv; then
  echo "FAIL: scene hashes differ between 1 and 4 threads" >&2
  diff threads1.tsv threads4.tsv >&2 || true
  exit 1
fi
if grep -q '^error' threads1.tsv; then echo "FAIL: a generated part does not decode" >&2; grep '^error' threads1.tsv >&2; exit 1; fi
# hash, warnings, path
awk -F'\t' '{print $3 "\t" $1 "\t" $2}' threads1.tsv > native.tsv
(cd parts && for f in $files; do "$cli" viewmesh "$f" "$f.kin2" > /dev/null; done)
echo "$(wc -l < native.tsv) parts: scene hashes equal on 1 and 4 threads"
