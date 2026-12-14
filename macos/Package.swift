// swift-tools-version: 6.2

// The SwiftUI windows of Penguin Mail on macOS. `PenguinMailUI` holds the
// views and knows nothing of its host; `PenguinMailGTKHost` puts them in
// windows beside GTK's and is linked into the `mailrs` binary by
// app/build.rs when the `native-mac` feature is on.
//
// The two `PenguinMailFFI` targets are UniFFI's bindings to `mailrs-ffi`,
// written into Generated/ by scripts/build-native-mac.sh. Run it before
// `swift build` or `swift test`.

import PackageDescription

let package = Package(
    name: "PenguinMail",
    platforms: [.macOS(.v26)],
    products: [
        .library(name: "PenguinMailGTKHost", type: .static, targets: ["PenguinMailGTKHost"]),
    ],
    targets: [
        // The C declarations of the Rust functions. Their code is in the
        // `mailrs` binary, or in libmailrs_ffi.a for the tests.
        .systemLibrary(name: "PenguinMailFFIC", path: "Generated/PenguinMailFFIC"),
        .target(
            name: "PenguinMailFFI",
            dependencies: ["PenguinMailFFIC"],
            path: "Generated/PenguinMailFFI"
        ),
        // Rule 1 of the hybrid: SwiftUI, Foundation, Observation, WebKit
        // and the ffi module, nothing else. scripts/check-native-rules.sh
        // checks it.
        .target(
            name: "PenguinMailUI",
            dependencies: ["PenguinMailFFI"]
        ),
        .target(
            name: "PenguinMailGTKHost",
            dependencies: ["PenguinMailUI", "PenguinMailFFI"]
        ),
        .testTarget(
            name: "PenguinMailUITests",
            dependencies: ["PenguinMailUI", "PenguinMailFFI"],
            linkerSettings: [
                // The Rust side, built for this Mac by the script.
                .unsafeFlags(["-L", Context.packageDirectory + "/Generated/lib"]),
                .linkedLibrary("mailrs_ffi"),
                // What `rustc --print native-static-libs` names for it.
                .linkedFramework("Security"),
                .linkedFramework("SystemConfiguration"),
                .linkedFramework("CoreFoundation"),
                .linkedLibrary("iconv"),
            ]
        ),
    ],
    swiftLanguageModes: [.v6]
)
