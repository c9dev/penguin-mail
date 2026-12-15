use std::process::Command;

fn main() {
    let out = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let status = Command::new("glib-compile-resources")
        .args([
            "--sourcedir",
            "data",
            "--target",
            &format!("{out}/penguin-mail.gresource"),
            "data/penguin-mail.gresource.xml",
        ])
        .status()
        .expect("glib-compile-resources runs; install libglib2.0-dev-bin");
    assert!(status.success(), "glib-compile-resources failed");
    println!("cargo:rerun-if-changed=data");
    embed_windows_icon();
    link_native_mac();
}

/// Builds the Swift package in macos/ and links its host library into the
/// binary, when the `native-mac` feature is on and the build is for macOS.
/// Without the feature this does nothing, so a Mac without Xcode 27 still
/// builds the GTK app.
fn link_native_mac() {
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    if var("CARGO_FEATURE_NATIVE_MAC").is_empty() || var("CARGO_CFG_TARGET_OS") != "macos" {
        return;
    }
    let repo = std::path::PathBuf::from(var("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("app/ sits in the repository")
        .to_path_buf();
    let arch = match var("CARGO_CFG_TARGET_ARCH").as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => panic!("no Swift build for the {other} architecture"),
    };
    let config = if var("PROFILE") == "release" {
        "release"
    } else {
        "debug"
    };
    let mut script = Command::new(repo.join("scripts/build-native-mac.sh"));
    script.arg(arch);
    if config == "release" {
        script.arg("--release");
    }
    let status = script.status().expect("scripts/build-native-mac.sh runs");
    assert!(status.success(), "scripts/build-native-mac.sh failed");

    // Where the script leaves the library.
    let built = repo.join(format!("target/native-mac/{arch}/{config}"));
    println!("cargo:rustc-link-search=native={}", built.display());
    println!("cargo:rustc-link-lib=static=PenguinMailGTKHost");
    // The Swift objects ask for the Swift runtime by name. It is part of
    // macOS, whose stubs are in the SDK; the toolchain's own folder holds
    // the few pieces the system does not.
    let sdk = xcrun(&["--sdk", "macosx", "--show-sdk-path"]);
    println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
    let swift = std::path::PathBuf::from(xcrun(&["--find", "swift"]));
    let toolchain = swift
        .parent()
        .and_then(std::path::Path::parent)
        .expect("swift sits in the toolchain's bin");
    println!(
        "cargo:rustc-link-search=native={}",
        toolchain.join("lib/swift/macosx").display()
    );
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    for framework in ["SwiftUI", "AppKit", "WebKit"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    for input in [
        "Cargo.toml",
        "Cargo.lock",
        "ffi/Cargo.toml",
        "ffi/src",
        "ffi/bindgen",
        "macos/Package.swift",
        "macos/Sources",
        "macos/uniffi.toml",
        "scripts/build-native-mac.sh",
    ] {
        println!("cargo:rerun-if-changed={}", repo.join(input).display());
    }
}

/// What `xcrun` prints for `args`, without the line end.
fn xcrun(args: &[&str]) -> String {
    let out = Command::new("xcrun")
        .args(args)
        .output()
        .expect("xcrun runs; install Xcode");
    assert!(out.status.success(), "xcrun {args:?} failed");
    String::from_utf8(out.stdout)
        .expect("xcrun prints a path")
        .trim()
        .to_owned()
}

/// Embeds the app icon and the version block in the Windows binary, so
/// Explorer, the taskbar and the notification area draw the icon without a
/// file beside the exe, and Windows names the app "Penguin Mail" (in Open
/// With, the firewall and Task Manager) rather than by its file name.
/// Missing windres or rc.exe skips them rather than breaking a build.
#[cfg(windows)]
fn embed_windows_icon() {
    let out = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let rc = format!("{out}/penguin-mail.rc");
    std::fs::write(&rc, windows_resources()).expect("write the resource script");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        // GNU ld reads a COFF resource object straight from windres;
        // embed-resource hands it an MSVC-format library instead.
        let res = format!("{out}/penguin-mail.res");
        let made = Command::new("windres")
            .args([rc.as_str(), "-O", "coff", "-o", &res])
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        if made {
            println!("cargo:rustc-link-arg={res}");
        } else {
            println!("cargo:warning=the Windows icon was not embedded: windres failed");
        }
        return;
    }
    let result = embed_resource::compile(&rc, embed_resource::NONE);
    if result != embed_resource::CompilationResult::Ok {
        println!("cargo:warning=the Windows icon was not embedded: {result:?}");
    }
}

/// The resource script: the two icons by their full path, since the
/// script sits in OUT_DIR, and a version block from Cargo's version.
#[cfg(windows)]
fn windows_resources() -> String {
    let var = |name: &str| std::env::var(name).expect("cargo sets the package variables");
    let dir = var("CARGO_MANIFEST_DIR").replace('\\', "/");
    let version = var("CARGO_PKG_VERSION");
    let numbers = format!(
        "{},{},{},0",
        var("CARGO_PKG_VERSION_MAJOR"),
        var("CARGO_PKG_VERSION_MINOR"),
        var("CARGO_PKG_VERSION_PATCH")
    );
    format!(
        r#"1 ICON "{dir}/data/win32/penguin-mail.ico"
2 ICON "{dir}/data/win32/penguin-mail-unread.ico"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Penguin Mail"
      VALUE "FileDescription", "Penguin Mail"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "penguin-mail"
      VALUE "LegalCopyright", "GPL-3.0-or-later"
      VALUE "OriginalFilename", "penguin-mail.exe"
      VALUE "ProductName", "Penguin Mail"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    )
}

#[cfg(not(windows))]
fn embed_windows_icon() {}
