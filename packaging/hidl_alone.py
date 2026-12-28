"""Packs HIDL for somebody who doesn't want Hex: the compiler, the program that shows windows, the skill
for agents, and the licences.

    python hidl_alone.py --programs programs --licences build/licences --version 5.0.0 --out alone
    python hidl_alone.py ... --platform macos-arm64

Windows gets a .zip. Linux and macOS get a .tar.gz, which keeps that the programs can be started. The package belongs into the release of HIDL and never into that of Hex, whose earlier versions take a .zip for their update."""
import argparse
import gzip
import hashlib
import io
import sys
import tarfile
import zipfile
from pathlib import Path

# hidl looks for horizon-app beside itself. Without it no program has a window.
PROGRAMS = ("hidl", "horizon-app")
PLATFORMS = ("windows-x64", "linux-x64", "macos-arm64")
# `hidl skill` reads the folder skills beside it. The skill for games stays with Hex, which runs them.
SKILL = Path(__file__).resolve().parent.parent / "skills" / "hidl"
# So that the same files always make the same package.
TIME = (2026, 12, 1, 0, 0, 0)
SECONDS = 1796083200


def zipped(files):
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as to:
        for path, name in files:
            to.writestr(zipfile.ZipInfo(name, TIME), path.read_bytes(), zipfile.ZIP_DEFLATED, 9)
    return data.getvalue()


def tarred(files, folder):
    data = io.BytesIO()
    with gzip.GzipFile(filename="", mode="wb", compresslevel=9, fileobj=data, mtime=0) as packed, tarfile.open(fileobj=packed, mode="w", format=tarfile.PAX_FORMAT) as to:
        for path, name in files:
            entry = tarfile.TarInfo(f"{folder}/{name}")
            content = path.read_bytes()
            entry.size, entry.mtime, entry.mode = len(content), SECONDS, 0o755 if name in PROGRAMS else 0o644
            to.addfile(entry, io.BytesIO(content))
    return data.getvalue()


def main():
    ask = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    for name in ("programs", "licences", "out"):
        ask.add_argument(f"--{name}", type=Path, required=True)
    ask.add_argument("--version", required=True)
    ask.add_argument("--trial", action="store_true", help="say trial in the name")
    ask.add_argument("--platform", choices=PLATFORMS, default=PLATFORMS[0])
    given = ask.parse_args()

    windows = given.platform.startswith("windows")
    names = [f"{name}.exe" if windows else name for name in PROGRAMS]
    files = [(given.programs / name, name) for name in names]
    files += sorted((file, f"licences/{file.relative_to(given.licences).as_posix()}") for file in given.licences.rglob("*") if file.is_file())
    files += sorted((file, f"skills/hidl/{file.relative_to(SKILL).as_posix()}") for file in SKILL.rglob("*.md"))
    missing = [name for path, name in files if not path.is_file()]
    if not (given.licences / "Crates.txt").is_file():
        missing.append("licences/Crates.txt")
    if not (SKILL / "SKILL.md").is_file():
        missing.append("skills/hidl/SKILL.md")
    if missing:
        sys.exit("missing: " + ", ".join(missing))

    given.out.mkdir(parents=True, exist_ok=True)
    name = f"hidl-{given.version}-{given.platform}" + ("-trial" if given.trial else "")
    package = given.out / (f"{name}.zip" if windows else f"{name}.tar.gz")
    if package.exists():
        sys.exit(f"{package} is there already")
    data = zipped(files) if windows else tarred(files, name)
    package.write_bytes(data)
    digest = hashlib.sha256(data).hexdigest()
    if not windows:
        package.with_name(f"{package.name}.sha256").write_bytes(f"{digest}  {package.name}\n".encode())
    print(f"{package.name}  {len(data)} bytes  {digest}")


if __name__ == "__main__":
    main()
