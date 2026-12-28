# SPDX-License-Identifier: GPL-3.0-or-later
#
# The Garim Camera extension (a Core Media I/O camera extension,
# swift-cmio.md) and the faceless container app that installs it, a
# development tool. Generates an Xcode project; scripts/build.sh is the
# entry point. No .xcodeproj is committed. Apple Silicon only (ADR-0009).

cmake_minimum_required(VERSION 3.28)
project(GarimCamera LANGUAGES Swift)

if(NOT CMAKE_GENERATOR STREQUAL "Xcode")
  message(FATAL_ERROR "platform/macos builds with the Xcode generator only (scripts/build.sh)")
endif()

include(Config/Version.cmake)
# extension-inputs: begin

# Swift 5 language mode, as OBS's extension (SWIFT_VERSION 5.0); Swift 6
# strict concurrency is a separate change. Set as the Xcode setting,
# not CMAKE_Swift_LANGUAGE_VERSION, which also adds -swift-version to
# OTHER_SWIFT_FLAGS and makes Xcode warn that the mode was overridden.
set(CMAKE_XCODE_ATTRIBUTE_SWIFT_VERSION 5.0)
set(CMAKE_XCODE_GENERATE_SCHEME ON)

set(GARIM_APP_ID me.netwalk.garim)
set(GARIM_EXTENSION_ID me.netwalk.garim.camera-extension)
# The extension's usage description as the development tool's bundle
# carries it: both of its plists (CameraExtension/Info.plist.in and
# ContainerApp/Info.plist.in) take it. macOS shows it in System Settings
# where it lists camera extensions. The host bundle's assembly
# (scripts/bundle-host.sh) replaces it in its own copy of the extension with
# the text of i18n/en/macos-extension.ftl; check-bundle.sh --i18n fails a
# host bundle that kept this sentence.
set(GARIM_SYSEXT_USAGE_DESCRIPTION "Garim Camera (development build).")

# The extension's pure logic (the neutral picture, which picture a tick
# sends, buffer acceptance, the sleep rule, the sink's waiting and ownership
# rules) and the spike's pictures and block code, which only the app's
# feeder and the tests use, are a library of its own so that XCTest can host
# it: neither a system extension nor this app can be a test host. The app
# links it too, for the fed picture and the device UID.
add_library(TestPicture STATIC
  CameraExtension/TestPicture.swift
  CameraExtension/FedPicture.swift
  CameraExtension/NeutralPicture.swift
  CameraExtension/NotRunningPicture.swift
  CameraExtension/FramePolicy.swift
  CameraExtension/SleepCheck.swift
  CameraExtension/SinkRules.swift
  CameraExtension/CameraIdentity.swift
  CameraExtension/StateLock.swift)

add_executable(CameraExtension
  CameraExtension/main.swift
  CameraExtension/ProviderSource.swift
  CameraExtension/DeviceSource.swift
  CameraExtension/StreamSource.swift
  CameraExtension/SinkStreamSource.swift
  CameraExtension/FrameStore.swift
  CameraExtension/StartSignal.swift)
target_link_libraries(CameraExtension PRIVATE TestPicture)
set_target_properties(CameraExtension PROPERTIES
  MACOSX_BUNDLE ON
  BUNDLE_EXTENSION systemextension
  XCODE_PRODUCT_TYPE com.apple.product-type.system-extension
  OUTPUT_NAME ${GARIM_EXTENSION_ID}
  MACOSX_BUNDLE_INFO_PLIST ${CMAKE_CURRENT_SOURCE_DIR}/CameraExtension/Info.plist.in
  XCODE_ATTRIBUTE_PRODUCT_BUNDLE_IDENTIFIER ${GARIM_EXTENSION_ID})
# extension-inputs: end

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

# The host bundle (ADR-0019): the cargo-built host, the ONNX Runtime library,
# the bundled models, the licences, this extension and the launch agent's
# property list (HostApp/me.netwalk.garim.camera-start.plist), assembled by
# scripts/bundle-host.sh into build/HostBundle/Garim.app and checked by
# scripts/check-bundle.sh. Unsigned; not part of the default build, so
# scripts/build.sh and the tool bundle above are unchanged. Configuring with
# both paths empty works; the script refuses empty paths when the target is
# built.
set(GARIM_HOST_EXECUTABLE "" CACHE FILEPATH "the cargo-built host (garim-app) for GarimHostBundle")
set(GARIM_ONNXRUNTIME_DIR "" CACHE PATH "a directory with libonnxruntime.dylib, LICENSE and ThirdPartyNotices.txt")
# A release's two inputs that are not built here: the licence page made from
# about.hbs, and the SOURCE.txt line "<repository URL> <tag or full commit
# id>". Both may stay empty for a development bundle; check-bundle.sh
# --release requires them. Each is passed only when set, because
# bundle-host.sh refuses an empty value.
set(GARIM_THIRD_PARTY_LICENCES "" CACHE FILEPATH "THIRD_PARTY_LICENSES.html for GarimHostBundle (check-bundle.sh --release requires it)")
set(GARIM_SOURCE "" CACHE STRING "the SOURCE.txt line of GarimHostBundle: <repository URL> <tag or full commit id>")
set(_garim_release_inputs "")
if(NOT GARIM_THIRD_PARTY_LICENCES STREQUAL "")
  list(APPEND _garim_release_inputs --third-party-licences "${GARIM_THIRD_PARTY_LICENCES}")
endif()
if(NOT GARIM_SOURCE STREQUAL "")
  list(APPEND _garim_release_inputs --source "${GARIM_SOURCE}")
endif()
# The host bundle holds the ONNX Runtime library, built for macOS 14.0;
# Garim's own Swift code is compiled for the deployment target, which may be
# lower.
set(GARIM_HOST_MINIMUM_SYSTEM_VERSION 14.0)
configure_file(HostApp/Info.plist.in HostApp/Info.plist @ONLY)
add_custom_target(GarimHostBundle
  COMMAND ${CMAKE_CURRENT_SOURCE_DIR}/scripts/bundle-host.sh
          --host "${GARIM_HOST_EXECUTABLE}"
          --runtime-dir "${GARIM_ONNXRUNTIME_DIR}"
          --extension "$<TARGET_BUNDLE_DIR:CameraExtension>"
          --plist "${CMAKE_BINARY_DIR}/HostApp/Info.plist"
          --agent "${CMAKE_CURRENT_SOURCE_DIR}/HostApp/me.netwalk.garim.camera-start.plist"
          ${_garim_release_inputs}
          --out "${CMAKE_BINARY_DIR}/HostBundle"
  DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/HostApp/me.netwalk.garim.camera-start.plist"
  VERBATIM)
add_dependencies(GarimHostBundle CameraExtension)

find_package(XCTest REQUIRED)
xctest_add_bundle(PictureTests TestPicture
  Tests/TestPictureTests.swift
  Tests/FedPictureTests.swift
  Tests/NeutralPictureTests.swift
  Tests/FramePolicyTests.swift
  Tests/NotRunningPictureTests.swift
  Tests/SleepCheckTests.swift
  Tests/SinkRulesTests.swift
  Tests/StateLockTests.swift)
# Xcode's XCTest is built for macOS 14; the test bundle never ships.
set_target_properties(PictureTests PROPERTIES XCODE_ATTRIBUTE_MACOSX_DEPLOYMENT_TARGET 14.0)
