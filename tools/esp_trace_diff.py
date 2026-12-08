#!/usr/bin/env python3
"""Compares the stack frames of ported calls between a run with every port off and one with
ports on (`RL_ESP_TRACE=1`, docs/PORTING_GUIDE.md section 3).

    tools/esp_trace_diff.py [--new-pairs] NONE_TRACE... -- NATIVE_TRACE...

Each trace line is `callee ESP caller caller-ESP calls`. For every caller/callee pair seen in
both, prints the distances (caller ESP - callee ESP) the native run has and the original never
does. `--new-pairs` also lists the pairs the original never has (a port that calls a helper
directly where the original goes through a wrapper or a jump). A distance 4 off is a direct
call where the original jumps (or the reverse) or a push not reproduced; a distance of 0 or 4
is a port that does not reproduce its frame at all. The caller is the innermost traced call
still running (a guest call ends once the guest runs above its entry ESP; a tail jump's target
has the jumper's caller), in both runs.
"""
import collections
import csv
import pathlib
import sys


def names():
    path = pathlib.Path(__file__).resolve().parent.parent / "inventory" / "functions.csv"
    rows = csv.reader(path.open())
    col = next(rows).index("name")
    out = {}
    for r in rows:
        try:
            out[int(r[0], 16)] = r[col]
        except (ValueError, IndexError):
            pass
    return out


def load(files):
    seen = collections.defaultdict(collections.Counter)
    for f in files:
        for line in open(f):
            a, e, pa, pe, n = line.split()
            a, e, pa, pe = (int(x, 16) for x in (a, e, pa, pe))
            if pa:
                seen[(pa, a)][pe - e] += int(n)
    return seen


def main(argv):
    new_pairs = "--new-pairs" in argv
    argv = [a for a in argv if a != "--new-pairs"]
    if "--" not in argv:
        sys.exit(__doc__)
    i = argv.index("--")
    orig, nat = load(argv[:i]), load(argv[i + 1 :])
    n = names()
    bad = 0
    for (pa, a), dist in sorted(nat.items()):
        if (pa, a) not in orig and not new_pairs:
            continue
        want_set = orig.get((pa, a), {})
        extra = {d: c for d, c in dist.items() if d not in want_set}
        if extra:
            bad += 1
            got = " ".join(hex(d) for d in sorted(extra))
            want = " ".join(hex(d) for d in sorted(want_set)) or "never"
            print(f"{pa:#x} {n.get(pa, '?')} -> {a:#x} {n.get(a, '?')}: {got} (original {want}), {sum(extra.values())} calls")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
