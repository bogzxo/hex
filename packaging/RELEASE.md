# Making a release

Every step before publishing the GitHub release is repeatable and invisible to users.

## Release procedure

1. Set the identical 3-part version in `Cargo.toml` and `setup/Cargo.toml`, and add release notes under `## HexRS <version>` in `CHANGELOG.md` (shown in the updater window).
2. Push Horizon and HIDL, run `packaging/pin.sh`, commit, and push tag `v<version>` so GitHub builds the seven Windows binaries and verifies them with `check_programs.ps1`, then download them into `programs`.
3. Collect third-party licenses: `python packaging/licences.py --hex . --horizon ../horizon --hidl ../hidl --out build/licences`.
4. Apply Windows Authenticode signatures to the executables now, before packing, because signing modifies the binaries.
5. Pack release artifacts from fresh clones (earlier `--files` roots take precedence):

```sh
cargo run --manifest-path setup/Cargo.toml --release --features make --bin hexrs-pack -- list \
  --plan packaging/modules.json --changes CHANGELOG.md --version 5.0.0 --date 2027-01-03 \
  --files programs --files build --files . --files <more> --kept <kept> --to publish
```

   - `<kept>` stores files from previous versions to generate delta updates from the last two releases, so back it up safely.
6. Sign the manifest: `hexrs-pack sign --to publish --kept <kept> --keys <keys>` (scans packed artifacts for private keys or passwords first; public releases must use a key embedded in the installer, never a test key).
7. Build the installers: `hexrs-pack finish --to publish --installer programs/hexrs-setup-window.exe --starter programs/hexrs-start-window.exe` (verifies signatures and downloads identically to the installer).
8. Test installation from `publish` into a clean directory: `HexRS-Setup --quiet --into <new folder> --from publish/hexrs-windows-x64.json`.
9. Create the GitHub release on the tag without marking it "Latest", upload every file in `publish`, and set "Latest" manually only after verifying the installer and upgrading from Hex 4 (unchecking "Latest" stops the update offer immediately).
10. Package standalone HIDL: `python packaging/hidl_alone.py --programs programs --licences build/licences --version 5.0.0 --out alone`. Publish this package in the HIDL repository, not Hex, because older Hex versions treat a `.zip` in the Hex release as an update.
11. Build and package Linux on Ubuntu 22.04 from the exact same three commits: `bash packaging/linux_build.sh <sources> <target> <programs> <web> <out>` (where `<web>` is `targets/web` from the Windows release).
    - Produces `HexRS-<version>-linux-x64.tar.gz` (all modules) and `hidl-<version>-linux-x64.tar.gz`, verifying glibc 2.35 compatibility and absence of builder paths.
    - Embedded `install.sh` (`packaging/linux_install.sh`) installs into `~/.local/opt/hexrs` without touching settings in `~/.local/share/hexrs` and deletes only manifest-listed files.
12. Sign the Linux and standalone HIDL archives: `hexrs-pack sign-file --files <file> --keys <keys>` writes `<file>.minisig` to upload alongside the archive and its `.sha256`.
13. Trigger the `macos.yml` workflow manually on the release commit with profile `release` (profile `fast` produces labeled trial builds).
    - Runs `packaging/macos_programs.sh`, `packaging/macos_pack.sh`, `packaging/macos_trial.sh` on two macOS versions, and the Hex, Horizon, and HIDL test suites on macOS and Linux.
    - Compare checksums of `HexRS-<version>-macos-arm64.dmg` for Hex and `hidl-<version>-macos-arm64.tar.gz` for HIDL against the workflow log before signing via step 12.
    - Unsigned app bundles prompt macOS Gatekeeper on first launch.

14. Write the version files for Linux and macOS, one line each, and sign them as in step 12: `hexrs-linux-x64.json` and `hexrs-macos-arm64.json` with `{"program":"hexrs","platform":"linux-x64","version":"5.1.0"}`. Hex on these systems reads them from the newest release to find updates. Leave the file out if the release has no package for the system.

## Bundled runtime dependencies

- `horizon-app.exe` runs windowed HIDL programs and must ship beside `hidl.exe` in every HIDL package.
- `dxcompiler.dll`, `LICENSE.rtf`, and `ThirdPartyNotices.rtf` come from Horizon's `rust/crates/horizon-graphics/vendor/dxc/x64` (`hexrs-pack` rejects any release missing them beside 3D binaries, and Hex copies them into published 3D games).
- `hexrs-pack` rejects unexpected legacy update filenames recognized by Hex `<= 4.0.9`.

## Keys

- **Key secrecy:** `<keys>` must live outside every repository, and neither its path nor its contents belong in any file or message.
- `hexrs-pack keys --to <keys> --copy <second folder>` creates `main` and `spare` key pairs and prints their public keys for `KEYS` in `setup/src/list.rs` (built into release installers).
- **Windows DPAPI warning:** initial random private-key passwords are encrypted to the current Windows user account and become unreadable after an OS reinstall, so replace them promptly with your own password.
- `hexrs-pack password --keys <keys> --keys <second folder>` sets a user password on both key folders and deletes the random passwords (`sign` prompts for it afterward).
- `hexrs-pack check --keys <keys> --keys <second folder>` test-signs with every key in both folders and prints matching public keys to compare against `KEYS`.

### New keys

1. Generate new pairs: `hexrs-pack keys --to <new keys> --copy <second folder>`.
2. Authorize them: run `hexrs-pack change --keys <keys> --to <new keys> --kept <kept>`, append its output to `setup/src/key_changes.txt`, and commit (keep `KEYS` unchanged and never remove lines from `key_changes.txt`).
3. Publish and sign the next release with the new keys (all installations upgrade normally, even skipping versions, and old keys apply only to earlier releases).

- **Key loss and compromise warnings:** if `main` is lost, pass `--name spare` to rotate with the backup key.
- If both `main` and `spare` are lost, installed copies can no longer auto-update and require manual reinstallation.
- Installations learn about key rotations only on their next update, so ship a rotated release immediately if a key is compromised.
