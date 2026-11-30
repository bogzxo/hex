# macOS menu and emoji checks

Run these checks in the Hex checkout on an Apple Silicon Mac with a Retina display. Use the matching Horizon checkout and initialize the submodules in both repositories.

```sh
export MSBUILDDISABLENODEREUSE=1
horizon_root="$(cd ../horizon && pwd)/"
dotnet build Hex/Hex.csproj -r osx-arm64 "-p:HorizonRoot=$horizon_root" -nr:false
hex_bin="$PWD/Hex/bin/Debug/net11.0/osx-arm64/Hex"
check_dir="$(mktemp -d)"
export HEX_HOME="$check_dir/home"
mkdir "$check_dir/project"
```

## Menus

```sh
"$hex_bin" --selftest menus --exit
```

Use the default maximized window. Expect 122 of 122 checks to pass, including the tall menu staying inside the window, scrolling with the wheel, and selecting its last row. The self-test injects wheel notches. The Horizon unit test covers fractional macOS scroll deltas at 2× scale.

## Grapheme editing and emoji screenshot

Run the Horizon grapheme, system font and LSP tests on the Mac. The system font test invokes CoreText for the four emoji clusters.

```sh
dotnet test "${horizon_root}Horizon.Tests/Horizon.Tests.csproj" -nr:false \
  --filter 'FullyQualifiedName~UITextGraphemeTests|FullyQualifiedName~SystemEmojiFontTests|FullyQualifiedName~OnTypeFormattingUsesOnlyAdvertisedTriggers|FullyQualifiedName~Combining_clusters_display_in_one_cell'
printf '%s\n' 'a 🙂 b 👍🏽 c 🇬🇧 d' 'a 👨‍👩‍👧 b é c' '|é| e + acute' '|ä́| a + diaeresis + acute' > "$check_dir/project/emoji.cs"
"$hex_bin" --window --mcp --fresh --folder "$check_dir/project" --open "$check_dir/project/emoji.cs"
```

Connect the MCP client to the isolated window with `--mcp-connect --folder "$check_dir/project"`. Call `hex_screenshot` with `{"scale":1}` and save the PNG. Expect one colored glyph for each smile, skin-tone thumb, flag, and family. Each emoji occupies two code cells. The two decomposed letters occupy one cell each. Check that the accents are visible and the right-hand bars align.

Use `hex_open` with `{"path":"emoji.cs","line":1,"column":3}`, then send one `Right` with `hex_key`. The status bar should advance from column 3 to 4. The UTF-16 position reported by `hex_editor` moves from column 3 to 5. One `Backspace` removes the entire smile. Undo, go back one cluster with `Left`, and send one `Delete` to remove it again. The unit tests cover the same sequence for the thumb, flag, family, and combining accent.

Close the isolated window and stop the build servers with `dotnet build-server shutdown`.
