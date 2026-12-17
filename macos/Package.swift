// swift-tools-version: 6.2

// Penguin Mail on macOS. `PenguinMailModel` holds what the windows show and
// ask, `PenguinMailUI` the views, and `PenguinMailApp` the SwiftUI app that
// scripts/build-macos-app.sh makes into Penguin Mail.app. `PenguinMailGTKHost`
// puts the views in windows beside GTK's and is linked into the `mailrs`
// binary by app/build.rs when the `native-mac` feature is on.
//
// The two `PenguinMailFFI` targets are UniFFI's bindings to `mailrs-ffi`,
// written into Generated/ by scripts/build-native-mac.sh. Run it before
// `swift build` or `swift test`.

import PackageDescription

// The Rust side, built for this Mac by scripts/build-native-mac.sh, and what
// `rustc --print native-static-libs` names for it.
let rustLibrary: [LinkerSetting] = [
    .unsafeFlags(["-L", Context.packageDirectory + "/Generated/lib"]),
    .linkedLibrary("mailrs_ffi"),
    .linkedFramework("Security"),
    .linkedFramework("SystemConfiguration"),
    .linkedFramework("CoreFoundation"),
    .linkedLibrary("iconv"),
]

let package = Package(
    name: "PenguinMail",
    platforms: [.macOS(.v26)],
    products: [
        .library(name: "PenguinMailGTKHost", type: .static, targets: ["PenguinMailGTKHost"]),
        .executable(name: "PenguinMailApp", targets: ["PenguinMailApp"]),
    ],
    targets: [
        // The C declarations of the Rust functions. Their code is in the
        // `mailrs` binary, or in libmailrs_ffi.a for the app and the tests.
        .systemLibrary(name: "PenguinMailFFIC", path: "Generated/PenguinMailFFIC"),
        .target(
            name: "PenguinMailFFI",
            dependencies: ["PenguinMailFFIC"],
            path: "Generated/PenguinMailFFI"
        ),
        // What the windows show and ask, with no views: Foundation,
        // Observation and the ffi module.
        .target(
            name: "PenguinMailModel",
            dependencies: ["PenguinMailFFI"]
        ),
        // The views. AppKit only where SwiftUI has no equivalent, in small
        // bridge types.
        .target(
            name: "PenguinMailUI",
            dependencies: ["PenguinMailModel", "PenguinMailFFI"]
        ),
        .target(
            name: "PenguinMailGTKHost",
            dependencies: ["PenguinMailUI", "PenguinMailModel", "PenguinMailFFI"]
        ),
        // The SwiftUI app: the process, its scenes and the delegate.
        .executableTarget(
            name: "PenguinMailApp",
            dependencies: ["PenguinMailUI", "PenguinMailModel", "PenguinMailFFI"],
            linkerSettings: rustLibrary
        ),
        // What the three test targets share.
        .target(
            name: "PenguinMailTestSupport",
            dependencies: ["PenguinMailFFI"],
            path: "Tests/Support"
        ),
        .testTarget(
            name: "PenguinMailModelTests",
            dependencies: ["PenguinMailModel", "PenguinMailFFI", "PenguinMailTestSupport"],
            linkerSettings: rustLibrary
        ),
        .testTarget(
            name: "PenguinMailUITests",
            dependencies: ["PenguinMailUI", "PenguinMailModel", "PenguinMailFFI", "PenguinMailTestSupport"],
            linkerSettings: rustLibrary
        ),
        .testTarget(
            name: "PenguinMailAppTests",
            dependencies: ["PenguinMailApp", "PenguinMailModel", "PenguinMailFFI", "PenguinMailTestSupport"],
            linkerSettings: rustLibrary
        ),
    ],
    swiftLanguageModes: [.v6]
)
