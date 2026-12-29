cmake_minimum_required(VERSION 3.24)
project({{kebab}} VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)

# If Qt isn't found, set CMAKE_PREFIX_PATH to its folder, such as C:/Qt/6.10.0/msvc2022_64.
find_package(Qt6 6.5 REQUIRED COMPONENTS Widgets Test)
qt_standard_project_setup()

qt_add_library({{kebab}}-core STATIC src/counter.cpp src/counter.hpp)
target_include_directories({{kebab}}-core PUBLIC src)
target_link_libraries({{kebab}}-core PUBLIC Qt6::Widgets)

qt_add_executable({{kebab}} WIN32 MACOSX_BUNDLE src/main.cpp)
target_link_libraries({{kebab}} PRIVATE {{kebab}}-core)

enable_testing()
qt_add_executable({{kebab}}-tests tests/counter_test.cpp)
target_link_libraries({{kebab}}-tests PRIVATE {{kebab}}-core Qt6::Test)
add_test(NAME counter COMMAND {{kebab}}-tests -platform offscreen)
