#!/usr/bin/env python3
"""Works out where computer clans may build and wait on the five network maps (P6-48), which list neither themselves.

    tools/skirmish_places.py ORIGINAL_DIR > crates/rl-game/src/skirmish/places.rs

ORIGINAL_DIR is the extracted disc. The result holds coordinates of our own, nothing of the maps' content.

A lot is free building ground with a way around it, away from the other lots, so that whatever is built nobody is shut in.
Each start gets its lots nearest first (on foot from the sanctuary), from a list of sizes (`WISHES`); a size takes the
buildings that need it, so that a farm does not use up the room of a barracks.
"""
import struct
import sys
from collections import deque

MAPS = ("CIRQUE", "MASSIF", "CHAMPS", "CRANE", "ALIBABA")
KINDS = ("light barr sanct store farm wshop libr lab hangar wall ctow gtow port circus garage monast market crystal helip "
         "hosp fusion t21").split()
DIM = dict(light=(3, 4), barr=(5, 6), sanct=(6, 5), store=(5, 5), farm=(3, 4), wshop=(6, 6), libr=(6, 5), lab=(4, 6),
           hangar=(6, 6), wall=(1, 1), ctow=(2, 3), gtow=(2, 3), port=(1, 1), circus=(4, 5), garage=(4, 6), monast=(4, 5),
           market=(4, 5), crystal=(2, 2), helip=(4, 5), hosp=(3, 4), fusion=(4, 5), t21=(3, 4))
# The lots, by size: 0 large, 1 middle, 2 small, 3 tower, 4 the sanctuary's own place, to build it again; 5 as 0, but for the
# middle buildings as well: every large lot after the third, at a start that has room for less than four middle ones.
SIZES = ((6, 6), (4, 6), (3, 4), (2, 3), (6, 5))
WISHES = [0, 2, 0, 1, 2, 0, 3, 0, 1, 2, 0, 1, 3, 0, 2, 1, 0, 1, 2, 3, 0, 1, 0, 2, 1, 3, 0, 1, 2, 0]
WAITING = 8     # waiting places a start, 3 by 3 tiles
GAP = 3         # tiles between two lots; with 2 a clan was once seen to stall for good (P6-47)
TIGHT = {"MASSIF": 2}   # a map without the room for that
RADIUS = 110    # tiles on foot from the sanctuary, and nearer to it than to any other
WAVES = 4


def near(t):
    x, y = t & 255, t >> 8
    return [u for u, ok in ((t - 1, x > 0), (t + 1, x < 255), (t - 256, y > 0), (t + 256, y < 255)) if ok]


class Map:
    def __init__(self, d, gap=GAP):
        self.gap = gap
        flags, images, self.cls = d[4:0x10004], struct.unpack_from("<65536H", d, 0x10004), d[0x30004:0x40004]
        self.w, self.h = struct.unpack_from("<2H", d, 0x5001C)
        # Where units walk, and the building ground that is clear of goods, food and the map's edge.
        self.free = [not flags[t] & 1 and (t & 255) < self.w and (t >> 8) < self.h for t in range(65536)]
        self.good = [self.free[t] and 0x15D <= images[t] <= 0x1A4 and not 0x1C <= self.cls[t] <= 0x34 and not 0x42 <= self.cls[t] <= 0x44
                     and 1 < (t & 255) < self.w - 2 and 1 < (t >> 8) < self.h - 2 for t in range(65536)]
        at = 0x50030
        count, size = struct.unpack_from("<2H", d, at)
        at += 4
        self.starts, self.taken, self.solid = {}, set(), set()
        for _ in range(count):
            r = d[at + 2:at + 2 + size]
            at += 2 + size
            w, h = DIM[KINDS[r[8]]]
            self.taken.update(self.box(r[2], r[3], w, h, 1 if KINDS[r[8]] == "wall" else gap))
            self.solid.update(self.box(r[2], r[3], w, h))
            if KINDS[r[8]] == "sanct":
                self.starts[r[4]] = (r[2], r[3])
        # Nor where the first units stand: nobody moves an idle one, and a builder waits for ever until he does.
        count, size = struct.unpack_from("<2H", d, at)
        at += 4
        for _ in range(count):
            r = d[at + 2:at + 2 + size]
            at += 2 + size
            self.taken.update(self.box(r[8], r[9], 1, 1, 1))

    def box(self, x, y, w, h, m=0):
        return [j * 256 + i for j in range(max(0, y - m), min(256, y + h + m))
                for i in range(max(0, x - m), min(256, x + w + m))]

    def walk(self, start, radius):
        """The tiles reached on foot from around the sanctuary at `start`, with the steps to them."""
        seen = {t: 0 for t in self.box(*start, 6, 5, 1) if self.free[t] and t not in self.solid}
        q = deque(seen)
        while q:
            t = q.popleft()
            if seen[t] < radius:
                for u in near(t):
                    if u not in seen and self.free[u] and u not in self.solid:
                        seen[u] = seen[t] + 1
                        q.append(u)
        return seen

    def lot(self, clan, w, h, gap):
        """The nearest free lot of `w` by `h` with a way around it; on a tight map the one that uses up least ground."""
        best = None
        for n, t in enumerate(self.order[clan]):
            x, y = t & 255, t >> 8
            if all(self.good[u] and u not in self.taken for u in self.box(x, y, w, h)) and all(
                    self.free[u] and u not in self.solid for u in self.box(x, y, w, h, 1)):
                used = n / 50 + sum(self.good[u] and u not in self.taken for u in self.box(x, y, w, h, gap))
                if best is None or used < best[0]:
                    best = used, x, y
                if self.gap == GAP:
                    break
        if best is None:
            return None
        self.taken.update(self.box(*best[1:], w, h, gap))
        return best[1:]

    def places(self):
        self.order = {}
        reach = {c: self.walk(s, RADIUS) for c, s in self.starts.items()}
        for c in self.starts:
            mine = [t for t, v in reach[c].items() if all(v < reach[o].get(t, v + 1) or o == c for o in reach)]
            self.order[c] = sorted(mine, key=lambda t: (reach[c][t], t))
        sites = {c: [(4, *s)] for c, s in self.starts.items()}
        wait = {c: [] for c in self.starts}
        for n, size in enumerate(WISHES):
            for c in sorted(self.starts):
                at = self.lot(c, *SIZES[size], self.gap)
                if at:
                    sites[c].append((size, *at))
                if n % 3 == 1 and len(wait[c]) < WAITING:
                    at = self.lot(c, 3, 3, 1)
                    if at:
                        wait[c].append(at)
        for c, lots in sites.items():
            if sum(s[0] == 1 for s in lots) < 4:
                large = [i for i, s in enumerate(lots) if s[0] == 0]
                for i in large[3:]:
                    lots[i] = (5, *lots[i][1:])
        return sites, wait

    def waves(self):
        """Tiles at the map's edge, far from the starts and from each other."""
        reach = set(self.walk(self.starts[0], 10 ** 6))
        edge = [t for t in reach if min(t & 255, t >> 8, self.w - 1 - (t & 255), self.h - 1 - (t >> 8)) == 3]
        out, points = [], [(x + 3, y + 2) for x, y in self.starts.values()]
        for _ in range(WAVES):
            t = max(edge, key=lambda t: (min((x - (t & 255)) ** 2 + (y - (t >> 8)) ** 2 for x, y in points), -t))
            points.append((t & 255, t >> 8))
            out.append((t & 255, t >> 8))
        return out


def main():
    from concurrent.futures import ProcessPoolExecutor
    with ProcessPoolExecutor() as ex:
        parts = list(ex.map(one, MAPS))
    print("//! Made by `tools/skirmish_places.py`: where computer clans may build and wait on the network maps.\n")
    print("use super::Places;\n\n#[rustfmt::skip]\npub(super) const PLACES: [(&str, Places); 5] = [")
    print("\n".join(parts))
    print("];")


def one(name):
    m = Map(open(f"{sys.argv[1]}/INSTALHD/WORLD/NET/{name}.NET", "rb").read(), TIGHT.get(name, GAP))
    sites, wait = m.places()
    for c in sorted(sites):
        n = [sum(s[0] == k for s in sites[c]) for k in range(6)]
        print(f"{name} start {c}: large {n[0]}+{n[5]}, middle {n[1]}, small {n[2]}, tower {n[3]}; waiting {len(wait[c])}", file=sys.stderr)
    show = lambda v: "&[" + ", ".join(str(p) for p in v) + "]"
    out = [f'    ("{name}", Places {{', "        sites: ["]
    out += [f"            {show(sites[c])}," for c in range(4)]
    out += ["        ],", "        waiting: ["]
    out += [f"            {show(wait[c])}," for c in range(4)]
    out += ["        ],", f"        waves: {show(m.waves())},", "    }),"]
    return "\n".join(out)


if __name__ == "__main__":
    main()
