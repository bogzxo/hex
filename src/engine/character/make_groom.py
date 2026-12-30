"""Cooks the hair of the default character into a `.groom` file, which `Hair3D` draws as strands. Needs numpy.

    python make_groom.py <groom.npz> <figure.glb> <figure.groom>

The `.npz` has the guide curves the hair cards of the figure were made from: `guides` (points, z up), `off` (where each curve
starts), `line` (the middle of the ponytail) and `V` (the corners of the cards). The `.glb` has the same cards on the finished
figure. Each guide becomes about seven strands, and about fifty where it hangs beside the face, because few guides carry those
locks. More long strands start along the hairline and where the skin would show, and short fine hairs stand in front of them. The order
is random, so the first n strands of the file are an even selection. Each strand also names two guides beside its own, so that it goes along
when somebody moves them. The layout of the file is described in `hair/groom.rs` of `horizon-render3d`."""
import json, struct, sys, zlib
import numpy as np

STRANDS, POINTS, SLOT = 30000, 16, "hair"
# Where the bones of the ponytail are along `line`, as in the figure.
STATIONS, BONES = [0, .05, .26, .46, .65, .83, 1.01], ["Head", "Tail1", "Tail2", "Tail3", "Tail4", "Tail5"]
# The line where the hair begins, in the texture coordinates of the skin. The other half is its mirror image.
EDGE = [(0, .43), (.04, .42), (.08, .40), (.12, .375), (.15, .33), (.168, .295), (.195, .258), (.27, .252), (.288, .29), (.312, .275),
        (.325, .245), (.337, .212), (.36, .185), (.40, .168), (.44, .158), (.4975, .15)]
# So many of the strands are short fine hairs along that line, so many are long ones that start there or on bare skin, and so many
# hang beside the face.
SHORT, FILLED, FACE = 4000, 8000, 3300
RNG = np.random.default_rng(5)


def unit(v): return v / (np.linalg.norm(v, axis=-1, keepdims=True) + 1e-12)


def y_up(v): return np.stack([v[..., 0], v[..., 2], -v[..., 1]], -1)


class Glb:
    TYPES = {5121: np.uint8, 5123: np.uint16, 5125: np.uint32, 5126: np.float32}
    WIDTH = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}

    def __init__(self, path):
        data = open(path, "rb").read(); size = struct.unpack("<I", data[12:16])[0]
        self.json, self.rest = json.loads(data[20:20 + size]), data[28 + size:]

    def read(self, i):
        a = self.json["accessors"][i]; view = self.json["bufferViews"][a["bufferView"]]
        kind, wide = np.dtype(self.TYPES[a["componentType"]]), self.WIDTH[a["type"]]
        start = view.get("byteOffset", 0) + a.get("byteOffset", 0); step = view.get("byteStride", kind.itemsize * wide)
        rows = np.lib.stride_tricks.as_strided(np.frombuffer(self.rest, np.uint8, offset=start)[:1], (a["count"], kind.itemsize * wide), (step, 1))
        return np.ascontiguousarray(rows).view(kind).reshape(a["count"], wide)

    def part(self, name):
        for mesh in self.json["meshes"]:
            for p in mesh["primitives"]:
                if self.json["materials"][p["material"]]["name"] == name:
                    return {k: self.read(v) for k, v in p["attributes"].items()} | {"F": self.read(p["indices"]).reshape(-1, 3)}
        raise SystemExit(f"no part {name}")


def resampled(curves, off, n):
    out, length = np.zeros((len(off) - 1, n, 3)), np.zeros(len(off) - 1)
    for i in range(len(off) - 1):
        p = curves[off[i]:off[i + 1]]; d = np.r_[0, np.cumsum(np.linalg.norm(np.diff(p, axis=0), axis=1))]
        out[i] = np.stack([np.interp(np.linspace(0, d[-1], n), d, p[:, c]) for c in range(3)], 1); length[i] = d[-1]
    return out, length


def along(points, line):
    """The share of the way along `line` that is nearest to each point."""
    d = np.r_[0, np.cumsum(np.linalg.norm(np.diff(line, axis=0), axis=1))]
    fine = np.linspace(0, d[-1], 160); at = np.stack([np.interp(fine, d, line[:, c]) for c in range(3)], 1)
    flat = points.reshape(-1, 3); best = np.zeros(len(flat))
    for i in range(0, len(flat), 20000):
        best[i:i + 20000] = fine[((flat[i:i + 20000, None] - at) ** 2).sum(2).argmin(1)]
    return (best / d[-1]).reshape(points.shape[:-1])


class Skin:
    """The corners of the head with their normals, to see how far from it something is."""

    def __init__(self, skin):
        p, one = np.unique(skin["POSITION"].astype(np.float32), axis=0, return_index=True); high = p[:, 1] > 1.42
        self.p, self.n = p[high], skin["NORMAL"][one][high].astype(np.float32); self.square = (self.p ** 2).sum(1)

    def away(self, at):
        """Meters outside of the skin, negative inside, and the direction out. What is far from any corner counts as outside."""
        flat = at.astype(np.float32).reshape(-1, 3); far, out = np.zeros(len(flat)), np.zeros((len(flat), 3))
        for i in range(0, len(flat), 4000):
            a = flat[i:i + 4000]; v = (self.square - 2 * a @ self.p.T).argmin(1); out[i:i + 4000] = self.n[v]; far[i:i + 4000] = ((a - self.p[v]) * self.n[v]).sum(1)
        return far.reshape(at.shape[:-1]), out.reshape(at.shape)


def beside_face(guides):
    """The guides that fall in front of the ears."""
    return (guides[:, -1, 2] < .06) & (guides[:, :, 2].max(1) < .09) & (guides[:, 0, 1] - guides[:, -1, 1] > .03)


def grown(guides, length):
    """Strands around their guides: a band as wide as a card, drawn together at the tip, with some that leave it."""
    m, n = guides.shape[:2]; face = beside_face(guides); number = np.zeros(m, int)
    for part, whole in [(face, FACE), (~face, STRANDS - SHORT - FILLED - FACE)]:
        order = RNG.permutation(np.where(part)[0]); number[order] = whole // len(order); number[order[:whole % len(order)]] += 1
    i = np.repeat(np.arange(m), number); s = len(i); c = guides[i]
    d = unit(np.gradient(c, axis=1)); middle = guides.mean((0, 1))
    o = unit(c - middle); o = unit(o - d * (o * d).sum(2, keepdims=True)); b = np.cross(d, o)
    t = np.linspace(0, 1, n)[None]
    u = RNG.uniform(-1, 1, (s, 1)); h = RNG.normal(0, 1, (s, 1)).clip(-2, 2)
    hangs = face[i][:, None]
    # Three locks to a guide. A strand goes to the middle of its lock toward the tip.
    lock = (np.floor((u + 1) * 1.5).clip(0, 2) - 1) * .667 + RNG.uniform(-.12, .12, (m, 1))[i]
    gather = .92 * np.interp(t, [0, .3, 1], [0, .5, 1]) * np.where(hangs, RNG.uniform(.8, 1, (s, 1)), RNG.uniform(.5, 1, (s, 1))); u = u * (1 - gather) + lock * gather
    wide = np.interp(t[0], [0, .2, .75, 1], [.0062, .0068, .0056, .0030])[None]
    f = RNG.uniform(0, 6.3, (s, 3)); size = np.minimum(1, length[i] / .25)[:, None]
    wave = size * t * (.0007 * np.sin(11 * t + f[:, :1]) + .0004 * np.sin(31 * t + f[:, 1:2]))
    # A few percent stand off their lock, more at the tip.
    loose = (RNG.uniform(0, 1, (s, 1)) < .05) * RNG.uniform(.0015, .0065, (s, 1)) * size * t ** 1.5
    q = c + b * (u * wide + wave + loose * np.sin(f[:, 2:3]))[..., None] + o * (h * .0009 + np.abs(wave) * .5 + loose * np.abs(np.cos(f[:, 2:3])))[..., None]
    # Not all are as long as their guide. The locks beside the face end in points, so there the lengths differ more.
    share = np.where(hangs[:, 0], 1 - .45 * RNG.uniform(0, 1, s) ** 1.7 - .12 * RNG.uniform(0, 1, m)[i], np.where(RNG.uniform(0, 1, s) < .5, 1, RNG.uniform(.86, 1, s)))[:, None] * (t[0][None] * (n - 1))
    k = np.minimum(share.astype(int), n - 2); r = (share - k)[..., None]; row = np.arange(s)[:, None]
    return q[row, k] * (1 - r) + q[row, k + 1] * r, i, n


def scalp(skin, reach):
    """Random places on the skin near the hairline or above it, evenly spread: the place, the normal, how far above the line, and how
    near to the middle of the forehead."""
    f = skin["F"]; p, uv, n = skin["POSITION"][f].astype(float), skin["TEXCOORD_0"][f].astype(float), skin["NORMAL"][f].astype(float)
    line = np.array(EDGE + [(.995 - u, v) for u, v in EDGE[-2::-1]]); above = lambda t: np.interp(t[..., 0], line[:, 0], line[:, 1]) - t[..., 1]
    near = (above(uv.mean(1)) > -.06) & (above(uv.mean(1)) < reach) & (uv[..., 1].max(1) < .5) & (p[..., 1].min(1) > 1.4); p, uv, n = p[near], uv[near], n[near]
    area = np.linalg.norm(np.cross(p[:, 1] - p[:, 0], p[:, 2] - p[:, 0]), axis=1); k = RNG.choice(len(p), 60000, p=area / area.sum())
    a, b = RNG.uniform(0, 1, (2, len(k))); a, b = np.where(a + b > 1, 1 - a, a), np.where(a + b > 1, 1 - b, b)
    at = lambda v: v[k, 0] + (v[k, 1] - v[k, 0]) * a[:, None] + (v[k, 2] - v[k, 0]) * b[:, None]
    return at(p), unit(at(n)), above(at(uv)), np.exp(-((at(uv)[:, 0] - .4975) / .1) ** 2)


def filled(skin, head, guides, strands):
    """Long strands that start on the skin, along the hairline and where little hair lies above it, and join the nearest guide."""
    root, up, high, middle = scalp(skin, 1.); inside = high > -.004; root, up, high, middle = root[inside], up[inside], high[inside], middle[inside]
    # How many strands pass over each place, within 4 mm to the side and 15 mm above.
    cell = .004; low = strands.reshape(-1, 3).min(0) - .03; size = np.ceil((strands.reshape(-1, 3).max(0) + .03 - low) / cell).astype(int)
    hair = np.zeros(size); step = np.linalg.norm(np.diff(strands, axis=1), axis=2)
    for q in (.17, .5, .83):
        np.add.at(hair, tuple(((strands[:, :-1] * (1 - q) + strands[:, 1:] * q - low) / cell).astype(int).reshape(-1, 3).T), step.reshape(-1) / 3)
    hair = Room.blurred(hair, 1) / cell ** 2; over = np.zeros(len(root))
    for h in np.arange(0, .015, cell): over += hair[tuple(np.clip(((root + up * h - low) / cell).astype(int), 0, size - 1).T)]
    wanted = np.interp(high, [-.004, .006, .03, .05], [.6, 1.7, 1.2, .06]) * (1 + 3.5 * middle) + 2.5 * np.clip(1 - over / np.median(over), 0, 1)
    k = RNG.choice(len(root), FILLED, replace=False, p=wanted / wanted.sum()); root, up = root[k], up[k]
    # The guide that passes nearest, of those that go back. A strand follows it from there on.
    back = np.where(~beside_face(guides))[0]; early = guides[back][:, :9]; n = guides.shape[1]
    guide, begin = np.zeros(FILLED, int), np.zeros(FILLED, int)
    for i in range(FILLED):
        far = ((early - root[i]) ** 2).sum(2) + (np.arange(9) * .0012) ** 2; near = far.min(1); one = RNG.choice(np.argsort(near)[:5]); guide[i], begin[i] = back[one], far[one].argmin()
    t = np.linspace(0, 1, n)[None]; at = begin[:, None] + (n - 1 - begin[:, None]) * t * RNG.uniform(.86, 1, (FILLED, 1)); j = np.minimum(at.astype(int), n - 2); r = (at - j)[..., None]
    g = guides[guide]; row = np.arange(FILLED)[:, None]; path = g[row, j] * (1 - r) + g[row, j + 1] * r
    gone = np.r_[np.zeros((1, FILLED)), np.cumsum(np.linalg.norm(np.diff(path, axis=1), axis=2), 1).T].T
    # Half of the way to the side stays, so that they don't all run together.
    way = root - path[:, 0]; meet = np.clip(gone / RNG.uniform(.03, .07, (FILLED, 1)), 0, 1); meet = meet * meet * (3 - 2 * meet)
    side = way / np.maximum(np.linalg.norm(way, axis=1, keepdims=True) / .0045, 1); q = path + way[:, None] * (1 - meet)[..., None] + side[:, None] * (meet * (1 - .6 * t))[..., None]
    f = RNG.uniform(0, 6.3, (FILLED, 3)); q += (np.sin(9 * t[..., None] + f[:, None]) - np.sin(f[:, None])) * .0007
    # None goes through the skin, and at first all of them lie on it instead of standing up from it.
    gone = np.c_[np.zeros(FILLED), np.cumsum(np.linalg.norm(np.diff(q, axis=1), axis=2), 1)][:, :11]
    far, out = head.away(q[:, :11]); top = .0015 + .16 * gone + 9 * np.maximum(gone - .02, 0) ** 2 + np.maximum(gone - .06, 0)
    q[:, :11] += out * (np.clip(far, np.where(far > -.03, .0012, far), np.maximum(top, .0012)) - far)[..., None]; q[:, 0] = root - up * .0005
    return q, guide


def begun(skin, guides):
    """Short fine hairs where the hair begins, denser toward it. They lie back the way the long ones beside them go."""
    root, up, high, middle = scalp(skin, .06); keep = RNG.uniform(0, 1, len(root)) < np.interp(high, [-.02, -.004, .03, .055], [0, .5, 1, 0]) * (.45 + .55 * middle)
    root, up, high = root[keep][:SHORT], up[keep][:SHORT], high[keep][:SHORT]; assert len(root) == SHORT
    # What hangs beside the face goes down from its root, and these go back.
    back = guides[guides[:, -1, 1] > guides[:, 0, 1] - .05]; far = ((root[:, None] - back[None, :, 0]) ** 2).sum(2); i = np.argsort(far, 1)[:, :6]
    w = 1 / (np.take_along_axis(far, i, 1) + 1e-5); way = unit((unit(back[i, 3] - back[i, 0]) * w[..., None]).sum(1))
    side = np.cross(up, way); way = unit(way + side * RNG.normal(0, .13, (SHORT, 1))); way = unit(way - up * (way * up).sum(1, keepdims=True))
    t = np.linspace(0, 1, POINTS)[None, :, None]; long = (RNG.uniform(.007, .022, SHORT) * np.interp(high, [-.02, .03], [.45, 1.4]))[:, None, None]
    bend = RNG.normal(0, .12, (SHORT, 1, 1)); q = root[:, None] + long * (t * way[:, None] + t * t * bend * side[:, None])
    q += up[:, None] * (.0004 + long * (.13 * t - .11 * t * t))
    guide = ((root[:, None] - guides[None, :, 0]) ** 2).sum(2).argmin(1)
    return q, guide


def closer(guides, head):
    """The guides beside the face, nearer to the cheek than the cards are."""
    face = beside_face(guides); g = guides[face]; t = np.linspace(0, 1, g.shape[1])[None]
    far, out = head.away(g); wanted = .004 + (far - .004) * .5; move = np.minimum(wanted - far, 0) * np.interp(t, [0, .08, .35], [0, .2, 1])
    move = move[..., None] * out
    for _ in range(3): move[:, 1:-1] = (move[:, :-2] + 2 * move[:, 1:-1] + move[:, 2:]) / 4
    g = g + move; far, out = head.away(g); g += out * np.maximum(.003 - far, 0)[..., None] * (far > -.02)[..., None]; new = guides.copy(); new[face] = g
    return new


def locked(guides):
    """Guides that run beside each other come closer toward their tips, so that the hair falls in locks with gaps between them. Beside
    the face each lock has a length and a direction of its own."""
    flat = guides[:, [3, 7, 11, 15]].reshape(len(guides), -1); left, out = np.ones(len(guides), bool), guides.copy(); n = guides.shape[1]
    face = beside_face(guides); t = np.linspace(0, 1, n)[None, :, None]; pull = np.where(face, .85, .45)[:, None, None] * t ** 1.2
    for i in RNG.permutation(len(guides)):
        if not left[i]: continue
        far = np.where(left & (face == face[i]), np.sqrt(((flat - flat[i]) ** 2).sum(1) / 4), 1)
        near = np.argsort(far)[:RNG.integers(3, 7) if face[i] else RNG.integers(4, 9)]; near = near[far[near] < .012]
        left[near] = False; out[near] += (guides[near].mean(0) - guides[near]) * pull[near]
        if face[i]:
            at = np.linspace(0, n - 1, n) * RNG.uniform(.68, 1); k = np.minimum(at.astype(int), n - 2); r = (at - k)[None, :, None]
            # Forward or back along the cheek, and a slight bend.
            sway = RNG.normal(0, .007) * t ** 1.6 + RNG.normal(0, .0025) * np.sin(np.pi * 1.5 * t)
            out[near] = out[near][:, k] * (1 - r) + out[near][:, k + 1] * r + sway * np.array([0, 0, 1])
    return out


class Room:
    """How much hair there is around a point, in voxels of 4 mm, and where the head is."""
    CELL = .004

    def __init__(self, strands, head):
        self.low = np.minimum(strands.reshape(-1, 3).min(0), head.reshape(-1, 3).min(0)) - .04
        self.size = np.ceil((np.maximum(strands.reshape(-1, 3).max(0), head.reshape(-1, 3).max(0)) + .04 - self.low) / self.CELL).astype(int)
        step = np.linalg.norm(np.diff(strands, axis=1), axis=2); middle = (strands[:, 1:] + strands[:, :-1]) / 2
        self.hair = np.zeros(self.size); parts = 3
        for k in range(parts):   # A segment is longer than a voxel.
            at = strands[:, :-1] + np.diff(strands, axis=1) * ((k + .5) / parts)
            np.add.at(self.hair, tuple(self.cell(at).reshape(-1, 3).T), step.reshape(-1) / parts)
        # Meters of strand times their width per volume: the share of light that is stopped in each meter.
        self.hair = self.blurred(self.hair, 1) * 7e-5 / self.CELL ** 3
        shell = np.zeros(self.size, bool)
        for a, b in [(i, j) for i in range(5) for j in range(5 - i)]:
            at = head[:, 0] * (a / 4) + head[:, 1] * (b / 4) + head[:, 2] * (1 - (a + b) / 4); shell[tuple(self.cell(at).T)] = True
        # Filled where the shell is on both sides along two of the three axes.
        votes = np.zeros(self.size, int)
        for axis in range(3):
            votes += np.logical_or.accumulate(shell, axis) & np.flip(np.logical_or.accumulate(np.flip(shell, axis), axis), axis)
        self.head = (votes >= 2) | shell

    def cell(self, at): return np.clip(((at - self.low) / self.CELL).astype(int), 0, self.size - 1)

    @staticmethod
    def blurred(v, r):
        for axis in range(3):
            c = np.cumsum(np.pad(v, [(r + 1, r) if a == axis else (0, 0) for a in range(3)]), axis); n = v.shape[axis]
            v = (np.take(c, np.arange(2 * r + 1, 2 * r + 1 + n), axis) - np.take(c, np.arange(n), axis)) / (2 * r + 1)
        return v

    def outward(self, at):
        solid = np.minimum(self.hair / 40, 1) + self.head * 1.5
        for _ in range(3): solid = self.blurred(solid, 3)
        i = tuple(self.cell(at).reshape(-1, 3).T)
        return unit(-np.stack([g[i] for g in np.gradient(solid)], 1)).reshape(at.shape)

    def openness(self, at, normal):
        """The share of the light from all around that comes through the hair, more of it from the sides the hair faces."""
        k = np.arange(32) + .5; z = 1 - 2 * k / 32; a = k * 2.39996; r = np.sqrt(1 - z * z)
        light, whole = np.zeros(at.shape[:2]), np.zeros(at.shape[:2])
        for d in np.stack([r * np.cos(a), r * np.sin(a), z], 1):
            depth = np.zeros(at.shape[:2])
            for reach in np.r_[np.arange(1, 9) * .004, .042, .055, .07]:
                i = tuple(self.cell(at + d * (reach + .001)).reshape(-1, 3).T); wide = .004 if reach < .04 else .014
                depth += (self.hair[i] * wide + self.head[i] * 9.).reshape(depth.shape)
            share = np.clip((normal * d).sum(2) * .5 + .5, 0, 1); light += share * np.exp(-depth * .55); whole += share
        return light / whole


def followed(strands, guide, guides):
    """For each strand its guide and two more beside it, the shares of these two, and where along its guide it begins and ends."""
    count, n = guides.shape[:2]; flat = guides.reshape(count, -1).astype(np.float32); square = (flat ** 2).sum(1); near = np.zeros((count, 8), int)
    for i in range(0, count, 500):   # The mean distance of guides, point by point.
        far = square[i:i + 500, None] + square - 2 * flat[i:i + 500] @ flat.T; far[np.arange(len(far)), np.arange(i, i + len(far))] = 9
        near[i:i + 500] = np.argsort(far, 1)[:, :8]
    # Where on its guide the root and the tip of a strand are nearest.
    t = np.linspace(0, n - 1, 256); k = np.minimum(t.astype(int), n - 2); fine = guides[:, k] + (guides[:, k + 1] - guides[:, k]) * (t - k)[None, :, None]
    ends = np.zeros((len(strands), 2), int); all_, shares = np.zeros((len(strands), 3), int), np.zeros((len(strands), 2), int); all_[:, 0] = guide
    for i in range(0, len(strands), 2000):
        s = slice(i, i + 2000); own = fine[guide[s]]; q = strands[s]
        ends[s] = np.stack([((own - q[:, None, e]) ** 2).sum(2).argmin(1) for e in (0, -1)], 1)
        # Four places of the strand against the same places of each guide.
        at = np.round(ends[s, :1] + (ends[s, 1:] - ends[s, :1]) * np.linspace(0, 1, 4)).astype(int); some = q[:, np.linspace(0, n - 1, 4).round().astype(int)]
        beside = np.c_[guide[s], near[guide[s]]]; far = np.sqrt(((fine[beside[:, :, None], at[:, None]] - some[:, None]) ** 2).sum(3)).mean(2)
        # A guide that is far from the own one belongs to other hair.
        apart = np.sqrt(((flat[beside] - flat[guide[s]][:, None]) ** 2).sum(2) / n); far = np.where(apart > .02, 9, far)
        two = np.argsort(far[:, 1:], 1)[:, :2] + 1; row = np.arange(len(q))[:, None]; weight = 1 / (far[row, np.c_[np.zeros(len(q), int), two]] + .002) ** 2
        weight[:, 1:] *= far[row, two] < 1; weight /= weight.sum(1, keepdims=True)
        all_[s, 1:] = np.where(weight[:, 1:] > 0, beside[row, two], guide[s][:, None]); shares[s] = np.floor(weight[:, 1:] * 255)
    ends[:, 1] = np.maximum(ends[:, 1], ends[:, 0])
    return all_, shares, ends


def octahedral(n):
    n = n / np.abs(n).sum(-1, keepdims=True); xy = n[..., :2]
    folded = (1 - np.abs(xy[..., ::-1])) * np.where(xy >= 0, 1, -1); xy = np.where(n[..., 2:] >= 0, xy, folded)
    return np.round((xy * .5 + .5) * 255).astype(np.uint8)


def planes(values):
    """Differences along each curve, the low bytes first and then the high ones, which packs much better."""
    d = np.diff(values, axis=1, prepend=np.zeros_like(values[:, :1])); b = d.astype(d.dtype.newbyteorder("<")).tobytes()
    return b"".join(b[i::d.dtype.itemsize] for i in range(d.dtype.itemsize))


def follow_tables(strands, guide, guides):
    all_, shares, ends = followed(strands, guide, guides)
    return all_.astype("<u2").tobytes(), shares.astype(np.uint8).tobytes(), ends.astype(np.uint8).tobytes()


def main(source, figure, target):
    z = np.load(source); glb = Glb(figure); cards, skin = glb.part("hair"), glb.part("skin")
    moved = cards["POSITION"] - y_up(z["V"]); shift = moved.mean(0)
    assert np.abs(moved - shift).max() < 1e-4, "the cards of the figure aren't those of this groom"
    guides, length = resampled(y_up(z["guides"]) + shift, z["off"], POINTS); line = y_up(z["line"]) + shift; surface = Skin(skin)
    guides = locked(closer(guides, surface)); length = np.linalg.norm(np.diff(guides, axis=1), axis=2).sum(1)
    q, guide, _ = grown(guides, length); more, other = filled(skin, surface, guides, q); short, beside = begun(skin, guides)
    is_short = np.arange(STRANDS) >= STRANDS - SHORT; q, guide = np.concatenate([q, more, short]), np.r_[guide, other, beside]; order = RNG.permutation(len(q)); q, guide, is_short = q[order], guide[order], is_short[order]
    head = skin["POSITION"][skin["F"]].astype(float); head = head[head[:, :, 1].min(1) > 1.45]
    room = Room(q, head); normal = room.outward(q); open_ = room.openness(q, normal)
    # Only what hangs in the ponytail follows its bones, as with the cards.
    s = along(guides, line); tail = (s.max(1) > .35) & (guides[:, :, 1].min(1) > .14); s = along(q, line)
    g = np.interp(s, STATIONS, [0, .35, 1.5, 2.5, 3.5, 4.5, 5]); low = np.floor(g).astype(int).clip(0, 4); f = g - low
    f = f * f * (3 - 2 * f); hangs = (tail[guide] & ~is_short)[:, None]; pair = np.where(hangs, low + 1, 0); share = np.where(hangs, f, 0)
    pairs = [(0, 0)] + [(k, k + 1) for k in range(5)]
    # The same bones as the cards have, looked up at the nearest corner of some points.
    names = [glb.json["nodes"][j]["name"] for j in glb.json["skins"][0]["joints"]]; column = [names.index(b) for b in BONES]
    row = RNG.integers(0, q.size // 3, 1500); at = q.reshape(-1, 3)[row]
    near = np.array([((cards["POSITION"] - p) ** 2).sum(1).argmin() for p in at])
    dense = np.zeros((len(near), len(names))); scale = 1 if cards["WEIGHTS_0"].dtype == np.float32 else np.iinfo(cards["WEIGHTS_0"].dtype).max
    np.add.at(dense, (np.arange(len(near))[:, None], cards["JOINTS_0"][near]), cards["WEIGHTS_0"][near] / scale)
    own = np.zeros((len(near), 6)); p, w = pair.reshape(-1)[row], share.reshape(-1)[row]; both = np.array(pairs)[p]
    np.add.at(own, (np.arange(len(near)), both[:, 0]), 1 - w); np.add.at(own, (np.arange(len(near)), both[:, 1]), w)
    off = np.abs(own - dense[:, column]).max(1)
    print(f"weights differ from the cards by {off.mean():.3f} on average, by more than 0.3 at {(off > .3).mean():.1%}")

    low_, high = np.minimum(q.min((0, 1)), guides.min((0, 1))), np.maximum(q.max((0, 1)), guides.max((0, 1)))
    fine = lambda v: np.round((v - low_) / (high - low_) * 65535).astype(np.uint16)
    weights = (np.round(share * 4095).astype(np.uint16) << 4) | pair.astype(np.uint16)
    width = np.broadcast_to(RNG.uniform(.75, 1, (len(q), 1)) * np.where(is_short, .6, 1)[:, None], q.shape[:2])
    byte = lambda v: np.round(np.clip(v, 0, 1) * 255).astype(np.uint8)
    widths = byte(width)
    # Leave the fine tips at the hairline and give the first few points enough width to cover the scalp.
    root = np.interp(np.linspace(0, 1, POINTS), [0, .2, .6, 1], [1.55, 1.4, 1, 1])
    widths[is_short] = np.rint(widths[is_short] * root).astype(np.uint8)
    body = b"".join([planes(fine(q)), planes(weights), planes(octahedral(normal)), planes(byte(open_)), planes(widths),
                     *follow_tables(q, guide, guides), planes(fine(guides))])
    text = lambda s: bytes([len(s)]) + s.encode()
    # Nothing is changed yet: no moved or marked guides, no partings, no rings and no new normals.
    start = b"GROOM\0\0\2" + struct.pack("<11I", len(q), POINTS, len(guides), len(BONES), len(pairs), 0, 0, 0, 0, 0, 0) + struct.pack("<6f", *low_, *high)
    start += text(SLOT) + b"".join(map(text, BONES)) + bytes(np.array(pairs, np.uint8).reshape(-1))
    packed = zlib.compress(body, 9); open(target, "wb").write(start + packed)
    print(f"{len(q)} strands of {POINTS} points, {len(guides)} guides, box {low_.round(3)} to {high.round(3)}")
    print(f"openness {np.percentile(open_, [5, 25, 50, 75, 95]).round(2)}, {len(body) / 1e6:.1f} MB packed into {(len(start) + len(packed)) / 1e6:.1f} MB")
    return q, normal, open_


if __name__ == "__main__":
    main(*sys.argv[1:4])
