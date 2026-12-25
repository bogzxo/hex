//! Asks Windows for version 6 of the common controls, whose task dialog is the one that can
//! put real words on a question's buttons. Without the manifest they read OK and Cancel.
//!
//! It also gives the main thread 8 MB of stack, as macOS and Linux do. Windows has 1 MB by itself.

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
    }
}
