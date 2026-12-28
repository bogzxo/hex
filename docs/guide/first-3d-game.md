# Your First 3D Game

This guide goes from an empty folder to a published game. No 3D modeling is required: the walls are blocks, and the engine includes a player character.

## Create the Project

1. Select **File > New Project...**.
2. Enter a name. This guide uses `Yard`.
3. Click **3D Game** and press Enter.

Hex opens the scene `scenes/Main.scene.hor`: a yard with walls, stairs, five coins and a gate.

Press **F5** or click **Play**. Click the game to capture the mouse.

| Key | Action |
|---|---|
| W A S D | Walk |
| Mouse | Look around |
| Space | Jump |
| Shift | Sprint |
| Ctrl or C | Crouch |
| V | Toggle first and third person |

When all five coins are collected, the gate opens. F5 in Hex stops the game.

## Navigate the Viewport

| Input | Action |
|---|---|
| Right mouse button + drag | Look around |
| Right mouse button + W A S D | Fly. E moves up, Q down, Shift is faster |
| Middle mouse button + drag | Pan |
| Alt + left mouse button + drag | Orbit around the selection |
| F | Frame the selection |
| Numpad 1, 3, 7 | Front, side and top view |

Click an entity to select it. Ctrl+click adds it to the selection, and Shift+drag selects everything in a rectangle.

## Move, Rotate and Scale

| Key | Tool |
|---|---|
| W | Move |
| E | Rotate |
| R | Scale |
| T | Resize the sides of a block |

Drag the colored handles: red is x, green is y (up), blue is z.

- Entities snap to a grid, 0.25 m by default. **G** changes the grid size.
- Entities also snap to neighbors. An outline shows the neighbor.
- Hold **V** for vertex snapping. Drag a corner of one entity to the corner of another.
- **End** snaps the selection to the ground or the surface below it. Several entities are snapped individually.
- Hold **Ctrl** while dragging to turn off snapping.
- Hold **Alt+Shift** while dragging a handle of the Move tool to create a copy.
- **X** switches the gizmo between local and world space.
- Type a number while dragging to enter an exact distance, angle or size. **Enter** or releasing the mouse button confirms it.
- **Ctrl+Shift+D** repeats the last duplication with the same offset, for example for a row of pillars.

When several entities are selected, **Arrange** above the viewport aligns them with the last selected one, distributes them evenly or groups them.

To apply a texture, drag it from the assets onto an entity. Matching textures in the same folder are applied too, for example `brick_basecolor.png`, `brick_normal.png` and `brick_orm.png`.

You can also enter all values in the Inspector on the right. Ctrl+Z undoes any change.

For several selected entities, the Inspector shows their common fields. Entering a value sets it for all of them. Dragging a number changes each value by the same amount, so differences are kept. A dash means that the values differ.

## Build a Room

1. Open the menu for new entities above the scene tree and select **Room** under **Block**, or type `room`. The room is placed on the ground in the center of the viewport.
2. Press **T** and drag its sides to resize it.
3. Keep the room selected and select **Cut** in the same menu. A cut removes its shape from its parent block. Here, it creates a door in the front wall.
4. Move the cut along the wall, or duplicate it with Ctrl+D to add a window.

Blocks have collisions by default. Their color is `material` in the Inspector.

**Block Presets** in the same menu has complete layouts, for example **Two Floors with Stairs**. Each wall and floor in them is a separate block.

### Several Floors

- **Floor with Hole** has an opening for stairs. With **T**, you can also resize the opening.
- Stairs are solid down to the ground. Turn on `open_below` in the Inspector to leave the space below free, for example for stacked flights.
- Rooms can have openings in the floor and ceiling: `opening_floor` and `opening_ceiling`. The values are the offset from the center, the distance from the front wall, the width and the depth.

## Lighting

Without a light, a scene is black in the game. The sun button above the viewport selects lighting that is only used while editing. The game always uses the lights of the scene:

- `DirectionalLight3D` is the sun. Only its rotation matters, not its position.
- `OmniLight3D` emits light in all directions, `SpotLight3D` in a cone.
- `Environment3D` contains the sky, weather and post-processing.
- `LightProbeVolume3D` adds bounced light inside its box. The yard has one. Make it slightly larger than your room.

A scene has one sun and one environment, and any number of other lights.

The `quality` of the `Environment3D` controls the GPU load. The default `auto` selects a level for the GPU and is recommended for most games. The levels are:

- `performance` is for low-end and integrated GPUs. It renders at two thirds of the resolution and upscales, reduces grass, and turns off light probes and screen-space reflections.
- `balanced` is the default for most GPUs.
- `quality` has more detailed distant meshes, sharper shadows and textures, and uses up to twice the memory for them. `auto` selects it for GPUs with 16 GB or more.
- `cinematic` is for screenshots and videos that don't have to run in real time. `auto` never selects it.

Shadows, textures, grass, light probes and reflections each have a field that overrides the level.

## Fire and Smoke

**Fire and Smoke** in the menu for new entities has fire, smoke, sparks and dust. To see them in the viewport, turn on **Realtime** in the **Lit** menu above it. Each one is a `ParticleEmitter3D` with these fields in the Inspector:

- `rate` is the number of particles per second, `lifetime` their lifetime in seconds. `max_particles` must be at least `rate` × `lifetime`, otherwise particles are missing.
- `collision` defines what happens when particles reach the ground. They only collide with static colliders.
- `lit: 1` applies the surrounding light, for smoke and dust. Fire and sparks use `lit: 0` and glow with `start_emissive_strength`.
- `follows_camera` keeps the emitter around the camera, for example for dust or leaves in the whole scene. Its position is then relative to the camera.

## Environment, Weather and Camera

The **Environment** tab next to the Inspector contains the settings of the whole scene, regardless of the selection: weather, wind, fog, sun, sky, exposure, color grading and lens. Changes are applied to the viewport and the running game immediately.

- **Presets** contains complete environments, from a clear morning to a storm. Hover over one to preview it, click it to apply it.
- **Weather** ranges from a clear day to a storm and controls wind, clouds, rain and thunder together. Below 0 °C, it snows.
- **Look** has presets for color grading. To use your own, select a `.cube` file as the **LUT** under **Color Grading**.
- The bottom line shows the script code for the last change, for example `environment.fog.density = 0.02;`. Click it to copy. The context menu of a field can also copy the code for a scene, and has **Reset to Default**.

**Save** next to the presets saves the environment of the scene to a file, for example `environments/after_the_rain.environment.hor`. A script can blend to it:

```hidl
environment.blend_to(environments.after_the_rain, 20s);
```

- After you click a preset, the bottom line of the tab shows this call. If you copy it for a preset included with Hex, the file is added to the project.
- A preset only changes the values in its file. It can extend another preset: `environment Dusk: environments.after_the_rain { time_of_day: 19 }`.
- Values that a script sets during the blend are kept.

Except for the sun and the lens, all of these settings are in the component `Environment3D`, with one block per group:

```hidl
Environment3D environment {
    wind: { strength: 0.3 },
    weather: { clouds: 0.9, rain: 0.6 },
    fog: { density: 0.01 },
},
```

- `wind.strength` ranges from 0 to 1, which is a gale of 17 m/s. Wind includes gusts, so 0.3 is already a windy day. `wind.direction` is the direction it blows towards, in degrees. Wind moves plants and smoke, and pushes light bodies in the open.
- `weather.rain` and `weather.snow` range from 0 to 1. They fall around the camera.
- Rain makes the ground wet. It dries faster in warm air and wind. `weather.dry_time` is the drying time in seconds. Wet ground is slippery.
- Snow melts when `weather.temperature` is above 0.
- Clouds and rain desaturate and cool the colors. `grading.storm_response` controls how much, 0 turns it off.

Areas such as cellars, caves or misty valleys can have their own fog and colors. **Local Fog and Color** in the menu for new entities has presets. Each one is an `EnvironmentVolume3D` with a `Collider3D` for its shape and a preset file:

```hidl
entity Cellar {
    position: (0, -4, 0),
    EnvironmentVolume3D volume { preset: "environments/dark_cellar.environment.hor", blend: 1.5 },
    Collider3D shape { shape: box, size: (10, 4, 10), offset: (0, 2, 0), sensor: true },
}
```

- Only the fog, exposure, bloom and color grading of the preset are used. Wind, weather and time are the same in the whole scene.
- `blend` is the fade distance around the shape in meters. When the volume is selected, the viewport shows it as a second box.
- The volume applies when the camera is inside. To preview it, fly into the volume in the viewport.
- Where volumes overlap, a higher `priority` overrides a lower one.

## Physics

Add a `RigidBody3D` to a block or model to make it fall, roll and react to pushes. Its mass is calculated from its size and the `surface` of its collider, for example stone, wood or metal. If `surface` is `auto`, Hex uses the names of its material and textures. Unknown surfaces have the density of wood.

- By default, a crate of 1 m is solid wood and weighs more than 500 kg, too much for a player to push. `hollow` is the fraction of air, so `hollow: 0.85` makes a crate that can be pushed.
- `mass` sets the mass in kilograms directly. If empty, it is calculated. `friction` works the same way.
- `push_force` of the player's `CharacterBody3D` is their pushing force in newtons. 600 moves about 90 kg on dry stone, and more on ice.
- `wind` of the `RigidBody3D` is the influence of the wind. Use 0 for objects indoors.

## Water

**Lake** and **Pool** in the menu for new entities create a `Water3D`. The entity is at the center of the surface, and the water extends down from there. Drag its sides and bottom to resize it until the shore hides its edges.

- Waves depend on the wind of the environment and the size of the water: a large lake has higher waves than a pond. `waves` scales them, 0 turns them off.
- `visibility` is the visibility under water in meters, `color` the color of deep water.
- If the camera or the `AudioListener3D` is under water, all sounds are muffled except those on the `interface` bus. Sounds on the other side of the surface are quiet.

**Brook** creates a `Path3D`, which is a line of points, and a `River3D`, which flows along it from the first point to the last. Drag a point to move it, drag between two points to add one, and drag a bank to change the width there. Adding a `River3D` to an entity also adds a `Path3D`.

- `width` of the path is its width in meters. `widths` sets it for each point. Dragging a bank changes `widths`.
- `speed` is the speed at the center in m/s, where the river is as wide as `width`. It is slower at the banks. Floating objects are carried along.
- `rise` is the rise of the water level in meters after minutes of maximum rain.

A `Path3D` without a river can be used for movement, for example for a patrol or a platform. `closed` connects its last point to the first. In scripts, `position_at(distance)` returns a position on the path, and `distance_at(position)` the distance of its nearest point from the start.

## Import a Model

Drag a `.glb` file from the file manager into the viewport. Hex copies it to the `models` folder of the project and adds it to the scene. Textures and sounds are imported the same way. `.gltf` and `.obj` files include their textures. You can also copy files to the project folder yourself. They appear under **Assets** with a thumbnail. Files over 32 MB get a thumbnail once they are used in a scene. Drag an asset into the viewport to place it on the surface under the pointer.

A `.glb` file that only contains animations isn't a model. Its card shows the duration, and the **Animations** filter lists all of them. To play one, select a character in the scene and drag the card into the viewport.

One unit is one meter. A model made in centimeters is 100 times too large. In this case, the **Console** shows a message, and a **Scale** of 0.01 fixes it.

Models include their own materials. To change them, add a `Material3D`, which starts with the values of the model. Each one you add is for the next material of the model, selected by its **slot**. For trees, the first one is often the bark, the second one the leaves. **translucency** is how much light shines through leaves. If the file doesn't contain it, Hex estimates it. Materials with hair, lash, brow, beard or fur in their name have none, because backlit hair would look gray.

Plants move in the wind of the scene's environment, in the game and, with **Realtime** in the **Lit** menu, in the viewport. Models that aren't from a plant library don't move by default. Set **wind** of the `Mesh3D` to grass, bush or tree.

The card of a model shows its number of textures. Click it to list them. The **Textures** filter lists the textures of all models.

## Add Grass

1. Select `PlantField3D` in the menu for new entities and place it on the ground. Grass grows inside its box, defined by **size** in the Inspector, on static objects with a collider, except on steep slopes. On a terrain, it only grows on the base layer and not on painted paths, as set by **grows_on**. Select `any` to include blocks and other objects.
2. Press **T**. For a plant field, this tool is a brush. Its options are at the top left of the viewport.
3. Paint with the left mouse button. **Blades** paints grass, with **Density** as its amount. **Height** paints the height of the blades. **Ctrl** removes grass or restores it. **[** and **]** change the brush size. Clicking outside the field extends it to that point.

Each stroke is one undo step. **painted** in the Inspector shows the painted area. Click it to clear the painting.

## Sculpt Terrain

1. Select a size under **Terrain** in the menu for new entities. **Small Terrain** is 128 m wide, **Medium Terrain** 256 m, **Large Terrain** 512 m. The terrain starts flat, with grass and collisions.
2. The brush is active after that. Later, press **T** to select it. Under **Sculpt**, the panel at the top left of the viewport has the tools **Raise**, **Lower**, **Smooth**, **Flatten** and **Roughen**.
3. Hold the left mouse button to sculpt. The terrain keeps changing while you hold it, even if the pointer doesn't move. **Ctrl** inverts the tool and **Shift** smooths. **[** and **]** change the brush size, also during a stroke.
4. **Strength** is the speed, **Edge** the falloff of the brush: soft, round or hard. **Flatten** uses the height where the stroke starts, for example for roads or building sites.

Each stroke is one undo step, and the terrain is saved with the scene. The heights are stored in a folder, for example `terrain/Main_Terrain`, which is set in `heights` of the `Terrain3D`. Each file contains 256 × 256 heights and can be opened in image editors. Flat areas have no file. Copies of the entity use the same terrain.

**size** in the Inspector is the size of the terrain. If you reduce it, the heights outside are kept. **cell** is the distance between two heights, 0.5 m by default. The next section covers the layers on the terrain.

## Paint the Ground

`Terrain3D` blends up to four layers on one mesh, for example gravel, cobbles and grass.

1. Select the floor and add a `Terrain3D` with **+ Add Component**. It includes two layers: earth as the base, and grass with **paint** set to `red`. Red, green and blue are the colors of the layers in the mask, not on the ground.
2. Set the textures of each `TerrainLayer3D`: **base_color_map**, **normal_map**, **orm_map** and **height_map**. With height maps, grass fills the joints between cobbles first. **tile_size** is the size of one texture repeat in meters.
3. For a third material, add another `TerrainLayer3D` and set its **paint** to `green`.
4. Press **T** and select the layer in the panel at the top left of the viewport, for a sculpted terrain under **Paint**. Then paint. **Ctrl** restores the base, and **[** and **]** change the brush size.

The painted mask is an image in the `paint` folder of the project and is saved with the scene. You can also edit it in another program. If the floor also has a `PlantField3D`, the panel shows both.

Footsteps use the sound of the layer below the foot. `prefabs/player.prefab.hor` has a `Footsteps3D` with the sound for hard floors, and two alternating `FootstepSound3D` each for grass, gravel and wood. The **surface** of a `FootstepSound3D` is the surface type it applies to. Colliders, materials, blocks and painted layers have the same field. If it is `auto`, words in the name of the layer, entity or material are used, so a block named `WoodBridge` is wood. To use your own sounds, replace the files in `audio/steps` or add a `FootstepSound3D` for another surface type.

In scripts, `hit.entity.ground?.under(hit.point)` returns the layer, for example for its `name`.

## Animated Characters

The player model is `models/figure.glb`, a woman in a leather jacket, jeans and boots, with a skeleton and the clips `idle`, `walk`, `run`, `sprint`, `jump`, `fall`, `crouch` and `crouch_walk`. The clips `blink`, `smile` and `mouth_open` only animate her face. All models with a skeleton work the same way:

- `Animator3D` plays a clip. It is added automatically when you drag a model with a skeleton and a clip named idle into the scene. **clip** in the Inspector lists the clips of the model.
- To play the clip of the selected character in the viewport, turn on **Realtime** in the **Lit** menu.
- To use a clip from another file, select the character and drop an `.fbx`, `.bvh` or `.glb` file on the viewport. The clip is previewed immediately, and **Import clip** adds it to the model. Only the animations are read from the file. If Hex can't match the bones by name, it asks for them, once per skeleton. If the file has bones that your character doesn't have, the panel lists them. Drop the same file again to remove the clip.
- Imported clips keep their name. If it is generic, for example `mixamo.com`, the file name is used. To rename a clip, change `name` in the `.clips.hor` file next to the model.
- `animator.play("run", 150ms)` blends to another clip within 150 ms. `animator.blend = "run"` blends a second clip with the first, weighted by `blend_weight`, and keeps both in step.
- `animator.play_layer("Chest", "wave", 200ms)` only animates a bone and its children, while the rest of the body continues walking. The script of the player uses this to play `blink` on the bone `Eyelids`. `animator.play_layer("Mouth", "smile", 300ms, true)` makes her smile until `animator.stop_layer("Mouth", 300ms)`. The bone `Face` contains the whole face, for example for `animator.play_layer("Face", "talk", 200ms)`. While that clip plays, it also controls the eyelids.
- `FootPlacement3D` next to the animator places the feet on stairs and slopes. It finds the feet by common names. For other names, select the bones as **left** and **right**.
- `animator.look_at("Head", place)` turns the head towards a position, and `animator.ik_to("RightHand", place)` moves a hand there. `animator.release_bone("Head")` ends it.
- Clips that move away from their start stay at their entity if **root motion** is on. A script then moves the body by `animator.root_motion_delta`.
- `BoneAttachment3D` attaches an entity to a bone, for example a lamp to a hand. Make the entity a child of the character and select the **bone**.
- `Ragdoll3D` next to the animator turns the character into a falling ragdoll. The player already has one: `nodes.Figure.ragdoll.active = true` starts it, and `false` makes the character get up with the clip `up_from_back` or `up_from_front`. Both are in `animations`, and `models/figure.clips.hor` defines how they are imported.
- `Footsteps3D` on the parent entity plays a sound whenever a foot touches the ground, with any clip.

To use your own player model, open `prefabs/player.prefab.hor` and select its file as the **asset** of `Figure`. If its clips have other names, select them in the `Locomotion3D` of the player.

## Write a Script

Scripts are behaviors attached to entities. This one moves an entity up and down. Save it as `scripts/Lift.hor`:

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

Select a block in the scene, click **+ Add Component** in the Inspector and select **Lift**. The parameters `height` and `speed` appear as fields.

Parameters without a default require a value. The Inspector marks them with **Value required**. In a prefab, they are marked with **Set at spawn**, because `spawn(prefabs.bolt, at: place, way: up)` can set them for each instance.

- `me` is the entity, `this` the behavior.
- `fixed_tick` runs 60 times per second. `dt` is the time since the last tick.
- A range after the type, for example `speed: f32 in 0 to 9 = 1.5`, limits the values. The Inspector shows a slider for it. If a script sets a value outside the range, the game stops with an error.
- A `///` comment above a parameter is its tooltip in the Inspector.
- `@group("Jump")` starts a group with a heading. It ends at the next `@group`.
- `@when(jumps)` only shows a parameter while `jumps` is true. Conditions such as `@when(kind == ranged && !jumps)` are supported. Hidden parameters keep their value, and the game uses it.

For more examples, see `scripts/Coin.hor` for contacts and `scripts/Gate.hor` for counting the remaining coins.

## Change Scenes

Menus, levels and interiors are separate scenes. Scripts change scenes by name:

```hidl
var coins = 0;

behaviour Door {
    func on_contact(contact) {
        if contact.began && player in contact.entity.tags { change_scene(scenes.cellar); }
    }
}
```

`scenes.cellar` is the file `cellar.scene.hor`. Completion lists all scenes. Changing the scene removes everything in the old one, including waiting scripts. Variables at file level, here `coins`, are kept for the whole game. Variables inside a behavior are reset with each scene.

The old scene stays visible while the new one loads, then it fades. `change_scene(scenes.cellar, fade: 0s)` changes without a fade, for example to restart a level.

While you play in Hex, the open scene doesn't change when the game changes scenes. The Console shows the current scene of the game. Your edits are applied to the game when it is in the open scene.

`quit()` ends the game. **Escape** is assigned to the action `quit`, so a menu only requires this:

```hidl
on fixed_tick(dt) {
    if input.pressed(quit) { quit(); }
}
```

If the mouse is captured, Escape releases it first. Press it again to end the game. Clicking the game captures the mouse again.

`on quit` runs when the game ends through `quit()`, the window's close button or **Stop** in Hex. Use it to save. It has a limit of one second. Browsers can close a page without calling it, so also save at important points in the game.

## Save Progress

`save` stores a value under a name, and `load` returns it on the next start:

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

`load` returns `null` if nothing has been saved. The value after `??` is used in this case. Numbers, text, lists, maps and structs can be saved, entities can't.

Games started in Hex store this data in `.hex/save.json` of the project. Delete the file to start over. Published games store it in the user's folder, and in browsers it is stored per address.

## Edit While Playing

You can change values in the Inspector or edit scripts while the game runs. When you save, the changes are applied without a restart.

Click next to a line number to set a breakpoint. When the game reaches that line, it pauses, including physics, sound and animations, and values are shown next to the code. F5 continues.

If several entities use the same script, **Debug** shows the current one next to the call stack, and the Engine workspace selects it. To only pause for one entity, click the breakpoint in **Debug** and enter a condition, for example `me.name == "Guard"`.

To find out what changes a value, pause the game, expand the value in **Debug**, for example `position` in `me`, right-click the field and select **Break When Value Changes**. The button at the end of its row does the same. The game then pauses whenever a script changes this value of this entity.

The game also pauses at script errors. Without a breakpoint, scripts run at full speed, so Debug only shows the line and the call stack, not the variables. With a breakpoint in the function, variables are available the next time. To turn this off, clear **Uncaught Errors** below the breakpoints. **Caught Errors** also pauses at errors that the script handles. Ctrl+F5 starts the game without the debugger, as fast as a published game.

## Publish the Game

**Publish...** above the viewport creates a folder with the game and everything it requires, so nothing has to be installed. Share the whole folder, not only the executable.

The player character is under the MIT License, which must be included with the game. Its text is in `models/figure.license.txt` and is copied to the `licenses` folder of the published game. To include the license of your own model, put it next to the model with the same name and the extension `.license.txt`.

If a scene has light probes, Hex bakes their lighting first, so that players don't see dark rooms brighten over time. This can take several minutes. The log shows the remaining time. For a quick test, set **Lighting** to **Compute at Runtime**.

Script errors don't end a published game. The failing call is skipped, and each error is logged once with its file and line. On Windows, the log is in `%LOCALAPPDATA%\Horizon\logs` in a file with the name of the game. The log of the previous start is kept as well. Ask for this file when someone reports a problem.

### Publish for Browsers

Select **Browser** as the platform in **Publish...** to create a folder for a web server. **Play in Browser** opens the game on your machine. Opening `index.html` directly doesn't work, because browsers don't allow such a page to load other files.

To publish the game, upload the whole folder to a web server. The address must start with `https://`, and the server must support range requests, which most web servers do by default. Players require a browser with WebGPU.

Browsers don't support threads. `thread func` and `par map` return the same results there, but block the game while they run. Split long tasks into smaller parts to avoid freezes.

Browsers also can't carve terrain at run time. Published games include the beds of rivers in their scenes. If a script adds or moves a river later, the terrain below it can have a hole. Use `carves_terrain: false` for such a river.

## Troubleshooting

| Problem | Cause |
|---|---|
| The game is black | The scene has no light, or its lights are too far away |
| Play starts another scene | **Play** starts the open scene, **Play Main** the `entry_scene` of `project.hor` |
| A script has no effect | It isn't attached to an entity |
| A cut has no effect | It must be a child of a block in the scene tree |
| The player falls through a model | Models require a `Collider3D` with the shape `mesh`. Blocks have one by default |
