# Test-part generator: canonical models with analytic expectations and independent writers.
add_library(cadcore_testgen STATIC models.cpp writers.cpp zipwriter.cpp)
target_include_directories(cadcore_testgen PUBLIC ${CMAKE_CURRENT_SOURCE_DIR}/.. PRIVATE ${PROJECT_SOURCE_DIR}/src)
target_link_libraries(cadcore_testgen PUBLIC cadcore)
target_compile_options(cadcore_testgen PRIVATE ${CADCORE_WARNINGS})
