# Appearance settings revamp: plan

30 November 2026. Planning only. No product code was changed for this document.

Read at `native/integration`: hex `b9cb397c`, horizon `87c4769`. That branch holds P1 to P6, W0 to W6 and the opt-in
Acrylic look. `native/acrylic-speed` (hex `fbc243e3`, horizon `791a2b8`) is not merged; only its measurements are used
(`scratch/acr/results.md`). Everything in section 1 comes from reading the code. No scratch Hex was started: the
integration worktree was re-pointed and rebuilt while this was written, and running its executable would have locked
its build outputs. The first tester task in section 6 captures the "before" screenshots instead.

Contents: 1 inventory, 2 the new model, 3 the page, 4 migration, 5 performance and power, 6 work packages,
7 questions for the owner.

---

## 1. Inventory: what exists today

All keys are in the `editor` section of `settings/settings.hor` unless a row says otherwise. Only values that differ
from the default are written. Defaults are the same on every OS except where noted. "Dawn" is the editor, "Dusk" the
terminal.

### 1.1 Where appearance settings show today

Nine sections under **Appearance**, and four more places outside it:

| Section | Rows |
| --- | --- |
| Appearance · Looks | A panel of cards (`HexLookPicker`): 9 built-in looks, the user's saved looks, Custom, Save, Update, Delete |
| Appearance · Theme | `editor_skin` ("Dawn theme", with Preview themes), the terminal's `theme` |
| Appearance · Interface | `ui_animation`, `scroll_speed`, `middle_scroll_speed`, `macos_system_momentum`, `haptics`, `macos_native_menu`, `theme_follow_system`, `taskbar_progress`, `interface_size`, `panels` (reset button) |
| Appearance · Glass | `effect_glass`, `glass_blur`, `glass_clarity`, `glass_bend`, and the `GlassPreview` panel |
| Appearance · Effects | `effects`, `effect_sparks`, `effect_caret_glow`, `effect_spotlight`, `effect_ripples`, `effect_trail` |
| Appearance · Backdrop | `backdrop`, `backdrop_terminal`, `backdrop_image`, Arrange button, `backdrop_opacity`, `backdrop_wrap`, `backdrop_wrap_margin`, `wrap_flow` |
| Appearance · Backdrop code | `backdrop_scale`, `backdrop_across`, `backdrop_up`, `backdrop_stretch` |
| Appearance · Backdrop terminals | `terminal_backdrop_scale`, `_across`, `_up`, `_stretch` |
| Appearance · Rendering | `render_scale`, `render_scale_percent`, `render_composition`, `render_upscaler`, `render_sharpness`, `text_smoothing`, `hdr_mode`, `hdr_headroom_cap`, `hdr_battery_sdr`, `render_scale_now` (read only) |
| Performance · Latency | `low_latency`, `frame_rate`, a battery note |
| Editor · Caret | `effect_motion` ("Smooth caret"), `caret_glide`, `cursor_style` |
| Editor · Text / Code / Designer | `code_font`, `code_zoom`, `minimap`; `csharp_colors`; `layout_skin` |
| Terminal | `animations`, `cursor_glide`, `font`, `text_scale` |

That is about 48 rows and 2 panels for appearance alone. Also outside the settings window: the View, Look menu; the
palette commands "Toggle HDR / EDR Mode" and "Toggle SDR / HDR Split Preview"; and environment variables that are the
only way to reach some states (`HORIZON_WIN_BACKDROP=mica|acrylic|mica_alt|off`, `HORIZON_HDR`, `HORIZON_THERMAL`).

### 1.2 Settings, one by one

| Key | Default | What it does at runtime |
| --- | --- | --- |
| `editor_skin`, `editor_theme` | `flat`, `solstice` | The skin and theme Dawn is drawn in. One dropdown lists every skin in every theme. Picking one turns `theme_follow_system` off. |
| terminal `theme` (terminal section) | `solstice_dusk` | Dusk's colours. Follows the system only for the Acrylic themes. |
| `theme_follow_system` | **on** for new installs on macOS and Windows 11 (build 22000+); **off** elsewhere and for installs that existed before the key (pinned once; marker file `settings.hor.appearance`) | Shows the other half of a flat-skin theme pair in the system's mode (`HexAppearance.ThemeFor`); takes the system accent for themes with `accent_color: "system"` (only the two Acrylic themes). |
| `look`, `looks` | `Solstice`, none | The last look picked and the user's saved looks. A look is a bag of other settings' values; the current look is found by matching values. |
| `effect_glass` | off | Hex's own glass: blur and refraction of Hex's own content behind popups, side panels and the editor island, over a field of glow. |
| `glass_blur`, `glass_clarity`, `glass_bend` | 10 px, 0.82, 16 px | The glass's three sliders. Only mean something while glass is drawn. |
| `effects` | `none` | `none`, `subtle` (lights, save sparks), `all` (also typing sparks). |
| `effect_sparks`, `effect_caret_glow`, `effect_spotlight`, `effect_ripples`, `effect_trail` | off | Which lights and sparks are on. Dead while `effects` is `none`. |
| `effect_motion` | off | Named "motion", but only says whether the caret glides. |
| `caret_glide` | 0 s | How long the caret glides. Needs `effect_motion` on and `ui_animation` above 0. |
| `ui_animation` | 1× | Interface animation speed. 0 turns all motion off. |
| terminal `animations`, `cursor_glide` | on, 0.036 s | Dusk's own motion switch and cursor glide. |
| `hdr_mode` | `auto` | `auto` uses EDR headroom on an HDR display; `on` also runs simulated headroom and inspection tooling on SDR displays; `off` clamps to SDR. |
| `hdr_headroom_cap` | 2.5× | Cap on highlight brightness above SDR white. |
| `hdr_battery_sdr` | on | Drops to SDR on battery or Low Power Mode. |
| `frame_rate` | `display` | Caps frames at the display's rate, 60 or 30. |
| `low_latency` | off | Shows the newest tick; draws up to 480 times a second during input. |
| `haptics` | `snaps` | `off`, `snaps`, `all`. Force Touch trackpads on a Mac only. |
| `macos_native_menu` | on | Mac: menus in the system menu bar. No effect elsewhere. |
| `macos_system_momentum` | on | Mac: system scroll momentum. Needs a restart. No effect elsewhere. |
| `taskbar_progress` | on | Windows: task progress on the taskbar button. No effect elsewhere. |
| `interface_size` | 100% | UI scale, 75% to 200%. |
| `scroll_speed`, `middle_scroll_speed` | 1× | Wheel and middle-button scroll distance. |
| `text_smoothing` | `auto` | Subpixel or grey text edges. |
| `render_scale` and four more | `auto` | Engine render scaling. The help text itself says it saves little in Hex. |
| `backdrop` and 15 more | off | A picture behind the code and the terminals. |
| `code_font`, `code_zoom`, `minimap`, `csharp_colors` | `hack`, 1×, on, `resharper` | Editor visuals. They sit under Editor, not Appearance. |

### 1.3 Looks and themes

Built-in looks (`HexLooks.BuiltIn`) and what each really sets:

| Look | Sets |
| --- | --- |
| Solstice (default) | Theme `solstice` + terminal `solstice_dusk` + C# colours + everything in Flat |
| Solstice Day | Theme `solstice_day` + terminal `solstice_day_dusk` + C# colours + Flat |
| Graphite | Theme `graphite` in both modes + Flat, but caret glide switch on |
| Acrylic Dark, Acrylic Light | Theme `acrylic` / `acrylic_light` in both modes + Flat, caret glide switch on, `ui_animation` 0.75. **The theme name is also what requests the Windows material.** |
| Fluid Glass | Glass on with the Clear values, caret glide on, `effect_caret_glow` on. Leaves the theme alone. |
| Frosted Glass | Glass on with blur 40, clarity 0.38, bend 0. Leaves the theme alone. |
| Flat | Glass off, effects off, caret glide off. Leaves the theme alone. |
| Visual Studio | Theme, code font, C# colours **and the Visual Studio key bindings** |

Themes: the flat skin has `solstice`, `solstice_day`, `graphite`, `acrylic`, `acrylic_light` (Hex's) and `dark`,
`light`, `horizon`, `midnight`, `slate`, `sunset`, `visual_studio` (the engine's), plus accent variants Hex applies by
itself per mode (`solstice_dusk`, `solstice_noon`, `solstice_day_dusk`, `solstice_day_noon`). The engine's game skins
(`retro_windows`, `scifi`, `kenney` and others) are in the same dropdown.

### 1.4 What decides what is drawn (the hidden rules)

| Rule | Where | Effect |
| --- | --- | --- |
| Glass is drawn only if `effect_glass` and not OS Reduce Transparency and not Windows contrast theme and no Windows backdrop active and **the theme is not Acrylic** | `DawnScene.Effects.cs` (`Glassy`) | Four silent overrides |
| Dusk's glass: `effect_glass` and not Acrylic and no backdrop | `DuskScene.Materials.cs` | Dusk ignores Reduce Transparency and contrast |
| The Windows backdrop is requested when the theme is `acrylic` or `acrylic_light` on the flat skin | `DawnScene.WindowsBackdrop.cs`, `WindowsBackdrop.SetAcrylicLook` | Always Acrylic. Mica exists in the engine but only through `HORIZON_WIN_BACKDROP` |
| The backdrop falls back to solid for: unsupported system (before build 22621), contrast theme, transparency off, Energy Saver, window not focused, surface unsupported, frame unavailable | `WindowsBackdrop.ResolvePolicy` | The reason is logged once; the user is told nothing |
| The backdrop needs an SDR BGRA8 sRGB swapchain with premultiplied alpha | `Swapchain.cs:262` | With an HDR surface the backdrop is "surface unsupported": solid |
| Popups under Acrylic get in-app acrylic blur unless Low Power Mode or thermal Serious | `HexFrame.AcrylicPopup` | |
| Low Power Mode or thermal Serious: the glow field goes solid. On battery with glass: glow at half strength. The glass itself keeps blurring. | `DawnScene.Materials.cs:88` | Dusk checks Low Power only, not thermal |
| OS Reduce Motion turns all drawing motion off | `DawnScene.Appearance.cs` | Only Dawn sets it; a standalone Dusk never does |
| Windows contrast theme replaces the whole palette with system colours | `DawnScene.Appearance.cs`, `HexAppearance.ContrastColors` | The picked theme is kept but not drawn; nothing says so |
| Text smoothing is forced to grey while a backdrop is active | `DawnScene.RenderScale.cs:49` | Overrides `text_smoothing` silently |
| HDR drops to SDR when `hdr_battery_sdr` and on battery or Low Power | `DawnScene.Hdr.cs` | The engine's `UIHdr.EffectiveHeadroom` also forces 1.0× on battery regardless of the setting |
| Frame ceiling: Low Power or thermal Serious 60 Hz; thermal Critical 30 Hz; streaming 30/20/15/10 Hz | `FramePacer.TargetRate` | Independent of `frame_rate`; nothing shows it |

### 1.5 Findings

**Redundancy and overlap**

- R1. **Looks duplicate themes.** Solstice, Solstice Day, Graphite and the two Acrylic looks are a theme pick plus the
  defaults. Flat is the default minus the theme. Six of nine built-in looks are single-axis choices dressed as profiles.
- R2. **Light and dark are stored three ways**: in the theme's name (`solstice` / `solstice_day`), in the look's name
  (Acrylic Dark / Acrylic Light), and in `theme_follow_system`.
- R3. **Two theme rows** (Dawn's and the terminal's) plus looks that set both.
- R4. **Five switches for caret glide**: `effect_motion`, `caret_glide` (0 is off), `ui_animation` (0 is off), and for
  Dusk `animations` and `cursor_glide`.
- R5. **Two ways to turn motion off**: `ui_animation = 0` and the OS's Reduce Motion.
- R6. **Effects have a level and switches.** `effects` (none, subtle, all) sits over five flags, and "all" differs
  from "subtle" only by typing sparks.
- R7. **Power is tested three different ways**: Low Power Mode alone (glow, acrylic popups, pacing), battery or Low
  Power (HDR, glow dimming), and a separate one-second poll of Energy Saver inside `WindowsBackdrop`. Thermal Serious
  is checked in Dawn but not in Dusk.
- R8. **Power policy is both automatic and a user toggle.** `hdr_battery_sdr` is a toggle; glass, Acrylic and the
  frame ceiling follow power automatically with no toggle.
- R9. **"Backdrop" means two things**: the picture behind the code (16 settings in three sections) and the Windows
  window material.
- R10. **Frame rate has two homes**: `frame_rate` under Performance and the automatic ceiling that nothing shows.

**Conflicts**

- C1. **Material is tied to a colour theme.** Acrylic can only be had with the Acrylic palette, and Solstice colours
  cannot have it.
- C2. **Acrylic theme silently disables glass everywhere**, including on a Mac, Linux or Windows 10 where there is no
  backdrop. `effect_glass` on plus the Acrylic theme gives neither glass nor Acrylic.
- C3. **Follow-system and the Acrylic looks.** Applying an Acrylic look does not turn follow off. With follow on and a
  dark system, picking "Acrylic Light" draws Acrylic Dark while the card for Acrylic Light is ringed.
- C4. **`theme_follow_system` switches itself off** when any theme or any other look is picked. The toggle sits in
  Interface, the theme in Theme, the looks in Looks.
- C5. **Graphite follows the system into Solstice Day.** With follow on and a light system, Graphite is drawn as
  another family.
- C6. **HDR and Acrylic cannot share a surface.** The HDR surface wins and the backdrop quietly becomes solid. On this
  PC's HDR output Acrylic also cost more in the compositor (section 5).
- C7. **Contrast themes on Windows** override theme, glass and backdrop at once with no notice. On a Mac, Increase
  Contrast only strengthens outlines.
- C8. **Dawn and Dusk disagree** on Reduce Transparency, contrast, thermal and Reduce Motion (1.4).
- C9. **A look can rebind keys.** Visual Studio changes key bindings, font and C# colours from a page about looks.
- C10. `low_latency` (up to 480 draws a second) and `frame_rate = 30` can both be on; nothing says which wins.

**Dead or no-op settings**

- D1. The five `effect_*` flags while `effects` is `none`. Fluid Glass and Frosted Glass set `effect_caret_glow` on
  with `effects` none: a dead value.
- D2. `glass_*` under Acrylic, Reduce Transparency or a contrast theme, with no explanation.
- D3. `macos_native_menu`, `macos_system_momentum`, `haptics` on Windows and Linux; `taskbar_progress` on Mac and
  Linux. All four are shown on every OS ("Nothing changes on other systems").
- D4. `theme_follow_system` on non-flat skins, on Windows 10 and Linux, and for the terminal theme (except Acrylic).
- D5. `hdr_headroom_cap` and `hdr_battery_sdr` on an SDR display or with HDR off. `hdr_battery_sdr = off` is partly
  dead (the engine clamps UI highlights on battery anyway). `hdr_mode = on` is developer tooling in a user setting.
- D6. `render_sharpness` with bilinear or nearest; `render_scale_percent` unless manual; `text_smoothing = subpixel`
  under an active backdrop.
- D7. Mica and Mica Alt: implemented in the engine, no setting.
- D8. No "reduce transparency" setting exists in Hex. Good: the OS's is the only one. Keep it so.

**Smaller defects found on the way**

- The three HDR rows have their text hard-coded in English in `EditorSettingsCatalog.cs`, not in `en-gb.hor`.
- Slider ranges disagree with the stored ranges: `glass_blur` 0 to 48 in the page, 0 to 64 in the table;
  `backdrop_opacity` 0.05 against 0.0; `backdrop_wrap_margin` 60 against 80.
- `SettingsPage.HiddenOf` and `DisabledReasonOf` exist and are used for Git and Local AI only. Nothing in Appearance
  uses them.

---

## 2. The new model

Five concepts. Each has one home and one primary setting. Nothing in one concept changes another.

| Concept | Question it answers | Primary setting | Values |
| --- | --- | --- | --- |
| **Theme** | Which colours? | `theme` + `theme_mode` | a theme family; `system`, `light`, `dark` |
| **Material** | What are surfaces made of? | `material` | `solid`, `glass`, `mica`, `acrylic` |
| **Motion and effects** | Does it move, does it sparkle? | `motion`; `decorative_effects` | `system`, `reduced`; on, off |
| **Display** | What does the screen get? | `hdr`; `frame_rate` | `auto`, `off`; `display`, `60`, `30` |
| **Feel** | How does it answer the hand? | `haptics`; `scroll_speed` | `off`, `snaps`, `all`; 0.25× to 5× |

**Presets** replace looks. A preset is a saved snapshot of the five concepts, applied in one click. It holds no state
of its own and is never a sixth concept.

### 2.1 Theme

- A **theme family** has a dark variant, a light variant, or both: Solstice (`solstice` / `solstice_day`), Fluent
  (`acrylic` / `acrylic_light`, see question 1), Classic (`dark` / `light`), and single-mode families Graphite,
  Horizon, Midnight, Slate, Sunset, Visual Studio. Game skins are single-mode families under "More".
- `theme_mode` is `system`, `light` or `dark`. It replaces `theme_follow_system` and the Day/Dark halves of names.
- A family with one variant shows it in every mode. It never hops to another family (fixes C5).
- Picking a theme never changes `theme_mode`, and picking a mode never changes the family (fixes C3, C4).
- The terminal follows the editor: terminal `theme` gets the value `match` (the new default), which resolves to the
  family's own Dusk variant where it has one. An explicit terminal theme is still possible (one advanced row).
- Per-mode accents (Dawn orange, Dusk violet, Noon teal) stay automatic, as today.
- `accent_color: "system"` stays a property of a theme, not a setting.
- C# colours and the code font stay under Editor. They are not Theme.

### 2.2 Material

One choice, so two materials can never stack or fight:

| Value | What it is | Where |
| --- | --- | --- |
| `solid` | Opaque panels. The default. | Everywhere |
| `glass` | Hex's own glass: panels and popups blur and bend what is behind them inside the window, over a soft glow. Style: Fluid, Frosted or Custom (the three sliders). | Everywhere |
| `mica` | Windows' quiet material: a soft tint of the desktop wallpaper behind the window. Popups are solid. | Windows 11 22H2 (build 22621) and later |
| `acrylic` | Windows' frosted material: a live blur of what is behind the window. Popups get in-app acrylic blur. | Windows 11 22H2 and later |

- Material is independent of Theme: any flat-skin theme with any material (fixes C1, C2). Tint strengths come from the
  theme's own surface colours and its dark or light flag, not from the theme's name.
- There is no vibrancy on a Mac today. Glass is the Mac's translucent option (question 9).
- There is no "reduce transparency" setting. Choosing Solid is the in-app way; the OS setting is honoured (2.6).
- Glass style is not a new key. It is read off the three sliders, as looks are matched today: Fluid is
  (10, 0.82, 16), Frosted is (40, 0.38, 0), anything else shows Custom.

### 2.3 Motion and effects

- `motion`: `system` (default; full motion unless the OS asks for Reduce Motion) or `reduced`.
- `ui_animation` stays as the speed, 0.25× to 3×. Zero is no longer how motion is turned off.
- `caret_glide` in seconds, 0 for off, is the only caret-glide setting. It stays in Editor · Caret. `effect_motion`
  goes.
- Reduced motion means: no transitions, no caret or cursor glide, no wrap glide, no terminal pane motion, still
  spinners. Dusk's `animations` switch stays in Terminal and can only turn more off.
- `decorative_effects`: one master switch, off by default. Under it, independent switches that grey out while it is
  off: caret glow, pointer spotlight, click ripples, pointer trail, sparks on save, sparks while typing. `effects`
  (none, subtle, all) goes.

### 2.4 Display

- `hdr`: `auto` or `off`. The old `on` (simulated headroom on SDR) becomes the developer command "Simulate HDR
  headroom", kept as the hidden key `hdr_simulate`.
- `hdr_headroom_cap` stays, as an advanced row named "HDR highlight brightness".
- `frame_rate` moves here from Performance, unchanged.
- `text_smoothing` and `interface_size` live in a small "Text and size" section beside it.
- Render scaling moves to Performance · Rendering. It is a GPU trade, not a look.

### 2.5 Feel

`haptics`, `scroll_speed`, `middle_scroll_speed` and `macos_system_momentum` in one section, "Scrolling and haptics".
Keys unchanged.

### 2.6 How they compose: precedence

One pure function, `HexAppearanceState.Resolve(settings, environment)`, in `Hex.Shell`, used by Dawn and Dusk alike
(fixes C8, R7). It returns what is drawn and, for each concept, the reason when that differs from what was chosen.
Highest rule first:

| # | Condition | Theme | Material | Motion, effects | HDR | Frame ceiling |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | Not possible on this system (old Windows, no HDR display, non-flat skin) | single mode | `solid` | | off | |
| 2 | OS contrast theme (Windows) | system colours | `solid` | effects off | | |
| 3 | OS Reduce Transparency (Mac), Transparency effects off (Windows) | | `solid` | | | |
| 4 | OS Reduce Motion | | | `reduced` | | |
| 5 | Thermal Critical | | `solid` | effects off | off | 30 |
| 6 | Low Power Mode, Energy Saver, thermal Serious | | `solid` (question 4 for glass) | effects off | off | 60 |
| 7 | HDR surface in use and material is `mica` or `acrylic` | | kept | | off (question 5) | |
| 8 | Window not focused, material `acrylic` | | solid tint (Windows convention) | | | |
| 9 | On battery and `reduce_on_battery` (default on) | | kept; glow at half | | off | |
| 10 | The user's settings | as set | as set | as set | as set | as set |

Notes:

- Rules 1 to 6 are never overridable from Hex. They are the system's or the person's own accessibility choices.
- `reduce_on_battery` (Performance · Power) replaces `hdr_battery_sdr` and is the only power toggle (fixes R8). It
  covers rule 9 only.
- `low_latency` never raises the ceiling above `frame_rate` or above rules 5 and 6 (fixes C10).
- Text smoothing under an active `mica` or `acrylic` stays grey, and the row says so.

### 2.7 What the user sees when a choice is overridden

The chosen value stays selected and is never rewritten. Under the control one **status line** says what is drawn and
why, with a link where there is somewhere to go:

| Situation | Status line |
| --- | --- |
| Rule 6, Acrylic | "Acrylic paused: Energy Saver is on. Hex is drawn solid until it is off." |
| Rule 6, Mac, Glass | "Glass paused: Low Power Mode is on." |
| Rule 5 | "Glass paused: this Mac is running hot." |
| Rule 3 | "Drawn solid: Reduce Transparency is on in System Settings, Accessibility, Display." / "Drawn solid: Transparency effects are off in Windows Settings, Personalisation, Colours." |
| Rule 2 | "A Windows contrast theme is on. Hex uses its colours and solid surfaces. Your theme is kept for when it is off." |
| Rule 1, Windows 10 | "Mica and Acrylic need Windows 11 22H2 or later." |
| Rule 7 | "HDR paused: Mica and Acrylic need a standard-range surface." |
| Rule 4 | "Reduced: Reduce Motion is on in System Settings." |
| Rule 9 | "HDR paused on battery. Change this in Performance, Power." |
| Rule 6, frame rate | "Limited to 60 while Low Power Mode is on." |
| Single-mode theme | "Graphite has no light variant." |

The same text is available without the window: a read-only row `appearance_now` (like `render_scale_now`) that
`hex_settings_get` returns, for example
`theme=solstice mode=dark(system) material=solid(chosen acrylic; energy_saver) motion=full effects=off hdr=off(sdr_display) frame_ceiling=60(energy_saver)`.
No toast is shown when an override starts or ends.

---

## 3. The new Appearance page

Hex's conventions apply: parts on the left, sections as "Part · Section", one row per setting with a title, one plain
sentence and a control, choice rows with a line under the picked choice, panels attached to a section
(`SetSettingsPanel`), children greyed under their switch (`DependsOn`), "Modified" markers, per-row reset, user and
workspace scope, search by title, help and keywords. Titles are sentence case. No estimates of battery or GPU numbers
in the page (ux-revamp-plan.md), only "uses more GPU".

Engine additions the page needs (work package B): a status line under a row (`StatusOf(key)`), an "Advanced"
disclosure per section (`UISetting.Advanced`), and a choice drawn as picture cards (`UIFormKind.Cards`). If the
disclosure is not built, advanced rows go to one last section, "Appearance · Advanced".

### 3.1 Sections

| # | Section | Rows (default view) | Advanced |
| --- | --- | --- | --- |
| 1 | Appearance · Presets | Preset strip (panel) | |
| 2 | Appearance · Theme | `theme` (cards), `theme_mode` (System / Light / Dark) | Terminal theme (`match` or a pick) |
| 3 | Appearance · Material | `material` (cards with live preview) | Glass style; `glass_blur`, `glass_clarity`, `glass_bend` (only while material is Glass) |
| 4 | Appearance · Motion and effects | `motion`, `decorative_effects` and its six switches | `ui_animation` |
| 5 | Appearance · Display | `hdr`, `frame_rate` | `hdr_headroom_cap` |
| 6 | Appearance · Text and size | `interface_size`, `text_smoothing`; links to Code font and Code zoom | |
| 7 | Appearance · Scrolling and haptics | `scroll_speed`, `haptics` | `middle_scroll_speed`, `macos_system_momentum` |
| 8 | Appearance · Window | `macos_native_menu`, Put panels back | |
| 9 | Appearance · Background picture | `backdrop`, `backdrop_terminal`, `backdrop_image`, Arrange, `backdrop_opacity` | The 8 position sliders, wrap rows |

Moved out: render scaling to **Performance · Rendering**; `reduce_on_battery` to **Performance · Power** with the
battery note; `taskbar_progress` to **Editor · Run and debug** beside `notify_task_finished`. `frame_rate` moves in.
Default view: about 22 rows, down from 48.

### 3.2 Mockups

The page on Windows 11, plugged in, dark system:

```
 Settings                                              [ Search settings            ]  { } ⌨  x
 -----------------------------------------------------------------------------------------------
  Editor          Appearance · Presets
  Terminal          [ Solstice ]  [ Fluid Glass ]  [ Frosted Glass ]  [ Windows Acrylic ]
  Appearance   >    [ Visual Studio ]  [ My dark setup ]            Save current as preset...
   Presets          Solstice is Hex as it comes. A preset sets the choices below in one go.
   Theme
   Material       Appearance · Theme
   Motion           Theme
   Display          The colours of Hex, in the editor and the terminal.
   Text and size    +-----------+ +-----------+ +-----------+ +-----------+ +---------+
   Scrolling        | Solstice *| | Graphite  | | Fluent    | | Classic   | | More... |
   Window           +-----------+ +-----------+ +-----------+ +-----------+ +---------+
   Picture          Mode                                   ( System )  Light   Dark
  Performance       Follows Windows: dark now.
  AI
  Link            Appearance · Material
  Extensions        Material
                    What panels and the window are made of.
                    +-----------+ +-----------+ +-----------+ +-----------+
                    | Solid   * | | Glass     | | Mica      | | Acrylic   |
                    | (preview) | | (preview) | | (preview) | | (preview) |
                    +-----------+ +-----------+ +-----------+ +-----------+
                    Opaque panels. Fastest, and the easiest to read.
                    > Advanced

                  Appearance · Motion and effects
                    Motion                                 ( System )  Reduced
                    Animations run unless Windows asks for less.
                    Decorative effects                                      [ off ]
                    Lights and sparks for fun. They draw only while something happens.
                      Caret glow [ ]  Pointer spotlight [ ]  Click ripples [ ]
                      Pointer trail [ ]  Sparks on save [ ]  Sparks while typing [ ]
                    > Advanced

                  Appearance · Display
                    HDR                                    ( Auto )  Off
                    This display is standard range, so HDR is off.
                    Frame rate                             ( Display )  60  30
                    Up to 165 a second on this display.
```

Material chosen as Acrylic while Energy Saver is on. The choice stays; the status line explains:

```
  Material
  What panels and the window are made of.
  +-----------+ +-----------+ +-----------+ +-----------+
  | Solid     | | Glass     | | Mica      | | Acrylic * |
  +-----------+ +-----------+ +-----------+ +-----------+
  A live blur of what is behind the window. Uses more GPU than Mica.
  (i) Acrylic paused: Energy Saver is on. Hex is drawn solid until it is off.
```

Material on a Mac (Mica and Acrylic do not exist there, so they are not shown), Glass chosen, Advanced open:

```
  Material
  +-----------+ +-----------+
  | Solid     | | Glass   * |
  +-----------+ +-----------+
  Hex's own glass: panels blur and bend what is behind them inside the window.
  v Advanced
    Glass style                          ( Fluid )  Frosted  Custom
    Glass blur         [=====o--------------]  10 px
    Glass clarity      [===============o----]  0.82
    Glass edge bend    [============o-------]  16 px
```

Windows 10, or Windows 11 before 22H2 (possible on this OS, not on this machine: shown, disabled, with the reason):

```
  +-----------+ +-----------+ +- - - - - -+ +- - - - - -+
  | Solid   * | | Glass     | : Mica      : : Acrylic   :
  +-----------+ +-----------+ +- - - - - -+ +- - - - - -+
  Mica and Acrylic need Windows 11 22H2 or later.
```

A Windows contrast theme is on. One banner at the top of the part; Theme and Material show their status lines:

```
  (i) A Windows contrast theme is on. Hex uses its colours and solid surfaces.
      Your theme and material are kept for when it is off.
```

### 3.3 Rows: one line each, availability, search words

Availability rule: **hide** a row that can never work on this OS; **disable with a reason** a row or choice that could
work on this OS but not on this machine or right now; **status line** for a working choice that is overridden. Hidden
rows stay in the file and in `hex_settings_get` and `set`, so a settings file moves between machines unharmed.

| Row | One-line explanation | Availability | Search words |
| --- | --- | --- | --- |
| Presets | "A preset sets theme, material, motion and effects in one go." | All | look looks profile preset style skin |
| Theme | "The colours of Hex, in the editor and the terminal." | All | theme colour color scheme palette skin solstice graphite dark light |
| Mode | "Light, dark, or whichever the system is in." | `System` hidden where the OS reports none (Linux today) | dark mode light mode night follow system appearance auto |
| Terminal theme (adv.) | "Match the editor, or give the terminal its own colours." | All | terminal dusk theme |
| Material | "What panels and the window are made of." | Mica, Acrylic: Windows only; disabled before 22H2 | material glass blur transparency translucent mica acrylic vibrancy frosted liquid backdrop fluent solid opaque flat |
| Glass style, sliders (adv.) | "How thick the glass is." | While Material is Glass | glass blur clarity bend refraction fluid frosted |
| Motion | "Whether the interface animates." | All | motion animation animate reduce motion transitions still |
| Animation speed (adv.) | "How quickly animations run." | Greyed while motion is reduced | animation speed fast slow |
| Decorative effects | "Lights and sparks for fun. They draw only while something happens." | All | effects sparks glow spotlight ripples trail particles power mode eye candy |
| HDR | "Brighter highlights on an HDR display." | Status line on an SDR display | hdr edr headroom nits brightness xdr display |
| HDR highlight brightness (adv.) | "The most a highlight may exceed standard white." | Greyed while HDR is off or paused | hdr edr peak headroom cap |
| Frame rate | "The most frames a second Hex draws while something moves." | All | frame rate fps refresh hz promotion 120 60 30 battery smooth |
| Interface size | "How big Hex's own interface is drawn." | All | scale zoom ui size dpi bigger smaller |
| Text smoothing | "How the edges of letters are smoothed." | Status line under Mica or Acrylic | cleartype subpixel grayscale antialias font smoothing |
| Scroll speed | "How far the wheel scrolls." | All | scroll wheel speed |
| Trackpad haptics | "Which moments a Force Touch trackpad taps under your finger." | Mac only | haptic force touch trackpad tap feedback |
| Middle-button scroll speed (adv.) | "How fast holding the middle button scrolls." | All | middle click autoscroll |
| System scrolling momentum (adv.) | "Use the Mac's own glide after a flick. Needs a restart." | Mac only | momentum inertia flick trackpad |
| macOS menu bar | "Menus in the bar along the top of the screen." | Mac only | menu bar native menu global menu |
| Put panels back | "Puts every panel back where it comes." | All | reset panels layout |
| Background picture | "A picture behind the code and the terminals." | All | background picture image wallpaper backdrop |
| Reduce on battery (Performance · Power) | "On battery, pause HDR and dim the glow." | Only on a device with a battery | battery power energy saver low power |

Material choice lines (shown under the cards for the picked one):

- Solid: "Opaque panels. Fastest, and the easiest to read."
- Glass: "Hex's own glass: panels blur and bend what is behind them inside the window."
- Mica: "A soft tint of your desktop wallpaper behind the window. Light on the GPU."
- Acrylic: "A live blur of what is behind the window. Uses more GPU than Mica."

### 3.4 Live previews

- **Theme cards**: a small fixed mock (title bar, three code lines, a terminal line) painted from each family's
  palette in the mode in force. Hover does not change the app; a click applies, and reset is one click away.
- **Material cards**: the existing `GlassPreview` generalised. Each card draws a panel in that material over a fixed
  patterned strip, so the difference shows even over a plain wallpaper. Cards for unavailable materials are drawn
  dimmed and static.
- **Sliders** keep applying live as they are dragged, as today.
- **Presets**: the existing look cards, reduced to a strip of chips with a small swatch. Applying one shows a message
  with Undo. The Visual Studio chip's tooltip lists what else it changes (question 7).
- Previews draw nothing while the section is off screen, and none of them animates at idle.

### 3.5 Elsewhere

- View, Look becomes View, Appearance: Presets, Mode (System, Light, Dark), Material, and "Appearance settings...".
- Palette commands: "Appearance: Use preset...", "Appearance: Toggle light and dark", "Appearance: Set material...".
  "Toggle HDR / EDR Mode" becomes "Appearance: Toggle HDR". "Toggle SDR / HDR Split Preview" and "Simulate HDR
  headroom" move to Help, Developer.
- "Commonly used" gains `theme` and `theme_mode` in place of `editor_skin`.

---

## 4. Migration

### 4.1 Key map

Run once per settings file by `AppearanceMigration.Migrate` (Hex.Core), before the rows are read.

| Old | New | Rule |
| --- | --- | --- |
| `editor_skin`, `editor_theme` | `theme` | The family of the theme. A non-flat skin becomes `skin:theme`. |
| `theme_follow_system` | `theme_mode` | on: `system`. off: `light` if `editor_theme` was a light variant, else `dark`. |
| terminal `theme` | terminal `theme` | `match` if it is the family's own terminal variant or the same family; otherwise kept. |
| `editor_theme` = `acrylic*` on the flat skin | `material = acrylic` | Wins over `effect_glass`, as it does at runtime today. |
| `effect_glass` | `material` | on: `glass`. off: `solid`. |
| `glass_blur`, `glass_clarity`, `glass_bend` | same keys | Kept. |
| `ui_animation` = 0 | `motion = reduced`, `ui_animation = 1` | Otherwise `motion = system` and the speed is kept. |
| `effect_motion`, `caret_glide` | `caret_glide` | `effect_motion` off: 0. Otherwise kept. |
| `effects` | `decorative_effects`, `effect_typing_sparks` | `none`: off. `subtle`: on. `all`: on, and typing sparks takes `effect_sparks`'s value. The five `effect_*` flags are kept. |
| `hdr_mode` | `hdr`, `hdr_simulate` | `auto`: `auto`. `off`: `off`. `on`: `auto` + `hdr_simulate`. |
| `hdr_battery_sdr` | `reduce_on_battery` | Same value. |
| `look`, `looks` | `preset`, `presets` | Every saved look's value bag goes through this same map. `look` is kept if a preset of that name still exists, else cleared. |
| everything else | unchanged | Only its section or label moves. |

### 4.2 Rules

1. **Order.** `PinFollowSystem` runs first, as today, then the migration, then the rows are read.
2. **Once.** The migration runs when any old key is present and `appearance_version` is below 2. It then writes
   `appearance_version: 2` and removes the old keys.
3. **Backup.** Before the first rewrite the file is copied to `settings.hor.before-appearance-2`.
4. **Nothing else is touched.** Keys this Hex does not know are written back as they were, as today.
5. **Workspace files** (`.hex/settings.hor`) are mapped as they are read and never rewritten by the migration. They
   are written in the new keys the next time the person changes that setting in workspace scope.
6. **MCP aliases.** For one release `hex_settings_set` accepts the old keys and maps them, and `hex_settings_get`
   answers them from the new values, with a note that the key was renamed.
7. **Shims.** `HexSettings.EffectGlass`, `.Effects`, `.EffectMotion`, `.ThemeFollowSystem`, `.HdrMode` and
   `.HdrBatterySdr` stay as computed properties until work package E, so packages land separately.
8. **Downgrade.** An older Hex finds none of its keys and comes up in its defaults. The backup restores the rest
   (question 8).
9. **Known visible changes**, each because the old behaviour was a conflict: Graphite with follow-system no longer
   turns into Solstice Day in light mode (C5); with HDR in use and Mica or Acrylic chosen, the material wins (C6,
   question 5); Dusk now honours Reduce Transparency, contrast and Reduce Motion (C8).

### 4.3 Tests

New `Hex.Tests/AppearanceMigrationTests.cs` and `AppearanceStateTests.cs`:

- **Table test of the map**: one row per line of 4.1, including every built-in look's exact values.
- **Same picture before and after.** For every built-in look, and for a generated grid of old settings
  (theme × follow × glass × effects × motion × HDR), the old resolver's result under a fixed environment equals
  `Resolve(Migrate(old))` under the same environment, except the three listed changes, which are asserted by name.
- **Idempotent**: `Migrate(Migrate(x))` equals `Migrate(x)`; a version 2 file is not touched.
- **Saved looks**: a file with two saved looks comes out with two presets of the same names that apply to the same
  resolved state.
- **Unknown keys survive**; the backup is written once and not overwritten by a second run.
- **Pin then migrate**: an existing Windows 11 file with no follow key ends as an explicit `light` or `dark`, never
  `system`.
- **Workspace overlay**: old keys in a workspace file apply over new user values and the file's bytes are unchanged.
- **Golden files**: new `Goldens/appearance_v1_*.txt` inputs with expected version 2 outputs; the existing
  `settings_changed`, `settings_high`, `settings_low` goldens are regenerated.
- **Precedence**: one test per row of 2.6 against a fake environment, and each override's reason text key exists in
  `en-gb.hor`.
- **Legibility**: the existing Acrylic contrast test runs for every flat-skin theme × every material.
- Existing tests to update: `HexAppearanceTests`, `AcrylicLookTests`, `WindowsAppearanceTests`, `HexGlassTests`,
  `HexSettingsTableTests`, `HexHdrTests`; self-tests `settings`, `settings ux`, `SettingsLook(s)`, `NoonLooks`,
  `TreeLooks`, `WelcomeLooks`, `NotebookLooks`, and Dusk's `looks` and `settings`.

---

## 5. Performance and power

### 5.1 What was measured

Windows 11 build 26300, RTX 3060, 1280 × 800 window, 165 Hz SDR and 60 Hz HDR outputs (`scratch/acr/results.md`):

| Finding | Numbers |
| --- | --- |
| Solid is on time; Acrylic often is not | Displayed frame p95 at 165 Hz: opaque 6.92 ms; Acrylic FIFO 12.12 ms (every other refresh); Acrylic MAILBOX 7.82, 8.15 and 12.06 ms over three runs. At 60 Hz: opaque 20.41 ms, Acrylic 33.3 ms. |
| Acrylic's cost is in the compositor, not in Hex | Same process, a window moving behind: +61.7 ms/s of DWM GPU time on the SDR output and +84.6 ms/s on the HDR output. |
| Mica is much cheaper than Acrylic | DWM GPU 9 and 60 ms/s against 82 and 104 ms/s in the moving-window runs. Its look on the shipping path is not yet verified. |
| Limiting the blur to a region does not help | A left-rail region and an opaque editor both left p95 near 12.1 ms. |
| Focus changes were costly and are fixed on the speed branch | Swapchain creations for eight focus cycles fell from 18 to 2 (horizon `4f09df8`, not yet merged). |
| Pacing after P2 | Windows: scrolling p95 6.52 ms at 165 Hz and 17.77 ms at 60 Hz; idle 2.5 frames a second; streaming chat at 30 Hz. Mac: scrolling p95 8.4 ms at 120 Hz; a covered window draws 0 frames. |
| Automatic ceilings | Low Power Mode or thermal Serious 60 Hz; thermal Critical 30 Hz (`FramePacer.TargetRate`). |

Not measured anywhere: the cost of Hex's own glass (ux-revamp-plan.md says it "is not proven to be a bottleneck"),
Acrylic or Mica on an integrated GPU or on battery, and anything on a Windows laptop. Work package B measures the
first; the rest is "not possible here" until there is hardware.

### 5.2 Defaults

| | Windows 11 | Windows 10, Linux | Mac |
| --- | --- | --- | --- |
| Theme | Solstice | Solstice | Solstice |
| Mode | `system` for new installs; existing installs keep what they had | `dark` | `system` for new installs |
| Material | `solid` | `solid` | `solid` |
| Motion | `system` | `system` | `system` |
| Decorative effects, caret glide | off, 0 | off, 0 | off, 0 |
| HDR | `auto` | `auto` | `auto` |
| Frame rate | `display` | `display` | `display` |
| Haptics | not shown | not shown | `snaps` |
| Reduce on battery | on | on | on |

Solid is the default on every system because it is the only material measured to hold the display's rate, and
because the ux revamp already made solid surfaces and an immediate caret the new-install baseline. Mica and Acrylic
are never chosen for the user, not at first run and not by a preset the user did not click.

### 5.3 By device state

| State | What Hex does | Source |
| --- | --- | --- |
| Desktop, or laptop plugged in | Exactly the settings | |
| Laptop on battery | HDR off and glow at half, if `reduce_on_battery`. Material and frame ceiling unchanged: the owner decided a Mac on battery stays at 120 Hz. | Owner, 2026-11-30 |
| Low Power Mode, Energy Saver | Mica and Acrylic solid, effects off, HDR off, 60 Hz. Glass: question 4. | Today's policy, made uniform |
| Thermal Serious | As Low Power | P2 plan |
| Thermal Critical | Solid, effects off, HDR off, 30 Hz | `FramePacer` |
| Window not focused | Acrylic becomes a solid tint; the surface is kept so focus changes are cheap | Speed branch |
| Window hidden or covered | No frames | P2 |

Other rules:

- Keep MAILBOX when the surface offers it; it gave Acrylic its best result. No other presentation change is justified
  by the measurements.
- The Acrylic choice line says "Uses more GPU than Mica". The page gives no numbers.
- During a window resize, pausing Acrylic lowered CPU in both trials but changed the tint abruptly. It stays an
  experiment, not part of this plan.
- Merge the focus-retention fix (`4f09df8`) before exposing Mica or Acrylic as a setting.

---

## 6. Work packages

Five packages. A and B run in parallel, then C and D in parallel, then E. Every implementer brief carries the usual
rules: scratch workspace under `hex\Hex\bin\Debug\net11.0\data\agents\temp\scratch\`, `MSBUILDDISABLENODEREUSE=1` and
`-nr:false`, never the live Hex.

Testers are Sonnet agents driving a **scratch Hex through its MCP server**: fresh `HEX_HOME`, unique
`HEX_REMOTE_PIPE`, `HORIZON_AUDIO=off`, and on Windows `HORIZON_PLATFORM_REPORT=<file>`. They change no system
setting and move no real pointer. System states are faked with the existing `HORIZON_THERMAL`,
`HORIZON_WIN_BACKDROP_TRANSPARENCY=off`, `HORIZON_WIN_BACKDROP_FOCUS=inactive`, `HORIZON_HDR`, `HORIZON_DISPLAY_HZ`,
and one new variable from package A, `HEX_FAKE_ENVIRONMENT`, a comma list of `battery`, `low_power`, `reduce_motion`,
`reduce_transparency`, `contrast`, `hdr_display`, `old_windows`. The main check in most steps is
`hex_settings_get appearance_now`.

### A. Model, resolver and migration

- **Does:** the new keys; `AppearanceMigration`; `HexAppearanceState.Resolve` with reasons; theme families; presets
  in place of looks; the `appearance_now` value; `HEX_FAKE_ENVIRONMENT`; the shims of 4.2. No visible change.
- **Owns:** `Hex.Core/Settings/HexSettings.cs`, `HexSettings.Table.cs`, new `HexSettings.Appearance.cs`, new
  `AppearanceMigration.cs`; `Hex.Shell/Settings/HexAppearance.cs`, new `HexAppearanceState.cs`, `HexLooks.cs`,
  `HexLooks.VisualStudio.cs`, `Hex.Shell/HexGlass.cs`; tests `AppearanceMigrationTests.cs`,
  `AppearanceStateTests.cs` (new), `HexAppearanceTests.cs`, `AcrylicLookTests.cs`, `HexGlassTests.cs`,
  `HexSettingsGoldenTests.cs` and `Goldens/`, `HexSettingsTableTests.cs`.
- **Acceptance (both OSes):**
  1. Before the package: with the old build, capture the nine old Appearance sections (screenshots B1 to B9).
  2. Start a scratch Hex on a copy of each fixture file (`appearance_v1_*.hor`: default, Fluid Glass, Frosted,
     Acrylic Light with follow on, Graphite with follow on, `ui_animation` 0, `effects` all, `hdr_mode` on, two saved
     looks). `hex_settings_get appearance_now` equals the expected line in the fixture's `.expected` file.
  3. The settings file now has `appearance_version: 2`, none of the old keys, and `settings.hor.before-appearance-2`
     exists and equals the fixture byte for byte.
  4. Restart: the file is unchanged (compare hashes).
  5. `hex_settings_set effect_glass true` answers with the rename note, and `hex_settings_get material` is `glass`.
  6. A screenshot of each fixture before (old build) and after (this build) looks the same, except the listed
     changes. The tester reads both images.
  7. `Hex.Tests` passes; self-tests `settings`, `settings ux` pass with unchanged counts.

### B. Engine: materials, power facts, settings page parts (horizon only)

- **Does:** `WindowsBackdrop.Request(Kind)` in place of `SetAcrylicLook(bool)` (the environment variable still
  wins); Mica on the shipping path, verified; one source for Energy Saver (drop the private poll); a way for the
  application to prefer the SDR surface when a backdrop is requested; report keys `chrome.backdrop_requested`,
  `chrome.backdrop_state`; `SettingsPage` status line, Advanced disclosure and card choice; terminal `theme = match`
  tolerated; merges the focus-retention fix. First task, before any code: **measure Hex's glass** with "Record Frame
  Pacing (10 s)", solid against Fluid against Frosted, scrolling a long file, on this PC and on the Mac, and log it
  in section 8.
- **Owns:** `horizon/Horizon/Platform/WindowsBackdrop.cs`, `Horizon.Platform.Desktop/Window/DesktopWindow.Backdrop.Windows.cs`,
  `Horizon.Platform.Desktop/Windows/Win32Power.cs`, the backdrop lines of `Horizon/Graphics/Vulkan/Swapchain.cs`,
  `Horizon.UI`'s settings page and `UISetting`, `Horizon.Terminal/Hosting/TerminalSettings.cs` and
  `TerminalSettingsSource.cs`; tests `Horizon.Tests/Platform/WindowsBackdropTests.cs` and the settings page tests.
- **Acceptance, Windows:**
  1. With `HORIZON_WIN_BACKDROP=mica` on the scratch build: report `chrome.backdrop_state=Active`; a desktop
     screenshot with a two-colour wallpaper shows the wallpaper's tint in the title bar area (the tester reads the
     image). If it stays flat, Mica is recorded as "not shippable" and question 2 is answered no.
  2. `HORIZON_WIN_BACKDROP=acrylic`, then `HORIZON_WIN_BACKDROP_FOCUS=inactive`: state `Inactive`, and the report's
     swapchain count does not rise across eight focus messages.
  3. `HORIZON_WIN_BACKDROP_TRANSPARENCY=off`: state `TransparencyDisabled`.
  4. Pacing recorder, 10 s of scrolling, solid: p95 within 10% of 6.5 ms at 165 Hz and 17.8 ms at 60 Hz.
  5. `Horizon.Tests` passes, including the 45 backdrop and pacer tests.
- **Acceptance, Mac:** the `settings` self-test passes; the glass measurement is logged; nothing else changes.

### C. Runtime: Dawn and Dusk draw from the resolver

- **Does:** `Glassy`, `AcrylicLook`, `HasWindowsBackdrop`, the `OsReduce*` reads, the power checks and the HDR
  target all read `HexAppearanceState`; Dusk gets the same rules; material is requested from `material`, not from
  the theme's name; tints come from the palette; the frame ceiling and `low_latency` rule; text smoothing reason.
- **Owns:** `Hex.Shell/HexFrame.cs`; `Hex.Dawn/Shell/DawnScene.Appearance.cs`, `.Effects.cs`, `.Materials.cs`,
  `.WindowsBackdrop.cs`, `.Hdr.cs`, `.Motion.cs`, `.MacPacing.cs`; `Hex.Dawn/Settings/DawnScene.EditorSkin.cs`,
  `DawnScene.RenderScale.cs`; `Hex.Dusk/Shell/DuskScene.Effects.cs`, `.Materials.cs`, `.Themes.cs`,
  `Hex.Dusk/DuskProgram.cs`; new `Hex.Tests/AppearanceApplyTests.cs`, `HexHdrTests.cs`, `WindowsAppearanceTests.cs`.
- **Acceptance, both OSes** (each step: set, read `appearance_now`, screenshot Dawn and Dusk):
  1. `material` solid, then glass: popups and side panels change in both modes.
  2. `HEX_FAKE_ENVIRONMENT=reduce_transparency` with `material=glass`: `material=solid(chosen glass; reduce_transparency)`
     in Dawn **and in Dusk**.
  3. `HEX_FAKE_ENVIRONMENT=low_power`: `frame_ceiling=60(low_power)`; the pacing recorder's target is 60.
  4. `HORIZON_THERMAL=3`: ceiling 30, material solid, effects off.
  5. `HEX_FAKE_ENVIRONMENT=reduce_motion`: `motion=reduced(system)`; opening a menu takes one frame (UI tree shows
     it open on the next `hex_wait_for`), spinners use the static icon.
  6. `theme=graphite`, `theme_mode=light`: still Graphite; status says it has no light variant.
  7. `theme_mode=system` with the system dark, then `light`, then `dark`: three screenshots; the saved `theme` never
     changes.
- **Windows only:** 8. `material=acrylic` with theme Solstice: report `chrome.backdrop_state=Active`, palette is
  Solstice's. 9. Plus `HEX_FAKE_ENVIRONMENT=low_power`: state `EnergySaver`, drawn solid. 10. Plus `contrast`:
  system colours, solid. 11. `material=mica`, `HORIZON_HDR=on` on the HDR output: material active, `hdr=off(material)`.
  12. `HEX_FAKE_ENVIRONMENT=old_windows`: `material=solid(chosen acrylic; unsupported)`.
- **Mac only:** 13. `hdr=auto` on the XDR display: the status bar chip, `appearance_now` and the `[EDR]` log line
  agree. 14. `HEX_FAKE_ENVIRONMENT=battery`: `hdr=off(battery)`; with `reduce_on_battery=false`: HDR back.
  15. `haptics=off`: the haptic counter stays at 0 through a split-grip drag.

### D. The page

- **Does:** the catalogue's new sections and rows; texts; status lines; per-OS hiding; the theme, material and
  preset panels; the View menu and palette commands; MCP aliases; moves of rendering, power and taskbar rows.
- **Owns:** `Hex.Shell/Settings/EditorSettingsCatalog.cs`, `SettingsPageTexts.cs`, `HexLookPicker.cs`,
  `GlassPreview.cs`, new `ThemeCards.cs`, `MaterialCards.cs`; `Hex.Dawn/Settings/DawnScene.SettingsPage.cs`,
  `DawnScene.Looks.cs`, `DawnScene.ThemePick.cs`, `DawnScene.Settings.cs`; `Hex.Dusk/Shell/DuskScene.Settings.cs`,
  `DuskScene.Looks.cs`; `Hex.Dawn/Assets/hex/localisation/en-gb.hor`; the settings tools under `Hex.Dawn/Agents`;
  self-tests `DawnScene.SelfTest.Settings*.cs`, `*Looks.cs` and Dusk's; new `Hex.Tests/AppearanceCatalogTests.cs`.
- **Acceptance, both OSes:**
  1. `hex_run_command` Settings, go to Appearance: `hex_ui_tree` lists exactly the sections of 3.1 in order.
  2. Windows: no row titled "macOS menu bar", "Trackpad haptics" or "System scrolling momentum". Mac: no Mica or
     Acrylic card and no taskbar row.
  3. Click each Material card: `hex_settings_get material` follows; the choice line matches 3.3.
  4. With each fake state of package C, the status line's text under Material, Motion, HDR and Frame rate equals the
     table in 2.7 (read from the UI tree).
  5. Search "acrylic", "glass", "dark mode", "hdr", "blur", "look", "fps", "haptic": each finds the row named in 3.3
     and no row from another concept above it.
  6. Every appearance row has a title and help that are not `@`-prefixed (no missing text), in Dawn's and Dusk's
     settings windows.
  7. Apply the Fluid Glass preset, then Undo: `appearance_now` returns to its first value.
  8. Save a preset, restart, apply it: same `appearance_now`.
  9. Reset the Appearance part: every key at its default, `appearance_now` equals the fresh-install line.
  10. The page at 100%, 150% and 200% interface size and at 900 × 600: no clipped card or label.
  11. Self-tests `settings`, `settings ux`, `layout ux` pass.

### E. Clean-up, documents, final round

- **Does:** removes the shims and the old rows; removes the MCP aliases one release later (a dated note, not this
  package); updates `docs/context/dawn-app.md`, the README and site screenshots (`images/readme/settings.png`,
  `glass.png`), the changelog; runs the whole acceptance list once more on both OSes from a clean checkout.
- **Owns:** the deletions inside files of A, C and D, taken after they merge; `docs/`, `images/`, `site/`.
- **Acceptance:** all steps of A, C and D pass again on the merged build; `git grep` finds no `effect_motion`,
  `hdr_battery_sdr`, `theme_follow_system` or `SetAcrylicLook` outside the migration and its tests.

### Screenshots to capture

| Id | What | OS |
| --- | --- | --- |
| B1 to B9 | The nine old Appearance sections, before any change | Both |
| S1 | The new Appearance part, top of page (Presets, Theme, Material) | Both |
| S2 to S5 | Material Solid, Glass (Fluid), Glass (Frosted), Advanced open | Both |
| S6, S7 | Mica and Acrylic, each over a two-colour wallpaper, light and dark | Windows |
| S8 | Acrylic chosen, Energy Saver faked: status line and solid window | Windows |
| S9 | Contrast faked: banner and system colours | Windows |
| S10 | Old Windows faked: Mica and Acrylic disabled with the reason | Windows |
| S11 | Reduce Transparency faked with Glass chosen, Dawn and Dusk side by side | Both |
| S12 | Theme cards with mode System, Light and Dark; Graphite's "no light variant" line | Both |
| S13 | Motion reduced by the system; Decorative effects on with its six switches | Both |
| S14 | Display on an HDR screen and on an SDR screen | Mac HDR; Windows both |
| S15 | Scrolling and haptics with the Mac-only rows; the same section on Windows | Both |
| S16 | Search results for "glass" and for "dark mode" | Both |
| S17 | The page at 200% and at 900 × 600 | Both |
| S18 | Dusk's settings window, Appearance part | Both |
| S19 | Before and after pairs for each migration fixture | Both |

### File ownership check

`HexSettings*.cs`, `HexAppearance*.cs`, `HexLooks*.cs`, `HexGlass.cs`: A. All of `horizon/`: B. `HexFrame.cs` and
every `Shell/` file of Dawn and Dusk: C. `EditorSettingsCatalog.cs`, the `Settings/` files of Dawn and Dusk except
`EditorSkin.cs` and `RenderScale.cs`, `HexLookPicker.cs`, `GlassPreview.cs`, `en-gb.hor`: D. No file has two owners.
`DawnScene.SettingsPage.cs` keeps compiling between A and D through the shims.

---

## 7. Questions for the owner

**Answered 2026-11-30:** the owner said "go with the recommendations", so every recommended answer below is the decision. Changes from measurement:
- Package B found Mica not shippable: backdrop_state reads Active, but the title bar stays flat. So question 2 is now no, and `material` offers solid, glass or acrylic only. Mica is reachable only through `HORIZON_WIN_BACKDROP`.
- Glass pauses under Low Power Mode, Energy Saver and serious thermal state. At 60 Hz, Fluid adds 15% of the frame budget in GPU time and Frosted adds 26%.

1. **The Acrylic palette's name.** Acrylic becomes a material, so "Acrylic Dark" as a colour theme is confusing.
   *Recommended:* show it as "Fluent" (file names unchanged). "Slate" is taken by an engine theme.
2. **Mica as a choice.** It is far cheaper than Acrylic but its look on the shipping path is unverified.
   *Recommended:* yes, if step B1 passes; otherwise leave it behind the environment variable.
3. **Default material.** *Recommended:* Solid everywhere, including new Windows 11 installs. Nothing translucent is
   ever chosen for the user.
4. **Should Low Power Mode, Energy Saver and thermal Serious pause Glass**, as they already pause Acrylic? Today only
   the glow stops. *Recommended:* yes if package B's measurement shows glass costs more than about 10% of frame time
   while scrolling; otherwise leave glass on and say so in this plan.
5. **HDR against Mica and Acrylic.** They cannot share a surface. *Recommended:* the chosen material wins while
   `hdr` is `auto`, and the HDR row says "HDR paused". Today HDR wins silently.
6. **Fewer built-in presets.** *Recommended:* keep Solstice, Fluid Glass, Frosted Glass, Windows Acrylic (Windows
   only) and Visual Studio. Drop Solstice Day, Graphite, Acrylic Light and Flat as presets: they are now one click
   on Theme, Mode or Material. Saved looks all become presets.
7. **The Visual Studio preset also changes keys, font and C# colours.** *Recommended:* keep it, list what it changes
   in its tooltip, and give the applied message an Undo.
8. **Old keys after migration.** *Recommended:* remove them, keep one backup file, accept the old keys through MCP
   for one release. The alternative, writing both for a release, keeps downgrades tidy at the price of two sources
   of truth.
9. **Vibrancy on a Mac** (an `NSVisualEffectView` behind the Metal layer, as a Mac "system material").
   *Recommended:* not now. Glass is the Mac's translucent option, and there are no measurements for it yet.
10. **A light Graphite.** *Recommended:* none for now; Graphite stays dark in every mode and says so. Authoring
    `graphite_day` later needs no settings change.
11. **A "full motion even if the system says reduce" value.** *Recommended:* no. Two values, `system` and `reduced`.

---

## 8. Results log

### B. Windows measurements and Mac handoff

Windows 11 build 26300, RTX 3060, 1280 × 800 scratch window, 25,000-line text file, MAILBOX. The scratch Hex ran
`Record Frame Pacing (10 s)` with the Windows backdrop and HDR off. The Windows measurements used a fixed native wheel
workload. Each material used a fresh profile. The GPU samples use a separate run with `HORIZON_LOG_LOOPS=0.5` and
scrolling through the scratch instance's MCP server. The GPU median uses samples that drew UI quads, since a frame
that replays the previous UI does not measure the work of redrawing it.

| Display | Solid p95 | Fluid p95 | Frosted p95 | Solid GPU | Fluid GPU | Frosted GPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 60 Hz | 17.07 ms | 17.07 ms | 17.07 ms | 0.95 ms (20) | 3.44 ms (6) | 5.25 ms (5) |
| 165 Hz | 6.51 ms | 6.51 ms | 6.51 ms | 0.16 ms (3) | 0.74 ms (3) | 2.01 ms (3) |

**Glass pauses in Low Power Mode, Energy Saver and at thermal Serious.** The 60 Hz repaint samples add 2.49 ms
for Fluid and 4.30 ms for Frosted, approximately 15% and 26% of a 60 Hz frame. The 165 Hz sample is small.
The fixed scroll runs held the same p95 cadence for all three materials on this GPU. Battery draw was not measured.

**Mica is not shippable as a setting.** The shipping code path reported `chrome.backdrop_requested=Mica` and
`chrome.backdrop_state=Active` on SDR with the stock blue wallpaper. The title strip stayed flat. The environment
override remains available. [Mica title strip](../Hex/bin/Debug/net11.0/data/agents/temp/scratch/appB/shipping-mica-title.png)
and [Solid control](../Hex/bin/Debug/net11.0/data/agents/temp/scratch/appB/shipping-solid-title.png).

Acrylic alternated Active and Inactive over eight focus messages, with the swapchain count staying at three.
The forced-inactive run reported Inactive and kept one swapchain across eight more focus messages.
The transparency override reported TransparencyDisabled. The final build's Solid pacing p95 was 17.05 ms at 60 Hz
and 6.51 ms at 165 Hz, both within the 10% limits.

The final Horizon suite passed 3,086 tests, including 25 backdrop and 28 frame pacer cases. Hex passed 3,615
tests with two skips. The Windows `settings` self-test passed all 348 checks at 1600x900. The managed
`osx-arm64` cross-build passed. The Mac runtime checks are with the Mac tester.

#### Mac tester

1. Use a scratch build of the pre-migration integration revision for the glass comparison. Use a fresh
   `HEX_HOME` and unique `HEX_REMOTE_PIPE` for each material, with `HORIZON_AUDIO=off`. Leave the installed Hex and
   macOS settings alone.
2. Open the same 25,000-line plain text fixture in a 1280 × 800 scratch window with `--window --mcp --folder`.
   Leave HDR, decorative effects and low latency off. Use the same display and power state for all three runs.
   Record the display refresh rate and power state with the results.
3. Use `effect_glass=false` for Solid. Set `effect_glass=true` and `glass_blur` / `glass_clarity` / `glass_bend`
   to 10 / 0.82 / 16 for Fluid and 40 / 0.38 / 0 for Frosted. Confirm the values over the scratch MCP pipe.
4. Run `Record Frame Pacing (10 s)` for each material. Scroll continuously with the same workload for each run.
   Copy `~/Library/Logs/Hex/frame-pacing.txt` into scratch after each run. Record p95, missed frames and display
   rate from the summary. Repeat with `HORIZON_LOG_LOOPS=0.5` and log median GPU ms/frame and the number of
   repaint samples. Compare the extra GPU time with the display's frame budget.
5. On the B build, run `Hex --window --selftest settings --exit --size 1600x900` with a fresh scratch profile.
   Record the pass and total counts, and close the scratch instance.

### E. Final verification and integration

30 November 2026. Both `native/appearance-e` and `native/integration` point to Hex
`380407b4574daa8686dace2860fffe62e14e7325` and Horizon `784f766058cd41a7c0538b8fe89ab4f8b28f4be0`.
Integration advanced by fast-forward in both repositories.

- The old settings and Acrylic request shim were removed. The retired-key search passed. Legacy MCP keys still
  report the rename. Glass, follow-system, battery HDR and caret aliases were verified through scratch MCP.
- All nine Windows migration fixtures matched the expected `appearance_now` lines. Each backup matched the input
  byte for byte and each migrated file hash survived restart. The nine before and after pairs were captured and
  reviewed. The Acrylic Light fixture follows the current dark system through the Fluent family.
- Dawn and Dusk passed the Windows material, mode, accessibility and power matrix. Acrylic worked with Solstice.
  Mica remained a diagnostic override and used SDR when requested with HDR. Low Power capped the workload at 60 Hz.
  Glass paused during low power and serious or critical thermal state.
- The Windows settings page passed card selection, status text, search ranking, preset Undo, save and restart,
  reset, and 100%, 150%, 200% and 900 × 600 fit checks. The contrast run recovered on a clean retry after a Vulkan
  device-loss error. A scratch click on the battery status opened Hex's Power row. Unit tests covered Windows and
  macOS URI selection and the engine's optional status button.
- Debug and NativeAOT publish used Hex's Graphite palette, SHA-256 starting `D757F2A0`. A conflicting-content
  probe warned with both sources while the normal build used one palette.

| Windows check | Integration | Appearance |
| --- | ---: | ---: |
| Settled idle | 1.89 fps | 1.89 fps |
| Idle motion holders in every recorded second | 0 | 0 |
| Scroll p95 at 60 Hz | 17.05 ms | 17.04 ms median of three, 17.03–17.06 ms |
| Scroll p95 at 165 Hz | 6.51 ms | 6.51 ms |
| NativeAOT win-x64 executable | 65,389,568 bytes | 65,676,800 bytes |
| Warm first scene frame | 529 ms recorded | 749 ms median of five, 733–1,509 ms |

The 2.70 fps in package C included eight Streaming frames from starting the recording through MCP. The prior
2.50 fps run included six Streaming frames. Both counted 19 Idle frames. The repeated, paired idle recordings
showed the same 530.60 ms median interval, consistent with the 530 ms caret blink. Each recorded second had an
empty holder list. The quiet repeat produced 25 total frames, matching the baseline. The first merged 60 Hz scroll
trace measured 17.07 ms before the repeat set above.

Windows self-tests passed **742 of 742** across `settings ux layout menus gestures win-text win-shell win-pointer titlebar-targets`.
Both Welcome What's New and Settings Scope passed. Dusk `looks effects palette` passed **42 of 42**.
Horizon.Tests passed **3,098**, with zero failures and skips. Hex.Tests passed **3,695**, with zero failures and two
skips. The managed `osx-arm64` cross-build and native Windows x64 publish passed.

The README and site images were captured from the scratch Windows app over MCP. The changelog and Dawn context
map are updated. The Mac tester guide at `docs/appearance-macos-verification.md` lists the pending hardware checks.

