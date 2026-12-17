# SPDX-License-Identifier: GPL-3.0-or-later
#
# The bundles' versions. The app's come from `version` in the
# [workspace.package] table of the repository's Cargo.toml; the camera
# extension's from its own file, CameraExtension/VERSION (ADR-0019,
# amendment of 2026-12-16), which is raised only when what is built into
# the extension changes (scripts/tests/extension-version-test.sh).
#   GARIM_MARKETING_VERSION  CFBundleShortVersionString of the app:
#                            x.y.z of digits, no leading zero, no suffix.
#   GARIM_BUILD_NUMBER       CFBundleVersion of the app. GARIM_RELEASE ON
#                            (scripts/release.sh, a fresh build directory): the
#                            version string itself, as Tauri and LuLu do.
#                            OFF (scripts/build.sh): the number passed in, one
#                            to three integers separated by periods, never
#                            the workspace version itself (such a development
#                            bundle would read as a release bundle) nor the
#                            extension's (its extension would equal a
#                            release's).
#   GARIM_EXTENSION_MARKETING_VERSION  CFBundleShortVersionString of the
#                            extension: the `version` of CameraExtension/VERSION.
#   GARIM_EXTENSION_BUILD_NUMBER       CFBundleVersion of the extension: that
#                            version with GARIM_RELEASE ON, GARIM_BUILD_NUMBER
#                            OFF, so that every development build replaces
#                            the one installed before it.
#
#                   app short   app CFBundleVersion  ext. short   ext. CFBundleVersion
#   release (ON)    workspace   workspace            extension's  extension's
#   development     workspace   build number         extension's  build number
#
# On the replace path the system decides by the installed copy's two
# version identifiers against the bundle's; equal, the installed copy is
# kept (ADR-0012, amendment of 2026-12-16).
# The workspace version is read as scripts/workspace-version.sh reads it, the
# VERSION file as scripts/extension-version.sh reads it; each pair is run on
# the same files by scripts/tests/version-test.sh. 0.0.0 is accepted here;
# release.sh's signed path refuses it.
# GARIM_WORKSPACE_MANIFEST and GARIM_EXTENSION_VERSION_FILE are the test's
# seams; no build script sets them.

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

if(NOT DEFINED GARIM_EXTENSION_VERSION_FILE)
  set(GARIM_EXTENSION_VERSION_FILE "${CMAKE_CURRENT_LIST_DIR}/../CameraExtension/VERSION")
endif()
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${GARIM_EXTENSION_VERSION_FILE}")
# Exactly `version = x.y.z`, then `inputs = <64 lower-case hex digits>`,
# then `profile-expires = YYYY-MM-DD` (read for its shape only; nothing here
# uses it); file(STRINGS) keeps blank lines as empty entries, so they count,
# and drops a CR before the newline; a ';' would split a line: refused.
if(NOT EXISTS "${GARIM_EXTENSION_VERSION_FILE}" OR IS_DIRECTORY "${GARIM_EXTENSION_VERSION_FILE}")
  message(FATAL_ERROR "${GARIM_EXTENSION_VERSION_FILE}: cannot be read")
endif()
file(STRINGS "${GARIM_EXTENSION_VERSION_FILE}" _garim_lines ENCODING UTF-8)
file(STRINGS "${GARIM_EXTENSION_VERSION_FILE}" _garim_split REGEX ";" ENCODING UTF-8)
if(_garim_split)
  message(FATAL_ERROR "${GARIM_EXTENSION_VERSION_FILE}: a line holds ';'")
endif()
list(LENGTH _garim_lines _garim_count)
if(NOT _garim_count EQUAL 3)
  message(FATAL_ERROR "${GARIM_EXTENSION_VERSION_FILE}: has ${_garim_count} lines; it must be exactly 'version = x.y.z', then 'inputs = <64 hex digits>', then 'profile-expires = YYYY-MM-DD'")
endif()
list(GET _garim_lines 0 _garim_version_line)
list(GET _garim_lines 1 _garim_inputs_line)
list(GET _garim_lines 2 _garim_expires_line)
string(REGEX REPLACE "\r$" "" _garim_version_line "${_garim_version_line}")
string(REGEX REPLACE "\r$" "" _garim_inputs_line "${_garim_inputs_line}")
string(REGEX REPLACE "\r$" "" _garim_expires_line "${_garim_expires_line}")
if(NOT _garim_version_line MATCHES "^version = ((0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*))$")
  message(FATAL_ERROR "${GARIM_EXTENSION_VERSION_FILE}: its first line must be 'version = x.y.z' of digits with no leading zero and no suffix; got '${_garim_version_line}'")
endif()
set(GARIM_EXTENSION_MARKETING_VERSION "${CMAKE_MATCH_1}")
if(NOT _garim_inputs_line MATCHES "^inputs = [0-9a-f]+$")
  message(FATAL_ERROR "${GARIM_EXTENSION_VERSION_FILE}: its second line must be 'inputs = <64 lower-case hex digits>'; got '${_garim_inputs_line}'")
endif()
string(LENGTH "${_garim_inputs_line}" _garim_length)
if(NOT _garim_length EQUAL 73)   # "inputs = " and 64 digits
  message(FATAL_ERROR "${GARIM_EXTENSION_VERSION_FILE}: inputs must be 64 lower-case hex digits; got '${_garim_inputs_line}'")
endif()
# CMake's regular expressions have no {n}.
if(NOT _garim_expires_line MATCHES "^profile-expires = [0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$")
  message(FATAL_ERROR "${GARIM_EXTENSION_VERSION_FILE}: its third line must be 'profile-expires = YYYY-MM-DD'; got '${_garim_expires_line}'")
endif()

option(GARIM_RELEASE "scripts/release.sh: CFBundleVersion is the version string" OFF)
set(GARIM_BUILD_NUMBER "" CACHE STRING "CFBundleVersion of the app (and of the extension) when GARIM_RELEASE is OFF (scripts/build.sh)")
if(GARIM_RELEASE)
  if(NOT GARIM_BUILD_NUMBER STREQUAL "")
    message(FATAL_ERROR "GARIM_RELEASE is ON and GARIM_BUILD_NUMBER is '${GARIM_BUILD_NUMBER}': configure a release in a fresh build directory (scripts/release.sh)")
  endif()
  set(GARIM_BUILD_NUMBER "${GARIM_MARKETING_VERSION}")   # shadows the empty cache entry
elseif(NOT GARIM_BUILD_NUMBER MATCHES "^[0-9]+(\\.[0-9]+)?(\\.[0-9]+)?$")
  message(FATAL_ERROR "GARIM_BUILD_NUMBER must be one to three integers separated by periods, got '${GARIM_BUILD_NUMBER}'; use scripts/build.sh")
elseif(GARIM_BUILD_NUMBER STREQUAL GARIM_MARKETING_VERSION)
  message(FATAL_ERROR "GARIM_BUILD_NUMBER '${GARIM_BUILD_NUMBER}' is the workspace version: such a development bundle would read as a release bundle; use scripts/build.sh")
elseif(GARIM_BUILD_NUMBER STREQUAL GARIM_EXTENSION_MARKETING_VERSION)
  message(FATAL_ERROR "GARIM_BUILD_NUMBER '${GARIM_BUILD_NUMBER}' is the extension's version: such a development extension would equal a release's; use scripts/build.sh")
endif()
if(GARIM_RELEASE)
  set(GARIM_EXTENSION_BUILD_NUMBER "${GARIM_EXTENSION_MARKETING_VERSION}")
else()
  set(GARIM_EXTENSION_BUILD_NUMBER "${GARIM_BUILD_NUMBER}")
endif()
