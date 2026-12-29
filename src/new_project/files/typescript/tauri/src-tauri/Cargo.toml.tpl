[package]
name = "{{kebab}}"
version = "0.1.0"
edition = "2024"

# What doesn't need a window is in the library, so its tests run without one.
[lib]
name = "{{ident}}_core"
path = "src/lib.rs"

[[bin]]
name = "{{kebab}}"
path = "src/main.rs"
test = false

[dependencies]
tauri = "=2.13.1"

[build-dependencies]
tauri-build = "=2.8.1"
