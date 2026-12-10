# Test samples by format and version

Date: 2026-12-10. Regenerate with `SAMPLE_DOCS_DIR=<private folder> python3 -I cadcore/tools/sample_table.py --markdown SAMPLES.md`.

Format and version are read from the bytes of each file (signature and header), never from the extension. Cells are `unique / total`: files counted by content hash, and in total. Decoder status is from `FORMAT_COVERAGE.md` (decoders in `cadcore/`, STEP import in `kernel/`).

| Family | Format | Version / variant | Files (samples/) | Files (user DOCS) | Decoder status |
|---|---|---|---|---|---|
| CATIA | CATIA V5 CATPart | V5R4 (CXR4 tag) | 2 / 3 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R5 (CXR5 tag) | 18 / 19 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R6 (CXR6 tag) | 9 / 11 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R7 (CXR7 tag) | 9 / 9 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R8 | 5 / 5 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R9 | 13 / 13 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R10 | 28 / 28 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R11 | 17 / 18 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R12 | 8 / 10 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R13 | 43 / 46 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R14 | 12 / 15 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R15 | 36 / 43 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R16 | 16 / 17 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R17 | 26 / 26 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R18 | 25 / 25 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R19 | 31 / 31 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R20 | 45 / 47 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R21 | 225 / 232 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R23 | 14 / 22 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R24 | 17 / 21 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R25 | 49 / 49 | 1 / 1 | Partial |
| CATIA | CATIA V5 CATPart | V5R26 | 112 / 114 | 196 / 196 | Partial |
| CATIA | CATIA V5 CATPart | V5R27 | 1 / 1 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R28 | 5 / 5 | 76 / 76 | Partial |
| CATIA | CATIA V5 CATPart | V5R29 | 14 / 15 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R30 | 1 / 1 | 129 / 129 | Partial |
| CATIA | CATIA V5 CATPart | V5R31 | 5 / 5 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R32 | 3 / 3 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R33 | 5 / 5 | 5 / 5 | Partial |
| CATIA | CATIA V5 CATPart | V5-6R2014 | 0 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5-6R2018 | 0 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5-6R2021 | 0 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5-6R2022 | 1 / 1 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5-6R2024 | 0 | 0 | Partial |
| CATIA | CATIA V5 CATPart | release not readable (store V5_CFV2) | 8 / 9 | 0 | Partial |
| CATIA | CATIA V5 CATProduct | V5R9 | 12 / 18 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R10 | 8 / 8 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R11 | 4 / 7 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R12 | 8 / 8 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R13 | 18 / 20 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R14 | 19 / 21 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R15 | 21 / 24 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R16 | 9 / 9 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R17 | 15 / 15 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R18 | 21 / 28 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R19 | 21 / 21 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R20 | 12 / 13 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R21 | 83 / 87 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R23 | 3 / 6 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R24 | 19 / 20 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R25 | 14 / 14 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R26 | 39 / 40 | 28 / 28 | Done |
| CATIA | CATIA V5 CATProduct | V5R28 | 0 | 10 / 10 | Done |
| CATIA | CATIA V5 CATProduct | V5R29 | 1 / 1 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R30 | 1 / 1 | 2 / 2 | Done |
| CATIA | CATIA V5 CATProduct | V5R31 | 1 / 1 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R32 | 1 / 1 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R33 | 0 | 10 / 10 | Done |
| CATIA | CATIA V5 CATProduct | V5-6R2014 | 0 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5-6R2021 | 0 | 0 | Done |
| CATIA | CATIA V5 CATProduct | release not readable (store V5_CFV2) | 15 / 16 | 0 | Done |
| CATIA | CATIA V5 CATDrawing | V5R6 (CXR6 tag) | 2 / 2 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R14 | 2 / 2 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R15 | 3 / 3 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R16 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R18 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R19 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R20 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R21 | 3 / 3 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R25 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R26 | 4 / 4 | 9 / 9 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R28 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R32 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5-6R2014 | 0 | 0 | Not started |
| CATIA | CATIA V5 CATProcess | V5R4 (CXR4 tag) | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATProcess | V5R6 (CXR6 tag) | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATProcess | V5R7 (CXR7 tag) | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATProcess | V5R8 | 3 / 3 | 0 | Not started |
| CATIA | CATIA V5 CATProcess | V5R9 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATProcess | V5R11 | 7 / 7 | 0 | Not started |
| CATIA | CATIA V5 CATProcess | V5R12 | 2 / 2 | 0 | Not started |
| CATIA | CATIA V5 CATProcess | V5R13 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATProcess | V5R15 | 3 / 3 | 0 | Not started |
| CATIA | CATIA V5 CATProcess | V5R21 | 0 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R7 (CXR7 tag) | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R10 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R11 | 2 / 2 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R12 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R14 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R16 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R17 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R24 | 6 / 6 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R25 | 8 / 8 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R26 | 2 / 2 | 1 / 1 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | release not readable (store V5_CFV2) | 2 / 2 | 0 | Not started |
| CATIA | CATIA V5 CGR | V5R21 | 0 | 0 | Done |
| CATIA | CATIA V5 CGR | V5-6R2014 | 0 | 0 | Done |
| CATIA | CATIA V5 CGR | release not stored (store V5_CFV2) | 24 / 24 | 0 | Done |
| CATIA | CATIA 3DXML | V6/3DEXPERIENCE native (.3dxml, PLM) | 0 | 0 | Done |
| CATIA | CATIA 3DXML | plain XML schema 4.2 | 1 / 1 | 0 | Done |
| CATIA | CATIA 3DXML | plain XML schema 4.3 | 3 / 3 | 0 | Done |
| CATIA | CATIA 3DXML | schema 4.0 (V5 exporter) | 0 | 0 | Done |
| CATIA | CATIA 3DXML | schema 4.2 (SOLIDWORKS exporter) | 4 / 4 | 0 | Done |
| CATIA | CATIA 3DXML | schema 4.3 (3DEXPERIENCE exporter) | 0 | 0 | Done |
| CATIA | CATIA 3DXML | schema 4.3 (V5 exporter) | 2 / 3 | 0 | Done |
| CATIA | CATIA 3DXML | schema 4.3 (other generator) | 1 / 1 | 0 | Done |
| CATIA | CATIA V4 model/exp | V4 .exp | 0 | 0 | Not started |
| CATIA | CATIA V4 model/exp | V4 .model | 0 | 0 | Not started |
| Neutral B-rep | STEP (ISO 10303-21) | AP203 ed1 | 23 / 23 | 3 / 3 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP203 ed2 | 9 / 9 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP203/214/242 gzip (.stpz) | 0 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP209 ed1 | 0 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP209 ed2 | 0 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP209 ed? | 2 / 2 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP214 ed1 | 36 / 36 | 4 / 4 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP214 ed1 CC2 | 11 / 11 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP214 ed3 | 18 / 18 | 3 / 3 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP214 oid-ed0 | 2 / 2 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP238 ed1 | 0 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP242 ed1 | 7 / 7 | 4 / 4 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP242 ed2 | 4 / 4 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP242 ed? | 1 / 1 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | other schema: EXAMPLE_SCHEMA | 1 / 1 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | other schema: LAZY_TEST_SCHEMA | 1 / 1 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | other schema: SELECT_SEGFAULT_2 | 1 / 1 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | other schema: SELECT_SEGFAULT_210E3 | 1 / 1 | 0 | Done (kernel/) |
| Neutral B-rep | IGES | IGES 2.0 (flag 3) | 1 / 1 | 0 | Not started |
| Neutral B-rep | IGES | IGES 3.0 (flag 4) | 3 / 3 | 0 | Not started |
| Neutral B-rep | IGES | IGES 4.0 (flag 6) | 4 / 4 | 0 | Not started |
| Neutral B-rep | IGES | IGES 5.0 (flag 8) | 3 / 3 | 0 | Not started |
| Neutral B-rep | IGES | IGES 5.1 (flag 9) | 10 / 10 | 0 | Not started |
| Neutral B-rep | IGES | IGES 5.2 (flag 10) | 19 / 19 | 1 / 1 | Not started |
| Neutral B-rep | IGES | IGES 5.3 (flag 11) | 111 / 111 | 0 | Not started |
| Neutral B-rep | IGES | no global section in head | 1 / 1 | 0 | Not started |
| Neutral B-rep | IGES | version flag unreadable | 3 / 3 | 0 | Not started |
| Neutral B-rep | Parasolid | x_b binary (any version) | 0 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v9 | 4 / 4 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v10 | 2 / 2 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v11 | 4 / 4 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v12 | 4 / 4 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v19 | 2 / 2 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v24 | 1 / 1 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v26 | 2 / 2 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v27 | 3 / 3 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v28 | 6 / 6 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v29 | 6 / 6 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v30 | 3 / 3 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v31 | 3 / 3 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v32 | 1 / 1 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v33 | 5 / 5 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v35 | 4 / 4 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v36 | 7 / 7 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v37 | 1 / 1 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v38 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAB binary, version 700 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAB binary, version 20800 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAB binary, version 21800 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 104 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 105 | 3 / 3 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 106 | 2 / 2 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 400 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 500 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 600 | 5 / 5 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 700 | 5 / 5 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 1600 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 2000 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 2200 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 2400 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 2500 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 2600 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 2800 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 3100 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 3300 | 1 / 1 | 0 | Not started |
| Neutral B-rep | OCCT BREP | Topology V1 | 7 / 7 | 0 | Not started |
| Neutral B-rep | OCCT BREP | Topology V2 | 0 | 0 | Not started |
| Neutral B-rep | OCCT BREP | Topology V3 | 1 / 1 | 0 | Not started |
| Neutral B-rep | JT | JT 8.x | 2 / 2 | 0 | Not started |
| Neutral B-rep | JT | JT 9.5 | 0 | 0 | Not started |
| Neutral B-rep | JT | JT 9.x | 0 | 0 | Not started |
| Neutral B-rep | JT | JT 10.x | 1 / 1 | 0 | Not started |
| Neutral B-rep | 3DM (Rhino) | archive 1 (Rhino <5) | 2 / 2 | 0 | Not started |
| Neutral B-rep | 3DM (Rhino) | archive 2 (Rhino <5) | 2 / 2 | 0 | Not started |
| Neutral B-rep | 3DM (Rhino) | archive 3 (Rhino <5) | 2 / 2 | 0 | Not started |
| Neutral B-rep | 3DM (Rhino) | archive 4 (Rhino <5) | 2 / 2 | 0 | Not started |
| Neutral B-rep | 3DM (Rhino) | archive 50 (Rhino 5) | 7 / 7 | 0 | Not started |
| Neutral B-rep | 3DM (Rhino) | archive 60 (Rhino 6) | 8 / 8 | 0 | Not started |
| Neutral B-rep | 3DM (Rhino) | archive 70 (Rhino 7) | 5 / 5 | 0 | Not started |
| Neutral B-rep | 3DM (Rhino) | archive 80 (Rhino 8) | 4 / 4 | 0 | Not started |
| Neutral B-rep | 3DM (Rhino) | archive 90 (Rhino 9) | 3 / 3 | 0 | Not started |
| Neutral B-rep | Autodesk ShapeManager | SAB binary, v22300 | 1 / 1 | 0 | Not started |
| Neutral B-rep | STEP-XML (ISO 10303-28) | STEP-XML (Uos) | 3 / 3 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 0.14 | 2 / 2 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 0.15 | 1 / 1 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 0.16 | 1 / 1 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 0.17 | 5 / 5 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 0.18 | 7 / 7 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 0.19 | 2 / 2 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 0.21 | 2 / 2 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 1.0 | 7 / 7 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 1.1 | 24 / 24 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 1.2 | 1 / 1 | 0 | Not started |
| Native CAD | SolidWorks | 2015+ container, SW2015 | 2 / 2 | 0 | Not started |
| Native CAD | SolidWorks | 2015+ container, SW2016 | 2 / 2 | 0 | Not started |
| Native CAD | SolidWorks | 2015+ container, SW2017 | 4 / 4 | 0 | Not started |
| Native CAD | SolidWorks | 2015+ container, SW2018 | 5 / 5 | 0 | Not started |
| Native CAD | SolidWorks | 2015+ container, SW2019 | 4 / 4 | 0 | Not started |
| Native CAD | SolidWorks | 2015+ container, SW2020 | 4 / 4 | 0 | Not started |
| Native CAD | SolidWorks | 2015+ container, SW2021 | 4 / 4 | 0 | Not started |
| Native CAD | SolidWorks | 2015+ container, SW2022 | 5 / 5 | 0 | Not started |
| Native CAD | SolidWorks | 2015+ container, SW2023 | 5 / 5 | 0 | Not started |
| Native CAD | SolidWorks | 2015+ container, SW2024 | 5 / 5 | 0 | Not started |
| Native CAD | SolidWorks | 2015+ container, SW2025 | 3 / 3 | 0 | Not started |
| Native CAD | SolidWorks | 2015+ container, SW2026 | 6 / 6 | 0 | Not started |
| Native CAD | SolidWorks | OLE container, SW2017 | 1 / 1 | 0 | Not started |
| Native CAD | SolidWorks | pre-2015 (OLE), SW2010 | 1 / 1 | 0 | Not started |
| Native CAD | SolidWorks | pre-2015 (OLE), SW2012 | 2 / 2 | 0 | Not started |
| Native CAD | SolidWorks | pre-2015 (OLE), SW2013 | 2 / 2 | 0 | Not started |
| Native CAD | SolidWorks | pre-2015 (OLE), SW2014 | 13 / 13 | 0 | Not started |
| Native CAD | Siemens NX PRT | NX (SPLMSSTR container v6) | 2 / 2 | 0 | Not started |
| Native CAD | Siemens NX PRT | NX/UG (OLE, UG_PART) | 4 / 4 | 0 | Not started |
| Native CAD | PTC Creo/Pro-E | #UGC:2 PART, format code 3300 | 2 / 2 | 0 | Not started |
| Native CAD | PTC Creo/Pro-E | #UGC:2 PART, format code 3400 | 1 / 1 | 0 | Not started |
| Native CAD | PTC Creo/Pro-E | #UGC:2 PART, format code 3500 | 2 / 2 | 0 | Not started |
| Native CAD | PTC Creo/Pro-E | #UGC:2 PART, format code 4100 | 2 / 2 | 0 | Not started |
| Native CAD | Autodesk Inventor | RSe stamp 0x401a | 80 / 80 | 0 | Not started |
| Native CAD | Autodesk Inventor | RSe stamp 0x401b | 87 / 87 | 0 | Not started |
| Native CAD | Autodesk Inventor | RSe stamp 0x401c | 22 / 22 | 0 | Not started |
| Native CAD | Autodesk Inventor | RSe stamp 0x401d | 19 / 19 | 0 | Not started |
| Native CAD | Autodesk Inventor | RSe stamp 0x401e | 74 / 74 | 0 | Not started |
| Native CAD | Autodesk Inventor | RSe stamp 0x4012 | 10 / 10 | 0 | Not started |
| Native CAD | Autodesk Inventor | RSe stamp 0x4015 | 6 / 6 | 0 | Not started |
| Native CAD | Autodesk Inventor | RSe stamp 0x4016 | 2 / 2 | 0 | Not started |
| Native CAD | Autodesk Inventor | RSe stamp 0x4017 | 44 / 44 | 0 | Not started |
| Native CAD | Autodesk Inventor | RSe stamp 0x4018 | 2 / 2 | 0 | Not started |
| Native CAD | Autodesk Inventor | RSe stamp 0x4019 | 72 / 72 | 0 | Not started |
| Native CAD | Solid Edge | Solid Edge V104 | 1 / 1 | 0 | Not started |
| Native CAD | Solid Edge | Solid Edge V104 (ST4) | 0 | 0 | Not started |
| Native CAD | Solid Edge | Solid Edge V220 (2020) | 0 | 0 | Not started |
| Native CAD | Fusion 360 | F3D (zip) | 61 / 61 | 0 | Not started |
| Native CAD | Fusion 360 | F3Z (zip of f3d) | 10 / 10 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2012 (v12) | 0 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2013 (v13) | 1 / 1 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2014 (v14) | 2 / 2 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2015 (v15) | 4 / 4 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2016 (v16) | 2 / 2 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2017 (v17) | 5 / 5 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2018 (v18) | 1 / 1 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2019 (v19) | 2 / 2 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2020 (v20) | 3 / 3 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2021 (v21) | 3 / 3 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2022 (v22) | 2 / 2 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2023 (v23) | 1 / 1 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2024 (v24) | 1 / 1 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2025 (v25) | 4 / 4 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2026 (v26) | 2 / 2 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp v3 | 1 / 1 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp v4 | 1 / 1 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp v5 | 1 / 1 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp v6 | 2 / 2 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp v7 | 2 / 2 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp v8 | 2 / 2 | 0 | Not started |
| Native CAD | eDrawings | HSF V19.10, zip | 7 / 7 | 0 | Not started |
| Native CAD | Creo View | PVZ zip (ol/pvi/pvs) | 2 / 2 | 0 | Not started |
| Native CAD | BRL-CAD | db v4 | 1 / 1 | 0 | Not started |
| Native CAD | BRL-CAD | db v5 | 7 / 7 | 0 | Not started |
| Native CAD | OpenSCAD | OpenSCAD source | 9 / 9 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1.40 (R1.4) | 1 / 1 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC2.10 (R2.10) | 1 / 1 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1003 (R2.6) | 1 / 1 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1004 (unknown) | 1 / 1 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1006 (R10) | 1 / 1 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1009 (R11/R12) | 2 / 2 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1012 (R13) | 2 / 2 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1014 (R14) | 3 / 3 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1015 (2000) | 2 / 2 | 1 / 1 | Not started |
| 2D CAD | AutoCAD DWG | AC1018 (2004) | 4 / 4 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1021 (2007) | 4 / 4 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1024 (2010) | 4 / 4 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1027 (2013) | 4 / 4 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1032 (2018) | 3 / 3 | 0 | Not started |
| 2D CAD | AutoCAD DXF | AC2.10 ASCII | 2 / 2 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1003 (R2.6) ASCII | 3 / 3 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1004 ASCII | 1 / 1 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1006 (R10) ASCII | 4 / 4 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1009 (R11/R12) ASCII | 12 / 13 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1009 (R11/R12) binary | 1 / 1 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1012 (R13) ASCII | 4 / 4 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1012 (R13) binary | 1 / 1 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1014 (R14) ASCII | 4 / 4 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1014 (R14) binary | 1 / 1 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1015 (2000) ASCII | 23 / 23 | 16 / 16 | Partial |
| 2D CAD | AutoCAD DXF | AC1015 (2000) binary | 2 / 2 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1018 (2004) ASCII | 8 / 8 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1021 (2007) ASCII | 25 / 26 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1024 (2010) ASCII | 6 / 6 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1027 (2013) ASCII | 40 / 40 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1032 (2018) ASCII | 62 / 67 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1032 (2018) binary | 1 / 1 | 0 | Partial |
| 2D CAD | AutoCAD DXF | binary | 0 | 0 | Partial |
| 2D CAD | AutoCAD DXF | no $ACADVER ASCII | 7 / 7 | 0 | Partial |
| 2D CAD | MicroStation DGN | V7 2D | 2 / 2 | 0 | Not started |
| 2D CAD | MicroStation DGN | V7 3D | 1 / 1 | 0 | Not started |
| 2D CAD | MicroStation DGN | V8 (OLE2) | 1 / 1 | 0 | Not started |
| 2D CAD | DWF/DWFx | DWF V00.34 ASCII | 1 / 1 | 0 | Not started |
| 2D CAD | DWF/DWFx | DWF V06.00 (zip with prefix) | 2 / 2 | 0 | Not started |
| 2D CAD | DWF/DWFx | DWF zip without prefix, manifest 1.0 | 1 / 1 | 0 | Not started |
| 2D CAD | DWF/DWFx | DWFx (XPS package) | 4 / 4 | 0 | Not started |
| 2D CAD | CGM | binary, version 1 | 6 / 6 | 0 | Not started |
| 2D CAD | CGM | binary, version 3 | 0 | 0 | Not started |
| 2D CAD | CGM | clear text | 1 / 1 | 0 | Not started |
| 2D CAD | HPGL/PLT | HP-GL | 2 / 2 | 0 | Not started |
| 2D CAD | HPGL/PLT | HP-GL/2 | 2 / 2 | 0 | Not started |
| Mesh / scene | STL | ASCII | 22 / 22 | 20 / 20 | Done |
| Mesh / scene | STL | binary | 12 / 12 | 1 / 1 | Done |
| Mesh / scene | OBJ | OBJ | 94 / 97 | 0 | Done |
| Mesh / scene | PLY | ASCII | 23 / 23 | 0 | Done |
| Mesh / scene | PLY | binary big-endian | 2 / 2 | 0 | Done |
| Mesh / scene | PLY | binary little-endian | 15 / 16 | 0 | Done |
| Mesh / scene | OFF | OFF | 13 / 13 | 0 | Done |
| Mesh / scene | OFF | OFF BINARY | 0 | 0 | Done |
| Mesh / scene | glTF | 1.0 .glb | 3 / 3 | 0 | Done (2.0) |
| Mesh / scene | glTF | 1.0 .gltf | 1 / 1 | 0 | Done (2.0) |
| Mesh / scene | glTF | 2.0 .glb | 31 / 36 | 0 | Done (2.0) |
| Mesh / scene | glTF | 2.0 .glb Draco | 3 / 3 | 0 | Done (2.0) |
| Mesh / scene | glTF | 2.0 .gltf | 200 / 218 | 0 | Done (2.0) |
| Mesh / scene | glTF | 2.0 .gltf Draco | 8 / 9 | 0 | Done (2.0) |
| Mesh / scene | glTF | 2.0 .gltf meshopt | 4 / 4 | 0 | Done (2.0) |
| Mesh / scene | Draco | bitstream 1.1 mesh | 3 / 3 | 0 | Done |
| Mesh / scene | Draco | bitstream 1.1 point cloud | 1 / 1 | 0 | Done |
| Mesh / scene | Draco | bitstream 1.2 mesh | 3 / 3 | 0 | Done |
| Mesh / scene | Draco | bitstream 2.0 mesh | 2 / 2 | 0 | Done |
| Mesh / scene | Draco | bitstream 2.1 mesh | 2 / 2 | 0 | Done |
| Mesh / scene | Draco | bitstream 2.2 mesh | 14 / 14 | 0 | Done |
| Mesh / scene | Draco | bitstream 2.2 point cloud | 1 / 1 | 0 | Done |
| Mesh / scene | Draco | bitstream 2.3 point cloud | 5 / 5 | 0 | Done |
| Mesh / scene | 3MF | core 2015/02 | 72 / 72 | 0 | Done (geometry) |
| Mesh / scene | 3MF | core 2015/02 +beamlattice | 0 | 0 | Done (geometry) |
| Mesh / scene | 3MF | core 2015/02 +production | 6 / 7 | 0 | Done (geometry) |
| Mesh / scene | 3MF | core 2015/02 +production +beamlattice +slice | 3 / 3 | 0 | Done (geometry) |
| Mesh / scene | 3MF | core 2015/02 +production +beamlattice +slice +securecontent +volumetric | 1 / 1 | 0 | Done (geometry) |
| Mesh / scene | 3MF | core 2015/02 +slice | 4 / 4 | 0 | Done (geometry) |
| Mesh / scene | 3MF | core ? | 1 / 1 | 0 | Done (geometry) |
| Mesh / scene | AMF | AMF XML | 2 / 2 | 0 | Not started |
| Mesh / scene | AMF | AMF XML (zip) | 1 / 1 | 0 | Not started |
| Mesh / scene | USD | usda 1.0 | 2 / 2 | 0 | Not started |
| Mesh / scene | USD | usdc binary 0.7.0 | 1 / 1 | 0 | Not started |
| Mesh / scene | USD | usdc binary 0.8.0 | 6 / 6 | 0 | Not started |
| Mesh / scene | USD | usdc binary 0.9.0 | 1 / 1 | 0 | Not started |
| Mesh / scene | USD | usdc binary 0.10.0 | 0 | 0 | Not started |
| Mesh / scene | USD | usdz | 4 / 4 | 0 | Not started |
| Mesh / scene | FBX | ASCII 5.8 | 1 / 1 | 0 | Not started |
| Mesh / scene | FBX | ASCII 6.1 | 2 / 2 | 0 | Not started |
| Mesh / scene | FBX | ASCII 7.2 | 2 / 2 | 0 | Not started |
| Mesh / scene | FBX | ASCII 7.3 | 5 / 5 | 0 | Not started |
| Mesh / scene | FBX | ASCII 7.4 | 1 / 1 | 0 | Not started |
| Mesh / scene | FBX | ASCII 7.5 | 3 / 3 | 0 | Not started |
| Mesh / scene | FBX | ASCII 7.7 | 1 / 1 | 0 | Not started |
| Mesh / scene | FBX | binary 3.0 | 1 / 1 | 0 | Not started |
| Mesh / scene | FBX | binary 6.1 | 2 / 2 | 0 | Not started |
| Mesh / scene | FBX | binary 7.2 | 1 / 1 | 0 | Not started |
| Mesh / scene | FBX | binary 7.3 | 6 / 6 | 0 | Not started |
| Mesh / scene | FBX | binary 7.4 | 5 / 5 | 0 | Not started |
| Mesh / scene | FBX | binary 7.5 | 2 / 2 | 0 | Not started |
| Mesh / scene | FBX | binary 7.7 | 2 / 2 | 0 | Not started |
| Mesh / scene | FBX | binary (version field 0x20201c84 invalid) | 1 / 1 | 0 | Not started |
| Mesh / scene | Collada DAE | 1.4.0 | 2 / 2 | 0 | Not started |
| Mesh / scene | Collada DAE | 1.4.1 | 7 / 7 | 0 | Not started |
| Mesh / scene | Collada DAE | 1.5.0 | 2 / 2 | 0 | Not started |
| Mesh / scene | Collada DAE | zae (zip) 1.4.1 | 2 / 2 | 0 | Not started |
| Mesh / scene | VRML | VRML 1.0 | 2 / 2 | 0 | Not started |
| Mesh / scene | VRML | VRML 2.0 (VRML97) | 3 / 3 | 0 | Not started |
| Mesh / scene | X3D | X3D XML 3.0 | 3 / 3 | 0 | Not started |
| Mesh / scene | X3D | X3D XML 3.3 | 1 / 1 | 0 | Not started |
| Mesh / scene | X3D | X3D XML 4.0 | 0 | 0 | Not started |
| Mesh / scene | X3D | X3D binary (Fast Infoset/EXI) | 0 | 0 | Not started |
| Mesh / scene | X3D | X3D classic V3.3 | 1 / 1 | 0 | Not started |
| Mesh / scene | 3DS | 3DS v3 | 3 / 3 | 0 | Not started |
| Mesh / scene | Alembic | HDF5 (legacy) | 0 | 0 | Not started |
| Mesh / scene | Alembic | Ogawa v1 | 4 / 4 | 0 | Not started |
| Mesh / scene | Blender | 2.41 | 1 / 1 | 0 | Not started |
| Mesh / scene | Blender | 2.48 | 1 / 1 | 0 | Not started |
| Mesh / scene | Blender | 2.49 | 1 / 1 | 0 | Not started |
| Mesh / scene | Blender | 2.52 | 1 / 1 | 0 | Not started |
| Mesh / scene | Blender | 2.60 | 1 / 1 | 0 | Not started |
| Mesh / scene | Blender | 2.62 | 1 / 1 | 0 | Not started |
| Mesh / scene | Blender | 2.69 | 1 / 1 | 0 | Not started |
| Mesh / scene | Blender | 2.71 | 1 / 1 | 0 | Not started |
| Mesh / scene | Blender | 2.76 | 1 / 1 | 0 | Not started |
| Mesh / scene | Blender | 2.77 | 1 / 1 | 0 | Not started |
| Mesh / scene | Blender | 2.79 | 1 / 1 | 0 | Not started |
| Mesh / scene | Blender | 2.82 | 1 / 1 | 0 | Not started |
| Mesh / scene | Blender | 2.83 | 0 | 0 | Not started |
| Mesh / scene | Blender | 2.93 | 1 / 1 | 0 | Not started |
| Mesh / scene | Blender | 3.6 | 0 | 0 | Not started |
| Mesh / scene | Blender | 4.2 | 0 | 0 | Not started |
| Mesh / scene | Maya | ASCII 2015 | 1 / 1 | 0 | Not started |
| Mesh / scene | Maya | binary (FOR4) | 0 | 0 | Not started |
| Mesh / scene | 3ds Max | OLE (ClassDirectory3) | 2 / 2 | 0 | Not started |
| Mesh / scene | LightWave | LWO2 | 1 / 1 | 0 | Not started |
| Mesh / scene | LightWave | LWOB | 2 / 2 | 0 | Not started |
| Mesh / scene | LightWave | LWS v2 | 1 / 1 | 0 | Not started |
| Mesh / scene | LightWave | LWS v3 | 1 / 1 | 0 | Not started |
| Mesh / scene | LightWave | LWS v5 | 0 | 0 | Not started |
| Mesh / scene | DirectX .x | xof 0302 bin float32 | 1 / 1 | 0 | Not started |
| Mesh / scene | DirectX .x | xof 0303 bin float32 | 1 / 1 | 0 | Not started |
| Mesh / scene | DirectX .x | xof 0303 bzip float32 | 1 / 1 | 0 | Not started |
| Mesh / scene | DirectX .x | xof 0303 txt float32 | 5 / 5 | 0 | Not started |
| Mesh / scene | IQM | IQM v2 | 1 / 1 | 0 | Not started |
| Mesh / scene | PMX/PMD | PMD 1.0 | 0 | 0 | Not started |
| Mesh / scene | PMX/PMD | PMX 2.0 | 1 / 1 | 0 | Not started |
| Mesh / scene | PMX/PMD | PMX 2.1 | 0 | 0 | Not started |
| Mesh / scene | SMD | SMD v1 animation | 0 | 0 | Not started |
| Mesh / scene | SMD | SMD v1 reference | 2 / 2 | 0 | Not started |
| Mesh / scene | Ogre XML | mesh.xml | 2 / 2 | 0 | Not started |
| Mesh / scene | Ogre XML | skeleton.xml | 0 | 0 | Not started |
| Mesh / scene | MD2 | MD2 v8 | 2 / 2 | 0 | Not started |
| Mesh / scene | MD3 | MD3 v15 | 2 / 2 | 0 | Not started |
| Mesh / scene | MD5 | md5anim v10 | 0 | 0 | Not started |
| Mesh / scene | MD5 | md5mesh v10 | 2 / 2 | 0 | Not started |
| Mesh / scene | MDL | GameStudio MDL3 | 1 / 1 | 0 | Not started |
| Mesh / scene | MDL | GameStudio MDL5 | 2 / 2 | 0 | Not started |
| Mesh / scene | MDL | GameStudio MDL7 | 3 / 3 | 0 | Not started |
| Mesh / scene | MDL | Half-Life (IDST v10) | 1 / 1 | 0 | Not started |
| Mesh / scene | MDL | Quake 1 (IDPO v6) | 3 / 3 | 0 | Not started |
| Mesh / scene | LDraw | LDR/DAT file | 4 / 4 | 0 | Not started |
| Mesh / scene | LDraw | MPD multi-part | 0 | 0 | Not started |
| Mesh / scene | VOX | VOX 150 | 1 / 1 | 0 | Not started |
| Mesh / scene | NRRD | NRRD0004 | 2 / 2 | 0 | Not started |
| Mesh / scene | NRRD | NRRD0005 | 0 | 0 | Not started |
| Mesh / scene | glTF extension | CESIUM_RTC | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | CESIUM_primitive_outline | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | EXT_instance_features | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | EXT_lights_image_based | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | EXT_mesh_features | 4 / 4 | 0 | Not started |
| Mesh / scene | glTF extension | EXT_mesh_gpu_instancing | 2 / 2 | 0 | Not started |
| Mesh / scene | glTF extension | EXT_meshopt_compression | 2 / 2 | 0 | Not started |
| Mesh / scene | glTF extension | EXT_structural_metadata | 5 / 5 | 0 | Not started |
| Mesh / scene | glTF extension | EXT_texture_avif | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | EXT_texture_webp | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | FB_ngon_encoding | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_animation_pointer | 2 / 2 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_binary_glTF (1.0) | 2 / 2 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_draco_mesh_compression | 11 / 12 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_interactivity | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_lights_punctual | 5 / 5 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_anisotropy | 2 / 2 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_clearcoat | 5 / 5 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_common (1.0) | 0 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_diffuse_roughness | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_diffuse_transmission | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_dispersion | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_emissive_strength | 4 / 4 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_ior | 3 / 3 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_iridescence | 2 / 2 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_pbrSpecularGlossiness | 2 / 2 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_retroreflection | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_scatter | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_sheen | 5 / 5 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_specular | 3 / 3 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_transmission | 12 / 12 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_unlit | 7 / 7 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_variants | 5 / 5 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_materials_volume | 10 / 10 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_mesh_quantization | 6 / 6 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_meshopt_compression | 2 / 2 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_node_visibility | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_technique_webgl | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_texture_basisu | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_texture_transform | 15 / 15 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_xmp | 1 / 1 | 0 | Not started |
| Mesh / scene | glTF extension | KHR_xmp_json_ld | 2 / 2 | 0 | Not started |
| BIM | IFC | IFC2X2_FINAL | 2 / 2 | 0 | Not started |
| BIM | IFC | IFC2X3 | 5 / 5 | 0 | Not started |
| BIM | IFC | IFC2X4 | 1 / 1 | 0 | Not started |
| BIM | IFC | IFC2X4_RC2 | 1 / 1 | 0 | Not started |
| BIM | IFC | IFC4 | 5 / 5 | 0 | Not started |
| BIM | IFC | IFC4X3 | 2 / 2 | 0 | Not started |
| BIM | IFC | IFC4X3_ADD2 | 4 / 4 | 0 | Not started |
| BIM | IFC | IFC4X3_RC2 | 1 / 1 | 0 | Not started |
| BIM | IFC | IFC4X3_RC3 | 4 / 4 | 0 | Not started |
| BIM | IFC | IFC4X3_RC4 | 1 / 1 | 0 | Not started |
| BIM | IFC | ifcXML IFC2x2 | 1 / 1 | 0 | Not started |
| BIM | IFC | ifcXML IFC2x3 | 1 / 1 | 0 | Not started |
| BIM | IFC | ifcXML IFC4 | 2 / 2 | 0 | Not started |
| BIM | IFC | ifcZIP | 1 / 1 | 0 | Not started |
| BIM | IFC | ifcZIP IFC2x3 | 0 | 0 | Not started |
| BIM | IFC | ifcZIP IFC4 | 4 / 4 | 0 | Not started |
| BIM | Autodesk Revit | 2014 project | 1 / 1 | 0 | Not started |
| BIM | Autodesk Revit | 2018 project | 1 / 1 | 0 | Not started |
| BIM | Autodesk Revit | 2019 family/template | 2 / 2 | 0 | Not started |
| BIM | Autodesk Revit | 2019 project | 1 / 1 | 0 | Not started |
| BIM | Autodesk Revit | 2020 family/template | 3 / 3 | 0 | Not started |
| BIM | Autodesk Revit | 2020 project | 1 / 1 | 0 | Not started |
| BIM | Autodesk Revit | 2021 project | 1 / 1 | 0 | Not started |
| BIM | Autodesk Revit | 2022 project | 1 / 1 | 0 | Not started |
| BIM | Autodesk Revit | 2023 project | 3 / 3 | 0 | Not started |
| BIM | Autodesk Revit | 2024 family/template | 0 | 0 | Not started |
| BIM | Autodesk Revit | 2024 project | 2 / 2 | 0 | Not started |
| BIM | Autodesk Revit | 2025 project | 1 / 1 | 0 | Not started |
| BIM | Autodesk Revit | 2026 project | 1 / 1 | 0 | Not started |
| BIM | Autodesk Revit | 2027 project | 1 / 1 | 0 | Not started |
| BIM | Navisworks | LcUStream V1.1, lichunk-007 | 1 / 1 | 0 | Not started |
| BIM | Navisworks | LcUStream V1.1, lichunk-008 | 2 / 2 | 0 | Not started |
| BIM | Navisworks | NWC cache (not detected) | 0 | 0 | Not started |
| BIM | Navisworks | NWF federated (not detected) | 0 | 0 | Not started |
| BIM | ArchiCAD | ROF FDB container (release not in header) | 5 / 5 | 0 | Not started |
| BIM | Vectorworks | Vectorworks 2016 (VW21.0.1) | 1 / 1 | 0 | Not started |
| BIM | Vectorworks | Vectorworks 2020 (VW25.0.0) | 0 | 0 | Not started |
| BIM | Vectorworks | Vectorworks 2024 (VW29.0.0) | 0 | 0 | Not started |
| BIM | BCF | BCF 2.0 zip | 10 / 10 | 0 | Not started |
| BIM | BCF | BCF 2.1 zip | 0 | 0 | Not started |
| BIM | BCF | BCF 3.0 zip | 0 | 0 | Not started |
| BIM | gbXML | gbXML 0.37 | 1 / 1 | 0 | Not started |
| BIM | gbXML | gbXML 6.01 | 0 | 0 | Not started |
| BIM | gbXML | gbXML 7.03 | 0 | 0 | Not started |
| Embedded 3D | PDF 3D | PDF with PRC | 2 / 2 | 0 | Not started |
| Embedded 3D | PDF 3D | PDF with U3D | 0 | 0 | Not started |
| Embedded 3D | PDF 3D | U3D file | 4 / 4 | 0 | Not started |
| GIS / city | CityGML | CityGML 1.0 | 0 | 0 | Not started |
| GIS / city | CityGML | CityGML 2.0 | 3 / 3 | 0 | Not started |
| GIS / city | CityGML | CityGML 3.0 | 2 / 2 | 0 | Not started |
| GIS / city | CityJSON | CityJSON 1.0 | 1 / 1 | 0 | Not started |
| GIS / city | CityJSON | CityJSON 1.1 | 2 / 2 | 0 | Not started |
| GIS / city | CityJSON | CityJSON 2.0 | 3 / 3 | 0 | Not started |
| GIS / city | 3D Tiles | b3dm v1 | 4 / 4 | 0 | Not started |
| GIS / city | 3D Tiles | cmpt v1 | 0 | 0 | Not started |
| GIS / city | 3D Tiles | i3dm v1 | 1 / 1 | 0 | Not started |
| GIS / city | 3D Tiles | pnts v1 | 1 / 1 | 0 | Not started |
| GIS / city | I3S SLPK | SLPK I3S 1.6 | 0 | 0 | Not started |
| GIS / city | I3S SLPK | SLPK I3S 1.7 | 0 | 0 | Not started |
| GIS / city | I3S SLPK | SLPK I3S 2.0 | 1 / 1 | 0 | Not started |
| CAE / FEM | Abaqus INP | Abaqus/CAE 6.14-2 | 1 / 1 | 0 | Not started |
| CAE / FEM | Abaqus INP | Abaqus/CAE 2021 | 1 / 1 | 0 | Not started |
| CAE / FEM | Abaqus INP | keyword file, writer not stated | 2 / 2 | 0 | Not started |
| Point cloud | LAS/LAZ | LAS 1.0 | 2 / 2 | 0 | Not started |
| Point cloud | LAS/LAZ | LAS 1.1 | 3 / 3 | 0 | Not started |
| Point cloud | LAS/LAZ | LAS 1.2 | 2 / 2 | 0 | Not started |
| Point cloud | LAS/LAZ | LAS 1.3 | 1 / 1 | 0 | Not started |
| Point cloud | LAS/LAZ | LAS 1.4 | 6 / 6 | 0 | Not started |
| Point cloud | LAS/LAZ | LAZ 1.0 | 1 / 1 | 0 | Not started |
| Point cloud | LAS/LAZ | LAZ 1.1 | 3 / 3 | 0 | Not started |
| Point cloud | LAS/LAZ | LAZ 1.2 | 3 / 3 | 0 | Not started |
| Point cloud | LAS/LAZ | LAZ 1.3 | 1 / 1 | 0 | Not started |
| Point cloud | LAS/LAZ | LAZ 1.4 | 2 / 2 | 0 | Not started |
| Point cloud | LAS/LAZ | LAZ 1.4 COPC | 2 / 2 | 0 | Not started |
| Point cloud | E57 | E57 1.0 | 2 / 2 | 0 | Not started |
| Point cloud | PCD | v0.7 ascii | 1 / 1 | 0 | Not started |
| Point cloud | PCD | v0.7 binary | 2 / 2 | 0 | Not started |
| Point cloud | PCD | v0.7 binary_compressed | 1 / 1 | 0 | Not started |
| Point cloud | PTS/PTX/XYZ text | PTS | 1 / 1 | 0 | Not started |
| Point cloud | PTS/PTX/XYZ text | PTX | 1 / 1 | 0 | Not started |
| Point cloud | PTS/PTX/XYZ text | XYZ | 1 / 1 | 0 | Not started |

## Not counted in the table

| Class | samples/ | user DOCS |
|---|---|---|
| All files walked | 4321 / 4689 | 693 / 693 |
| Damaged (start with `CGMIR`, or a CATIA store with a broken header) | 0 / 0 | 15 / 15 |
| Empty (0 bytes) | 1 / 22 | 0 / 0 |
| Unrecognised: a CAD/mesh extension, but no known format matches | 18 / 23 | 0 / 0 |
| Ignored: other content (images, documents, text, archives, source, git data) | 308 / 364 | 2 / 2 |
| Non-CAD files recognised by signature (PDF, Office, plain zip, XML, JSON, MTL...) | 553 / 722 | 156 / 156 |
|   of which RAR/7z archives (contents are not expanded or counted) | 3 / 3 | 59 / 59 |
| Containers identified but not one of the table's formats | 0 / 0 | 0 / 0 |

### Unrecognised by extension (signature-checked, matched no known format)

| Extension | samples/ | user DOCS |
|---|---|---|
| .3ds | 1 | 0 |
| .3dxml | 1 | 0 |
| .catpart | 1 | 0 |
| .cgr | 4 | 0 |
| .dxf | 1 | 0 |
| .exp | 3 | 0 |
| .model | 5 | 0 |
| .ply | 1 | 0 |
| .slddrw | 1 | 0 |
| .sldprt | 5 | 0 |

### Extension mismatches (format found by content differs from the extension)

| Format (by content) | Extension | samples/ | user DOCS |
|---|---|---|---|
| CATIA V5 CATMaterial/CATfct/catalog/other | .catanalysis | 1 | 0 |
| Collada DAE | .kmz | 1 | 0 |
| Collada DAE | .xml | 1 | 0 |
| Collada DAE | .zae | 1 | 0 |
| DirectX .x | .(none) | 2 | 0 |
| Draco | .bin | 3 | 0 |
| LightWave | .(none) | 1 | 0 |
| OBJ | .(none) | 1 | 0 |

### Gaps: table rows with no sample

- CATIA V5 CATPart: V5-6R2014; V5-6R2018; V5-6R2021; V5-6R2024
- CATIA V5 CATProduct: V5-6R2014; V5-6R2021
- CATIA V5 CATDrawing: V5-6R2014
- CATIA V5 CATProcess: V5R21
- CATIA V5 CGR: V5R21; V5-6R2014
- CATIA 3DXML: V6/3DEXPERIENCE native (.3dxml, PLM); schema 4.0 (V5 exporter); schema 4.3 (3DEXPERIENCE exporter)
- CATIA V4 model/exp: V4 .exp; V4 .model
- STEP (ISO 10303-21): AP203/214/242 gzip (.stpz); AP209 ed1; AP209 ed2; AP238 ed1
- Parasolid: x_b binary (any version)
- OCCT BREP: Topology V2
- JT: JT 9.5; JT 9.x
- Solid Edge: Solid Edge V104 (ST4); Solid Edge V220 (2020)
- SketchUp SKP: SketchUp 2012 (v12)
- AutoCAD DXF: binary
- CGM: binary, version 3
- OFF: OFF BINARY
- 3MF: core 2015/02 +beamlattice
- USD: usdc binary 0.10.0
- X3D: X3D XML 4.0; X3D binary (Fast Infoset/EXI)
- Alembic: HDF5 (legacy)
- Blender: 2.83; 3.6; 4.2
- Maya: binary (FOR4)
- LightWave: LWS v5
- PMX/PMD: PMD 1.0; PMX 2.1
- SMD: SMD v1 animation
- Ogre XML: skeleton.xml
- MD5: md5anim v10
- LDraw: MPD multi-part
- NRRD: NRRD0005
- glTF extension: KHR_materials_common (1.0)
- IFC: ifcZIP IFC2x3
- Autodesk Revit: 2024 family/template
- Navisworks: NWC cache (not detected); NWF federated (not detected)
- Vectorworks: Vectorworks 2020 (VW25.0.0); Vectorworks 2024 (VW29.0.0)
- BCF: BCF 2.1 zip; BCF 3.0 zip
- gbXML: gbXML 6.01; gbXML 7.03
- PDF 3D: PDF with U3D
- CityGML: CityGML 1.0
- 3D Tiles: cmpt v1
- I3S SLPK: SLPK I3S 1.6; SLPK I3S 1.7

## How versions are read, and what is not certain

- CATIA V5: the document type comes from the container names inside the store (`CATPrtCont` part, `CATProdCont` product only, `CATAppliDrwCont` drawing, `CATSPPCont` process, `SceneGraph` stream in the catalog for CGR); documents that carry only `CATFeatCont`/`CATMaterialCont` (CATMaterial, CATfct, catalog, shape) are grouped as "other". The release is the highest `V5R<n>` / `V5-6R<year>` string found in the first 24 MB; a file edited by a newer release and carrying older strings may be reported as older, and one that carries compatibility strings of a newer release as newer (not verified against the writer). Files written before R7 carry only the CGM tag `CXR<n>`, shown as `V5R<n> (CXRn tag)` (mapping assumed). Files with neither string show `release not readable`.
- CATIA V4 (.model/.exp) and V6/3DEXPERIENCE native 3DXML: no sample exists and the V4 detector is not implemented; the rows show the gap. Rows with 0 files for any other format are detectors written from the format's published layout or from memory and never run on real data (marked in the gap list): Navisworks NWC/NWF, Maya binary, X3D binary, PMD, Ogre skeleton, MD5 anim, BCF 2.1/3.0, CityGML 1.0, cmpt, I3S 1.x, LWS 5, legacy HDF5 Alembic, binary CGM v3.
- STEP: edition from the FILE_SCHEMA name and object identifier (`{1 0 10303 <part> <edition> ...}`); AP242 edition 2 is identified by identifier edition 3 (my reading of the standard, not verified on a sample). `AP214 ed1` includes files with no identifier; `CC2` marks the `AUTOMOTIVE_DESIGN_CC2` schema.
- IGES: global parameter 23 (version flag); the flag-to-release table is from the IGES 5.3 specification as remembered (1 = 1.0 ... 11 = 5.3); flag values are shown beside the release.
- Parasolid: the schema number `SCH_<n>_...` gives the major version (n without its last five digits); the older `T51 : TRANSMIT FILE` form is handled the same way.
- SolidWorks 2015+: marker `00 00 00 04` at offset 4, then the first zip-like entry header `14 00 06 00 08 00` within the first 128 bytes with a printable nibble-swapped name (content only, no extension rule). Entry names are nibble-swapped; the entry `_MO_VERSION_NNNNN/...` gives the release as 2007 + N/1000 (8000 = 2015 ... 19000 = 2026). The release is INFERRED from that pattern, not read from a documented field. OLE-based SolidWorks files carry the same number as a `_MO_VERSION_NNNN` storage name (same rule; one file with 10000 is an OLE container of release 2017 by the rule, so the label `pre-2015` is only used below 8000).
- Inventor: no release string is stored in readable form. The row key is the database stamp in `RSeDb` (0x4016 ... 0x401e, rising with the writing release; the 4 bytes around the last-save FILETIME). Mapping stamp -> release is NOT known; it is an ordering only. NX: `SPLMSSTR` header or OLE `UG_PART`; Creo: `#UGC:` header, the number is a format code. Solid Edge: version number = low 16 bits of the first `BuildVersions` word (104 = ST4 from memory, one sample).
- Revit: release from the UTF-16 text of the `BasicFileInfo` stream (`Format: <year>`, older files `Autodesk Revit <year>`), project vs family/template from `ProjectInformation` / `PartAtom`; rvt/rfa/rft/rte templates are not distinguishable by bytes. The OLE reader now handles version 4 files (4096-byte sectors, 4096-byte header), which Revit and 3ds Max use.
- ArchiCAD (`ROF FDB`): no release in the header; Vectorworks: year = 1995 + major of the second `VW<a.b.c>` field (inferred); Navisworks: `lichunk-NNN` is the chunk-format counter (the `navisworks:NNN` number is kept in the note, meaning unknown); nwd and nwf share the header, nwc is not detected; 3ds Max: container only, release not read; eDrawings: eprt/easm/edrw share one layout (HSF version only).
- DGN V7: first element `?8 09 FE 02`; 2D/3D from bit 0x40 of byte 1214 (from memory of the format, consistent with file names); V8 is an OLE file with `Dgn~H`. DWF: `(DWF Vnn.nn)` ASCII, DWF 6 zip (with or without the 12-byte prefix), DWFx = XPS package. Binary CGM: BEGMF then METAFILE VERSION; HP-GL/2 vs HP-GL from HP-GL/2-only commands or the `%-1B`/`%0B` escape.
- ifcXML / CityGML / gbXML / 3DXML plain / STEP-XML: from the document root and namespaces; the ifcXML schema comes from the namespace (a file whose comment says IFC2X3 but whose namespace says IFC2x2 is shown as IFC2x2). ifcZIP: the schema of the inner file. U3D: the two header version numbers are printed raw (one sample shows 256.0, meaning not verified).
- Mesh/point formats: LAS/LAZ version from header bytes 24/25, LAZ = point-format bit 7 or a laszip VLR, COPC = first VLR; PTX by its 10-line header, PTS and XYZ only with their extension (plain numbers have no signature; the second extension-assisted rule, with legacy HDF5 Alembic `.abc` and X3D binary `.x3db`); OpenSCAD and Abaqus INP by content statistics (INP is a generic solver keyword format also used by CalculiX); Blender version from the header digits; FBX binary with an invalid version word is shown as such.
- glTF extensions: rows `glTF extension` count a file once per extension it lists in `extensionsUsed`/`extensionsRequired` (files appear in several rows; the rows do not add up to the glTF file count).
- SketchUp: the `{major.minor.build}` string of the header; year = 2000 + major for 13 and later (the 2021+ format is a zip behind the same header).
- Dedup: `unique / total` counts content hashes (BLAKE2b-128) within each source; a file present in both sources is counted in both columns.
- A mismatch table lists files whose content format differs from their extension (e.g. `.catpart` files that are graphical representations, an OBJ without extension, Draco streams named `.bin`).

Skipped on purpose: 102 files under `samples/generated` (our own generator output; `--include-generated` counts them), 4557 files under `samples/_redundant` (moved there by `sample_prune.py`, `--undo` restores them), 3 symbolic links (never followed); `samples/baselines/` and every `.git` directory are not walked.

## Licence

The `samples/dl-*` folders (`dl-dassault`, `dl-mcad`, `dl-aec`, `dl-mesh`) hold files downloaded from public repositories and archives; many of those repositories declare no licence, and the assimp `models-nonbsd` models are not under the BSD licence of the rest of assimp. Those files are local test input only: they are not redistributed, not committed, and only counts appear in this file. Each `dl-*` folder records url, licence as found, sha256 and why the file was kept in its `SOURCES.tsv` files (git-ignored with `samples/`).

