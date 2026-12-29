"""Makes a test osu! folder for the README pictures, without touching the real one.

The beatmaps, songs and skins are copied with reflinks (instant and free on
btrfs), and collection.db is made from scratch with invented names, so no one's
own collections end up in a picture. For the Downloads picture, a few sets are
taken out of the copy and put in a "To download" collection, along with the
beatmaps from the real collections that aren't installed.

Usage: python scripts/readme-pictures/make_test_osu.py REAL_OSU_FOLDER TEST_FOLDER
"""

import random
import struct
import subprocess
import sys
from pathlib import Path

SETS_TO_DOWNLOAD = 9
COPIED = ["osu!.db", "scores.db", "osu!.exe", "Skins", "Songs"]


class Reader:
    def __init__(self, data):
        self.data = data
        self.at = 0

    def take(self, n):
        chunk = self.data[self.at : self.at + n]
        self.at += n
        return chunk

    def i32(self):
        return struct.unpack("<i", self.take(4))[0]

    def f32(self):
        return struct.unpack("<f", self.take(4))[0]

    def u8(self):
        return self.take(1)[0]

    def uleb(self):
        value, shift = 0, 0
        while True:
            byte = self.u8()
            value |= (byte & 0x7F) << shift
            if byte < 0x80:
                return value
            shift += 7

    def string(self):
        if self.u8() == 0:
            return ""
        return self.take(self.uleb()).decode("utf-8", "replace")


def nomod_stars(r):
    stars = 0.0
    for _ in range(r.i32()):
        r.take(1)
        mods = r.i32()
        kind = r.u8()
        value = r.f32() if kind == 0x0C else struct.unpack("<d", r.take(8))[0]
        if mods == 0:
            stars = value
    return stars


def read_beatmaps(path):
    """The fields the collections are picked by, the same way the app reads them."""
    r = Reader(path.read_bytes())
    r.i32()
    r.take(4 + 1 + 8)
    r.string()
    header_end = r.at
    maps = []
    for _ in range(r.i32()):
        start = r.at
        artist, _, title, _, _, difficulty, _, md5, _ = [r.string() for _ in range(9)]
        r.take(1 + 2 * 3 + 8)
        ar = r.f32()
        r.take(4 * 3 + 8)
        stars = [nomod_stars(r) for _ in range(4)]
        r.take(4)
        length_ms = r.i32()
        r.take(4)
        bpms = []
        for _ in range(r.i32()):
            beat, offset, sets_bpm = struct.unpack("<ddB", r.take(17))
            if sets_bpm and beat > 0:
                bpms.append(60000 / beat)
        r.take(4 + 4 + 4 + 4 + 2 + 4)
        mode = r.u8()
        r.string()
        r.string()
        r.take(2)
        r.string()
        r.take(1 + 8 + 1)
        folder = r.string()
        r.take(8 + 5 + 4 + 1)
        maps.append(
            {
                "md5": md5,
                "title": f"{artist} - {title} [{difficulty}]",
                "stars": stars[mode] if mode < 4 else 0,
                "mode": mode,
                "ar": ar,
                "length": length_ms / 1000,
                "bpm": max(bpms) if bpms else 0,
                "folder": folder,
                "bytes": (start, r.at),
            }
        )
    return r.data[:header_end], maps


def remove_sets(test, header, maps, folders):
    """Takes whole beatmap sets out of the test copy, so the app can download them again."""
    kept = [m for m in maps if m["folder"] not in folders]
    data = bytearray(header)
    data += struct.pack("<i", len(kept))
    source = (test / "osu!.db").read_bytes()
    for m in kept:
        start, end = m["bytes"]
        data += source[start:end]
    data += source[maps[-1]["bytes"][1]:]
    (test / "osu!.db").write_bytes(data)
    for folder in folders:
        subprocess.run(["rm", "-rf", test / "Songs" / folder], check=True)
    return kept


def read_collection_md5s(path):
    r = Reader(path.read_bytes())
    r.i32()
    md5s = []
    for _ in range(r.i32()):
        r.string()
        md5s += [r.string() for _ in range(r.i32())]
    return md5s


def write_string(out, text):
    raw = text.encode()
    out.append(0x0B)
    size = len(raw)
    while True:
        byte = size & 0x7F
        size >>= 7
        out.append(byte | (0x80 if size else 0))
        if not size:
            break
    out.extend(raw)


def write_collections(path, collections):
    out = bytearray(struct.pack("<ii", 20150203, len(collections)))
    for name, md5s in collections:
        write_string(out, name)
        out.extend(struct.pack("<i", len(md5s)))
        for md5 in md5s:
            write_string(out, md5)
    path.write_bytes(out)


def pick(maps, rule, count, rng):
    chosen = [m["md5"] for m in maps if m["mode"] == 0 and rule(m)]
    rng.shuffle(chosen)
    return chosen[:count]


def main():
    real, test = Path(sys.argv[1]), Path(sys.argv[2])
    test.mkdir(parents=True, exist_ok=True)
    for name in COPIED:
        if not (test / name).exists():
            subprocess.run(["cp", "-a", "--reflink=always", real / name, test], check=True)
    for name in ["Data", "Downloads"]:
        (test / name).mkdir(exist_ok=True)

    header, maps = read_beatmaps(test / "osu!.db")
    rng = random.Random(7)
    taken_out = [m for m in maps if m["mode"] == 0 and 5 <= m["stars"] < 6.5]
    rng.shuffle(taken_out)
    folders = list(dict.fromkeys(m["folder"] for m in taken_out))[:SETS_TO_DOWNLOAD]
    missing = [m["md5"] for m in maps if m["folder"] in folders]
    if len(maps) == len(read_beatmaps(real / "osu!.db")[1]):
        maps = remove_sets(test, header, maps, set(folders))
    installed = {m["md5"] for m in maps}
    missing += [md5 for md5 in read_collection_md5s(real / "collection.db") if md5 not in installed]

    collections = [
        ("Practice", pick(maps, lambda m: 6 <= m["stars"] < 7.5, 86, rng)),
        ("Warm up", pick(maps, lambda m: 3 <= m["stars"] < 4.5, 40, rng)),
        ("Speed", pick(maps, lambda m: m["bpm"] >= 220, 31, rng)),
        ("Long maps", pick(maps, lambda m: m["length"] > 300, 27, rng)),
        ("Tournament pool", pick(maps, lambda m: 5.5 <= m["stars"] < 7, 21, rng)),
        ("Favorites", pick(maps, lambda m: 4.5 <= m["stars"] < 6.5, 48, rng)),
        ("To download", list(dict.fromkeys(missing))),
    ]
    write_collections(test / "collection.db", collections)
    for name, md5s in collections:
        print(f"{name}: {len(md5s)}")


if __name__ == "__main__":
    main()
