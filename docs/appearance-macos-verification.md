# Verify Appearance on macOS

Run on Apple silicon from clean, separate checkouts of the merged Hex and Horizon revisions. Keep each repo's submodules at its pinned revisions. Record the two commits, macOS version, display refresh rate, HDR availability and power state with the results.

## Automated setup and suites

Use a scratch directory outside the checkouts. Give each launch its own settings directory and MCP endpoint. Leave installed Hex and its settings alone.

```sh
export MSBUILDDISABLENODEREUSE=1
export HORIZON_AUDIO=off
export HEX_HOME="$(mktemp -d "${TMPDIR:-/tmp}/hex-appearance.XXXXXX")"
export DUSK_HOME="$HEX_HOME"
export HEX_REMOTE_PIPE="hex-appearance-$(uuidgen)"
export HORIZON_PLATFORM_REPORT="$HEX_HOME/platform.txt"

dotnet build "$HEX_ROOT/Hex/Hex.csproj" -r osx-arm64 "-p:HorizonRoot=$HORIZON_ROOT/" -nr:false
dotnet test "$HORIZON_ROOT/Horizon.Tests/Horizon.Tests.csproj" -nr:false
dotnet test "$HEX_ROOT/Hex.Tests/Hex.Tests.csproj" "-p:HorizonRoot=$HORIZON_ROOT/" -nr:false

hex="$HEX_ROOT/Hex/bin/Debug/net11.0/osx-arm64/Hex"
"$hex" --window --size 1600x900 --selftest settings ux layout menus gestures --exit
"$hex" --dusk --window --size 1600x900 --selftest looks effects palette --exit
```

Use a fresh profile for each self-test. Record passed, failed and skipped counts. Keep the failing check names. Finish with `dotnet build-server shutdown` and close the scratch processes.

## Automated migration checks

1. Copy each `Hex.Tests/Goldens/appearance_v1_*.hor` fixture into a fresh profile as `settings.hor`. Start `"$hex" --window --mcp --folder "$workspace"` with an empty scratch folder. Connect the MCP client through `"$hex" --mcp-connect --folder "$workspace"` with the same environment.
2. Use `hex_settings_get` for `appearance_now`. The base `.expected` files are unit-test references for Windows 11 with a dark system theme, SDR, 60 Hz and normal power. On a live Mac, compare saved choices and use the active system theme, supported materials, display capabilities, and power state to check resolved values. A legacy Acrylic choice is saved on macOS and drawn Solid. A legacy `hdr_mode: "on"` requests real HDR on an HDR display and simulated HDR on SDR. For a 120 Hz HDR display at normal power, see `appearance_v1_hdr.hdr-120.expected`. On other displays, the default frame ceiling follows the reported refresh rate. Confirm that the settings include `appearance_version: 2`, the old keys are gone and `settings.hor.before-appearance-2` is byte-for-byte equal to the original. Hash the settings before and after a restart. The hash must match.
3. Try `hex_settings_set effect_glass true`. Check the rename note and verify that `hex_settings_get material` returns `glass`. Verify that a legacy workspace file applies over user defaults and its original bytes survive loading.
4. Capture the before and after in each face. Use the pre-migration integration build for the before shots. Check the saved presets and their names after migration. The expected visual changes are Graphite retaining its family, the selected native material taking precedence over automatic HDR on Windows, and Dusk respecting the accessibility overrides.

## Automated runtime and settings checks

Drive a scratch instance through MCP. Use `hex_settings_get appearance_now`, `hex_run_command`, `hex_ui_tree` and `hex_screenshot`. Start a fresh process for every injected environment state. Capture Dawn, then switch to Dusk from the face selector. Capture Dusk and save its platform report before the next Dawn MCP call switches back to Dawn. For the Dusk settings capture, set `DUSK_SELFTEST_SHOTS` to a scratch folder and run the Dusk `looks` self-test.

| State | Expected result |
| --- | --- |
| Solid, Fluid Glass, Frosted Glass | Both faces use the chosen material. Glass panels and popups change together. |
| `HEX_FAKE_ENVIRONMENT=contrast` with Glass and decorative effects | Both faces keep the chosen palette, draw Solid and pause effects. Presets and the affected rows say “Increase contrast is on” and offer Accessibility Display. |
| `HEX_FAKE_ENVIRONMENT=reduce_transparency` with Glass | Both faces draw Solid. The selected card stays Glass. The status offers macOS Accessibility Display. |
| `HEX_FAKE_ENVIRONMENT=reduce_motion` | Motion is reduced, menus open on the next check and spinners use static icons. The status offers Accessibility Motion on macOS 26 or later, and Accessibility Display on earlier versions. |
| `HEX_FAKE_ENVIRONMENT=low_power` | Glass and HDR pause, decorative effects stop and the ceiling is 60. Material, HDR and frame statuses offer Battery settings. |
| `HORIZON_THERMAL=2` and `HORIZON_THERMAL=3` | Glass, HDR and effects pause at both levels. Ceiling is 60 at Serious and 30 at Critical. |
| Graphite in Light mode | Graphite stays dark and reports that it has no light variant. |
| Solstice in System, Light, then Dark | Only the mode changes. Dusk follows the resolved editor palette with terminal theme set to Match. |
| `HEX_FAKE_ENVIRONMENT=battery` on XDR, HDR Auto | HDR reports `off(battery)`. Use its status action to open Hex's Power settings. Turn off Reduce on battery in the scratch profile and verify HDR returns. The display-rate ceiling stays available. |

Open Appearance in each face. Check section order from Presets through Background picture. Confirm the Mac-only haptics, system momentum and menu rows. Confirm there are no Acrylic, Mica or taskbar-progress choices. Check the first matching row for `acrylic`, `glass`, `dark mode`, `hdr`, `blur`, `look`, `fps` and `haptic`. Acrylic must remain unavailable on Mac, even when its search keyword finds Material. Check that visible titles and help are localised.

Use the Material Advanced disclosure to switch between Fluid, Frosted and Custom. Adjust each slider and check its preview and the matching style. With the terminal theme set explicitly, change the editor theme and verify the terminal keeps its own palette.

Apply Fluid Glass, click Undo and compare `appearance_now` with the initial value. Save a custom preset, restart, apply it and compare again. Apply Visual Studio and check its font, C# colours and keys, then Undo. Reset the Appearance part and compare to a fresh profile. At 100%, 150% and 200% interface size, and at 900 × 600, capture the page and verify the controls and labels fit.

For pacing, use the same 25,000-line text file, 1280 × 800 window, same refresh rate and same power state for the baseline and candidate. With Solid and the caret focused, let MCP and startup work settle before triggering **Record Frame Pacing (10 s)**. Keep the trace from `~/Library/Logs/Hex/frame-pacing.txt`. Compare the per-second motion holders and idle frames. Repeat with the same scroll workload for Solid, Fluid and Frosted. Record p95, misses and the display rate. With `HORIZON_LOG_LOOPS=0.5`, compare GPU time on samples that repainted the UI. Copy the trace after each run.

## Person steps

- On a real XDR display and on SDR, check that the HDR status bar chip, `appearance_now` and the `[EDR]` log agree. Compare the plugged-in and battery states and record the available refresh rates.
- Activate the fake-state links to verify System Settings opens Appearance, Accessibility Display, Accessibility Motion where available, and Battery. Check the Presets contrast banner link too. Close System Settings after checking each destination.
- On a Force Touch trackpad, set haptics to Off and read `hex_haptics` before and after dragging a split grip through a snap point. Generic, Alignment and LevelChange must stay at zero. Use the Snaps setting as a positive control.
- Read the before and after migration screenshots at full size. Check Fluid and Frosted blur against readable text, and review the 200% and 900 × 600 captures for clipping.
