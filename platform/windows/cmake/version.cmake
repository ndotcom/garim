# SPDX-License-Identifier: GPL-3.0-or-later
#
# Garim's version for the filters' version resource: `version` in the
# [workspace.package] table of the repository's Cargo.toml, read as
# platform/macos/Config/Version.cmake reads it. The version must be exactly
# three numbers from 0 to 65535 joined by dots, with no leading zero and no
# suffix: the rule garim-app's build applies to the host's version resource
# (crates/garim-app/build_version_res.rs, parse_version), since each number
# becomes one 16-bit part of the binary version.
#
#   garim_workspace_version(<out_var> <cargo_toml>)
#
# Run as a script it prints the version alone on standard output, for the
# tests that hold it equal to the PowerShell scripts' reader:
#   cmake -DCARGO_TOML=<Cargo.toml> -P cmake/version.cmake

function(garim_workspace_version out_var cargo_toml)
  # Only table headers and `version` lines (a comment line never matches).
  # file(STRINGS) returns a list, so a ';' would split a line: refused.
  set(wanted "^[ \t]*(\\[|version[ \t]*=)")
  file(STRINGS "${cargo_toml}" lines REGEX "${wanted}" ENCODING UTF-8)
  file(STRINGS "${cargo_toml}" split REGEX "${wanted}[^;]*;" ENCODING UTF-8)
  if(split)
    message(FATAL_ERROR "${cargo_toml}: a table header or a version line holds ';'")
  endif()

  set(inside FALSE)
  set(version "")
  foreach(line IN LISTS lines)
    string(REGEX REPLACE "\r$" "" line "${line}")
    if(line MATCHES "^[ \t]*\\[")
      if(inside)
        break()
      endif()
      if(line MATCHES "^[ \t]*\\[[ \t]*workspace\\.package[ \t]*\\][ \t]*(#.*)?$")
        set(inside TRUE)
      endif()
    elseif(inside)
      if(line MATCHES "^[ \t]*version[ \t]*=[ \t]*\"([^\"]*)\"[ \t]*(#.*)?$")
        set(version "${CMAKE_MATCH_1}")
      else()
        set(version "<unreadable line>")
      endif()
      break()
    endif()
  endforeach()

  set(valid FALSE)
  if(version MATCHES "^(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)$")
    set(valid TRUE)
    # The length first: a number too long for CMake's integers would not
    # compare as one.
    foreach(part "${CMAKE_MATCH_1}" "${CMAKE_MATCH_2}" "${CMAKE_MATCH_3}")
      string(LENGTH "${part}" digits)
      if(digits GREATER 5 OR part GREATER 65535)
        set(valid FALSE)
      endif()
    endforeach()
  endif()
  if(NOT valid)
    message(FATAL_ERROR "${cargo_toml}: [workspace.package] needs version = \"x.y.z\", three numbers from 0 to 65535 with no leading zero and no suffix; got '${version}'")
  endif()
  set(${out_var} "${version}" PARENT_SCOPE)
endfunction()

if(CMAKE_SCRIPT_MODE_FILE STREQUAL CMAKE_CURRENT_LIST_FILE)
  if(NOT DEFINED CARGO_TOML)
    message(FATAL_ERROR "usage: cmake -DCARGO_TOML=<Cargo.toml> -P ${CMAKE_CURRENT_LIST_FILE}")
  endif()
  file(TO_CMAKE_PATH "${CARGO_TOML}" garim_manifest)
  garim_workspace_version(garim_version "${garim_manifest}")
  # message() writes to standard error, which Windows PowerShell 5.1 turns
  # into an error record; echo writes to standard output.
  execute_process(COMMAND "${CMAKE_COMMAND}" -E echo "${garim_version}")
endif()
