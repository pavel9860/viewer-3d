# Tests. New tests/test_*.cpp files are picked up automatically (re-run cmake).
#
#   cadcore_tests   all functional cases; labels unit, grammar, corpus, fuzz (see harness.hpp)
#   cadcore_perf    growth exponents and throughput floors (label perf)
#   ctest -L fast   unit + grammar + fuzz: no corpus files, seconds
#   ctest -L corpus needs the sample files (CADCORE_SAMPLES_DIR); cases skip when the files are
#                   absent, and fail with -DCADCORE_REQUIRE_SAMPLES=ON
#   ctest           everything
#   cadcore_tests --list | --times | --label L | --filter S | --timeout SEC   (see test_main.cpp)
set(CADCORE_SAMPLES_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../samples" CACHE PATH "Sample corpus (read only; not part of the repository)")
option(CADCORE_REQUIRE_SAMPLES "Corpus cases fail instead of skipping when sample files are absent" OFF)

# Shared fixtures, Scene comparator and round-trip runner. The encode -> decode cycle tests are
# built when the encoder API exists (include/cadcore/encode.hpp).
set(SUPPORT_SOURCES support/roundtrip.cpp support/loss_model.cpp support/cgm_ir.cpp assembly_gt.cpp)
set(HAS_ENCODE OFF)
if(EXISTS "${CMAKE_CURRENT_SOURCE_DIR}/../include/cadcore/encode.hpp")
  set(HAS_ENCODE ON)
  list(APPEND SUPPORT_SOURCES support/encode_adapter.cpp)
endif()
add_library(cadcore_testkit STATIC ${SUPPORT_SOURCES})
target_include_directories(cadcore_testkit PUBLIC ${CMAKE_CURRENT_SOURCE_DIR} ${PROJECT_SOURCE_DIR}/src)
target_compile_definitions(cadcore_testkit PUBLIC CADCORE_SAMPLES_DIR="${CADCORE_SAMPLES_DIR}" CADCORE_FIXTURES_DIR="${CMAKE_CURRENT_SOURCE_DIR}/fixtures")
target_link_libraries(cadcore_testkit PUBLIC cadcore cadcore_testgen)
target_compile_options(cadcore_testkit PRIVATE ${CADCORE_WARNINGS})
if(HAS_ENCODE)
  target_compile_definitions(cadcore_testkit PUBLIC CADCORE_HAS_ENCODE=1)
endif()

file(GLOB FUNCTIONAL_TESTS CONFIGURE_DEPENDS ${CMAKE_CURRENT_SOURCE_DIR}/test_*.cpp)
add_executable(cadcore_tests test_main.cpp ${FUNCTIONAL_TESTS})
target_include_directories(cadcore_tests PRIVATE ${PROJECT_SOURCE_DIR}/src)
target_link_libraries(cadcore_tests PRIVATE cadcore_testkit)
target_compile_definitions(cadcore_tests PRIVATE CADCORE_TEST_OUTPUT_DIR="${CMAKE_CURRENT_BINARY_DIR}/out" KINS2_VECTORS_DIR="${CMAKE_CURRENT_SOURCE_DIR}/../../kernel/testdata/kins2")
target_compile_options(cadcore_tests PRIVATE ${CADCORE_WARNINGS})

# Speed / complexity (separate: timing-based, run on a quiet machine).
add_executable(cadcore_perf test_main.cpp perf.cpp)
target_include_directories(cadcore_perf PRIVATE ${PROJECT_SOURCE_DIR}/src)
target_link_libraries(cadcore_perf PRIVATE cadcore_testkit)
target_compile_options(cadcore_perf PRIVATE ${CADCORE_WARNINGS})

# One ctest entry per label; `fast` groups the ones that need no corpus files.
add_test(NAME unit COMMAND cadcore_tests --label unit)
add_test(NAME grammar COMMAND cadcore_tests --label grammar)
add_test(NAME fuzz COMMAND cadcore_tests --label fuzz --exclude-label corpus)
add_test(NAME corpus COMMAND cadcore_tests --label corpus)
add_test(NAME perf COMMAND cadcore_perf --label perf --timeout 300)
set_tests_properties(unit PROPERTIES LABELS "fast;unit" TIMEOUT 300)
set_tests_properties(grammar PROPERTIES LABELS "fast;grammar" TIMEOUT 300)
set_tests_properties(fuzz PROPERTIES LABELS "fast;fuzz" TIMEOUT 300)
set_tests_properties(corpus PROPERTIES LABELS "corpus" TIMEOUT 900)
set_tests_properties(perf PROPERTIES LABELS "perf" TIMEOUT 900)
if(CADCORE_REQUIRE_SAMPLES)
  set_tests_properties(corpus PROPERTIES ENVIRONMENT "CADCORE_REQUIRE_SAMPLES=1")
endif()

# Corpus round trip (encode -> decode over the sample files), needs the encoder API:
#   cadcore_roundtrip DIR... [--encoder ID] [--only NAME] [--max-bytes N] [--max-triangles N] [--full] [--profile] [--verbose]
if(HAS_ENCODE)
  add_executable(cadcore_roundtrip roundtrip_corpus.cpp)
  target_link_libraries(cadcore_roundtrip PRIVATE cadcore_testkit)
  target_compile_options(cadcore_roundtrip PRIVATE ${CADCORE_WARNINGS})
  # default selection (files up to 256 KiB, scenes up to 30000 triangles: seconds); the second runs every decodable file with all stages
  add_test(NAME roundtrip_corpus COMMAND cadcore_roundtrip ${CADCORE_SAMPLES_DIR})
  set_tests_properties(roundtrip_corpus PROPERTIES LABELS "corpus;roundtrip" TIMEOUT 300)
  add_test(NAME roundtrip_corpus_full COMMAND cadcore_roundtrip ${CADCORE_SAMPLES_DIR} --full)
  set_tests_properties(roundtrip_corpus_full PROPERTIES LABELS "corpus;roundtrip_full" TIMEOUT 1800)
endif()

# Speed goal: every format at least 10x faster than the recorded baseline (tests/fixtures/bench_baseline.tsv,
# commit 774acb4 timed by tools/bench_old_new.py). A tracked target, not a gate: the table is printed
# with every run of the perf label and the test passes (SPEED_STRICT=1 makes a missed target fail);
# skipped when the samples are missing.
add_test(NAME speed_target COMMAND ${CMAKE_CURRENT_SOURCE_DIR}/tools/speed_target.sh $<TARGET_FILE:cadcli> ${CADCORE_SAMPLES_DIR} 10)
set_tests_properties(speed_target PROPERTIES LABELS "perf;speed" TIMEOUT 1800 SKIP_RETURN_CODE 77)

# Smells: new near-duplicate code in src/ against the recorded baseline (tests/tools/dup_detect.py).
find_package(Python3 COMPONENTS Interpreter)
if(Python3_FOUND)
  add_test(NAME smell_duplicates COMMAND ${Python3_EXECUTABLE} -I ${CMAKE_CURRENT_SOURCE_DIR}/tools/dup_detect.py ${PROJECT_SOURCE_DIR}/src
           --baseline ${CMAKE_CURRENT_SOURCE_DIR}/fixtures/dup_baseline.txt --check)
  set_tests_properties(smell_duplicates PROPERTIES LABELS "fast;smell" TIMEOUT 120)
endif()
