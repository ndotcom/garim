# SPDX-License-Identifier: GPL-3.0-or-later
#
# The spike's version. CFBundleVersion is the build number passed to
# scripts/build.sh, so every signed build is newer than the one installed
# and macOS takes the replace path (OSSystemExtensionRequest compares
# CFBundleVersion, then CFBundleShortVersionString).

set(GARIM_MARKETING_VERSION 0.0.1)

set(GARIM_BUILD_NUMBER "" CACHE STRING "CFBundleVersion of both bundles (digits only)")
if(NOT GARIM_BUILD_NUMBER MATCHES "^[0-9]+$")
  message(FATAL_ERROR "GARIM_BUILD_NUMBER must be digits, got '${GARIM_BUILD_NUMBER}'; use scripts/build.sh")
endif()
