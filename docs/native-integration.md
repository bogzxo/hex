# Native integration

The paired Windows verification used Horizon `87c4769` and Hex `b9cb397c`. Both branches are named `native/integration`.

## Package order

| Step | Package | Horizon head | Hex head | Result |
| --- | --- | --- | --- | --- |
| Base | `native/p6-system` | `e2f77ec` | `a20e445b` | Started both integration branches here |
| 1 | `native/w0-win32-base` | `ebd451f` | `477b4565` | Already in both histories |
| 2 | `native/w3-taskbar-toasts` | `015b329` | `31628df4` | Already in both histories |
| 3 | `native/w5-pointer-input` | `c208aa2` | `b89bbccf` | Already in both histories |
| 4 | `native/w6-system` | `09265f0` | `ab9c9d61` | Already in Horizon history, merged into Hex |
| 5 | `native/w2-chrome` | `cac9dfd` | `aa008096` | Already in both histories |
| 6 | `native/p3-trackpad` | `4956f40` | `df3ca450` | Merged into both |
| 7 | `native/p4-bundle-notify` | `71d6611` | `4c6fa1bc` | Merged into both |
| 8 | `native/p5-text-input` | `7d2b9b8` | `5477a469` | Already in both histories |
| 9 | `native/fix-menus-emoji` | `12ee942` | `3617978e` | Merged into both |
| 10 | `native/w2-acrylic` | `90c7823` | `4756614f` | Merged into both |
| 11 | Acrylic focus retention | `4f09df8` | — | Cherry-picked as `79e5a0c`, with `HORIZON_ACRYLIC_TRIAL=focus` selecting the trial |
| 12 | `native/fix-menus-emoji` follow-up | `5fb016f` | `4aef979e` | Merged into both before final checks |

P6 also carries P1 foundation (`320c7ca` / `1dfb2b38`), W1 timing and power (`ada0ea1` / `c60f9377`), P2 pacing (`1ea5f00` / `ab38e0e7`), the gestures and fullscreen fix (`5aa675e` / `929aeb95`), and W4 text input (`bf6c2fa` / `c5be4b5b`).

## Conflicts and integration fixes

- P3 conflicted in `Hex.Dawn/Code/DawnScene.LookUp.cs`. Force Click uses P3’s hit-tested caret target for identifiers. P5’s native dictionary still receives prose and commit-message words. The editor fallback keeps the pointer anchor and reports whether it showed a result.
- W2 Acrylic conflicted in `Horizon/Graphics/Vulkan/Swapchain.cs`. The swapchain keeps P2’s macOS FIFO pacing and applies Acrylic’s independent FIFO probe and SDR premultiplied-alpha selection.
- W2 Acrylic also conflicted in `Hex.Dusk/Shell/DuskScene.Effects.cs`. Dusk runs the macOS fullscreen in-window menu update and the Acrylic update on their existing paths.
- The other shared files merged automatically. The resulting tree keeps the STA entry point, macOS login forwarding ahead of momentum setup, the W2 title-bar drag area, the dialog enabled guard and haptics, the palette loader, localization and settings entries, and the P4 and P6 macOS hooks. The desktop window keeps W1 display timing and P2 pacing and fullscreen behavior.
- The Acrylic shader pack needed the P3 rotation shader. The manifest refresh changed only `shaders/ui/ui.slang`. Fresh compilation matched all 90 packed modules and their reflection for bindless capacities 256 and 4096.
- The workspace selftest now checks that Space previews the selected file, Down previews the next file, Escape closes the preview, and Enter gives the opened file keyboard focus. Explorer consumes Escape in its input pass to keep focus.
- The emoji follow-up keeps Cocoa selection, replacement and geometry ranges in UTF-16. Grapheme boundaries drive editor caret movement, deletion and displayed columns.

## Verification

The Windows Debug desktop builds passed after the P6 base and after every merge that changed either tree. The final Horizon solution and Hex installer Debug builds also passed. Hex cross-built for `osx-arm64` and published as Release NativeAOT for `win-x64`. All Hex builds and tests referenced the Horizon integration worktree through `HorizonRoot`, with the trailing backslash and the checked-out HIDL submodule. Build outputs were in the integration worktrees.

The NativeAOT publish needed `OS=Windows_NT` in this session because the shell omitted the host setting. The x64 PE had no CLR header. `Hex.exe` was 65,389,568 bytes and the publish folder was 116,217,002 bytes. The first scene frame took 1,297 ms on the first recorded launch and 529 ms on the repeat. Both launches used fresh settings profiles. The repeat also passed all 16 `win-text` checks. The publish emitted trim and AOT analysis warnings from debugger expressions and Silk.NET.

| Check | Passed | Failed | Skipped |
| --- | ---: | ---: | ---: |
| Horizon.Tests | 3,075 | 0 | 0 |
| Hex.Tests | 3,615 | 0 | 2 |
| Mac text input, selection services and graphemes, focused on Windows | 38 | 0 | 0 |
| Link delayed sync, isolated | 1 | 0 | 0 |
| Link device rename, isolated | 1 | 0 | 0 |
| Pointer sweep allocation, isolated | 0 | 1 | 0 |

The Hex skips were the Pyright integration and the Git directory-alias test. The Horizon runner also deduplicated two existing Sparks theory cases during discovery.

The pointer sweep passed in the full Horizon suite. It measured 81,200 bytes against the zero-byte assertion when run alone, with tiered compilation disabled, and with its test class. The P6 verification log records the same 81,200 bytes. A detached build of local Horizon development `decdc96` reproduced it with the single-test filter. The two confirmed Link reruns were `The_latest_sync_state_wins_if_an_older_save_is_delayed` and `A_device_renaming_itself_is_heard_by_the_other_at_once_cleaned`.

Windows selftest passed 725 of 725 checks. Each requested suite ran, including the isolated test identity for native shell activity.

| Suite | Checks passed |
| --- | ---: |
| settings | 348 |
| ux | 29 |
| titlebar-targets | 1 |
| gestures | 24 |
| menus | 122 |
| win-text | 16 |
| win-pointer | 6 |
| win-shell | 12 |
| workspace | 167 |

The `win-shell` run reached the Windows taskbar, installed two test jump-list entries, and posted the test toast. The test identity and toast were cleared afterward.

The extra `shell` suite used for the first NativeAOT startup trace passed 9 of 11 checks. A Debug build of local development (`decdc96` / `f612de59`) returned the same two failures:

- Extensions is lit while its window is up, the side’s button isn’t.
- Once it’s closed the side’s button is lit again.

These assertions refer to the old settings window. The app gives Extensions its own window.

## Windows frame pacing

The isolated Debug editor used **Record Frame Pacing (10 s)** with a fresh profile and the 25,000-line scrolling fixture. Idle is the mean of three 10-second traces per display. Scroll p95 is the interactive-frame interval during injected Windows wheel input.

| Display | Metric | P2 | Integration | Change |
| --- | --- | ---: | ---: | ---: |
| 60 Hz | Idle | 2.50 fps | 3.03 fps | +0.53 fps |
| 165 Hz | Idle | — | 2.73 fps | — |
| 60 Hz | Scroll p95 | 17.77 ms | 17.05 ms | −0.72 ms |
| 165 Hz | Scroll p95 | 6.52 ms | 6.52 ms | 0.00 ms |

Idle samples were 2.90, 3.10 and 3.10 fps at 60 Hz, and 2.70, 2.80 and 2.70 fps at 165 Hz. The traces reported zero missed interactive intervals of 590 at 60 Hz and 14 of 1,614 at 165 Hz.

## Combining marks and idle pacing follow-up

Merged `native/fix-menus-emoji` at Horizon `4dbceb2` and Hex `8376b793`. The tested integration source was Horizon `815ba45` and Hex `f2fd137b`. The editor caches a precomposed NFC glyph when available and otherwise draws the accents as zero-advance overlays. A cluster occupies one code cell and keeps its original document text and UTF-16 offsets.

The Windows Debug build passed. The focused Horizon text, grapheme, emoji and native text-input tests passed 166 of 166. The focused Hex text and menu tests passed 98 of 98. The Windows selftest passed 167 of 167 across `menus` (122), `ux` (29) and `win-text` (16).

### Focused caret measurements

Both Debug builds opened the same plain-text fixture with keyboard focus on the code editor and the window in the foreground. The fixture used the default look, with Windows shell registration and Link disabled for isolation. Each accepted 10-second capture used **Record Frame Pacing (10 s)** and contained no Interactive frames. Attempts interrupted by input or loss of foreground focus were discarded. The settled rate uses seconds 2 through 10.

| Build | Display | Accepted traces | Full capture fps | Settled fps |
| --- | --- | ---: | ---: | ---: |
| P2 `1ea5f00` / `ab38e0e7` | 60 Hz | 3 | 3.17 | 2.56 |
| P2 `1ea5f00` / `ab38e0e7` | 165 Hz | 3 | 3.17 | 2.52 |
| Integration `815ba45` / `f2fd137b` | 60 Hz | 1 | 2.50 | 1.89 |
| Integration `815ba45` / `f2fd137b` | 165 Hz | 1 | 2.50 | 1.89 |

All one-second buckets in the accepted focused traces had zero Animating frames and zero recorded motion lease renewals or smooth requests. At 60 Hz, P2 recorded 24 Streaming and 71 Idle frames across three traces. At 165 Hz it recorded 38 Streaming and 57 Idle frames. Integration recorded 7 Streaming and 18 Idle frames at 60 Hz, and 6 Streaming and 19 Idle frames at 165 Hz. Its Streaming frames were all in the first second. Both settled integration traces had 17 Idle frames with regular intervals near the editor's 530 ms caret-blink timer. A foreground Explorer-focus control at 60 Hz shifted the cadence toward the one-second heartbeat, with nine heartbeat frames and seven additional isolated Idle frames after the first second.

The historical 2.50 fps P2 reference averaged three 60 Hz traces with unfocused frames. One of those traces also had a focused Streaming burst. The earlier integration captures of 3.03 and 2.73 fps settle to 2.11 and 2.22 fps using the same nine-second calculation. Starting the recorder through MCP queues a scene wake, updates the activity indicator and advances the command through four settling ticks. That creates a short Streaming burst on both versions. The matched data showed no sustained increase attributable to a merged package in this idle configuration. For a full ten-second steady-state metric, delay arming the recorder until the command and its indicator have settled.

## Checks needing a person or hardware

These items come from the macOS and Windows native plan results and their manual check lists.

- macOS P2. Switch Low Power Mode and watch pacing. Recheck Stage Manager, green-button tiling and key repeat.
- macOS P3. Try real rotate and swipe gestures, designer panning, Finder drag and drop, Force Click and edge stretch. Check how haptics feel.
- macOS P4. Confirm Touch ID success, reopen from the Dock and check notification permission and Dock badge appearance.
- macOS P5 and P6. Type Japanese, Pinyin and Korean, try dictation and Force Click on prose, use an installed plaintext Selection Service, search in Spotlight and verify login-item behavior after signing out and back in. The plans record one hosted Dusk input-order anomaly awaiting reproduction.
- Windows W1. Exercise battery and lid transitions, automatic Energy Saver and Dynamic Refresh Rate on a laptop. Check variable refresh with matching hardware.
- Windows W2 and W3. Inspect Snap Layouts, pinned taskbar grouping, Acrylic focus transitions, recent jump-list items, and toast approval and Do Not Disturb behavior.
- Windows W4 and W5. Use real CJK IMEs, inspect the candidate window, try the system emoji, dictation and clipboard-history shortcuts, and test a precision touchpad, touchscreen, pen and haptic hardware.
- Windows W6. Check the `.json` Open with picker, Windows Hello consent, Dev Drive and ARM64 on matching hardware. The first-level Explorer menu requires a signed sparse package.
