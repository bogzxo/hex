"""Packs HIDL for somebody who doesn't want Hex: the compiler, the program that shows windows, and the licences.

    python hidl_alone.py --programs programs --licences build/licences --version 5.0.0 --out alone

The package belongs into the release of HIDL and never into that of Hex, whose earlier versions take a .zip for their update."""
import argparse
import hashlib
import sys
import zipfile
from pathlib import Path

# hidl looks for horizon-app beside itself. Without it no program has a window.
PROGRAMS = ("hidl.exe", "horizon-app.exe")
# So that the same files always make the same package.
TIME = (2027, 1, 1, 0, 0, 0)


def main():
    ask = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    for name in ("programs", "licences", "out"):
        ask.add_argument(f"--{name}", type=Path, required=True)
    ask.add_argument("--version", required=True)
    given = ask.parse_args()

    files = [(given.programs / name, name) for name in PROGRAMS]
    files += sorted((file, f"licences/{file.relative_to(given.licences).as_posix()}") for file in given.licences.rglob("*") if file.is_file())
    missing = [name for path, name in files if not path.is_file()]
    if not (given.licences / "Crates.txt").is_file():
        missing.append("licences/Crates.txt")
    if missing:
        sys.exit("missing: " + ", ".join(missing))

    given.out.mkdir(parents=True, exist_ok=True)
    package = given.out / f"hidl-{given.version}-windows-x64.zip"
    if package.exists():
        sys.exit(f"{package} is there already")
    with zipfile.ZipFile(package, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as to:
        for path, name in files:
            to.writestr(zipfile.ZipInfo(name, TIME), path.read_bytes(), zipfile.ZIP_DEFLATED, 9)
    print(f"{package.name}  {package.stat().st_size} bytes  {hashlib.sha256(package.read_bytes()).hexdigest()}")


if __name__ == "__main__":
    main()
