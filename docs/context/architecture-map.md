# Hex Architecture Map

High-signal orientation for coding agents working in `hex/`. Paths are relative to `hex/` unless noted.

## 1. Assembly Dependency DAG

```text
Hex.Platform (engine-free metadata, identities, associations, update shutdown)
  ├── Hex.Installation (install/update logic) ──▶ Hex.Installer (NativeAOT Setup exe)
  └── Hex.Core (window-free models, MCP, harness, settings, git, kernels, 518 .cs)
        ├── Hex.Link.Transport (Link transport, DNS, LAN discovery, port mapping)
        ├── Hex.Prediction.Runtime (next-edit & prediction runtime)
        └── Hex.Shell (window host, HexResident, HexModes, look/glass, SettingsCatalog)
              ├── Hex.Dawn (editor, DawnScene, Noon, MCP tools, Designer, Notebooks)
              ├── Hex.Dusk (terminal mode, DuskScene, plugins)
              └── Hex.Photos (standalone image viewer, PhotoScene)
                    └── Hex (desktop exe, PublishAot=true, Program.cs routes)

Out-of-process / separate heads:
- Hex.Notebooks.Render: NativeAOT C-ABI shared DLL (SkiaSharp/Svg.Skia/CSharpMath);
  loaded lazily by Hex.Dawn/Graphics/GraphicsRender.cs via HexNativeModule.TryLoad
- Hex.Android: tablet head over Hex.Dawn / Hex.Core / Hex.Shell (not in Hex.sln)
- Hex.Tests / Hex.Installer.Tests: xUnit suites (JsonSerializerIsReflectionEnabledByDefault=false)
```

Key boundaries:
- `Hex.Platform` has zero engine references and is shared by `Hex.Core`, `Hex.Shell`, `Hex.Installation`, `Hex.Installer`, and `Hex`.
- `Hex.Core` references Horizon (`Horizon`, `Horizon.Tooling`, `Horizon.UI`, `Horizon.Terminal`, `Horizon.HIDL`), never `Hex.Shell` or `Hex.Dawn`.
- `Hex.Dawn`, `Hex.Dusk`, and `Hex.Photos` never reference one another; `Hex` composes them at startup.
- `Hex.Core/HexHost.cs` exposes static capability flags (`ProgramFolder`, `Processes`, `RunsDownloads`, `Pipes`, `NativeDialogs`, `Listens`) so Android/tablet builds gate desktop-only work cleanly.

## 2. Faces, Hosting, and Residency

`Hex.exe` hosts four UI faces from one binary:

| Face | Entry / Scene | Role |
| --- | --- | --- |
| **Dawn** | `Hex.Dawn/DawnProgram.cs`, `Shell/DawnScene.cs` | Desktop code editor, layout designer, debugger, notebooks, MCP server |
| **Dusk** | `Hex.Dusk/DuskProgram.cs`, `Shell/DuskScene.cs` | Terminal emulator mode (`--dusk` or `dusk.exe`) |
| **Noon (Agentic)** | `Hex.Dawn/Noon/DawnScene.Noon.cs` | 3-column agent workspace (Fleet, Stage: Chat/Inbox/Changes/Plan, Context) hosted inside `DawnScene` (`--face noon`) |
| **Photos** | `Hex.Photos/PhotoProgram.cs`, `PhotoScene.cs` | Standalone image viewer (`--photo` or image file args while `module_photos` is enabled) |

Startup and mode lifecycle:
- **Routing (`HexAppHost`)**: `Hex/Program.cs` dispatches early non-window modes (`TryForwardMacLogin`, `DevGuard`, `--version`, `HexHarnessGuard --harness-hook`, `McpProxy --mcp-proxy`, `LocalAgentProgram --local-agent`, `--help`, `--lsp`, `McpBridge --mcp`/`--mcp-connect`), then runs `HexAppHost.Run(args, DesktopFaces.Routes, InitializeLegacyFaces)`. Routes are tried in order: `PhotoProgram.App`, `DuskProgram.App`, `DawnProgram.App`.
- **Single-window Dawn/Dusk swap (`HexModes`)**: `InitializeLegacyFaces` wires `DawnProgram.Other` / `DuskProgram.Other`, `DawnProgram.ModuleSelfTests`, and `DawnProgram.NativeWindow`. `HexModes` (`Hex.Shell/HexModes.cs`) keeps both scenes `Persistent` in one window and swaps between them (`Ctrl+Alt+Shift+D`), with `HexModes.Leaving`, `OnReturned()`, and `HexModes.Transition`.
- **Sleep and single-instance residency**:
  - `HexResident` (`Hex.Shell/HexResident.cs`) manages single-instance pipe verbs (`HexInstance`) and persistent background sleep/resume via `HexResidentPolicy` for Photos and Dusk.
  - `DawnResident` (`Hex.Dawn/Shell/DawnResident.cs`) handles Dawn's persistent sleep (`DormantScene`) and pipe-driven wakeups (`DawnScene.Remote`), plus macOS login-agent forwarding.

## 3. Non-Negotiable Architecture Invariants

- **Threading**:
  - Render thread owns the GPU (`WindowManager.Exclusive` for backdrop/image/output texture work).
  - Simulation/editor thread owns all UI components, documents, and `DawnScene` state.
  - Pipe, MCP, LSP, DAP, file-watcher, git, and agent threads enqueue results onto `ConcurrentQueue` or `volatile` flags and call `Engine.WindowManager.Wake()` plus `NoteChange()`.
- **NativeAOT (`JsonNode` DOM only)**:
  - `IsAotCompatible` is enabled across assemblies, and `IL2026`/`IL3050` are build errors in `Hex.Platform`, `Hex.Core`, `Hex.Installation`, `Hex.Link.Transport`, and `Hex.Prediction.Runtime`.
  - Never use reflection-based `System.Text.Json.JsonSerializer` or `Activator`; use `System.Text.Json.Nodes` (`JsonNode`/`JsonObject`/`JsonArray`) DOM APIs and `[GeneratedRegex]`.
- **Zero idle allocation**:
  - Idle frames must allocate nothing: cache drawn state tuples (`StatusBar`, `ChromeFitKey`, `noonClockDrawn`), build tick delegates once in `HexTicks`, use `WindowManager.RequestTickIn(seconds)` for timers/debounces (never `RequestFrames()`), and check `HexModules.IsEnabled(...)` for O(1), zero-allocation module gating.
- **Teardown (`Shell/DawnScene.Lifecycle.cs`, `Hex.Dusk/`)**:
  - Dawn uses a `volatile bool unloaded` guard so `Unload()` (sleep, `StopSubsystems(sleep: true)`) and `DisposeOther()` (final disposal, `StopSubsystems(sleep: false)` when `!unloaded`) are idempotent. `StopSubsystems(sleep)` stops MCP (`StopMcp`), Link (`StopLink()`), Discord (`StopDiscord`), spelling, running agents (`KillAgentRun`, `HexAgentProcess.Woken = null`), debugger (`Quit` on sleep / `DetachOnClose` on close), notebook kernels (`StopKernel`), language servers (`LanguageServers.StopAll`), terminals, file/settings/extension watchers, `StopRemote`, and `ShutDownLlamaServer`. `DisposeOther()` also flushes zoom/workspace settings, agent folder, explorer kept state, and `chatsKept`, then calls `DisposeMacNative()`, `DisposeWindowsNative()`, `DisposeAppearance()`, and `DisposeModuleContributions()`.
  - `DawnScene.Link.cs` guards `PostLink`, `LinkMoved`, and `OnEditorForLink` with `unloaded` (returning cancelled tasks / dropping posts after teardown), and `StopLink()` cancels pending `OnEditorForLink` completions via `CancelPendingEditorForLink()`.
  - Dusk registers a background pump (`HexModes.InBackground(HexMode.Dusk, ...)` in `Hex.Dusk/Shell/DuskScene.WorkActivity.cs`) so IPC (`UpdateInstance`), handoffs (`UpdateHandoffs`), and `SampleWorkActivity` run while Dawn is on screen; `DuskScene.cs:DisposeOther()` saves the session and runs `DisposeWorkActivity()`, `DisposeModes()`, `UnregisterQuakeHotKey()`, `CancelPendingBackdrop()`, `ClearInlineEvaluator()`, `DisposeEditorSettings()`, `DisposeAppearance()`, and `instance`/`host`/`panel` disposal, while `DuskProgram.cs` calls `DuskHandoff.Stop()` and `DuskHandoff.Drain()` during `StopListeningForConsoles()`.

## 4. Context Documentation Map

| Document | Load when working on |
| --- | --- |
| [core-and-mcp.md](core-and-mcp.md) | `Hex.Core` services, `Hex.Shell`, CLI startup/bridges (`McpBridge`, `McpProxy`, `HexHarnessGuard`, `DevGuard`), MCP server/tools, `HexCodeIndex` harness, outliners, HIDL extensions |
| [dawn-app.md](dawn-app.md) | `DawnScene`, `UpdateState` / `DeclareTicks`, menus/commands/keys, `DawnContext`, UI layouts (`Assets/hex/`), all `Hex.Dawn/` folders |
| [module-platform.md](module-platform.md) | Defining optional modules (`Hex.Platform`), module dependencies/settings/lifecycle (`HexModules`), Dawn contributions (`DawnModuleUi`), or adding a standalone window face (`HexAppSpec`) |
| [modules-and-performance.md](modules-and-performance.md) | Built-in modules catalog, `Hex.Notebooks.Render` C-ABI contract, hot-path optimization contracts, Horizon throttling, benchmarks, `HexPerfBudgetTests` |
| [local-ai-link-agents.md](local-ai-link-agents.md) | `LlamaCpp`, `LocalAi`, edit prediction / AI Edit, `Hex Link`, `Noon` (Agentic workspace), `HexAgentHub` / `HexMailLog` / `HexMailResume` |
| [testing-and-shipping.md](testing-and-shipping.md) | `Hex.Tests`, `Hex.Installer.Tests`, Dawn/Dusk self-tests (`HexPointerScript`, `ChildSelfTest`), Android head, packaging, versioning, CI workflows |
