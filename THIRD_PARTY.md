# Third-party material

The MIT licence in [LICENSE](LICENSE) covers the source code of Hex. Art, fonts, models, sounds and other assets keep the licences of their authors and aren't covered by it, unless this file says so.

What is listed here isn't ours and keeps its own licence. If a file has a licence of its own beside it, that one counts.

## In this repository

| Where | What | By | Licence |
|---|---|---|---|
| `src/engine/character/figure.glb` | The player character: body, face, clothes, boots, textures and skeleton, changed, from `Female_Adult_04` and `Female_Adult_07` of [Microsoft Rocketbox](https://github.com/microsoft/Microsoft-Rocketbox) | Microsoft | MIT, Copyright (c) 2020 Microsoft, the text is in `src/engine/character/figure.license.txt` |
| `src/engine/character/animations/laytoidle.glb`, `burpee.glb`, `strafe_left.glb`, `strafe_right.glb`, `walk_backwards.glb` | Five clips of [Mesh2Motion](https://github.com/Mesh2Motion/mesh2motion-app), the first two unchanged, the three steps fitted to the player character | Mesh2Motion | CC0 1.0 |
| `assets/grounds` | The textures of a new terrain, changed: grass and rock from [ambientCG](https://ambientcg.com), the path from [Poly Haven](https://polyhaven.com). The forest floor is our own. `SOURCES.md` there has each page | ambientCG, Rob Tuytel and Rico Cilliers of Poly Haven | CC0 1.0 |
| `samples` | The sprites of the three sample games, which are a download of their own and not in the program | Their authors | Used under a licence held by the author of this repository, not covered by MIT |
| `samples/bistro` | [Amazon Lumberyard Bistro, Open Research Content Archive](https://developer.nvidia.com/orca/amazon-lumberyard-bistro), July 2017. See the module's `SOURCES.md` for changes and its `credits.json` for each work. | Amazon Lumberyard | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| `characters/woman` | The additional character, a module and not in the program. Body, head and skeleton are fitted from the assets of [MPFB 2.0.18](https://github.com/makehumancommunity/mpfb2) and MakeHuman. The lip detail is changed from [Microsoft Rocketbox](https://github.com/microsoft/Microsoft-Rocketbox). Hair, clothes and materials are our own. See `credits.json` of the module for each work. | MakeHuman Team, Microsoft | CC0 1.0 for MakeHuman, MIT for Rocketbox, Copyright (c) 2020 Microsoft, the text is in `woman/licenses/Rocketbox-MIT.txt` of the module |

`src/engine/character/SOURCES.md` says what else the player character is made of.

## From Horizon

Hex is built with Horizon and has its fonts, icons and skins in the program: Inter, Hack, Cascadia Mono, Codicons, Devicon and others. Their authors and licences are in `THIRD_PARTY.md` of Horizon. The terms for `dxcompiler.dll`, which lies beside the program on Windows, are there too.

## Loaded on request

These programs aren't in this repository and don't come with Hex. Hex downloads one from its makers after a click on **Install**, and each keeps its own licence.

| What | For | By | Licence |
|---|---|---|---|
| [CodeLLDB](https://github.com/vadimcn/codelldb) | Debugging Rust, C, C++ and D | Vadim Chugunov | MIT, with LLDB under Apache-2.0 with the LLVM exception |
| [netcoredbg](https://github.com/Samsung/netcoredbg) | Debugging C# and F# | Samsung Electronics | MIT |
| [js-debug](https://github.com/microsoft/vscode-js-debug) | Debugging JavaScript and TypeScript | Microsoft | MIT |
| [Delve](https://github.com/go-delve/delve) | Debugging Go | Derek Parker and others | MIT |
| [java-debug](https://github.com/microsoft/java-debug) | Debugging Java | Microsoft | EPL-1.0 |
| [Eclipse JDT Language Server](https://github.com/eclipse-jdtls/eclipse.jdt.ls) | Java code intelligence | Eclipse Foundation, Red Hat and others | EPL-2.0 |

## Crates

Hex is built with crates from [crates.io](https://crates.io). They aren't part of this repository and keep their own licences: MIT, Apache-2.0 (also with the LLVM exception), BSD-2-Clause, BSD-3-Clause, ISC, Zlib, BSL-1.0, Unlicense, MIT-0, CC0-1.0, Unicode-3.0 and, for `boolmesh` and `nucleo-matcher`, MPL-2.0. Where a crate offers several licences, one of these is taken. None of them is linked under the GPL or the AGPL.

SQLite is built into the program by `rusqlite` and `libsqlite3-sys` (MIT) and is in the public domain. `sqlparser` (Apache-2.0) includes software developed at The Apache Software Foundation (https://www.apache.org/). Servers of PostgreSQL are reached with `tokio-postgres` (MIT or Apache-2.0) over `rustls` (Apache-2.0, ISC or MIT) and `ring` (Apache-2.0 and ISC).

This lists each crate with its version and licence:

```
cargo tree --all-features --target all --prefix none --format "{p} {l}"
```
