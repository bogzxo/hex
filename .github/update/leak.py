"""leak.py VERSION SAMPLE [FOLDER]: does Hex give the files back that publishing opens? Only on macOS, only on GitHub's machine.

Without FOLDER the public VERSION is installed, with it the release in FOLDER, a draft with the real signature. Hex starts with 256 open files allowed and never
gets more than 2,560. With bistro it publishes twice, with forest it publishes once and is stopped while the models are cooked.
"""
import collections, json, os, pathlib, platform, re, shutil, subprocess, sys, threading, time, urllib.request

VERSION, SAMPLE = sys.argv[1], sys.argv[2]
folder = pathlib.Path(sys.argv[3]).absolute() if len(sys.argv) > 3 else None
if os.environ.get("GITHUB_ACTIONS") != "true" or platform.system() != "Darwin":
    sys.exit("only on GitHub's Mac")
HOME, RELEASES, MOST = pathlib.Path.home(), "https://github.com/bogzxo/hex/releases/download", 2560
work, seen, faults = pathlib.Path(os.environ["RUNNER_TEMP"]) / "trial", pathlib.Path("seen").absolute(), []
work.mkdir()
seen.mkdir(exist_ok=True)


def check(what, holds):
    print(("good: " if holds else "RED: ") + what, flush=True)
    if not holds:
        faults.append(what)
    return holds


def run(*line, seconds=600, fine=(0,), env=None):
    began, said = time.time(), work / f"said-{time.time_ns()}.txt"
    with open(said, "wb") as to:
        done = subprocess.run([str(part) for part in line], stdin=subprocess.DEVNULL, stdout=to, stderr=to, timeout=seconds, env=env)
    text = said.read_text(encoding="utf-8", errors="replace").strip()
    print(f"  {' '.join(pathlib.Path(str(line[0])).name if at == 0 else str(part) for at, part in enumerate(line))}: exit {done.returncode}, {time.time() - began:.1f} s\n    " + text[-1200:].replace("\n", "\n    "), flush=True)
    if done.returncode not in fine:
        check(f"{pathlib.Path(str(line[0])).name} ended with {done.returncode}", False)
    return text


LOOK = r"""
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <unistd.h>
static void say(const char *when) {
  struct rlimit now; const char *to = getenv("LIMITS_SEEN"); if (!to || getrlimit(RLIMIT_NOFILE, &now)) return;
  FILE *file = fopen(to, "a"); if (!file) return;
  fprintf(file, "%s %s %llu\n", getprogname(), when, (unsigned long long)now.rlim_cur); fclose(file);
}
#include <fcntl.h>
#include <sys/stat.h>
static void count(int second) {
  const char *to = getenv("LIMITS_SEEN"); if (!to || strcmp(getprogname(), "hex-ide")) return;
  char name[4096]; snprintf(name, sizeof name, "%s.count", to); FILE *file = fopen(name, "a"); if (!file) return;
  int all = 0, folders = 0, files = 0, others = 0; struct stat what; char path[4096];
  struct rlimit now; getrlimit(RLIMIT_NOFILE, &now); int most = now.rlim_cur > 20000 ? 20000 : (int)now.rlim_cur;
  int whole = second % 15 == 0;
  for (int fd = 0; fd < most; fd++) { if (fstat(fd, &what)) continue; all++;
    if (S_ISDIR(what.st_mode)) folders++; else if (S_ISREG(what.st_mode)) files++; else others++;
    if (whole && (S_ISFIFO(what.st_mode) || S_ISSOCK(what.st_mode))) fprintf(file, "open %d %s\n", second, S_ISFIFO(what.st_mode) ? "pipe" : "socket");
    if (whole && (S_ISDIR(what.st_mode) || S_ISREG(what.st_mode)) && !fcntl(fd, F_GETPATH, path)) fprintf(file, "open %d %s\n", second, path); }
  fprintf(file, "count %d s: %d open, %d folders, %d files, %d others, limit %llu\n", second, all, folders, files, others, (unsigned long long)now.rlim_cur); fclose(file);
}
static void *later(void *nothing) { int at = 0; count(0); sleep(1); count(1); sleep(11); say("later"); for (at = 15; at < 900; at += 5) { count(at); sleep(5); } return nothing; }
__attribute__((constructor)) static void begin(void) { pthread_t one; say("start"); pthread_create(&one, 0, later, 0); }
"""


def install():
    """Installs VERSION and gives the folder with its samples."""
    installer = work / "HexRS-Setup-macos-arm64"
    if folder:
        shutil.copy2(folder / installer.name, installer)
        files = folder / "hexrs-files-macos-arm64.json"
    else:
        urllib.request.urlretrieve(f"{RELEASES}/v{VERSION}/{installer.name}", installer)
        files = f"{RELEASES}/v{VERSION}/hexrs-files-macos-arm64.json"
    installer.chmod(0o755)
    run(installer, "--quiet", "--from", files)
    hidl = (HOME / ".local/bin/hidl").resolve()
    root = next(parent.parent for parent in hidl.parents if parent.name == "versions")
    check(f"hidl is {VERSION}", run(hidl, "--version") == f"hidl {VERSION}")
    if SAMPLE == "bistro":
        setup = next(path for path in (root / "HexRS-Setup", root / "versions" / VERSION / "HexRS-Setup") if path.exists())
        run(setup, "--quiet", "--add", "bistro", "--from", files)
    return root / "versions" / VERSION / "samples" / SAMPLE


# When Publish is pressed, and when the count has to be back. Loading the scene of Bistro takes about 120 s on this machine.
PLAN = {"bistro": ((150, 290), 430), "forest": ((120,), 240)}[SAMPLE]
STOPS_AFTER = 60  # the models of Forest cook for more than two minutes there


def publishes(at):
    return [f"{at - 20} chord Cmd+Shift+P", f"{at - 17} text Publish...", f"{at - 12} tap key:Enter", f"{at} tap key:Enter", f"{at + (STOPS_AFTER if SAMPLE == 'forest' else 125)} tap key:Escape"]


def aside(game, done, end):
    """Moves each finished game away, so that the next publish has to make its own."""
    while time.time() < end and len(done) < len(PLAN[0]):
        for app in (game / "dist").glob("*.app"):
            pack = app / "Contents/Resources/game.hpak"
            size = pack.stat().st_size if pack.exists() else 0
            time.sleep(12)
            if size and pack.exists() and pack.stat().st_size == size:
                to = work / f"game-{len(done) + 1}"
                to.mkdir()
                shutil.move(str(app), to)
                done.append((round(time.time() - began), to / app.name))
                print(f"  game {len(done)} was finished before {done[-1][0]} s", flush=True)
        time.sleep(1)


game, limits = work / "game", seen / "limits.txt"
shutil.copytree(install(), game)
(work / "look.c").write_text(LOOK)
subprocess.run(["clang", "-arch", "arm64", "-dynamiclib", "-o", work / "look.dylib", work / "look.c"], check=True)
(work / "keys.txt").write_text("\n".join(step for at in PLAN[0] for step in publishes(at)) + "\n")
app = next(path for path in (pathlib.Path("/Applications/HexRS.app"), HOME / "Applications/HexRS.app") if path.exists()) / "Contents/MacOS/HexRS"
env = {**os.environ, "HORIZON_INPUT_SCRIPT": str(work / "keys.txt"), "HORIZON_QUIT_AFTER": str(PLAN[1]), "HORIZON_AUDIO": "off", "HEX_NO_SINGLE_INSTANCE": "1",
       "HORIZON_SCREENSHOT": f"{seen / SAMPLE}.png@60+12x30", "HORIZON_WINDOW_SIZE": "1600x1000", "LIMITS_SEEN": str(limits), "LOOK": str(work / "look.dylib")}
began, done = time.time(), []
mover = threading.Thread(target=aside, args=(game, done, began + PLAN[1] + 60), daemon=True)
mover.start()
# The bash of macOS takes DYLD_ variables off what it is given, so it sets them itself. The hard limit is what a program can't raise.
said = run("/bin/bash", "-c", f'ulimit -Sn 256 && ulimit -Hn {MOST} && [ "$(ulimit -Sn) $(ulimit -Hn)" = "256 {MOST}" ] || exit 9; export DYLD_INSERT_LIBRARIES="$LOOK"; exec "$0" "$@"',
           app, "--window", "--face", "engine", "--folder", game, env=env, seconds=1200)
until = time.time() + 200
while time.time() < until and subprocess.run(["pgrep", "-x", "hex-ide"], capture_output=True).returncode == 0:
    time.sleep(1)
print("    " + limits.read_text().replace("\n", "\n    "), flush=True)
lines = pathlib.Path(f"{limits}.count").read_text().splitlines()
counted = {int(line.split()[1]): (int(line.split()[3]), int(line.split()[-1])) for line in lines if line.startswith("count")}
print("  open files: " + ", ".join(f"{at} s {many}" for at, (many, _) in sorted(counted.items())), flush=True)
for at in sorted({int(line.split()[1]) for line in lines if line.startswith("open")}):
    kinds = collections.Counter(re.sub(r"[^/]*(\.\w+)$", r"*\1", line.split(" ", 2)[2]) for line in lines if line.startswith(f"open {at} "))
    if at % 60 == 0:
        print(f"  most at {at} s: " + "; ".join(f"{many}x {kind[-90:]}" for kind, many in kinds.most_common(4)), flush=True)
check(f"nothing said that too many files are open", "os error 24" not in said and "Too many open files" not in said)
check(f"Hex never had more than {MOST} files allowed", max(most for at, (_, most) in counted.items()) <= MOST)
check("the count went on until the end", max(counted) >= PLAN[1] - 25)
first = PLAN[0][0]
before = max(many for at, (many, _) in counted.items() if first - 45 <= at <= first - 25)
for number, at in enumerate(PLAN[0], 1):
    end = PLAN[0][number] - 25 if number < len(PLAN[0]) else PLAN[1] - 10
    during = max((many for second, (many, _) in counted.items() if at <= second <= end), default=0)
    after = [many for second, (many, _) in counted.items() if end - 20 <= second <= end]
    check(f"publish {number}: {before} open files before, up to {during} during it, {after} afterwards", bool(after) and max(after) <= before + max(10, before // 50))
if SAMPLE == "bistro":
    check(f"{len(done)} of 2 games are published", len(done) == 2)
    for number, (_, made) in enumerate(done, 1):
        program = next(path for path in (made / "Contents/MacOS").iterdir() if path.is_file())
        run(program, env={**os.environ, "HORIZON_QUIT_AFTER": "10", "HORIZON_AUDIO": "off", "HORIZON_SCREENSHOT": f"{seen}/game-{number}.png@6"}, seconds=200)
        check(f"game {number} has drawn", any(seen.glob(f"game-{number}*.png")))
else:
    check("the publish was stopped, there is no game", not list((game / "dist").glob("*.app")))
print("== all good" if not faults else f"== RED: {faults}")
sys.exit(bool(faults))
