# SPDX-License-Identifier: GPL-3.0-or-later
#
# Spike S1: the Garim Camera extension (a Core Media I/O camera extension,
# swift-cmio.md) and the faceless container app that installs it. Generates
# an Xcode project; scripts/build.sh is the entry point. No .xcodeproj is
# committed. Apple Silicon only (ADR-0009).

cmake_minimum_required(VERSION 3.28)
project(GarimCamera LANGUAGES Swift)

if(NOT CMAKE_GENERATOR STREQUAL "Xcode")
  message(FATAL_ERROR "platform/macos builds with the Xcode generator only (scripts/build.sh)")
endif()

include(Config/Version.cmake)

# Swift 5 language mode, as OBS's extension (SWIFT_VERSION 5.0); Swift 6
# strict concurrency is not taken on in a spike. Set as the Xcode setting,
# not CMAKE_Swift_LANGUAGE_VERSION, which also adds -swift-version to
# OTHER_SWIFT_FLAGS and makes Xcode warn that the mode was overridden.
set(CMAKE_XCODE_ATTRIBUTE_SWIFT_VERSION 5.0)
set(CMAKE_XCODE_GENERATE_SCHEME ON)

set(GARIM_APP_ID me.netwalk.garim)
set(GARIM_EXTENSION_ID me.netwalk.garim.camera-extension)
# The one string macOS shows the user about the extension (in the approval
# prompt and System Settings). A development string of the spike.
set(GARIM_SYSEXT_USAGE_DESCRIPTION "Garim Camera shows a test picture.")

# The extension's pure logic (the pictures, the block code, which picture a
# tick sends, buffer acceptance, delay statistics, the sleep rule, the
# counters, the sink's waiting and ownership rules) is a library of its own
# so that XCTest can host it: neither a system extension nor this app can be
# a test host. The app links it too,
# for the fed picture and the device UID.
add_library(TestPicture STATIC
  CameraExtension/TestPicture.swift
  CameraExtension/FedPicture.swift
  CameraExtension/FramePolicy.swift
  CameraExtension/SleepCheck.swift
  CameraExtension/Counters.swift
  CameraExtension/SinkRules.swift
  CameraExtension/CameraIdentity.swift)

add_executable(CameraExtension
  CameraExtension/main.swift
  CameraExtension/ProviderSource.swift
  CameraExtension/DeviceSource.swift
  CameraExtension/StreamSource.swift
  CameraExtension/SinkStreamSource.swift
  CameraExtension/FrameStore.swift)
target_link_libraries(CameraExtension PRIVATE TestPicture)
set_target_properties(CameraExtension PROPERTIES
  MACOSX_BUNDLE ON
  BUNDLE_EXTENSION systemextension
  XCODE_PRODUCT_TYPE com.apple.product-type.system-extension
  OUTPUT_NAME ${GARIM_EXTENSION_ID}
  MACOSX_BUNDLE_INFO_PLIST ${CMAKE_CURRENT_SOURCE_DIR}/CameraExtension/Info.plist.in
  XCODE_ATTRIBUTE_PRODUCT_BUNDLE_IDENTIFIER ${GARIM_EXTENSION_ID})

add_executable(Garim MACOSX_BUNDLE
  ContainerApp/main.swift
  ContainerApp/ExtensionRequest.swift
  ContainerApp/Feeder.swift)
add_dependencies(Garim CameraExtension)
target_link_libraries(Garim PRIVATE TestPicture)
set_target_properties(Garim PROPERTIES
  MACOSX_BUNDLE_INFO_PLIST ${CMAKE_CURRENT_SOURCE_DIR}/ContainerApp/Info.plist.in
  XCODE_ATTRIBUTE_PRODUCT_BUNDLE_IDENTIFIER ${GARIM_APP_ID}
  # macOS looks for system extensions in Contents/Library/SystemExtensions;
  # the path is relative to the PlugIns directory Xcode embeds into.
  XCODE_EMBED_PLUGINS CameraExtension
  XCODE_EMBED_PLUGINS_PATH ../Library/SystemExtensions)

# Spike of ADR-0012 rule 2 (branch spike/b1-host-start, never merged): a
# command-line launchd agent, see spike/README.md. Garim depends on it so
# that scripts/build.sh, which builds the Garim scheme only, produces it
# too (build/Release/HostStartAgent); it is not embedded in the app.
add_executable(HostStartAgent spike/HostStartAgent/main.swift)
add_dependencies(Garim HostStartAgent)

find_package(XCTest REQUIRED)
xctest_add_bundle(PictureTests TestPicture
  Tests/TestPictureTests.swift
  Tests/FedPictureTests.swift
  Tests/FramePolicyTests.swift
  Tests/SleepCheckTests.swift
  Tests/CountersTests.swift
  Tests/SinkRulesTests.swift)
# Xcode's XCTest is built for macOS 14; the test bundle never ships.
set_target_properties(PictureTests PROPERTIES XCODE_ATTRIBUTE_MACOSX_DEPLOYMENT_TARGET 14.0)
