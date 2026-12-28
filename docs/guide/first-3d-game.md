# Your first 3D game

From an empty folder to a game you can send to somebody. Nothing has to be modelled first: the walls are made of blocks, and the player comes with the engine.

## Make the project

1. Choose **New Project...** in the menu **File**.
2. Type a name. This guide uses `Yard`.
3. Click the card **3D Game** and press Enter.

Hex opens the scene `scenes/Main.scene.hor`: a yard with walls, steps, five coins and a gate.

Press **F5**, or **Play**. Click into the game so that it gets the mouse.

| Key | What it does |
|---|---|
| W A S D | Walk |
| Mouse | Look |
| Space | Jump |
| Shift | Sprint |
| Ctrl or C | Crouch |
| V | See through the character's eyes, or from behind |

Collect all five coins and the gate sinks into the ground. F5 in Hex stops the game.

## Look around in the scene

| What you do | What the view does |
|---|---|
| Hold the right mouse button and move | Looks around |
| Hold the right button and press W A S D | Flies, E goes up, Q goes down, Shift is faster |
| Drag with the middle button | Moves sideways |
| Alt and drag with the left button | Goes round what is chosen |
| F | Goes to what is chosen |
| 1, 3 and 7 on the number pad | From the front, from the side, from above |

A click chooses something. With Ctrl held it is added to what is chosen, and Shift with a drag draws a frame around several things.

## Move, turn and scale

| Key | Tool |
|---|---|
| W | Move |
| E | Turn |
| R | Scale |
| T | Pull the sides of a block |

Drag the coloured handles. Red is x, green is y, which is up, and blue is z.

- Things move in steps, 0.25 m at first. **G** changes the steps.
- They also stop where they meet a neighbour. A box around the neighbour shows what they have met.
- Hold **V** for vertex snapping. Take a thing by one of its corners and drag it onto the corner of another one.
- **End** snaps the selection to the floor, or to whatever else is below it. Of several things each one goes down by itself.
- Hold **Ctrl** while you drag to move without snapping.
- Hold **Alt** and **Shift** while you drag a handle of **W** and a copy goes along, the original stays.
- **X** changes the orientation of the gizmo between local and world.
- Type a number while you drag, and it goes exactly that far, turns by so many degrees, or gets so wide. **Enter** or letting go of the button ends it.
- **Ctrl+Shift+D** makes one more copy, as far away again as the last one, which is quick for a row of pillars.

**Arrange** stands over the viewport while several things are selected, and has what is done to them at once. They can be aligned with the one you chose last, distributed with the same gap between them, or put into a group that moves as one.

To give something a surface, drag a texture from the assets onto it. The textures that belong to it come along if they lie beside it and are named alike, such as `brick_basecolor.png`, `brick_normal.png` and `brick_orm.png`.

Every number can also be typed into the Inspector on the right. Ctrl+Z takes back whatever you did.

With several things chosen the Inspector shows the fields that all of them have. What you type goes into every one. A number you pull changes by the same amount in each, so lamps at different heights keep their steps. A dash means that their values differ, and it stays that way until you type one.

## Build a room

1. Open the menu for new entities above the scene tree and choose **Room** under **One block**, or type `room`. It stands on the ground in the middle of the viewport.
2. Press **T** and pull its sides until it has the size you want.
3. Keep the room chosen and choose **Cut** in the same menu. A cut takes its shape out of the block it belongs to, here it makes a door in the front wall.
4. Move the cut along the wall, or duplicate it with Ctrl+D for a window.

Blocks can be walked on and bumped into without any more work. Their colour is `material` in the Inspector.

Under **Several blocks to start with** the menu has whole starting points, **Two floors with stairs** for example. Each wall and floor of them is a block of its own.

### More than one floor

- **Floor with hole** leaves room for the way up. With **T** the sides of the hole can be pulled like those of the floor.
- Stairs are solid down to the ground. Tick `open_below` in the Inspector and each step is only a slab, so you can walk under them and put a second flight above the first.
- A room can have holes in its floor and ceiling too, `opening_floor` and `opening_ceiling`. The numbers are the middle of the hole from the middle of the room, its distance from the front wall, its width and its depth.

## Light

A scene without a light is black in the game. The button with the sun over the viewport has a day and an evening to work in, which only Hex shows. The game always has the scene's own light:

- `DirectionalLight3D` is the sun. Where it stands doesn't matter, only how it is turned.
- `OmniLight3D` is a lamp that shines to all sides, `SpotLight3D` a cone.
- `Environment3D` is the sky, the weather and the post-processing of the whole frame.
- `LightProbeVolume3D` is a box in which walls and floors light each other. The yard has one. Make it a little larger than your room.

There is one sun and one environment for a scene, and as many lamps as you like.

How much of the GPU rendering may use is the **quality** of the `Environment3D`. With `auto` the game takes what suits the GPU it runs on, and that is the right choice for nearly every game. Otherwise there are four values:

- `performance` is for small and integrated GPUs. The game is rendered at two thirds of its resolution and upscaled, grass is thinner, light probes and screen-space reflections are off.
- `balanced` is what most cards begin with.
- `quality` has finer meshes from far away, sharper shadows and textures, and takes up to twice the memory for them. `auto` takes it for cards with 16 GB or more.
- `cinematic` is for screenshots and films that may take their time. `auto` never takes it.

Shadows, textures, grass, light probes and reflections have a field each for the case that one of them should be better or cheaper than the rest.

## Fire and smoke

The menu for new entities has fire, smoke, sparks and dust under **Fire and smoke**. The viewport shows them as long as **Realtime** is on, in the menu **Lit** over it. Each is a `ParticleEmitter3D` that you change in the Inspector:

- `rate` is how many are born in a second and `lifetime` how long each lives. `max_particles` has to be at least as much as both multiplied, or there is no room for all of them.
- `collision` says what becomes of them on the ground. They land on whatever has a collider and stands still.
- `lit: 1` takes the light around them, for smoke and dust. Fire and sparks have `lit: 0` and glow by `start_emissive_strength`.
- `follows_camera` keeps them around whoever looks, for dust or leaves in the air of the whole scene. Their height is counted from the camera then.

## Weather, light and the look of the camera

The tab **Environment** beside the Inspector has all that is around a scene in one place, whatever is chosen: weather, wind, fog, sun, sky, exposure, color grading and the lens of the camera. The viewport shows each change at once, and so does a running game.

- **Presets** at the top are whole environments, from a clear morning to a storm. The viewport shows one while the pointer rests on it, and a click gives it to the scene.
- **Weather** goes from a clear day to a storm. It moves wind, clouds, rain and thunder together. Below 0 °C it snows.
- **Look** has some ways to grade the colors to begin with. For one of your own, choose a `.cube` file as the **LUT** under **Color grading**.
- The line at the bottom is what a script writes for what you changed last, such as `environment.fog.density = 0.02;`. A click copies it. A right click on a field also has the line for a scene, and **Reset to Default**.

**Save preset** makes a file of the environment that the scene has, such as `environments/after_the_rain.environment.hor`. A script goes over to it in a time of its choice:

```hidl
environment.blend_to(environments.after_the_rain, 20s);
```

- The line at the bottom of the tab is this one after a click on a preset. Copying it for a preset that comes with Hex puts the file into the project.
- A preset changes only what its file says, and it can build on another one: `environment Dusk: environments.after_the_rain { time_of_day: 19 }`.
- A value that a script sets on the way stays as the script has set it.

All of it but the sun and the lens is one component, `Environment3D`, with a block for each group:

```hidl
Environment3D environment {
    wind: { strength: 0.3 },
    weather: { clouds: 0.9, rain: 0.6 },
    fog: { density: 0.01 },
},
```

- `wind.strength` goes from 0 to 1, a gale of 17 metres a second. It comes in gusts, so 0.3 is already a windy day. `wind.direction` is where it blows to, in degrees. Plants sway in it, smoke drifts, and light things that lie in the open are pushed.
- `weather.rain` and `weather.snow` go from 0 to 1. They fall around the camera, wherever the player goes.
- The ground gets wet while it rains and dries afterwards, sooner in warm air and wind. `weather.dry_time` is how many seconds that takes. A wet floor is slippery.
- Snow melts when `weather.temperature` is above 0.
- Clouds and rain also make the colors duller and cooler. `grading.storm_response` is how much, and 0 leaves the colors alone.

A cellar, a cave or a hollow with mist can have fog and colors of its own. **Fog and colors of one place** in the menu for new entities has some to begin with. Each is an `EnvironmentVolume3D` with a `Collider3D` beside it that has its shape, and with a preset in a file:

```hidl
entity Cellar {
    position: (0, -4, 0),
    EnvironmentVolume3D volume { preset: "environments/dark_cellar.environment.hor", blend: 1.5 },
    Collider3D shape { shape: box, size: (10, 4, 10), offset: (0, 2, 0), sensor: true },
}
```

- Of the preset, fog, exposure, bloom and color grading count in there. Wind, weather and time are the same everywhere.
- `blend` is how many metres around the shape it fades in. The viewport shows that as a second box while the volume is chosen.
- What counts is where the camera is. Fly into the volume in the viewport to see it.
- Where two volumes overlap, the one with the higher `priority` lies over the other.

## What falls and what can be pushed

Give a block or a model a `RigidBody3D` and it falls, rolls and can be pushed. How heavy it is follows from its size and from `surface` of its collider, stone, wood or metal for example. While `surface` is `auto`, Hex goes by the names of its material and textures, and what tells nothing weighs as much as wood.

- A crate of one metre is a full block of wood to begin with, more than half a ton, and no player moves that. `hollow` says how much of it is empty, so `hollow: 0.85` makes a crate of it that can be pushed.
- `mass` sets the kilograms yourself. As long as it is empty, the Inspector leaves it to size and material, and `friction` is the same.
- `push_force` of the player's `CharacterBody3D` is how strongly they push, in newtons. 600 moves about 90 kilograms over dry stone, and more over ice.
- `wind` of the `RigidBody3D` is how much of the wind it feels, 0 for things that stand in a house.

## A lake

**Lake** and **Pool** in the menu for new entities make a `Water3D`. The entity stands on the middle of the surface, and the water reaches down from there. Pull at its sides and at its bottom to make it larger, until the shore hides its edge.

- Its waves come from the wind of the environment and from its size, so a large lake has higher ones than a pond. `waves` makes them higher or lower, and 0 leaves it still.
- `visibility` is how many metres one can see into it, and `color` that of deep water.
- Whoever has the camera or the `AudioListener3D` below the surface hears everything dull, except what is on the bus `interface`. A sound on the other side of the surface is quiet.

**Brook** makes a `Path3D`, a line of points, and a `River3D`, the water that flows along it from the first point to the last. Pull a point to move it, pull between two points to get a new one, and pull a bank to make the river wider or narrower there. A `River3D` that you add to an entity yourself brings its `Path3D` along.

- `width` of the path is how many metres it is wide. `widths` says it for each point, also in metres, and is what a bank writes that you pull.
- `speed` is how fast it flows in the middle, in metres a second, where it is as wide as `width`. It is slower at the banks and carries along whatever floats.
- `rise` is how many metres it rises after five minutes of the strongest rain.

A `Path3D` without a river is a line for whatever moves in the scene, such as a patrol or a platform. With `closed` it goes on from its last point to its first one. A script gets a place on it with `position_at(distance)`, and with `distance_at(position)` how far along it the nearest place is.

## Put in a model

Drag a `.glb` file from the Explorer or the Finder into the viewport. Hex copies it into the folder `models` of the project and puts it into the scene. Textures and sounds get into the project the same way, and `.gltf` and `.obj` files bring their textures along. You can also copy files into the project's folder yourself. They appear under **Assets** after a moment, with a thumbnail. A file of more than 32 MB gets its thumbnail once it is in a scene. Drag it from there into the viewport, and it stands on whatever is under the pointer.

A `.glb` file that has only animations is no model, so its card says how long the animation is, and the filter **Animations** shows all of them. Choose a character in the scene and drag the card into the viewport, and it plays on that character.

One unit is one metre. A model made in centimetres comes out a hundred times too large. The **Console** tab says so, and a **Scale** of 0.01 puts it right.

The model brings its own materials. Add a `Material3D` to change them: it begins with the values of the model. Each one you add is for the next material of the model, and its **slot** says which. A tree often has its bark first and its leaves second. How much sunlight comes through leaves is their **translucency**. Hex guesses it from the model when the file doesn't say it. A material with hair, lash, brow, beard or fur in its name gets none then, because hair with light behind it turns grey.

Plants sway in the wind, in the game and in the viewport while **Realtime** is on in the menu **Lit** over it. The wind is that of the scene's environment.

The card of a model in Assets has the number of its textures. A click on it shows them behind the card, and **Textures** shows those of all models.

A model that isn't a plant from a library stands still at first. Choose grass, bush or tree as the **wind** of its `Mesh3D`.

## Let grass grow

1. Create a `PlantField3D` in the menu for new entities and put it on the ground. Grass grows inside its box, whose size is the **size** in the Inspector, on everything that stands still and has a collider. Where it is too steep nothing grows. In a scene with a terrain it keeps to the base layer and off painted paths, as **grows_on** says. Choose `any` there for grass on blocks and other things too.
2. Press **T**. While the field is chosen this tool is a brush, and its panel is at the top left of the view.
3. Paint with the left button. **Density** is how much grass there is, **Height** how tall it is. **Ctrl** takes grass away or lets it grow again. **[** and **]** make the brush smaller and larger. A click beside the field makes it larger, up to that place.

A stroke is one step of undo. **painted** in the Inspector says how much is painted, and a click on it can clear it all.

## Sculpt terrain

1. Create a terrain in the menu for new entities, under **Terrain**. A yard is 128 metres wide, a valley 256 and a region 512. It begins flat, with grass on it, and things stand on it from the start.
2. The brush is in your hand already, and **T** takes it again later. Its panel at the top left of the view has the tools **Raise**, **Lower**, **Smooth**, **Flatten** and **Roughen**.
3. Hold the left button. The terrain rises for as long as you hold it, also while the pointer stands still. **Ctrl** does the opposite and **Shift** smooths. **[** and **]** change the size of the brush, also in the middle of a stroke.
4. **Strength** is how fast it goes and **Edge** how the brush ends, soft, round or hard. **Flatten** brings the terrain to the height where the stroke begins, for a road or the floor of a house.

A stroke is one step of undo, and the scene and the terrain are saved together. The heights lie in a folder of their own, such as `terrain/Main_Terrain`, which stands in the `heights` of the `Terrain3D`. Each file in there is a square of 256 heights that image programs can open, and only what isn't flat has a file. A copy of the entity shows the same terrain.

**size** in the Inspector is how large the terrain is, and what lies outside is kept for when you make it larger again. **cell** is how far apart the heights are, half a metre at first. The earth and the grass on it are layers, which the next part paints.

## Paint the ground

A yard has gravel, cobbles and grass on one floor. `Terrain3D` lays up to four such layers over one mesh.

1. Choose the floor and add `Terrain3D` with **+ Add Component**. It comes with two layers, an earth that lies everywhere and a grass to paint, whose **paint** is `red`. Red, green and blue are only names, for the colours that the layers have in the mask.
2. Give each `TerrainLayer3D` its textures: **base_color_map**, **normal_map**, **orm_map** and **height_map**. With heights the grass fills the joints between the cobbles first. **metres** says how large the textures lie on the floor.
3. Add another `TerrainLayer3D` for a third material and choose `green` as its **paint**.
4. Press **T** and paint. The panel at the top left of the view lets you choose the layer. **Ctrl** brings the base back, and **[** and **]** make the brush smaller and larger.

Hex keeps what you paint in an image in the folder `paint` of the project, and saves it together with the scene. You can also paint it in another program. A floor that also has a `PlantField3D` shows both in the panel, so the grass grows where you want it on the ground you paint.

The player's steps sound like the layer under the foot. `prefabs/player.prefab.hor` has a `Footsteps3D` with the sound of a hard floor, and a `FootstepSound3D` each for grass, gravel and wood, twice so that they take turns. The **surface** of one is what the thing under the foot has to be made of. Colliders, materials, blocks and painted layers have the same choice. While that is `auto`, a word in the name of the layer, the thing or its material says it, so a block called `WoodBridge` is of wood. Put your own files in place of those in `audio/steps`, or add another `FootstepSound3D` for another surface.

A script can ask for the layer too. `hit.entity.ground?.under(hit.point)` gives its `name`.

## Animated characters

The player is `models/figure.glb`, a woman in a leather jacket, jeans and boots, with bones and the clips `idle`, `walk`, `run`, `sprint`, `jump`, `fall`, `crouch` and `crouch_walk`. Three more are for her face alone: `blink`, `smile` and `mouth_open`. Every model with bones works the same way:

- `Animator3D` plays a clip. Drag a model with bones into the scene and it has one already, if one of its clips is called idle. In the Inspector **clip** is a list of what the model has.
- While **Realtime** is on in the menu **Lit** over the viewport, the character you select plays its clip there.
- A clip can come from another file as well. Select the character and drop an `.fbx`, `.bvh` or `.glb` with clips on the viewport: it plays on your character at once, and **Import clip** gives the model this clip. Only the clips are read from such a file, not what is to be seen in it. If the names of its bones say nothing, Hex asks for them one after the other, and only once for each skeleton. A clip has the name that its file gives it, or that of the file if the name says nothing, such as `mixamo.com`. To give it another one, change `name` in the `.clips.hor` file beside the model. If the file moves bones that your character doesn't have, the panel names them. Drop the same file again to remove the clip.
- In a script, `animator.play("run", 150ms)` goes over to another clip within 150 milliseconds. `animator.blend = "run"` mixes a second clip into the first, as much as `blend_weight` says, and keeps both in step. `animator.play_layer("Chest", "wave", 200ms)` moves only one part of the character while the rest walks on. The player blinks that way: its script plays `blink` on the bone `Eyelids`. `animator.play_layer("Mouth", "smile", 300ms, true)` makes her smile until `animator.stop_layer("Mouth", 300ms)`. The bone `Face` holds everything in her face, so `animator.play_layer("Face", "talk", 200ms)` plays a clip on all of it while she walks. While that goes on, her eyelids belong to the clip as well.
- `FootPlacement3D` beside the animator puts the feet on what is really there: each on its own step of a stair, and flat on a slope. It finds the feet by their usual names. If your model calls them something else, choose the bones as **left** and **right**.
- `animator.look_at("Head", place)` turns a head to something, and `animator.ik_to("RightHand", place)` puts a hand there. `animator.release_bone("Head")` ends it.
- A clip that walks away from where it began, as many bought ones do, stays with its entity once **root motion** is on. Its script moves the body by `animator.root_motion_delta`.
- `BoneAttachment3D` makes an entity follow a bone, a lamp in a hand for example. Put the entity inside the character and choose the **bone** from the list.

- `Ragdoll3D` beside the animator makes the character a ragdoll that falls. The player has one already: `nodes.Figure.ragdoll.active = true` in its script lets it go limp, and with `false` it gets up from where it lies. It does so with the clip `up_from_back` or `up_from_front`, whichever goes with the side it lies on. Both come from files in `animations`, and `models/figure.clips.hor` says how they are taken.
- `Footsteps3D` on the entity above plays the sound of a step whenever a foot comes down, so it fits every clip.

To play as a character of your own, open `prefabs/player.prefab.hor` and choose its file as the **asset** of `Figure`. If its clips have other names, choose them in `Locomotion3D` of the player.

## Write a script

A script is a behaviour that belongs to an entity. This one makes a thing go up and down. Save it as `scripts/Lift.hor`:

```hidl
namespace Yard;

/// Goes up and down.
behaviour Lift(height: f32 in 0 to 10 = 2.0, speed: f32 in 0.1 to 5 = 1.0) {
    var gone: f32 = 0.0;
    var way: f32 = 1.0;

    on fixed_tick(dt) {
        let step = this.speed * dt * this.way;
        me.position = me.position + vec3(0.0, step, 0.0);
        this.gone += step;
        if (this.gone > this.height) this.way = -1.0;
        if (this.gone < 0.0) this.way = 1.0;
    }
}
```

Choose a block in the scene, press **+ Add Component** in the Inspector and choose **Lift**. `height` and `speed` are there as fields, because they are parameters of the behaviour.

A parameter without a default has to get a value. The Inspector marks it with **Needs a value**. In a prefab it says **Given later**, because `spawn(prefabs.bolt, at: place, way: up)` can give it to each copy.

- `me` is the entity, `this` is the behaviour itself.
- `fixed_tick` runs 60 times a second, `dt` is the time since the last one.
- A range behind the type, as in `speed: f32 in 0 to 9 = 1.5`, says which values are right. The Inspector shows a slider for it, and a script that sets another value stops the game with a message.
- A `///` line above a parameter explains it. The Inspector shows it when the pointer rests on the field.
- `@group("Jump")` gives the parameters from there on a heading, until the next `@group`.
- `@when(jumps)` shows a parameter only while `jumps` is true. `@when(kind == ranged && !jumps)` works too. What is hidden keeps its value, and the game uses it.

`scripts/Coin.hor` and `scripts/Gate.hor` show two more things: how to notice that something is touched, and how to count what is left.

## From one scene to another

A menu, a second level or the inside of a house is a scene of its own. A script goes there by its name:

```hidl
var coins = 0;

behaviour Door {
    func on_contact(contact: dynamic) {
        if (contact.began && player in contact.entity.tags) change_scene(scenes.cellar);
    }
}
```

`scenes.cellar` is the file `cellar.scene.hor`, and the editor offers the scenes there are. Everything in the old scene ends, also what its scripts still wait for. A variable of the file, as `coins` here, stays for the whole game. What stands inside of a behaviour begins anew with every scene.

The old scene stays on the screen while the new one is read, then it fades. `change_scene(scenes.cellar, fade: 0s)` cuts at once, which suits a restart of the same level.

While you play in Hex, the scene that is open stays open, whichever one the game is in. The console says where the game went. What you change reaches the game when it is in the open scene.

`quit()` ends the game. **Escape** is the key of the action `quit`, so a menu needs only this:

```hidl
on fixed_tick(dt) {
    if input.pressed(quit) { quit(); }
}
```

While the game holds the mouse, Escape gives it back first. Pressed again it ends the game. A click into the game takes the mouse again.

`on quit` runs when the game ends, whether by `quit()`, the window's button or **Stop** in Hex. It is the place to save, and it has one second. A browser may close a page without asking, so save at important moments of the game too.

## Go on where you stopped

`save` keeps a value under a name, `load` gives it back the next time the game starts:

```hidl
struct Progress { level: int = 0, coins: int = 0 }

var progress: Progress = load("progress") ?? Progress { };

behaviour Exit {
    func on_contact(contact: dynamic) {
        if (contact.began && player in contact.entity.tags) {
            progress = progress with { level: progress.level + 1 };
            save("progress", progress);
        }
    }
    on quit { save("progress", progress); }
}
```

`load` gives `null` when nothing was saved yet, and `??` says what to begin with then. Numbers, texts, lists, maps and structs can be saved, an entity can't.

A game you play in Hex keeps this in `.hex/save.json` of the project. Delete the file to begin from the start. A published game has a save of its own in the player's folder, and in a browser it is kept for the page's address.

## Change it while it runs

Leave the game running, change a value in the Inspector or a script, and save. The game goes on with it. It doesn't begin again, so you stay where you are.

A click beside a line number sets a breakpoint. The game stops when it comes to that line, and the values are shown beside the code. Physics, sound and animations stand still with it, and F5 goes on.

Often many entities have the same script. **Debug** says beside the call stack in which one the game stopped, and the workspace selects it in the scene. To stop for one of them only, click the breakpoint in **Debug** and give it a condition like `me.name == "Guard"`.

Something moves or loses health and you don't know why? While the game stands still, open the value in **Debug**, for example `position` within `me`, and click **stop at changes** at the end of its row. The game then stops wherever that one entity changes, whichever script does it.

The game also stops where a script fails. Without a breakpoint the scripts run at full speed until then, so Debug shows the line and how the game got there, but no variables. With a breakpoint in the function they're there the next time. **Uncaught Errors** below the breakpoints turns that off, and **Caught Errors** makes the game stop at an error that the script catches too. Ctrl+F5 starts the game without all of this, and its scripts run as fast as in a published one.

## Give it to somebody

**Publish...** above the view makes a folder with the game. It has all it needs, so whoever gets it has to install nothing. Send the whole folder, not only the program in it.

The player character is under the MIT License, whose text has to go along with her: you find it in `models/figure.license.txt`, and in the folder `licenses` of the game that you publish. It works the same way for your own models. Put the text beside the model, with the same name and the ending `.license.txt`.

If a scene has light probes, Hex bakes their light first and puts it into the game, so that nobody who plays it sees dark rooms become light. That can take some minutes, and the log says how long it still takes. For a quick try you can switch it off with **Bake the light of the scenes first**.

An error in a script doesn't end a published game. The rest of it goes on, and the error is written down once with its file and line. On Windows that is in `%LOCALAPPDATA%\Horizon\logs`, in a file with the game's name. The one of the start before is kept beside it. Ask for that file when somebody tells you that something doesn't work.

### In a browser

Choose **Browser** as the platform in **Publish...** and the game becomes a folder of files for a web page. **Play in Browser** then opens it on your computer. A double click on `index.html` isn't enough, because a browser doesn't let such a page load the rest of its files.

To show the game to others, put the whole folder on a web server. Two things have to be right there. The address has to begin with `https://`, and the server has to answer requests for a part of a file, which web servers usually do by themselves. Whoever plays needs a browser with WebGPU.

A page has no threads. A `thread func` and `par map` give the same results there, but the game waits while they work. Split long work into smaller parts, or the game freezes for a moment.

A page can't make new ground either. Publishing takes along the bed of each river as it lies in its scene. Below a river that a script adds or moves later the terrain can have a hole, so let such a river have `carves_terrain: false`.

## When something isn't as it should be

| What you see | What it is |
|---|---|
| The game is black | The scene has no light, or its lamps are far away |
| Play starts another scene | **Play** starts the open scene, **Play Main** the one in `entry_scene` of `project.hor` |
| A script does nothing | It isn't added to an entity yet |
| A cut cuts nothing | It has to be inside a block in the scene tree |
| The player falls through a model | A model needs a `Collider3D` with the shape `mesh`, blocks have theirs already |
