cmake_minimum_required(VERSION 3.24)
project({{kebab}} VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)

find_package(fmt CONFIG REQUIRED)
find_package(GTest CONFIG REQUIRED)

add_library({{kebab}}-core src/greeting.cpp)
target_include_directories({{kebab}}-core PUBLIC include)
target_link_libraries({{kebab}}-core PRIVATE fmt::fmt)

add_executable({{kebab}} src/main.cpp)
target_link_libraries({{kebab}} PRIVATE {{kebab}}-core)

enable_testing()
include(GoogleTest)
add_executable({{kebab}}-tests tests/greeting_test.cpp)
target_link_libraries({{kebab}}-tests PRIVATE {{kebab}}-core GTest::gtest_main)
gtest_discover_tests({{kebab}}-tests)
