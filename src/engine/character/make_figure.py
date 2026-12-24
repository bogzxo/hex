"""Writes figure.glb, the body of the default character: a smooth mannequin with 14 bones and its clips.

    python make_figure.py figure.glb            the model
    python make_figure.py figure.glb --look p   and p.png, every clip at some moments, to look at (needs Pillow)

It looks along -Z, stands on y = 0 and is 1.77 m high, as the capsule of the character wants it. The feet are placed first
and the knees worked out from them, so a foot on the ground moves back exactly as fast as the body moves on. The speeds
the clips are made for stand in GAITS, and the script of the character plays them faster or slower by them."""
import json, math, struct, sys

# ---------------------------------------------------------------- small vector and quaternion helpers
def add(a, b): return tuple(x + y for x, y in zip(a, b))
def sub(a, b): return tuple(x - y for x, y in zip(a, b))
def scale(a, s): return tuple(x * s for x in a)
def dot(a, b): return sum(x * y for x, y in zip(a, b))
def cross(a, b): return (a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0])
def unit(a):
    n = math.sqrt(dot(a, a)) or 1.0
    return scale(a, 1 / n)
def quat(axis, degrees):
    h = math.radians(degrees) / 2
    return (*scale(unit(axis), math.sin(h)), math.cos(h))
def mul(a, b):
    ax, ay, az, aw = a; bx, by, bz, bw = b
    return (aw*bx+ax*bw+ay*bz-az*by, aw*by-ax*bz+ay*bw+az*bx, aw*bz+ax*by-ay*bx+az*bw, aw*bw-ax*bx-ay*by-az*bz)
def turn(q, v):
    u = q[:3]; t = scale(cross(u, v), 2)
    return add(add(v, scale(t, q[3])), cross(u, t))
X, Y, Z = (1, 0, 0), (0, 1, 0), (0, 0, 1)
def euler(x=0, y=0, z=0): return mul(mul(quat(Y, y), quat(X, x)), quat(Z, z))   # x > 0 leans back, since it looks along -Z
def smooth(t): t = min(max(t, 0), 1); return t * t * (3 - 2 * t)

# ---------------------------------------------------------------- the bones, with their places in the body at rest
THIGH, SHIN, ANKLE = 0.43, 0.41, 0.08
HIP = ANKLE + SHIN + THIGH
BONES = [  # name, parent, place
    ("Hips", None, (0, HIP + 0.03, 0)), ("Spine", "Hips", (0, 1.07, 0)), ("Chest", "Spine", (0, 1.22, 0)), ("Head", "Chest", (0, 1.47, 0)),
    *[(part + side, parent + (side if own else ""), (sign * x, y, 0)) for side, sign in (("Left", -1), ("Right", 1)) for part, parent, own, x, y in (
        ("Arm", "Chest", 0, 0.235, 1.375), ("Forearm", "Arm", 1, 0.235, 1.09), ("Leg", "Hips", 0, 0.105, HIP), ("Shin", "Leg", 1, 0.105, ANKLE + SHIN), ("Foot", "Shin", 1, 0.105, ANKLE))]]
NAMES = [b[0] for b in BONES]; PLACE = {b[0]: b[2] for b in BONES}; PARENT = {b[0]: b[1] for b in BONES}
FIRST = {n: sub(PLACE[n], PLACE[PARENT[n]]) if PARENT[n] else PLACE[n] for n in NAMES}

# ---------------------------------------------------------------- the skin
COLOURS = {}   # name: (linear r, g, b, roughness), filled below
parts = {}     # colour: (positions, normals, bones, weights, triangles)
def ring_part(colour, rings, weigh, sides=20):
    """A closed tube through `rings`, each (centre, half width along x, half depth along z), from below to above."""
    pos, nor, bon, wei, tri = parts.setdefault(colour, ([], [], [], [], [])); start = len(pos); n = len(rings)
    at = lambda i, k: (rings[i][0][0] + rings[i][1] * math.cos(k), rings[i][0][1], rings[i][0][2] + rings[i][2] * math.sin(k))
    for i in range(n):
        for s in range(sides):
            k = 2 * math.pi * s / sides; p = at(i, k)
            up = sub(at(min(i + 1, n - 1), k), at(max(i - 1, 0), k)); round_ = (-max(rings[i][1], 1e-4) * math.sin(k), 0, max(rings[i][2], 1e-4) * math.cos(k))
            q = unit(cross(up, round_))
            if i == 0: q = (0, -1, 0)
            if i == n - 1: q = (0, 1, 0)
            pos.append(p); nor.append(q); w = weigh(p); bon.append([NAMES.index(b) for b, _ in w]); wei.append([x for _, x in w])
    for i in range(n - 1):
        for s in range(sides):
            a, b, c, d = (start + (i + j) * sides + (s + l) % sides for j, l in ((0, 0), (0, 1), (1, 1), (1, 0)))
            if i > 0: tri.append((a, c, b))
            if i < n - 2: tri.append((a, d, c))
def dome(centre, y0, y1, rx, rz, steps=7, squash=1.0, middle=0):
    """Rings of a capsule that stands: two caps and what is between them."""
    r = max(rx, rz) * squash; out = []
    for i in range(steps + 1):
        a = -math.pi / 2 + math.pi / 2 * i / steps; out.append((add(centre, (0, y0 + r + r * math.sin(a), 0)), max(rx * math.cos(a), 1e-4), max(rz * math.cos(a), 1e-4)))
    for i in range(1, middle + 1): out.append((add(centre, (0, y0 + r + (y1 - y0 - 2 * r) * i / (middle + 1), 0)), rx, rz))
    for i in range(steps + 1):
        a = math.pi / 2 * i / steps; out.append((add(centre, (0, y1 - r + r * math.sin(a), 0)), max(rx * math.cos(a), 1e-4), max(rz * math.cos(a), 1e-4)))
    return out
def shaped(rings, shape): return [(c, w * shape(c[1]), d * shape(c[1])) for c, w, d in rings]
def joint(upper, lower, y, soft):   # smooth from one bone to the next round the height y
    def weigh(p):
        t = smooth((p[1] - y) / (2 * soft) + 0.5); return [(upper, t), (lower, 1 - t)]
    return weigh
def only(name): return lambda p: [(name, 1.0)]
def back(p):
    a = smooth((p[1] - 1.0) / 0.12); b = smooth((p[1] - 1.16) / 0.12); return [("Hips", 1 - a), ("Spine", a * (1 - b)), ("Chest", a * b)]

def body():
    trunk = lambda y: 0.80 + 0.20 * smooth((y - 1.12) / 0.2) - 0.05 * smooth((y - 1.38) / 0.1) + 0.06 * (1 - smooth((y - 0.86) / 0.16))
    ring_part("putty", shaped(dome((0, 0, 0), 0.83, 1.46, 0.2, 0.135, squash=0.6, middle=16), trunk), back, 28)
    ring_part("putty", dome((0, 0, 0), 1.38, 1.56, 0.055, 0.055, middle=2), only("Head"), 16)
    ring_part("putty", shaped(dome((0, 0, 0), 1.49, 1.77, 0.108, 0.125, steps=9), lambda y: 0.9 + 0.1 * smooth((y - 1.5) / 0.12)), only("Head"), 28)
    ring_part("blue", dome((0, 0, -0.075), 1.60, 1.675, 0.092, 0.062, squash=0.4), only("Head"), 24)
    for side, s in (("Left", -1), ("Right", 1)):
        arm = lambda y: 1 - 0.2 * smooth((1.36 - y) / 0.5)
        ring_part("orange", shaped(dome((s * 0.235, 0, 0), 0.86, 1.435, 0.058, 0.06, middle=18), arm), joint("Arm" + side, "Forearm" + side, PLACE["Forearm" + side][1], 0.05), 18)
        ring_part("putty", dome((s * 0.235, 0, -0.005), 0.755, 0.90, 0.036, 0.05), only("Forearm" + side), 16)
        x = s * 0.105; leg = lambda y: 1 - 0.32 * smooth((0.86 - y) / 0.75)
        ring_part("slate", shaped(dome((x, 0, 0), 0.05, 0.99, 0.088, 0.094, middle=26), leg), joint("Leg" + side, "Shin" + side, PLACE["Shin" + side][1], 0.06), 20)
        ring_part("orange", dome((x, 0, -0.045), 0.0, 0.10, 0.056, 0.135, squash=0.37), only("Foot" + side), 24)

# ---------------------------------------------------------------- poses
def pose(hips=(0, 0, 0), lean=(0, 0, 0), spine=(0, 0, 0), chest=(0, 0, 0), head=(0, 0, 0), arms=None, feet=None):
    """Turns of all bones. `hips` is away from rest, `arms` is per side (arm euler, bend of the elbow), `feet` per side
    (place of the ankle, pitch of the foot) in the world. Knees come from the feet."""
    q = {"Hips": euler(*lean), "Spine": euler(*spine), "Chest": euler(*chest), "Head": euler(*head)}
    at = add(PLACE["Hips"], hips)
    for i, side in enumerate(("Left", "Right")):
        a, bend = arms[i]; q["Arm" + side] = euler(*a); q["Forearm" + side] = euler(bend)
        place, pitch = feet[i]; socket = add(at, turn(q["Hips"], FIRST["Leg" + side]))
        way = sub(place, socket); far = min(math.sqrt(dot(way, way)), (THIGH + SHIN) * 0.9995); down = unit(way)
        knee = math.acos((THIGH**2 + far**2 - SHIN**2) / (2 * THIGH * far)); bend = math.pi - math.acos((THIGH**2 + SHIN**2 - far**2) / (2 * THIGH * SHIN))
        # The leg in its plane: down the way to the foot, the knee to the front, which is -Z.
        roll = math.degrees(math.atan2(down[0], -down[1])); fore = math.degrees(math.atan2(-down[2], math.hypot(down[0], down[1])))
        world = mul(quat(Z, roll), quat(X, fore + math.degrees(knee)))
        shin = mul(world, quat(X, -math.degrees(bend))); inverse = lambda a: (-a[0], -a[1], -a[2], a[3])
        q["Leg" + side] = mul(inverse(q["Hips"]), world); q["Shin" + side] = quat(X, -math.degrees(bend)); q["Foot" + side] = mul(inverse(shin), quat(X, pitch))
    return at, q

# speed in m/s, seconds of one round, share of it a foot is on the ground, how much the hips sink and bob, lean, arm swing, elbow, lift of the foot
GAITS = {"walk": (1.5, 0.92, 0.56, 0.066, 0.02, -3, 24, 18, 0.10), "run": (4.5, 0.62, 0.28, 0.105, 0.035, -9, 42, 75, 0.26),
         "sprint": (7.5, 0.5, 0.215, 0.125, 0.035, -16, 58, 88, 0.36), "crouch_walk": (2.2, 0.8, 0.56, 0.50, 0.012, -40, 14, 55, 0.10)}
def foot(phase, speed, time, share, lift, side, width=0.09):
    reach = speed * time * share
    if phase < share:   # on the ground, going back as the body goes on; the heel comes up at the end
        t = phase / share; heel = smooth((t - 0.62) / 0.38); up = 0.075 * heel; pitch = -38 * heel + 12 * (1 - smooth(t / 0.18))
        return (side * width, ANKLE + up + 0.012 * (1 - smooth(t / 0.18)), -reach / 2 + reach * t - 0.02 * heel), pitch
    t = (phase - share) / (1 - share); s = smooth(t)
    up = 0.075 * (1 - s) + 0.012 * s + lift * math.sin(math.pi * t) ** 1.2 * (1.15 - 0.45 * t)
    return (side * width, ANKLE + up, reach / 2 - 0.02 * (1 - s) - reach * s), -38 * (1 - s) + 12 * s - 25 * math.sin(math.pi * t) * lift / 0.36
def gait(name, u):
    speed, time, share, sink, bob, lean, swing, elbow, lift = GAITS[name]; low = name == "crouch_walk"
    feet = [foot((u + shift) % 1, speed, time, share, lift, side) for side, shift in ((-1, 0), (1, 0.5))]
    middle = share / 2; wave = math.cos(4 * math.pi * (u - middle))        # highest over the foot when walking, lowest when running
    high = bob * (wave if name in ("walk", "crouch_walk") else -wave) - sink; way = math.sin(2 * math.pi * (u + 0.25 - share / 2 + 0.25))
    reach = math.cos(2 * math.pi * u)   # 1 when the left foot is in front
    arms = [((-swing * r * side_, 0, tilt), elbow + (12 if not low else 0) * -r * side_) for side_, r, tilt in ((1, reach, -7), (-1, reach, 7))]
    arms = [((a[0] - (20 if low else 0) * -1 + (abs(lean) * 0.5), a[1], a[2]), b) for a, b in arms]
    return pose((0.012 * way, high, 0.12 if low else 0), (lean * 0.6, 5 * reach, 0), (lean * 0.4, -5 * reach, 0), (lean * 0.25 if low else 0, -6 * reach, 0), (-lean * (1.1 if low else 0.85), 5 * reach, 0), arms, feet)
def still(sink, breath, crouched=False):
    feet = [((-0.12, ANKLE, 0.0 if not crouched else -0.16), 0), ((0.12, ANKLE, 0.02 if not crouched else 0.2), 0 if not crouched else -28)]
    if crouched: feet[1] = ((0.12, ANKLE + 0.06, 0.2), -28)
    lean = -34 if crouched else 0
    arms = [((5 + 1.5 * breath + (38 if crouched else 0), 0, -6 - breath), 14 + breath + (45 if crouched else 0)), ((4 + 1.5 * breath + (38 if crouched else 0), 0, 6 + breath), 16 + breath + (45 if crouched else 0))]
    return pose((0, -sink + 0.004 * breath, 0.12 if crouched else 0), (lean * 0.6, 0, 0), (lean * 0.5 + 0.6 * breath, 0, 0), (0.8 * breath + lean * 0.3, 0, 0), (-lean * 1.25 - breath, 0, 0), arms, feet)
def air(u, falling):
    """In the air. A jump goes from the push with both legs to knees drawn up, falling has the legs ready for the ground."""
    if falling:
        w = math.sin(2 * math.pi * u); feet = [((-0.12, 0.17 + 0.012 * w, -0.13), -14), ((0.12, 0.24 - 0.012 * w, 0.13), -30)]
        return pose((0, 0, 0), (-5, 0, 0), (-3, 0, 0), (0, 0, 0), (8, 0, 0), [((12 + 3 * w, 0, -42 - 4 * w), 28), ((8 - 3 * w, 0, 42 + 4 * w), 28)], feet)
    s = smooth(u); mix = lambda a, b: a + (b - a) * s
    feet = [((-0.10, mix(0.10, 0.42), mix(0.05, -0.17)), mix(-35, -10)), ((0.10, mix(0.10, 0.27), mix(0.08, 0.20)), mix(-35, -42))]
    return pose((0, 0, 0), (mix(-2, -8), 0, 0), (mix(3, -5), 0, 0), (0, 0, 0), (mix(4, 8), 0, 0), [((mix(25, 62), 0, mix(-10, -24)), mix(20, 42)), ((mix(25, -38), 0, mix(10, 24)), mix(20, 40))], feet)
def clips():
    turn_ = lambda u: math.sin(2 * math.pi * u)
    yield "idle", 3.2, 33, lambda u: still(0.012, turn_(u))
    for name in ("walk", "run", "sprint"): yield name, GAITS[name][1], 33, lambda u, name=name: gait(name, u)
    yield "jump", 0.3, 11, lambda u: air(u, False)
    yield "fall", 0.9, 19, lambda u: air(u, True)
    yield "crouch", 3.2, 33, lambda u: still(0.52, turn_(u) * 0.7, True)
    yield "crouch_walk", GAITS["crouch_walk"][1], 33, lambda u: gait("crouch_walk", u)

# ---------------------------------------------------------------- the file
def write(path):
    data, views, access = bytearray(), [], []
    def store(kind, code, rows, target=None, bounds=False):
        flat = [x for row in rows for x in (row if isinstance(row, (tuple, list)) else (row,))]
        while len(data) % 4: data.append(0)
        view = {"buffer": 0, "byteOffset": len(data)}; data.extend(struct.pack(f"<{len(flat)}{code}", *flat)); view["byteLength"] = len(data) - view["byteOffset"]
        if target: view["target"] = target
        views.append(view); a = {"bufferView": len(views) - 1, "componentType": {"f": 5126, "H": 5123, "B": 5121, "I": 5125}[code], "count": len(rows), "type": kind}
        if bounds:
            cols = list(zip(*[(r if isinstance(r, (tuple, list)) else (r,)) for r in rows])); f = lambda v: struct.unpack("<f", struct.pack("<f", v))[0]
            a["min"], a["max"] = [f(min(c)) for c in cols], [f(max(c)) for c in cols]
        access.append(a); return len(access) - 1
    prims, materials = [], []
    for colour, (pos, nor, bon, wei, tri) in parts.items():
        r, g, b, rough = COLOURS[colour]; materials.append({"name": colour, "pbrMetallicRoughness": {"baseColorFactor": [r, g, b, 1], "metallicFactor": 0, "roughnessFactor": rough}})
        fill = lambda row, x: tuple(row) + (x,) * (4 - len(row)); wei = [scale(w, 1 / sum(w)) for w in wei]
        bon = [[b if w > 0 else 0 for b, w in zip(bs, ws)] for bs, ws in zip(bon, wei)]
        prims.append({"attributes": {"POSITION": store("VEC3", "f", pos, 34962, True), "NORMAL": store("VEC3", "f", nor, 34962), "JOINTS_0": store("VEC4", "B", [fill(b, 0) for b in bon], 34962), "WEIGHTS_0": store("VEC4", "f", [fill(w, 0.0) for w in wei], 34962)},
                      "indices": store("SCALAR", "H", [i for t in tri for i in t], 34963), "material": len(materials) - 1})
    nodes = [{"name": n, "translation": list(FIRST[n])} for n in NAMES]
    for i, n in enumerate(NAMES):
        kids = [j for j, m in enumerate(NAMES) if PARENT[m] == n]
        if kids: nodes[i]["children"] = kids
    nodes.append({"name": "Figure", "mesh": 0, "skin": 0})
    inverse = store("MAT4", "f", [(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, *scale(PLACE[n], -1), 1) for n in NAMES])
    animations = []
    for name, seconds, keys, at in clips():
        poses = [at(i / (keys - 1)) for i in range(keys)]; times = store("SCALAR", "f", [seconds * i / (keys - 1) for i in range(keys)], None, True)
        samplers, channels = [], []
        def channel(bone, path, rows, kind): samplers.append({"input": times, "output": store(kind, "f", rows), "interpolation": "LINEAR"}); channels.append({"sampler": len(samplers) - 1, "target": {"node": NAMES.index(bone), "path": path}})
        channel("Hips", "translation", [p[0] for p in poses], "VEC3")
        for bone in NAMES:
            row = [p[1][bone] for p in poses]
            for i in range(1, keys):   # the short way from key to key
                if dot(row[i], row[i - 1]) < 0: row[i] = scale(row[i], -1)
            channel(bone, "rotation", row, "VEC4")
        animations.append({"name": name, "samplers": samplers, "channels": channels})
    doc = {"asset": {"version": "2.0", "generator": "make_figure.py of Hex"}, "scene": 0, "scenes": [{"nodes": [0, len(nodes) - 1]}], "nodes": nodes, "meshes": [{"name": "Figure", "primitives": prims}],
           "skins": [{"inverseBindMatrices": inverse, "skeleton": 0, "joints": list(range(len(NAMES)))}], "materials": materials, "animations": animations, "accessors": access, "bufferViews": views, "buffers": [{"byteLength": len(data)}]}
    text = json.dumps(doc, separators=(",", ":")).encode(); text += b" " * (-len(text) % 4); data += b"\0" * (-len(data) % 4)
    with open(path, "wb") as f: f.write(struct.pack("<4sIIII", b"glTF", 2, 28 + len(text) + len(data), len(text), 0x4E4F534A) + text + struct.pack("<II", len(data), 0x004E4942) + data)
    print(path, 28 + len(text) + len(data), "bytes,", sum(len(p[0]) for p in parts.values()), "vertices,", sum(len(p[4]) for p in parts.values()), "triangles,", len(NAMES), "bones")

# ---------------------------------------------------------------- pictures to look at, and the check of the feet
def posed(p):
    at, q = p; world = {}
    for n in NAMES:
        if PARENT[n]: o, r = world[PARENT[n]]; world[n] = (add(o, turn(r, FIRST[n])), mul(r, q[n]))
        else: world[n] = (at, q[n])
    return world
def look(path, moments=6, size=230):
    from PIL import Image, ImageDraw
    rows = list(clips()); sheet = Image.new("RGB", (size * moments * 2, size * len(rows)), (60, 66, 78)); draw = ImageDraw.Draw(sheet); light = unit((-0.5, 0.8, -0.6))
    for r, (name, seconds, keys, at) in enumerate(rows):
        for m in range(moments):
            world = posed(at(m / moments if name not in ("jump",) else m / (moments - 1)))
            for v, (right, into) in enumerate((((0, 0, 1), (1, 0, 0)), (unit((-1, 0, -0.45)), unit((-0.45, 0, 1))))):   # from its side, and from the front
                faces = []; ox, oy = size * (m + moments * v) + size / 2, size * (r + 1) - 18
                for colour, (pos, nor, bon, wei, tri) in parts.items():
                    moved = []
                    for p_, b_, w_ in zip(pos, bon, wei):
                        out = (0, 0, 0)
                        for b, w in zip(b_, w_):
                            if w: o, t = world[NAMES[b]]; out = add(out, scale(add(o, turn(t, sub(p_, PLACE[NAMES[b]]))), w))
                        moved.append(out)
                    for a, b, c in tri:
                        A, B, C = moved[a], moved[b], moved[c]; normal = cross(sub(B, A), sub(C, A))
                        if dot(normal, into) >= 0: continue
                        shade = 0.35 + 0.65 * max(dot(unit(normal), light), 0); faces.append((dot(add(add(A, B), C), into), [(ox + dot(k, right) * size * 0.5, oy - k[1] * size * 0.5) for k in (A, B, C)], tuple(int(255 * min(1, (x * shade) ** (1 / 2.2))) for x in COLOURS[colour][:3])))
                for _, points, fill in sorted(faces, key=lambda f: -f[0]): draw.polygon(points, fill=fill)
                draw.line((ox - size / 2, oy, ox + size / 2, oy), fill=(120, 126, 140))
        draw.text((6, size * r + 6), name, fill="white")
    sheet.save(path + ".png")
def check():
    for name, (speed, time, share, *_) in GAITS.items():
        worst = 0; step = 1e-3
        for i in range(60):
            u = share * (0.02 + 0.55 * i / 60); a, b = (posed(gait(name, k))["FootLeft"][0] for k in (u, u + step)); worst = max(worst, abs((b[2] - a[2]) / (step * time) - speed))
        print(f"{name}: a foot on the ground is at most {worst:.3f} m/s off the speed of {speed}")
    for name, _, keys, at in clips():
        points = [posed(at(i / 32)) for i in range(33)]; first, last = points[0], points[-1]
        print(f"{name}: top of the head {min(w['Head'][0][1] for w in points) + 0.3:.2f} to {max(w['Head'][0][1] for w in points) + 0.3:.2f} m, lowest ankle {min(min(w['FootLeft'][0][1], w['FootRight'][0][1]) for w in points):.3f}, from end to start {max(math.dist(first[n][0], last[n][0]) for n in NAMES):.4f}")

# The colours of the prototype blocks, with the visor a little smoother.
COLOURS.update(putty=(0.52, 0.49, 0.44, 0.9), orange=(0.85, 0.30, 0.04, 0.7), slate=(0.10, 0.11, 0.13, 0.85), blue=(0.05, 0.20, 0.70, 0.3))
if __name__ == "__main__":
    body(); write(sys.argv[1])
    if "--look" in sys.argv: check(); look(sys.argv[sys.argv.index("--look") + 1])
