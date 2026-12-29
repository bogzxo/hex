cmake_minimum_required(VERSION 3.24)
project({{kebab}} VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)

include(FetchContent)
FetchContent_Declare(googletest
    URL https://github.com/google/googletest/archive/refs/tags/v1.18.0.tar.gz
    DOWNLOAD_EXTRACT_TIMESTAMP ON)
# The tests use the runtime library that the program uses.
set(gtest_force_shared_crt ON CACHE BOOL "" FORCE)
FetchContent_MakeAvailable(googletest)

add_library({{kebab}}-core src/greeting.cpp)
target_include_directories({{kebab}}-core PUBLIC include)

add_executable({{kebab}} src/main.cpp)
target_link_libraries({{kebab}} PRIVATE {{kebab}}-core)

enable_testing()
include(GoogleTest)
add_executable({{kebab}}-tests tests/greeting_test.cpp)
target_link_libraries({{kebab}}-tests PRIVATE {{kebab}}-core GTest::gtest_main)
gtest_discover_tests({{kebab}}-tests)
