"""Collects the licences of everything that is in a release, as those licences ask for.

    python licences.py --hex . --horizon ../horizon --hidl ../hidl --out build/licences

It writes the licence files of the three repositories, with those of fonts, grammars and other parts, and Crates.txt with the licences of all
crates that are built into the programs. Each text is in it once, with the crates that it belongs to."""
import argparse
import json
import re
import shutil
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

LICENCE = re.compile(r"(licen[cs]e|copying|notice|unlicense|copyright|third_party|thirdpartynotices)[^/]*$", re.I)
CODE = re.compile(r"\.(rs|toml|py|sh|h|hpp|c|cpp|js|html)$", re.I)
TARGET = "x86_64-pc-windows-msvc"


def is_licence(name):
    return bool(LICENCE.match(name)) and not CODE.search(name)


def crates_of(manifest, package, target, offline, *more):
    """The packages that this one is made of, without those that only build or test it."""
    line = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target, "--manifest-path", str(manifest)]
    if offline:
        line.append("--offline")
    line.extend(more)
    known = json.loads(subprocess.run(line, check=True, capture_output=True, encoding="utf-8").stdout)
    packages = {entry["id"]: entry for entry in known["packages"]}
    needs = {node["id"]: [need["pkg"] for need in node["deps"] if any(kind["kind"] is None for kind in need["dep_kinds"])] for node in known["resolve"]["nodes"]}
    ends = [entry["id"] for entry in known["packages"] if entry["name"] == package]
    if len(ends) != 1:
        sys.exit(f"{manifest} has no package {package}")
    found = set()
    while ends:
        crate = ends.pop()
        if crate not in found:
            found.add(crate)
            ends += needs[crate]
    return [packages[crate] for crate in found]


def main():
    ask = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    for name in ("hex", "horizon", "hidl", "out"):
        ask.add_argument(f"--{name}", type=Path, required=True)
    ask.add_argument("--target", default=TARGET)
    ask.add_argument("--offline", action="store_true")
    given = ask.parse_args()
    if given.out.exists() and any(given.out.iterdir()):
        sys.exit(f"{given.out} isn't empty")

    for name, folder in (("Hex", given.hex), ("Horizon", given.horizon), ("HIDL", given.hidl)):
        files = subprocess.run(["git", "-C", str(folder), "ls-files", "-z"], check=True, capture_output=True, encoding="utf-8").stdout.split("\0")
        for file in filter(lambda file: is_licence(file.rsplit("/", 1)[-1]), files):
            to = given.out / name / file
            to.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(folder / file, to)

    crates = {}
    targets = [
        (given.hex / "Cargo.toml", "hex-ide"),
        (given.horizon / "rust/Cargo.toml", "horizon", "--features", "nanite"),
        (given.horizon / "rust/Cargo.toml", "horizon-app"),
        (given.hidl / "rust/Cargo.toml", "hidl-cli"),
    ]
    if "windows" in given.target:
        targets.extend([
            (given.hex / "setup/Cargo.toml", "hexrs-setup"),
            (given.hex / "setup/window/Cargo.toml", "hexrs-setup-window"),
        ])
    for manifest, package, *more in targets:
        for crate in crates_of(manifest, package, given.target, given.offline, *more):
            # What isn't from a registry is ours, or lies in one of the repositories with its licence.
            if crate["source"]:
                crates[crate["name"], crate["version"]] = crate

    texts, without = defaultdict(list), []
    for (name, version), crate in sorted(crates.items()):
        folder = Path(crate["manifest_path"]).parent
        files = sorted(file for file in folder.iterdir() if file.is_file() and is_licence(file.name))
        files += sorted(file for file in folder.glob("LICENSES/*") if file.is_file())
        for file in files:
            text = file.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip("\ufeff\n ")
            if text:
                texts["\n".join(line.rstrip() for line in text.split("\n"))].append(f"{name} {version}")
        if not files:
            without.append(crate)

    rule = "=" * 100
    parts = ["The crates that are built into the programs of Hex, with their licences.\n"]
    if without:
        parts.append("These have no licence file in their package. What it says about them:\n")
        for crate in without:
            by = ", ".join(re.sub(r"\s*<[^>]*>", "", author) for author in crate["authors"])
            parts.append("  " + "  ".join(filter(None, (f"{crate['name']} {crate['version']}", crate["license"], by, crate["repository"]))))
        parts.append("")
    for text, owners in sorted(texts.items(), key=lambda pair: pair[1]):
        parts += [rule, "\n".join(sorted(set(owners))), rule, "", text, ""]
    (given.out / "Crates.txt").write_text("\n".join(parts), encoding="utf-8", newline="\n")
    print(f"{len(crates)} crates, {len(texts)} texts, {len(without)} without a file")
    unknown = [f"{crate['name']} {crate['version']}" for crate in crates.values() if not crate["license"] and crate in without]
    if unknown:
        sys.exit("nothing says under which licence these are: " + ", ".join(unknown))


if __name__ == "__main__":
    main()
