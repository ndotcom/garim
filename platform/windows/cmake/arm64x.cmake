# SPDX-License-Identifier: GPL-3.0-or-later
#
# The Arm64X image garim-camera-arm64x.dll: ARM64 code for native processes
# and ARM64EC code for emulated x64 processes in one DLL, so one registration
# serves both (ADR-0009). Written from Microsoft's documented steps, "Building
# an Arm64X DLL with CMake" (https://learn.microsoft.com/en-us/windows/arm/
# arm64x-build): "First, build the project targeting Arm64 to generate the
# Arm64 linker inputs. Then, build the project again targeting Arm64EC,
# combining the Arm64 and Arm64EC inputs." Unlike the page's snippet, the
# response file lives in the ARM64 build tree, not the source tree.
#
# ARM64 tree (BUILD_AS_ARM64X=ARM64): the DLL's link writes every input with
# its full path to build/arm64/repros/garim-camera.rsp (/LINKREPROFULLPATHRSP,
# linker of Visual Studio 17.11 or later).
# ARM64EC tree (BUILD_AS_ARM64X=ARM64EC, GARIM_ARM64_REPRO_DIR set): adds the
# ARM64 objects and libraries from that file, the ARM64 export definitions as
# /defArm64Native, and links with /machine:arm64x. Configure it only after
# the ARM64 tree has been built.

if(BUILD_AS_ARM64X STREQUAL "ARM64")
  file(MAKE_DIRECTORY "${CMAKE_BINARY_DIR}/repros")
  target_link_options(garim-camera PRIVATE
    "/LINKREPROFULLPATHRSP:${CMAKE_BINARY_DIR}/repros/garim-camera.rsp")
elseif(BUILD_AS_ARM64X STREQUAL "ARM64EC")
  set(garim_rsp "${GARIM_ARM64_REPRO_DIR}/garim-camera.rsp")
  if(NOT EXISTS "${garim_rsp}")
    message(FATAL_ERROR "${garim_rsp} is missing: build the ARM64 tree first (scripts/build.ps1 -Arch arm64x does)")
  endif()
  set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${garim_rsp}")
  file(STRINGS "${garim_rsp}" garim_rsp_lines)
  set(garim_arm64_objects "")
  set(garim_arm64_libs "")
  set(garim_arm64_def "")
  foreach(line IN LISTS garim_rsp_lines)
    string(REGEX REPLACE "^\"(.*)\"$" "\\1" item "${line}")
    if(item MATCHES "\\.obj$")
      list(APPEND garim_arm64_objects "${item}")
    elseif(item MATCHES "\\.lib$")
      list(APPEND garim_arm64_libs "${item}")
    elseif(item MATCHES "^/def:(.+)$")
      set(garim_arm64_def "/defArm64Native:${CMAKE_MATCH_1}")
    endif()
  endforeach()
  if(garim_arm64_objects STREQUAL "" OR garim_arm64_def STREQUAL "")
    message(FATAL_ERROR "${garim_rsp} lists no objects or no /def")
  endif()
  target_sources(garim-camera PRIVATE ${garim_arm64_objects})
  target_link_options(garim-camera PRIVATE /machine:arm64x "${garim_arm64_def}" ${garim_arm64_libs})
endif()
