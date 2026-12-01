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
# Spike part 2 only (branch spike/vcam-win-part2): which row of the identity
# table in src/identity.h the tree is built with (0 is part 1's camera), and
# whether the filter starts the measurement stubs (src/spike_start.cpp).
set(GARIM_VARIANT 0 CACHE STRING "identity row 0-3 (src/identity.h)")
if(NOT GARIM_VARIANT MATCHES "^[0-3]$")
  message(FATAL_ERROR "GARIM_VARIANT must be 0, 1, 2 or 3")
endif()
option(GARIM_SPIKE_START "the filter starts the measurement stubs when it runs" OFF)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
# The CRT is linked statically: nothing to install into another
# application's process, and both halves of Arm64X use the same CRT.
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")

function(garim_flags target)
  target_compile_options(${target} PRIVATE /W4 /WX /permissive- /utf-8 /EHsc /guard:cf)
  target_compile_definitions(${target} PRIVATE WIN32_LEAN_AND_MEAN NOMINMAX UNICODE _UNICODE
    GARIM_VARIANT=${GARIM_VARIANT})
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
  src/enums.cpp
  src/filter.cpp
  src/media_types.cpp
  src/module.cpp
  src/registration.cpp
  src/test_picture.cpp
)
target_include_directories(garim_camera_core PUBLIC src)
garim_flags(garim_camera_core)

# The stub's exit-code format and the self-measurement, shared by the stub,
# the probe, the tests and (in -start trees) the filter.
add_library(garim_spike_result OBJECT src/spike_result.cpp)
target_include_directories(garim_spike_result PUBLIC src)
garim_flags(garim_spike_result)

if(GARIM_SPIKE_START)
  target_sources(garim_camera_core PRIVATE src/spike_start.cpp)
  target_compile_definitions(garim_camera_core PRIVATE GARIM_SPIKE_START)
endif()

string(TOLOWER "${GARIM_ARCH}" garim_suffix)
if(garim_suffix STREQUAL "win32")
  set(garim_suffix "x86")
elseif(BUILD_AS_ARM64X STREQUAL "ARM64EC")
  set(garim_suffix "arm64x")
endif()

add_library(garim-camera SHARED $<TARGET_OBJECTS:garim_camera_core> src/garim-camera.def)
if(GARIM_SPIKE_START)
  target_sources(garim-camera PRIVATE $<TARGET_OBJECTS:garim_spike_result>)
endif()
set_target_properties(garim-camera PROPERTIES OUTPUT_NAME "garim-camera-${garim_suffix}")
target_link_libraries(garim-camera PRIVATE ${GARIM_SYSTEM_LIBS})
garim_flags(garim-camera)

include(cmake/arm64x.cmake)

if(GARIM_ARCH STREQUAL "ARM64EC")
  return() # the ARM64EC tree exists only for the Arm64X DLL
endif()

add_library(garim_probe_sink OBJECT probe/sink.cpp)
target_link_libraries(garim_probe_sink PUBLIC garim_camera_core)
target_include_directories(garim_probe_sink PUBLIC probe)
garim_flags(garim_probe_sink)

add_executable(garim-camera-probe probe/main.cpp probe/spike_modes.cpp)
target_link_libraries(garim-camera-probe PRIVATE garim_probe_sink garim_camera_core garim_spike_result ${GARIM_SYSTEM_LIBS})
garim_flags(garim-camera-probe)

add_executable(load_dll tests/load_dll.cpp)
target_include_directories(load_dll PRIVATE src)
target_link_libraries(load_dll PRIVATE ${GARIM_SYSTEM_LIBS})
garim_flags(load_dll)

# The stub the -start filter runs: a Windows-subsystem program, as the host
# will be (a tray application), so no console is made for it.
if(GARIM_SPIKE_START)
  add_executable(garim-spike-stub WIN32 stub/main.cpp)
  target_link_libraries(garim-spike-stub PRIVATE garim_spike_result advapi32)
  garim_flags(garim-spike-stub)
endif()

enable_testing()
foreach(name media_types pin test_picture connect registration identity spike_result)
  add_executable(${name}_test tests/${name}_test.cpp)
  target_link_libraries(${name}_test PRIVATE garim_probe_sink garim_camera_core garim_spike_result ${GARIM_SYSTEM_LIBS})
  garim_flags(${name}_test)
  add_test(NAME ${name} COMMAND ${name}_test)
endforeach()
if(GARIM_SPIKE_START)
  add_executable(spike_start_test tests/spike_start_test.cpp)
  target_link_libraries(spike_start_test PRIVATE garim_camera_core garim_spike_result ${GARIM_SYSTEM_LIBS})
  garim_flags(spike_start_test)
  add_test(NAME spike_start COMMAND spike_start_test)
endif()
