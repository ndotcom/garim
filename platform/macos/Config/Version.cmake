# SPDX-License-Identifier: GPL-3.0-or-later
#
# The bundles' versions, from one source: `version` in the [workspace.package]
# table of the repository's Cargo.toml.
#   GARIM_MARKETING_VERSION  CFBundleShortVersionString of both bundles:
#                            x.y.z of digits, no leading zero, no suffix.
#   GARIM_BUILD_NUMBER       CFBundleVersion of both bundles. GARIM_RELEASE ON
#                            (scripts/release.sh, a fresh build directory): the
#                            version string itself, as Tauri and LuLu do.
#                            OFF (scripts/build.sh): the number passed in, one
#                            to three integers separated by periods.
# macOS compares CFBundleVersion, then CFBundleShortVersionString, on the
# replace path. Read as scripts/workspace-version.sh reads it; both are run
# on the same manifests by scripts/tests/version-test.sh. 0.0.0 is accepted
# here; release.sh's signed path refuses it.
# GARIM_WORKSPACE_MANIFEST is the test's seam; no build script sets it.

if(NOT DEFINED GARIM_WORKSPACE_MANIFEST)
  set(GARIM_WORKSPACE_MANIFEST "${CMAKE_CURRENT_LIST_DIR}/../../../Cargo.toml")
endif()
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${GARIM_WORKSPACE_MANIFEST}")

# Only table headers and `version` lines (a comment line never matches).
# file(STRINGS) returns a list, so a ';' would split a line: refused.
set(_garim_wanted "^[ \t]*(\\[|version[ \t]*=)")
file(STRINGS "${GARIM_WORKSPACE_MANIFEST}" _garim_lines REGEX "${_garim_wanted}" ENCODING UTF-8)
file(STRINGS "${GARIM_WORKSPACE_MANIFEST}" _garim_split REGEX "${_garim_wanted}[^;]*;" ENCODING UTF-8)
if(_garim_split)
  message(FATAL_ERROR "${GARIM_WORKSPACE_MANIFEST}: a table header or a version line holds ';'")
endif()

set(_garim_inside FALSE)
set(GARIM_MARKETING_VERSION "")
foreach(_garim_line IN LISTS _garim_lines)
  string(REGEX REPLACE "\r$" "" _garim_line "${_garim_line}")
  if(_garim_line MATCHES "^[ \t]*\\[")
    if(_garim_inside)
      break()
    endif()
    if(_garim_line MATCHES "^[ \t]*\\[[ \t]*workspace\\.package[ \t]*\\][ \t]*(#.*)?$")
      set(_garim_inside TRUE)
    endif()
  elseif(_garim_inside)
    if(_garim_line MATCHES "^[ \t]*version[ \t]*=[ \t]*\"([^\"]*)\"[ \t]*(#.*)?$")
      set(GARIM_MARKETING_VERSION "${CMAKE_MATCH_1}")
    else()
      set(GARIM_MARKETING_VERSION "<unreadable line>")
    endif()
    break()
  endif()
endforeach()
if(NOT GARIM_MARKETING_VERSION MATCHES "^(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)$")
  message(FATAL_ERROR "${GARIM_WORKSPACE_MANIFEST}: [workspace.package] needs version = \"x.y.z\" of digits with no suffix; got '${GARIM_MARKETING_VERSION}'")
endif()

option(GARIM_RELEASE "scripts/release.sh: CFBundleVersion is the version string" OFF)
set(GARIM_BUILD_NUMBER "" CACHE STRING "CFBundleVersion of both bundles when GARIM_RELEASE is OFF (scripts/build.sh)")
if(GARIM_RELEASE)
  if(NOT GARIM_BUILD_NUMBER STREQUAL "")
    message(FATAL_ERROR "GARIM_RELEASE is ON and GARIM_BUILD_NUMBER is '${GARIM_BUILD_NUMBER}': configure a release in a fresh build directory (scripts/release.sh)")
  endif()
  set(GARIM_BUILD_NUMBER "${GARIM_MARKETING_VERSION}")   # shadows the empty cache entry
elseif(NOT GARIM_BUILD_NUMBER MATCHES "^[0-9]+(\\.[0-9]+)?(\\.[0-9]+)?$")
  message(FATAL_ERROR "GARIM_BUILD_NUMBER must be one to three integers separated by periods, got '${GARIM_BUILD_NUMBER}'; use scripts/build.sh")
endif()
