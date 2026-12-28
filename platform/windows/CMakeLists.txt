# SPDX-License-Identifier: GPL-3.0-or-later
#
# Garim Camera for Windows: the DirectShow source filter that reads the
# host's frames section (ADR-0021), its test program and its unit tests. One
# tree per architecture; scripts/build.ps1 configures them. The Arm64X image
# takes two trees (ARM64, then ARM64EC), see cmake/arm64x.cmake.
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

# Garim's version, for the filters' version resource: x.y.z as text and as
# the four numbers x,y,z,0. A change of Cargo.toml configures the tree again.
include(cmake/version.cmake)
set(garim_cargo_toml "${CMAKE_CURRENT_SOURCE_DIR}/../../Cargo.toml")
garim_workspace_version(GARIM_VERSION_TEXT "${garim_cargo_toml}")
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${garim_cargo_toml}")
string(REPLACE "." "," GARIM_VERSION_COMMAS "${GARIM_VERSION_TEXT},0")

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
  src/host_start.cpp
  src/media_types.cpp
  src/module.cpp
  src/reader_record.cpp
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

# Resource scripts: the filters' version resource below, and the test
# holders' further down. Enabled here, before the ARM64EC tree returns.
enable_language(RC)
add_library(garim-camera SHARED $<TARGET_OBJECTS:garim_camera_core> src/garim-camera.def)
set_target_properties(garim-camera PROPERTIES OUTPUT_NAME "garim-camera-${garim_suffix}")
target_link_libraries(garim-camera PRIVATE ${GARIM_SYSTEM_LIBS})
garim_flags(garim-camera)
# The filters' import check (Get-FilterImportProblems in scripts/package.ps1)
# rests on the linker dropping unreferenced functions. The option is stated
# for every configuration but takes effect only where functions are packaged
# separately (/Gy, which /O2 gives): the Release build that
# scripts/build.ps1 builds by default and CI builds and checks. A Debug link
# keeps the step's code, and the rule refuses such a filter. arm64x.cmake's
# link of the Arm64X image is this target.
target_link_options(garim-camera PRIVATE /OPT:REF)

# The version resource: product, maker, copyright line and version
# (src/garim-camera.rc.in), added to the DLL as OBS Studio adds its virtual
# camera module's (obsproject/obs-studio,
# plugins/win-dshow/virtualcam-module/CMakeLists.txt at 4ab64d00 (L77,
# L81)). The ARM64 tree's DLL is given none: it ships nowhere, and the
# Arm64X image is linked in the ARM64EC tree, so it carries exactly that
# tree's resource.
if(NOT BUILD_AS_ARM64X STREQUAL "ARM64")
  set(GARIM_FILTER_NAME "garim-camera-${garim_suffix}")
  set(GARIM_FILTER_FILE "${GARIM_FILTER_NAME}.dll")
  configure_file(src/garim-camera.rc.in "${CMAKE_CURRENT_BINARY_DIR}/garim-camera.rc" @ONLY)
  target_sources(garim-camera PRIVATE "${CMAKE_CURRENT_BINARY_DIR}/garim-camera.rc")
endif() # NOT BUILD_AS_ARM64X STREQUAL "ARM64"

include(cmake/arm64x.cmake)

if(GARIM_ARCH STREQUAL "ARM64EC")
  return() # the ARM64EC tree exists only for the Arm64X DLL
endif()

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

# A COM server that registers nothing, for the installer's tests: staged as
# the native filter, it shows that Setup reads the registration back.
add_library(registers_nothing SHARED tests/registers_nothing.cpp src/garim-camera.def)
garim_flags(registers_nothing)

# A program that holds an installed file, for the installer's in-use tests:
# one source, three images (a version resource naming it, one whose
# description is a space, and none, so it can stand in for the host). RC is
# enabled above, with the filter.
add_executable(garim-test-holder tests/holder.cpp tests/holder.rc)
add_executable(garim-test-holder-blank tests/holder.cpp tests/holder.rc)
target_compile_definitions(garim-test-holder-blank PRIVATE GARIM_HOLDER_BLANK)
add_executable(garim-test-holder-bare tests/holder.cpp)
foreach(holder garim-test-holder garim-test-holder-blank garim-test-holder-bare)
  garim_flags(${holder})
endforeach()

# Garim's host in the installer's tests of the update mode: staged as the
# host, it makes the event Setup sets and records how Setup started it
# again. It imports from kernel32 and advapi32 alone.
add_executable(garim-update-stand-in tests/update_stand_in.cpp)
garim_flags(garim-update-stand-in)

# The seed corpus of garim-vcam's header check (ADR-0014), replayed by
# section_check_test so both sides give each seed the same verdict.
set(GARIM_SEEDS_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../fuzz/seeds" CACHE PATH
    "fuzz/seeds of the repository")

enable_testing()
foreach(name media_types pin connect registration transport_layout
        section_check convert frame_reader frame_source reader_record
        host_start)
  add_executable(${name}_test tests/${name}_test.cpp)
  target_link_libraries(${name}_test PRIVATE garim_probe_sink garim_camera_core ${GARIM_SYSTEM_LIBS})
  garim_flags(${name}_test)
  add_test(NAME ${name} COMMAND ${name}_test)
endforeach()
# convert_test pins the embedded picture's SHA-256 with the system's CNG.
target_link_libraries(convert_test PRIVATE bcrypt)
set_tests_properties(section_check PROPERTIES
  ENVIRONMENT "GARIM_SEEDS_DIR=${GARIM_SEEDS_DIR}")
# A watchdog: connect_test asks the pin from inside the allocator's Commit,
# which hangs if QueryAccept takes a lock Pause holds.
set_tests_properties(connect PROPERTIES TIMEOUT 60)

# Starting the host: start_child is the host host_start_test starts (it
# imports kernel32 alone, so it can start on winsta0\Default from session 0),
# start_job_helper calls start() from inside a job the test makes, and
# garim-start-probe is a DLL with the filter's code that runs the product's
# whole read with a DLL's module path (one export, no .def, no
# registration; its name does not begin garim-camera-, so the filters'
# checks do not take it for a filter). Their file names reach the test by
# compile definitions; it finds them beside its own image.
add_executable(start_child tests/start_child.cpp)
garim_flags(start_child)
add_executable(start_job_helper tests/start_job_helper.cpp)
target_link_libraries(start_job_helper PRIVATE garim_camera_core ${GARIM_SYSTEM_LIBS})
garim_flags(start_job_helper)
add_library(garim-start-probe SHARED tests/start_probe.cpp)
target_link_libraries(garim-start-probe PRIVATE garim_camera_core ${GARIM_SYSTEM_LIBS})
garim_flags(garim-start-probe)
add_dependencies(host_start_test start_child start_job_helper garim-start-probe)
target_link_libraries(host_start_test PRIVATE userenv)
target_compile_definitions(host_start_test PRIVATE
  "GARIM_START_CHILD=\"$<TARGET_FILE_NAME:start_child>\""
  "GARIM_START_JOB_HELPER=\"$<TARGET_FILE_NAME:start_job_helper>\""
  "GARIM_START_PROBE=\"$<TARGET_FILE_NAME:garim-start-probe>\"")
# A child that never reports must not hold the job.
set_tests_properties(host_start PROPERTIES TIMEOUT 120)
