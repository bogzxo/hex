//! Gives the program its icon, its name, its version and a manifest. The manifest says that it needs no administrator, so Windows doesn't guess
//! from the word Setup that it does, and it asks for the dialogs of the Windows of today.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/mark/hexrs.ico");
    let target = |name: &str| std::env::var(name).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") != "windows" || target("CARGO_CFG_TARGET_ENV") != "msvc" {
        return;
    }
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTUAC:level='asInvoker' uiAccess='false'");
    println!(
        "cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' \
         processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
    );
    // As in Hex itself.
    println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    #[cfg(windows)]
    resources();
}

#[cfg(windows)]
fn resources() {
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("../../assets/mark/hexrs.ico")
        .set("ProductName", "HexRS")
        .set("FileDescription", "HexRS Setup")
        .set("LegalCopyright", "MIT license")
        .set("OriginalFilename", "HexRS-Setup.exe");
    // A release without them would be wrong, so this isn't only a warning.
    if let Err(error) = resource.compile_for("hexrs-setup-window") {
        panic!("the installer has no icon and no version, the resource compiler of the Windows SDK didn't run: {error}");
    }
}
