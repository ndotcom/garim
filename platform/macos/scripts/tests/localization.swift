// SPDX-License-Identifier: GPL-3.0-or-later
//
// For check-bundle-contents-test.sh: which of a bundle's localisations CoreFoundation
// picks for a few system languages, and the camera usage description that
// localisation's InfoPlist.strings holds. The preferences are passed in, so
// the result does not depend on this machine's languages, and no preference
// is written.
//
// usage: xcrun swift localization.swift <Garim.app>
// Prints "<preference>\t<localisation>\t<text>" per preference; exit 1 when
// a step fails, 64 for bad usage.

import CoreFoundation
import Foundation

let preferences = ["ko-KR", "ko", "en-US", "de-DE", "de-AT", "qaa"]

func failure(_ message: String) -> Never {
    FileHandle.standardError.write(Data("localization.swift: \(message)\n".utf8))
    exit(1)
}

func usageDescription(in bundle: CFBundle, for localization: String) -> String {
    guard
        let url = CFBundleCopyResourceURLForLocalization(
            bundle, "InfoPlist" as CFString, "strings" as CFString, nil, localization as CFString)
    else { failure("no InfoPlist.strings for \(localization)") }
    guard
        let data = try? Data(contentsOf: url as URL),
        let strings = try? PropertyListSerialization.propertyList(from: data, format: nil)
            as? [String: String],
        let text = strings["NSCameraUsageDescription"]
    else { failure("\(localization)'s InfoPlist.strings has no NSCameraUsageDescription") }
    return text
}

guard CommandLine.arguments.count == 2 else {
    FileHandle.standardError.write(Data("usage: localization.swift <Garim.app>\n".utf8))
    exit(64)
}
let bundleURL = URL(fileURLWithPath: CommandLine.arguments[1]) as CFURL
guard let bundle = CFBundleCreate(kCFAllocatorDefault, bundleURL) else {
    failure("not a bundle: \(CommandLine.arguments[1])")
}
let localizations = CFBundleCopyBundleLocalizations(bundle)
for preference in preferences {
    guard
        let chosen = CFBundleCopyLocalizationsForPreferences(
            localizations, [preference] as CFArray) as? [String],
        let localization = chosen.first
    else { failure("no localisation chosen for \(preference)") }
    print("\(preference)\t\(localization)\t\(usageDescription(in: bundle, for: localization))")
}
