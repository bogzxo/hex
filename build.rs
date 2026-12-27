//! Asks Windows for version 6 of the common controls, whose task dialog is the one that can
//! put real words on a question's buttons. Without the manifest they read OK and Cancel.
//!
//! It also gives the main thread 8 MB of stack, as macOS and Linux do. Windows has 1 MB by itself.
//!
//! The program has its icon, that of the files that belong to it, its name and its version inside.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // They are part of the program, see `hidl_project::samples`, and nothing else tells cargo that one has changed.
    println!("cargo:rerun-if-changed=samples");
    let target = |name: &str| std::env::var(name).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") == "windows" && target("CARGO_CFG_TARGET_ENV") == "msvc" {
        // Every executable of this package needs it, tests included, or it will not start.
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' \
             name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' \
             publicKeyToken='6595b64144ccf1df' language='*'"
        );
        // Only addresses, memory is taken where the stack is used.
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
        put_icons_and_version_in();
    }
}

/// The names that the Explorer and the Task Manager show, and the icons. An installer finds that of the files as the second one.
fn put_icons_and_version_in() {
    println!("cargo:rerun-if-changed=assets/mark");
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon_with_id("assets/mark/hexrs.ico", "1")
        .set_icon_with_id("assets/mark/file.ico", "2")
        .set("ProductName", "HexRS")
        .set("FileDescription", "HexRS")
        .set("LegalCopyright", "MIT license")
        .set("OriginalFilename", "hex-ide.exe");
    if let Err(error) = resource.compile_for("hex-ide") {
        println!("cargo:warning=The program has no icon, because the resource compiler of the Windows SDK didn't run: {error}");
    }
}
