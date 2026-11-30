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

## Emoji screenshot

```sh
printf '%s\n' 'const string Label = "before 🙂 after";' > "$check_dir/project/emoji.cs"
"$hex_bin" --window --mcp --fresh --folder "$check_dir/project" --open "$check_dir/project/emoji.cs"
```

While that window is open, connect an MCP client using the same executable and the arguments `--mcp-connect --folder "$check_dir/project"`. Call `hex_screenshot` with `{"scale":1}` and save the PNG response. The code editor should show one colored smiling face between `before` and `after`. Close the test window and stop the build servers with `dotnet build-server shutdown`.
