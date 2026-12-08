# Hex on macOS 27: native integration plan, part 2

Status: plan, 2026-11-30, revised after the survey of the apple-isms fork. Planning only, no product code was changed.

This plan follows `macos-native-plan.md` (2026-11-24) and does not re-plan what that plan finished. It is built around
the apple-isms work: first confirm it is on the PC repositories and review it, then finish what it left partial or
unwired, then add new things.

How this was researched:

* The PC checkouts of `hex` and `horizon` were read directly. File and line references are to those checkouts.
* The fork (`/Users/bogz/work/apple-isms` on the MacBook Pro) could not be read from the PC. What is said about it
  comes from the summary of `/Users/bogz/work/FORK-SURVEY.md`.
* Nothing was run on the Mac by the author. Every statement about behaviour on a Mac is from reading code and is
  marked "to verify".

"The tester" below is a Sonnet agent running as a T3 agent on the MacBook Pro (user `bogz`), not over SSH. It builds
and runs Hex there and drives it through its MCP server.

---

## 1. Where the apple-isms work is

**Settled 2026-11-30: the PC's `development` already has it. Nothing needs porting.** The fork is where these
features build and run on the Mac.

| | Base (`origin/development`) | Fork | PC checkout |
| --- | --- | --- | --- |
| hex | `6b8efbed` (Hex 3.6.5) | `8a1b288`, 4 commits, 138 files, +22.5k | `f612de59`, 4 commits, 138 files, +22,531, -488 |
| horizon | `093870b` | `7480e55`, 4 commits, 183 files, +16.5k | `decdc96`, 7 commits, 183 files, +16,479, -992 |

Same bases, same file counts, same line counts. The hashes differ because the PC's commits are the same 2026-11-29
drop committed separately; the PC's horizon has three small test-fix commits more. The PC commits are local only
(`hex` is ahead 4 and `horizon` ahead 7 of `origin/development`); nothing is pushed.

A cheap confirmation, if anybody wants proof to the byte. The PC's tree hashes are:

```
hex      HEAD^{tree} = 3fddadefefa0630390e07bdc3a42c0da90fc9983
horizon  HEAD^{tree} = a27a000682a54974be85306daee547934a9981c7
```

`git rev-parse 'HEAD^{tree}'` in `apple-isms/hex` and `apple-isms/horizon` prints the same two values if the trees are
identical.

**Warning.** The fork's `run-agent.sh` holds a hard-coded keychain password. It must never be copied, committed,
bundled or pasted into a brief.

The PC commits, for the review in P0:

| Repository | Commit | Files | Lines | Subject |
| --- | --- | --- | --- | --- |
| horizon | `6818457` | 129 | +14,289 | Apple fluid spring physics, native macOS continuity bridges, HDR/EDR display pipeline |
| horizon | `1bcb9a2`, `a26ff2c`, `d14ac99` | 7, 10, 4 | +30 | Test serialisation and one guard |
| horizon | `5b4d851`, `2fda4c5`, `decdc96` | 16, 17, 30 | +2,221 | Control clipping, contrast, keycaps, overlay scrollbars, minimap |
| hex | `e42fe70e` | 85 | +19,877 | Apple-isms animations, macOS ecosystem hooks, HDR asset inspector |
| hex | `de3b8351`, `8918b5b2`, `f612de59` | 37, 34, 38 | +3,037 | Look polish, HDR split bounds, shortcut formatting, haptic drops |

Two commits carry 34,000 of the 39,000 added lines, with no commit bodies. Neither can be reviewed as one piece, and
neither has a recorded check on a Mac.

---

## 2. State of each area

"Survey" is the fork survey's word for the state. "PC" is what reading the PC checkout showed.

| Area | Survey | PC: where, and what is missing | Checked on a Mac |
| --- | --- | --- | --- |
| Menu bar, traffic lights, scroll, pinch, IME, appearance, panels, Dock | in the base | first plan's results log | yes |
| Springs, overlay scrollbars | DONE | `Horizon.UI/Animation/UISpring.cs`, `UIRubberBand.cs`, `UIDockMagnifier.cs` | no |
| Haptics | DONE | `MacHaptics.cs`, `IPlatformHaptics.cs`, about 30 call sites. **No setting**; two calls with no gesture; dock grips and drop targets not wired | no |
| HDR/EDR | DONE, UNVERIFIED | `DisplayColorInfo.cs`, `WindowManager.Color.cs`, `MacWindowChrome.cs:189-237`, `DesktopWindow.Mac.cs:109`, `DesktopWindow.Hdr.Windows.cs` | no |
| Gestures: pressure, rotate, swipe | PARTIAL, never on a real trackpad | `MacGestures.cs:59-63`, `UICompositor.Input.cs:703`, `DawnScene.Places.cs`, `DawnScene.LookUp.cs:246` | no |
| Display link | UNWIRED | `MacDisplayLink.cs:58`, `Start` has no callers | no |
| Display refresh query | in the base | Read and cached (`MacWindowChrome.cs:310-322`), **never used**: `DesktopWindow.Mac.cs:34` has no readers | no |
| Low Power Mode, battery | PARTIAL | `MacPower.cs:218-277`; used at `WindowManager.Application.cs:21,208,224,241`. **No thermal state.** Two `MacPower` classes (`DesktopPower.cs:52`, `Mac/MacPower.cs:13`) | partly |
| Notifications | PARTIAL, needs a signed bundle | `MacNotifications.cs`, `MacBlocks.cs`, `DawnScene.MacNative.cs:310-361`. Agent approvals only | no |
| Touch ID | UNWIRED | `MacBiometrics.cs`, `IPlatformBiometrics.cs`, registered at `DesktopHost.cs:111`, no caller in Hex | no |
| Window tiling, status item, Services, share, drag out, colour panel, Dock menu | done | `DesktopWindow.Frame.cs`, `MacStatusItem.cs`, `MacServicesAndShare.cs`, `MacDragDrop.cs`, `MacColorPanel.cs`, `MacDock.cs`. The editor does not offer its selection to Services | no |
| `hex://` links, Handoff, Spotlight index, Finder tags, Keychain, Quick Look card, Quick Note, Look Up, Tab Overview, Time Machine, Focus Mode, activity pill, Spotlight calculator, sounds | mostly done | `HexUrlRouter.cs`, `DawnScene.Handoff.cs`, `MacSpotlightIndex.cs`, `HexKeychain.Mac.cs`, `DawnScene.QuickLook.cs` and the rest of `e42fe70e` | no |
| App Nap | not in the survey | Token API at `MacPower.cs:68-122`, **no caller in Hex** | no |
| Momentum scrolling | in the base | Synthesised by Hex because the system sends none (first plan, section 7) | yes |
| Text input beyond composition (reconversion, dictation context) | not in the survey | SDL's stubs | no |
| Spell checking | not in the survey | Windows only: `Hex.Core/Editing/WindowsSpelling.cs`, `DawnScene.Spelling.cs:88` | n/a |
| Picture paste into an agent chat | not in the survey | Windows only: `ClipboardPicture.cs:10`, set only at `GlfwKeyboard.cs:27` | n/a |

`docs/macos-app.md:84` says the display host paces to `NSScreen.maximumFramesPerSecond`. The code reads that value
and does nothing with it.

---

## 3. Findings that shape the plan

### 3.1 Frame pacing today

The render thread runs `WaitForDemand`, `PaceCalmFrames`, `WaitForFrame`, then draws and presents
(`WindowManager.cs:733-735`). Hex asks for `VSync = true` and `FramesPerSecond = 120.0`
(`DawnProgram.cs:223-225`, `DawnProgram.Hosted.cs:31-33`, `DuskProgram.cs:130-132`).

In order of likely cost:

1. **The calm rate does not divide the refresh rate.** While the screen changes with nobody touching it (an agent's
   chat streaming in), ticks drop to 24 a second and frames to one per half calm tick, 20.8 ms
   (`WindowManager.Application.cs:223,399-422`). On a 120 Hz panel that is 2.5 refreshes, so frames alternate between
   16.7 and 25 ms. On a 60 Hz panel it is 1.25 refreshes, so every fourth frame is held for two. Streaming text and
   auto-scroll look uneven. This is the most likely cause of "laggy at times" from the recent throttling work.
2. **The calm state is a cliff, and leaving it relies on about 100 hand-written calls.** `CalmPeriodFor`
   (`WindowManager.Application.cs:253-274`) returns the full rate only for 0.5 s after input or while somebody calls
   `RequestSmooth`. Any motion that outlives 0.5 s and whose code forgot the call drops to the calm rate mid-flight.
   The apple-isms work added dozens of new springs; each is one more place to forget.
3. **The software limiter is not locked to the display.** `WaitForFrame` (`WindowManager.cs:588-611`) calls
   `LoopTiming.WaitUntil(nextFrame, spin: false)`. Off Windows that ends in `Thread.Sleep(ceil(milliseconds))`
   (`LoopTiming.cs:65`). An 8.33 ms period is slept as 9 ms plus the scheduler's error. The average holds, because
   `nextFrame` is an absolute schedule, but each frame starts at an arbitrary phase against the vertical blank. A
   frame that just misses a blank is shown one refresh late.
4. **The 120 is a constant, not the display's rate.** On a 60 Hz display Hex draws up to twice what can be shown.
5. **The present mode on MoltenVK is not known.** `Swapchain.cs:230-239` asks for Mailbox and falls back to FIFO.
   MoltenVK has historically offered FIFO and Immediate; what the bundled version offers is not logged. With FIFO and
   three drawables, frames drawn faster than the display queue up, which adds latency and makes `LowLatency`'s 480
   urgent frames a second (`WindowManager.Latency.cs:20`) pointless on a Mac.
6. **Low Power Mode does not lower the frame cap**, only the calm rates. macOS itself limits a ProMotion panel to
   60 Hz in Low Power Mode.
7. **No thermal response and no occlusion response.** `NSProcessInfo.thermalState` and `NSWindow.occlusionState` are
   never read. A fully covered window is treated as unfocused (10 Hz), not hidden.
8. **Two `MacPower` classes** observe the same notification; the one made by the module initializer
   (`DesktopPower.cs:19,29`) is replaced at `DesktopHost.cs:105-107` and never disposed.

### 3.2 Momentum scrolling

The first plan records that a real trackpad sent no momentum events, and Hex now measures finger speed and glides by
itself. The probable cause: SDL2 registers the user default `AppleMomentumScrollSupported = NO` for the process when
it sets up the application. This is from memory of SDL's Cocoa source, not from a check on this SDL build. The test
takes ten minutes (P3). If it holds, real momentum comes back and Hex's glide becomes the fallback.

### 3.3 Haptics

`MacHaptics` calls `NSHapticFeedbackManager.defaultPerformer performFeedbackPattern:performanceTime:` with a 25 ms
rate limit (`MacHaptics.cs:17,54`). Missing: a setting; a rule for when a haptic is allowed (`UIDialog.cs:327` and
`Notifications.cs:450` fire with no gesture in progress); and the cases the brief names that are not wired: dock
grips (`Hex.Shell/HexSplitter.cs`), drop targets (`Hex.Shell/HexDropOverlay.cs`) and the designer's resize handles.
Split-centre snap (`DawnScene.Split.cs:217,253`), designer alignment guides (`HexDesigner.Pointer.cs:119-130`) and tab
reorder (`TabStrip.cs:1050`) are wired.

### 3.4 Touch ID and Link pairing

`MacBiometrics.AuthenticateAsync` wraps `LAContext evaluatePolicy:localizedReason:reply:` (`MacBiometrics.cs:54,104`).
The place to ask is the approve choice of the pairing dialog, `DawnScene.LinkPairing.cs:53-60`. One hazard: the
dialog's `Closed` handler posts `ask.Decide(null)` for the next tick (`:106-113`) and relies on the button's answer
arriving first. An asynchronous Touch ID prompt between the click and the answer would lose that race, so the dialog
has to stay open, with its buttons disabled, until the prompt returns.

### 3.5 Things a Mac user will notice that neither the fork nor a plan covers

* **Pasting a screenshot into an agent chat does nothing on a Mac.**
* **The app icon.** `make-app.sh:195-204` builds `Hex.icns` from a PNG. From macOS 26 an app without a layered icon
  in an asset catalog is drawn shrunk on a grey rounded tile. To verify on 27.2.
* **Background agents can be napped**, since nothing holds an activity.
* **Automatic window tabbing.** The window is a titled one now, so AppKit may add "Show Tab Bar" and "Merge All
  Windows" to the menus. To verify; the fix is one call.

---

## 4. Coverage of the brief

Cost: S is under a day, M is 1 to 3 days, L is more, for one implementing agent plus verification on the Mac.

### 4.1 ProMotion and variable refresh

**One policy object decides the target frame interval from demand, display and power, and on a Mac the render thread
waits on the display's own clock instead of a software timer.**

Demand levels replace the binary calm/full state. The policy is a new pure class, `FramePacer`, with unit tests.

| Level | Entered when | On 120 Hz | On 60 Hz | Low Power Mode | Thermal serious | Thermal critical |
| --- | --- | --- | --- | --- | --- | --- |
| Interactive | input in the last 0.5 s, a drag, scroll phase touching or momentum, pinch | 120 | 60 | 60 | 60 | 30 |
| Animating | any spring, tween, glide or eased scroll is active | 120 | 60 | 60 | 60 | 30, motion shortened |
| Streaming | the screen changes with nobody touching it | 30 | 30 | 15 | 20 | 10 |
| Unfocused streaming | as above with another app in front | 10 | 10 | 5 | 5 | 5 |
| Idle | nothing | none, heartbeat 1/s | same | same | same | same |
| Hidden | minimised, or the window is not visible | none | none | none | none | none |

Rules:

* Every target is a whole divisor of the display's refresh rate, so each frame is shown for a whole number of
  refreshes. This removes finding 1.
* Raising the level is immediate. Lowering it waits 150 ms after the last request.
* "Animating" comes from a central count of active motions, not from each call site. The count lives in the engine
  core (`MotionLease`), so the window manager reads it without depending on the UI assembly. `UISpring`,
  `TweenContext` and `UIScrollEase` take a lease while they move. Every existing `RequestSmooth` call stays valid.
  This removes finding 2, and covers the new springs without touching their call sites.
* On battery without Low Power Mode the cap stays at 120 Hz (the owner's decision); only the streaming rate changes.

Clock, on a Mac:

* `NSScreen.maximumFramesPerSecond`, `minimumRefreshInterval` and `maximumRefreshInterval` give the range, re-read on
  `NSWindowDidChangeScreenNotification` and `NSApplicationDidChangeScreenParametersNotification`.
* `-[NSView displayLinkWithTarget:selector:]` (macOS 14) gives a `CADisplayLink` that follows the view's display.
  `MacDisplayLink.cs` builds one already. To change: add it to the run loop of a **dedicated thread**, not the main
  run loop (`MacDisplayLink.cs:136-139`), so a busy main thread or a modal panel cannot delay frames; read
  `targetTimestamp`; signal a semaphore; set `paused` at Idle and Hidden.
* `CADisplayLink.preferredFrameRateRange` (`CAFrameRateRange`, declared at `MacDisplayLink.cs:18-24`) is set to the
  policy's target. This is what lets the system lower the panel's own refresh rate.
* `WaitForFrame` waits on the semaphore with a timeout of two periods and falls back to today's timer for that frame
  on timeout. Windows and Linux keep the timer and take their rate from the display.
* `CAMetalDisplayLink` is not usable: it hands out the drawable, and MoltenVK owns `nextDrawable`.

Presentation: log the present mode once (`Swapchain.cs:239`). On a Mac use FIFO deliberately and, only if the trace
shows queued frames, take `minImageCount` images instead of one more (`Swapchain.cs:255-256`); MoltenVK sets
`CAMetalLayer.maximumDrawableCount` from the image count. MoltenVK's present timing (`VK_GOOGLE_display_timing`, or
`VK_EXT_present_timing` if the bundled version has it) is used for the trace only.

Power and heat: `NSProcessInfo.thermalState` (0 nominal to 3 critical) and
`NSProcessInfoThermalStateDidChangeNotification`; `isLowPowerModeEnabled` is read already;
`NSWindow.occlusionState` and `NSWindowDidChangeOcclusionStateNotification` map to Hidden. Thermal serious also turns
glass blur down, as Low Power Mode does at `DawnScene.Materials.cs:88-92`.

**Measurement comes first.** Before any behaviour changes:

* `HORIZON_FRAME_TRACE=<file>`, and a Hex command "Developer: Record Frame Pacing (10 s)" writing
  `~/Library/Logs/Hex/frame-pacing.txt`, so the tester can start it through MCP.
* Per frame: level, target, time in each of the three waits, CPU time, present return time, the link's
  `targetTimestamp`. Summary: frame count, 50th, 95th and 99th percentile interval, intervals over 1.5 periods
  (missed refreshes), present mode.
* The trace is recorded on the unchanged build as the baseline. A change that does not lower missed refreshes is not
  kept. That is how this package is held to "fix, not worsen". `HORIZON_PACING=legacy` keeps the old behaviour
  available for comparison.
* Two overrides for checks that cannot be made by hand: `HORIZON_DISPLAY_HZ=<n>` forces the reported refresh rate,
  and `HORIZON_THERMAL=<0..3>` forces the thermal level.

Cost: M to L. Risks: the link stopping while the window is partly visible (timeout fallback); a second high-priority
thread; FIFO with two images blocking longer in `vkAcquireNextImageKHR` (the trace shows it).

### 4.2 Haptics

* API: `NSHapticFeedbackManager`, patterns Generic (0), Alignment (1), LevelChange (2), which is what
  `HapticPattern` already is. `performanceTime` stays `Now`.
* A gate inside `PlatformHaptics.Perform`, so every existing call site is covered without editing it: the setting, a
  "gesture in progress" test (a pointer button down, or a trackpad phase in the last 100 ms), and a rate limit per
  pattern.
* Setting `haptics`: `off`, `snaps` (Alignment and LevelChange only; the default, by the owner's decision), `all`.
* New call sites: dock grips reaching a snap or a minimum, drop target changing during a drag, designer resize
  handles matching another element, slider detents. Remove `UIDialog.cs:327` and `Notifications.cs:450`.

Cost: S to M.

### 4.3 Input

| Item | State and plan | API | Cost |
| --- | --- | --- | --- |
| Precise scroll, phase, horizontal | Done in the base. | `NSEvent.scrollingDeltaX/Y`, `phase`, `momentumPhase` | none |
| Momentum | Restore the system's (3.2). Hex's glide stays as fallback. | `NSUserDefaults` `AppleMomentumScrollSupported` | S |
| Pinch, smart zoom, swipe | Done in the base. | `magnifyWithEvent:`, `smartMagnifyWithEvent:`, `swipeWithEvent:` | none |
| Rotate, pressure | Written, never on a real trackpad. Test, then fix what fails. Add the three-finger tap. | `rotateWithEvent:`, `pressureChangeWithEvent:`, `quickLookWithEvent:` | S |
| IME composition and candidate position | Done through SDL. A person tries Japanese, Pinyin and Korean. | SDL `TEXTEDITING_EXT`, `SDL_SetTextInputRect` | verify |
| Reconversion, dictation with context, exact candidate rectangles | SDL's view answers with stubs. Replace those methods with ones backed by the focused text control. | `NSTextInputClient`: `selectedRange`, `markedRange`, `attributedSubstringForProposedRange:actualRange:`, `firstRectForCharacterRange:actualRange:`, `characterIndexForPoint:`, via `class_replaceMethod` | M |
| Force Click look up | Hex's popover on code exists. Add the system dictionary on prose. | `-[NSView showDefinitionForAttributedString:atPoint:]` | S |
| Dictation | Works as far as SDL's text input goes; the row above makes it replace and correct. | `NSTextInputClient` | with that row |
| Writing Tools | Needs `NSWritingToolsCoordinator` and a full text-input client. Later. | macOS 15.2 | L |
| `NSTextSelectionManager` (new in macOS 27) | For AppKit views; Hex draws its own selection. | n/a | skip |

### 4.4 Window and system

| Item | State and plan | API | Cost |
| --- | --- | --- | --- |
| Traffic lights, full screen, native drag, tiling | Done. | n/a | verify tiling |
| Window tabbing | Turn automatic tabbing off. Real native tabs need one NSWindow per Hex window; not planned. | `NSWindow.allowsAutomaticWindowTabbing = NO` | S |
| Stage Manager | Should follow from the titled window. | `NSWindow.collectionBehavior` | verify |
| Menu bar, standard shortcuts, Services menu | Done. | n/a | none |
| Services on the selection | The editor offers its selection and takes a replacement. | `registerServicesMenuSendTypes:returnTypes:`, `validRequestorForSendType:returnType:`, `writeSelectionToPasteboard:types:`, `readSelectionFromPasteboard:` | S to M |
| Dock menu and badge | Done. | n/a | verify |
| Notifications | Agent approvals exist. Add a task or build finishing and an agent finishing or failing, only while Hex is not active. Needs a bundle signed with a stable identity. | `UNUserNotificationCenter`, `threadIdentifier`, `interruptionLevel`, `getNotificationSettingsWithCompletionHandler:` | S to M |
| Quick Look | The card exists. For kinds it cannot show, open the system panel. | `QLPreviewPanel`, `QLPreviewPanelDataSource` | M |
| Spotlight, recent documents, Handoff | Written. Handoff between devices cannot be checked here (no second Mac); "activity published" is the check. | `CSSearchableIndex`, `noteNewRecentDocumentURL:`, `NSUserActivity` | verify |
| Appearance, accent, accessibility switches | Done. | n/a | none |
| EDR/HDR | Written, unverified. Check that the layer's colour space survives a swapchain rebuild; MoltenVK sets it itself. | `CAMetalLayer.wantsExtendedDynamicRangeContent`, `colorspace` | verify |
| App Nap | Hold an activity while agents, tasks or terminals have live work. | `beginActivityWithOptions:reason:` (wrapped at `MacPower.cs:68`) | S |
| Idle wakeups | About 11 a second measured. Lengthen the idle waits when nothing is due (`DesktopWindow.Waiting.cs:28`, `WindowManager.Application.cs:32`). | n/a | S, in pacing |
| Thread quality of service | Render and simulation threads user-interactive, indexers utility. Check what .NET's `ThreadPriority` maps to first. | `pthread_set_qos_class_self_np` | S |

### 4.5 Anything else

| Item | Why | API | Cost |
| --- | --- | --- | --- |
| Touch ID for Link pairing | The bridge is written and never called. | `LAContext evaluatePolicy:` | S |
| Picture and file paste | Screenshots into agent chats; files from Finder into the explorer. | `NSPasteboard`, `public.png`, `public.tiff`, file URLs | S |
| App icon for macOS 26 and later | No grey tile. | Icon Composer `.icon`, `actool`, `CFBundleIconName` | S |
| Spell checker | Parity with Windows. | `NSSpellChecker` | M |
| Reveal in Finder without a child process | `open -R` at `HexExplorer.Files.cs:134` selects one file. | `NSWorkspace activateFileViewerSelectingURLs:` | S |
| Start at login | Resident mode. | `SMAppService.mainApp` | S |
| VoiceOver announcements | First step only. | `NSAccessibilityAnnouncementRequestedNotification` | S, later |
| Pull to refresh, Liquid Glass materials | AppKit views only; Hex draws its own. | n/a | skip |

macOS 27's notes say gesture recognizers are now AppKit's primary input mechanism. SDL2's `mouseDown:` handling still
works; it is a risk to watch on each beta, not work to do.

---

## 5. Ranking

Three tiers, as the work has to go; inside a tier, by user value per effort. Value: 5 is "feels broken without it".

| Tier | Item | Value | Effort | Package |
| --- | --- | --- | --- | --- |
| 1. Land | Review the apple-isms work in slices; check it on the Mac | 5 | M | P0 |
| 1. Land | Shared additions, one `MacPower` with thermal state, hooks, settings | 3 | S to M | P1 |
| 2. Finish | Frame pacing: display link wired, divisor rates, thermal, occlusion | 5 | M to L | P2 |
| 2. Finish | Gestures on a real trackpad; system momentum | 4 | S | P3 |
| 2. Finish | Haptics setting and gate (in P1), then grips and drop targets | 3 | S | P1, P3 |
| 2. Finish | Stable signing so notifications work; build and agent notifications | 3 | S to M | P4 |
| 2. Finish | Touch ID in Link pairing | 2 | S | P4 |
| 3. New | Picture and file paste | 4 | S | P6 |
| 3. New | App icon for macOS 26 and later | 3 | S | P4 |
| 3. New | App Nap activity; automatic tabbing off | 3 | S | P6 |
| 3. New | Text input client (4 for CJK users) | 2 to 4 | M | P5 |
| 3. New | Force Click dictionary on prose | 2 | S | P5 |
| 3. New | Spell checker | 3 | M | P6 |
| 3. New | Services on the selection | 2 | S to M | P6 |
| 3. New | System Quick Look panel, Finder reveal, start at login | 1 to 2 | S to M | P6 |

Order:

```
P0 review and check ──> P1 foundation ──> P2, P3, P4 (finish)  and  P5, P6 (new), all five in parallel
```

P2 to P6 own disjoint files, so they can all run at once. If agents are short, tier 2 goes first. The Mac half of P0
can start at once, since the fork builds and runs on the Mac today.

---

## 6. Shared platform interfaces

`hex/docs/windows-native-plan.md` did not exist when this was written. The rule here is to reuse what is already in
`horizon/Horizon/Platform/`, and add as little as possible. The Windows plan should build on the same types. Note for
that plan: the apple-isms work also changed two Windows files, `DesktopWindow.Hdr.Windows.cs` (DisplayConfig and DXGI
HDR) and `DesktopWindow.Frame.Windows.cs` (maximise right-click).

### 6.1 Existing, used as they are

| Interface | File | What a Windows provider maps it to |
| --- | --- | --- |
| `IPlatformHaptics`, `HapticPattern`, `PlatformHaptics` | `IPlatformHaptics.cs` | Haptic touchpads, or absent (`PlatformHaptics.Current` null) |
| `DisplayColorInfo`, `DisplayColorGamut` | `DisplayColorInfo.cs`; delivered by `IPlatformWindow.ColorInfo` (`IPlatformWindow.cs:107`) and `IPlatformEvents.DisplayColorChanged` (`IPlatformHost.cs:149`); read at `WindowManager.DisplayColor` (`WindowManager.Color.cs:21,54`) | Already implemented in `DesktopWindow.Hdr.Windows.cs` |
| `IPlatformPower`, `PlatformPower` | `PlatformPower.cs` | `Win32Power` in `DesktopPower.cs:255` |
| `IPlatformNotifications`, `PlatformNotificationRequest` | `IPlatformNotifications.cs` | Toast notifications |
| `IPlatformAttention` | `IPlatformAttention.cs` | Taskbar flash, overlay icon, jump list |
| `IPlatformBiometrics` | `IPlatformBiometrics.cs` | Windows Hello |
| `IPlatformAppearance` | `IPlatformAppearance.cs` | Dark mode, accent, animations setting |
| `IPlatformDialogs`, `PlatformMenu` | `IPlatformDialogs.cs`, `PlatformMenu.cs` | Common item dialogs; no native menu |

`IPlatformMacServices` stays Mac-only by name and is not a shared interface.

### 6.2 Additions (P1 owns all of them)

**Display timing, in the shape of `DisplayColorInfo`.** No new registry: the same snapshot-plus-event path the colour
info uses.

```csharp
namespace Horizon.Platform;

/// What the screen the window is on can do. RefreshHz is the most it shows a second, MinRefreshHz the least it
/// can drop to (equal to RefreshHz on a fixed-rate screen).
public readonly record struct DisplayTimingInfo(double RefreshHz, double MinRefreshHz, bool VariableRefresh)
{
    public static DisplayTimingInfo Unknown => new(0.0, 0.0, false);   // 0 means "use the configured limit"
}

public interface IPlatformWindow            // additions, with defaults so other hosts compile
{
    DisplayTimingInfo TimingInfo => DisplayTimingInfo.Unknown;

    /// Blocks the render thread until the next refresh or the timeout. False when there is no display clock
    /// or it timed out. targetTicks is when that refresh reaches the screen, in Stopwatch ticks, 0 if unknown.
    bool WaitForVsync(int timeoutMs, out long targetTicks) { targetTicks = 0; return false; }

    /// How often frames will come, 0 for none. A hint; a fixed-rate screen ignores it.
    void SetPreferredFrameRate(double framesPerSecond) { }
}

public interface IPlatformEvents            // addition
{
    void DisplayTimingChanged(DisplayTimingInfo timing) { }
}
```

`WindowManager.DisplayTiming` and `WindowManager.DisplayTimingChanged` mirror `DisplayColor` and
`DisplayColorChanged`. Mac: `NSScreen.maximumFramesPerSecond` and `CADisplayLink`. Windows, for that plan to decide:
the rate from `DwmGetCompositionTimingInfo` or `QueryDisplayConfig` (the HDR code already walks `DisplayConfig` and
has a `RefreshRate` field at `DesktopWindow.Hdr.Windows.cs:373`), the wait from `DCompositionWaitForCompositorClock`
or `IDXGIOutput::WaitForVBlank`, the hint a no-op.

**Power.** One member:

```csharp
public enum ThermalLevel { Nominal, Fair, Serious, Critical }

public interface IPlatformPower
{
    ThermalLevel Thermal => ThermalLevel.Nominal;   // new; Changed is now raised for it too
}
```

**Haptics.** No new enum and no change to `IPlatformHaptics`. Two members on the static class:

```csharp
public enum HapticPolicy { Off, Snaps, All }        // Snaps allows Alignment and LevelChange

public static class PlatformHaptics
{
    public static HapticPolicy Policy { get; set; }           // from the app's setting
    public static Func<bool>? GestureActive { get; set; }     // set by the input manager
    // Perform(HapticPattern) is unchanged for callers and now passes the gate and a per-pattern rate limit
}
```

**Notifications.** Additive, all with defaults:

```csharp
public enum NotificationUrgency { Passive, Active, TimeSensitive }
public enum NotificationPermission { Unavailable, NotAsked, Granted, Denied }

// PlatformNotificationRequest gains: string Group = "", NotificationUrgency Urgency = Active, bool Sound = true
// IPlatformNotifications gains:      NotificationPermission Permission => Unavailable;  void RequestPermission() { }
```

**Clipboard.** `Horizon/Input/ClipboardPicture.cs` gains two delegates beside `Reader`:
`Action<ReadOnlyMemory<byte>>? Writer` and `Func<IReadOnlyList<string>>? Files`. Each platform sets them as Windows
sets `Reader` today.

**Spelling**, in `Hex.Core/Editing/` because spelling already lives there: `ISpellChecker` with `IsAvailable`,
`Check(text, language)`, `Suggest(word, language)`, `Learn(word)`, `Ignore(word)`. `WindowsSpelling` implements it
unchanged.

### 6.3 How packages register without sharing a file

P1 adds partial-method hooks; each later package supplies the body in a file of its own. A partial method with no
body compiles to nothing, so P1 builds alone and no two packages edit the same file.

* Engine, new `Horizon.Platform.Desktop/Mac/MacServices.cs`, called once from `DesktopHost.Initialize`:
  `static partial void InstallDisplayTiming(DesktopWindow window);`, `InstallTextInput`, `InstallClipboard`,
  `InstallWindowBehaviour`.
* Hex, in `DawnScene.MacNative.cs`, called from `InitMacNative` and `UpdateMacNative`: `partial void InitMacPacing();`,
  `InitMacNotify();`, `UpdateMacNotify(float dt);`, `InitMacSystem();`, `UpdateMacSystem(float dt);`,
  `InitMacSpelling();`.

---

## 7. Work packages

Rules for all packages are the first plan's section 5 (AOT and trim safe, `OperatingSystem.IsMacOS()` guards, AppKit
on the main thread only, pure logic unit tested on Windows), plus:

* A package edits only the files it owns. A change needed elsewhere is asked of the owner.
* Hex's settings files and the shared platform types belong to P1. Later packages read what P1 added.
* Gates: the Hex build and the whole unit test run on Windows; on the Mac, `dotnet build Hex/Hex.csproj -r osx-arm64`
  with 0 errors and the unit tests; then the package's acceptance checks.
* On the Mac, Hex runs as `Hex/bin/Debug/net11.0/osx-arm64/Hex --window --mcp`. Checks that need a bundle
  identifier (notifications, Spotlight, Handoff, the icon) run from a `Hex.app` made by `scripts/macos/make-app.sh`.
* A check that needs a hand on the trackpad, a finger on the sensor, or eyes on the screen is marked **person**.
* Not possible on this Mac, by the owner's answers: an external display, a second Mac, a paid developer account.
  Checks that would need them say what stands in.

### P0. Review and check the apple-isms work (first)

* **Contract:**
  1. **Confirm.** Optionally compare the tree hashes of section 1. If they ever differ, the difference comes over
     as a `git bundle` made on the Mac into a branch `apple-isms` on the PC, and is settled file by file by which
     side's tests pass. `run-agent.sh` is never part of it.
  2. **Review in slices.** The two large commits are reviewed by path, one slice at a time
     (`git diff <base> HEAD -- <paths>`), each by one reviewer, with findings filed against the package that owns
     the files:

     | Slice | horizon paths | hex paths |
     | --- | --- | --- |
     | A. Platform bridges | `Horizon/Platform/*`, `Horizon.Platform.Desktop/Mac/*`, `DesktopHost.cs`, `MacNativeBridgesTests.cs`, `ApplePlatformAndOpticsTests.cs` | `DawnScene.MacNative.cs`, `MacOpenDocuments.cs`, `HexUrlRouter.cs`, `DawnScene.Handoff.cs`, `MacSpotlightIndex.cs`, `HexFinderTags.Mac.cs`, `DawnScene.FinderTags.cs`, `HexKeychain.Mac.cs`, `HexLinkSecrets.Native.cs`, `DawnScene.MacDock.cs`, `DawnScene.Recent.cs`, `Info.plist.in` |
     | B. HDR/EDR | `WindowManager.Color.cs`, `Swapchain.cs`, `GraphicsDevice.*.cs`, `DesktopWindow.Hdr.Windows.cs`, `UIHdr.cs`, EXR reader, shaders, `HdrPipelineTests.cs` | `HexHdrInspector.cs`, `DawnScene.Hdr.cs`, `HexPictureView.cs`, `DawnScene.Images.cs`, `HexHdrTests.cs` |
     | C. Springs and motion | `Horizon.UI/Animation/*`, `WindowPanel.Motion.cs`, `Collapsible.cs`, `Button.cs`, `UIDialog.cs`, `MenuPanel*.cs`, `UIChooser.cs`, `Notifications.cs`, `UIComponent.Sliding.cs`, `UIOverscroll.cs`, their tests | `DawnScene.Motion.cs`, `DawnScene.Materials.cs`, `DawnScene.DockMagnify.cs`, `DawnScene.SideBar.cs`, `HexModeSwitch.cs`, `HexSplitter.cs`, `HexActivityPill.cs` |
     | D. Tabs, title bar, window | `TabStrip.cs`, `TabPanel.cs`, `TitleBar.cs`, `DesktopWindow.Frame.cs`, `DesktopWindow.Frame.Windows.cs`, `AppleTabsAndTitleBarTests.cs` | `DawnScene.Tabs.cs`, `DawnScene.TabOverview.cs`, `DawnScene.Chrome.cs`, `DawnScene.Split.cs`, `DuskScene.Chrome.cs` |
     | E. Gestures and input | `MacGestures.cs`, `UICompositor.Input.cs`, `Horizon/Input/*` | `DawnScene.Places.cs`, `DawnScene.LookUp.cs`, `DawnScene.SpringLoad.cs` |
     | F. New features | `CodeEditor.cs`, `ListBox.cs`, `ColorPicker.cs` | `DawnScene.QuickLook.cs`, `DawnScene.QuickNote.cs`, `DawnScene.TimeMachine.cs`, `DawnScene.FocusMode.cs`, `HexSpotlightCalc.cs`, `HexAcoustics.cs` |
     | G. Polish | the three polish commits | the three polish commits |

  3. **Check on the Mac** what the survey calls done but unverified, and log it in section 10. Fix nothing; file
     failures against the owning package.
  4. **Splitting the history** into one commit per slice is possible, since nothing is pushed, but it rewrites
     `development` on the PC. It is done only if the owner asks (section 9, question 1). The review does not need it.
* **Owns:** section 10 of this document. No product file.
* **On Windows:** step 2; the Hex build and the whole test run.
* **Needs the Mac:** step 3.
* **Acceptance:**
  1. Build with 0 errors and the unit test counts on both machines are recorded.
  2. Each slice has a reviewer's findings, or "none", recorded.
  3. On the Mac, each of these has pass, fail or "needs a person", with evidence:
     * `--selftest gestures` and the Apple-isms selftest suite (`DawnScene.SelfTest.AppleIsms.cs`), with counts;
     * the menu walk: Services, Window list and Help search present; any "Show Tab Bar" or "Merge All Windows" item
       noted;
     * EDR: on the built-in display the HDR inspector reports headroom above 1.0, and still does after ten window
       resizes;
     * Dock badge with an agent waiting for approval; Dock menu lists recent files;
     * `hex://` link: `open "hex://open?path=/etc/hosts"` (in a bundle) opens the file;
     * Handoff: a log line when the activity becomes current (the cross-device half is not possible here);
     * Keychain: the Link key is in the login keychain (`security find-generic-password`), not in a file.
  4. **Person:** tiling from the green button, Stage Manager, a held key repeating, Spotlight finding a workspace file.

### P1. Foundation (second, changes no behaviour except the haptics setting)

* **Contract:**
  * The additions of section 6.2, with defaults that do nothing, and unit tests of the haptics gate and rate limit
    and of the new notification fields.
  * One `MacPower`: the nested class in `DesktopPower.cs` deleted, `Mac/MacPower.cs` registered once, with
    `thermalState`, its notification, and the `HORIZON_THERMAL` override.
  * The hooks of section 6.3.
  * `MacObjC` additions the others need: a send taking `CAFrameRateRange`, sends returning `NSRange` and `NSRect`,
    `NSUserDefaults` get and set, and a helper that runs an `NSRunLoop` on a named background thread.
  * All new settings, declared with defaults, catalog rows and texts: `haptics` (`off`/`snaps`/`all`, default
    `snaps`), `frame_rate` (`display`/`60`/`30`, default `display`), `notify_task_finished` and
    `notify_agent_finished` (on), `link_pair_biometrics` (on where available), `macos_system_momentum` (on),
    `spelling_system` (on). A read-only settings row shows `PlatformNotifications.Permission` with a button that
    opens the system's Notifications pane.
  * `PlatformHaptics.Policy` follows the `haptics` setting, so that one setting is live at the end of P1.
* **Owns:** `horizon/Horizon/Platform/DisplayTimingInfo.cs` (new), `IPlatformWindow.cs`, `IPlatformHost.cs`,
  `PlatformPower.cs`, `IPlatformHaptics.cs`, `IPlatformNotifications.cs`, `PlatformNotifications.cs`;
  `horizon/Horizon/Input/ClipboardPicture.cs`; `horizon/Horizon/Core/Windowing/WindowManager.Platform.cs`,
  `WindowManager.Timing.cs` (new); `horizon/Horizon.Platform.Desktop/DesktopHost.cs`, `Power/DesktopPower.cs`,
  `Mac/MacPower.cs`, `Mac/MacObjC.cs`, `Mac/MacMain.cs`, `Mac/MacBlocks.cs`, `Mac/MacClassBuilder.cs`,
  `Mac/MacServices.cs` (new); `hex/Hex.Core/Settings/HexSettings.cs`, `HexSettings.Table.cs`;
  `hex/Hex.Core/Editing/ISpellChecker.cs` (new), `WindowsSpelling.cs`;
  `hex/Hex.Shell/Settings/EditorSettingsCatalog.cs`, `SettingsPageTexts.cs`;
  `hex/Hex.Dawn/Assets/hex/localisation/en-gb.hor`; `hex/Hex.Dawn/Shell/DawnScene.MacNative.cs`; tests
  `Horizon.Tests/Platform/PlatformPowerTests.cs`, `PlatformSharedTypesTests.cs` (new).
* **On Windows:** everything but the thermal read: unit tests, the settings selftest, the whole run unchanged.
* **Needs the Mac:** the thermal level; one power observer, not two.
* **Acceptance on the Mac:**
  1. Build and unit tests pass.
  2. `~/Library/Logs/Hex/debug.log` has one line for the power provider at start, with Low Power Mode, battery and
     thermal level.
  3. Low Power Mode toggled once on and once off (**person** in System Settings, or `sudo pmset -a lowpowermode 1`
     if the tester has sudo): exactly one "power changed" line per toggle.
  4. With `haptics` set to `off` through `hex_settings_set`, a debug counter of performed haptics stays at 0 while
     the tester drags a tab through MCP.

### P2. Frame pacing (finish: display link, lag, thermal, occlusion)

* **Contract:** section 4.1, in this order, each step measured against the one before:
  1. The trace and its command. Baseline recorded on unchanged behaviour.
  2. `TimingInfo` on the Mac; the frame cap follows the display; Hex's three start-up configurations pass
     `FramesPerSecond = 0`.
  3. `FramePacer`: levels, divisor rates, the lowering delay, Low Power Mode and thermal caps, occlusion.
  4. The display link on its own thread as the render thread's clock, with the timeout fallback.
  5. `MotionLease`, taken by springs, tweens and eased scrolls.
  6. Present mode logged; image count on a Mac lowered only if the trace shows queued frames.
  7. Idle waits lengthened when nothing is due; thread quality of service if measurement supports it.
  8. `macos-app.md` corrected to what the code does.
  This package also takes any EDR failure P0 finds, since it owns the swapchain and the window chrome.
* **Owns:** `horizon/Horizon/Core/Windowing/FramePacer.cs` (new), `WindowManager.Pacing.cs` (new),
  `MotionLease.cs` (new), `WindowManager.cs`, `WindowManager.Application.cs`, `WindowManager.Latency.cs`,
  `WindowManager.Color.cs`; `horizon/Horizon/Graphics/Vulkan/Swapchain.cs`;
  `horizon/Horizon.Platform.Desktop/Mac/MacDisplayLink.cs`, `Mac/MacDisplayTiming.cs` (new),
  `Mac/MacServices.DisplayTiming.cs` (new), `Mac/MacWindowChrome.cs`, `Window/DesktopWindow.Mac.cs`,
  `Window/DesktopWindow.Waiting.cs`; `horizon/Horizon.UI/Animation/UISpring.cs`,
  `horizon/Horizon/Core/Tweening/TweenContext.cs`, `horizon/Horizon.UI/Components/UIScrollEase.cs`;
  `hex/Hex.Dawn/DawnProgram.cs`, `DawnProgram.Hosted.cs`, `hex/Hex.Dusk/DuskProgram.cs`,
  `hex/Hex.Dawn/Shell/DawnScene.MacPacing.cs` (new); `hex/docs/macos-app.md`; tests
  `Horizon.Tests/Core/ApplicationPacingTests.cs`, `FramePacerTests.cs` (new).
* **Does not touch:** `LoopTiming.cs` and `SimulationLoop.cs`. The Windows plan is likely to want the first, and the
  Mac stops using it for frames.
* **On Windows:** `FramePacer` unit tests (every level, every divisor, the lowering delay, each power state);
  `MotionLease` counting; the existing pacing tests; the trace format. Windows keeps its timer and its 120 until the
  Windows plan supplies `TimingInfo`.
* **Needs the Mac:** the link, the present mode, real intervals, heat, occlusion, energy.
* **Acceptance on the Mac.** Each uses "Record Frame Pacing" through `hex_run_command` and reads the summary line of
  `~/Library/Logs/Hex/frame-pacing.txt`.
  1. **Baseline first**, on the commit before this package: three traces (scrolling a long file with `hex_scroll`
     steps for 10 s; an agent streaming a long reply; idle). Keep the three summaries.
  2. Built-in display, scrolling: target 120; 95th percentile interval at most 9.5 ms; missed refreshes at most 1% of
     frames **and** no more than the baseline.
  3. Streaming: target 30; at least 98% of intervals within 2 ms of 33.3 ms; missed refreshes below the baseline.
  4. Idle for 30 s with the caret blinking: at most 3 frames a second; `top -l 2 -pid <pid> -stats cpu,idlew` shows
     idle wakeups no higher than the baseline.
  5. Low Power Mode on: scrolling target 60. Off: back to 120 within a second.
  6. The window fully covered for 10 s (`open -a TextEdit`, zoomed): at most 1 frame recorded in that time.
  7. A 60 Hz display. There is no external one, so two stand-ins: launched with `HORIZON_DISPLAY_HZ=60`, scrolling
     shows target 60 and no interval under 15 ms; and a **person** sets the built-in display to a fixed 60 Hz in
     System Settings, Displays, Refresh Rate, and the log shows the refresh range changing to 60 without a restart.
  8. Launched with `HORIZON_THERMAL=2`: scrolling target 60. With `3`: 30.
  9. `debug.log` names the present mode and the display's refresh range at start and at each change.
  10. **Person:** scroll a long file for a minute, watch an agent chat streaming, drag a split grip, open the Tab
      Overview. Against the same on the baseline build: no worse anywhere, better while streaming.

### P3. Trackpad: gestures, momentum, haptics (finish)

* **Note, 2026-11-30:** W2 (Windows chrome) added one line to `UICompositor.cs` `LoadRequestedSkin`, `if (LoadRequestedPaletteSkin()) return;`, which hooks the high-contrast palette defined in W2's `UICompositor.Contrast.cs`. Start P3 from a branch that has W2 merged, and keep that line.

* **Contract:**
  1. **Gestures on a real trackpad.** A **person** performs rotate, Force Click, swipe, pinch and smart zoom with
     `HORIZON_SCROLL_TRACE` and a gesture trace on; the tester reads the traces. What does not arrive, or arrives
     wrong, is fixed here. `quickLookWithEvent:` (three-finger tap) is added and raises the same edge as a Force
     Click.
  2. **Momentum.** Test first: `defaults write Hex AppleMomentumScrollSupported -bool YES` (the bundle identifier in
     place of `Hex` for a bundle), relaunch, record the scroll trace during a flick. If `momentumPhase` values
     appear, set the default in code before SDL initialises (behind `macos_system_momentum`) and start Hex's glide
     only when no momentum event follows a lift within 30 ms. If they do not, log that and change nothing.
  3. **Haptics.** `PlatformHaptics.GestureActive` supplied by the input manager. New call sites for dock grips, drop
     targets, designer resize handles and slider detents. The two gesture-less calls removed. A debug counter per
     pattern, readable through MCP.
* **Owns:** `horizon/Horizon.Platform.Desktop/Mac/MacGestures.cs`, `Mac/MacScrollWatch.cs`, `Mac/MacHaptics.cs`,
  `Window/DesktopWindow.Sdl.cs`; `horizon/Horizon/Input/InputEvent.cs`, `Mouse.cs`, `PreciseScroll.cs`,
  `InputManager.Events.cs`; `horizon/Horizon.UI/UICompositor.cs`, `UICompositor.Input.cs`,
  `Horizon.UI/Components/UIOverscroll.cs`, `Controls/TabStrip.cs`, `Controls/Slider.cs`, `Popups/UIDialog.cs`,
  `Display/Notifications.cs`; `hex/Hex.Shell/HexSplitter.cs`, `HexDropOverlay.cs`;
  `hex/Hex.Dawn/Designer/HexDesigner.Pointer.cs`, `hex/Hex.Dawn/Shell/DawnScene.Split.cs`, `DawnScene.Places.cs`,
  `hex/Hex.Dawn/Workspace/DawnScene.SpringLoad.cs`; tests `Hex.Tests/HapticsTests.cs` (new),
  `Horizon.Tests/Platform/MacGesturesTests.cs`.
* **On Windows:** with a fake haptics provider: one pulse per crossing into a snap and none while staying in it;
  nothing under `off`; only Alignment and LevelChange under `snaps`; nothing with no gesture in progress. The glide
  fallback rule with synthetic event streams. Pressure-stage edges.
* **Needs the Mac:** all of steps 1 and 2, and that the trackpad actually taps.
* **Acceptance on the Mac:**
  1. `--selftest gestures` passes.
  2. With `haptics = all`, the tester drags the editor split grip through the centre and back with MCP pointer
     calls: the Alignment counter rises by exactly 2. A tab dragged across two neighbours: by exactly 2. A file
     dragged across three drop zones: the Generic counter by exactly 3.
  3. A dialog opened and a toast shown: no counter changes. With `haptics = off`, step 2 again: no counter changes.
  4. **Person:** rotate turns a picture in the picture view; Force Click on an identifier opens Look Up; three-finger
     tap does the same; a flick keeps a list moving after the lift and the trace shows `momentumPhase` values other
     than 0 (or the log says the system sends none); one tap felt per snap and none outside a gesture.

### P4. Signed bundle, notifications, Touch ID (finish), and the icon

* **Contract:**
  1. **Stable signing without a paid account.** An ad hoc signature changes with every build, so macOS may treat
     each build as a new app for notification and privacy permissions. `make-app.sh` gets a third mode,
     `--identity-local NAME`: sign with a self-signed code-signing certificate from the login keychain, with no
     timestamp, no hardened runtime and no notarization. A script creates that certificate once.
     `docs/macos-signing.md` says how. Whether notification permission then survives a rebuild is the first thing
     checked. No password or keychain secret goes into any script.
  2. **Notifications finished.** `Permission` and `RequestPermission` on a Mac. Notifications for a task or build
     finishing and for an agent finishing or failing, only while Hex is not the active app, grouped per workspace,
     behind the two settings. Time Sensitive needs an entitlement only a paid account gives, so it is sent as
     Active here.
  3. **Touch ID in Link pairing.** When `link_pair_biometrics` is on and `PlatformBiometrics.IsAvailable`, approving
     a pairing that grants more than View asks for Touch ID (with the system's password fallback) before
     `ask.Decide(granted)` at `DawnScene.LinkPairing.cs:58`. The dialog stays open with its buttons disabled until
     the prompt returns (section 3.4). A refused or cancelled prompt leaves the pairing undecided, not declined.
     Nothing in `Hex.Core/Link/` changes.
  4. **App icon.** A layered icon for macOS 26 and later built into `Assets.car`, `Hex.icns` kept for older systems.
* **Owns:** `hex/scripts/macos/make-app.sh`, `Info.plist.in`, `Hex.entitlements`, `make-signing-identity.sh` (new),
  the icon sources under `hex/Assets/`; `hex/docs/macos-signing.md` (new);
  `horizon/Horizon.Platform.Desktop/Mac/MacNotifications.cs`, `Mac/MacBiometrics.cs`;
  `horizon/Horizon/Platform/IPlatformBiometrics.cs`, `PlatformBiometrics.cs`;
  `hex/Hex.Dawn/Link/DawnScene.LinkPairing.cs`, `hex/Hex.Dawn/Shell/DawnScene.MacNotify.cs` (new),
  `DawnScene.MacDock.cs`, `MacDockState.cs`; tests `Hex.Tests/MacNotifyTests.cs` (new),
  `Hex.Tests/LinkPairingBiometricsTests.cs` (new).
* **On Windows:** which events post which notification and when they are held back (fake provider); the pairing
  flow with a fake biometrics provider that succeeds, fails and never answers; the dialog's race from section 3.4 as
  a unit test.
* **Needs the Mac:** signing, the permission prompt, the banner, the Touch ID sheet, the icon build (`actool`).
* **Acceptance on the Mac:**
  1. `make-app.sh --identity-local "Hex Local"` produces a `Hex.app` that passes
     `codesign --verify --deep --strict`. Built twice, `codesign -d -r- Hex.app` prints the same designated
     requirement both times.
  2. First run: the notification prompt appears (**person** allows it). After a rebuild and relaunch,
     `Permission` reads Granted with no new prompt (a debug command prints it).
  3. With TextEdit in front, a task that exits 0 run through `hex_run_task` delivers one notification, listed by a
     debug command that calls `getDeliveredNotificationsWithCompletionHandler:`. With Hex in front, none.
  4. An agent's approval request posts a banner; **person** clicks Approve on it and the agent continues.
  5. Pairing with Steer ticked: the dialog's buttons go disabled and a system sheet appears (**person** uses Touch
     ID: paired; presses Cancel: the dialog is usable again and nothing was decided). With only View ticked: no
     sheet.
  6. `Hex.app/Contents/Resources/Assets.car` exists; a `screencapture -x` of the Dock shows the icon with no grey
     tile (**person**, or the tester reading the image).

### P5. Text input (new)

* **Contract:**
  1. The focused text control publishes a text context: the text around the caret, the selection and marked ranges
     in UTF-16, and a rectangle for any character range.
  2. SDL's view class gets replacements for the stubbed `NSTextInputClient` methods, answering from that context.
     Each replacement checks the class responds to the selector first and leaves SDL's own in place otherwise.
  3. Force Click on prose (comments, strings, Markdown, plain text, the commit box) shows the system dictionary; on
     code it keeps Hex's popover.
* **Owns:** `horizon/Horizon.Platform.Desktop/Mac/MacTextInputClient.cs` (new), `Mac/MacServices.TextInput.cs`
  (new), `Input/SdlTextEditing.cs`, `Input/DesktopInput.cs`; `horizon/Horizon/Platform/IPlatformInput.cs`;
  `horizon/Horizon.UI/Components/UIComponent.cs`, `Controls/CodeEditor.cs`, `Controls/TextBox.cs`;
  `hex/Hex.Dawn/Code/DawnScene.LookUp.cs`; tests `Horizon.Tests/Platform/MacDialogsAndImeTests.cs`,
  `MacTextInputTests.cs` (new).
* **On Windows:** the text context as pure unit tests (ranges, UTF-16 offsets with emoji, rectangles);
  prose-or-code at a position.
* **Needs the Mac:** the AppKit side; input methods need a person.
* **Acceptance on the Mac:**
  1. The selftest that posts composition events: marked text drawn underlined and not inserted; the commit inserts
     once.
  2. A debug command prints what the client answers for `selectedRange` and `firstRectForCharacterRange:` at the
     caret; the rectangle is within 2 points of the caret position `hex_editor` reports.
  3. **Person:** Japanese (convert with Space, the candidate window sits under the clause, Return commits, select
     committed text and reconvert), Pinyin, Korean 2-Set; dictation into the editor and the commit box; Force Click
     on a word in a comment shows the dictionary.

### P6. System services (new)

* **Contract**, in this order:
  1. Picture and file paste: `ClipboardPicture.Reader`, `Writer` and `Files` set on a Mac from `NSPasteboard` (PNG
     directly, TIFF through `NSBitmapImageRep`).
  2. An activity held while any agent is working, any task is running or a terminal has a foreground job, released
     within 5 s of the last one ending.
  3. Automatic window tabbing off.
  4. `MacSpelling` behind `ISpellChecker`, used wherever `WindowsSpelling` is.
  5. Services on the selection. This reads the text context P5 publishes, so it starts after P5's step 1 is merged;
     the other items do not wait.
  6. Space on a file the Quick Look card cannot show opens the system panel. Reveal in Finder through
     `NSWorkspace`, selecting every chosen file. "Start Hex at login" for resident mode.
* **Owns:** `horizon/Horizon.Platform.Desktop/Mac/MacClipboard.cs` (new), `Mac/MacWindowBehaviour.cs` (new),
  `Mac/MacQuickLook.cs` (new), `Mac/MacWorkspace.cs` (new), `Mac/MacServices.Clipboard.cs` (new),
  `Mac/MacServices.WindowBehaviour.cs` (new), `Mac/MacServicesAndShare.cs`, `Mac/MacMenuBar.cs`;
  `horizon/Horizon/Platform/IPlatformMacServices.cs`, `PlatformMacServices.cs`;
  `hex/Hex.Core/Editing/MacSpelling.cs` (new); `hex/Hex.Dawn/Shell/DawnScene.MacSystem.cs` (new),
  `DawnScene.MacSpelling.cs` (new), `DawnResident.cs`; `hex/Hex.Dawn/Agents/DawnScene.AgentsPanel.Images.cs`;
  `hex/Hex.Dawn/Code/DawnScene.Spelling.cs`; `hex/Hex.Dawn/Workspace/DawnScene.QuickLook.cs`,
  `HexExplorer.Files.cs`; tests `Horizon.Tests/Platform/MacNativeBridgesTests.cs`, `Hex.Tests/MacSystemTests.cs`
  (new), `Hex.Tests/HexSpellingTests.cs`.
* **On Windows:** when the activity is held and released (fake clock); the pasteboard type choice as a pure
  function; the spelling interface with `WindowsSpelling` unchanged; which file kinds go to the system panel.
* **Needs the Mac:** every AppKit call.
* **Acceptance on the Mac:**
  1. `screencapture -c -x` puts a screenshot on the clipboard; the tester focuses an agent chat's box and sends
     Cmd+V through `hex_key`; `hex_ui_tree` shows one picture chip.
  2. `osascript -e 'set the clipboard to POSIX file "/etc/hosts"'`, then paste in the explorer: a copy appears in
     the selected folder.
  3. While an agent works, `pmset -g assertions | grep -i hex` shows the activity; 10 s after it finishes, it does
     not.
  4. The menu walk shows no "Show Tab Bar", "Show All Tabs" or "Merge All Windows".
  5. A commit message with "teh" has one spelling mark, and its context menu lists "the".
  6. Reveal on two selected files: `osascript -e 'tell application "Finder" to get selection'` returns both.
  7. **Person:** Space on a PDF opens the system preview; select text, Hex menu, Services, a replacing service
     changes the selection.

### File ownership check

No file is in two "Owns" lists. The shared files are held by one package each, on purpose:

| File | Owner | Others reach it through |
| --- | --- | --- |
| `DesktopHost.cs`, `MacObjC.cs`, `MacMain.cs`, `MacBlocks.cs`, `MacPower.cs` | P1 | hooks in `MacServices.cs`; requests to P1 |
| `DawnScene.MacNative.cs`, the settings files, `en-gb.hor` | P1 | hooks; keys declared up front |
| `MacWindowChrome.cs`, `DesktopWindow.Mac.cs`, `Swapchain.cs` | P2 | P6's window calls go in the new `MacWindowBehaviour.cs` |
| `MacGestures.cs`, `UICompositor.Input.cs`, `Mouse.cs` | P3 | P5 uses `Mouse.ForceClicked` as it is |
| `make-app.sh`, `Info.plist.in` | P4 | requests to P4 |
| `CodeEditor.cs`, `TextBox.cs`, `UIComponent.cs` | P5 | P6 reads the published text context |
| `DawnScene.QuickLook.cs`, `MacServicesAndShare.cs`, `MacMenuBar.cs` | P6 | n/a |

---

## 8. Risks

* **34,000 lines arrived in two commits with no bodies and no Mac check.** Later packages build on them. P0's review
  slices and its Mac checks are what stand between that and five packages finding the same bug separately.
* **Pacing changes are felt at once by everyone.** Each step is behind the trace and a baseline, and
  `HORIZON_PACING=legacy` keeps the old behaviour for comparison.
* **Replacing methods on SDL's view class** (P5) can break with an SDL update; each replacement falls back to SDL's.
* **A self-signed identity is local to one Mac.** It makes notifications testable; it does not make Hex installable
  elsewhere. Releases still need the Developer ID path already in `make-app.sh`.
* **The fork's `run-agent.sh` holds a hard-coded keychain password.** It stays on the Mac and out of every
  repository, bundle and brief.
* **Unverified AppKit facts in this plan**, each with its check: SDL setting `AppleMomentumScrollSupported` (P3
  step 2); MoltenVK's present modes and timing extensions (P2 step 6); ad hoc signing losing notification permission
  on rebuild (P4 check 2); automatic tabbing items appearing (P0 check 3); the icon tile on macOS 27 (P4 check 6);
  `ThreadPriority` to quality-of-service mapping in .NET 11 (P2 step 7); Touch ID working from a bare executable (P4
  check 5).
* **macOS 27 specifics** come from Apple's WWDC 2026 material and beta release notes, not the shipping SDK headers.
  Read the headers on the Mac (Xcode 27) before relying on a 27-only API.

---

## 9. Questions for the owner

Answered 2026-11-30:

* Testers run as T3 agents on the MacBook Pro (user `bogz`), not over SSH.
* There is no external display, no second Mac and no paid developer account. Checks that need them are "not possible
  here"; the stand-ins are written into the packages.
* On battery without Low Power Mode the cap stays at 120 Hz.
* Haptics default to `snaps`.

Still open:

1. Should the two large local commits be split into one commit per slice before anything is pushed? It rewrites
   unpushed history on the PC. The plan does not need it.
2. Is a self-signed local signing identity acceptable for testing notifications?
3. Touch ID on pairing: for every pairing, or only when more than View is granted (this plan)?
4. Who is the person for the hands-on checks (trackpad gestures, Touch ID, input methods, the notification prompt),
   and can they be batched into one sitting after P2 to P4 land?
5. Does the Windows plan take section 6 as written, notably `WaitForVsync` on `IPlatformWindow`?

---

## 10. Results log

### First Mac check, 2026-11-30

The tester was a Sonnet agent on the MacBook Pro: M6, macOS 27.2.1, built-in XDR at 120 Hz, fork hex 8a1b288 and
horizon 7480e55. This run does P0's Mac checks. P0's code review is still to do. The full report is on the Mac at
`/Users/bogz/work/V-RESULTS.md`.

| Check | Result | Package |
| --- | --- | --- |
| Menus: Services, Window list, Help search | Pass. No "Show Tab Bar" or "Merge All Windows". "Move & Resize" appears twice. | P6 |
| `menus` selftest | 120/122. Failed: "menu taller than window scrolls" and "wheel scrolls it" (Horizon `MenuPanel` / `ContextMenu.ShowAt`). | Unowned, small fix |
| Dock badge | Inconclusive. The Dock is set to auto-hide. The status item showed "H ● 1". | Person |
| Dock menu recent files | Fail. The menu has only the window, Options, Open and Force Quit. Files: `DawnScene.MacDock.cs`, `MacDock`. | P6 |
| Notification and Approve | Needs a person. The permission prompt was never answered. | P4 |
| Spotlight | Weak pass. No error, but `MacSpotlightIndex.cs` logs nothing and passes a null completion handler. | P6 |
| Handoff `becomeCurrent` | Fail. The call is made but nothing logs it. A cross-device check isn't possible here. | P6 |
| EDR | Partial. "on" holds 2.5× through 10 resizes, but that is the forced cap. "auto" reports SDR 1.0× while NSScreen reports a potential of 5.0. | P2 |
| `gestures` selftest | 7/8. Failed: "tiny pinch leaves usual size" (`SelfTest.Gestures.cs:57`). | P3 |
| Apple-isms selftest | 28/28. It sets headroom by hand, so it never tests the real display. | P2 |
| Pacing baseline (Debug build) | Idle for 30 s: 1.0% CPU and about 130 wakeups a second. Scrolling for 10 s: 103% CPU, including MCP handling. No "Record Frame Pacing" command exists yet. | P2 |

Ratings out of 10:

| Feature | Rating |
| --- | --- |
| Menus | 8 |
| Status item | 8 |
| Apple-isms UI | 8 |
| HDR inspector | 7 |
| HDR detection | 4 |
| Gestures | 6 |
| Notifications | 4 |
| Dock badge | 5 |
| Dock menu | 2 |
| Spotlight | 4 |
| Handoff | 3 |
| Frame pacing | 4 |

### P2 on Windows, 2026-11-30 (this PC: DISPLAY1 60 Hz HDR, DISPLAY2 165 Hz SDR)

Branch `native/p2-pacing`: horizon `a4f0c3a`, hex `b1e17e3`. It merges W1 and the gesture and full-screen menu fix.

| Check | Before | After |
| --- | --- | --- |
| DISPLAY1, scrolling target | 120 Hz | 60 Hz, p95 17.77 ms |
| DISPLAY2, scrolling target | 120 Hz | 165 Hz, p95 6.52 ms |
| Idle, matched runs | 7.50 fps | 2.50 fps |
| Context switches per second at idle | 395.6 | 326.6 |
| 30-turn fake Agentic chat | 599 frames, all Animating, at 60 Hz | 299 frames at 30 Hz, p95 33.65 ms, 0 missed |
| Minimised for 10 s | not measured | 0 frames |

Before the change, four callers kept asking for Animating: UpdateTree 2480 times, ScrollPanel 1201, EaseSystems 1200 and TweenContext 864. After it, none of them do.

The activity pill now sits in a fixed 196-unit slot on the left of the title bar, and its spinner turns by elapsed time.

Tests: Horizon.Tests 2939 passed, including all 28 FramePacer tests. Hex.Tests 3533 passed. The `settings ux` selftest passed 376/376, `titlebar-targets` 29/29 and `gestures` 40/40.

Two earlier Mac rounds against the legacy build:

| Mac round | Rating | Passed | Still open |
| --- | --- | --- | --- |
| 1 | 6/10 | | Streaming, idle, covered window, forced 60 Hz, EDR status text |
| 2 | 7/10 | Covered window, forced 60 Hz (exactly 15.0 ms) | Streaming, idle (3.5 fps), EDR status text |

Third Mac round on horizon `a4f0c3a`, hex `3eeef9f`, rated 8/10. Full report: `/Users/bogz/work/P2-RETEST2.md`.

| Case | Legacy | P2 | Result |
| --- | --- | --- | --- |
| Streaming | 120 Hz | Target 30, 99.3% of frames within 2 ms, 1 missed of 292 | Pass |
| Idle | 7.7 fps, IDLEW +419 | 2.9 fps, IDLEW +285 | Pass |
| Forced 60 | | Minimum frame interval 15.200 ms | Pass |
| Scrolling | | p95 8.39 ms | Pass |
| Covered | | 0 frames | Pass |
| Full-screen menu | | Strip shows in full screen and hides out of it; selftest 3/3 | Pass |
| EDR log | | 10 of 10 resizes logged | Pass |
| EDR status and toggle messages | | Disagree with the log; the first toggle has no effect | Fail |
| Selftest `gestures ux` | | 39/40: "mode switch sits immediately beside the window controls" | Fail |
| Ctrl+Cmd+F | | Also opens Find | Bug |

Fourth Mac round, run on horizon `1ea5f00` and hex `ab38e0e`. Full report: `/Users/bogz/work/P2-RETEST3.md`.

| Check | Result |
| --- | --- |
| Selftests | 41/41. The mode-switch check passes. |
| Activity pill | Gone from the title bar. |
| EDR | Status bar, chip, tooltip and toggle message agree with the `[EDR]` line at every step: on gives 2.50×, off gives SDR 1.00×, auto gives 2.50×. The first toggle works. All 10 resizes logged and stayed consistent. |
| Real Ctrl+Cmd+F | Toggles full screen without opening Find. |
| Scrolling | p95 8.44 ms at 120 Hz. |

Not resolved yet:
* A Control modifier stuck once, after a run of synthetic chords.
* Cmd+F injected through System Events was unreliable.
* Neither has been shown to be a Hex bug.

P2 is accepted on the Mac, except for Low Power Mode, which needs a person.

The owner then asked for the activity pill to be removed.

### P3 to P6 on the Mac, 2026-11-30 (Sonnet testers, MacBook Pro)

All rows below are automated runs. The checks that need a person come after the table.

| Package | Heads (horizon / hex) | Result |
| --- | --- | --- |
| P3, trackpad | f7785cb / 2bb4f6c | Selftests 77/77; gestures 21/21. Haptic counters are exact for the split, tabs, designer alignment and slider; dialogs and toasts are quiet. A follow-up is open: clicking the activity bar gives an Alignment tap, and Escape does not close Settings. Momentum was confirmed earlier with a person: phases 1/4/8, and an interrupted flick showed 32/1. |
| P4, bundle and notifications | 71d6611 / 4c6fa1b, merged with P6 | Two signed builds give the same designated requirement. Notification permission survives a rebuild. A task notification arrives only when Hex is in the background. Approve works. The Dock menu lists recent items. Cmd+Q works. |
| P5, text input | 7d2b9b8 / 5477a46 | mac-text 10/10. The native caret rectangle is 0 points from the editor's, also after moving the window, in Release too. |
| P6, system services | e2f77ec / a20e445 | Activity holds work for Dawn, hosted and standalone Dusk, and tasks with and without shell integration. Quick Look shows a PDF (checked by OCR) and Escape closes it. Resident reopen takes 0.21 s. |

Still needs a person:
* P3: real rotate and swipe, panning the designer, dragging from Finder, Force Click, and how the edge stretch feels.
* P4: Touch ID success, and clicking the Dock icon to reopen.
* P5: typing Japanese, Pinyin and Korean, dictation, and Force Click on prose.
* P6: Selection Services. This account has no plain-text service.
* All packages: logging out and back in.

Not yet explained: once, in hosted Dusk, a typed Return arrived before the last characters typed through MCP. This may be an ordering problem in MCP input.

Other open bugs:
* The `menus` selftest fails 2 checks on the Mac.
* An emoji renders as "??" on the Mac.
Both are being fixed on native/fix-menus-emoji. A follow-up round of P2 removes it and fixes the EDR text, the `ux` failure and the shortcut.

These need a person:
- the rotate gesture and Force Click
- Japanese, Pinyin and Korean input
- dictation
- Stage Manager and green-button tiling
- key repeat
- allowing notifications
- how the Dock badge looks
- a Spotlight search
- how the haptics feel

---

## Sources

* Apple, WWDC 2026 session 289 (AppKit): https://developer.apple.com/videos/play/wwdc2026/289/
* Apple, macOS 27 release notes: https://developer.apple.com/documentation/macos-release-notes/macos-27-release-notes.md
* Apple, WWDC 2026 macOS guide: https://developer.apple.com/wwdc26/guides/macos/
* Apple developer forums, CAMetalLayer latency and `maximumDrawableCount`: https://developer.apple.com/forums/thread/711033
* MoltenVK configuration parameters: https://skia.googlesource.com/external/github.com/KhronosGroup/MoltenVK/+show/28d512cb5113cc75caf1102b3202c70d7c2bb50d/Docs/MoltenVK_Configuration_Parameters.md
