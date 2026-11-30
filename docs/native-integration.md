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

## Power, resident launch, settings, and streaming follow-up

- SDL now receives `SDL_VIDEO_ALLOW_SCREENSAVER=1` before video initialization on every SDL platform. If video is already initialized, Horizon re-enables the screensaver directly. The Windows editor's windowed GLFW path does not acquire a monitor. The macOS and Windows `PlatformActivity` implementations request system idle sleep prevention while work is active and allow display sleep.
- A hidden macOS launch creates a hidden Cocoa window and sets `SDL_MAC_BACKGROUND_APP` to suppress SDL's startup activation. Bundled builds can keep Regular activation policy. A bare executable with Prohibited policy starts as Accessory and switches to Regular when its window is shown, so it can have a Dock icon and menu bar.
- The settings selftest uses its temporary home by default, honors an explicit test home, and writes its toggle timings there. The file-association check looks for the shortcut as rendered on the current platform. The scope fixture stays in the temporary workspace so teardown can remove it after the editor releases its file handles.
- The resident service name is `<bundle-id>.resident`. The packaging default is `com.bogzxo.hex` for stable and `com.bogzxo.hex.dev` for dev. A custom bundle carries the legacy plist so it can unregister its old service before registering the derived service. Stable keeps the same service name.
- Agent work now keeps streaming demand active across gaps in output. When work ends or Dawn leaves the screen, that demand expires after the pacer's 150 ms lowering delay. Hidden windows still park their rendering loop.

### Windows streaming capture

Two foreground 10-second captures used **Record Frame Pacing (10 s)** on the same 60 Hz monitor at a 30 Hz target. An isolated Dawn streamed a synthetic agent chat with three 50 ms gaps followed by a 300 ms gap. Only the sustained streaming request was toggled in the measurement build. The histogram uses consecutive render start times and a 2 ms band around the target period.

| Interval | Before | After |
| --- | ---: | ---: |
| Below 31.33 ms | 16 | 1 |
| 31.33 to below 35.33 ms | 292 | 296 |
| 35.33 to below 50 ms | 1 | 0 |
| 50 to below 66 ms | 0 | 1 |
| 66 to below 100 ms | 0 | 0 |
| 100 ms and above | 0 | 0 |

The measured rates were 31.0 and 29.9 fps, with p95 intervals of 33.70 and 33.69 ms. Before the change, all recorded frames were labeled Streaming but the render loop woke from demand waits 41 times, and a demand wait reached 42.01 ms. The patched run had zero demand wakes and a maximum demand wait of 0.10 ms. Its one 54.55 ms interval coincided with a 53.84 ms clock wait. Neither Windows run reproduced the Mac's 66–100 ms intervals.

The GLFW source audit found display sleep prevention in exclusive monitor acquisition only. Hex's Windows editor uses a windowed surface. The live `powercfg /requests` reading requires elevation on this machine.

### Follow-up verification

The Horizon Debug solution and Hex Windows Debug desktop builds passed. Hex also passed a managed Debug cross-build for `osx-arm64`. All Hex build and test commands used the isolated integration worktree as `HorizonRoot`.

| Check | Passed | Failed | Skipped |
| --- | ---: | ---: | ---: |
| Horizon.Tests | 3,082 | 0 | 0 |
| Hex.Tests | 3,617 | 0 | 2 |
| Windows `settings` selftest | 348 | 0 | 0 |
| Windows `ux` selftest | 29 | 0 | 0 |

The SDL regression test initializes the dummy video driver and checks both the startup hint and restoration after video is already initialized. The Windows settings run passed the toggle timing, file-association pairs, and workspace-scope checks. Teardown removed the test workspace. The packaging checks validated the generated plist names, labels, and launch arguments for stable, dev, and a custom bundle ID.

### Mac tester steps

Use a test bundle on a macOS 13 or later test account.

1. Launch the bundle, leave it idle, then hide it or close its window with the persistent process enabled. Run `pmset -g assertions` in both states. Neither state should list a Hex `PreventUserIdleDisplaySleep` or `SDL_DisableScreenSaver` assertion. During a long task or agent turn, Hex may hold a system idle sleep assertion. Check that it clears after work finishes.
2. With the test bundle stopped and Terminal frontmost, save the output of `lsappinfo front`. Run `open -g -j -a /path/to/Hex.app --args --background`. Wait for the resident process, then run `lsappinfo front` again in the same Terminal command or script. The frontmost app should stay the same and no Hex window should appear. Click the test bundle's Dock icon and check that its window opens, its Dock icon remains available, and the Hex menu bar responds. Repeat with resident launch at login.
3. Run `/path/to/Hex.app/Contents/MacOS/Hex --selftest settings ux --exit`. Check that the settings toggle timing and the Files associations pairs checks pass. The help on that row should show the Command shortcut.
4. Build the stable bundle and a dev bundle with distinct identifiers. Give each app its own `HEX_HOME` and `HEX_REMOTE_PIPE` when opening both windows for registration. Check `CFBundleIdentifier` in each `Contents/Info.plist` and inspect `Contents/Library/LaunchAgents/<bundle-id>.resident.plist` with `plutil -p`. The filename and `Label` should match the derived name. For migration, register the legacy service using an older dev bundle built with the same dev identifier, replace that bundle in place, and launch it. Check the new service with `launchctl print gui/$(id -u)/com.bogzxo.hex.dev.resident`. The former label should no longer be owned by the dev bundle. Enable the stable login item and check that both derived services can be registered, then turn each off in turn and confirm that the other stays registered. A previous nightly that used the stable bundle identifier shares its registration. Disable that nightly's login item in the previous build before changing its bundle identifier.

## Startup and Vulkan follow-up

The startup comparison used the pre-appearance Hex `c136cc1e` and Horizon `4ddfdc7` sources, the existing NativeAOT executable for the appearance merge at Hex `380407b4` and Horizon `784f766`, and a new NativeAOT publish of the fix. All three executables were Windows x64 PE images with no CLR header. Each launch used a new settings home, a private pipe, audio and Windows shell integration disabled, and a 1600 × 900 window. The warm series discarded the first launch for each executable and alternated launch order. Horizon's first-scene-present marker uses the process creation time as its origin. The launcher also timed from just before process creation to observing the marker on stdout.

### Startup

The first paired series measured the identical merged executable at 446.5 ms with light tracing, compared with 449.0 ms before appearance. Memory tracing gave 547.0 and 557.0 ms. Memory mode queries the process working set, private memory and managed heap at each startup mark. The historical merged trace spent a median of 350 ms from entry to construction of the editor, and 157 ms from adapter selection to Vulkan device creation. The matched repeat with the same executable and memory mode spent 213.0 and 139.5 ms in those spans. The machine-level source of the historical variation remains undetermined.

Dawn now loads its appearance settings in one pass. Current `appearance_version` values return before migration opens the terminal section or checks for an appearance marker, source file or backup. Legacy installations still get their first-run mode decision and backup, and fresh installations still record the platform default.

The final paired series used `HORIZON_LOG_STARTUP=1` and the `win-text` launch used by the historical check. Values are medians of 10 warm launches per executable. Vulkan setup overlaps editor construction, so the intervals are measured independently.

| Startup interval | Before appearance (ms) | Appearance merge (ms) | Patched (ms) |
| --- | ---: | ---: | ---: |
| Process to Main | 17.0 | 19.0 | 18.0 |
| Main to engine | 21.0 | 23.0 | 22.0 |
| Engine to editor layout | 9.0 | 9.0 | 10.0 |
| Editor settings | 7.0 | 7.0 | 8.0 |
| Settings to registered views | 9.0 | 9.0 | 9.0 |
| Extensions and first document | 64.5 | 58.5 | 59.5 |
| Remaining editor construction | 25.0 | 23.0 | 26.5 |
| Vulkan instance to card picked | 3.5 | 3.0 | 4.0 |
| Vulkan device creation | 136.0 | 132.5 | 140.5 |
| Window creation | 77.5 | 79.5 | 85.5 |
| Window to bound device | 155.0 | 136.5 | 144.5 |
| Device to loading screen | 31.5 | 31.5 | 30.5 |
| Loading screen to scene ready | 51.0 | 50.5 | 50.5 |
| Scene ready to present | 1.0 | 2.0 | 2.0 |
| Main to first scene frame | 463.0 | 427.0 | 448.5 |
| Window shown to first scene frame | 52.5 | 52.0 | 52.0 |
| Process to first scene frame | 481.0 | 445.0 | 466.0 |
| SceneManager total | 50.5 | 50.5 | 50.0 |
| SceneManager setup | 27.0 | 25.5 | 26.5 |
| SceneManager warm-up | 24.0 | 24.5 | 24.0 |
| Launcher observes first frame | 489.5 | 452.05 | 472.6 |

All three binaries took three scene warm-up turns. The patched process presented its first scene at 466.0 ms, below the 555.45 ms target ceiling.

A separate paired series of 10 ordinary launches per build used a version-2 settings file without the legacy marker, audio and shell integration off, and Link disabled. The merged build presented at 371.5 ms and the patched build at 365.0 ms. The editor settings span was 9.0 and 8.5 ms respectively. In the ordinary launch, first scene warm-up took 50.5 and 49.5 ms.

### Vulkan device loss

Opening Appearance Settings reproduced a simulation-thread texture warning in 12 of 12 unpatched Debug runs. The Settings theme cards and preset swatches were calling `UISkin.Shared` from the UI paint path. A cache miss loaded the full skin and uploaded its atlas. That path calls `GraphicsDevice.UploadTexels`, which ends an active render pass, writes into the current frame's staging arena and records into its Vulkan command buffer. Calling it from simulation can race render-thread recording. The connection between this path and the original `VK_ERROR_DEVICE_LOST` remains unconfirmed.

Both preview paths now use `UISkin.PaletteOf` through a lazy CPU palette cache. Skin-list reloads and system accent changes refresh preview colours. The editor itself still loads its selected skin on the render thread. Regression coverage checks that theme previews return the intended colours without creating a render skin.

With Khronos validation and synchronization validation enabled, the Windows `appearance-stress` selftest completed 200 cycles and passed 800 checks. Each cycle changed the theme, entered and left contrast, drew glass, activated native Acrylic and returned to Solid. All 200 Acrylic activations selected a premultiplied swapchain. Twelve additional isolated Debug launches alternated `HEX_FAKE_ENVIRONMENT=contrast` on and off, opened Settings and switched themes and materials. All patched runs completed without a device loss, a validation error or a simulation-thread texture warning.

### Windows pacing

The 25,000-line fixture and display modes matched the previous measurements. The settled idle cadence was 530.67 ms between Idle frames, or 1.884 fps. Scroll p95 was 17.06, 17.05 and 17.04 ms across three 60 Hz runs, with a median of 17.05 ms. The 165 Hz run measured 6.51 ms. The previous settled idle and scroll measurements were 1.885 fps, 17.04 ms and 6.51 ms.

### Verification

The Windows Debug build, managed `osx-arm64` cross-build and Release NativeAOT `win-x64` publish passed. The NativeAOT publish emitted its existing trim and AOT warnings. The cross-build verifies compilation for macOS.

| Check | Passed | Failed | Skipped |
| --- | ---: | ---: | ---: |
| Horizon.Tests | 3,098 | 0 | 0 |
| Hex.Tests | 3,696 | 0 | 2 |
| Windows `settings` | 348 | 0 | 0 |
| Windows `ux` | 29 | 0 | 0 |
| Windows `layout` | 184 | 0 | 0 |
| Windows `appearance-stress` | 800 | 0 | 0 |

The Hex skips were the Pyright integration and the Git directory-alias test. Every Hex build and unit-test command set `HorizonRoot` to the scratch engine checkout. The old engine was checked out at that same path for the old NativeAOT build.

## macOS appearance follow-up

Increase Contrast now reaches the shared appearance resolver on macOS. Hex keeps the selected palette, draws Solid and pauses decorative effects. Appearance rows and Presets offer the appropriate accessibility link for each platform. On macOS the contrast and Reduce Transparency links open Accessibility Display. Reduce Motion opens its own pane on macOS 26 and later. [Apple Accessibility Display guide](https://support.apple.com/en-euro/guide/mac-help/unac089/27/mac/27) · [Apple Accessibility Motion guide](https://support.apple.com/en-au/guide/mac-help/mchla3c4f1da/27/mac/27)

The original migration goldens use a synthetic Windows SDR display at 60 Hz. The HDR fixture requests real HDR when the display supports it and simulated HDR on SDR. The new 120 Hz HDR golden covers the observed Mac result, and the same fixture tests both display profiles on both platforms.

The two failing Mac assertion names remain unconfirmed. The source review identified a fixed delay before checking the applied Graphite skin, an exact path-string comparison after opening the settings file, and a What's New assertion that assumed the current release always had entries and matched buttons across the whole welcome page. The updated checks wait for the selected skin and document, compare paths using the platform comparer, and inspect the actual release's news column. The report's locked-screen pacing, screenshots, text-input and gesture results need an unlocked Mac run.

The Windows Debug and managed `osx-arm64` builds passed. Horizon.Tests passed 3,098 checks. Hex.Tests passed 3,704 with two skips, including 114 passing appearance tests in the focused run. The Windows settings, UX and layout selftests passed 561 checks. A scratch Windows instance showed the contrast text and action in Presets, Theme and Material.
