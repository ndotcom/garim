# SPDX-License-Identifier: GPL-3.0-or-later
#
# Garim Camera for Windows (lane B2's spike, part 1): the DirectShow source
# filter, its test program and its unit tests. One tree per architecture;
# scripts/build.ps1 configures them. The Arm64X image takes two trees (ARM64,
# then ARM64EC), see cmake/arm64x.cmake.
cmake_minimum_required(VERSION 3.26)
project(garim_camera LANGUAGES CXX)

if(NOT MSVC)
  message(FATAL_ERROR "Garim Camera builds with MSVC only")
endif()

# ARM64 (also the native half of Arm64X), ARM64EC (the emulation-compatible
# half; only the DLL is built there), x64 or Win32.
set(GARIM_ARCH "${CMAKE_GENERATOR_PLATFORM}")
if(GARIM_ARCH STREQUAL "")
  message(FATAL_ERROR "pass -A ARM64|ARM64EC|x64|Win32")
endif()
set(BUILD_AS_ARM64X "" CACHE STRING "ARM64 or ARM64EC: this tree's half of the Arm64X image")

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
# The CRT is linked statically: nothing to install into another
# application's process, and both halves of Arm64X use the same CRT.
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")

function(garim_flags target)
  target_compile_options(${target} PRIVATE /W4 /WX /permissive- /utf-8 /EHsc /guard:cf)
  target_compile_definitions(${target} PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX UNICODE _UNICODE)
  target_link_options(${target} PRIVATE /guard:cf /DYNAMICBASE /NXCOMPAT)
  # Microsoft: /CETCOMPAT "is currently only applicable to the x64
  # architecture".
  if(GARIM_ARCH STREQUAL "x64")
    target_link_options(${target} PRIVATE /CETCOMPAT)
  endif()
endfunction()

set(GARIM_SYSTEM_LIBS strmiids ole32 oleaut32 advapi32 uuid)

# The filter's code, compiled once per tree and linked into the DLL and the
# tests. An object library, so the Arm64X link sees plain .obj files.
add_library(garim_camera_core OBJECT
  src/convert.cpp
  src/enums.cpp
  src/filter.cpp
  src/frame_reader.cpp
  src/frame_source.cpp
  src/media_types.cpp
  src/module.cpp
  src/registration.cpp
  src/section_check.cpp
)
target_include_directories(garim_camera_core PUBLIC src)
garim_flags(garim_camera_core)

string(TOLOWER "${GARIM_ARCH}" garim_suffix)
if(garim_suffix STREQUAL "win32")
  set(garim_suffix "x86")
elseif(BUILD_AS_ARM64X STREQUAL "ARM64EC")
  set(garim_suffix "arm64x")
endif()

add_library(garim-camera SHARED $<TARGET_OBJECTS:garim_camera_core> src/garim-camera.def)
set_target_properties(garim-camera PROPERTIES OUTPUT_NAME "garim-camera-${garim_suffix}")
target_link_libraries(garim-camera PRIVATE ${GARIM_SYSTEM_LIBS})
garim_flags(garim-camera)

include(cmake/arm64x.cmake)

if(GARIM_ARCH STREQUAL "ARM64EC")
  return() # the ARM64EC tree exists only for the Arm64X DLL
endif()

# The spike's synthetic picture, no longer part of the filter: only its own
# test uses it.
add_library(garim_test_picture STATIC src/test_picture.cpp)
target_include_directories(garim_test_picture PUBLIC src)
garim_flags(garim_test_picture)

add_library(garim_probe_sink OBJECT probe/sink.cpp)
target_link_libraries(garim_probe_sink PUBLIC garim_camera_core)
target_include_directories(garim_probe_sink PUBLIC probe)
garim_flags(garim_probe_sink)

add_executable(garim-camera-probe probe/main.cpp)
target_link_libraries(garim-camera-probe PRIVATE garim_probe_sink garim_camera_core ${GARIM_SYSTEM_LIBS})
garim_flags(garim-camera-probe)

add_executable(load_dll tests/load_dll.cpp)
target_include_directories(load_dll PRIVATE src)
target_link_libraries(load_dll PRIVATE ${GARIM_SYSTEM_LIBS})
garim_flags(load_dll)

# The seed corpus of garim-vcam's header check (ADR-0014), replayed by
# section_check_test so both sides give each seed the same verdict.
set(GARIM_SEEDS_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../fuzz/seeds" CACHE PATH
    "fuzz/seeds of the repository")

enable_testing()
foreach(name media_types pin test_picture connect registration transport_layout
        section_check convert frame_reader frame_source filter_source)
  add_executable(${name}_test tests/${name}_test.cpp)
  target_link_libraries(${name}_test PRIVATE garim_probe_sink garim_camera_core garim_test_picture ${GARIM_SYSTEM_LIBS})
  garim_flags(${name}_test)
  add_test(NAME ${name} COMMAND ${name}_test)
endforeach()
set_tests_properties(section_check PROPERTIES
  ENVIRONMENT "GARIM_SEEDS_DIR=${GARIM_SEEDS_DIR}")
