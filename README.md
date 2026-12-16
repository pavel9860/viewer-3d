# viewer-3d

A next-generation CAD viewer and kernel for the browser: native CAD file decoding, an exact B-rep geometry kernel, and WebAssembly builds that run in parallel in the browser.

```
cadcore/   C++ format decoders (CATIA V5 CATPart/CATProduct/CGR, 3DXML, STEP, glTF/Draco, DXF, ...) and the cadcli tool
kernel/    Rust B-rep kernel: exact geometry, topology, STEP import, validation, surface intersection, booleans; WASM build
cadcore/research/catv5_py/  Python reference decoder for CATIA V5 tessellation (grammar research, superseded by cadcore)
FORMAT_COVERAGE.md   which formats and features are covered
```

Each folder has its own README with build and test commands. Sample CAD files are not part of the repository.

## Private names

The repository is public. Names of private parts and projects live only in the git-ignored `.private-names`. Git hooks
refuse commits and pushes that contain one. Turn them on in a new clone with `python3 -I tools/private_guard.py install`
(`update DIR...` fills the list; tests: `python3 -I tools/test_private_guard.py`).

## Identity tests (native vs WASM)

Synthetic inputs only, no samples needed; CI runs them in the jobs `wasm` and `cadcore-wasm`. The native side writes its inputs
and hashes, a node script runs the WASM module on them and compares.

- Decode and display file (cadcore): `sh cadcore/tools/identity_vectors.sh cadcore/build/cadcli OUT` (generated parts of every
  format variant, scene hash on 1 and 4 threads, display file), then `node cadcore/wasm/identity.mjs cadcore/build-wasm/cadcore.js OUT`.
- B-rep body, mesh, display file and CGM mesh (kbrep) and raster frames (k.wasm):
  `cd kernel && IDENTITY_OUT=OUT cargo test --release -p cli --test identity` (also checks 1 vs 4 workers and 1 vs 4 chunks), then
  `node kernel/wasm-brep/identity.mjs KBREP.wasm OUT` and `node kernel/wasm/identity.mjs K.wasm OUT`.

The same checks over the sample corpus stay local (`cadcli scenehash`, `kernel/wasm-brep/check.mjs`) and skip without samples.

## WASM size budgets

`tools/wasm_budgets.tsv` holds the recorded size and the budget (recorded + 10 %) of `k.wasm`, `kbrep.wasm` and `cadcore.wasm`;
CI runs `python3 -I tools/check_wasm_size.py NAME=FILE...` after the WASM builds and fails when a module is larger. To raise a
budget on purpose: build, run `python3 -I tools/check_wasm_size.py --table NAME=FILE...` for the new row, edit the row in the same
commit as the change that needs the room, and give the reason in the commit message. Toolchain updates (nightly, emsdk) move
the sizes too: re-record then, not the budget alone.
