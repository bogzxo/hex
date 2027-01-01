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
   - Repeat with `--platform macos-arm64` and `--platform linux-x64`. Each system needs its own `--kept` and `--to`, and as its first `--files` the unpacked `HexRS-<version>-<system>-files.tar` from steps 11 and 13. The other `--files` are the same. `modules.json` names programs as on Windows, and `hexrs-pack` drops `.exe` for the other systems.
   - An extra file root supplies `bistro/project.hor`. Run `python packaging/bistro/prepare.py ORIGINAL FILES/bistro` from the Hex repository to stage the licensed original sample in a new directory with its working double doors. Use `FILES` as the extra file root. Run `hidl check --deny-warnings .` there in `bistro` and run both scene test files with the packaged player. The plan adds the Bistro credits and MIT notice from this repository. `hexrs-pack credits --files FOLDER` checks an unpacked module's credits before staging. The release checks the credits against `THIRD_PARTY.md`.
6. Sign each manifest: `hexrs-pack sign --to publish --kept <kept> --keys <keys>` (scans packed artifacts for private keys or passwords first; public releases must use a key embedded in the installer, never a test key).
7. Build the installers with `hexrs-pack finish --plan packaging/modules.json --to publish --installer programs/hexrs-setup-window.exe --starter programs/hexrs-start-window.exe`. It verifies signatures and downloads as the installer does. `download_only` in the plan keeps those modules out of the default online installation and leaves their exclusive downloads out of the offline installers. The signed list still names every module. For the other systems pass their `hexrs-setup-window` and omit `--starter`:
   - Linux: `HexRS-<version>-linux-x64.tar.gz` with the installer, `HexRS-<version>-offline-linux-x64`, `HexRS-Setup-linux-x64`, and the version file `hexrs-linux-x64.json`.
   - macOS: `HexRS-Setup-macos-arm64` and the version file `hexrs-macos-arm64.json`. The `.dmg` with the installer comes from step 13. There is no offline installer, because data behind the end of a program breaks its signature on macOS.
8. Test installation from `publish` into a clean directory: `HexRS-Setup --quiet --into <new folder> --from publish/hexrs-windows-x64.json`.
9. Create the GitHub release on the tag without marking it "Latest", upload every file of the three `publish` folders, and set "Latest" manually only after verifying the installers and upgrading from Hex 4 (unchecking "Latest" stops the update offer immediately).
   - Downloads are named after their checksum, so files that are the same on several systems have the same name and are uploaded once.
10. Package standalone HIDL: `python packaging/hidl_alone.py --programs programs --licences build/licences --version 5.0.0 --out alone`. Publish this package in the HIDL repository, not Hex, because older Hex versions treat a `.zip` in the Hex release as an update.
11. Build Linux on Ubuntu 22.04 from the exact same three commits before step 5: `bash packaging/linux_build.sh <sources> <target> <programs> <web> <out>` (where `<web>` is `targets/web` from the Windows release).
    - Produces `HexRS-<version>-linux-x64-files.tar` for step 5 and `hidl-<version>-linux-x64.tar.gz`, verifying glibc 2.35 compatibility and absence of builder paths.
    - `HexRS-<version>-linux-x64-folder.tar.gz` is Hex without the installer, only for trials.
12. Sign the standalone HIDL archives, the `.dmg`, the Linux `.tar.gz` and both version files: `hexrs-pack sign-file --files <file> --keys <keys>` writes `<file>.minisig` to upload alongside.
    - Hex on macOS and Linux reads the version files from the newest release. A Hex from 5.1.1 on that has no installer offers the one that the file names. Remove `installer` from the file before signing to send people to the download page instead. Leave the file out if the release has no package for the system.
13. Trigger the `macos.yml` workflow manually on the release commit with profile `release` before step 5 (profile `fast` produces labeled trial builds).
    - Runs `packaging/macos_programs.sh`, `packaging/macos_pack.sh`, `packaging/macos_trial.sh` on two macOS versions, and the Hex, Horizon, and HIDL test suites on macOS and Linux.
    - `installer/HexRS-<version>-macos-arm64-files.tar` is for step 5 and `installer/HexRS-<version>-macos-arm64.dmg` for the release. Both have the same installer. Compare their checksums and that of `hidl-<version>-macos-arm64.tar.gz` against the workflow log.
    - `HexRS-<version>-macos-arm64-app.dmg` is Hex as one whole app, only for the trial.
    - Unsigned app bundles prompt macOS Gatekeeper on first launch.

## Modules that aren't shipped

Hex supports a module with another character and one with garments, but `modules.json` has neither, because `hexrs-pack` stops at a missing folder. Without the modules, Hex shows nothing of them. To ship them, add these entries to `modules` in `modules.json`:

```json
    {
      "id": "clothes",
      "name": "Clothes",
      "about": "Clothes and accessories for the wardrobe and sample projects",
      "needs": ["engine"],
      "credits": "clothes/credits.json",
      "files": [{ "from": "clothes" }]
    },
    {
      "id": "characters",
      "name": "Characters",
      "about": "One additional female character with rig, hair and textures",
      "needs": ["engine"],
      "credits": "characters/credits.json",
      "files": [{ "from": "characters" }]
    }
```

- The Clothes input supplies the garment folders, license texts and `clothes/credits.json`. Check that the download size in the list is at most about 200 MB.
- The Characters input supplies a folder for each character, license texts and `characters/credits.json`. Its credits name the source and license of each part.
- Name the works of both modules in `THIRD_PARTY.md`, and add the modules to `check_sample_modules` and the counts in the tests of `setup/src/release.rs`.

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
