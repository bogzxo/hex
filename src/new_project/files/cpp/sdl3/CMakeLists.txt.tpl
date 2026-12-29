cmake_minimum_required(VERSION 3.24)
project({{kebab}} VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)

# The installed SDL if there is one, otherwise its source code, built along with the program.
include(FetchContent)
set(SDL_SHARED OFF)
set(SDL_STATIC ON)
FetchContent_Declare(SDL3
    URL https://github.com/libsdl-org/SDL/releases/download/release-3.4.22/SDL3-3.4.22.tar.gz
    DOWNLOAD_EXTRACT_TIMESTAMP ON
    FIND_PACKAGE_ARGS CONFIG)
FetchContent_MakeAvailable(SDL3)

add_executable({{kebab}} src/main.cpp)
target_include_directories({{kebab}} PRIVATE include)
target_link_libraries({{kebab}} PRIVATE SDL3::SDL3)

enable_testing()
add_executable({{kebab}}-tests tests/ball_test.cpp)
target_include_directories({{kebab}}-tests PRIVATE include)
add_test(NAME ball COMMAND {{kebab}}-tests)
