"""update52.py FROM NEW FOLDER: a published Hex is installed on a machine that has none, then the release in FOLDER takes its place, as its own signed list says.

FROM is a published version of Hex 5. FOLDER has the files of the release NEW, with the real signature and before anybody else can load them. This writes where Hex
is really installed, so it only runs on GitHub's machines. Ends with 1 if anything is red, and tries the rest nevertheless.
"""
import hashlib, json, os, pathlib, platform, shutil, subprocess, sys, time, urllib.request

before, new, folder = sys.argv[1], sys.argv[2], pathlib.Path(sys.argv[3]).absolute()
if os.environ.get("GITHUB_ACTIONS") != "true":
    sys.exit("only on GitHub's machine")
SYSTEM = {"Windows": "windows-x64", "Linux": "linux-x64", "Darwin": "macos-arm64"}[platform.system()]
LIST = folder / (f"hexrs-{SYSTEM}.json" if SYSTEM == "windows-x64" else f"hexrs-files-{SYSTEM}.json")
EXE = ".exe" if SYSTEM == "windows-x64" else ""
RELEASES = "https://github.com/bogzxo/hex/releases/download"
HOME = pathlib.Path.home()
DATA = {"windows-x64": pathlib.Path(os.environ.get("LOCALAPPDATA", HOME)) / "HexRS", "linux-x64": HOME / ".local/share/hexrs", "macos-arm64": HOME / "Library/Application Support/HexRS"}[SYSTEM]
SETTINGS = "#define dusk\n#define hex_settings\nlet settings = {\n    editor: {\n        tab_size: 3,\n    },\n};\n"
NEW = ["bistro"]
work, seen, faults = pathlib.Path(os.environ["RUNNER_TEMP"]) / "trial", pathlib.Path("seen").absolute(), []
work.mkdir()
seen.mkdir(exist_ok=True)
listed = json.loads(LIST.read_text(encoding="utf-8"))
FOREST = [] if before >= "5.1" and SYSTEM == "windows-x64" else ["forest"]


def check(what, holds):
    print(("good: " if holds else "RED: ") + what, flush=True)
    if not holds:
        faults.append(what)
    return holds


def fetch(name):
    to = work / name
    urllib.request.urlretrieve(f"{RELEASES}/v{before}/{name}", to)
    print(f"  {name}, {to.stat().st_size:,} bytes", flush=True)
    return to


def run(*line, seconds=600, fine=(0,), env=None):
    began, said = time.time(), work / f"said-{time.time_ns()}.txt"
    with open(said, "wb") as to:
        done = subprocess.run([str(part) for part in line], stdin=subprocess.DEVNULL, stdout=to, stderr=to, timeout=seconds, env=env)
    text = said.read_text(encoding="utf-8", errors="replace").strip()
    print(f"  {' '.join(pathlib.Path(str(line[0])).name if at == 0 else str(part) for at, part in enumerate(line))}: exit {done.returncode}, {time.time() - began:.1f} s\n    " + text[-1200:].replace("\n", "\n    "), flush=True)
    if done.returncode not in fine:
        check(f"{pathlib.Path(str(line[0])).name} ended with {done.returncode}", False)
    return text


def root():
    if SYSTEM == "windows-x64":
        return pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs/HexRS"
    return (HOME / ".local/bin/hidl").resolve().parent.parent if "versions" not in (HOME / ".local/bin/hidl").resolve().parts else next(
        parent.parent for parent in (HOME / ".local/bin/hidl").resolve().parents if parent.name == "versions")


def hidl():
    return root() / "bin/hidl.exe" if SYSTEM == "windows-x64" else HOME / ".local/bin/hidl"


def is_version(version):
    check(f"hidl is {version}", run(hidl(), "--version") == f"hidl {version}")


def start(name, seconds=20):
    """Hex draws a frame and ends by itself."""
    shot = seen / f"{name}.png"
    env = {**os.environ, "HORIZON_QUIT_AFTER": str(seconds), "HORIZON_SCREENSHOT": f"{shot.as_posix()}@10", "HORIZON_WINDOW_SIZE": "1600x1000", "HORIZON_AUDIO": "off", "HEX_NO_SINGLE_INSTANCE": "1"}
    program = root() / "HexRS.exe" if SYSTEM == "windows-x64" else HOME / ".local/bin/hex"
    run(program, *([] if SYSTEM == "windows-x64" else ["--window"]), env=env, seconds=300)
    until = time.time() + seconds + 120
    while not any(seen.glob(f"{name}*.png")) and time.time() < until:
        time.sleep(1)
    time.sleep(seconds)
    check(f"{name}: Hex has drawn", any(seen.glob(f"{name}*.png")))


def right(but=()):
    """Every file of the installed release is the one that its list names, and none of a module in `but` is there."""
    place, count, wrong = root(), 0, []
    for module in listed["modules"]:
        if module["id"] in but:
            check(f"{module['name']} isn't installed", not (place / "versions" / new / next(f["name"] for f in module["files"] if not f.get("top"))).exists())
            continue
        for file in module["files"]:
            if file.get("top"):
                continue
            path = place / "versions" / new / file["name"]
            count += 1
            if not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest() != file["sha256"]:
                wrong.append(file["name"])
    check(f"{count} files are the ones of {new}, wrong: {wrong[:5]}", not wrong)


def is_kept():
    check("the settings and the history are still there", "tab_size: 3" in (DATA / "settings.hor").read_text(encoding="utf-8") and (DATA / "history/a").read_text() == "old")


print(f"== {before} to {new} on {platform.platform()}", flush=True)
if SYSTEM == "windows-x64":
    run(fetch(f"HexRS-{before}-offline.exe"), "--quiet")
    setup = root() / "HexRS-Setup.exe"
elif SYSTEM == "linux-x64":
    subprocess.run(["tar", "xzf", fetch(f"HexRS-{before}-linux-x64.tar.gz"), "-C", work], check=True)
    run("bash", work / f"HexRS-{before}-linux-x64/install.sh")
else:
    disk = work / "disk"
    disk.mkdir()
    subprocess.run(["hdiutil", "attach", "-quiet", "-readonly", "-nobrowse", "-mountpoint", disk, fetch(f"HexRS-{before}-macos-arm64.dmg")], check=True)
    subprocess.run(["cp", "-R", disk / "HexRS.app", "/Applications/"], check=True)
    subprocess.run(["hdiutil", "detach", "-quiet", disk], check=True)
(DATA / "history").mkdir(parents=True, exist_ok=True)
(DATA / "history/a").write_text("old")
(DATA / "settings.hor").write_text(SETTINGS)

if SYSTEM == "windows-x64":
    is_version(before)
    start(f"{before}-before")
    # The installer of the old version reads the new list with its own keys.
    run(setup, "--quiet", "--check", "--from", LIST)
    run(setup, "--quiet", "--update", "--from", LIST)
    start(f"{before}-to-{new}")
    # Hex itself moves to the new version at its start.
    is_version(new)
    right(NEW + FOREST)
else:
    installer = folder / f"HexRS-Setup-{SYSTEM}"
    installer.chmod(0o755)
    run(installer, "--quiet", "--from", LIST)
    is_version(new)
    start(f"{before}-to-{new}")
    right(["bistro"])
    copy = pathlib.Path("/Applications/HexRS.app/Contents/Resources/bin") if SYSTEM == "macos-arm64" else HOME / ".local/opt/hexrs/installed_files.txt"
    check(f"nothing of the copy of {before} is left", not copy.exists())
    setup = next(path for path in (root() / "HexRS-Setup", root() / "versions" / new / "HexRS-Setup") if path.exists())
is_kept()
added = [name for name in NEW + FOREST if not (root() / "versions" / new / {"bistro": "samples/bistro", "clothes": "clothes", "characters": "characters", "forest": "samples/forest"}[name]).exists()]
for name in added:
    run(setup, "--quiet", "--add", name, "--from", LIST)
right()
run(setup, "--quiet", "--status")
if SYSTEM == "windows-x64":
    run(setup, "--quiet", "--go-back")
    start(f"back-to-{before}")
    is_version(before)
run(setup, "--quiet", "--uninstall")
time.sleep(15)
is_kept()
check("the programs are gone", not (DATA.parent / "Programs/HexRS/versions").exists() if SYSTEM == "windows-x64" else not (HOME / ".local/bin/hidl").exists())
print("== all good" if not faults else f"== RED: {faults}")
sys.exit(bool(faults))
