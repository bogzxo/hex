# Context: Optional Modules & Performance Hot Paths

Token-efficient map for coding agents working on Hex's optional module architecture (`Hex.Core/Modules/`), NativeAOT shared module DLLs (`Hex.Notebooks.Render`), and performance-critical paths across Dawn, Agentic/Noon, and Horizon.

## 1. Optional Module Architecture

See [Write a Hex module](module-platform.md) for the declaration, settings and runtime APIs.

| Type | File | Role |
|---|---|---|
| `HexModule`, `HexModuleCatalog` | `Hex.Platform/` | Engine-free definitions and ordered catalog shared by the editor, viewer and installer. IDs are stable strings. |
| `ModuleSetting` | `Hex.Platform/ModuleSetting.cs` | Typed settings and button links. Core uses the declarations to build HIDL table rows and Shell uses them to build the window. |
| `HexModules`, `IHexModuleHost` | `Hex.Core/Modules/` | Runtime gate, restart policy, lazy hosts and simulation-thread live hooks. |
| `HexSettingsFollower` | `Hex.Core/Settings/HexSettingsFollower.cs` | Delivers debounced settings changes in Photos and Dusk. Dawn layers workspace settings and validates editor saves through its settings file path. |
| `HexNativeModule` | `Hex.Core/Modules/HexNativeModule.cs` | Cross-platform NativeAOT shared library loader. Searches `<ProgramFolder>/modules/` then beside the executable. |

### Key invariants

- `HexModules.IsEnabled(id)` reads an immutable `EnabledSnapshot` (`HexModuleRuntimePolicy.cs:17-68`) combining a 7-bit `BuiltInMask` (`uint` bitmask for `link`, `local_ai`, `agentic`, `notebooks`, `designer`, `photos`, `graphics`) with a `FrozenDictionary<string, bool>` (`Custom`) for runtime-registered modules, achieving O(1), zero-allocation checks on hot paths. `HexPerfBudgetTests.Module_gate_hot_path_allocates_nothing` covers this.
- Feature code must gate on `HexModules.IsEnabled(...)` rather than checking raw `HexAi.Off` directly; `--no-ai` disables `HexModuleId.Agentic` and `HexModuleId.LocalAi` inside `HexModules`, and `--no-module` overrides configured state (plus dependents). Disabling Agentic leaves the core editor and MCP tools available while deferring Agentic resources and commands.
- All 7 built-in modules in `HexModuleCatalog`: `link`, `local_ai`, `agentic`, `notebooks` (requires `graphics`), `designer`, `photos`, `graphics`. Link, Local AI, Agentic, Notebooks, Designer, and Graphics take configuration on restart; Photos follows its configured switch live.
- `HexModules.IsInstalled` checks on disk through `HexNativeModule.ExistsOnDisk`. Libraries load lazily through `HexNativeModule.TryLoad`.
- Built-in settings rows keep their order in the HIDL file. Additional registered definitions append their rows. The settings goldens cover defaults, validation and ordering.

## 2. `Hex.Notebooks.Render` C-ABI Contract

Heavy notebook rendering dependencies (`SkiaSharp`, `Svg.Skia`, `CSharpMath`, `ExCSS`, `libSkiaSharp`) are decoupled from `Hex.exe` into the optional `Hex.Notebooks.Render` NativeAOT shared library (`HexModuleId.Notebooks`):
- **Loader**: `HexNativeModule.TryLoad("Hex.Notebooks.Render")` looks in `<ProgramFolder>/modules/` (fallback: beside `Hex.exe`).
- **Zero startup cost**: `Hex.exe` never links or loads `libSkiaSharp` unless a notebook renders SVG/LaTeX while `HexModules.IsEnabled(HexModuleId.Notebooks)` is true (0 root Skia files in Release publish).
- **Symbol stripping**: `Hex.Notebooks.Render/Hex.Notebooks.Render.csproj` strips `.pdb` symbols via `LeaveTheSymbols` so Release module binaries stay lean.
- **Clean degradation**: If the DLL is missing (uninstalled in Installer) or the module is disabled, `TryLoad` returns `IsLoaded == false` without throwing and notebook views degrade cleanly to text/source fallback.

## 3. Performance-Critical Paths (`file:method` Jump Table)

### Dawn main loop & lazy builders
| Path | Location | Notes |
|---|---|---|
| Main simulation tick | `Hex.Dawn/Shell/DawnScene.cs:UpdateState` | Runs `workTicks`, `lateTicks`, `panelTicks`, status bar, dirty-gated `FitChrome` (`ChromeFitKey`), `DawnScene.Tabs.cs` reused breadcrumbs. |
| Tick registration | `Hex.Dawn/Shell/DawnScene.cs:DeclareTicks` | Delegates built once in `HexTicks` (`Hex.Dawn/Context/HexTicks.cs`); supports `HexTicks.Weighing` for idle allocation profiling. |
| File watcher debounce & idle settle | `Hex.Core/Settings/HexFileWatch.cs:TakeSettled`, `Hex.Dawn/Documents/HexDiskWatch.cs`, `Hex.Dawn/Workspace/HexFolders.cs` | File watchers set `Woken` and enqueue paths on change without idle polling; debounces use `WindowManager.RequestTickIn(remaining)` while settling (never `RequestFrames()`). |
| Lazy view/window builders & snapshots | `Hex.Dawn/Noon/DawnScene.Noon.cs:EnsureNoon`, `Hex.Dawn/Shell/DawnScene.cs:SyncDesignerStage`, `Hex.Dawn/Agents/DawnScene.AgentsPanel.cs:EnsureAgentsPanel` / `ApplyAgenticModule` (`HasAgentHub`), `Hex.Dawn/Modules/DawnModuleContributions.cs:Snapshot`, `Hex.Dawn/LocalAi/DawnScene.LocalAiWindow*.cs` | `EnsureAgentsPanel()`, `HasAgentHub` (lazy `HexAgentHub`), and `ApplyAgenticModule()` keep `--no-module` startups cold; `DawnModuleContributions.Snapshot()` avoids per-window/tick churn; `EnsureNoon()` builds Agentic's 3-column UI lazily on first show/warm; `SyncDesignerStage` keeps the 2nd `UICompositor` (`stage`) disabled (`Enabled = false`) while editing code so it costs 0 update/layout/paint work. |
| Render-thread backdrop loading | `Hex.Dawn/Code/DawnScene.Backdrop.cs`, `Hex.Dusk/Shell/DuskScene.Backdrop.cs` | Loads backdrop textures on the render thread under `WindowManager.Exclusive` without blocking simulation or violating GPU thread ownership. |
| Indexed file & span queries | `Hex.Core/Harness/HexIndexedFile.cs`, `Hex.Core/Search/HexSearch*.cs`, `Hex.Core/Outline/HexOutline.Other.cs`, `Hex.Core/Harness/HexCodeIndex*.cs` | `HexIndexedFile` uses a weak `string[]` line cache so idle memory reclaims cleanly; `HexSearch` and `HexCodeIndex` scan via spans; `HexOutline.Other` uses `[GeneratedRegex]` + `ReadOnlySpan<char>` pre-guards (`FirstWord`, `FrozenSet.AlternateLookup`) before allocating line strings. |
| Localisation streaming | `Hex.Shell/HexText.cs:TryReadFast` | Zero-AST streaming parser for `.hor` localisation files on startup. |
| Zero-alloc Git & LSP sync | `Hex.Core/Git/GitStatus.cs`, `Hex.Dawn/Git/HexGit*.cs`, `Hex.Dawn/Languages/HexLanguages*.cs`, `Hex.Dawn/Notebooks/DawnScene.Notebook*.cs` | `GitStatus` parses porcelain output with zero-alloc spans, `HexGit.StartMoveProbe` runs directory move scans off the simulation thread; `HexLanguages` passes `CopyLines()` `string[]` snapshots to `LanguageServer` and `NotebookCell.OutputsRevision` skips full-output string hashing in `OutputsSignature`. |
| Disk-backed agent review blobs | `Hex.Core/Agents/HexAgentReviews*.cs` | Stores large agent review diffs/payloads on disk as `.br` (Brotli) blobs instead of holding them in managed RAM. |
| Zero-alloc MCP folder check | `Hex.Dawn/Agents/DawnScene.Mcp.cs:UpdateMcp` / `McpFolders` | Compares workspace folders without per-tick array allocation before rewriting `McpListing`. |
| System & TTC fonts | `Hex.Dawn/Code/HexCodeEditing.Font.cs`, `horizon/Horizon/Rendering/2D/Text/GlyphOutlines.cs` | Loads macOS system monospace fonts (`SF Mono`, `Menlo`, `Monaco`) and `.ttc` TrueType collections via `stbtt_GetFontOffsetForIndex`. |
| Native dialogs | `Hex.Shell/Platform/HexDialogs.cs`, `horizon/Horizon.Platform.Desktop/Mac/MacDialogs.cs` | Routes file/folder dialogs through `IPlatformDialogs` (`NSOpenPanel`/`NSSavePanel` on macOS) with `UIFileDialogs` fallback. |
| Picture viewer & HDR preview | `Hex.Shell/Pictures/HexPictureView*.cs`, `HexHdrInspector.cs` | Double-buffered HDR/SDR `PreviewSlot` uploads on the render thread under `Exclusive`; `HasOutOfGamutPixels` (`HasActiveOutOfGamutPixels` / `AdvanceZebraAnimation`) skips idle zebra ticks when no out-of-gamut pixels exist; `SplitCompare` clips `sdrTex`/`hdrTex` via `PushClip` without texture re-upload. |
| Notebook & SVG/LaTeX GPU upload | `Hex.Dawn/Notebooks/DawnScene.NotebookRendering.cs`, `DawnScene.NotebookPictures.cs` | Renders pixels off-thread, uploads GPU textures exclusively inside `WindowManager.Exclusive` (`MakeRenderedNotebookPictures` / `MakeOutputPictures`), and posts results back to the simulation thread (`ApplyRenderedNotebookPictures` / `ApplyOutputPictureResults`) with `notebookRenderUploaded.Release()` inside `finally`. |
| Settings fast path, clone & zoom | `Hex.Core/Settings/HexSettings.Workspace.cs` (`UserValue`, `Snapshot`), `Hex.Dawn/Settings/DawnScene.ZoomSettings.cs` | `UserValue` fast-paths `!IsOverridden(key)` straight to `ValueOf(key)`; `Snapshot()` deep-clones `ServerSettings` (`JsonObject.DeepClone()`) and collections while clearing `workspaceWritesPending`/`excludeCache`; `ZoomSettings` debounces saves via `WindowManager.RequestTickIn` with single-flight background writes and flushes on `Unload`/`DisposeOther`. |
| Prediction & AI Edit privacy gate | `Hex.Dawn/Code/DawnScene.Prediction.cs:PredictionAllowed`, `DawnScene.AiEdit.cs:CanAiEdit` | Caches `PredictionPrivacy`, roots, override state, and `UserValue(EDIT_PREDICTIONS_EXCLUDE)` plus last path for 0-alloc checks; `CanAiEdit` reuses `PredictionAllowed` so AI Edit obeys the same exclusion gate. |
| Hex Link hot paths & watchers | `Hex.Dawn/Link/DawnScene.LinkWindow.Devices.cs:LinkDevicesDrawCache`, `DawnScene.LinkPresence.cs:LinkPickColour`, `Hex.Core/Link/HexLinkSync.Pack.cs`, `Hex.Core/Link/HexLinkWatch.cs` | `LinkDevicesDrawCache` builds conflict/sync/provisioned lookup sets once per `DrawLinkDevices()` pass; `LinkPickColour` only increments `linkPickedColoursVersion` on real colour changes; `PackBatcher<T>` + `CollectiveCancel` batch small-file pack RPCs without premature cancellation; `HexLinkWatch` polls up to 64 open remote files every 1 s by length + mtime before hashing. |
| Agent hub struct enumeration | `Hex.Core/Agents/Hub/HexAgentHub.cs:HexHubChats` | Value-type struct `Enumerator` avoids heap allocation in `foreach (HexAgentChat chat in hub.Chats)` while preserving `IReadOnlyList` and `IEnumerable<HexAgentChat>`. |
| Dusk background pump | `Hex.Dusk/Shell/DuskScene.WorkActivity.cs` | `HexModes.InBackground(HexMode.Dusk, _ => UpdateBackground())` pumps `UpdateInstance()`, `UpdateHandoffs()`, and `SampleWorkActivity(offscreen: true)` while Dawn is active. |

### Agentic & Noon hot paths
| Phase | Location | Optimisation contract |
|---|---|---|
| **Idle** | `DawnScene.Noon.Context.cs:DrawNoonContext` | Caches `noonClockDrawn` tuple so `ClockLine` allocates 0 B while standing still. |
| **Idle** | `DawnScene.AgentsPanel.cs:AgentFor`, `CanComposeAgent`, `DawnScene.AgentSystems.cs:HasAgentSystems` | Index-based `for` loops (no LINQ/closures) on 10 Hz panel ticks. |
| **Idle** | `DawnScene.AgentsPanel.Chips.cs:RememberAgentProgram`, `DawnScene.AgentData.cs:MeasureAgentData` | Only calls `WindowManager.NoteChange()` when state actually changed and UI is visible (no 15 s / 30 s idle GPU wakeups). |
| **Switching** | `HexAgentRowList.cs:BeginBatch/EndBatch/MakeLater`, `DawnScene.AgentsPanel.Rows.cs:DrawAgentRows` | Batches `VirtualStack.ItemsChanged()` once per switch; uses shared `MakeLater` callback instead of per-row closures. |
| **Switching** | `DawnScene.Noon.Context.cs:DrawNoonContext` | Reuses scratch `noonContextTools`, `noonContextToolTop`, `noonContextFiles` collections; no LINQ sorting/counting. |
| **Streaming** | `Hex.Core/Agents/HexAgentChat.cs:HexAgentEntry.AppendText` | Lazy `StringBuilder` backing avoids O(N²) string copying on `Say(..., append: true)`. |
| **Streaming** | `DawnScene.AgentsPanel.Rows.cs:TryUpdateStreamingMarkdown`, `StableMarkdownSplit` | Freezes completed markdown blocks above the last `\n\n` outside code fences; re-parses only the tail paragraph in place without replacing the row in `VirtualStack`. |
| **Scrolling & Groups** | `DawnScene.AgentsPanel.ToolGroups.cs:ToolGroupRow/GroupSeconds/ToolKinds`, `DawnScene.AgentsPanel.Turns.cs:TurnFooter`, `DawnScene.AgentsPanel.Rows.cs:Bubble/MadeLater/Empty` | Zero-LINQ loops, `stackalloc` interval sort (`GroupSeconds`), `ReadOnlySpan<char>` `MeasureLine` in `Bubble`, reverse-index child removal without `ToArray()`. |

### Throttling & smoothness contract (Horizon)
- **`WindowManager.NoteInput()`** (`Horizon/Core/Windowing/WindowManager.Application.cs`, called from `UICompositor.Input.cs`): Records user input so calm/idle throttling lifts immediately for responsive interaction.
- **`WindowManager.RequestTickIn(seconds)`** (`Horizon/Core/Windowing/WindowManager.Application.cs`): Schedules a future simulation tick without forcing GPU frames (use for debounces, carets, decorative animations).
- **`WindowManager.NoteChange()`**: Marks a UI state change; requests `CALM_FRAMES` (1/60 s) when calm or `FRAMES_AFTER` (50 ms) after input. Prefer over `RequestFrames()` on the simulation thread.
- **`WindowManager.RequestSmooth()`**: Temporarily lifts calm throttling (`CALM_PERIOD` = 24 Hz focused / 10 Hz unfocused) for user-followed animations (scroll glides, springs, panel easing).
- **`WindowManager.PaceCalmFrames()`**: Paces render frames while calm to half a calm tick so background spinners/streams do not spin the GPU at 120 Hz.
- **`PlatformPower` / `DesktopPower`** (`Horizon/Platform/PlatformPower.cs`, `Horizon.Platform.Desktop/`): Observes OS Low Power Mode (macOS `NSProcessInfoPowerStateDidChangeNotification`) so `WindowManager` reduces background cadence automatically on battery saver.
- **`LoopTiming`** (`Horizon/Core/Threading/LoopTiming.cs`): Uses per-thread `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION` on Windows 10 1803+ and skips global `timeBeginPeriod(1)` for desktop apps (`NeedsSharpTimer`), preserving laptop battery.
- **`UIComponent.PaintVersion`** (`Horizon.UI/Drawing/UIDrawList.Reuse.cs`): Replays cached draw quads when version + `PaintContext` match. Verify with `HORIZON_UI_REUSE_CHECK=1`.
- **`SettingsPage.RowsStack`** (`Horizon.UI/Components/Controls/Settings/SettingsPage.Rows.cs`): Viewport-virtualizes off-screen settings rows (exposing `SettingsPage.RowItems` for full traversal in `DawnScene.SelfTest.cs:Descendants`) so a ~150-row settings window only measures/arranges/paints visible rows.
- **`SdlTextEditing` & `TextMateHighlighter.CutNear`** (`Horizon.Platform.Desktop/Input/SdlTextEditing.cs`, `Horizon.UI/Scripting/TextMateHighlighter.cs`): Delivers native IME preedit and intact UTF-8 emoji commits; `CutNear` avoids splitting UTF-16 surrogate pairs during chunked syntax highlighting.

## 4. Benchmarks & Perf Guard Tests

- **Allocation-test rule (no `Assert.*` inside measured scopes)**: helpers such as `PerStep` (`HexPerfBudgetTests.cs`), `MeasurePerStep` (`HexAgentChatPerfTests.cs`), and `MeasureAllocatedBytes` (`GitPerfTests.cs`) measure `GC.GetAllocatedBytesForCurrentThread()` around warm-up + measured repeats. Keep all `Assert.*` calls strictly outside the measured delegate/scope so xUnit assertion formatting or boxing never distorts allocation counts (and keep non-zero setup out of the hot loop).

| Tool / Test | Location | What it guards / measures |
|---|---|---|
| `HexPerfBudgetTests` | `Hex.Tests/HexPerfBudgetTests.cs` | Per-thread allocation budgets: typing + prediction (`<= 128 B`), `History.NoteSoon` (`<= 1024 B`), `History.Note` (`<= 16x`), idle Link (`<= 256 B` / `<= 8 B`), idle prediction (`<= 8 B`), adopted Local AI (`<= 512 B`), `HexModules.IsEnabled` (`0 B`), `HexAgentChat` streaming append (`<= 256 B`) & tool call recording (`<= 1024 B`). |
| `modules` self-test | `Hex.Dawn/Testing/DawnScene.SelfTest.OptionalModules.cs` | Verifies all 7 built-in modules (`link`, `local_ai`, `agentic`, `notebooks`, `designer`, `photos`, `graphics`) in `HexModuleCatalog` and `Hex · Modules`, `Hex · Photos` rows hidden with `module_photos` off, lazy `stage.Enabled == false` during code editing, restart-required module toggles saved without mutating live state, `module_photos` applied at once, `Graphics -> Notebooks` dependency confirmation cascade, the Keep Hex Photos ready button going to `persistent_process`, and clean restore. |
| `agentic-perf` self-test | `Hex.Dawn/Testing/DawnScene.SelfTest.AgenticPerf.cs` | Measures 12 chats × 40 turns across `idle` (with `HexTicks.Weighing`), `switching`, `scrolling`, `streaming`, and `groups`; writes `agentic-perf.json`. |
| `uicost` self-test | `Hex.Dawn/Testing/DawnScene.SelfTest.UiCost.cs` | Measures per-component paint/measure cost via `UIPaintProfile`. |

### Verified Release NativeAOT Benchmarks
| Metric | Verified Release NativeAOT Result |
|---|---|
| `Hex.exe` binary size | **59.76 MiB** |
| Root Skia files beside `Hex.exe` | **0** (decoupled into `modules/Hex.Notebooks.Render`) |
| Cold first frame | **480–528 ms** |
| Settled Working Set (`hex` repo) | **158.5–176.2 MiB** |
| 240 Hz typing median | **4.1 ms** |
| GPU glass window drag | **0.433 ms** |
