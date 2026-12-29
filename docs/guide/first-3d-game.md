# Your First 3D Game

Walkthrough from a new project to a published 3D game using built-in blocks and the included character model.

## Create the Project

1. Select **File > New Project...**, enter `Yard`, choose **3D Game**, and press **Enter**.
2. Hex opens `scenes/Main.scene.hor` (walled yard, stairs, five coins, and a gate).
3. Press **F5** or click **Play**, then click the viewport to capture the mouse.

| Key | Action |
|---|---|
| `W A S D` / Mouse | Walk / look |
| `Space` / `Shift` / `Ctrl` or `C` | Jump / sprint / crouch |
| `V` | Toggle first- and third-person view |

Collecting all five coins opens the gate. Press **F5** again (or click **Stop**) in Hex to stop the game. In the **Code** workspace, the key is **Shift+F5**.

## Viewport Navigation and Selection

| Input | Action |
|---|---|
| Right-drag | Look around |
| Right-hold + `W A S D` (`E` up, `Q` down, `Shift` fast) | Fly camera |
| Middle-drag / `Alt` + left-drag | Pan / orbit selection |
| `F` | Frame selection |
| Numpad `1`, `3`, `7` | Front, side, top views |

Click to select an entity, **Ctrl+click** to toggle multi-selection, and **Shift+drag** to box-select.

## Transform, Snapping, and Inspector

| Key | Tool |
|---|---|
| `W` / `E` / `R` | Move / Rotate / Scale (red X, green Y up, blue Z) |
| `T` | Resize block faces (or activate brush on terrain/grass) |

- **Snapping:** default 0.25 m grid (**G** changes grid size) and neighbor edge snapping (outline preview). Hold **V** for vertex snapping, press **End** to drop each selected entity onto the surface below, or hold **Ctrl** while dragging to disable snapping.
- **Exact input & space:** type a number during a drag (**Enter** or release confirms); press **X** to toggle local/world gizmo space.
- **Duplication & layout:** **Alt+Shift+drag** a Move handle to duplicate, **Ctrl+Shift+D** to repeat the last duplicate with the same offset, and **Arrange** above the viewport to align, distribute, or group multi-selections.
- **Materials:** drag a texture onto an entity to apply matching PBR maps in the same folder (`*_basecolor.png`, `*_normal.png`, `*_orm.png`).
- **Inspector:** edit exact fields (**Ctrl+Z** undoes). Multi-selection shows common fields (`-` when values differ); typing overwrites all, dragging applies a relative delta.

## Blockout and CSG Cuts

1. Open the Add menu above the scene tree and choose **Block > Room** (or type `room`).
2. Press **T** and drag faces to resize.
3. With the room selected, add **Cut** from the same menu to subtract a doorway from its parent block. Move it or duplicate (**Ctrl+D**) for windows.

Blocks include collision by default (`material` sets the color). **Block Presets** provides multi-block structures such as **Two Floors with Stairs**:

- **Floor with Hole** creates a stairwell opening (resizable with **T**).
- Enable `open_below` on stairs to clear space underneath for stacked flights.
- Rooms support `opening_floor` and `opening_ceiling`: `(center_offset, front_distance, width, depth)`.

## Lighting and Quality

Scenes render black at run time without scene lights; the viewport sun toggle only lights editing. Each scene uses one `DirectionalLight3D` (rotation only) and one `Environment3D`, plus any number of `OmniLight3D`, `SpotLight3D`, and `LightProbeVolume3D` (bounced indirect light; size slightly larger than the room).

`Environment3D.quality` (default `auto`) scales GPU cost; individual shadow, texture, grass, probe, and reflection fields override it:

| Level | Behavior |
|---|---|
| `performance` | 2/3 render scale with upscaling, reduced grass, no light probes or screen-space reflections |
| `balanced` | Default target for most GPUs |
| `quality` | Higher LOD detail, sharper shadows/textures, up to 2× texture memory (`auto` selects on ≥16 GB GPUs) |
| `cinematic` | Offline captures only; never selected by `auto` |

## Particles

Add presets from **Fire and Smoke** (Fire, Smoke, Sparks, Dust). Enable **Realtime** in the **Lit** menu to preview particles in the viewport. Key `ParticleEmitter3D` fields:

- `rate` (particles/s) and `lifetime` (s): set `max_particles >= rate * lifetime` to avoid starvation.
- `collision`: response against static colliders.
- `lit`: `1` for lit smoke/dust; `0` with `start_emissive_strength` for self-lit fire/sparks.
- `follows_camera`: anchors emitter position relative to the camera.

## Environment, Weather, and Volumes

The **Environment** tab beside the Inspector edits scene-wide sky, sun, weather, wind, fog, exposure, color grading, and lens live in both viewport and running game:

- **Presets:** hover to preview, click to apply. **Save** next to Presets exports a `.environment.hor` file (for example `environments/after_the_rain.environment.hor`).
- **Weather:** adjusts wind, clouds, rain, and thunder together (snows below 0 °C).
- **Look / Color Grading:** apply grading presets or a custom `.cube` **LUT**.
- **Script snippet bar:** clicking the bottom line copies the script assignment for your last edit (and copies built-in preset files into the project when clicked after selecting a preset). Field context menus copy scene syntax and offer **Reset to Default**.

Blend to a saved preset from script (presets extend others via `environment Dusk: environments.after_the_rain { time_of_day: 19 }`; script writes during a blend persist):

```hidl
environment.blend_to(environments.after_the_rain, 20s);
```

Scene syntax groups `Environment3D` settings by subsystem:

```hidl
Environment3D environment {
    wind: { strength: 0.3 },
    weather: { clouds: 0.9, rain: 0.6 },
    fog: { density: 0.01 },
},
```

- `wind.strength` (`0`–`1`, `1` = 17 m/s gale with gusts; `0.3` is windy) and `wind.direction` (degrees) affect plants, smoke, and light outdoor rigid bodies.
- `weather.rain` / `weather.snow` (`0`–`1`) fall around the camera. Rain wets surfaces (slippery; dries over `weather.dry_time` seconds, faster in heat/wind); snow melts when `weather.temperature > 0`. `grading.storm_response` scales storm desaturation/cooling (`0` disables).

Add **Ground Mist**, **Mist Over Water** or **Dust** from **Local Fog and Color** for fog in one place (`FogVolume3D`). The viewport shows its outline, and for the selected one the inner part with full density. **Shafts** in the group **Fog** of the Environment tab sets the strength of light shafts.

Add **Local Fog and Color** presets (`EnvironmentVolume3D` + sensor `Collider3D`) for interiors or valleys:

```hidl
entity Cellar {
    position: (0, -4, 0),
    EnvironmentVolume3D volume { preset: "environments/dark_cellar.environment.hor", blend: 1.5 },
    Collider3D shape { shape: box, size: (10, 4, 10), offset: (0, 2, 0), sensor: true },
}
```

Volumes override fog, exposure, bloom, and grading only (not wind, weather, or time), fade over `blend` meters (outer preview box when selected), activate when the camera enters, and resolve overlaps by higher `priority`.

## Physics

Attach `RigidBody3D` for dynamic simulation. Mass and friction compute automatically from volume and collider `surface` (`auto` infers from material/texture names; unknown defaults to wood).

- Solid 1 m wood weighs >500 kg; set `hollow: 0.85` (air fraction) for pushable crates, or set `mass` (kg) directly.
- `CharacterBody3D.push_force` (newtons): 600 N moves ~90 kg on dry stone, more on ice.
- Set `RigidBody3D.wind: 0` for indoor objects.

## Water and Spline Paths

- **Lake** / **Pool** (`Water3D`): centered on the water surface and extending downward; resize until terrain conceals the edges. Wave height scales with environment wind, area, and `waves` (`0` disables). `visibility` sets underwater view distance (m); `color` sets deep tint. Submerged cameras/`AudioListener3D` muffle non-`interface` audio, and cross-surface sounds attenuate.
- **Brook** (`River3D` + `Path3D`): flows from first point to last. Drag points to move, drag segments to insert points, and drag banks to edit per-point `widths` (default `width` in m). `speed` is center velocity (m/s, slower near banks; carries floating bodies); `rise` sets max flood rise (m) during heavy rain.
- Standalone `Path3D` supports `closed` loops and script queries (`position_at(distance)`, `distance_at(position)`).

## Importing Models and Materials

Drag `.glb`, `.gltf`, `.obj`, textures, or audio into the viewport (Hex copies models to `models/` with textures; files >32 MB generate thumbnails once placed). Animation-only `.glb` files appear under **Animations** with duration; select a character and drag an animation card onto the viewport to apply it.

- 1 unit = 1 meter. Centimeter-authored models trigger a **Console** warning; set **Scale** to `0.01`.
- Override model materials by adding `Material3D` components (indexed by **slot**, e.g. bark then leaves). **translucency** is estimated automatically except for materials named `hair`, `lash`, `brow`, `beard`, or `fur`.
- Enable foliage wind motion by setting `Mesh3D.wind` to `grass`, `bush`, or `tree` (preview with **Lit > Realtime**).
- Click a model card's texture count to inspect textures, or filter by **Textures**.

## Grass, Terrain Sculpting, and Ground Painting

- **Grass (`PlantField3D`):** grows inside `size` on static colliders (excluding steep slopes and painted terrain paths unless `grows_on: any`). Press **T** to brush: **Blades** (with **Density**), **Height**, **Ctrl** to erase/restore, `[`/`]` for brush size; painting outside bounds expands the field. Clear via **painted** in the Inspector.
- **Terrain (`Terrain3D`):** add **Small Terrain, 128 m**, **Medium Terrain, 256 m**, or **Large Terrain, 512 m** (flat with grass and collision). Press **T** under **Sculpt** for **Raise**, **Lower**, **Smooth**, **Flatten** (locks to stroke-start height), and **Roughen** (**Ctrl** inverts, **Shift** smooths, `[`/`]` resizes, **Strength** and **Edge** control rate/falloff). Height tiles (256×256) save in `heights` (e.g. `terrain/Main_Terrain`, omitting flat tiles, shared across copies); shrinking `size` preserves outside heights; `cell` defaults to `0.5` m.
- **Ground painting:** `Terrain3D` blends up to 4 `TerrainLayer3D` layers (base + `red`/`green`/`blue` mask channels) with `base_color_map`, `normal_map`, `orm_map`, `height_map`, and `tile_size` (m). Press **T** (under **Paint** on sculpted terrain) to paint (**Ctrl** restores base); masks save in `paint/`.
- **Footsteps:** `Footsteps3D` + `FootstepSound3D` match `surface` on layers, colliders, materials, and blocks (`auto` infers from names like `WoodBridge`). Replace `audio/steps` or add `FootstepSound3D` components. Query painted layers in script via `hit.entity.ground?.under(hit.point)`.

## Animated Characters

The default player (`models/figure.glb`) includes `idle`, `walk`, `run`, `sprint`, `jump`, `fall`, `crouch`, `crouch_walk`, plus facial clips (`blink`, `smile`, `mouth_open`).

- Dragging a rigged model with an `idle` clip adds `Animator3D` automatically (preview via **Lit > Realtime**).
- Retarget external `.fbx`, `.bvh`, or `.glb` animations by selecting the character, dropping the file on the viewport, and clicking **Import clip** (maps bones once per skeleton; renames generic names like `mixamo.com` to the filename; edit names in `<model>.clips.hor`; drop again to remove).
- Script APIs: `animator.play("run", 150ms)`, synchronized `animator.blend` + `blend_weight`, bone-masked `animator.play_layer("Chest", "wave", 200ms)` / `stop_layer(...)` (e.g. `Eyelids`, `Mouth`, `Face`), `FootPlacement3D` (`left`/`right` overrides), `animator.look_at` / `ik_to` / `release_bone`, **root motion** (`animator.root_motion_delta`), `BoneAttachment3D` (child entity + `bone`), `Ragdoll3D` (`nodes.Figure.ragdoll.active`, `up_from_back`/`up_from_front` in `models/figure.clips.hor`), and `Footsteps3D`.
- Swap the player model by changing `Figure`'s **asset** in `prefabs/player.prefab.hor` and mapping clip names on `Locomotion3D`.

## Scripting, Scenes, and Saves

Create `scripts/Lift.hor` and attach **Lift** via **Add Component** in the Inspector:

```hidl
namespace Yard;

/// Goes up and down.
behaviour Lift(height: f32 in 0 to 10 = 2, speed: f32 in 0.1 to 5 = 1) {
    var gone: f32 = 0;
    var way: f32 = 1;

    on fixed_tick(dt) {
        if this.gone > this.height { this.way = -1; }
        if this.gone < 0 { this.way = 1; }
        let step = this.speed * this.way * dt;
        this.gone += step;
        me.position.y += step;
    }
}
```

- `me` is the entity; `this` is the behaviour; `on fixed_tick(dt)` runs at 60 Hz.
- Parameters without defaults show **Value required** in scenes or **Set at spawn** in prefabs (`spawn(prefabs.bolt, at: place, way: up)`). Bounded parameters (`in 0 to 10`) show sliders and fault on out-of-range script writes in development.
- Inspector annotations: `///` tooltips, `@group("Jump")` headings, and `@when(cond)` conditional visibility (hidden fields keep their values). See `scripts/Coin.hor` and `scripts/Gate.hor` for contacts and queries.

**Scene changes:** module-level variables persist across `change_scene`; behaviour state resets. Old scenes stay rendered until the next loads, then fade (`fade: 0s` cuts immediately). In Hex, the editor stays on your open scene while **Console** reports the active runtime scene.

```hidl
var coins = 0;

behaviour Door {
    func on_contact(contact) {
        if contact.began && player in contact.entity.tags { change_scene(scenes.cellar); }
    }
}
```

**Quitting:** `Escape` triggers `quit` (releasing mouse capture first if captured):

```hidl
on fixed_tick(dt) {
    if input.pressed(quit) { quit(); }
}
```

**Data-loss warning:** `on quit` runs on `quit()`, window close, or **Stop** with a 1-second limit, and browsers may close tabs without invoking it. Always save critical progress at checkpoints as well.

**Saving:** `save(key, value)` and `load(key)` (returns `null` if absent) support primitives, lists, maps, and structs (not entities). Hex stores saves in `.hex/save.json` (delete to reset); published games use the user profile folder; browser builds store per origin.

```hidl
struct Progress { level: int = 0, coins: int = 0 }

var progress: Progress = load("progress") ?? Progress {};

behaviour Exit {
    func on_contact(contact) {
        if contact.began && player in contact.entity.tags {
            progress = progress with { level: progress.level + 1 };
            save("progress", progress);
        }
    }
    on quit { save("progress", progress); }
}
```

## Live Editing and Debugging

Inspector edits and saved scripts hot-reload without restarting.

- Click the line gutter to toggle breakpoints (pauses physics, audio, and animation; **F5** resumes). **Debug** shows the active entity next to the call stack and selects it in Engine; add a condition such as `me.name == "Guard"` to filter entities.
- Right-click any expanded field in **Debug** (or click its row button) and choose **Break When Value Changes** to set a data breakpoint for that entity's field.
- Uncaught script errors pause by default (with line and stack; add a breakpoint in the function to capture locals next hit). Toggle **Uncaught Errors** or **Caught Errors** below breakpoints. **Ctrl+F5** runs without the debugger at full release speed.

## Publishing

Click **Publish...** above the viewport to build a self-contained folder (distribute the entire folder, not only the executable).

- **Third-party licenses:** the included character uses the MIT License (`models/figure.license.txt`, copied into `licenses/`). Place `<model>.license.txt` beside custom models to include their licenses automatically.
- **Light probes:** Hex bakes light probes before packaging (may take several minutes; progress appears in the log). Set **Lighting** to **Compute at Runtime** for fast test builds.
- **Published script errors:** failing calls are skipped and logged once with file and line (Windows: `%LOCALAPPDATA%\Horizon\logs\<game>.log`, retaining one previous run).

### Browser Builds

Select **Browser** in **Publish...** (requires the **Publish for the Browser** module). Click **Play in Browser** to test locally—opening `index.html` directly fails due to browser file-access restrictions.

- Host the entire folder over `https://` on a server supporting HTTP range requests; players need a WebGPU-capable browser.
- **No threads:** `thread func` and `par map` run synchronously on the main thread and block the frame; split heavy work across ticks.
- **No runtime terrain carving:** river beds bake at publish time; set `carves_terrain: false` on rivers added or moved by scripts at run time to avoid terrain holes.

## Troubleshooting

| Symptom | Cause |
|---|---|
| Viewport/game is black | Missing scene light or lights out of range |
| **Play** starts the wrong scene | **Play** runs the open scene; **Play Main** runs `entry_scene` in `project.hor` |
| Script does nothing | Behaviour isn't attached to an entity |
| Cut does nothing | `Cut` must be a child of its target block in the scene tree |
| Player falls through a model | Models need a `Collider3D` with `shape: mesh` (blocks have collision by default) |
