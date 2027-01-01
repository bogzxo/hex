"""Prepare a Bistro sample with an opening entrance in a new staging folder.

The release draws this sample from an extra files root. Read the existing
licensed asset and split the two door leaves at their original seam. Keep
the original maps, quantized vertices, glass fracture data and credits.
"""

import argparse
import copy
import json
import re
import shutil
import struct
import tempfile
from pathlib import Path

MESH = "Paris_Building_01_paris_building_01_bottom_121"
AXIS = (0.4242, 0.9056)
LEAVES = ("Left", "Right")


def door_model(source, models):
    doc = json.loads((source / "bistro.gltf").read_text(encoding="utf8"))
    mesh, = [item for item in doc["meshes"] if item["name"] == MESH]
    prim, = mesh["primitives"]
    material = copy.deepcopy(doc["materials"][prim["material"]])
    if material["name"] != "MASTER_Bistro_Main_Door":
        raise ValueError("Bistro door material has changed")
    if doc["buffers"][0]["uri"] != "bistro.bin":
        raise ValueError("Unexpected source for the door")
    data = (source / "bistro.bin").read_bytes()

    def stream(index, fmt, kind):
        accessor = doc["accessors"][index]
        view = doc["bufferViews"][accessor["bufferView"]]
        size = struct.calcsize(fmt)
        stride = view.get("byteStride", size)
        start = view.get("byteOffset", 0) + accessor.get("byteOffset", 0)
        if accessor["componentType"] != kind or view["buffer"] != 0 or stride < size:
            raise ValueError("Unexpected glTF layout for door vertices")
        return [data[start + k * stride:start + k * stride + size] for k in range(accessor["count"])]

    vertices = {key: stream(prim["attributes"][key], fmt, kind) for key, fmt, kind in (
        ("POSITION", "<3f", 5126), ("NORMAL", "<3bx", 5120), ("TEXCOORD_0", "<2H", 5123)
    )}
    positions = [struct.unpack("<3f", raw) for raw in vertices["POSITION"]]
    tangent = [x * AXIS[0] + z * AXIS[1] for x, _, z in positions]
    indices = [struct.unpack("<H", raw)[0] for raw in stream(prim["indices"], "<H", 5123)]
    if len(indices) % 3:
        raise ValueError("Door index count is not divisible by three")
    halves = [[], []]
    for i in range(0, len(indices), 3):
        triangle = indices[i:i + 3]
        t = [tangent[j] - 0.0025 for j in triangle]
        if min(t) < -0.003 and max(t) > 0.003:
            raise ValueError("A door triangle crosses the centre seam")
        halves[int(sum(t) > 0)].extend(triangle)
    if not all(halves):
        raise ValueError("The door must have two leaves")

    # Keep just three maps and one material. The paths are relative to models.
    pbr = material["pbrMetallicRoughness"]
    images, textures, samplers = [], [], []
    for ref in [pbr["baseColorTexture"], pbr["metallicRoughnessTexture"], material["normalTexture"]]:
        tex = doc["textures"][ref["index"]]
        sampler = doc["samplers"][tex["sampler"]]
        if sampler not in samplers:
            samplers.append(sampler)
        ref["index"] = len(textures)
        textures.append({"source": len(images), "sampler": samplers.index(sampler)})
        images.append(doc["images"][tex["source"]])

    binary, views, accessors, meshes = bytearray(), [], [], []
    for name, side in zip(LEAVES, halves):
        attributes = {}
        # The emitted triangle list is non-indexed. This keeps the original
        # seams and exact normals even when two vertices share a position.
        for key, values in vertices.items():
            accessor = copy.deepcopy(doc["accessors"][prim["attributes"][key]])
            accessor.update(bufferView=len(views), count=len(side), byteOffset=0)
            if key == "POSITION":
                xyz = list(zip(*(positions[j] for j in side)))
                accessor.update(min=list(map(min, xyz)), max=list(map(max, xyz)))
            view = dict(buffer=0, byteOffset=len(binary), byteLength=len(side) * len(values[0]), target=34962)
            if key == "NORMAL":
                view["byteStride"] = 4
            views.append(view)
            binary.extend(b"".join(values[j] for j in side))
            attributes[key] = len(accessors)
            accessors.append(accessor)
        meshes.append(dict(name=name, primitives=[dict(attributes=attributes, material=0)]))

    out = dict(asset={"version": "2.0"}, extensionsUsed=["KHR_mesh_quantization"],
               extensionsRequired=["KHR_mesh_quantization"], scene=0, scenes=[{"nodes": [0, 1]}],
               nodes=[dict(mesh=i, name=name) for i, name in enumerate(LEAVES)],
               materials=[material], images=images, textures=textures, samplers=samplers, meshes=meshes,
               buffers=[dict(uri="entrance.bin", byteLength=len(binary))], bufferViews=views, accessors=accessors)
    (models / "entrance.bin").write_bytes(binary)
    (models / "entrance.gltf").write_text(json.dumps(out, indent=2) + "\n", encoding="utf8")


def replace_once(path, old, new):
    text = path.read_text(encoding="utf8")
    if text.count(old) != 1:
        raise ValueError(f"Unexpected content in {path.name}")
    path.write_text(text.replace(old, new), encoding="utf8")


def prepare(source, target):
    if source.resolve() in target.resolve().parents:
        raise ValueError("Stage the copy outside the original sample")
    if target.exists():
        raise FileExistsError("The staging directory already exists")
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".bistro-", dir=target.parent) as folder:
        staged = Path(folder) / "bistro"
        shutil.copytree(source, staged)
        install_doors(source, staged)
        scene = staged / "scenes/Bistro.scene.hor"
        # The capsule comes to rest at y=0.153 on the wet cobblestones.
        # Give it a few millimetres of clearance without starting a fall.
        replace_once(scene, "position: (6.9, 0.6, 9.1)", "position: (6.9, 0.157, 9.1)")
        replace_once(scene, "        gi: { mode: sky },",
                     "        gi: { mode: sky },\n        contact_shadows: on,\n        ray_reflections: on,")
        staged.rename(target)


def install_doors(source, target):
    door_model(source / "models", target / "models")
    room = target / "prefabs/room.prefab.hor"
    terrace = target / "prefabs/terrace.prefab.hor"

    def extract(path, name):
        node = re.search(rf"^    entity {name}(?:: [^ ]+)? \{{.*?^    \}},\n", path.read_text(encoding="utf8"), re.M | re.S)
        if not node:
            raise ValueError(f"Missing {name} from {path.name}")
        replace_once(path, node[0], "")
        return node[0]

    original = extract(room, "Part441")
    if MESH not in original or "(-0.669, 0.321, -0.839)" not in original:
        raise ValueError("Unexpected door transform")
    leaves = []
    for index, name in enumerate(LEAVES):
        pane = extract(terrace, f"WindowPane{index+7}")
        attributes = "\n".join("        " + line for line in pane.splitlines() if ".asset:" in line or ".baked:" in line)
        if not attributes or "(-0.663, 0.878, -0.838)" not in pane:
            raise ValueError("Unexpected glass transform")
        radius = (-0.794, 0.799)[index]
        x, z = (round(t * radius, 5) for t in AXIS)
        leaves.append(f'''    entity {name} {{
        position: ({x}, 0, {z}),
        entity Door {{
            position: ({-x}, 0, {-z}),
            Mesh3D mesh {{ asset: "models/entrance.gltf#{name}" }},
            Collider3D hull {{ shape: mesh }},
            entity Glass: prefabs.window_pane {{
                position: (0.006, 0.557, 0.001),
{attributes}
            }},
        }},
    }},
''')
    (target / "prefabs/entrance.prefab.hor").write_text(
        "prefab 3d\nentity Entrance {\n    Entrance entrance {},\n" + "".join(leaves) + "}\n", encoding="utf8")
    shutil.copyfile(Path(__file__).with_name("Entrance.hor"), target / "scripts/Entrance.hor")
    shutil.copyfile(Path(__file__).with_name("entrance_test.hor"), target / "tests/entrance.hor")
    room_instance = "entity Room: prefabs.room {}"
    replace_once(target / "scenes/Bistro.scene.hor", room_instance, room_instance +
                 "\nentity Entrance: prefabs.entrance { position: (-0.669, 0.321, -0.839) }")
    replace_once(target / "README.md", "# Bistro\n",
                 "# Bistro\n\nApproach the double doors under the awning to enter the café. They open in both directions.\n\n"
                 "Press F2 in the player to compare reflections, local shadows and ambient occlusion under Ray tracing. "
                 "The wet street uses ray-traced reflections when supported and keeps screen reflections on other devices.\n")
    replace_once(target / "SOURCES.md", "## Street and restaurant\n",
                 "## Street and restaurant\n\n`models/entrance.*` splits the original front door at its seam into two hinged leaves. The original materials and breakable glazing are retained.\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="Original Bistro project folder")
    parser.add_argument("target", type=Path, help="New project folder, typically FILES/bistro")
    args = parser.parse_args()
    prepare(args.source, args.target)
