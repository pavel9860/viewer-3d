cmake_minimum_required(VERSION 3.20)
project(cadcore LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)
if(NOT CMAKE_BUILD_TYPE)
  set(CMAKE_BUILD_TYPE Release)
endif()

option(CADCORE_SANITIZE "Build with AddressSanitizer + UndefinedBehaviorSanitizer" OFF)
option(CADCORE_TESTS "Build tests and tools" ON)


# --- library -------------------------------------------------------------------------------------
add_library(cadcore STATIC
  src/brep/brep.cpp
  src/core/core.cpp
  src/core/stats.cpp
  src/core/viewmesh.cpp
  src/core/kins2.cpp
  src/core/compare.cpp
  src/core/scene_compare.cpp
  src/core/text.cpp
  src/core/parallel.cpp
  src/codec/inflate.cpp
  src/codec/deflate.cpp
  src/codec/xml.cpp
  src/codec/json.cpp
  src/codec/meshopt.cpp
  src/codec/draco.cpp
  src/codec/draco/bitstream.cpp
  src/codec/draco/connectivity.cpp
  src/codec/draco/attributes.cpp
  src/codec/draco/kd_tree.cpp
  src/codec/draco/writer.cpp
  src/codec/draco/edgebreaker_encoder.cpp
  src/codec/draco_encode.cpp
  src/formats/registry.cpp
  src/formats/zip.cpp
  src/formats/zip_writer.cpp
  src/formats/stl.cpp
  src/formats/obj.cpp
  src/formats/ply.cpp
  src/formats/off.cpp
  src/formats/gltf.cpp
  src/formats/threemf.cpp
  src/formats/catpart.cpp
  src/formats/catproduct.cpp
  src/formats/threedxml.cpp
  src/formats/cgr.cpp
  src/formats/catia/osm.cpp
  src/formats/catia/spec.cpp
  src/formats/catia/data.cpp
  src/formats/catia/document.cpp
  src/formats/catia/tessellation.cpp
  src/formats/catia/store.cpp
  src/formats/catia/cgm.cpp
  src/formats/catia/cgm_model.cpp
  src/formats/catia/cgm_compact.cpp
  src/formats/catia/cgm_compact2009.cpp
  src/formats/drc.cpp
  src/formats/dxf.cpp
  src/formats/dxf/groups.cpp
  src/formats/dxf/document.cpp
  src/formats/dxf/geometry.cpp
  src/formats/dxf/draw.cpp
  src/formats/dxf/colors.cpp
  src/formats/dxf/proxy.cpp
  src/formats/dxf/clip.cpp
  src/formats/dxf/units.cpp
  src/formats/dxf/transform.cpp
  src/encode/common.cpp
  src/encode/float_text.cpp
  src/encode/registry.cpp
  src/encode/round_trip.cpp
  src/encode/stl.cpp
  src/encode/obj.cpp
  src/encode/ply.cpp
  src/encode/off.cpp
  src/encode/gltf.cpp
  src/encode/threemf.cpp
  src/encode/dxf_plan.cpp
  src/encode/dxf.cpp
  src/encode/drc.cpp
  src/encode/cgr_scene.cpp
  src/encode/v5_store.cpp
  src/encode/cgr_store.cpp
  src/encode/cgr.cpp
  src/encode/threedxml.cpp
  src/encode/catpart/cgm_writer.cpp
  src/encode/catpart/cgm_from_ir.cpp
  src/encode/catpart/ir_compare.cpp
  src/formats/catia/features.cpp
  src/encode/catpart/osmx.cpp
  src/encode/catpart/mfbrp.cpp)
target_include_directories(cadcore PUBLIC include PRIVATE src)
find_package(Threads REQUIRED)
target_link_libraries(cadcore PUBLIC Threads::Threads)

set(CADCORE_WARNINGS -Wall -Wextra -Wpedantic -Wshadow -Wno-unused-parameter)
target_compile_options(cadcore PRIVATE ${CADCORE_WARNINGS})

if(CADCORE_SANITIZE)
  add_compile_options(-fsanitize=address,undefined -fno-omit-frame-pointer -fno-sanitize-recover=all)
  add_link_options(-fsanitize=address,undefined)
  target_compile_options(cadcore PRIVATE -fsanitize=address,undefined -fno-omit-frame-pointer -fno-sanitize-recover=all)
endif()

option(CADCORE_COVERAGE "Instrument the library and tests for gcov line coverage (tests/tools/coverage.sh)" OFF)
if(CADCORE_COVERAGE)
  add_compile_options(--coverage -O0)
  add_link_options(--coverage)
  target_compile_options(cadcore PRIVATE --coverage -O0)
endif()

# --- test-part generator, tools, tests ----------------------------------------------------------
if(CADCORE_TESTS AND NOT EMSCRIPTEN)
  add_subdirectory(testgen)

  add_executable(cadcli tools/cadcli.cpp tools/benchsuite.cpp tools/host.cpp)
  target_compile_options(cadcli PRIVATE ${CADCORE_WARNINGS})
  target_link_libraries(cadcli PRIVATE cadcore cadcore_testgen)
  target_include_directories(cadcli PRIVATE src)  # debug commands read internal CATIA structures

  enable_testing()
  add_subdirectory(tests)
endif()

# --- WebAssembly module ------------------------------------------------------------------------
if(EMSCRIPTEN)
  # the library throws and catches inside itself (speculative parsing, DecodeError handling): without this those catches never run in WASM
  target_compile_options(cadcore PRIVATE -fexceptions)
  add_executable(cadcore_wasm wasm/bindings.cpp)
  target_link_libraries(cadcore_wasm PRIVATE cadcore)
  target_link_options(cadcore_wasm PRIVATE
    -lembind -sMODULARIZE=1 -sEXPORT_ES6=1 -sEXPORT_NAME=createCadcore -sALLOW_MEMORY_GROWTH=1
    -sENVIRONMENT=web,worker,node -sFILESYSTEM=0 -fexceptions)
  target_compile_options(cadcore_wasm PRIVATE -fexceptions)
  set_target_properties(cadcore_wasm PROPERTIES OUTPUT_NAME cadcore)
endif()
