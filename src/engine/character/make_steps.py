"""Writes the sounds of the default character's steps into a folder, small WAV files with one channel.

    python make_steps.py steps          the files
    python make_steps.py steps --look   and how long, how loud and how bright each one is

A step is a heel, a moment later the ball of the foot, and what the ground does under them. Everything is made of noise
and of tones that die away, from a fixed start, so the files are the same each time. They belong to nobody."""
import math, os, random, struct, sys, wave

RATE = 22050

def silence(seconds): return [0.0] * int(RATE * seconds)

def band(noise, low, high):
    """What of a sound lies between two pitches in Hz, softly cut."""
    a, b = (math.exp(-2 * math.pi * f / RATE) for f in (high, low)); x = y = x2 = y2 = 0.0; out = []
    for v in noise:   # two low passes of each kind, the lower one taken away
        x = v + (x - v) * a; x2 = x + (x2 - x) * a
        y = x2 + (y - x2) * b; y2 = y + (y2 - y) * b
        out.append(x2 - y2)
    return out

def burst(chance, seconds, low, high, rise, fall):
    """Noise that comes up in `rise` seconds and falls to a third in every `fall`."""
    noise = band([chance.uniform(-1, 1) for _ in range(int(RATE * seconds))], low, high)
    return [v * min(1, i / RATE / rise) * math.exp(-max(0, i / RATE - rise) / fall) for i, v in enumerate(noise)]

def tone(seconds, pitch, fall, slide=0.0):
    out, turn = [], 0.0
    for i in range(int(RATE * seconds)):
        t = i / RATE; turn += 2 * math.pi * pitch * (1 - slide * min(1, t / 0.05)) / RATE
        out.append(math.sin(turn) * math.exp(-t / fall) * min(1, t / 0.002))
    return out

def put(into, sound, at, loud):
    start = int(at * RATE)
    for i, v in enumerate(sound[:max(0, len(into) - start)]): into[start + i] += v * loud

def level(sound):
    most = max(abs(v) for v in sound) or 1.0
    return [v / most for v in sound]

def thump(chance, pitch=95, soft=0.0):
    """The weight of a body on a heel."""
    out = silence(0.16); put(out, tone(0.16, pitch, 0.028, 0.35), 0, 0.8); put(out, level(burst(chance, 0.1, 60, 420, 0.003 + soft, 0.02)), 0, 0.5)
    return level(out)

def stone(c):
    out = silence(0.3); toe = c.uniform(0.075, 0.095)
    put(out, thump(c, c.uniform(85, 100)), 0, 0.75)
    put(out, level(burst(c, 0.05, 900, 3800, 0.001, 0.007)), 0.001, 0.45)          # the edge of the heel
    put(out, thump(c, c.uniform(120, 140), 0.003), toe, 0.35)
    put(out, level(burst(c, 0.14, 1400, 5200, 0.012, 0.03)), toe + 0.005, 0.2)      # the sole goes flat
    return out

def wood(c):
    out = silence(0.36); toe = c.uniform(0.07, 0.09); board = c.uniform(0.93, 1.07)
    for at, loud in ((0, 1.0), (toe, 0.45)):
        for pitch, fall, part in ((112, 0.06, 0.9), (205, 0.045, 0.6), (337, 0.03, 0.4), (561, 0.016, 0.22), (890, 0.01, 0.12)):
            put(out, tone(0.25, pitch * board * c.uniform(0.98, 1.02), fall), at, part * loud)
        put(out, level(burst(c, 0.06, 500, 2600, 0.001, 0.009)), at, 0.4 * loud)
    return out

def grass(c):
    out = silence(0.36); toe = c.uniform(0.09, 0.12)
    put(out, thump(c, c.uniform(70, 80), 0.006), 0, 0.4)
    for at, loud, long in ((0, 0.8, 0.045), (toe, 0.55, 0.06)):
        blades = burst(c, 0.26, 1500, 6500, 0.02, long); weave = 0.0
        for i in range(len(blades)):   # single blades, not a hiss
            if i % 90 == 0: weave = c.uniform(0.15, 1.0)
            blades[i] *= weave
        put(out, level(band(blades, 1200, 7000)), at, loud)
    return out

def gravel(c):
    out = silence(0.38); toe = c.uniform(0.08, 0.11)
    put(out, thump(c, c.uniform(75, 90), 0.004), 0, 0.4)
    for at, loud, count, long in ((0, 1.0, 46, 0.045), (toe, 0.7, 40, 0.07)):
        for _ in range(count):   # stones that knock against each other, most of them at once
            pitch = c.uniform(1300, 5200); when = at + c.expovariate(1 / long)
            put(out, level(burst(c, 0.02, pitch * 0.7, pitch * 1.4, 0.0006, c.uniform(0.0015, 0.005))), when, loud * c.uniform(0.1, 0.55))
    return out

STEPS = [("step1", stone, 3), ("step2", stone, 8), ("grass1", grass, 5), ("grass2", grass, 6), ("gravel1", gravel, 7), ("gravel2", gravel, 9), ("wood1", wood, 11), ("wood2", wood, 12)]

def finished(sound):
    """No hum below what one hears, no click at the end, and all of them about as loud as each other."""
    sound = band(sound, 35, 9000); end = int(0.06 * RATE)
    for i in range(end): sound[-1 - i] *= i / end
    strong = math.sqrt(sum(v * v for v in sound[:int(0.2 * RATE)]) / (0.2 * RATE)); loud = min(0.13 / strong, 0.89 / max(abs(v) for v in sound))
    return [v * loud for v in sound]

if __name__ == "__main__":
    folder = sys.argv[1]; os.makedirs(folder, exist_ok=True)
    for name, make, start in STEPS:
        sound = finished(make(random.Random(start))); data = b"".join(struct.pack("<h", round(v * 32767)) for v in sound)
        with wave.open(os.path.join(folder, name + ".wav"), "wb") as f:
            f.setnchannels(1); f.setsampwidth(2); f.setframerate(RATE); f.writeframes(data)
        if "--look" in sys.argv:
            power = sum(v * v for v in sound); bright = sum((a - b) ** 2 for a, b in zip(sound[1:], sound))
            print(f"{name}: {len(sound) / RATE:.2f} s, {len(data) / 1024:.0f} KB, peak {max(map(abs, sound)):.2f}, strength {math.sqrt(power / len(sound)):.3f}, middle pitch {math.sqrt(bright / power) * RATE / 2 / math.pi:.0f} Hz")
