# Making Hex feel native on Windows 11: plan

Status: plan, 2026-11-30. Planning only, no product code was changed.
Machine everything below was read and measured on: Windows 11 Pro build 26300, RTX 3060, one 3840 x 2160 display
at 60 Hz (the panel's maximum is 75 Hz), a desktop with no battery. Windows SDK 10.0.26100.0 is at
`D:\Windows Kits\10`, and every GUID, constant and vtable order quoted here should be checked against its headers
before use.

This is the Windows counterpart of `macos-native-plan.md` and `macos-native-plan-2.md`. It covers what Hex does on
Windows today, what a developer tool needs to feel like a Windows 11 program (judged against Windows Terminal,
VS Code, Visual Studio and Zed), a ranking by value per effort, and work packages with file ownership that does not
overlap, neither with each other nor with the Mac plan's packages.

Paths starting `horizon/` are in the engine repository, paths starting `hex/` in Hex. Line numbers were read on
2026-11-30 and drift; grep the symbol when one is off.

---

## 1. What exists today

A good deal is already there. The plan builds on it rather than replacing it.

### 1.1 Engine

| Area | Today on Windows | Where |
| --- | --- | --- |
| Windowing | Silk.NET 2.23 over GLFW. Custom frame: a `WS_POPUP` window given `WS_CAPTION \| WS_THICKFRAME \| WS_SYSMENU \| WS_MINIMIZEBOX \| WS_MAXIMIZEBOX`, with the whole window as client area (`WM_NCCALCSIZE` returns 0). | `Horizon.Platform.Desktop/Window/DesktopWindow.Frame.Windows.cs:21,38-65,124-131` |
| Snap Layouts | Done. `WM_NCHITTEST` returns `HTMAXBUTTON` over the UI's maximise button and the non-client mouse messages are handed back to GLFW as client ones. | `DesktopWindow.Frame.Windows.cs:213-238`, `Horizon.UI/Components/Containers/TitleBar.cs:729` |
| Aero Snap, shake, drag from maximised | Done by handing the drag to Windows: the UI hears the press, posts `BeginMove`, and `SystemDrag` sends `WM_NCLBUTTONDOWN` with `HTCAPTION`. It needs the left mouse button to be down, so **a finger or a pen cannot move the window by its title bar**. | `DesktopWindow.Frame.Windows.cs:82-101`, `DesktopWindow.Frame.cs:232-242` |
| Resize borders | Hit-tested inside the client area (`EdgeOf`). There is no invisible border outside the visible edge as system-framed windows have. | `DesktopWindow.Frame.Windows.cs:263-274` |
| System menu | None. The title bar is client area, so right click and Alt+Space show no system menu. | - |
| Corners | `SetWindowRgn` with `CreateRoundRectRgn`. A window region has no anti-aliasing and removes the DWM shadow. Hex's main window never calls it (only the installer does), so its corners are whatever DWM gives a window of these styles. `DWMWA_WINDOW_CORNER_PREFERENCE` is never set. | `DesktopWindow.Corners.cs:21-29`, `hex/Hex.Installer/InstallerScene.cs:131` |
| DWM attributes | Only `DWMWA_CLOAK`, to hide the window until its first frame. No dark mode, border colour or backdrop attribute. | `DesktopWindow.Reveal.cs:36,65` |
| DPI | Per-monitor: `WM_DPICHANGED` and `WM_GETDPISCALEDSIZE` are handled, the window is resized by the new screen's scale. Awareness is set by GLFW at run time, not by the manifest. | `DesktopWindow.Frame.Windows.cs:151-193`, `DesktopWindow.DisplayScale.cs:42-94`, `hex/Hex/app.manifest` |
| HDR | Advanced colour state, SDR white and luminance from `DisplayConfigGetDeviceInfo` and `IDXGIOutput6::GetDesc1`. The path structure read there already carries the refresh rate, which nothing uses. | `DesktopWindow.Hdr.Windows.cs:125-318,365-377` |
| Refresh rate | Never queried on Windows. | - |
| Frames | Vsync on picks Mailbox. A software limiter holds frames to a fixed 120 a second. | `Horizon/Graphics/Vulkan/Swapchain.cs:230-239`, `Horizon/Core/Windowing/WindowManager.cs:588-611`, `hex/Hex.Dawn/DawnProgram.cs:223-225` |
| Timers | An application does not call `timeBeginPeriod(1)`. Frame and tick waits use a high-resolution waitable timer per thread. Waits made with `WaitHandle.WaitOne(timeout)` do not. | `Horizon/Core/Threading/LoopTiming.cs:24-70,156-160` |
| Power | `GetSystemPowerStatus` polled every 10 s; Energy Saver is read as `SystemStatusFlag == 1`. No notification, no Efficiency Mode. | `Horizon.Platform.Desktop/Power/DesktopPower.cs:254-320` |
| Idle | Draw on change, slow ticks when idle, the window thread waits in `glfwWaitEventsTimeout`. | `Horizon/Core/Windowing/WindowManager.Application.cs`, `DesktopWindow.Waiting.cs:128-154` |
| Touch | `WM_POINTER` for `PT_TOUCH` through a `SetWindowSubclass` subclass. A pen and a touchpad go on to GLFW as the mouse. | `Horizon.Platform.Desktop/Input/WindowsTouch.cs:55,65-71` |
| Wheel | GLFW's `WM_MOUSEWHEEL` and `WM_MOUSEHWHEEL` as fractions of a notch, always marked not precise. No phase, no knowledge of the device. A pinch on a precision touchpad arrives as Ctrl+wheel. | `Input/SilkInputSource.cs:90-124` |
| Text | GLFW's `WM_CHAR`. Characters past the first plane are split into two events of one surrogate each. No IME composition events, and nothing tells the IME where the caret is. | `Input/Glfw/GlfwKeyboard.cs:87-108`, `Input/DesktopInput.cs:153-156` |
| Composition events | The engine side exists from the Mac work: `InputEvent.Composition`, routing to the focused control, and the caret rectangle published by text controls. | `Horizon/Input/InputEvent.cs:21,85-90`, `Horizon.UI/UICompositor.Input.cs:54`, `Horizon.UI/Components/UIComponent.cs:907` |
| Clipboard | Text and PNG read through Win32 directly. | `Input/WindowsClipboard.cs`, `Input/Glfw/GlfwKeyboard.cs:26-27` |
| File drop | OLE drop target with hover feedback. | `Window/WindowsDropTarget.cs` |
| Hot keys, drop-down window | `RegisterHotKey`, the quake-style slide. | `DesktopWindow.Quake.cs`, `DesktopWindow.Frame.Windows.cs:241-243` |
| Terminal | ConPTY with flags 0, and the default-terminal handoff. | `Horizon/Core/Processes/PseudoTerminal.Windows.cs:45,221`, `PseudoTerminal.HandedOver.cs` |
| Shared seams, all without a Windows provider | `IPlatformAppearance`, `IPlatformAttention`, `IPlatformHaptics`, `IPlatformNotifications`, `IPlatformBiometrics`, `IPlatformDialogs`. `IPlatformPower` has the polling provider above. | `Horizon/Platform/*.cs`, `DesktopHost.cs:93-120` |

### 1.2 Hex

* **Identity:** each mode and build claims its own AppUserModelID before its window is made
  (`bogzxo.Hex.Dawn`, `bogzxo.Hex.Dusk`, with `.Debug` or `.Dev`), `hex/Hex.Shell/HexIdentity.cs:51-52,62-67`.
* **Explorer:** "Open in Hex" verbs for files, folders and folder backgrounds under `HKCU\Software\Classes`, and Hex's
  folder on the user's PATH, both as settings rows (`Hex.Shell/Platform/HexExplorerMenu.cs`, `HexUserPath.cs`,
  `Hex.Shell/Settings/WindowsSource.cs`). No file types are registered, so Hex is not in "Open with".
* **Installer:** per-user install, Start menu and desktop shortcuts, App Paths, Installed Apps entry
  (`Hex.Installation/PlatformRegistration.cs:66-109`). Shortcuts are made by `WScript.Shell` through PowerShell
  (`:134-140`), which cannot write the `System.AppUserModel.ID` property a shortcut needs to match a process that
  claims an explicit AppUserModelID.
* **Start with Windows:** the user Run key (`Hex.Dawn/Shell/HexStartup.cs:59-70`).
* **Secrets:** the Hex Link key is wrapped with DPAPI (`Hex.Core/Link/HexLinkSecrets.cs:70-73`).
* **Spelling:** `ISpellCheckerFactory` through raw COM (`Hex.Core/Editing/WindowsSpelling.cs`), the precedent for
  COM without generated wrappers.
* **Appearance:** `DawnScene.Appearance.cs` already applies `PlatformAppearance` accent, reduce motion, reduce
  transparency and increased contrast on any platform (`:23-29,55-60,83-95`). Following light and dark needs a
  provider on the host, which only a Mac has (`:62`), and the setting defaults off outside a Mac
  (`Hex.Core/Settings/HexSettings.cs:96-103`).
* **Notifications:** agent approvals are posted through `PlatformNotifications` whenever a provider says it is
  supported, with no Mac check (`Hex.Dawn/Shell/DawnScene.MacNative.cs:71,103-104`). A Windows provider lights this up
  without a Hex change.
* **Dock code:** badge, attention and menu are gated to a Mac (`Hex.Dawn/Shell/DawnScene.MacDock.cs:25`).
* **Manifest:** `hex/Hex/app.manifest` has only the execution level and the console allocation policy. No
  `supportedOS`, no `dpiAwareness`, no `longPathAware`.
* **Releases:** CI publishes NativeAOT for win-x64 and win-arm64 and a setup EXE for both
  (`hex/.github/workflows/build.yml`, `hex/docs/installer.md`).

---

## 2. Findings that shape the plan

### 2.1 Frame pacing on Windows

The Mac plan's findings 1 to 4 (`macos-native-plan-2.md` section 2.1) hold on Windows too: the 120 is a constant, the
limiter is not locked to the display, the calm rate does not divide the refresh rate, and leaving calm relies on
hand-written `RequestSmooth` calls. Windows adds three of its own.

1. **On this PC Hex draws twice the frames the screen shows.** The display is 60 Hz, the limiter allows 120, and
   Mailbox throws away every second frame. At 3840 x 2160 that is the whole UI composed and submitted twice per
   refresh while anything moves. The frame the display picks is between 0 and 8 ms old at an arbitrary phase, so
   interpolated motion is shown with uneven steps.
2. **Waits with a timeout are rounded up to the system timer tick.** An application skips `timeBeginPeriod(1)`
   (`LoopTiming.cs:156-160`), which is right for energy, and its frame and tick waits use the high-resolution timer.
   The calm path does not: the render thread waits with `calmWake.WaitOne(ms)`
   (`WindowManager.Application.cs:411-418`) and the simulation with `wake.WaitOne(TimeSpan)`
   (`SimulationLoop.cs:253,265`). With the default 15.625 ms tick, a 20.8 ms frame wait ends at about 31 ms and a
   41.7 ms tick wait at about 47 ms. So while an agent's reply streams in, frames arrive at an irregular 32 or so a
   second against ticks at about 21, and the blend between ticks is fed uneven intervals. This is derived from the
   code, not yet measured. It is the Windows-specific candidate for "laggy at times" after the throttling work, and
   the first thing package W1 measures.
3. **Nothing reacts to the display.** No refresh rate, no vertical blank signal, no reaction to moving between a
   60 Hz and a 144 Hz monitor, no request for the higher rate on a laptop with Dynamic Refresh Rate.

What already works and must be kept: an idle Hex draws one frame a second and its window thread sleeps in the
message queue; input wakes all three threads at once; the global timer is left alone.

### 2.2 Chrome

The frame work is solid (snap, maximise on any monitor, DPI moves). What is missing follows from one design choice:
the title bar is client area and the UI asks for a drag after it hears the press. Returning `HTCAPTION` from
`WM_NCHITTEST` for the empty part of the bar, which the SDL path already does through `SetDragArea`
(`DesktopWindow.HitTest.cs:137-151,209-224`), gives the system menu, touch and pen dragging, double-click by the
system's own timing and a drag that starts without a tick of delay.

### 2.3 Input

Committed text works, including dead keys and AltGr. The gaps are composition (CJK users see the IME's floating
window in the wrong place and no inline text), a touchpad treated as a wheel, and a pen treated as a mouse.

### 2.4 Shell

Hex has an identity but does nothing with it: no progress on the taskbar button, no flash when an agent needs an
answer, no jump list, no toast.

---

## 3. Coverage of the brief

Cost: S is under a day, M is one to three days, L is more than three, for one agent. Risk is said where it is not low.

### 3.1 Frame pacing and power

**Division of work with the Mac plan.** `macos-native-plan-2.md` WP1 owns the policy: `FramePacer`, the demand levels,
whole-divisor rates, `WindowManager*.cs`, `Swapchain.cs`, the trace (`HORIZON_FRAME_TRACE`) and the switch back
(`HORIZON_PACING=legacy`). That policy is platform neutral and is what fixes findings 1 to 4 of that plan on Windows
as well. This plan supplies the Windows half: the display's clock, waits that keep time, and power.

**Refresh rate.** `MonitorFromWindow`, `GetMonitorInfoW` for the GDI device name, `QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS)`
and the path's `targetInfo.refreshRate` rational, which gives 59.94 as 59.94 (the walk is the one at
`DesktopWindow.Hdr.Windows.cs:166-239`, the field is declared at `:373`). Fallback
`EnumDisplaySettingsExW(ENUM_CURRENT_SETTINGS).dmDisplayFrequency`. Re-read on `WM_DISPLAYCHANGE` and when the window
changes monitor (the hooks at `DesktopWindow.Frame.Windows.cs:201-208`). Cost S.

**Variable refresh.** Windows has no public call that says "this window is being shown with VRR". What can be read:
the minimum of the range is not exposed either, so `MinRefreshHz` equals `RefreshHz` unless Dynamic Refresh Rate is
on. With G-Sync or FreeSync in a window, presenting at a steady rate at or below the maximum is the right behaviour
and needs no special case. Dynamic Refresh Rate (laptops that switch between 60 and 120) is driven by content: the
app asks for the higher rate with `DCompositionBoostCompositorClock(TRUE)` (dcomp.dll, build 22000) and lets go with
`FALSE`. That maps to the pacer's Interactive and Animating levels. Cost S, cannot be verified on this PC.

**Vertical blank signal.** Three sources, tried in this order:

1. `IDXGIOutput::WaitForVBlank` on the output that holds the window (vtable slot 10; the factory and output
   enumeration already exists at `DesktopWindow.Hdr.Windows.cs:241-318`). Per monitor, no device needed.
2. `DCompositionWaitForCompositorClock(0, NULL, timeoutMs)` (build 22000). Returns at once with
   `STATUS_GRAPHICS_PRESENT_OCCLUDED` when the display is off. A developer report says it ticks with the primary
   display only when monitors differ; that is unconfirmed, which is why it is second.
3. `DwmFlush()`.

The time of the next blank comes from `DwmGetCompositionTimingInfo(NULL, &info)`: `qpcVBlank + qpcRefreshPeriod`.
`Stopwatch` ticks are QPC ticks on Windows, so the value passes straight through. Per-monitor statistics on Windows
11 come from `DCompositionGetFrameId`, `DCompositionGetStatistics` and `DCompositionGetTargetStatistics`.

Whether waiting on the blank helps with Mailbox has to be measured. A frame started right after blank N is
composed by DWM at N+1 at the earliest, which is a refresh of latency a later start would avoid. So the Windows
provider first reports the rate only (`HasVsyncSignal` false), which already halves the frames drawn on this PC, and
turns the signal on behind `HORIZON_WIN_VSYNC=on` once WP1's trace shows fewer missed refreshes with it. Presenting
stays Mailbox. `VK_EXT_present_timing` is not relied on. Cost M with the measuring, risk medium.

**Waits that keep time.** A helper `LoopTiming.WaitFor(WaitHandle wake, double seconds)`: the thread's
high-resolution waitable timer (`CreateWaitableTimerExW` with `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`, already made at
`LoopTiming.cs:91-109`) and the event's handle in one `WaitForMultipleObjects`. Used for the simulation's calm and
idle waits (`SimulationLoop.cs:253,265`) and offered to WP1 for every render-thread wait with a timeout
(`WindowManager.Application.cs:416`). Off Windows it is `WaitOne` as now. `timeBeginPeriod` stays unused. Cost S.
This is the one change in this plan that is aimed straight at the lag, and it does not depend on anything else.

**Energy Saver and power source.** `PowerSettingRegisterNotification` (powrprof.dll) with `DEVICE_NOTIFY_CALLBACK` for:

| Setting | GUID | Data |
| --- | --- | --- |
| `GUID_ENERGY_SAVER_STATUS` (24H2 and later; winnt.h:17765) | `550E8400-E29B-41D4-A716-446655440000` | `ENERGY_SAVER_STATUS`: off, standard, high savings |
| `GUID_POWER_SAVING_STATUS` (older builds; winnt.h:17751) | `E00958C0-C213-4ACE-AC77-FECCED2EEEA5` | 0 or 1 |
| `GUID_ACDC_POWER_SOURCE` | `5D3E9A59-E9D5-4B00-A6BD-FF34FF516548` | 0 AC, 1 battery, 2 UPS |
| `GUID_CONSOLE_DISPLAY_STATE` | `6FE69556-704A-47A0-8F24-C28D936FDA47` | 0 off, 1 on, 2 dimmed |

The callback is invoked once with the current value at registration, so no first poll is needed. This replaces the
10 s poll (`DesktopPower.cs:284-305`); a change now reaches the pacer at once. Optional:
`PowerRegisterForEffectivePowerModeNotifications` for the power mode slider. `ThermalLevel` stays `Nominal`: Windows
has no thermal state an unprivileged program can read. Cost S.

**Hidden when nobody can see it.** Minimised is known. Added: `DWMWA_CLOAKED` (the window is on another virtual
desktop), display off (`GUID_CONSOLE_DISPLAY_STATE`), session locked (`WTSRegisterSessionNotification`,
`WM_WTSSESSION_CHANGE`). All three map to the pacer's Hidden level. A window fully covered by other windows is not
detected; Windows has no call for it short of walking the z-order, and that is left out. Cost S.

**Efficiency Mode (EcoQoS).** Hex's process also carries agents' pipes, the MCP server, terminal parsing and Link
sync, and those must not slow down because the window is minimised. So:

* While hidden, the **render and simulation threads** get
  `SetThreadInformation(thread, ThreadPowerThrottling, &{Version 1, THREAD_POWER_THROTTLING_EXECUTION_SPEED, on})`.
  Worker threads are untouched.
* The **whole process** gets `SetProcessInformation(process, ProcessPowerThrottling, &{Version 1,
  PROCESS_POWER_THROTTLING_EXECUTION_SPEED, on})` only while `WindowManager.Dormant` is true (the resident process
  asleep with its window hidden) and Hex says nothing is running.
* Both are undone before the window is shown again.

Child processes do not inherit either. Cost S, risk: a throttled thread left throttled, covered by a check.

**Keeping the PC awake.** While an agent is working or a task is running the PC should not sleep:
`PowerCreateRequest` with a reason string and `PowerSetRequest(handle, PowerRequestSystemRequired)`, cleared when the
last one ends. The Mac plan's WP4 holds an activity assertion for the same events; section 5 asks for one shared
interface. Cost S.

### 3.2 Window chrome

| Feature | API | Today | Cost and risk |
| --- | --- | --- | --- |
| Snap Layouts on the maximise button | `WM_NCHITTEST` returning `HTMAXBUTTON` | Done (`DesktopWindow.Frame.Windows.cs:213-238`). Verify on 26300, including Win+Z. | none |
| Caption by hit test | `HTCAPTION` for the bar outside its holes, from the drag area the title bar already publishes on SDL | UI-driven drag | M. Risk medium: the UI no longer hears presses on the empty bar, so its double-click and drag code has to step aside on Windows as it does on Wayland. Switch: `HORIZON_WIN_CAPTION=ui`. |
| System menu | Free with `HTCAPTION` (right click, Alt+Space through `WM_SYSCOMMAND`/`SC_KEYMENU`, which GLFW currently swallows) | none | in the row above |
| Touch and pen drag of the window | Free with `HTCAPTION` | not possible (`:85-87`) | in the row above |
| Resize borders outside the visible edge | In `WM_NCCALCSIZE`, let `DefWindowProc` take the left, right and bottom borders and give back only the top; top edge by hit test over `GetSystemMetricsForDpi(SM_CYSIZEFRAME) + SM_CXPADDEDBORDER` | inside the client area | M. Risk medium: client size no longer equals window size on three sides, which touches maximised and fullscreen sizing. Switch: `HORIZON_WIN_FRAME=full`. Do after the caption change, measured separately. |
| Rounded corners and shadow | `DwmSetWindowAttribute(DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2)` on build 22000 and later; keep `SetWindowRgn` only below that | region (`DesktopWindow.Corners.cs:21-29`) | S. The system's radius is fixed at 8 px (4 with `DWMWCP_ROUNDSMALL`), so a skin's own radius is not honoured on Windows 11. |
| Dark frame | `DWMWA_USE_IMMERSIVE_DARK_MODE = 20`, following the theme Hex draws | none | S |
| Border colour | `DWMWA_BORDER_COLOR = 34`, the theme's window edge or `DWMWA_COLOR_DEFAULT` | none | S |
| Mica or Acrylic | `DWMWA_SYSTEMBACKDROP_TYPE = 38` (`DWMSBT_MAINWINDOW`, `DWMSBT_TRANSIENTWINDOW`, `DWMSBT_TABBEDWINDOW`), build 22621 | none | L, risk high, see below |
| Per-monitor DPI v2 | manifest `dpiAwareness` `PerMonitorV2`; the message handling exists | set at run time by GLFW | S |
| Taskbar, jump list, toasts | section 3.4 | | |

**Mica is a spike, not a package.** The backdrop only shows where the window's own pixels are transparent. The
swapchain prefers opaque composition (`Swapchain.cs:159-166`), and Vulkan surfaces on an HWND generally offer nothing
else on Windows drivers. The known route is to present through a DirectComposition swapchain with premultiplied alpha
and share images with Vulkan (`VK_KHR_external_memory_win32`), which is a second presentation path in the engine. Hex
already has its own glass materials. Recommendation: one day to read `supportedCompositeAlpha` on the 3060 and try
`DwmExtendFrameIntoClientArea`; stop there unless premultiplied alpha is offered.

### 3.3 Input

**IME (IMM32).** A subclass of the window handles the composition messages GLFW ignores:

* `WM_IME_SETCONTEXT`: clear `ISC_SHOWUICOMPOSITIONWINDOW` from `lParam` and pass on, so the system stops drawing its
  own composition text and keeps its candidate list.
* `WM_IME_STARTCOMPOSITION`: handled, no default window.
* `WM_IME_COMPOSITION`: with `GCS_COMPSTR`, read `ImmGetCompositionStringW` for `GCS_COMPSTR`, `GCS_CURSORPOS` and
  `GCS_COMPATTR`, and raise `InputEvent.Composition(text, cursor, length)`. With `GCS_RESULTSTR`, raise one
  `InputEvent.Typed` with the whole string and return 0, so the commit is not typed again through `WM_CHAR`.
* `WM_IME_ENDCOMPOSITION`: an empty composition.
* Caret position: `ImmSetCompositionWindow` (`CFS_POINT | CFS_FORCE_POSITION`) and `ImmSetCandidateWindow`
  (`CFS_EXCLUDE` with the caret rectangle), fed by the rectangle text controls already publish
  (`UIComponent.cs:907`), which today stops at `DesktopInput.cs:155`. `WM_IME_REQUEST` with
  `IMR_QUERYCHARPOSITION` answers from the same rectangle.

The code editor and text box already draw a composition and insert only the commit. IMM32 is chosen over the Text
Services Framework because every Microsoft IME, the emoji panel (Win+.), voice typing (Win+H) and clipboard history
still deliver through it for a window that is not TSF-aware. TSF (`ITfThreadMgr`, `ITextStoreACP2`) is needed for
reconversion with surrounding text, the touch keyboard appearing by itself and dictation commands; it is a package
of its own for later, and would reuse the text context the Mac plan's WP3 publishes. Cost M. Risk medium: a
committed string typed twice, covered by a unit test of the message handling.

**Emoji and characters past the first plane.** `GlfwKeyboard.HearChar` sends two events of one surrogate each
(`:97-103`); they are joined into one `Typed` event. Cost S.

**Touch keyboard.** `IInputPaneInterop::GetForWindow` (IID `75CF2C57-9195-4931-8332-F0B409E916AF`, activation factory
of `Windows.UI.ViewManagement.InputPane`) gives `IInputPane2` with `TryShow` and `TryHide`; `IInputPane.Showing`
reports the covered rectangle. Driven by `IPlatformInput.SetTextInputActive`, which the UI already calls when a
finger focuses a text control (`Horizon.UI/UICompositor.Touch.cs:391`). Cost S to M.

**Wheel and precision touchpad, step 1.** A subclass takes `WM_MOUSEWHEEL` and `WM_MOUSEHWHEEL` before GLFW:

* `GetCurrentInputMessageSource` says whether the message came from a touchpad (`IMDT_TOUCHPAD`, 0x10) or a mouse.
* A touchpad's deltas, and any delta that is not a multiple of `WHEEL_DELTA`, are marked `ScrollPrecise`.
* Lines per notch and characters per notch come from `SystemParametersInfoW(SPI_GETWHEELSCROLLLINES)` and
  `SPI_GETWHEELSCROLLCHARS`, re-read on `WM_SETTINGCHANGE`. A value of `WHEEL_PAGESCROLL` scrolls a page.
* Signs stay as GLFW gives them today, pinned by a unit test.

Cost S. Testable here with posted messages.

**Precision touchpad, step 2.** Phases (fingers on, lifted, inertia) and a real pinch factor need DirectManipulation,
as Chromium and Firefox use it: `IDirectManipulationManager` (CLSID `54E211B6-3650-4F75-8334-FA359598E1C5`), a
viewport on the window with translation, inertia, rails and scaling in manual-update mode, `SetContact` on
`DM_POINTERHITTEST` (0x0250) for `PT_TOUCHPAD` (5), and a viewport event handler that turns status changes into
`ScrollPhase` and content transforms into scroll and `Magnify` events. That would give Windows the rubber band and
glide code the Mac work added. Cost L, risk medium to high, and it cannot be verified on this PC: there is no
touchpad, and synthetic pointer injection covers touch and pen only.

**Pen.** `WindowsTouch` takes `PT_PEN` as well: `GetPointerPenInfo` for pressure (0 to 1024), tilt, and the barrel
and eraser flags, raised as `PointerKind.Pen` events with `Pressure`. Hover is `WM_POINTERUPDATE` without
`POINTER_FLAG_INCONTACT`. Behind `HORIZON_WIN_PEN=on` until the UI is shown to treat a pen as it treats the mouse
today. Cost M, value low for an editor.

**Haptics.** `Windows.Devices.Haptics.InputHapticsManager` (UniversalApiContract 19, build 26100, marked experimental
in the documentation). Statics IID `7BB40F77-E187-5322-844E-AA58223C281A`: `IsSupported`, `IsHapticDevicePresent`,
`GetForCurrentThread`. Instance IID `040E91DF-BB3A-507C-9E25-A2D2C685B2E5`:
`TrySendHapticWaveform(waveform, fallback)`. Waveform ids are read from `KnownSimpleHapticsControllerWaveforms` at run
time. It is per thread, so it is called on the window's thread. A pen's own motor is
`PenDevice.SimpleHapticsController`. The provider maps the Mac plan's `HapticFeedback` kinds: Snap to a soft click,
Detent and Limit to a press, the rest to a click. Cost S to M once the WinRT helper exists. This PC has no haptic
device, so only "supported, no device, no call fails" can be checked here.

### 3.4 System

**Taskbar.** `ITaskbarList3` (CLSID `56FDF344-FD6D-11D0-958A-006097C9A090`, IID
`EA1AFB91-9E28-4B86-90E9-9E9F8A5EEFAF`) after the `TaskbarButtonCreated` registered message:
`SetProgressState` and `SetProgressValue` for tasks, `SetOverlayIcon` for a count of approvals waiting (a small
32-bit icon drawn in memory and made with `CreateIconIndirect`). Attention is `FlashWindowEx`
(`FLASHW_TRAY | FLASHW_TIMERNOFG` once, `FLASHW_ALL | FLASHW_TIMERNOFG` until looked at). Cost S to M.

**Jump list.** `ICustomDestinationList` (CLSID `77F10CF0-3DB5-4966-B520-B7C54FD35ED6`) with `SetAppID`, a
"Workspaces" category of `IShellLinkW` items (`Hex.exe "<folder>"`, title through `IPropertyStore` and `PKEY_Title`)
and user tasks (New Window, New Scratchpad, Open Dusk). Entries are command lines, not callbacks; the single-instance
pipe (`Hex.Shell/HexInstance.cs`) already hands a started Hex's arguments to the one that is running. A pinned
button and the running window only share one taskbar button and one jump list if the shortcut carries the same
AppUserModelID, which the installer's shortcuts do not (section 1.2). Cost M.

**Thumbnail toolbar.** `ITaskbarList3::ThumbBarAddButtons` for run and stop. Low value, later.

**Toasts.** WinRT `ToastNotificationManager` called through raw COM, because the platform assembly is one
cross-platform `net11.0` assembly and has to stay NativeAOT-safe:

* Identity: `HKCU\Software\Classes\AppUserModelId\<id>` with `DisplayName` and `IconUri`, written by Hex at start
  the way it writes the Explorer verbs. Microsoft's documentation shows this key under HKLM and older guidance asks
  for a Start menu shortcut with the id; whether HKCU alone is enough on build 26300 is the first thing the package
  checks, with the shortcut from package W6 as the fallback.
* `RoGetActivationFactory` for `IToastNotificationManagerStatics` (`50AC103F-D235-4598-BBEF-98FE4D1A3AD4`),
  `CreateToastNotifierWithId`; `Windows.Data.Xml.Dom.XmlDocument` with `IXmlDocumentIO::LoadXml`;
  `IToastNotificationFactory` (`04124B20-82C6-4229-B109-FD9ED4662B53`); `IToastNotifier::Show`
  (`75927B93-03F3-41EC-91D3-6E5BAC1B38E7`); `IToastNotification2` for tag and group
  (`9DFB9FD1-143A-490E-90BF-B9FBA7132DE7`).
* Actions come back through `Activated`, a COM callback object Hex builds by hand, read as
  `IToastActivatedEventArgs::Arguments` (`E3BF92F3-C197-436F-8265-0625824F8DAC`). This works while Hex runs, which is
  the only time it posts.
* `PlatformNotificationRequest` maps to the `ToastGeneric` template: title, subtitle and body as text lines, the two
  action titles as `<action>` elements, `Group` to the toast group, `Urgency` passive to `SuppressPopup`, time
  sensitive to `scenario="urgent"`, `Sound` false to `<audio silent="true"/>`.
* `Permission` reads `IToastNotifier::Setting`; `RequestPermission` does nothing, Windows has no prompt.

Cost M to L. Risk medium: hand-written WinRT calls; a wrong vtable slot is a crash, so every call is checked against
the IDL and failures turn the provider off for the session.

**Focus and Do Not Disturb.** Windows holds toasts back by itself. Hex additionally asks
`SHQueryUserNotificationState` before flashing the taskbar or playing a sound, and stays quiet for `QUNS_BUSY`,
`QUNS_RUNNING_D3D_FULL_SCREEN`, `QUNS_PRESENTATION_MODE` and `QUNS_QUIET_TIME`. Cost S.

**Light, dark, accent, contrast.** A Windows `IPlatformAppearance`:

| Property | Source |
| --- | --- |
| `IsDark` | `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme` |
| `Accent` | `HKCU\Software\Microsoft\Windows\DWM\AccentColor` (ABGR), or `DwmGetColorizationColor` |
| `IncreaseContrast` | `SystemParametersInfoW(SPI_GETHIGHCONTRAST)`, `HCF_HIGHCONTRASTON` |
| `ReduceMotion` | `SPI_GETCLIENTAREAANIMATION` off |
| `ReduceTransparency` | `...\Personalize\EnableTransparency` 0 |
| `Changed` | `WM_SETTINGCHANGE` with `ImmersiveColorSet`, `WM_DWMCOLORIZATIONCOLORCHANGED`, `WM_THEMECHANGED`, `WM_SYSCOLORCHANGE` |

Hex already consumes all of it; the one gap is that following light and dark looks only at the host's provider
(`DawnScene.Appearance.cs:49-50,62`). In a contrast theme Hex also turns glass off and uses the system colours
(`GetSysColor`) for text, background and highlight. Cost S to M.

**File associations.** Per user, never taking a default (Windows 11 does not let a program do that):
a ProgID `bogzxo.Hex.File` with `shell\open\command`, `HKCU\Software\Classes\Applications\Hex.exe` with
`FriendlyAppName` and `SupportedTypes`, `OpenWithProgids` under each extension, and `RegisteredApplications` with a
`Capabilities` key so Hex is listed under Settings, Default apps. `SHChangeNotify(SHCNE_ASSOCCHANGED)` afterwards.
Also the `hex:` URL protocol, which `Hex.Dawn/Shell/HexUrlRouter.cs` already understands. Cost S to M.

**Explorer context menu.** The verbs exist. On Windows 11 they are under "Show more options"; the first-level menu
takes an `IExplorerCommand` from a package with identity, which means a signed sparse package. Blocked on code
signing, see the open questions.

**Windows Hello.** `IUserConsentVerifierInterop::RequestVerificationForWindowAsync` (IID
`39E050C3-4E74-441A-8DC0-B81104DF949C`) behind `IPlatformBiometrics`, with the async result polled through
`IAsyncInfo::Status`. The provider is small; what Hex Link should ask consent for (showing a pairing code, approving
a new device, using the link key) is the Link workstream's decision. Cost M, optional.

**Share target.** Needs package identity, same blocker as the context menu. Sharing out
(`IDataTransferManagerInterop::ShowShareUIForWindow`) is possible but of little use to an editor. Not planned.

**Dev Drive.** `DeviceIoControl(FSCTL_QUERY_PERSISTENT_VOLUME_STATE)` on the workspace's volume with the
`PERSISTENT_VOLUME_STATE_DEV_VOLUME` flag, plus the file system name from `GetVolumeInformationByHandleW`. A
workspace on NTFS gets one dismissible line on the welcome checklist saying a Dev Drive makes builds and git faster,
with a link to Microsoft's set-up page. Never shown again once dismissed. Cost S.

**Terminal.** Three measured steps, each kept only if the Dusk self tests stay green:

1. Pass the resize quirk flag to `CreatePseudoConsole` (`PseudoTerminal.Windows.cs:45`) so the console host stops
   repainting the screen on a resize the terminal reflows itself. The SDK header declares only
   `PSEUDOCONSOLE_INHERIT_CURSOR`; the others are in the open-source console headers and must be read from there.
2. Ship the newer `conpty.dll` and `OpenConsole.exe` from the `Microsoft.Windows.Console.ConPTY` package beside
   Hex, for both architectures, and prefer it over the inbox one. About 1 MB.
3. Check that Hex is offered as the default terminal on 26300 (`Hex.Shell/Platform/HexDefaultTerminal.cs`).

Cost S to M.

**Native file dialogs.** `IFileOpenDialog` and `IFileSaveDialog` behind the existing `IPlatformDialogs`, as the Mac
has. Not in the brief; ranked for later.

### 3.5 ARM64 (Snapdragon)

No ARM64 Windows machine was available, so this is a list of checks, not findings.

* **Build:** CI already publishes win-arm64. To verify on hardware: every native library in the output is ARM64
  (GLFW, SDL2 for audio, Slang, SkiaSharp, Onigwrap for TextMate, the debugger and language-server downloads), and
  none is run under x64 emulation by accident.
* **Vulkan:** the engine now asks for Vulkan 1.4 (push descriptors, host image copy). Whether Qualcomm's Adreno X
  driver offers that is unknown and is the largest risk for Hex on Snapdragon; the D3D12 mapping layer
  ("Vulkan Compatibility Pack") is not a substitute.
* **Power:** these laptops usually have a 60 to 120 Hz panel with Dynamic Refresh Rate, so the compositor clock boost
  matters most here. Efficiency Mode steers work to efficiency cores on hybrid Intel and affects frequency on
  Snapdragon. The high-resolution waitable timer exists on ARM64.
* **Everything in this plan** is plain Win32, COM and WinRT with no architecture-specific code; structure packing is
  the same on x64 and ARM64.

---

## 4. Ranking by user value per effort

Value: how much a Windows user notices (5 is "feels broken without it"). The order is value for effort.

| # | Feature | Value | Effort | Package |
| --- | --- | --- | --- | --- |
| 1 | Calm and idle waits that keep time | 5 | S | W1 |
| 2 | Frame cap follows the display; blank signal if the trace supports it | 5 | S here, the policy is Mac WP1's | W1 |
| 3 | PC stays awake while agents or tasks run | 4 | S | W1 |
| 4 | Taskbar progress, flash for attention, badge for approvals | 4 | S-M | W3 |
| 5 | Light, dark, accent and contrast follow Windows | 4 | S-M | W2 |
| 6 | Rounded corners with shadow, dark frame, border colour | 4 | S | W2 |
| 7 | Caption by hit test: system menu, touch and pen drag | 4 | M | W2 |
| 8 | Toast when an agent needs an answer or a task ends | 4 | M-L | W3 |
| 9 | Jump list of workspaces and tasks | 4 | M | W3, shortcut id in W6 |
| 10 | "Open with" file types, shortcut identity, installer choices | 4 | S-M | W6 |
| 11 | IME composition inline, candidates at the caret | 4 (5 for CJK) | M | W4 |
| 12 | Energy Saver at once; hidden when cloaked, locked or display off; Efficiency Mode | 3 | S | W1 |
| 13 | Wheel: touchpad known, system line count, precise deltas | 3 | S | W5 |
| 14 | Manifest: `supportedOS`, `PerMonitorV2`, long paths | 3 | S | W0 |
| 15 | Emoji as one event; picture and file clipboard formats | 3 | S | W4 |
| 16 | Resize borders outside the visible edge | 3 | M | W2, second step |
| 17 | Dev Drive advice | 2 | S | W6 |
| 18 | Touch keyboard | 2 | S-M | W4 |
| 19 | Terminal: resize quirk, newer ConPTY | 2 | S-M | W6 |
| 20 | Touchpad phases and pinch (DirectManipulation) | 3 | L | W5, second step, needs hardware |
| 21 | Windows Hello provider | 2 | M | W6, optional |
| 22 | Pen pressure and eraser | 2 | M | W5 |
| 23 | Haptic touchpad and pen | 1-2 | S-M | W5, needs hardware |
| 24 | Native file dialogs | 3 | M | later |
| 25 | Thumbnail toolbar | 1 | M | later |
| 26 | Mica or Acrylic | 2 | L, high risk | spike only |
| 27 | First-level Explorer menu, share target | 3 | L, needs signing | blocked |
| 28 | Text Services Framework text store | 3 | L+ | later, own plan |
| 29 | UI Automation (Narrator) | 3 (5 for those who need it) | L+ | own plan |

---

## 5. Shared platform interfaces

`macos-native-plan-2.md` section 6 proposes the shared shapes and gives them to its WP0. This plan takes them as
written, answers its question about `WaitForVsync`, and lists what Windows needs added. Everything in this section is
**provisional** until both plans' owners agree.

### 5.1 `IPlatformDisplayTiming` and `WaitForVsync`: accepted

Accepted as written: `DisplayTiming(RefreshHz, MinRefreshHz, VariableRefresh)`, `Current`, `Changed`,
`HasVsyncSignal`, `WaitForVsync(int timeoutMs, out long targetTicks)`, `SetPreferredRate(double)`. Windows fills it
as follows.

| Member | Windows |
| --- | --- |
| `RefreshHz` | `QueryDisplayConfig` path refresh rate of the monitor holding the window |
| `MinRefreshHz` | equal to `RefreshHz`; 60 when Dynamic Refresh Rate is known to be on |
| `VariableRefresh` | false unless Dynamic Refresh Rate is detected; windowed G-Sync and FreeSync cannot be asked about |
| `Changed` | `WM_DISPLAYCHANGE`, or the window on another monitor |
| `HasVsyncSignal` | false at first, true behind `HORIZON_WIN_VSYNC=on` until the trace settles it |
| `WaitForVsync` | `IDXGIOutput::WaitForVBlank`, then the compositor clock, then `DwmFlush` |
| `targetTicks` | `qpcVBlank + qpcRefreshPeriod` from `DwmGetCompositionTimingInfo`, already in Stopwatch ticks |
| `SetPreferredRate` | `DCompositionBoostCompositorClock(rate > 60)`; otherwise nothing |

Three things this plan asks of the contract and of WP1's use of it:

1. **A provider never returns early.** The Windows sources return at once when the display is off or the output is
   gone. The contract should say that a provider which cannot wait on the display sleeps out the timeout itself and
   returns false, so the render loop cannot spin.
2. **The pacer works from `RefreshHz` alone.** The Mac plan already says the timer path takes its rate from the
   provider on Windows and Linux. Windows will run that way first.
3. **An optional late start.** With Mailbox, a frame started at a blank waits most of a refresh to be shown. If the
   trace shows it, the pacer may delay the start to `targetTicks` minus the measured cost of a frame and a margin.
   This is WP1's code; it is a request, not a condition.

### 5.2 Power, haptics, notifications, clipboard, spelling, appearance: accepted

* `ThermalLevel` on `IPlatformPower`: accepted. Windows reports `Nominal`.
* `HapticFeedback` and `HapticPolicy` on `PlatformHaptics`: accepted. Windows registers a provider only when
  `InputHapticsManager` reports a device.
* Notification additions (`Group`, `Urgency`, `Sound`, `Permission`, `RequestPermission`): accepted, mapped as in
  section 3.4. The settings row's button opens `ms-settings:notifications` on Windows.
* `ClipboardPicture.Writer` and `Files`: accepted. Windows sets them (`CF_DIBV5` and the registered `PNG` format;
  `CF_HDROP`).
* `ISpellChecker` implemented by `WindowsSpelling`: accepted, nothing for this plan to do.
* `IPlatformAppearance` unchanged: accepted.

### 5.3 What Windows adds (new members with defaults, or new files)

None of these files is in a Mac package's "Owns" list, so package W0 of this plan adds them. Each is a default
interface member or a new file, so the Mac build and the Mac packages are unaffected.

```csharp
// Horizon/Platform/IPlatformAttention.cs: the taskbar button's progress bar, a Dock tile's on a Mac
public enum AttentionProgress { None, Indeterminate, Normal, Error, Paused }
void SetProgress(AttentionProgress state, double fraction = 0.0) { }

// Entries that start the program with arguments (a Windows jump list). SetDockMenu's items carry
// callbacks, which a jump list cannot run: its entries are command lines.
public sealed record PlatformLaunchItem(string Title, string Arguments, string Group = "", string? IconPath = null);
void SetLaunchItems(IReadOnlyList<PlatformLaunchItem>? items) { }

// Horizon/Platform/IPlatformWindow.cs: how the system's own frame is drawn around a custom title bar
public readonly record struct PlatformFrameAppearance(bool Dark, (float R, float G, float B)? Border);
void SetFrameAppearance(PlatformFrameAppearance appearance) { }

// Horizon/Platform/IPlatformHost.cs, IPlatformEvents: nobody can see the window (another virtual desktop,
// the session locked, the display off; a Mac's occlusion state)
void OcclusionChanged(bool occluded) { }

// Horizon/Platform/PlatformAppearance.cs: whether a real provider is registered
public static bool IsSupported { get; }

// Horizon/Platform/PlatformActivity.cs (new): keeps the machine awake while work runs
public interface IPlatformActivity { IDisposable Hold(string reason); }
public static class PlatformActivity   // Current, Register, UseForTesting, Hold; a do-nothing default
```

### 5.4 What Windows needs from the Mac plan's packages

**From WP0 (it owns these files):**

1. `IPlatformDisplayTiming` and `PlatformDisplayTiming` as in its section 6.1, with point 1 of section 5.1 above in
   the doc comment.
2. `Power/DesktopPower.cs`: delete the nested `Win32Power` (`:254-320`) and its registration (`:33-38`) along with
   the nested `MacPower` it is already deleting. Package W1 registers `Windows/Win32Power.cs` from its own hook.
   Until that lands, W1's provider registers over the old one, which is harmless: the old one holds no handle.
3. Settings, with catalogue rows and texts in `en-gb.hor`, read by nobody yet:
   * `taskbar_progress` (flag, default on);
   * `theme_follow_system` on by default for a **new** install on Windows 11, existing installs pinned off once by
     the marker the Mac work added (`HexSettings.cs:96-103,128`), and `Hex.Tests/HexAppearanceTests.cs:35-36`
     brought along. This default is an open question for the owner, see section 9;
   * texts `settings_catalog.file_types_title` and `_help` for the "Open with" row, the jump list's task and
     category names, and the Dev Drive line.
   `frame_rate`, `haptics`, `notify_task_finished` and `notify_agent_finished` are WP0's already and are shared.
4. Nothing in `DesktopHost.cs`. Windows installs from `DesktopWindow.Initialize` instead (section 6.3), so the two
   plans do not meet in that file.

**From WP1:**

5. Implement `IPlatformEvents.OcclusionChanged` in the window manager as the Hidden level, the same as its
   `NSWindow.occlusionState` path.
6. Use `LoopTiming.WaitFor(handle, seconds)` (W1 adds it early, as its first commit) for render-thread waits with a
   timeout, in place of `WaitOne(ms)`. WP1 lists `LoopTiming.cs` and `SimulationLoop.cs` as files it does not touch;
   W1 owns both.
7. On Windows the trace and the "Developer: Record Frame Pacing (10 s)" command write beside Hex's log, and the
   summary names the present mode and the provider's refresh rate.
8. No change to the present mode on Windows unless the trace asks for one.

**From WP3 (it owns `Input/DesktopInput.cs`):**

9. Forward two calls on Windows. `SetTextInputRect` returns early when the window is not SDL's (`:155`); on Windows
   it should call `Win32Services.TextInputRect(x, y, width, height)`. Add
   `SetTextInputActive(bool)` calling `Win32Services.TextInputActive(active)`. Both are static delegates that are
   null until package W4 fills them.
10. Say whether the rectangle from `UIComponent.cs:907` is in pixels on Windows. W4's check 3 will show it.

**From WP4:**

11. Post the task-finished and agent-finished notifications through `PlatformNotifications` with no Mac check,
    gated by `PlatformNotifications.IsSupported` and `WindowManager.IsFocused`, as the approval notifications
    already are (`DawnScene.MacNative.cs:103-104`). Then a Windows provider is all Windows needs.
12. Hold activity through `PlatformActivity.Hold` (section 5.3), so the same Hex code keeps a Windows PC awake.
13. `DawnScene.MacDock.cs` and `MacDockState.cs` stay WP4's. Package W3 writes its own taskbar file and only reads
    `MacDockState`.

### 5.5 How Windows packages register without sharing a file

The same device as the Mac plan's section 6.9, with matching names.

* Engine: `Horizon.Platform.Desktop/Windows/Win32Services.cs`, called once from `DesktopWindow.Initialize` on
  Windows and undone in `DesktopWindow.Dispose`. It declares
  `static partial void InstallDisplayTiming(Win32Window window);`, `InstallChrome`, `InstallShell`,
  `InstallTextInput`, `InstallPointerInput`, `InstallSystem`. Each package supplies its body in
  `Win32Services.<Name>.cs`. A partial method with no body compiles to nothing, so W0 builds alone and packages land
  in any order.
* Window messages: each package installs its **own** subclass with `SetWindowSubclass` and its own id, as
  `WindowsTouch` does today (`WindowsTouch.cs:32,55`). Nobody adds cases to the frame procedure in
  `DesktopWindow.Frame.Windows.cs` except its owner, W2.
* Hex: `Hex.Dawn/Shell/DawnScene.WindowsNative.cs` with `InitWindowsNative`, `UpdateWindowsNative(float dt)` and
  `DisposeWindowsNative`, called beside the Mac ones (`DawnScene.cs:438,556`), declaring
  `partial void InitWindowsShell();`, `UpdateWindowsShell(float dt);`, `InitWindowsSystem();`,
  `UpdateWindowsSystem(float dt);`.

### 5.6 What is on this PC, what the fork survey says, and which shapes are shared

The fork survey (apple-isms, engine at `7480e55`) names work that it says is not on the PC yet. Read on this PC on
2026-11-30: the engine is at `decdc96`, seven commits past `093870b`, and Hex at `f612de59`, four past `6b8efbe`.
`7480e55` is not an object in this checkout, so the two could not be compared commit for commit. The files the
survey names are here, committed in `6818457` (2026-11-29) unless noted:

| Named by the survey | On this PC | This plan |
| --- | --- | --- |
| `Horizon/Platform/IPlatformHaptics.cs` | present | uses `HapticPattern`, `IPlatformHaptics`, `PlatformHaptics` as they are; W5 adds a Windows provider, no new type |
| `Horizon/Platform/DisplayColorInfo.cs` | present | unchanged; nothing in this plan adds a second colour type |
| `Window/DesktopWindow.Hdr.Windows.cs` (HDR through DisplayConfig and DXGI) | present | existing, verify only; W1 reads the refresh rate with a walk of its own and does not edit the file |
| `DesktopWindow.Frame.Windows.cs`, right click on maximise | present (`:232-238`) | existing, verify only; the file is W2's |
| `DesktopWindow.Frame.cs`, `TileWindow` | present (`:59-117`) | existing, verify only; the file is W2's |
| `Mac/MacPower.cs`, `Mac/MacNotifications.cs`, `Mac/MacDisplayLink.cs` | present | Mac plan's |

If the fork's copies differ from these, the Mac plan's WP0 ports the difference first and W2 starts from the ported
`DesktopWindow.Frame.Windows.cs` and `DesktopWindow.Frame.cs`. Until then the anchors in this plan are to the files
as they are here.

Verification of the existing Windows work, added to the packages' checks:

* W1: the report's `display.hdr`, `display.sdr_white_nits` and `display.headroom` agree with
  `IPlatformWindow.ColorInfo` and with Windows' own HDR switch for the monitor (off on this PC's panel unless the
  owner says it is on). An HDR monitor to see the on state **needs other hardware**.
* W2: posting `WM_NCRBUTTONDOWN` and `WM_NCRBUTTONUP` (0xA4, 0xA5) with `wParam` 9 at the maximise button's screen
  position reaches the UI as a right press and release there (`chrome.max_right_clicks` rises by one), and
  `TileWindow(LeftHalf)` from the `win-shell`-style debug entry puts `GetWindowRect` on the left half of the work
  area.

**Shared with the Mac plan.** The survey lists four areas as still missing a shared shape. On this PC three of them
have one already, which both plans extend instead of defining again:

| Area | Shape | State | Owner of the file |
| --- | --- | --- | --- |
| Power state | `IPlatformPower`, `PlatformPower` (`IsOnBattery`, `IsLowPowerMode`, `SavesEnergy`, `Changed`), plus `ThermalLevel` | exists (`724ed5e`); `ThermalLevel` proposed by the Mac plan, accepted here | Mac WP0 |
| Notifications | `IPlatformNotifications`, `PlatformNotifications`, `PlatformNotificationRequest`, plus `Group`, `Urgency`, `Sound`, `Permission` | exists; additions proposed by the Mac plan, accepted here | Mac WP0 |
| Refresh rate and frame pacing | `IPlatformDisplayTiming`, `PlatformDisplayTiming`, `DisplayTiming` | new, proposed by the Mac plan, accepted here with the notes of section 5.1 | Mac WP0 |
| Taskbar and Dock progress | `IPlatformAttention.SetProgress(AttentionProgress, double)` | new, **defined by this plan** (section 5.3); a Mac provider can draw it on the Dock tile | W0 |
| Launch entries (jump list, Dock menu by arguments) | `IPlatformAttention.SetLaunchItems`, `PlatformLaunchItem` | new, defined by this plan | W0 |
| Occlusion | `IPlatformEvents.OcclusionChanged(bool)` | new, defined by this plan, consumed by Mac WP1's pacer | W0 |
| Keeping the machine awake | `IPlatformActivity`, `PlatformActivity.Hold(reason)` | new, defined by this plan, for Mac WP4's activity assertion as well | W0 |
| Frame of a custom title bar | `IPlatformWindow.SetFrameAppearance(PlatformFrameAppearance)` | new, defined by this plan; does nothing on a Mac | W0 |
| Haptics | `IPlatformHaptics`, `HapticPattern`, plus `HapticFeedback`, `HapticPolicy` | exists; additions proposed by the Mac plan, accepted here | Mac WP0 |
| Appearance | `IPlatformAppearance`, `PlatformAppearance`, plus `IsSupported` | exists; `IsSupported` defined by this plan | W0 |

Every row is one type for both platforms. Nothing here has a Windows-only twin of a shape the Mac side has.

---

## 6. Work packages

### 6.1 Rules for every package

* NativeAOT and trim safe: `LibraryImport` or blittable `DllImport`; COM and WinRT through vtable function pointers;
  callbacks as `[UnmanagedCallersOnly]` statics; no reflection, no built-in COM interop, no `dynamic`, no
  `Marshal.GetDelegateForFunctionPointer`. `IL2026` and `IL3050` stay errors.
* Every Windows path is behind `OperatingSystem.IsWindows()` and `[SupportedOSPlatform("windows")]`. A call newer
  than Windows 10 1809 is behind a build check and does nothing below it. Mac and Linux behaviour does not change.
* The window is touched only on its own thread; UI state only on the UI's.
* Every native call that can fail is checked; a failure logs once and turns that feature off for the session. No
  feature may stop Hex from starting.
* Pure logic (message decoding, wheel conversion, toast XML, registry layouts, progress state) has unit tests.
* A package edits only the files it owns. A needed change elsewhere is asked of the owner.
* Each behaviour change that can be felt has an environment switch back to the old behaviour, named in the package.
* Gates: `dotnet build horizon/Horizon.sln`, `dotnet test horizon/Horizon.Tests/Horizon.Tests.csproj`,
  `dotnet build hex/Hex/Hex.csproj`, `dotnet test hex/Hex.Tests/Hex.Tests.csproj`, and for packages that touch the
  window or input the self tests `layout ux titlebar-targets` with unchanged pass counts.

### 6.2 The test rig on this PC

A person is working on this PC in another Hex. Testers therefore:

* never stop, restart, open a workspace in or send input to the running Hex;
* run only the package's own build, from its scratch workspace under
  `hex\Hex\bin\Debug\net11.0\data\agents\temp\scratch\`, with a fresh `HEX_HOME`, a unique `HEX_REMOTE_PIPE` and
  `HORIZON_AUDIO=off` (`hex/docs/context/testing-and-shipping.md`, "What HEX_HOME isolates");
* do not move the real pointer or inject keys (`SetCursorPos`, `SendInput`), and do not change system settings
  (theme, Energy Saver, default apps). Checks that would need either are marked **person**;
* probe the scratch window with window messages and read-only calls instead, and read the platform report.

**Platform report (W0).** With `HORIZON_PLATFORM_REPORT=<file>` set, the engine writes `key=value` lines to the
file at start and rewrites it when a value changes. Each package adds its keys. This is what makes most checks
below a matter of reading a file.

**Probe helper.** The tester keeps this in its scratch folder as `probe.ps1` and dot-sources it:

```powershell
Add-Type -Namespace Hx -Name Win -MemberDefinition @'
[DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern int GetWindowRgn(IntPtr h, IntPtr rgn);
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
[DllImport("user32.dll")] public static extern IntPtr GetWindowDpiAwarenessContext(IntPtr h);
[DllImport("user32.dll")] public static extern bool AreDpiAwarenessContextsEqual(IntPtr a, IntPtr b);
[DllImport("gdi32.dll")]  public static extern IntPtr CreateRectRgn(int a, int b, int c, int d);
[DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out RECT v, int size);
[DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int size);
public struct RECT { public int L, T, R, B; }
'@
function Hit($h, $x, $y) { [Hx.Win]::SendMessageW($h, 0x84, [IntPtr]::Zero, [IntPtr](($y -shl 16) -bor ($x -band 0xFFFF))) }
```

`$h` is the scratch Hex's window handle, which the report gives as `window.hwnd`. Hit test results: 1 client,
2 caption, 9 maximise button, 10 to 17 the edges and corners.

### 6.3 W0. Win32 base (runs first and alone)

It starts once the Mac plan's WP0 is merged, or together with it: the two own different files. When W0 is merged it
owns nothing; the files it touched pass to the packages named below.

* **Contract:**
  * `Win32.cs`: the shared constants, structures and imports (user32, dwmapi, shell32, powrprof, combase, imm32,
    comctl32), and `Win32Version.Build` from `RtlGetVersion`.
  * `Win32Com.cs`: QueryInterface and Release helpers, checked vtable calls, and a base for COM objects Hex
    implements itself (static vtable, reference count, `[UnmanagedCallersOnly]` entries), with `IUnknown` and
    `IInspectable` done.
  * `Win32WinRT.cs`: HSTRING create and delete, `RoGetActivationFactory`, `RoActivateInstance`, and polling of
    `IAsyncInfo`.
  * `Win32Subclass.cs`: `SetWindowSubclass` with a static thunk and a `GCHandle`, ids kept in one place.
  * `Win32Services.cs`: install and uninstall, the partial hooks of section 5.5, `RaiseInput(InputEvent)` (published
    through `WindowsTouch`, which `DesktopInput` already listens to, followed by the window's `NoteInput`), and the
    `TextInputRect` and `TextInputActive` delegates.
  * `Win32Report.cs`: the platform report, with `os.build`, `window.hwnd`, `window.dpi`,
    `window.dpi_awareness`, `window.custom_frame`.
  * The interface additions of section 5.3.
  * Manifest: `supportedOS` for Windows 10 and 11 (`{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}`), `dpiAwareness`
    `PerMonitorV2` with `dpiAware` `true/pm` as the fallback, `longPathAware`. The installer's manifest already has
    the DPI part.
  * Hex hooks: `DawnScene.WindowsNative.cs`, and empty self-test suites `win-shell`, `win-text` and `win-pointer`
    registered in `SelfTestSuites` with a file each, for W3, W4 and W5 to fill.
  * No behaviour changes apart from the manifest.
* **Owns:** new `horizon/Horizon.Platform.Desktop/Windows/Win32.cs`, `Win32Com.cs`, `Win32WinRT.cs`,
  `Win32Subclass.cs`, `Win32Services.cs`, `Win32Report.cs`; edits to `Window/DesktopWindow.cs` (two call lines),
  `Input/WindowsTouch.cs` (the raise path only); `horizon/Horizon/Platform/IPlatformAttention.cs`,
  `IPlatformWindow.cs`, `IPlatformHost.cs`, `PlatformAppearance.cs`, new `PlatformActivity.cs`;
  `hex/Hex/app.manifest`; new `hex/Hex.Dawn/Shell/DawnScene.WindowsNative.cs`; `hex/Hex.Dawn/Shell/DawnScene.cs`
  (three call lines); `hex/Hex.Dawn/Testing/DawnScene.SelfTest.cs` (three rows) and new
  `DawnScene.SelfTest.WindowsShell.cs`, `DawnScene.SelfTest.WindowsText.cs`, `DawnScene.SelfTest.WindowsPointer.cs`;
  tests new `Horizon.Tests/Platform/Win32BaseTests.cs`.
* **Testable how:** unit tests for the COM object base (a fake caller walks the vtable, reference counts reach
  zero), HSTRING round trips, the report writer, and the new interface defaults. `BoundaryTests` still pass.
* **Acceptance on this PC:**
  1. The gates of section 6.1 pass; the self-test pass counts equal the baseline taken on the commit before.
  2. Scratch Hex started with `HORIZON_PLATFORM_REPORT`: the file has `os.build=26300`, a non-zero `window.hwnd`,
     `window.dpi_awareness=per_monitor_v2`.
  3. `[Hx.Win]::AreDpiAwarenessContextsEqual([Hx.Win]::GetWindowDpiAwarenessContext($h), [IntPtr](-4))` is true.
  4. The built `Hex.exe` contains the strings `PerMonitorV2`, `longPathAware` and the `supportedOS` GUID
     (`Select-String -Path Hex.exe -Pattern 'PerMonitorV2' -Encoding ascii -Quiet`).
  5. `dotnet publish hex/Hex/Hex.csproj -c Release -r win-x64` prints no IL2026 or IL3050 warning and the published
     exe starts and writes the report. This takes minutes; the implementer runs it, the tester checks the log.
  6. `--selftest win-shell win-text win-pointer --exit` runs and reports zero checks, zero failures.

### 6.4 W1. Display timing, waits and power

* **Contract:** section 3.1, in this order, each step measured against the one before with WP1's trace:
  1. `LoopTiming.WaitFor`, used by the simulation's calm and idle waits. Baseline first: a trace of an agent reply
     streaming, on the commit before.
  2. `Win32DisplayTiming`: rate and `Changed`; `HasVsyncSignal` false.
  3. `Win32Power` from notifications; `PlatformPower.Changed` raised on the callback.
  4. `Win32Visibility`: cloaked, locked, display off, to `OcclusionChanged`.
  5. `Win32Efficiency`: thread and process power throttling as in section 3.1. The render thread's handle is taken
     on its first call into the provider; the simulation's in `SimulationLoop.Run`.
  6. `Win32Activity` behind `PlatformActivity`.
  7. The blank signal and the compositor clock boost, behind `HORIZON_WIN_VSYNC=on`, kept off by default unless the
     trace shows fewer missed refreshes than step 2.
* **Switches:** `HORIZON_WIN_WAITS=legacy` (old `WaitOne`), `HORIZON_WIN_VSYNC`, `HORIZON_WIN_EFFICIENCY=off`.
* **Owns:** `horizon/Horizon/Core/Threading/LoopTiming.cs`, `SimulationLoop.cs`; new
  `horizon/Horizon.Platform.Desktop/Windows/Win32DisplayTiming.cs`, `Win32Services.DisplayTiming.cs`,
  `Win32Power.cs`, `Win32Visibility.cs`, `Win32Efficiency.cs`, `Win32Activity.cs`; tests new
  `Horizon.Tests/Core/LoopTimingWaitTests.cs`, `Horizon.Tests/Platform/Win32DisplayTimingTests.cs`,
  `Win32PowerTests.cs`.
* **Depends on:** W0. Steps 1, 3, 4, 5 and 6 need nothing else. The effect of step 2 on frames, and all of step 7,
  need Mac WP1's pacer and trace merged.
* **Testable how:** unit tests for the wait helper (a 20.8 ms wait ends within 2 ms of its time with the global
  timer not sharpened, `LoopTiming.IsTimerSharp` false; a signalled wait ends at once), the rational-to-hertz
  conversion, decoding of each power setting's payload, the hidden-state truth table, and when each throttle is
  applied and lifted (fake clock).
* **Acceptance on this PC:**
  1. Unit tests pass.
  2. Report: `display.refresh_hz=60.000`, matching
     `(Get-CimInstance Win32_VideoController).CurrentRefreshRate`; `display.vsync_signal=0`;
     `power.source=ac`, `power.energy_saver=off`, `power.notifications=registered`.
  3. Streaming trace (the tester starts WP1's recording command in the scratch Hex through its own MCP connection,
     or the implementer supplies an input script): with `HORIZON_WIN_WAITS=legacy` and without. Without it, at
     least 95% of simulation tick intervals in the calm state are within 2 ms of their target; the legacy run is
     kept as the baseline and must be visibly worse or the finding in section 2.1 is recorded as wrong.
  4. Once WP1's cap is in: scrolling trace shows a target of 60 and no more than 61 frames in any second;
     `nvidia-smi --query-gpu=utilization.gpu --format=csv -l 1` during a 10 s scroll is lower than with
     `HORIZON_PACING=legacy`.
  5. Idle for 30 s: at most 2 frames a second in the trace, and the process's CPU time over those 30 s
     (`(Get-Process -Id $pid).CPU` before and after) no higher than the baseline.
  6. `[Hx.Win]::ShowWindow($h, 6)` (minimise), wait 3 s: report has `efficiency.render=eco` and
     `efficiency.simulation=eco`; `ShowWindow($h, 9)` (restore): both `normal` within a second.
  7. Report shows `activity.held=1` while a task runs in the scratch Hex and `0` within 5 s of its end.
  8. **Person or a laptop:** turn Energy Saver on and off: one `power.energy_saver` change each way, and the
     scrolling target drops and returns. Lock the PC for 10 s: at most one frame in the trace for that time.
  9. **Needs other hardware:** a 144 Hz monitor (cap follows it, and follows the window between monitors), a
     Dynamic Refresh Rate laptop (boost), a battery.

### 6.5 W2. Window chrome and appearance

* **Contract:**
  1. `Win32Appearance` registered as the platform's appearance; Hex follows light and dark from it when the host
     has no provider of its own, and uses system colours in a contrast theme.
  2. `SetFrameAppearance`: dark mode attribute and border colour, told by Hex whenever its theme changes.
  3. Corners by `DWMWA_WINDOW_CORNER_PREFERENCE` on build 22000 and later; the region only below that. The
     installer's card keeps its look.
  4. Caption by hit test, with the title bar publishing its drag area on Windows and leaving presses on the empty
     bar to the system. `HORIZON_WIN_CAPTION=ui` restores today's behaviour.
  5. Resize borders outside the visible edge, behind `HORIZON_WIN_FRAME=inset`, made the default only if steps 1
     to 4 and the DPI and maximise checks below still pass with it.
  6. The Mica spike of section 3.2, written up in the results log, no product code.
* **Owns:** `horizon/Horizon.Platform.Desktop/Window/DesktopWindow.Frame.Windows.cs`, `DesktopWindow.Frame.cs`,
  `DesktopWindow.HitTest.cs`, `DesktopWindow.Corners.cs`, new `DesktopWindow.Chrome.Windows.cs`; new
  `Windows/Win32Appearance.cs`, `Win32Services.Chrome.cs`; `horizon/Horizon.UI/Components/Containers/TitleBar.cs`;
  `hex/Hex.Dawn/Shell/DawnScene.Appearance.cs`, `DawnScene.Chrome.cs`, `hex/Hex.Shell/HexFrame.cs`,
  `hex/Hex.Shell/Settings/HexAppearance.cs`, `hex/Hex.Installer/InstallerScene.cs`; tests new
  `Horizon.Tests/Platform/Win32ChromeTests.cs`, `Win32AppearanceTests.cs`, `hex/Hex.Tests/WindowsAppearanceTests.cs`.
  (`Hex.Tests/HexAppearanceTests.cs` goes with the default it asserts, to Mac WP0.)
* **Depends on:** W0; WP0's `theme_follow_system` default for step 1's default behaviour.
* **Testable how:** unit tests for the hit-test function (bar, holes, maximise button, edges, each at 100% and
  150%, maximised and fullscreen), the inset `WM_NCCALCSIZE` arithmetic, the appearance reader with an injected
  registry reader, accent decoding, and the theme Hex picks for dark, light and contrast.
* **Acceptance on this PC** (scratch Hex at 1280 x 800, not maximised; `$r` from `GetWindowRect`):
  1. `Hit $h ($r.L + 400) ($r.T + 12)` on an empty part of the bar is 2; over a menu title it is 1; over the
     maximise button 9; `Hit $h ($r.L + 400) ($r.T + 1)` is 12; the bottom right corner is 17.
  2. `[Hx.Win]::GetWindowRgn($h, [Hx.Win]::CreateRectRgn(0,0,0,0))` is 0 (no region).
  3. `[Hx.Win]::PostMessageW($h, 0x0112, [IntPtr]0xF100, [IntPtr]0x20)` (`WM_SYSCOMMAND`, `SC_KEYMENU`, space):
     report shows `chrome.system_menu_shown` rising by one. The tester then posts `WM_CANCELMODE` (0x1F).
  4. Report: `chrome.corners=dwm_round`, `chrome.dark=1` with Hex's default dark look, `chrome.border=#rrggbb`.
  5. Report: `appearance.dark` equals the inverse of `AppsUseLightTheme`, `appearance.accent` equals the decoded
     `AccentColor`. Posting `WM_SETTINGCHANGE` (0x1A) with the string `ImmersiveColorSet` to `$h` only raises
     `appearance.changes` by one. No system setting is changed.
  6. A screenshot of the whole desktop (`System.Drawing` `CopyFromScreen`) cropped to the window's top left corner
     shows a rounded corner with a shadow; the tester reads the image.
  7. `ShowWindow($h, 3)` (maximise): `GetWindowRect` equals the monitor's work area and the taskbar is still in the
     screenshot. `ShowWindow($h, 9)`: the earlier rectangle is back.
  8. With `HORIZON_WIN_FRAME=inset`: `DwmGetWindowAttribute($h, 9, ...)` (extended frame bounds) is inside
     `GetWindowRect` on the left, right and bottom and equal at the top; check 1 and 7 still pass.
  9. Self tests `layout ux titlebar-targets` pass with unchanged counts.
  10. **Person:** hover the maximise button for Snap Layouts and press Win+Z; drag to the top and sides; shake;
      double-click the bar; right-click the bar; drag between monitors of different scale if a second one is there;
      switch Windows between light and dark and to a contrast theme.

### 6.6 W3. Taskbar, jump list and notifications

* **Contract:**
  1. `Win32Attention : IPlatformAttention`: `RequestAttention` (flash, quiet when
     `SHQueryUserNotificationState` says busy), `SetBadge` (overlay icon), `SetProgress`, `SetLaunchItems` (jump
     list). `SetDockMenu` does nothing on Windows.
  2. `Win32Toast : IPlatformNotifications` as in section 3.4, with `Clear`, `Permission` and `ActionInvoked`.
  3. The AppUserModelID key in the registry, written by Hex at start for its own mode and build and removed by the
     existing uninstall path's owner later (W6).
  4. Hex: one file that, every tick on Windows, counts approvals and questions (reusing `MacDockState`), sets the
     badge and attention, sets progress from running tasks behind `taskbar_progress`, and rebuilds the jump list
     when the workspace or recent list changes.
  5. Progress rules: a task with a known share shows it; a failed task shows red until Hex is focused; an approval
     waiting shows yellow; agents merely working show nothing.
  6. The `win-shell` self-test suite: progress through each state over 6 s, a badge, a test toast with two actions,
     a jump list of two entries.
* **Owns:** new `horizon/Horizon.Platform.Desktop/Windows/Win32Attention.cs`, `Win32Taskbar.cs`,
  `Win32JumpList.cs`, `Win32Toast.cs`, `Win32Services.Shell.cs`; `hex/Hex.Shell/HexIdentity.cs`, new
  `hex/Hex.Shell/Platform/HexAppRegistration.cs`; new `hex/Hex.Dawn/Shell/DawnScene.WindowsTaskbar.cs`;
  `hex/Hex.Dawn/Testing/DawnScene.SelfTest.WindowsShell.cs`; tests new `Horizon.Tests/Platform/Win32ShellTests.cs`,
  `hex/Hex.Tests/WindowsTaskbarTests.cs`.
* **Depends on:** W0. Task and agent finished toasts depend on Mac WP4's item 11 in section 5.4; approval toasts
  work without it.
* **Testable how:** unit tests for the toast XML (escaping, actions, group, urgency, silence), the action-argument
  round trip, the progress state machine (fake tasks and approvals), jump list contents from a workspace and a
  recent list, and the badge bitmap's size and alpha.
* **Acceptance on this PC:**
  1. `Get-ItemProperty 'HKCU:\Software\Classes\AppUserModelId\bogzxo.Hex.Dawn.Debug'` has `DisplayName` and an
     `IconUri` that exists on disk.
  2. `Hex.exe --selftest win-shell --exit`: all checks pass, and the report (the suite keeps the last values) has
     `shell.taskbar=ready`, `shell.progress.hr=0x0`, `shell.badge.hr=0x0`, `shell.jumplist.items=2`,
     `shell.jumplist.hr=0x0`, `shell.toast.hr=0x0`, `shell.toast.setting=enabled`.
  3. While the suite runs, a desktop screenshot at second 2 shows a green bar on the scratch Hex's taskbar button
     and one at second 5 shows the toast; the tester reads both images.
  4. The newest file in `$env:APPDATA\Microsoft\Windows\Recent\CustomDestinations` was written during the run.
  5. Unit tests pass.
  6. **Person:** right-click the scratch Hex's taskbar button and pick a workspace; press a toast's action and see
     the approval answered; turn Do Not Disturb on and see no banner and no flash.

### 6.7 W4. Text input

* **Contract:**
  1. `Win32Ime`: the subclass of section 3.3, raising composition and whole-string commit events; caret position
     from `Win32Services.TextInputRect`.
  2. Characters past the first plane arrive as one `Typed` event.
  3. `Win32TouchKeyboard` on `Win32Services.TextInputActive`.
  4. `ClipboardPicture.Writer` and `Files` on Windows.
  5. The `win-text` suite: feeds the IME handler recorded message sequences (Japanese with a conversion, Pinyin,
     Korean, a cancelled composition) through an internal entry point and checks the editor shows the composition
     underlined and inserts the commit once.
* **Switch:** `HORIZON_WIN_IME=off`.
* **Owns:** new `horizon/Horizon.Platform.Desktop/Windows/Win32Ime.cs`, `Win32TouchKeyboard.cs`,
  `Win32Services.TextInput.cs`; `Input/Glfw/GlfwKeyboard.cs`, `Input/SilkInputSource.cs`,
  `Input/WindowsClipboard.cs`; `hex/Hex.Dawn/Testing/DawnScene.SelfTest.WindowsText.cs`; tests new
  `Horizon.Tests/Platform/Win32ImeTests.cs`, `Win32ClipboardTests.cs`.
* **Depends on:** W0, and Mac WP3's two forwarding lines (section 5.4, item 9) for the caret position and the touch
  keyboard. Steps 1, 2, 4 and 5 do not wait for them.
* **Testable how:** the message handler is a pure function from (message, flags, strings read) to events, unit
  tested with the recorded sequences; surrogate joining; clipboard format choice.
* **Acceptance on this PC:**
  1. Unit tests and `--selftest win-text --exit` pass.
  2. With a file open and the editor focused in the scratch Hex (opened by a command-line argument), the tester
     posts `WM_UNICHAR` (0x109) with 0x1F600 to `$h`, then saves through the suite or an input script: the file on
     disk contains the bytes `F0 9F 98 80` once.
  3. Report: `ime.installed=1`, and after the caret moves `ime.candidate=x,y,w,h` lies inside the window's client
     rectangle in pixels, within 4 px of the caret position the suite reports.
  4. `[System.Windows.Forms.Clipboard]` holds a PNG after the suite's "copy picture" step, and a file list after
     its "copy files" step, read back from PowerShell.
  5. Report: `touch_keyboard.available=1`; the suite's `TryShow` and `TryHide` return without error.
  6. **Person:** Japanese (type, Space to convert, the candidate list under the clause, Enter commits), Pinyin and
     Korean, each in the code editor, a settings field and the agent box; Win+. for the emoji panel; Win+H for
     voice typing; Win+V paste. Needs the language packs installed, which is the owner's call.

### 6.8 W5. Pointer input

* **Contract:**
  1. `Win32Wheel`: section 3.3, step 1. GLFW no longer sees wheel messages on Windows.
  2. `Win32Haptics : IPlatformHaptics`, registered only when a device is present.
  3. Pen in `WindowsTouch`, behind `HORIZON_WIN_PEN=on`.
  4. `Win32Touchpad` (DirectManipulation), behind `HORIZON_WIN_TOUCHPAD=dm`, written and unit tested but **not
     switched on** until checked on a machine with a precision touchpad.
  5. The `win-pointer` suite: posts wheel messages of whole and part notches, vertical and horizontal, and checks
     what the editor scrolled by.
* **Switch:** `HORIZON_WIN_WHEEL=glfw`.
* **Owns:** `horizon/Horizon.Platform.Desktop/Input/WindowsTouch.cs`; new `Windows/Win32Wheel.cs`,
  `Win32Touchpad.cs`, `Win32Pen.cs`, `Win32Haptics.cs`, `Win32Services.PointerInput.cs`;
  `hex/Hex.Dawn/Testing/DawnScene.SelfTest.WindowsPointer.cs`; tests new `Horizon.Tests/Input/Win32WheelTests.cs`,
  `Win32PointerTests.cs`.
* **Depends on:** W0.
* **Testable how:** wheel conversion (signs equal to today's for a notch, sub-notch accumulation, page scroll, the
  system's line count), pen flag decoding, the transform-to-events maths of the touchpad handler with synthetic
  transforms, haptic kind mapping with a fake manager.
* **Acceptance on this PC:**
  1. Unit tests and `--selftest win-pointer --exit` pass.
  2. `PostMessageW($h, 0x20A, [IntPtr](120 -shl 16), $lParamAtEditor)`: report `wheel.last=y:1.000 precise:0`. With
     30 in place of 120: `y:0.250 precise:1`. `0x20E` with 120: an x value with the sign the unit test pins.
  3. Report: `wheel.lines` equals
     `(Get-ItemProperty 'HKCU:\Control Panel\Desktop').WheelScrollLines`.
  4. Report: `haptics.supported=1`, `haptics.device=0`, and `PlatformHaptics.Current` unset (`haptics.provider=none`).
  5. Self tests `layout ux` pass with unchanged counts (scrolling lists still scroll).
  6. **Needs other hardware:** a precision touchpad (two-finger scroll with the rubber band and glide, pinch), a
     pen, a haptic touchpad. The owner's ROG laptop is the candidate, see the open questions.

### 6.9 W6. Explorer, installer and system

* **Contract:**
  1. `HexFileTypes`: section 3.4's registration, as a settings row beside the Explorer menu's, reading the
     registry as its state. The list of extensions comes from the languages Hex knows.
  2. Installer: shortcuts made through `IShellLinkW` and `IPropertyStore` with `System.AppUserModel.ID` matching
     `HexIdentity.AppIdOf`; choices for the Explorer menu and file types; uninstall removes the file types, the
     AppUserModelID key and the `hex:` protocol.
  3. `HexDevDrive` and the welcome checklist line.
  4. `Win32Biometrics : IPlatformBiometrics`. Nothing in Hex calls it yet.
  5. Terminal steps 1 to 3 of section 3.4.
  6. CI: the win-arm64 job checks that every `.dll` and `.exe` in the published folder has the ARM64 machine type.
* **Owns:** `hex/Hex.Shell/Platform/HexExplorerMenu.cs`, new `HexFileTypes.cs`,
  `hex/Hex.Shell/Settings/WindowsSource.cs`; `hex/Hex.Installation/PlatformRegistration.cs`, `InstallChoices.cs`,
  new `WindowsShortcut.cs`; `hex/Hex.Installer/Assets/installer/options.hor` and the installer's own
  `localisation/en-gb.hor`; `hex/Hex.Installer.Tests/`; new `hex/Hex.Core/Workspace/HexDevDrive.cs`;
  `hex/Hex.Dawn/Shell/DawnScene.WelcomeChecklist.cs`; new
  `horizon/Horizon.Platform.Desktop/Windows/Win32Biometrics.cs`, `Win32Services.System.cs`;
  `horizon/Horizon/Core/Processes/PseudoTerminal.Windows.cs`; `hex/.github/workflows/build.yml`;
  `hex/docs/installer.md`; tests new `hex/Hex.Tests/HexFileTypesTests.cs`, `HexDevDriveTests.cs`.
* **Depends on:** W0; WP0's texts for the settings row and the checklist line.
* **Testable how:** every registry writer takes its root key, so tests write under
  `HKCU\Software\bogzxo\HexTests\<guid>` and compare the tree (the installer tests already avoid the machine's real
  keys); shortcut creation into a temporary folder; Dev Drive classification from fake volume answers; PE machine
  type reading.
* **Acceptance on this PC:**
  1. Unit and installer tests pass; nothing under `HKCU\Software\Classes` changed during them (export before and
     after, compared).
  2. A shortcut made by `WindowsShortcut` in the scratch folder reads back its id:
     `(New-Object -ComObject Shell.Application).NameSpace($dir).ParseName('Hex.lnk').ExtendedProperty('System.AppUserModel.ID')`
     is `bogzxo.Hex.Dawn`.
  3. With the settings row turned on in the scratch Hex against a test root: the tree has the ProgID, the
     `Applications\Hex.exe\SupportedTypes` values and an `OpenWithProgids` value per extension; turned off, the
     tree is empty again.
  4. Report: `devdrive.c=` and `devdrive.d=` agree with `Get-Volume` (`FileSystemType`) and, where the tester may
     run it, `fsutil devdrv query D:`.
  5. Report: `hello.available=` one of the `UserConsentVerifierAvailability` names, with no error.
  6. `Hex.exe --dusk --selftest sessions panes palette --exit` passes with unchanged counts; a pane resized 20
     times in the suite leaves no duplicated prompt lines (the suite's existing screen comparison).
  7. `dotnet build hex/Hex/Hex.csproj -r win-arm64` succeeds, and the machine-type check passes on its output.
  8. **Person:** "Open with" in Explorer lists Hex for a `.json` file; the installed Hex pinned to the taskbar
     shares its button with the running window; Windows Hello prompt appears and its result is reported.

### 6.10 File ownership check

No file appears in two "Owns" lists above, and none appears in an "Owns" list of `macos-native-plan-2.md`
(checked against its WP0 to WP5). Files both plans care about and who has them:

| File | Owner | The other side's need |
| --- | --- | --- |
| `Horizon/Platform/IPlatformDisplayTiming.cs`, `PlatformPower.cs`, `IPlatformHaptics.cs`, `IPlatformNotifications.cs` | Mac WP0 | Windows only implements |
| `Horizon.Platform.Desktop/DesktopHost.cs`, `Power/DesktopPower.cs` | Mac WP0 | Windows needs item 2 of section 5.4 |
| `WindowManager*.cs`, `Swapchain.cs`, `FramePacer.cs`, `DesktopWindow.Waiting.cs`, `DawnProgram*.cs` | Mac WP1 | Windows needs items 5 to 8 |
| `Input/DesktopInput.cs`, `UIComponent.cs`, `CodeEditor.cs`, `TextBox.cs`, `InputEvent.cs` | Mac WP3 | Windows needs items 9 and 10 |
| `DawnScene.MacDock.cs`, `MacDockState.cs`, `DawnScene.MacSystem.cs` | Mac WP4 | Windows needs items 11 to 13 |
| Hex settings, catalogue and `en-gb.hor` | Mac WP0 | Windows needs item 3 |
| `LoopTiming.cs`, `SimulationLoop.cs` | W1 | Mac WP1 uses the wait helper |
| `IPlatformAttention.cs`, `IPlatformWindow.cs`, `IPlatformHost.cs`, `PlatformAppearance.cs`, `DesktopWindow.cs` | W0 | additions with defaults only |
| `TitleBar.cs`, `DesktopWindow.Frame.cs`, `DesktopWindow.HitTest.cs`, `DesktopWindow.Corners.cs` | W2 | the Mac branches in them are not edited |

Order: Mac WP0 and W0 first. Then W1 to W6 in parallel; with four agents, W1, W2, W3 and W4 go first and W5 and W6
follow.

---

## 7. What this PC cannot show

* Battery, Energy Saver switching by itself, a lid: needs a laptop.
* More than 60 Hz, two monitors of different rates or scales, G-Sync or FreeSync, Dynamic Refresh Rate.
* A precision touchpad, a touch screen, a pen, a haptic touchpad.
* ARM64.
* Anything that needs eyes or a hand without disturbing the person at the PC: Snap Layouts flyout, jump list
  picks, toast actions, input methods, Windows Hello.

Each is marked **person** or **needs other hardware** in the checks. Features that only such hardware can verify
ship switched off (DirectManipulation, pen) or do nothing without the hardware (haptics, boost).

---

## 8. Risks

* **Pacing is felt at once by everyone.** W1's first step is the smallest possible change with its own switch, and
  every later step is kept only if the trace improves. The policy itself is one package in the Mac plan, so there
  is one place where rates are decided, not two.
* **Two plans, one engine.** The file table in section 6.10 is the contract. Section 5.4 lists thirteen small
  requests to Mac packages; if one is declined, the Windows package named there loses the feature that needed it,
  not its other work.
* **Hand-written COM and WinRT.** One wrong slot is a crash in native code. Slots are taken from the IDL in the
  SDK, each interface gets a unit test against a fake object with the same layout, and the toast and haptics
  providers disable themselves on the first failing call.
* **The caption change alters who hears a press on the title bar.** The switch back stays for a release.
* **Toast identity without a shortcut** may not work on this build; the fallback (the installer's shortcut carrying
  the id) means toasts only in an installed Hex, not in a build run from its bin folder.
* **Efficiency Mode on the wrong thread** would slow agents while Hex is minimised. Only two named threads are
  touched, and check 6 of W1 covers both directions.
* **Unverified facts in this plan**, each with its check: the timer rounding as the cause of the calm lag (W1 check
  3); the compositor clock on mixed-rate monitors (W1 step 7); what DWM does with the corners of this window today
  (W2 check 6 on the baseline); HKCU toast registration (W3 check 2); the unit of the caret rectangle (W4 check 3);
  the ConPTY flag values (console headers); Vulkan 1.4 on Snapdragon.

---

## 9. Open questions for the owner

Owner's answers, 2026-11-30:
- Hex follows the system theme and accent by default on new installs only.
- On monitors faster than 120 Hz the frame cap follows the display.
- Mica is a spike only; the owner decides once its results are in.
- The owner did not answer the testing-hardware question. Plan on none: no CJK input methods installed here, no
  BOGROG laptop checks, no signing certificate, no ARM64 device. Checks that need any of these are "not possible here".
- For questions 3, 6, 9 and 10, the plan's own proposals stand.

The original questions:

1. **Follow the system theme by default on Windows?** This plan proposes on for new installs on Windows 11, off for
   existing ones, as on a Mac.
2. **Frame cap on fast monitors.** `frame_rate = display` would draw 240 frames a second on a 240 Hz panel while
   something moves. Follow the display fully, or cap at 120 or 144?
3. **Taskbar progress while agents merely work.** This plan shows nothing (only tasks, failures and approvals).
   Would a pulsing bar while any agent runs be wanted?
4. **Code signing.** Is a certificate available or planned? It gates the first-level Explorer menu, share target
   and a cleaner toast identity, and it would also stop SmartScreen warnings on the setup EXE.
5. **Hardware for the checks in section 7.** Is BOGROG a laptop with a precision touchpad, a high refresh panel
   and a battery, and may testers use it? Is any ARM64 Windows machine available?
6. **Windows Hello in Hex Link.** What should need consent: showing a pairing code, approving a new device, every
   use of the link key, or nothing? The provider is cheap; the policy is the Link workstream's.
7. **Language packs.** May Japanese, Chinese and Korean input methods be installed on this PC for the IME checks,
   or should those wait for a person?
8. **Mica.** Is a translucent window behind Hex's own glass wanted enough to justify a second presentation path, if
   the spike says that is the cost?
9. **Corner radius.** On Windows 11 the system's 8 px replaces a skin's own radius. Acceptable?
10. **ConPTY.** Ship Microsoft's newer `conpty.dll` and `OpenConsole.exe` (MIT, about 1 MB per architecture)
    with Hex?

---

## 10. Results log

Each package writes here what was built, how it was checked and on which machine.

### W0, 2026-11-30 (this PC, Windows 11 26300, RTX 3060, 60 Hz)

Branch `native/w0-win32-base`: horizon `ebd451f`, hex `477b4565`.

| Check | Result |
| --- | --- |
| Horizon.Tests | 2804 passed, 17 of them new. |
| Hex.Tests | 3525 passed, 2 skipped. |
| Selftest `settings win-shell win-text win-pointer` | 348/348. |
| Selftest `ux titlebar-targets` | 29/29. |
| Report | `os.build=26300`, `window.dpi_awareness=per_monitor_v2`. |
| NativeAOT publish | Starts. |

Not done: a selftest baseline taken before the change, and the DPI probe from outside the process.

### W5, 2026-11-30 (same PC, no touchpad or pen)

Branch `native/w5-pointer-input`: horizon `c208aa2`, hex `b89bbcc`.

The wheel follows the system's line and character counts and keeps GLFW's signs. The report showed Y 1.000/0.250 and X -1.000/-0.250. Pen and DirectManipulation are opt-in; DirectManipulation started in the smoke run. Haptics report "supported" with 0 devices, so no provider is registered.

| Check | Result |
| --- | --- |
| Horizon.Tests | 2830 passed, 26 of them new. |
| Hex.Tests | 3523 passed, 2 failed, 2 skipped. `The_latest_sync_state_wins_if_an_older_save_is_delayed` also fails on W0's branch. The Link rename test passed on retry. |
| Selftest `win-pointer` | 6/6. |
| Selftest `win-pointer settings` | 353/355. Both settings-cleanup failures also happen on W0's branch: a temp folder lock. |
| Selftest `layout ux titlebar-targets` | 212/213. The release-notes failure also happens on W0's branch. |

Needs hardware: touchpad scroll, inertia and pinch, pen, and haptic pulses. Left for P3, which owns the shared input contract: pen tilt and eraser data reaching the UI, and page scrolling sized to the control. W5 sizes a page by the window's client area.

### W1, 2026-11-30 (same PC; the monitors are 60 Hz HDR and 165 Hz SDR, not the single 60 Hz panel the plan assumed)

Branch `native/w1-timing-power`: horizon `ada0ea1`, hex `c60f9377`.

A wait of 20.8 ms, measured over 200 samples per path:

| Wait | p50 | p95 | p99 |
| --- | --- | --- | --- |
| Old (`WaitOne`) | 25.73 ms | 27.12 ms | 33.44 ms |
| New (`LoopTiming.WaitFor`) | 21.01 ms | 21.34 ms | 21.78 ms |

All 200 new waits were within 2 ms. `Win32Report` shows `wait.timer=high_resolution`. In a synthetic calm simulation at 24 Hz, frames within 2 ms went from 3/240 to 228/240.

**Refresh rate.** The device name had been read through ANSI marshalling of `MONITORINFOEXW`, so it came back as `\`. Windows HDR detection was broken by the same bug. Both now read it correctly. When the window moved across monitors, the reported rate followed: 165.003, then 60.000, then 165.003 Hz.

**Power and occlusion.** On AC with Energy Saver off, notifications register. A synthetic lock and unlock flips occlusion. EcoQoS is restored afterwards, and keep-awake holds can overlap.

| Check | Result |
| --- | --- |
| Horizon.Tests | 2869 passed, 37 of them new. |
| Hex.Tests | 3525 passed. A Link fixture file lock failed once on the final run and passed on retry. |
| Selftest `settings win-shell` | 347/349, the known failures. |
| Selftest `layout ux titlebar-targets` | 212/213, the known release-notes failure. |

Needs a laptop: battery transitions, automatic Energy Saver, and Dynamic Refresh Rate. P2 owns the frame cap and the traces. P6 owns taking keep-awake holds for Hex's own tasks and agents.

### W3, 2026-11-30 (same PC)

Branch `native/w3-taskbar-toasts`: horizon `015b329`, hex `31628df`.

* **Taskbar progress and badge** work. Windows drew the determinate progress in the current accent colour.
* **The jump list** has two tasks. Recent items are switched off on this PC, so the recent list could not show anything.
* **A toast** with two actions arrived grouped in Notification Center. Registering the app through the registry alone was enough. Permission reads `enabled` after the first send. Before the first send, `0x80070490` now reads as unknown rather than off.
* **`Win32Report`** no longer switches itself off when a reader and a writer overlap (horizon `6813e95`).
* **The shared finished-notification policy** is in `DawnScene.FinishedNotify.cs`: tasks, builds and agents, grouped per workspace, aware of focus and the settings. W3 writes the `AppUserModelId` key; W6 does the shortcuts and the uninstall cleanup. For P4, the Mac's init and update hooks call `InitFinishedNotifications()` and `UpdateFinishedNotifications()`.

| Check | Result |
| --- | --- |
| Horizon.Tests | 2845 passed. |
| Hex.Tests | 3538 passed, plus 1 known failure in Link sync. An earlier run passed all of them. |
| Selftest `win-shell settings` | 360/360. |
| Selftest `layout ux titlebar-targets` | 212/213, the known release-notes failure. |

These need a person: an approval answered from the toast, Do Not Disturb holding back the banner and the flash, and recent items in a workspace that has them switched on.

### W6, 2026-11-30 (same PC)

Branch `native/w6-system`: horizon `09265f0`, hex `ab9c9d61`.

What W6 added:

* Classic Explorer verbs and "Open with". The installer records the user's choice, Hex registers the file types itself, and uninstall cleans them up.
* Shortcut AUMIDs that match W3's.
* Dev Drive advice.
* ConPTY 1.25.261109001 bundled, with a fallback to the system's own ConPTY. It adds 1,208,944 bytes on x64 and 1,267,312 bytes on ARM64, plus its MIT notice.
* An optional Windows Hello check.
* An ARM64 CI check, which accepted 124 ARM64 PE files and rejected an x64 DLL slipped in as a test.

| Check | Result |
| --- | --- |
| Builds | Horizon, Hex x64 and ARM64, and Setup x64 and ARM64 all pass. |
| Tests | Horizon.Tests 2855 passed. Hex.Tests 3549 passed. The installer's tests: 75 passed. |
| Selftest `settings win-shell` | 347/349, the known failures. |
| Dusk selftest `sessions panes palette` | 47/48 on both ConPTY backends, the same as before W6. One prompt survives 20 resizes. |
| Explorer | The verb opened a path with spaces. The shell read `bogzxo.Hex.Dawn`. Registry exports before and after are byte-identical. |

Not verified: a full ARM64 NativeAOT publish, because the local SDK refuses to compile native code across OSes.

Needs a person: the Open with picker for `.json`, taskbar grouping when pinned, and Hello consent.

Needs other hardware: running on ARM64, and a real Dev Drive.

Needs a signed sparse package: a first-level Explorer menu.

### W4, 2026-11-30 (same PC)

Branch `native/w4-text-input`: horizon `bf6c2fa`, hex `c5be4b5b`. P1 is merged in.

IME was tested with synthetic messages for Japanese, Pinyin and Korean: preedit, conversion, commit and cancel all passed. The caret rectangle queried from the native side matched the rectangle the UI supplied. An emoji outside the BMP arrived as one event, and `WM_UNICHAR` stored `F0 9F 98 80` once. Touch keyboard: `available=1`, and show and hide both worked. The clipboard handles PNG, DIBV5 and `CF_HDROP` in both directions.

The main thread is now STA, in its own hex commit `ac1937b3`, because InputPane needs it. The MTA callers that were reviewed all run on worker threads. A `--window --mcp` smoke run worked: terminal command, copy, paste and close. The median time to first frame was 3.21 s before the change and 2.14 s after, but machine load differed between the two runs.

| Check | Result |
| --- | --- |
| Horizon.Tests | 2851 passed, 1 failed. `Pointer_sweep_and_repaint_allocate_zero_managed_bytes` allocates 81,200 bytes. It fails the same way on W0's branch, so it depends on load. |
| Hex.Tests | 3525 passed, 2 skipped. |
| Selftest `win-text settings` | 363/363. |
| Selftest `settings ux mcp win-*` | 436/438. Both failures are the settings-cleanup failures W0 also has. |

Needs a person: typing with a real CJK input method and seeing where the candidate window lands, physical touch, and Win+., Win+H and Win+V. P5 owns forwarding the caret and touch focus from the UI.

---

## Sources

* [Compositor clock](https://learn.microsoft.com/en-us/windows/win32/directcomp/compositor-clock/compositor-clock),
  [DCompositionWaitForCompositorClock](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-dcompositionwaitforcompositorclock),
  [DCompositionBoostCompositorClock](https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-dcompositionboostcompositorclock)
* [Compositor clock with two monitors (developer report)](https://learn.microsoft.com/en-us/answers/questions/1340456/dcompositionwaitforcompositorclock)
* [PowerSettingRegisterNotification](https://learn.microsoft.com/en-us/windows/win32/api/powersetting/nf-powersetting-powersettingregisternotification),
  [Energy saver](https://learn.microsoft.com/en-us/windows-hardware/design/component-guidelines/energy-saver)
* [Send a local toast notification from other types of unpackaged apps](https://learn.microsoft.com/en-us/windows/apps/design/shell/tiles-and-notifications/send-local-toast-other-apps)
* [InputHapticsManager](https://learn.microsoft.com/pl-pl/uwp/api/windows.devices.haptics.inputhapticsmanager),
  [Input device haptics implementation guide](https://learn.microsoft.com/en-us/windows-hardware/design/component-guidelines/input-haptics-implementation-guide)
* Windows SDK 10.0.26100.0 headers and IDL on this PC: `winnt.h` (power setting GUIDs), `dcomp.h`, `dwmapi.h`,
  `processthreadsapi.h`, `winuser.h`, `consoleapi.h`, `windows.devices.haptics.idl`, `windows.ui.notifications.idl`,
  `UserConsentVerifierInterop.idl`, `inputpaneinterop.idl`.
