[package]
name = "{{kebab}}"
version = "0.1.0"
edition = "2024"

[features]
# Shorter builds while developing: cargo run --features fast
fast = ["bevy/dynamic_linking"]

[dependencies]
bevy = "0.20.1"

# Bevy itself is built once, so it may as well be fast.
[profile.dev]
opt-level = 1

[profile.dev.package."*"]
opt-level = 3
