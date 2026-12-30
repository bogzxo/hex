# HexRS 5.0

Hex is a native code editor for Windows, macOS and Linux, written in Rust. It has language servers, Git, a debugger, terminals and the editor of the [Horizon](https://github.com/bogzxo/horizon) game engine in one program.

[Website](https://bogzxo.github.io/hex) · [Getting started](docs/guide/hex.md) · [Your first 3D game](docs/guide/first-3d-game.md) · [Changes](CHANGELOG.md)

## Install

- **Windows (x64):** Download and run [HexRS-Setup.exe](https://github.com/bogzxo/hex/releases/latest/download/HexRS-Setup.exe). The installer isn't signed yet, so Windows may show a warning.
- **macOS 13 or later (Apple silicon):** Open [HexRS-5.1.0-macos-arm64.dmg](https://github.com/bogzxo/hex/releases/download/v5.1.0/HexRS-5.1.0-macos-arm64.dmg) and drag HexRS into Applications. The app isn't checked by Apple, so macOS blocks the first start: open it once, then choose **Open Anyway** in **System Settings > Privacy & Security**. To update, replace the app with the new one.
- **Linux (x64):** Unpack [HexRS-5.1.0-linux-x64.tar.gz](https://github.com/bogzxo/hex/releases/download/v5.1.0/HexRS-5.1.0-linux-x64.tar.gz) and run `install.sh`. To update, repeat this with the new archive.

## First Steps

- **Code:** Press Ctrl+Alt+O to open a folder and Ctrl+Shift+P to search all commands.
- **Game:** Select **File > New Project...**, then **3D Game**, and press F5 to play it.

Agents are optional. [Agents](docs/agents.md) describes what they can access and what is sent. **Turn Off All AI Features** in the settings disables them.

## Build from Source

Hex requires the repositories of Horizon and HIDL next to its own:

```sh
git clone https://github.com/bogzxo/hex
git clone https://github.com/bogzxo/horizon
git clone https://github.com/bogzxo/hidl
cd hex
cargo build --release --manifest-path ../hidl/rust/Cargo.toml --target-dir target --bin hidl
cargo build --release --manifest-path ../horizon/rust/Cargo.toml --target-dir target --bin horizon-player --features scripting,nanite,assets,tools
cargo run --release
```

The two `cargo build` commands put `hidl` and `horizon-player` next to Hex. Without them, Hex starts but has no HIDL tools and can't play games. Two more things belong in `target/release`:

- **3D on Windows:** `dxcompiler.dll` from `horizon/rust/crates/horizon-graphics/vendor/dxc/x64`
- **Skills for coding agents:** the folder `skills` from this repository

This release was built with Rust 1.100.1. On Linux, the build also needs a C compiler, `pkg-config` and the development files of ALSA and udev (on Debian and Ubuntu: `build-essential pkg-config libasound2-dev libudev-dev`).

## Related Projects

- [Horizon](https://github.com/bogzxo/horizon): the game engine and the UI library that Hex is built on
- [HIDL](https://github.com/bogzxo/hidl): the language for games and apps

## License

[MIT](LICENSE). Licenses of included software are in [THIRD_PARTY.md](THIRD_PARTY.md).
