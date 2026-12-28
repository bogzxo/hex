# Making a release for Windows

Everything up to the last step can be done again, and nothing before it can be seen by anybody.

1. Set the version in `Cargo.toml` and `setup/Cargo.toml` to the same three numbers, and write the change log under `## HexRS <version>`. The window for updates shows that part.
2. Push Horizon and HIDL, run `packaging/pin.sh`, commit, and push the tag `v<version>`. GitHub builds the seven programs and `check_programs.ps1` looks at them. Load them into a folder, here `programs`.
3. Collect the licences: `python packaging/licences.py --hex . --horizon ../horizon --hidl ../hidl --out build/licences`.
4. If the programs get a signature for Windows, they get it now, because it changes them.
5. Pack everything:

       cargo run --manifest-path setup/Cargo.toml --release --features make --bin hexrs-pack -- list
         --plan packaging/modules.json --changes CHANGELOG.md --version 5.0.0 --date 2027-01-03
         --files programs --files build --files . --files <more> --kept <kept> --to publish

   What comes from the build and what is in a repository can be in different folders, the first one that has it counts. Take fresh clones, so that nothing of your own work gets in. `<kept>` has the files of each version. From the last two in it the changes are packed too, so it belongs into a backup. Nobody who already has a version loads all of the next one because of that.
6. Sign the list: `hexrs-pack sign --to publish --kept <kept> --keys <keys>`. This looks through everything that was packed for a private key or a password first. A release for the public takes only a key that is built into the installer, and never one that was made for a test.
7. Make the installers: `hexrs-pack finish --to publish --installer programs/hexrs-setup-window.exe --starter programs/hexrs-start-window.exe`. This checks the signature and every download as the installer does.
8. Install from `publish` into a new folder and start it: `HexRS-Setup --quiet --into <new folder> --from publish/hexrs-windows-x64.json`.
9. Make the release on GitHub with the tag, without the mark "Latest", and put every file of `publish` into it. The mark is set by hand when the installer has been seen and the change from Hex 4 was tried. Taking it off again stops that offer at once.
10. Pack HIDL alone: `python packaging/hidl_alone.py --programs programs --licences build/licences --version 5.0.0 --out alone`. The package goes into a release in the repository of HIDL. In that of Hex earlier versions would take a `.zip` for their update.
11. Build and pack Linux on Ubuntu 22.04, from the same three commits: `bash packaging/linux_build.sh <sources> <target> <programs> <web> <out>`. `<web>` is the page for games in a browser, the folder `targets/web` of the Windows release. It packs `HexRS-<version>-linux-x64.tar.gz` with every module and `hidl-<version>-linux-x64.tar.gz`. It checks that the programs run with glibc 2.35 and have no folder of whoever built them in them. `install.sh` in the archive is `packaging/linux_install.sh`. It puts the program into `~/.local/opt/hexrs`, never into `~/.local/share/hexrs`, where the settings are, and deletes only what its list names.
12. Sign the archive for Linux and the package of HIDL: `hexrs-pack sign-file --files <file> --keys <keys>` writes `<file>.minisig`, which is published beside it. The archive and its `.sha256` go into the release of Hex.
13. Build and pack macOS on GitHub: start the workflow `macos.yml` by hand on the commit of the release, with the profile `release`. With the profile `fast` it makes packages for a trial, which say so in their names. It runs `packaging/macos_programs.sh` and `packaging/macos_pack.sh`, tries the packages with `packaging/macos_trial.sh` on two versions of macOS and runs the tests of Hex, Horizon and HIDL on macOS and Linux. `HexRS-<version>-macos-arm64.dmg` goes into the release of Hex and `hidl-<version>-macos-arm64.tar.gz` into that of HIDL, each with its `.sha256`. Compare the checksums with the log of the run before you sign the files as in step 12. The app has a signature that names nobody, so macOS asks before the first start.

`horizon-app.exe` runs programs in HIDL that have a window. `hidl` looks for it beside itself, so it comes with every package that has `hidl.exe`.

`dxcompiler.dll` with its two texts `LICENSE.rtf` and `ThirdPartyNotices.rtf` comes from `rust/crates/horizon-graphics/vendor/dxc/x64` of Horizon. `hexrs-pack` refuses a release in which one of them isn't beside every program that draws in 3D. Hex takes them from there for a 3D game that it publishes.

The names of the files that Hex up to 4.0.9 takes for its update are known to `hexrs-pack`. It refuses a folder with any other file of that kind.

## Keys

`<keys>` is a folder outside of every repository. Its name and its place belong into no file and no message.

- `hexrs-pack keys --to <keys> --copy <second folder>` makes two pairs, `main` and `spare`, and prints the public keys. These two go into `KEYS` in `setup/src/list.rs` before the programs of the release are built. The private ones are encrypted with a long random password each, which Windows encrypts for this account. If Windows is set up anew, these passwords can't be read any more, so set your own soon after.
- `hexrs-pack password --keys <keys> --keys <second folder>` asks twice for a password, uses it for both keys in both folders and deletes the random ones. From then on `sign` asks for it.
- `hexrs-pack check --keys <keys> --keys <second folder>` signs a text with every key in both folders and prints the public ones that accept it, to compare them with `KEYS`.

### New keys

1. Make them: `hexrs-pack keys --to <new keys> --copy <second folder>`.
2. Let them count: `hexrs-pack change --keys <keys> --to <new keys> --kept <kept>` prints a few lines. Add them to the end of `setup/src/key_changes.txt` and commit. `KEYS` stays as it is, and nothing is ever taken out of `key_changes.txt`.
3. Make the next release and sign it with the new keys. For everybody it is an ordinary update, also for somebody who leaves out this version. From then on the old keys count only for the releases before it.

If the key `main` is lost, `--name spare` does the same with the other one. If both are lost, no installed Hex takes an update any more and everybody has to install it by hand.

An installation learns of new keys with its next update and not before. So if somebody else has an old key, make that release at once.
