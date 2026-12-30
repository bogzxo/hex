//! Gives the programs their icon, their name and their version, as the Explorer, the Task Manager and the Start menu show them, and a
//! manifest. That says they need no administrator, so Windows doesn't guess from the word Setup that they do, and that this is an installer
//! for the Windows of today, so it doesn't ask afterwards whether everything went well.

#[cfg(windows)]
const MANIFEST: &str = r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
  </application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
  </windowsSettings></application>
</assembly>"#;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../assets/mark/hexrs.ico");
    let target = |name: &str| std::env::var(name).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") != "windows" || target("CARGO_CFG_TARGET_ENV") != "msvc" {
        return;
    }
    #[cfg(windows)]
    resources();
}

#[cfg(windows)]
fn resources() {
    for (program, about, file) in [("hexrs-setup", "HexRS Setup", "HexRS-Setup.exe"), ("hexrs-start-window", "HexRS", "HexRS.exe"), ("hexrs-start", "HexRS in the terminal", "hex.exe")] {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("../assets/mark/hexrs.ico")
            .set_manifest(MANIFEST)
            .set("ProductName", "HexRS")
            .set("FileDescription", about)
            .set("LegalCopyright", "MIT license")
            .set("OriginalFilename", file);
        // A release without them would be wrong, so this isn't only a warning.
        resource.compile_for(program).unwrap_or_else(|error| panic!("{program} has no icon and no version, the resource compiler of the Windows SDK didn't run: {error}"));
    }
}
