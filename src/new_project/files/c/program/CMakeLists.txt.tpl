cmake_minimum_required(VERSION 3.20)
project({{kebab}} VERSION 0.1.0 LANGUAGES C)

set(CMAKE_C_STANDARD 17)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_C_EXTENSIONS OFF)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)

add_library({{kebab}}-core src/greeting.c)
target_include_directories({{kebab}}-core PUBLIC include)

add_executable({{kebab}} src/main.c)
target_link_libraries({{kebab}} PRIVATE {{kebab}}-core)

enable_testing()
add_executable({{kebab}}-tests tests/greeting_test.c)
target_link_libraries({{kebab}}-tests PRIVATE {{kebab}}-core)
add_test(NAME greeting COMMAND {{kebab}}-tests)
