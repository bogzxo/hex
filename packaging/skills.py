"""Copies the skills that ship with Hex into its folder skills, from the repositories of HIDL and Horizon beside it.

    python packaging/skills.py [--hidl folder] [--horizon folder]

Change a skill there and run this again. A test of Hex says when they have come apart.
"""
import argparse
import pathlib
import shutil

HEX = pathlib.Path(__file__).resolve().parent.parent

parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
parser.add_argument("--hidl", type=pathlib.Path, default=HEX.parent / "hidl")
parser.add_argument("--horizon", type=pathlib.Path, default=HEX.parent / "horizon")
folders = parser.parse_args()

for name, repository in [("hidl", folders.hidl), ("horizon-games", folders.horizon)]:
    source, copy = repository / ".agents" / "skills" / name, HEX / "skills" / name
    if not (source / "SKILL.md").is_file():
        raise SystemExit(f"{source} has no SKILL.md")
    shutil.rmtree(copy, ignore_errors=True)
    for text in [source / "SKILL.md", *sorted((source / "references").glob("*.md"))]:
        to = copy / text.relative_to(source)
        to.parent.mkdir(parents=True, exist_ok=True)
        to.write_bytes(text.read_bytes().replace(b"\r\n", b"\n"))
    print(f"{name}: {sum(1 for _ in copy.rglob('*.md'))} texts")
