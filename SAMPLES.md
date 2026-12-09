# Test samples by format and version

Date: 2026-12-09. Regenerate with `SAMPLE_DOCS_DIR=<private folder> python3 -I cadcore/tools/sample_table.py --markdown SAMPLES.md`.

Format and version are read from the bytes of each file (signature and header), never from the extension. Cells are `unique / total`: files counted by content hash, and in total. Decoder status is from `FORMAT_COVERAGE.md` (decoders in `cadcore/`, STEP import in `kernel/`).

| Family | Format | Version / variant | Files (samples/) | Files (user DOCS) | Decoder status |
|---|---|---|---|---|---|
| CATIA | CATIA V5 CATPart | V5R4 (CXR4 tag) | 2 / 3 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R5 (CXR5 tag) | 18 / 21 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R6 (CXR6 tag) | 11 / 13 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R7 (CXR7 tag) | 11 / 14 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R8 | 5 / 5 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R9 | 16 / 20 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R10 | 37 / 37 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R11 | 18 / 22 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R12 | 12 / 14 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R13 | 53 / 56 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R14 | 13 / 19 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R15 | 44 / 53 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R16 | 17 / 18 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R17 | 44 / 46 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R18 | 25 / 32 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R19 | 115 / 115 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R20 | 78 / 86 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R21 | 284 / 292 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R23 | 14 / 22 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R24 | 29 / 33 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R25 | 64 / 64 | 1 / 1 | Partial |
| CATIA | CATIA V5 CATPart | V5R26 | 213 / 216 | 196 / 196 | Partial |
| CATIA | CATIA V5 CATPart | V5R27 | 1 / 1 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R28 | 3 / 3 | 76 / 76 | Partial |
| CATIA | CATIA V5 CATPart | V5R29 | 11 / 12 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R30 | 0 | 129 / 129 | Partial |
| CATIA | CATIA V5 CATPart | V5R31 | 3 / 3 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R32 | 1 / 1 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5R33 | 5 / 5 | 5 / 5 | Partial |
| CATIA | CATIA V5 CATPart | V5-6R2014 | 0 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5-6R2018 | 0 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5-6R2021 | 0 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5-6R2022 | 1 / 1 | 0 | Partial |
| CATIA | CATIA V5 CATPart | V5-6R2024 | 0 | 0 | Partial |
| CATIA | CATIA V5 CATPart | release not readable (store V5_CFV2) | 8 / 11 | 0 | Partial |
| CATIA | CATIA V5 CATProduct | V5R9 | 14 / 20 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R10 | 8 / 8 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R11 | 5 / 8 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R12 | 9 / 9 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R13 | 22 / 24 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R14 | 20 / 22 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R15 | 21 / 24 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R16 | 9 / 9 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R17 | 15 / 15 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R18 | 24 / 32 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R19 | 24 / 24 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R20 | 15 / 16 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R21 | 104 / 112 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R23 | 3 / 6 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R24 | 19 / 20 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R25 | 14 / 14 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5R26 | 46 / 48 | 28 / 28 | Done |
| CATIA | CATIA V5 CATProduct | V5R28 | 0 | 10 / 10 | Done |
| CATIA | CATIA V5 CATProduct | V5R30 | 0 | 2 / 2 | Done |
| CATIA | CATIA V5 CATProduct | V5R33 | 0 | 10 / 10 | Done |
| CATIA | CATIA V5 CATProduct | V5-6R2014 | 0 | 0 | Done |
| CATIA | CATIA V5 CATProduct | V5-6R2021 | 0 | 0 | Done |
| CATIA | CATIA V5 CATProduct | release not readable (store V5_CFV2) | 15 / 16 | 0 | Done |
| CATIA | CATIA V5 CATDrawing | V5R6 (CXR6 tag) | 2 / 2 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R14 | 2 / 2 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R15 | 3 / 3 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R16 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R21 | 3 / 3 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R25 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATDrawing | V5R26 | 5 / 5 | 9 / 9 | Not started |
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
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R10 | 3 / 3 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R11 | 2 / 2 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R12 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R14 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R16 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R17 | 1 / 1 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R24 | 6 / 6 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R25 | 23 / 23 | 0 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | V5R26 | 2 / 2 | 1 / 1 | Not started |
| CATIA | CATIA V5 CATMaterial/CATfct/catalog/other | release not readable (store V5_CFV2) | 2 / 2 | 0 | Not started |
| CATIA | CATIA V5 CGR | V5R21 | 0 | 0 | Done |
| CATIA | CATIA V5 CGR | V5-6R2014 | 0 | 0 | Done |
| CATIA | CATIA V5 CGR | release not stored (store V5_CFV2) | 24 / 24 | 0 | Done |
| CATIA | CATIA 3DXML | V6/3DEXPERIENCE native (.3dxml, PLM) | 0 | 0 | Done |
| CATIA | CATIA 3DXML | schema 4.0 (V5 exporter) | 0 | 0 | Done |
| CATIA | CATIA 3DXML | schema 4.3 (3DEXPERIENCE exporter) | 0 | 0 | Done |
| CATIA | CATIA 3DXML | schema 4.3 (V5 exporter) | 2 / 3 | 0 | Done |
| CATIA | CATIA 3DXML | schema 4.3 (other generator) | 1 / 1 | 0 | Done |
| CATIA | CATIA V4 model/exp | V4 .exp | 0 | 0 | Not started |
| CATIA | CATIA V4 model/exp | V4 .model | 0 | 0 | Not started |
| Neutral B-rep | STEP (ISO 10303-21) | AP203 ed1 | 85 / 90 | 3 / 3 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP203 ed2 | 12 / 21 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP203/214/242 gzip (.stpz) | 0 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP214 ed1 | 241 / 264 | 4 / 4 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP214 ed1 CC2 | 68 / 71 | 0 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP214 ed3 | 82 / 85 | 3 / 3 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP242 ed1 | 6 / 6 | 4 / 4 | Done (kernel/) |
| Neutral B-rep | STEP (ISO 10303-21) | AP242 ed2 | 5 / 5 | 0 | Done (kernel/) |
| Neutral B-rep | IGES | IGES 2.0 (flag 3) | 60 / 60 | 0 | Not started |
| Neutral B-rep | IGES | IGES 3.0 (flag 4) | 3 / 3 | 0 | Not started |
| Neutral B-rep | IGES | IGES 4.0 (flag 6) | 4 / 4 | 0 | Not started |
| Neutral B-rep | IGES | IGES 5.0 (flag 8) | 3 / 3 | 0 | Not started |
| Neutral B-rep | IGES | IGES 5.1 (flag 9) | 50 / 50 | 0 | Not started |
| Neutral B-rep | IGES | IGES 5.2 (flag 10) | 65 / 65 | 1 / 1 | Not started |
| Neutral B-rep | IGES | IGES 5.3 (flag 11) | 401 / 425 | 0 | Not started |
| Neutral B-rep | IGES | no global section in head | 1 / 1 | 0 | Not started |
| Neutral B-rep | IGES | version flag unreadable | 4 / 4 | 0 | Not started |
| Neutral B-rep | Parasolid | x_b binary (any version) | 0 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v9 | 10 / 11 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v10 | 5 / 5 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v11 | 22 / 22 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v12 | 99 / 111 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v19 | 6 / 6 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v24 | 1 / 1 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v26 | 2 / 2 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v27 | 6 / 6 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v28 | 62 / 62 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v29 | 50 / 50 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v30 | 60 / 60 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v31 | 1 / 1 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v33 | 60 / 60 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v35 | 62 / 62 | 0 | Not started |
| Neutral B-rep | Parasolid | x_t text, v36 | 60 / 60 | 0 | Not started |
| Neutral B-rep | ACIS | SAB binary (any version) | 0 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 104 | 2 / 2 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 105 | 4 / 5 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 106 | 6 / 7 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 600 | 31 / 31 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 700 | 73 / 73 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 2200 | 1 / 1 | 0 | Not started |
| Neutral B-rep | ACIS | SAT text, version 2500 | 1 / 1 | 0 | Not started |
| Neutral B-rep | OCCT BREP | Topology V1 | 42 / 42 | 0 | Not started |
| Neutral B-rep | OCCT BREP | Topology V2 | 0 | 0 | Not started |
| Neutral B-rep | OCCT BREP | Topology V3 | 0 | 0 | Not started |
| Neutral B-rep | JT | JT 8.x | 0 | 0 | Not started |
| Neutral B-rep | JT | JT 9.x | 0 | 0 | Not started |
| Neutral B-rep | JT | JT 10.x | 1 / 1 | 0 | Not started |
| Neutral B-rep | 3DM (Rhino) | archive 50 (Rhino 5) | 11 / 11 | 0 | Not started |
| Neutral B-rep | 3DM (Rhino) | archive 60 (Rhino 6) | 66 / 67 | 0 | Not started |
| Neutral B-rep | 3DM (Rhino) | archive 70 (Rhino 7) | 0 | 0 | Not started |
| Neutral B-rep | 3DM (Rhino) | archive 80 (Rhino 8) | 2 / 11 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 0.14 | 10 / 10 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 0.15 | 4 / 4 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 0.16 | 2 / 2 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 0.17 | 6 / 6 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 0.18 | 133 / 136 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 0.19 | 2 / 2 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 0.21 | 11 / 11 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 1.0 | 12 / 12 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 1.1 | 30 / 30 | 0 | Not started |
| Native CAD | FreeCAD FCStd | FreeCAD 1.2 | 1 / 1 | 0 | Not started |
| Native CAD | SolidWorks | 2015+ container | 547 / 603 | 0 | Not started |
| Native CAD | SolidWorks | pre-2015 (OLE) | 67 / 67 | 0 | Not started |
| Native CAD | Siemens NX PRT | NX (SPLMSSTR container v6) | 26 / 28 | 0 | Not started |
| Native CAD | Siemens NX PRT | NX/UG (OLE, UG_PART) | 14 / 14 | 0 | Not started |
| Native CAD | PTC Creo/Pro-E | #UGC:2 PART, format code 3300 | 5 / 5 | 0 | Not started |
| Native CAD | PTC Creo/Pro-E | #UGC:2 PART, format code 3400 | 3 / 3 | 0 | Not started |
| Native CAD | PTC Creo/Pro-E | #UGC:2 PART, format code 3500 | 11 / 11 | 0 | Not started |
| Native CAD | PTC Creo/Pro-E | #UGC:2 PART, format code 4100 | 17 / 18 | 0 | Not started |
| Native CAD | Autodesk Inventor | Inventor OLE (RSeStorage) | 470 / 539 | 0 | Not started |
| Native CAD | Solid Edge | Solid Edge OLE | 0 | 0 | Not started |
| Native CAD | Fusion 360 | F3D (zip) | 350 / 350 | 0 | Not started |
| Native CAD | Fusion 360 | F3Z (zip of f3d) | 18 / 18 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2012 (v12) | 0 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2013 (v13) | 2 / 2 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2014 (v14) | 0 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2015 (v15) | 35 / 35 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2016 (v16) | 6 / 6 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2017 (v17) | 20 / 25 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2018 (v18) | 1 / 1 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2019 (v19) | 5 / 5 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2020 (v20) | 17 / 17 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2021 (v21) | 36 / 43 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2022 (v22) | 14 / 34 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2023 (v23) | 1 / 1 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2024 (v24) | 1 / 1 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2025 (v25) | 8 / 8 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp 2026 (v26) | 4 / 4 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp v3 | 2 / 2 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp v4 | 2 / 2 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp v5 | 2 / 2 | 0 | Not started |
| Native CAD | SketchUp SKP | SketchUp v6 | 3 / 3 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1.40 (R1.4) | 1 / 1 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC2.10 (R2.10) | 2 / 2 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1003 (R2.6) | 2 / 2 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1004 (unknown) | 1 / 1 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1006 (R10) | 2 / 2 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1009 (R11/R12) | 3 / 3 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1012 (R13) | 1 / 1 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1014 (R14) | 4 / 4 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1015 (2000) | 31 / 31 | 1 / 1 | Not started |
| 2D CAD | AutoCAD DWG | AC1018 (2004) | 52 / 56 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1021 (2007) | 31 / 31 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1024 (2010) | 29 / 38 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1027 (2013) | 55 / 85 | 0 | Not started |
| 2D CAD | AutoCAD DWG | AC1032 (2018) | 154 / 155 | 0 | Not started |
| 2D CAD | AutoCAD DXF | AC2.10 ASCII | 2 / 2 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1003 (R2.6) ASCII | 3 / 3 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1004 ASCII | 1 / 1 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1006 (R10) ASCII | 4 / 5 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1009 (R11/R12) ASCII | 11 / 12 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1009 (R11/R12) binary | 1 / 1 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1012 (R13) ASCII | 4 / 4 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1012 (R13) binary | 1 / 1 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1014 (R14) ASCII | 4 / 4 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1014 (R14) binary | 1 / 1 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1015 (2000) ASCII | 35 / 35 | 16 / 16 | Partial |
| 2D CAD | AutoCAD DXF | AC1015 (2000) binary | 2 / 2 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1018 (2004) ASCII | 8 / 8 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1021 (2007) ASCII | 25 / 26 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1024 (2010) ASCII | 6 / 6 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1027 (2013) ASCII | 40 / 40 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1032 (2018) ASCII | 62 / 67 | 0 | Partial |
| 2D CAD | AutoCAD DXF | AC1032 (2018) binary | 1 / 1 | 0 | Partial |
| 2D CAD | AutoCAD DXF | binary | 0 | 0 | Partial |
| 2D CAD | AutoCAD DXF | no $ACADVER ASCII | 7 / 7 | 0 | Partial |
| Mesh / scene | STL | ASCII | 51 / 52 | 20 / 20 | Done |
| Mesh / scene | STL | binary | 11 / 11 | 1 / 1 | Done |
| Mesh / scene | OBJ | OBJ | 94 / 97 | 0 | Done |
| Mesh / scene | PLY | ASCII | 22 / 22 | 0 | Done |
| Mesh / scene | PLY | binary big-endian | 1 / 1 | 0 | Done |
| Mesh / scene | PLY | binary little-endian | 13 / 14 | 0 | Done |
| Mesh / scene | OFF | OFF | 13 / 14 | 0 | Done |
| Mesh / scene | OFF | OFF BINARY | 0 | 0 | Done |
| Mesh / scene | glTF | 1.0 .glb | 0 | 0 | Done (2.0) |
| Mesh / scene | glTF | 1.0 .gltf | 0 | 0 | Done (2.0) |
| Mesh / scene | glTF | 2.0 .glb | 28 / 33 | 0 | Done (2.0) |
| Mesh / scene | glTF | 2.0 .glb Draco | 2 / 2 | 0 | Done (2.0) |
| Mesh / scene | glTF | 2.0 .gltf | 181 / 199 | 0 | Done (2.0) |
| Mesh / scene | glTF | 2.0 .gltf Draco | 6 / 7 | 0 | Done (2.0) |
| Mesh / scene | glTF | 2.0 .gltf meshopt | 2 / 2 | 0 | Done (2.0) |
| Mesh / scene | Draco | bitstream 1.1 mesh | 3 / 3 | 0 | Done |
| Mesh / scene | Draco | bitstream 1.1 point cloud | 1 / 1 | 0 | Done |
| Mesh / scene | Draco | bitstream 1.2 mesh | 3 / 3 | 0 | Done |
| Mesh / scene | Draco | bitstream 2.0 mesh | 2 / 2 | 0 | Done |
| Mesh / scene | Draco | bitstream 2.1 mesh | 2 / 2 | 0 | Done |
| Mesh / scene | Draco | bitstream 2.2 mesh | 15 / 16 | 0 | Done |
| Mesh / scene | Draco | bitstream 2.2 point cloud | 1 / 1 | 0 | Done |
| Mesh / scene | Draco | bitstream 2.3 point cloud | 2 / 2 | 0 | Done |
| Mesh / scene | 3MF | core 2015/02 | 69 / 69 | 0 | Done (geometry) |
| Mesh / scene | 3MF | core 2015/02 +beamlattice | 0 | 0 | Done (geometry) |
| Mesh / scene | 3MF | core 2015/02 +production | 6 / 7 | 0 | Done (geometry) |
| Mesh / scene | 3MF | core 2015/02 +production +beamlattice +slice | 3 / 3 | 0 | Done (geometry) |
| Mesh / scene | 3MF | core 2015/02 +slice | 4 / 4 | 0 | Done (geometry) |
| Mesh / scene | 3MF | core ? | 1 / 1 | 0 | Done (geometry) |
| Mesh / scene | AMF | AMF XML | 0 | 0 | Not started |
| Mesh / scene | USD | usda text | 0 | 0 | Not started |
| Mesh / scene | USD | usdc binary | 0 | 0 | Not started |
| Mesh / scene | USD | usdz | 0 | 0 | Not started |
| Mesh / scene | FBX | ASCII 7.x | 0 | 0 | Not started |
| Mesh / scene | FBX | binary 6.x | 0 | 0 | Not started |
| Mesh / scene | FBX | binary 7.x | 0 | 0 | Not started |
| Mesh / scene | Collada DAE | 1.4.1 | 1 / 1 | 0 | Not started |
| Mesh / scene | Collada DAE | 1.5.0 | 0 | 0 | Not started |
| Mesh / scene | VRML | VRML 1.0 | 0 | 0 | Not started |
| Mesh / scene | VRML | VRML 2.0 (VRML97) | 0 | 0 | Not started |
| Mesh / scene | X3D | X3D XML 3.x | 0 | 0 | Not started |
| Mesh / scene | X3D | X3D classic (.x3dv) | 0 | 0 | Not started |
| Mesh / scene | 3DS | 3DS v3 | 6 / 8 | 0 | Not started |
| BIM | IFC | IFC2X2_FINAL | 4 / 4 | 0 | Not started |
| BIM | IFC | IFC2X3 | 145 / 146 | 0 | Not started |
| BIM | IFC | IFC2X4 | 1 / 1 | 0 | Not started |
| BIM | IFC | IFC2X4_RC2 | 3 / 3 | 0 | Not started |
| BIM | IFC | IFC4 | 220 / 220 | 0 | Not started |
| BIM | IFC | IFC4X3 | 58 / 58 | 0 | Not started |
| BIM | IFC | IFC4X3_ADD2 | 61 / 61 | 0 | Not started |
| BIM | IFC | IFC4X3_RC2 | 1 / 1 | 0 | Not started |
| BIM | IFC | IFC4X3_RC3 | 54 / 56 | 0 | Not started |
| BIM | IFC | IFC4X3_RC4 | 2 / 2 | 0 | Not started |
| BIM | IFC | ifcXML | 0 | 0 | Not started |
| BIM | IFC | ifcZIP | 0 | 0 | Not started |
| Embedded 3D | PDF 3D | PDF with PRC | 6 / 7 | 0 | Not started |
| Embedded 3D | PDF 3D | PDF with U3D | 0 | 0 | Not started |

## Not counted in the table

| Class | samples/ | user DOCS |
|---|---|---|
| All files walked | 7877 / 8589 | 693 / 693 |
| Damaged (start with `CGMIR`, or a CATIA store with a broken header) | 0 / 0 | 15 / 15 |
| Empty (0 bytes) | 1 / 22 | 0 / 0 |
| Unrecognised: a CAD/mesh extension, but no known format matches | 18 / 23 | 0 / 0 |
| Ignored: other content (images, documents, text, archives, source, git data) | 272 / 327 | 2 / 2 |
| Non-CAD files recognised by signature (PDF, Office, plain zip, XML, JSON, MTL...) | 518 / 681 | 156 / 156 |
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
| AutoCAD DXF | .(none) | 1 | 0 |
| CATIA V5 CATMaterial/CATfct/catalog/other | .catanalysis | 1 | 0 |
| CATIA V5 CATPart | .catproduct | 1 | 0 |
| CATIA V5 CATPart | .catshape | 2 | 0 |
| Draco | .bin | 5 | 0 |
| FreeCAD FCStd | .(none) | 1 | 0 |
| OBJ | .(none) | 1 | 0 |
| OCCT BREP | .rle | 5 | 0 |
| OFF | .(none) | 1 | 0 |
| STL | .(none) | 1 | 0 |

### Gaps: table rows with no sample

- CATIA V5 CATPart: V5-6R2014; V5-6R2018; V5-6R2021; V5-6R2024
- CATIA V5 CATProduct: V5-6R2014; V5-6R2021
- CATIA V5 CATDrawing: V5-6R2014
- CATIA V5 CATProcess: V5R21
- CATIA V5 CGR: V5R21; V5-6R2014
- CATIA 3DXML: V6/3DEXPERIENCE native (.3dxml, PLM); schema 4.0 (V5 exporter); schema 4.3 (3DEXPERIENCE exporter)
- CATIA V4 model/exp: V4 .exp; V4 .model
- STEP (ISO 10303-21): AP203/214/242 gzip (.stpz)
- Parasolid: x_b binary (any version)
- ACIS: SAB binary (any version)
- OCCT BREP: Topology V2; Topology V3
- JT: JT 8.x; JT 9.x
- 3DM (Rhino): archive 70 (Rhino 7)
- Solid Edge: Solid Edge OLE
- SketchUp SKP: SketchUp 2012 (v12); SketchUp 2014 (v14)
- AutoCAD DXF: binary
- OFF: OFF BINARY
- glTF: 1.0 .glb; 1.0 .gltf
- 3MF: core 2015/02 +beamlattice
- AMF: AMF XML
- USD: usda text; usdc binary; usdz
- FBX: ASCII 7.x; binary 6.x; binary 7.x
- Collada DAE: 1.5.0
- VRML: VRML 1.0; VRML 2.0 (VRML97)
- X3D: X3D XML 3.x; X3D classic (.x3dv)
- IFC: ifcXML; ifcZIP
- PDF 3D: PDF with U3D

## How versions are read, and what is not certain

- CATIA V5: the document type comes from the container names inside the store (`CATPrtCont` part, `CATProdCont` product only, `CATAppliDrwCont` drawing, `CATSPPCont` process, `SceneGraph` stream in the catalog for CGR); documents that carry only `CATFeatCont`/`CATMaterialCont` (CATMaterial, CATfct, catalog, shape) are grouped as "other". The release is the highest `V5R<n>` / `V5-6R<year>` string found in the first 24 MB; a file edited by a newer release and carrying older strings may be reported as older, and one that carries compatibility strings of a newer release as newer (not verified against the writer). Files written before R7 carry only the CGM tag `CXR<n>`, shown as `V5R<n> (CXRn tag)` (mapping assumed). Files with neither string show `release not readable`.
- CATIA V4 (.model/.exp), V6/3DEXPERIENCE native 3DXML, JT 8/9, USD, FBX, AMF, X3D, VRML, glTF 1.0: no sample exists, so no detector for them could be checked on real data; the rows exist to show the gap. The V4 detector is not implemented.
- STEP: edition from the FILE_SCHEMA name and object identifier (`{1 0 10303 <part> <edition> ...}`); AP242 edition 2 is identified by identifier edition 3 (my reading of the standard, not verified on a sample). `AP214 ed1` includes files with no identifier; `CC2` marks the `AUTOMOTIVE_DESIGN_CC2` schema.
- IGES: global parameter 23 (version flag); the flag-to-release table is from the IGES 5.3 specification as remembered (1 = 1.0 ... 11 = 5.3); flag values are shown beside the release.
- Parasolid: the schema number `SCH_<n>_...` gives the major version (n without its last five digits); the older `T51 : TRANSMIT FILE` form is handled the same way.
- SolidWorks 2015+, Inventor, NX and Creo: the container is identified (SolidWorks 2015+: marker `00 00 00 04` at offset 4 together with a SolidWorks extension, the only extension-assisted rule; Inventor and pre-2015 SolidWorks: OLE streams; NX: `SPLMSSTR` header or the OLE `UG_PART` stream; Creo: `#UGC:` header). The product release is not read: no reliable field was found (Inventor files carry other releases' compatibility strings, NX files carry several `NX n.n` strings). For Creo the number shown is the header's format code, not a release.
- SketchUp: the `{major.minor.build}` string of the header; year = 2000 + major for 13 and later (the 2021+ format is a zip behind the same header).
- Dedup: `unique / total` counts content hashes (BLAKE2b-128) within each source; a file present in both sources is counted in both columns.
- A mismatch table lists files whose content format differs from their extension (e.g. `.catpart` files that are graphical representations, an OBJ without extension, Draco streams named `.bin`).

Skipped on purpose: 102 files under `samples/generated` (our own generator output; `--include-generated` counts them), 3 symbolic links (never followed); `samples/baselines/` and every `.git` directory are not walked.

