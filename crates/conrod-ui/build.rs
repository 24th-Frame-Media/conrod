// SPDX-License-Identifier: AGPL-3.0-or-later
// Adapted from greycard crates/greycard-slint/build.rs @0f3e037

//! Compile the window, and on Windows put Conrod's icon and version fields in
//! the executable's resource table.

fn main() {
    // The Slint compiler recurses over each expression, and the window's key
    // handler is deep enough to overflow the 1 MB a build script's main thread
    // has on Windows (Linux gives it 8).
    let debug = std::env::var("PROFILE").as_deref() == Ok("debug");
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let config = slint_build::CompilerConfiguration::new()
                .with_style("fluent-dark".into())
                .with_debug_info(debug);
            slint_build::compile_with_config("ui/app.slint", config).expect("the Slint UI compiles")
        })
        .expect("a thread for the Slint compiler")
        .join()
        .expect("the Slint compiler's thread");

    windows_resource();
}

/// The icon and the version fields Explorer, the taskbar, the Start menu
/// shortcut and the properties sheet read out of the executable itself.
/// Windows only: every other desktop takes its icon from the package around
/// the binary. `winresource` drives the SDK's rc.exe, so it is a build
/// dependency only on a Windows host; a cross build leaves the resource out
/// rather than failing.
#[cfg(windows)]
fn windows_resource() {
    let icon = "icons/conrod.ico";
    println!("cargo:rerun-if-changed={icon}");
    println!("cargo:rerun-if-changed=build.rs");
    winresource::WindowsResource::new()
        .set_icon(icon)
        .set("ProductName", "Conrod")
        .set("FileDescription", "Conrod")
        .set("CompanyName", "kapsikkum")
        .set(
            "LegalCopyright",
            "Copyright © kapsikkum. AGPL-3.0-or-later.",
        )
        .set("FileVersion", env!("CARGO_PKG_VERSION"))
        .set("ProductVersion", env!("CARGO_PKG_VERSION"))
        .compile()
        .expect("rc.exe compiles the resource");
}

#[cfg(not(windows))]
fn windows_resource() {}
