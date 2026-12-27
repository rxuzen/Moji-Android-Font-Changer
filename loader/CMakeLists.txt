cmake_minimum_required(VERSION 3.22.1)
project(fontloader C)

set(CMAKE_C_STANDARD 11)
set(CMAKE_C_STANDARD_REQUIRED ON)

add_library(fontloader SHARED
    src/loader.c
    src/companion.c
)

target_compile_options(fontloader PRIVATE
    -Os
    -flto
    -fPIC
    -fvisibility=hidden
    -fno-unwind-tables
    -fno-asynchronous-unwind-tables
    -Wall
    -Wextra
    -Werror
)

target_link_options(fontloader PRIVATE
    -flto
    -Wl,--gc-sections
    -Wl,-z,max-page-size=16384
    -Wl,--version-script=${CMAKE_CURRENT_SOURCE_DIR}/exports.map
)

target_link_libraries(fontloader PRIVATE log)
