# Third-party material

The MIT licence in [LICENSE](LICENSE) covers the source code of Hex. Art, fonts, models, sounds and other assets keep the licences of their authors and aren't covered by it, unless this file says so.

What is listed here isn't ours and keeps its own licence. If a file has a licence of its own beside it, that one counts.

## In this repository

| Where | What | By | Licence |
|---|---|---|---|
| `src/engine/character/figure.glb` | The body, hands and ears of the player character, changed in shape, from the [Human Base Meshes](https://download.blender.org/demo/asset-bundles/human-base-meshes/human-base-meshes-bundle-v1.4.1.zip) 1.4.1 | Dan Ulrich, Blender Studio | CC0 1.0 |
| `src/engine/character/animations/laytoidle.glb`, `burpee.glb`, `strafe_left.glb`, `strafe_right.glb`, `walk_backwards.glb` | Five clips of [Mesh2Motion](https://github.com/Mesh2Motion/mesh2motion-app), unchanged | Mesh2Motion | CC0 1.0 |
| `samples` | The sprites of the three sample games | Their authors | Used under a licence held by the author of this repository, not covered by MIT |

`src/engine/character/SOURCES.md` says what else the player character is made of.

## From Horizon

Hex is built with Horizon and has its fonts, icons and skins in the program: Inter, Hack, Cascadia Mono, Codicons, Devicon and others. Their authors and licences are in `THIRD_PARTY.md` of Horizon. The terms for `dxcompiler.dll`, which lies beside the program on Windows, are there too.

## Crates

Hex is built with crates from [crates.io](https://crates.io). They aren't part of this repository and keep their own licences: MIT, Apache-2.0 (also with the LLVM exception), BSD-2-Clause, BSD-3-Clause, ISC, Zlib, BSL-1.0, Unlicense, MIT-0, CC0-1.0, Unicode-3.0 and, for `boolmesh` and `nucleo-matcher`, MPL-2.0. Where a crate offers several licences, one of these is taken. None of them is linked under the GPL or the AGPL.

This lists each crate with its version and licence:

```
cargo tree --all-features --target all --prefix none --format "{p} {l}"
```
