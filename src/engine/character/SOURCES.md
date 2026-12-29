# Where the player's figure comes from

`figure.glb` was made for Horizon in December 2026.

| Part | From | Licence |
|---|---|---|
| Head, neck and eyes with their textures, changed | `Female_Adult_04` of Microsoft Rocketbox, https://github.com/microsoft/Microsoft-Rocketbox, `Assets/Avatars/Adults/Female_Adult_04` | MIT, Copyright (c) 2020 Microsoft. The text is in `figure.license.txt` and goes into each project |
| Hands, jacket, trousers and boots with their textures, changed in shape and colour | `Female_Adult_07` of the same, `Assets/Avatars/Adults/Female_Adult_07` | MIT, the same |
| Hair, the scalp under it, roughness of skin and cloth | Made for this figure | Own work |
| Proportions of the body: lengths, widths and girths from neck to feet | Fitted to the base mesh of MakeHuman, https://github.com/makehumancommunity/makehuman, which was set to the means of 110 women of 169.5 to 175.5 cm in ANSUR II, with a fuller bust and wider hips. ANSUR II is the body survey of the US Army of 2012, published by the OPEN Design Lab of Penn State, https://tools.openlab.psu.edu. Nothing of either is in the file, they were only the measure | Base mesh CC0 1.0, survey public |
| `figure.groom`, her hair as strands | Made for this figure with `make_groom.py`, from the same strands as the hair cards | Own work |
| Skeleton and weights | Those of Rocketbox, with the names, axes and twist of the bones changed | MIT, the same |
| The clips `idle`, `walk`, `run`, `sprint`, `jump`, `fall`, `crouch` and `crouch_walk` | Made for this figure | Own work |
| The clips `blink`, `smile` and `mouth_open` | Movements of her bones, fitted to the face shapes of Rocketbox | MIT, the same |
| `animations/laytoidle.glb`, `animations/burpee.glb`, with which she gets up | Mesh2Motion, https://github.com/Mesh2Motion/mesh2motion-app, `static/assets/human/animations`, unchanged | CC0 1.0, as written in its `LICENSE-CC0.MD`. The full text is in `licences/CC0-1.0.txt` |
| `animations/strafe_right.glb`, `animations/strafe_left.glb`, `animations/walk_backwards.glb`, with which she walks to the side and backwards | Mesh2Motion, the same place, changed: fitted to her skeleton, with feet that don't slide and the chest to the front | CC0 1.0, the same |

The sounds in `steps` are made by `make_steps.py`.
