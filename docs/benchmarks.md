# Hex publish-build measurements — 4 November 2026

These are measurements of the local **Hex 2.8.0 “thickboy” development working tree**, including unpublished changes
to Hex and Horizon. They replace the Hex 2.0.0 figures formerly in the README. They are not measurements of the
existing `v2.8.0` download, a Debug build, or a self-test session.

The site's and the README's figures are from **Hex 3.5.0 Dexamphetamine** on **25 November 2026**,
[at the foot of this page](#hex-350-dexamphetamine--25-november-2026) (with the Apple M6 macOS NativeAOT run beside
them, [and the 26 November 3.5.2 & engine-pass runs below it](#hex-352-and-horizon-engine-passes--26-november-2026));
the earlier 3.3.0, 3.2.0, 3.1.0 and 2.8.0 runs stay here in the order they were taken.
The method below is the one they were taken by.

## Results

Ten measured launches per mode, after **one discarded launch of Dawn and one discarded launch of Dusk** to populate
shader caches. No first-launch result is included in the statistics. “Warm” here means subsequent process launches
with caches left intact, not reopening a window in an already running process.

| Metric | Dawn median | Dawn min–max | Dusk median | Dusk min–max |
| --- | ---: | ---: | ---: | ---: |
| Process start → `main` | 11.5 ms | 11–13 ms | 11 ms | 11–13 ms |
| Process start → first rendered scene | **492 ms** | 472–527 ms | **474 ms** | 455–484 ms |
| Idle working set | **149.8 MiB** | 149.5–149.9 MiB | **114.1 MiB** | 113.9–114.3 MiB |
| Idle private bytes | 216.4 MiB | 215.4–216.8 MiB | 169.4 MiB | 167.9–170.5 MiB |
| Idle CPU, % of one logical core | 4.33% | 3.08–5.86% | 12.81% | 1.24–13.89% |

![First rendered scene after a discarded warmup: Dawn 492 ms median, Dusk 474 ms median; whiskers show the range](../images/readme/startup.svg)

Working set is resident process memory. Private bytes is a different Windows process metric, not another working-set
measurement and not managed-heap size. Each launch's memory result is the mean of its idle samples; the table then
takes the median and range across ten launches. CPU is process CPU time divided by elapsed time: **100% means one
logical core**, not the whole 12-thread CPU. For orientation, the medians normalize to approximately 0.36% and 1.07%
of total logical-processor capacity on this machine. Dusk's idle CPU varied considerably; the full range is retained.

Both modes share one distribution:

| Published package | Bytes | MiB |
| --- | ---: | ---: |
| Entire publish folder, 232 files | 106,237,076 | 101.3 |
| ZIP of that folder | 47,144,371 | 45.0 |
| `Hex.exe` within the folder | 45,579,776 | 43.5 |

MiB means 1,048,576 bytes. The ZIP was made with .NET's `ZipFile.CreateFromDirectory`, `CompressionLevel.Optimal`,
before launching the app. It includes the published assets and native dependencies, but no generated shader cache,
downloaded language servers, notebook kernels or user data. It is a locally generated archive, not a release-asset
download-size measurement. Other RIDs and archive tools can produce different sizes.

## Machine and build

- Windows 11 Pro, build **26300**, x64.
- AMD Ryzen 5 5600X, 6 physical cores / 12 logical processors; 32 GB installed RAM.
- NVIDIA GeForce RTX 3060, Windows driver `32.0.16.2101` (621.01).
- .NET SDK **11.0.100-rc.2.26504.105**.
- [`FolderProfile.pubxml`](../Hex/Properties/PublishProfiles/FolderProfile.pubxml): Release, `net11.0`, `win-x64`,
  self-contained NativeAOT. Only the output directory was overridden.
- Hex base commit: `e825f671b52afca52da08aaf8162ba8fe9bbf5ae`; local changes included.
- Horizon base commit: `12ee3a1762e504b0e03451767a61f4b34ccf9f70`; local changes included.
- Measured executable SHA-256:
  `E66A1C0CB7CEE5C287E724515FF83CD2CF5CABDBDCB80FE00BCF03EEA4488445`.

The base commits alone do **not** reconstruct this unpublished working tree. The executable hash identifies the
measured binary; the script below reproduces the procedure on whichever source revision you publish.

## Procedure and limits

1. Publish into a new directory and archive its contents before running Hex.
2. Give the run an isolated `HEX_HOME`. Set `HORIZON_LOG_STARTUP=1` and `HEX_PROFILE=0`.
3. Launch Dawn once, wait for its first scene and five seconds of settling, then close it. Do the same for Dusk.
   Discard both runs; retain the shader cache for all following launches.
4. Measure ten new processes of each mode. Alternate the order by pair: Dawn/Dusk, then Dusk/Dawn.
5. Use the startup trace's `first frame of the scene shown at … ms` marker. Its clock starts at process start;
   it does not start when the script notices the line. Do not add the discarded warmups to the dataset.
6. After that marker, allow five seconds to settle. Sample working set and private bytes every 250 ms for five seconds.
   Measure process CPU-time growth over the same interval, then close that process before starting the next one.

Dawn ran with `--window --fresh --size 1600x900`, the local Hex repository open, and
`Hex.Dawn/Shell/DawnScene.cs` open. Dusk ran with `--dusk --size 1600x900 --cwd <Hex repository>` and its default shell.
Default display scaling and default appearance were used. Screenshot-only theme and font changes were made afterward
in separate settings folders, not during the benchmark.

These are **normal application launches**, not `--selftest` launches. First rendered scene is not a measurement of
keyboard responsiveness, language-server readiness, complete repository indexing, or a ready shell prompt. The
startup trace is enabled during measurement. The first warmup can also populate OS and application caches beyond
shaders; caches were not flushed between runs.

CPU and memory cover the **Hex process only**. Shells, language servers and other child processes are excluded.
The workload was a live development workstation, not an otherwise empty laboratory machine; network availability,
background tasks, focus, drivers, refresh rate, installed tools and repository size can affect results. No other
editor was measured. No cross-platform speed claim or statistical significance is inferred from this small sample.
Managed-heap size and allocations were not measured in this run.

## Reproduce on Windows

From the Hex repository, with the engine available and native publishing prerequisites installed:

```powershell
# Use new output folders; keep the publish output separate from the measurement output.
$publish = Join-Path $PWD 'artifacts/readme-publish'
dotnet publish Hex/Hex.csproj -p:PublishProfile=FolderProfile "-p:PublishDir=$publish/"

# Optional: measure the distribution before it creates caches.
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = Join-Path $PWD 'artifacts/Hex-win-x64.zip'
[IO.Compression.ZipFile]::CreateFromDirectory($publish, $archive,
    [IO.Compression.CompressionLevel]::Optimal, $false)
Get-Item $archive | Select-Object Length
Get-ChildItem $publish -Recurse -File | Measure-Object Length -Sum

./scripts/measure-readme.ps1 -PublishedDirectory $publish -Repository $PWD `
    -OutputDirectory (Join-Path $PWD 'artifacts/readme-results') -Samples 10
```

The script refuses to overwrite an existing measurement directory. It creates `samples.json` with measured runs
only, `machine.json`, and per-launch stdout/stderr logs. Launch `0` is the discarded warmup for that mode. It restores
the caller's environment variables afterward. Close unrelated workloads for a quieter run; do not compare results
from different machines as though they came from the same conditions.

The recorded run used the shared workspace's Horizon checkout and wrote to
`artifacts/readme-refresh/publish` and `artifacts/readme-refresh/benchmarks` at workspace level.

## Agentic under load — 17 November 2026

The `agentic-perf` self test (`--selftest agentic-perf --exit`) puts a dozen chats of 360 rows each into Agentic and
measures five phases. Idle stands still on one chat. Switching goes through every chat twice. Scrolling goes from the
end to the top and back. Streaming adds 120 lines and calls to the chat on screen, one an update. Groups opens and
folds a group of tool calls twenty times. Render and update times are the engine's own loop averages for a turn, in
milliseconds; allocation is what the update loop allocated per turn. The window was asked for frames throughout, so
both builds drew at the display's 240 Hz. Same machine as above, Hex 3.0.0 at d816f30 with local changes.

| Phase | Render ms (debug / release) | Update ms (debug / release) | Update KB a turn (debug / release) | CPU % of a core (debug / release) |
| --- | ---: | ---: | ---: | ---: |
| Idle | 0.21 / 0.19 | 0.62 / 0.21 | 13.2 / 6.3 | 22.6 / 26.5 |
| Switching | 0.22 / 0.26 | 0.94 / 0.34 | 258.7 / 162.3 | 33.9 / 10.6 |
| Scrolling | 0.32 / 0.22 | 0.45 / 0.15 | 10.5 / 9.6 | 44.0 / 11.7 |
| Streaming | 0.49 / 0.27 | 0.48 / 0.21 | 42.9 / 42.1 | 73.7 / 24.6 |
| Groups | 0.48 / 0.26 | 0.66 / 0.10 | 9.8 / 5.9 | 100.7 / 37.2 |

Both are NativeAOT, the dev build Debug and the published one Release (`FolderProfile.pubxml`). Release updates two
to six times faster. Its working set was 406 to 414 MiB against the dev build's 241 to 248 MiB with a similar
managed heap (58 to 73 MiB), which wants looking into. Idle still allocates every update (6.3 KB a turn in release,
about 1.5 MB a second at 240 Hz), the next thing to bring down. Results go to `hex-agentic-perf-<kind>.json` in the
temp folder, one per kind of build.

### The chat in a VirtualStack — 18 November 2026

The same test on the dev build once the chat's rows went into a `VirtualStack` (only the rows near what's in sight
measured, laid out and painted), then with a chat put on screen making its rows only as they come into sight. The
release build wasn't measured again.

| Phase | Update ms (before / stack / made in sight) | Update KB a turn (before / stack / made in sight) |
| --- | ---: | ---: |
| Idle | 0.62 / 0.41 / 0.40 | 13.2 / 13.3 / 14.1 |
| Switching | 0.94 / 1.62 / 1.07 | 258.7 / 140.7 / 44.6 |
| Scrolling | 0.45 / 0.18 / 0.18 | 10.5 / 9.0 / 10.6 |
| Streaming | 0.48 / 0.40 / 0.25 | 42.9 / 26.2 / 14.2 |
| Groups | 0.66 / 0.17 / 0.17 | 9.8 / 5.5 / 8.6 |

### Standing still — 18 November 2026

What idle allocated was weighed step by step (`HexTicks.Weighing`, agentic-perf prints the heaviest steps). Nearly all
of it was the Agents panel and Agentic's fleet drawing nothing new a few times a second: keys made as strings (the
chips, the list of chats, the fleet, the systems panel), the order of the chats and a set of their ids made again,
LINQ over the hub's chats, every card's words written anew, and the agent programs looked for on PATH every two
seconds. Each now goes by a number worked out with nothing allocated and writes its words only when they moved.

| Phase | Update ms (made in sight / now) | Update KB a turn (made in sight / now) |
| --- | ---: | ---: |
| Idle | 0.40 / 0.17 | 14.1 / 0.4 |
| Switching | 1.07 / 0.24 | 44.6 / 12.2 |
| Scrolling | 0.18 / 0.21 | 10.6 / 9.8 |
| Streaming | 0.25 / 0.28 | 14.2 / 13.3 |
| Groups | 0.17 / 0.17 | 8.6 / 6.9 |

What idle still makes, a few hundred bytes an update, is the agents panel's buttons and the notebooks' and the
extensions' own steps, under 0.2 KB each.

## Release against Debug, 3.1.0 — 18 November 2026

Hex 3.1.0 Amphetamine at 4d00117 (Horizon b8f14f4), same machine as above. Release is `dotnet publish Hex/Hex.csproj
-c Release -r win-x64` into a folder of its own, NativeAOT. Debug is the dev build out of `Hex/bin/Debug/net11.0`,
which is **not** NativeAOT. It is `Hex.dll` under the JIT from the shared runtime, with the AOT project's switches
(dynamic code off) in its runtimeconfig. That is why the agentic-perf files called it `nativeaot-debug`, now `jit-debug`.
Another agent was building the repository and three dev Hexes were running throughout, so CPU percentages are noisy
(the machine sat at 30 to 60% load) and frame times are best compared between runs taken minutes apart, as here.

### The 400 against 240 MiB

It was not Release being bigger. A Release Hex started in a folder with no shader cache (a new publish, a new install,
an update, which swaps the folder) found no compiled shaders and compiled them all with Slang. Slangc.NET keeps its
Slang session in a static field for the rest of the process, about 250 MB of native memory, so that run sat at 406 to
450 MiB working set and 510 to 546 MiB private bytes for its whole life, while every later start was 198 MiB. The
4 November measurements threw that first launch away, the 17 November ones did not. Server GC, GC settings and trimming
played no part, Hex has none of them set and both builds use workstation concurrent GC. The publish already carries
`shaders/packed/horizon.hzshaders` (84 modules), read only when Slang was missing. Now an ordinary run looks in the
cache, then in the pack, then compiles (Horizon c04f3e2).

| First launch in a new folder, agentic-perf | Before | After |
| --- | ---: | ---: |
| Working set, MiB | 406 / 450 | 212 / 217 |
| Private bytes, MiB | 510 / 546 | 274 / 276 |
| First frame of the scene, ms | 4856 | 3538 |

### Agentic under load (agentic-perf, medians of 4 Release and 3 Debug runs)

| Phase | Render ms (debug / release) | Update ms (debug / release) | Update KB a turn (debug / release) | Working set MiB (debug / release) |
| --- | ---: | ---: | ---: | ---: |
| Idle | 0.24 / 0.21 | 0.33 / 0.14 | 0.6 / 0.5 | 255 / 198 |
| Switching | 0.25 / 0.21 | 0.39 / 0.18 | 37.9 / 37.6 | 256 / 198 |
| Scrolling | 0.42 / 0.23 | 0.24 / 0.08 | 7.5 / 7.4 | 258 / 199 |
| Streaming | 0.51 / 0.25 | 0.31 / 0.15 | 12.9 / 12.4 | 260 / 199 |
| Groups | 0.51 / 0.25 | 0.21 / 0.08 | 6.2 / 6.4 | 260 / 199 |

Managed heap is 69 to 86 MB in Release and 78 to 94 MB in Debug. Allocation is the same code in both, so it matches.

### Typing and UI cost (one run each)

| Measure | Debug | Release |
| --- | ---: | ---: |
| Typing a 19,000 line C# file, ms a key, median / 95th / worst | 4.4 / 9.0 / 23.2 | 4.2 / 5.4 / 17.8 |
| Typing a 5,000 line .hor, ms a key, median / 95th / worst | 5.2 / 7.4 / 20.4 | 4.2 / 4.6 / 5.9 |
| uicost paint ms, idle / typing / wheel / drag / notebook | 1.52 / 1.82 / 1.56 / 4.57 / 1.54 | 0.39 / 0.51 / 0.37 / 1.07 / 0.38 |
| Working set after both suites, MiB | 488 | 372 |

### Normal start, warm caches (three launches each, the 4 November way)

| Measure | Debug | Release |
| --- | ---: | ---: |
| Process start to `main`, ms | 54 | 14 |
| First frame of the scene, ms (median, range) | 2057 (2027–3417) | 683 (663–741) |
| Idle working set, MiB | 251 | 202 |
| Idle private bytes, MiB | 260 | 251 |
| Idle CPU, % of a core | 5.1 | 3.2 |

Release's first frame was 492 ms on 4 November. Of today's 683, the device takes about 240 ms (the driver went from
621.01 to 621.14) and setting the scene up 250, of which 51 is the collection `SceneManager` takes under the loading
screen. With the machine busy as it was, that is not yet a regression anybody can point at.

### Leaks

Idle in the Hex repository with a file open, the handle count climbed by about 60 a minute in both builds, 757 to
1212 in ten minutes in Release. Nearly all were pipes. `GitProcess.Run` (status and blame every few seconds, fetch every few minutes) let
`Process.Dispose` leave git's redirected output and error to the finalizer, and an idle Hex makes so little garbage
the collector hardly ever came round. They're closed after reading now (0e0c03b).

| Release, idle in the repository | 2 min | 10 min | 15 min |
| --- | ---: | ---: | ---: |
| Handles before | 801 | 1212 | |
| Handles after | 739 / 564 | 691 / 569 | 566 |
| Private bytes after, MiB | 254 | 266 | 267 |

The two after rows are a busy run (three Hexes at once) and a quiet one. Private bytes level off after the first few
minutes. `HEX_SELFTEST_REPEAT=8` with agentic-perf (a dozen 360 row chats made, measured and closed eight times in one
process) ended every round from the third at a 42.5 MB heap after a full collection, 93.4 MB committed, 458 MiB
working set (a first launch, see above) and 636 to 639 handles, so the chats leave nothing behind.

Raw logs and the measuring scripts were kept outside the repository. `run-hex.ps1` samples working set, private bytes,
CPU, handles and threads every half second from the outside, the self-tests say the rest.

## Next to VS Code — 21 November 2026

The site's "next to the other editor" cards. Hex: a Release win-x64 NativeAOT publish of `development` at `5346361`
(Horizon `80108a9`, build 4421), fresh settings, its C# server csharp-ls. VS Code 1.147.0 (`8a14f0cc1b`), a fresh
profile (`--user-data-dir`) with the user's extensions: C# Dev Kit, C#, the .NET runtime, Python, Pylance, Jupyter,
C/C++, ESLint and a few editing ones. The machine above, other agents working on it.

Two workspaces: a small C# console project (five files) with `Program.cs` open, and the Horizon repository (995 C#
files, 193,000 lines, 14 projects) with `Horizon/Engine/GameEngine.cs` open. For each, one thrown-away launch of each
editor, then three rounds, the two editors in turn. Ready: Hex's own logged "first frame of the scene shown at", VS
Code's own workbench-ready time from `--prof-append-timers` (a launch of its own, since that flag makes VS Code quit
once it's written). Then, from a second launch of VS Code and the same launch of Hex, 30 s after start, the whole
process tree summed (a child counted only if it started after its parent, process ids get reused): private bytes,
and CPU time over the next 10 s.

| Measurement, median of 3 | Hex | VS Code |
| --- | ---: | ---: |
| Ready, small project | **536 ms** (494–628) | 1,268 ms (1,264–1,301) |
| Ready, Horizon | **951 ms** (677–1,595) | 1,547 ms (1,375–1,654) |
| Private memory, small project | **383 MiB** | 2,629 MiB |
| Private memory, Horizon | **473 MiB** | 3,126 MiB |
| CPU 30 s in, small project, of one core | **0.9%** | 15.8% |
| CPU 30 s in, Horizon, of one core | **1.4%** | 110.6% |
| Processes, Horizon | **3** | 47 |
| Program folder | **116 MiB** | 1,092 MiB (extensions another 2,587 MiB) |

Raw ready, ms: small Hex 628 494 536, VS Code 1301 1268 1264; Horizon Hex 1595 951 677, VS Code 1654 1547 1375.
Hex's first Horizon round (1,595 ms) is its slowest launch of the day, the machine was busy; an earlier run of build
4420 on Horizon had a median of 563 ms (544–639) over six. The site gives CPU as a share of the whole processor (12
threads): divide by 12. VS Code on Horizon is still indexing at 30 s, which is most of its CPU there.

## Persistent Process, 3.3.0 — 21 November 2026

A Release win-x64 NativeAOT publish of `development` at `feb363f` with the notebook gutter change on top (build 4423,
Hex 3.3.0; `Hex.exe` SHA-256 `054D238BDD46A3C0FBABC575EE9F272957CD1156636B857E1A805A4D8094F941`), made with
`dotnet publish Hex/Hex.csproj -c Release -r win-x64`. The machine above, not quiet, other agents building and testing
on it.

The cycle script starts Hex with `HEX_PERSISTENT=1`, a home of its own (`HEX_HOME`) and a pipe of its own
(`HEX_REMOTE_PIPE`), and times from `Start-Process` to the process having a main window: the cold window. After six
seconds it closes the window, waits 15 s and reads the asleep process's working set, private bytes and threads, then its
CPU time over 20 s. Then six times: a second `Hex.exe` started (it hands over to the sleeping one through the pipe and
exits), timed from its start to the sleeping process having its window again, the window closed again after 5 s and
the memory read after 8 s more.

| Measurement | Median | Range | Samples |
| --- | ---: | ---: | ---: |
| Cold start to window, persistent mode on | **366 ms** | 320–461 ms | 7 |
| Woken from sleep to window | **56 ms** | 40–201 ms | 36 |
| Working set asleep (after a wake and close) | 5 MiB | 4–7 MiB | 36 |
| Working set asleep, 15 s after the first close | 8 MiB | 8 MiB | 6 |
| Private bytes asleep | 296 MiB | 294–299 MiB | 42 |
| CPU time asleep, over 20 s | 16 ms (0.08% of a core) | 0–31 ms | 6 |
| Working set open, 6 s after the cold window | 212 MiB | 211–218 MiB | 6 |

Raw cold windows, ms: 343 320 399 368 365 461 366. Raw wakes, ms, six to a run: 76 56 56 73 55 55, 48 40 42 40 41 42,
48 57 43 41 41 42, 77 72 56 102 56 42, 47 87 167 56 59 56, 201 87 91 93 98 87. The last run came while the machine was
busiest and is slower throughout, its first wake (201 ms) the slowest of all. The private bytes stay committed while
Windows trims the working set, so what's in RAM asleep is the working set. A seventh run was cut short by the session
it ran in after its cold window, which is counted, and nothing after it is.

First frames of the same executable, timed by an A/B launcher kept outside the repository (`--window --fresh` into an empty workspace, one
discarded launch, then eight): median **450 ms** (431–487); raw 487 438 462 438 458 450 431 435.

## The site's numbers, 3.3.0 against 3.2.0 — 21 November 2026

`scripts/measure-readme.ps1` on two builds, one after the other the same morning: the `v3.2.0` release's
`Hex-win-x64.zip` (its installer folder aside), and a Release win-x64 NativeAOT publish of `development` at
`8b6a9e4` (build 4420, Hex 3.3.0), made with the release workflow's `dotnet publish` command. Six measured launches of
each face after one discarded launch each, `-SettleSeconds 30 -IdleSeconds 10`: CPU and memory are sampled for 10 s
once the window has sat for 30 s after its first frame. Dawn opens this repository with `DawnScene.cs`, Dusk one
shell. Each run had its own `HEX_HOME` and `HEX_REMOTE_PIPE`. The machine is the one above (driver `32.0.16.2114`,
.NET SDK `11.0.100`) and was not quiet: other agents were building and testing on it.

| Metric | 3.2.0 Dawn | 3.3.0 Dawn | 3.2.0 Dusk | 3.3.0 Dusk |
| --- | ---: | ---: | ---: | ---: |
| First rendered scene, median | 721 ms | **660 ms** | 454 ms | **405 ms** |
| First rendered scene, range | 648–1210 ms | 571–693 ms | 430–540 ms | 394–479 ms |
| Window shown, median | 440 ms | 381 ms | 367 ms | 333 ms |
| Working set at rest, median | 231.9 MiB | **253.8 MiB** | 151.2 MiB | 152.6 MiB |
| Private bytes at rest, median | 340.4 MiB | 349.7 MiB | 254.2 MiB | 247.2 MiB |
| CPU at rest, % of one core, median | 3.00% | 2.09% | 0.47% | 0.39% |

Raw first frames, ms: 3.2.0 Dawn 696 746 1210 1185 677 648, Dusk 467 430 476 540 440 433; 3.3.0 Dawn 689 639 693 571
579 680, Dusk 408 479 443 402 394 399. 3.2.0's Dawn had two slow launches (1210, 1185) that 3.3.0's didn't; its median
without them would be 686 ms. Dawn's working set grew by about 22 MiB.

An A/B of first frames of the same two executables, `--window --fresh` into an empty
workspace, the builds taken in turn each round, eight rounds: 3.2.0 median 495 ms (431–851), 3.3.0 median 469 ms
(425–547).

ZIP of each publish folder (`ZipFile.CreateFromDirectory`, `Optimal`, before any launch made caches, no installer):
3.2.0 52,541,175 bytes (50.1 MiB), 3.3.0 53,005,783 bytes (50.6 MiB).

`--selftest agentic-perf`, three runs of each build, Agentic standing still with a dozen long chats: 3.2.0 22.1, 13.7
and 17.5% of a core, 3.3.0 22.1, 6.1 and 3.8%. Streaming into a chat and opening groups overlapped between the builds
(streaming 52.2, 33.8, 52.2% against 24.6, 40.0, 46.1%).

Measured executables, SHA-256: 3.2.0 `82E844ADE60CD673AB4CC0E56AB2DE4D51D7CFA389F4E20ABE5691DB92380B67`, 3.3.0
`F160C58E3279030AF08A331D2135D528FC73F0AB4C3815770BBA2697A13C84F5`.

The site's other 3.3.0 figures (a C# file's first diagnostics 5–43 s to under 1 s, an idle csharp-ls from four cores to
none, the first Dusk of a run 1379 to 33 ms, no blank frame switching faces, terminal output 3–5 to 11–18 MB/s) are
the release notes', measured as each change went in, not in this run.

## The README's numbers, 3.1.0 — 18 November 2026

The 4 November procedure again, on Hex 3.1.0 Amphetamine at `98c6516` (Horizon `c04f3e2`), both trees clean when it
was published. `FolderProfile.pubxml` as before, only the output directory overridden. Ten measured launches a mode
after one discarded launch of each. These are the figures in the README.

| Metric | Dawn median | Dawn min–max | Dusk median | Dusk min–max |
| --- | ---: | ---: | ---: | ---: |
| Process start → `main` | 16.5 ms | 15–31 ms | 16.5 ms | 14–23 ms |
| Process start → window shown with the loading screen | 456 ms | 433–576 ms | 389 ms | 366–408 ms |
| Process start → first rendered scene | **852 ms** | 821–1010 ms | **516 ms** | 484–534 ms |
| Idle working set | **201.4 MiB** | 199.2–204.5 MiB | **117.2 MiB** | 115.8–117.5 MiB |
| Idle private bytes | 250.0 MiB | 247.3–253.8 MiB | 171.1 MiB | 170.3–171.8 MiB |
| Idle CPU, % of one logical core | 2.96% | 1.24–9.30% | 0.76% | 0.00–4.67% |

| Published package | Bytes | MiB |
| --- | ---: | ---: |
| Entire publish folder, 245 files | 116,967,039 | 111.5 |
| ZIP of that folder | 51,727,803 | 49.3 |
| `Hex.exe` within the folder | 53,654,528 | 51.2 |

Dawn's first frame is 360 ms later than 2.8.0's 492 and its working set 52 MiB more. The device is made by 316 ms and
the window is shown at 456, then setting the scene up takes about 340 ms where Dusk's takes 115. That is where to
look. The machine was not quiet, the user's own Hex with its language servers and the agent running the script were
up throughout, and the measurements earlier today gave 683 ms (three launches). The driver is 621.14 now
(`32.0.16.2114`), it was 621.01 on 4 November. Executable SHA-256
`171C799EE2F76A9F30876F88E2EA1B75466E05F46687417BDCE1E0DC221F9A74`. `machine.json` says local changes were included
because the README and the script were being edited by then, the binary was published before either was touched.

`measure-readme.ps1` starts Dusk with `--window` now. Without it, a Dusk already running on the machine took the
launch as a tab and the measured process left before its first frame.

Evidence: [samples](benchmarks/2026-11-18/samples.json), [machine](benchmarks/2026-11-18/machine.json),
[package byte counts](benchmarks/2026-11-18/package.json),
[startup markers](benchmarks/2026-11-18/startup-markers.txt).

## Hex 3.5.0 Dexamphetamine — 25 November 2026

A Release `win-x64` NativeAOT publish of `development` at `cfc771b663dc554db5788a5eaab55da968f86aa0` (Horizon
`724ed5edd21c78e75c5755ac54a96107635c9dc7`, build 5541) with the glass-pass slot reuse and settings-drag reuse fixes
included (`Hex.exe` SHA-256 `A8E0F9693939A6C269A25B6F8798527B75CAE5E9D768C5100AC244582FA07EF4`), published the way
`.github/workflows/build.yml` packages the portable release (`Hex/Hex.csproj` plus `Hex.Notebooks.Render` into
`modules/`, no `installer/` folder). Same Windows 11 Pro (`26300`) Ryzen 5 5600X / RTX 3060 (`32.0.16.2114`) / 32 GB
machine as above, `.NET SDK 11.0.100`, with the live Hex closed during the run.

### Standard 10-launch run (`measure-readme.ps1`, 5 s settle, 5 s sample)

Ten measured launches per mode after one discarded warmup of each (`startup.svg`):

| Metric | Dawn median | Dawn min–max | Dusk median | Dusk min–max |
| --- | ---: | ---: | ---: | ---: |
| Process start → `main` | 13 ms | 12–15 ms | 13 ms | 12–15 ms |
| Process start → window shown with the loading screen | 301 ms | 287–306 ms | 274 ms | 255–283 ms |
| Process start → first rendered scene | **453 ms** | 434–478 ms | **320 ms** | 298–326 ms |
| Idle working set | **177.6 MiB** | 177.2–178.1 MiB | **117.6 MiB** | 117.5–117.9 MiB |
| Idle private bytes | 203.0 MiB | 202.4–204.1 MiB | 156.6 MiB | 156.2–158.1 MiB |
| Idle CPU, % of one logical core | 1.39% | 0.92–1.86% | 5.27% | 0.00–16.09% |

Raw first frames, ms: Dawn `455 454 451 447 459 434 449 478 466 447` (median `452.5`); Dusk `323 311 319 320 320 298
321 303 326 317` (median `319.5`). Dusk's CPU range reflects PowerShell's prompt/startup activity in some 5 s windows
(`0%` and `0.62%` on settled launches).

| Published package | Bytes | MiB |
| --- | ---: | ---: |
| Full portable publish (`Hex` + `modules/`, 251 files) | 144,630,632 | 137.9 |
| ZIP of full portable publish (`Optimal`) | 62,876,384 | 60.0 |
| Core publish (`FolderProfile.pubxml`, no `modules/`, 248 files) | 111,760,552 | 106.6 |
| ZIP of core publish (`Optimal`) | 49,229,523 | 46.9 |
| `Hex.exe` within the folder | 62,859,776 | 59.9 |

`modules/` holds `Hex.Notebooks.Render.dll`, `libSkiaSharp.dll` and `libHarfBuzzSharp.dll`, loaded on demand only when
a notebook or typeset equation is opened.

### Site 30 s-settled run (`-Samples 6 -SettleSeconds 30 -IdleSeconds 10`)

Six measured launches per face after one discarded warmup each, matching the site's table:

| Metric | 3.3.0 Dawn | 3.5.0 Dawn | 3.3.0 Dusk | 3.5.0 Dusk |
| --- | ---: | ---: | ---: | ---: |
| First rendered scene, median | 660 ms | **465 ms** | 405 ms | **323 ms** |
| First rendered scene, range | 571–693 ms | 428–485 ms | 394–479 ms | 308–347 ms |
| Window shown, median | 381 ms | **303 ms** | 333 ms | **280 ms** |
| Working set at rest, median | 253.8 MiB | 269.1 MiB | 152.6 MiB | **117.6 MiB** |
| Private bytes at rest, median | 349.7 MiB | **295.8 MiB** | 247.2 MiB | **156.8 MiB** |
| CPU at rest, % of one core, median | 2.09% | **1.23%** | 0.39% | 8.60% |

Raw first frames, ms: Dawn `463 428 485 467 468 461`; Dusk `316 308 340 329 347 316` (median `322.5`).
Opening an empty folder (`--window --fresh --size 1600x900`, one discarded launch, then eight): Dawn median **345 ms**
(`339–363`; raw `341 363 347 339 351 355 342 343`), down from 3.3.0's `450 ms`.
An A/B of `--no-ai` on the Hex repository (`DawnScene.cs` open, six alternating pairs after warmups): normal median
`459 ms` (`452–532`), `--no-ai` median `440.5 ms` (`424–492`), an `18 ms` difference now that agent setup is already off
the startup path.

### Persistent Process (`HEX_PERSISTENT=1`, 3.5.0)

Seven cold starts and 36 wakes (six per run across six runs):

| Measurement | Median | Range | Samples |
| --- | ---: | ---: | ---: |
| Cold start to window, persistent mode on | **302 ms** | 289–363 ms | 7 |
| Woken from sleep to window | **47 ms** | 42–74 ms | 36 |
| Working set asleep (after a wake and close) | **5 MiB** | 4–7 MiB | 36 |
| Working set asleep, 15 s after the first close | 6 MiB | 6 MiB | 6 |
| Private bytes asleep | **203 MiB** | 178–233 MiB | 42 |
| CPU time asleep, over 20 s | 15.6 ms (0.08% of a core) | 0–31 ms | 6 |
| Working set open, 6 s after the cold window | 160 MiB | 159–160 MiB | 6 |

Raw cold windows, ms: `363 302 297 323 331 298 289`. Raw wakes, ms, six to a run: `59 42 43 43 42 56`, `47 58 45 44 45
44`, `63 62 60 63 58 62`, `47 74 59 64 63 59`, `48 45 60 45 44 45`, `48 45 45 45 47 46`.

### Hex side of "Next to VS Code" (3.5.0)

Hex re-measured with the 21 November procedure (one discarded warmup, then three launches per project, whole process
tree including `csharp-ls` summed 30 s after start and CPU over the next 10 s); VS Code 1.147.0 figures from the 21
November run on the same machine. `Horizon` is now 1,129 C# files and 219,356 lines across 16 projects:

| Measurement, median of 3 | Hex 3.3.0 | **Hex 3.5.0** | VS Code 1.147.0 (21 Nov) |
| --- | ---: | ---: | ---: |
| Ready, small project | 536 ms | **396 ms** (384–404) | 1,268 ms (1,264–1,301) |
| Ready, Horizon | 951 ms | **472 ms** (448–508) | 1,547 ms (1,375–1,654) |
| Private memory, small project | 383 MiB | **262 MiB** | 2,629 MiB |
| Private memory, Horizon | 473 MiB | **499 MiB** | 3,126 MiB |
| CPU 30 s in, small project, of one core (whole CPU) | 0.9% (0.08%) | **0.62% (0.05%)** | 15.8% (1.3%) |
| CPU 30 s in, Horizon, of one core (whole CPU) | 1.4% (0.12%) | **1.41% (0.12%)** | 110.6% (9.2%) |
| Processes, Horizon | 3 | **3** | 47 |
| Program folder | 116 MiB | **138 MiB** (107 MiB core) | 1,092 MiB (+2,587 MiB extensions) |

Raw Hex 3.5.0 ready, ms: small `384 396 404`, Horizon `448 508 472`.

### Self-tests and Apple M6 macOS (`osx-arm64` NativeAOT, 3.5.0)

On Windows x64 Release NativeAOT: `typing` C# (18,960 lines) **4.2 ms** median / **5.8 ms** p95, `.hor` (5,001 lines)
**4.2 ms** / **4.7 ms**; `uicost` paint `0.65 ms` idle, `0.61 ms` typing, `0.54 ms` wheel; `agentic-perf` (12 chats of
360 rows at 240 Hz) update `0.08 ms` idle, `0.10 ms` switching (`4.8 KB/turn`), `0.11 ms` streaming, `0.08 ms` groups,
working set `168.7–179.2 MiB`, managed heap `43.7–57.3 MiB`.

On an Apple M6 Mac (`osx-arm64` NativeAOT `Hex.app`, Retina 200%, 120 Hz ProMotion, MoltenVK 1.4.0): warm Dawn first
frame on the Hex repository **579–582 ms** (`main` `11 ms`), settled RSS **262.0 MiB** (`251.4–272.0 MiB`); Dusk first
frame **546 ms** (`523–546 ms`), settled RSS **158.6 MiB**; `typing` **4.2 ms** median / **4.4 ms** p95 on C# and
**4.2 ms** / **4.2 ms** on `.hor`.

Evidence (Windows 3.5.0): [samples](benchmarks/2026-11-25/samples.json), [machine](benchmarks/2026-11-25/machine.json),
[package byte counts](benchmarks/2026-11-25/package.json),
[startup markers](benchmarks/2026-11-25/startup-markers.txt).

## Hex 3.5.2 and Horizon engine passes — 26 November 2026

Seven optimization and correctness passes across Horizon (baseline `6685bfa` through Pass 6 `45f1c45d2b96fcac170346052b681929637a5a21` to Pass 7 `2b0de1f44f986eb5a50d781244febb274fa2ead9`) paired with a Release `win-x64` NativeAOT publish of `Hex 3.5.2 Dexamphetamine` at `06c51535dc033c3d9f1747b3e9a0116133575293` (build `5543`). Measured on the same Windows 11 Pro (`26300`) Ryzen 5 5600X / RTX 3060 / 32 GB / `.NET SDK 11.0.100` machine, with isolated `HEX_HOME` and `HEX_REMOTE_PIPE`, audio muted (`HORIZON_AUDIO=off`), and VSync off (`HORIZON_VSYNC=off`) so scene frame rates and UI passes run uncapped. Published binary sizes: `Hex.exe` **63,311,360 bytes (60.38 MiB)**, SHA-256 `1FEB058F368E879C6BBB2C218B7FFC0921560021535517184A865EE7C55D67DB`; `Horizon.Testing.exe` **26,209,280 bytes (25.00 MiB)**, SHA-256 `DF1FD3E88BD3909C24DFF81E00ADAC8078371AAB1F2C82F5D167050157F66BA6`.

### Startup & idle (`--window --fresh` and `--dusk --window`, 1 warmup + 3 launches)

| Metric | Dawn baseline | Dawn Pass 6 | **Dawn Pass 7** | Dusk baseline | Dusk Pass 6 | **Dusk Pass 7** |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| First rendered scene, median | 389 ms | 391 ms | **380 ms** (`376 380 388`) | 309 ms | 308 ms | **302 ms** (`299 302 305`) |
| Idle working set, median | 171.4 MiB | 170.1 MiB | **162.0 MiB** | 120.5 MiB | 120.6 MiB | **122.5 MiB** |
| Idle private bytes, median | 202.8 MiB | 201.4 MiB | **194.1 MiB** | 153.9 MiB | 153.9 MiB | **155.5 MiB** |
| Idle CPU, % of one logical core | 1.46% | 0.00% (`0, 0, 1.96%`) | **0.98%** (`0.974, 0.977, 3.427%`) | 3.43% | 9.32% | **6.41%** (`0.493, 6.875, 6.406%`) |

### Hex `--selftest uicost typing garbage` progression (`Baseline` -> `Pass 7`)

| Scenario / Metric | Baseline | Pass 3 | Pass 5 | Pass 6 | **Pass 7** | Change vs baseline |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `idle` Paint / Layout / Draw (ms) | `0.503 / 0.083 / 0.231` | `0.440 / — / 0.270` | `0.432 / 0.090 / 0.170` | `0.276 / 0.073 / 0.130` | **`0.244 / 0.044 / 0.128`** | **-51.5% paint, -44.6% draw (`-30.7%` quads vs P6)** |
| `typing` Paint / Layout / Draw (ms) | `0.579 / 0.054 / 0.330` | `0.422 / — / 0.308` | `0.354 / 0.043 / 0.238` | `0.289 / 0.042 / 0.166` | **`0.282 / 0.025 / 0.163`** | **-51.3% paint, -50.6% draw (`-27.8%` upload KB vs P6)** |
| `wheel` (`585` ticks) Paint / Layout / Draw (ms) | `0.472 / 0.048 / 0.287` | `0.434 / — / 0.249` | `0.427 / — / 0.278` | `0.331 / 0.042 / 0.179` | **`0.315 / 0.026 / 0.170`** | **-33.3% paint, -40.8% draw (`-31.3%` upload KB vs P6)** |
| `drag` (`SettingsWindow`) Paint / Layout / Draw (ms) | `0.777 / 0.130 / 0.435` | `0.551 / — / 0.381` | `0.533 / — / 0.359` | `0.433 / 0.116 / 0.253` | **`0.383 / 0.083 / 0.230`** | **-50.7% paint, -47.1% draw (`-33.7%` upload KB vs P6)** |
| `notebook` (`444` ticks) Paint / Layout / Draw (ms) | `0.705 / 0.093 / 0.258` | `0.663 / — / 0.228` | `0.636 / — / 0.229` | `0.504 / 0.081 / 0.163` | **`0.434 / 0.041 / 0.139`** | **-38.4% paint, -46.1% draw (`-44.4%` quads & upload KB vs P6)** |
| `typing csharp` (119 keys, 18,960 lines) med / p95 / worst | `4.2 / 5.8 / 14.7 ms` | `4.2 / 6.2 / 37.1 ms` | `4.2 / 5.5 / 32.3 ms` | `4.2 / 5.0 / 11.3 ms` | **`4.2 / 5.5 / 30.5 ms`** | **Med unchanged `4.2 ms` (P6 lowest worst `11.3 ms`)** |
| `typing hor` (119 keys, 5,001 lines) med / p95 / worst | `4.2 / 4.5 / 12.9 ms` | `4.2 / 4.6 / 19.7 ms` | `4.2 / 4.6 / 7.7 ms` | `4.2 / 4.3 / 5.0 ms` | **`4.2 / 4.3 / 7.8 ms`** | **-39.5% worst** |
| `garbage` (`designer / code / layoutCode`, B/tick) | `98 / 78 / 32` | `98 / 73 / 107` | `98 / 78 / 32` | `57 / 78 / 32` | **`57 / 78 / 98`** | **-41.8% designer** |

### Horizon engine tests, self-checks and scenes (`Baseline` -> `Pass 7`)

`Horizon.Tests` (Release) grew from **2,154 / 2,154** passed at baseline to **2,640 / 2,640** passed (`0` failed); `Horizon.Testing --checks` rose from `845 / 848` (`3` failed) to **`848 / 848` (`0` failed)**.

| Scene (`6.5 s` uncapped) | Metric | Baseline | Pass 6 | **Pass 7** | Change vs baseline |
| --- | --- | ---: | ---: | ---: | ---: |
| `dungeon` | GPU / Render work / Render FPS | `3.597 ms / 2.890 ms / 354.7 fps` | `1.847 ms / 1.883 ms / 530.7 fps` | **`1.840 ms / 1.663 ms / 614.0 fps`** | **-48.8% GPU, +73.1% FPS** |
| `dungeon` | Startup / Sim / Logic allocs per turn | `— / 83.5 B / 73.5 B` | `934 ms / 22.0 B / 11.2 B` | **`397 ms / 21.7 B / 4.8 B`** | **-93.5% Logic (`-57.5%` startup vs P6)** |
| `fluid` | Sim / Physics allocs per turn | `593.1 B / 569.4 B` | `23.1 B / 0.0 B` | **`18.4 B / 0.0 B`** | **-96.9% Sim / -100% Physics** |
| `fluid` | Physics work / Render FPS / WS | `0.700 ms` (P5 `0.993`) / `5,295.0 fps` / `151.9 MiB` | `0.810 ms / 6,027.3 fps / 123.9 MiB` | **`0.613 ms / 6,989.3 fps / 126.1 MiB`** | **+32.0% FPS (`-24.3%` Physics, `-43.8%` startup vs P6)** |
| `meshes` | Startup / Render work / Render FPS / WS | `625 ms / 0.187 ms / 5,661.0 fps / 149.8 MiB` | `547 ms / 0.150 ms / 6,690.7 fps / 128.0 MiB` | **`304 ms / 0.137 ms / 7,355.0 fps / 134.5 MiB`** | **-51.4% startup, +29.9% FPS** |
| `ui-controls` | Startup / Sim allocs / Render FPS / WS | `597 ms / 4,037.9 B / 5,984.7 fps / 133.1 MiB` | `551 ms / 21.7 B / 6,932.7 fps / 121.0 MiB` | **`327 ms / 15.2 B / 9,299.7 fps / 122.9 MiB`** | **-45.2% startup, -99.62% Sim alloc, +55.4% FPS** |

### Passes 8–12 progression (`Baseline` -> `Pass 7` -> `Pass 12`, Release `win-x64` NativeAOT)

Following Pass 7, five additional optimization passes (`horizon` through `de1e3fc` + `Pass 12`, `hex` at `351dc2b6`) hardened verification to **`2,679 / 2,679`** `Horizon.Tests` (`Release`), **`3,419 / 3,421`** `Hex.Tests` (`Debug`, `2` skipped), and **`848 / 848`** `Horizon.Testing --checks` (`0` failed), targeting UI dual-source/glass prefix caching, Vulkan barrier/state caching, raw UTF-8 LSP token streaming, `UIDrawList` whole-pixel translation reuse, bounded PTY pooling, HIDL unboxed numerics/scope pooling, zero-dict UI script application, row-major tilemap occlusion/float SDF envelopes, and sparse static physics resets. Published Pass 12 binaries: `Hex.exe` **60.53 MiB**, `Horizon.Testing.exe` **25.09 MiB**.

| Metric | Baseline (`6685bfa` / `06c51535`) | Pass 7 (`45f1c45` / `ae9857b6`) | **Pass 12 (`pass12`)** | Change vs baseline |
| --- | ---: | ---: | ---: | --- |
| Dawn FirstFrame / WS / Priv / Idle CPU | `389 ms / 171.4 MiB / 202.8 MiB / 1.463%` | `380 ms / 162.0 MiB / 194.1 MiB / 0.977%` | **`379 ms / 155.8 MiB / 172.4 MiB / 0.493%`** | **-15.6 MiB WS, -30.4 MiB Priv, -66.3% CPU** |
| Dusk FirstFrame / WS / Priv | `309 ms / 120.5 MiB / 153.9 MiB` | `302 ms / 122.5 MiB / 155.5 MiB` | **`286 ms / 128.4 MiB / 146.2 MiB`** | **-7.4% startup** |
| `idle` Paint / Layout / Draw (ms) | `0.503 / 0.083 / 0.231` | `0.244 / 0.044 / 0.128` | **`0.232 / 0.029 / 0.066`** | **-53.9% paint, -71.4% draw** |
| `typing` Paint / Layout / Draw (ms) | `0.579 / 0.054 / 0.330` | `0.282 / 0.025 / 0.163` | **`0.251 / 0.015 / 0.040`** | **-56.6% paint, -87.9% draw** |
| `wheel` Paint / Layout / Draw (ms) | `0.472 / 0.048 / 0.287` | `0.315 / 0.026 / 0.170` | **`0.258 / 0.015 / 0.044`** | **-45.3% paint, -84.7% draw** |
| `drag` Paint / Layout / Draw (ms) | `0.777 / 0.130 / 0.435` | `0.383 / 0.083 / 0.230` | **`0.379 / 0.062 / 0.085`** | **-51.2% paint, -80.5% draw** |
| `notebook` Paint / Layout / Draw (ms) | `0.705 / 0.093 / 0.258` | `0.434 / 0.041 / 0.139` | **`0.442 / 0.031 / 0.041`** | **-37.3% paint, -84.1% draw** |
| `typing csharp` / `hor` p95 (ms) | `5.8 / 4.5` | `5.5 / 4.3` | **`4.4 / 4.3`** (`4.2 ms` med) | **-24.1% C# p95** |
| `dungeon` Startup / GPU / Render FPS | `648 ms / 3.597 ms / 354.7 fps` | `397 ms / 1.840 ms / 614.0 fps` | **`460 ms / 2.033 ms / 584.0 fps`** | **-43.5% GPU, +64.6% FPS** |
| `fluid` Startup / Physics work / FPS | `641 ms / 0.700 ms / 5,295.0 fps` | `315 ms / 0.613 ms / 6,989.3 fps` | **`319 ms / 0.620 ms / 6,413.0 fps`** | **-50.2% startup, 0.0 B Physics, +21.1% FPS** |
| `meshes` Startup / Render work / FPS | `625 ms / 0.187 ms / 5,661.0 fps` | `304 ms / 0.137 ms / 7,355.0 fps` | **`296 ms / 0.150 ms / 6,597.7 fps`** | **-52.6% startup, +16.5% FPS** |
| `ui-controls` Startup / Sim alloc / FPS | `597 ms / 4,037.9 B / 5,984.7 fps` | `327 ms / 15.2 B / 9,299.7 fps` | **`323 ms / 22.4 B / 8,343.0 fps`** | **-45.9% startup, -99.45% Sim alloc, +39.4% FPS** |

## Evidence

- [All 20 measured samples](benchmarks/2026-11-04/samples.json)
- [Recorded machine metadata and binary hash](benchmarks/2026-11-04/machine.json)
- [Package byte counts](benchmarks/2026-11-04/package.json)
- [Startup markers, including separately labeled discarded warmups](benchmarks/2026-11-04/startup-markers.txt)
- [Measurement script](../scripts/measure-readme.ps1)
- [Screenshot provenance](../images/readme/README.md)

## Appearance pacing on Windows, 30 November 2026

The integration baseline was Hex `c136cc1e` and Horizon `4ddfdc7`. The merged appearance build used
Hex `ccf8c178` and Horizon `784f766`. Both used the RTX 3060, Solid, MAILBOX, the same
25,000-line file and a 1280 × 800 scratch window. The scrolling workload sent native wheel
messages to that window at 45 ms intervals.

| Check | Integration | Appearance |
| --- | ---: | ---: |
| Settled idle cadence, 165 Hz | 1.89 fps | 1.89 fps |
| Idle motion holders, each of ten seconds | 0 | 0 |
| Scroll p95, 60 Hz | 17.05 ms | 17.04 ms median of three, 17.03–17.06 ms |
| Scroll p95, 165 Hz | 6.51 ms | 6.51 ms |

The idle figures use the median interval of frames classified Idle. The paired traces both
measured 530.60 ms, matching the editor's 530 ms caret blink interval. There were no motion
holders in any one-second bucket. The ten-second totals included five Streaming frames from
the MCP command. Depending on the phase of the caret, the candidate's raw count was 25 or 26,
versus 25 on integration. The candidate also recorded 25 on the quiet repeat.

Package C's 2.70 fps counted eight Streaming frames and 19 Idle frames. The earlier 2.50 fps
baseline counted six Streaming frames and 19 Idle frames. A scratch keyboard shortcut confirmed
that the input used to start the trace also contributes its own Interactive frames. Compare the
settled Idle intervals when measuring the editor's resting cadence.
