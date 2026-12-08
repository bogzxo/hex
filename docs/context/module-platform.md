# Write a Hex module

Add one definition file under `Hex.Platform/` and list its definition in `HexModuleCatalog`. The platform assembly is shared by the editor, viewer and installer. Its module metadata uses only .NET types.

```csharp
namespace Hex.Core.Modules;

public static class ExamplesModule
{
    public const string Id = "examples";
    private const string Section = "Hex · Examples";

    public static readonly ModuleFlag ShowDetails = new("examples_show_details", false, Section);
    public static readonly ModuleNumber Interval = new("examples_interval", 2.0f, Section, 1.0f, 10.0f, Step: 0.5f);

    public static HexModule Definition { get; } = new(Id, settings: [ShowDetails, Interval]);
}
```

`HexModuleCatalog` ships seven built-in modules in order: `link`, `local_ai`, `agentic`, `notebooks`, `designer`, `photos`, and `graphics` (`NotebooksModule` declares `requires: [GraphicsModule.Id]`). The catalog adds a user-only `module_<id>` switch to Hex · Modules (`module_examples` for `examples`). The definition controls its default and whether it waits for a restart (`PhotosModule` applies live with `restartRequired: false`; the other six require a restart). The installer offers built-in modules marked `InstallerVisible` in catalog order. If a module ships a separate native library, its definition names the library and the archive patterns that belong to it (`GraphicsModule` owns `Hex.Notebooks.Render` and its Skia/Svg/CSharpMath files). The installer preserves the user's existing settings file on an update.

## Settings

Declare a flag, choice, number, text, or button-only link. The settings table uses the existing HIDL codecs for persisted values, including choice validation and numeric clamping. The Shell builds rows in the declared section for Dawn and Dusk. Numeric step, slider and unit guide the control. A link reveals another setting and has no file value.

Use `settings.Get(ExamplesModule.Interval)` and `settings.Set(ExamplesModule.Interval, value)` in feature code. Use `settings.ModuleEnabled(id)` for the configured switch and `HexModules.IsEnabled(id)` for the effective runtime gate. Module rows are user-only and hide with their module by default. A row can opt into workspace settings with `Scope: ModuleSettingScope.Workspace` and can stay visible with `HideWithModule: false`.

Definitions supply localisation keys. Put module copy in Dawn's `modules.<id>_title` and `modules.<id>_help` entries and installer copy in `installer.modules.<id>` and `installer.modules.<id>_help`. Existing Dawn `settings_catalog.module_<id>_title` and `_help` entries take precedence where present. For setting rows use `settings_catalog.<key>_title` and `_help`. Choices can supply a sentence for the row and labels and help per option under `settings_choices`. Use `ModuleSettingText` if the row needs explicit title or help keys. Search aliases use `settings_keywords.<key>`.

Register extra definitions through `HexModuleCatalog.Register(new HexModule(...))` before opening the settings window or loading the settings file. Registered definitions append persisted and visible rows after the built-in rows. Reopen an already-open window to see new rows. Use stable, unique setting keys. Legacy descriptors still register for runtime gating.

## Dependencies

Declare `requires: [GraphicsModule.Id]` on a definition. Keep dependencies in metadata and gate feature code with `HexModules.IsEnabled(id)`. A configured switch is available separately through `HexModules.IsConfigured(id)` or `settings.ModuleEnabled(id)`. Graphics owns the shared SVG and maths renderer. Notebooks depends on Graphics. Both take effect after a restart.

`HexModuleCatalog.Graph.TopologicalOrder` puts requirements before their dependents. The catalog records missing IDs and cycles in `Graph.Issues`. Invalid definitions remain visible in Hex · Modules and stay inactive. Runtime registration rebuilds and validates the graph, so registering a missing requirement can make a definition eligible.

Settings enable requirements automatically. Turning a requirement off asks you to confirm which dependent switches will also turn off. For `hex_settings_set`, use `cascade: true` to confirm a dependent disable. The installer updates its checkboxes together and keeps shared files while any selected module needs them. `--no-module` and its `--disable-module` alias apply for one process. They and `--no-ai` also block dependents.

## Runtime

`HexModules` (`Hex.Core/Modules/`) uses a bitmask / frozen snapshot (`EnabledSnapshot`) so `HexModules.IsEnabled(id)` executes in O(1) with zero allocations on hot paths. Feature code must gate on `HexModules.IsEnabled(id)` rather than checking raw `HexAi.Off` directly; `--no-ai` disables `HexModuleId.Agentic` and `HexModuleId.LocalAi` inside `HexModules`, and `--no-module` overrides configured state and dependents.

Attach behavior where its dependencies live, using `HexModules.OnEnabled` and `OnDisabled` on the simulation thread. The returned registration is disposable. Effective transitions run enable hooks in dependency order and disable hooks in reverse order. Pass `runForCurrentState: true` if a hook needs the active state at registration. Restart-required modules use the state loaded at startup.

Call `HexModules.RegisterHost(id, factory)` to make a host available. The feature calls `ActivateHost(id)` when first needed, and the factory runs only if the module is enabled. Dawn ticks active hosts on the simulation thread (`workTicks` -> `module_hosts`). A live disable releases the host through its lifecycle contract.

In Dawn, `DawnModuleContributions.Snapshot()` provides a zero-alloc cached snapshot once constructed, and `HasAgentHub` keeps `HexAgentHub` lazy until Agentic is actually used. See [Dawn module contributions](dawn-app.md#module-contributions) for commands, menus and live hooks in Dawn.

A face that follows another process's settings creates a Core `HexSettingsFollower` with its reader and initial settings. `Tick` reads a settled burst once after 200 ms and raises `Changed` with the previous and current settings and changed keys, on the caller's thread. Pass typed probes to follow a subset. `Reload` applies an in-app write immediately. Dispose the follower when the face ends.

## Give a module its own window

Declare the desktop face in one source file. The spec supplies its command-line match, identity, icon, log, startup markers and launch function. The launch function prepares app resources and supplies the window options and first scene.

```csharp
using Hex.Platform;
using Hex.Shell;

internal static class ExamplesProgram
{
    internal static HexAppSpec App { get; } = new HexAppSpec<string[]>(
        "Hex Examples",
        new HexAppIdentity("bogzxo.Hex.Examples", "hex-examples", "Hex Examples"),
        HexIdentity.ICON, HexIdentity.LOADING_COLOR, "examples.log",
        new("examples: main", "examples: engine made", "examples: scene made"),
        args => args.Arguments.Contains("--examples", StringComparer.OrdinalIgnoreCase) ? args.Arguments : null,
        Run);

    private static void Run(string[] args)
    {
        HexAppHost.RunWindow(App, new HexAppWindow(SelfTest: false), () => new ExamplesScene(args));
    }
}
```

Add the spec provider to `Program.DesktopFaces.Routes` before Dawn's catch-all route. Match the arguments before opening a logger or constructing a scene. Read settings only when the route needs them. Resolve relative paths while the caller's working directory is still current. A face can supply `forwardBeforeLog` so a forwarded launch leaves its resident's log alone. `HexAppHost` claims the identity and applies the common engine configuration, window chrome, loading color and frame defaults. It writes the face's trace markers when `HORIZON_LOG_STARTUP=1`.

### Residency and settings

Use `HexResident` with the face's pipe and register its verbs with `OnVerb`. Hand off launches with `HexInstance.Tell`. The resident gives handlers the original UTF-8 line on the simulation thread when the face calls `Tick`. Dusk uses dispatch for tabs and the drop-down window.

For a persistent face, supply a `HexResidentPolicy` with callbacks to drop resources and tell when release has finished. The resident handles close, hide, sleep and resume. Photos resumes when it gets a picture and brings the window forward when the picture is ready. Pass the effective settings to `ApplySettings` and tick the settings follower while the face sleeps. The follower schedules a wake after the debounce, including while the window is dormant.

### Look and shell actions

Create a `HexSceneLook` before the scene's content so its `HexFrame` puts the field of light underneath. Build the effect layer after the scene's content, then call `FollowAppearance`. Supply callbacks for dressing the surfaces and refreshing their focus fade. Call `Apply` after a settings change and `Tick` during updates. Dispose the look with the scene. Photos supplies its stage and filmstrip. Dusk supplies terminal panes and its terminal effects.

Use `HexShellActions` for reveal, recycle and default open, and for the Windows chooser, print and wallpaper actions. For file associations, declare a `HexAssociationSpec` in the engine-free Platform assembly and call `HexShellRegistration`. It tracks the face's Open with and Default apps registration so the installer and settings can take back the entries it owns.

### Self-tests

Use `HexSelfTestSteps<TStep>` to queue and report app self-test steps. Keep the face's pointer actions, fixtures and quit behavior in its scene. A face can supply `childSelfTest` in its app spec, with the suite name, child arguments, output prefix, timeout and optional pipe variable. Dawn's `SelfTestSuites` includes these declarations from the desktop routes. Photos declares the existing `photos` suite this way.
