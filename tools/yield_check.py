#!/usr/bin/env python3
"""Find ported code that can reach a yielding import (docs/HYBRID.md section 2, rule 1).

    python3 tools/yield_check.py [inventory/functions.csv] [--check]

A native (ported or verified) function must not reach an import that stops the CPU: the nested guest
call then fails with `NestedError::Yielded`. This walks the static call graph from the inventory
(`callees`, `imports`) and prints every native function that reaches one, with a path to the import.

Yielding imports: PeekMessageA, GetMessageA, GetAsyncKeyState (returns non-zero only), ExitProcess,
ExitThread, DispatchMessageA, SendMessageA, CreateWindowExA (window-procedure callbacks), and the
DirectPlay ordinals `#1` and `#2` (both flagged, because the DLL is not checked per ordinal; `#2` is
DirectPlayEnumerate, see crates/rl-hybrid/src/win32.rs). The inventory's `imports` column gives the
names; `#N` tokens are DPLAYX ordinals.

Limits: `indirect` call sites are not followed, so a clean result is a lower bound. The report counts
them. DirectPlay COM vtable calls are indirect and invisible to the walk, so the known ones are listed by
hand in VTABLE_YIELDS (address -> reason) and treated as direct yield roots; they are reported as NEW
unless also in KNOWN_REACHES (they are not). Functions listed in KNOWN_REACHES are known and accepted for now; `--check` exits 1 on anything
else, so it can be used as a gate.
"""
import csv
import sys
from collections import deque

YIELDING_IMPORTS = {
    "PeekMessageA", "GetMessageA", "GetAsyncKeyState", "ExitProcess", "ExitThread",
    "DispatchMessageA", "SendMessageA", "CreateWindowExA", "#1", "#2",
}

# Accepted reaches, each with the reason. Owner decision pending (see the PIN in the notes).
KNOWN_REACHES = {
    "0x417698": "screen_draw_frame reaches #2 via 0x4682bb; the branch is never taken in the replays",
    "0x46006c": "window_create_main calls CreateWindowExA; window-procedure callbacks yield, not reached in replays",
    "0x46c9ac": "multiplayer_enum_providers is native (P-YIELD B3): it enumerates through the host dplay service; the inventory imports column still lists guest #2",
}

# Functions whose indirect (vtable) call reaches a yielding DPLAYX callback. Treated as yield roots.
# 0x46ca5e and 0x46cc70 left it in P-YIELD B4: they call rl_game::multiplayer::dplay_calls.
VTABLE_YIELDS = {}

NATIVE = {"ported", "verified"}


def load(path):
    rows = {}
    with open(path, newline="") as f:
        for r in csv.DictReader(f):
            rows[r["addr"].lower()] = r
    return rows


def direct_yield(row):
    hits = sorted(t for t in row["imports"].split() if t in YIELDING_IMPORTS)
    if row["addr"].lower() in VTABLE_YIELDS:
        hits.append("vtable:" + VTABLE_YIELDS[row["addr"].lower()])
    return hits


def path_to_yield(rows, start):
    """BFS over callees; returns the list of addresses ending at an import name, or None."""
    seen = {start}
    queue = deque([[start]])
    while queue:
        path = queue.popleft()
        row = rows.get(path[-1])
        if row is None:
            continue
        hits = direct_yield(row)
        if hits:
            return path, hits[0]
        for callee in row["callees"].split():
            callee = callee.lower()
            if callee not in seen and callee in rows:
                seen.add(callee)
                queue.append(path + [callee])
    return None


def main(argv):
    check = "--check" in argv
    args = [a for a in argv if not a.startswith("--")]
    path = args[0] if args else "inventory/functions.csv"
    rows = load(path)

    reaching = []
    indirect = 0
    for addr, row in sorted(rows.items()):
        if row["status"] not in NATIVE:
            continue
        if row["indirect"]:
            indirect += 1
        found = path_to_yield(rows, addr)
        if found:
            reaching.append((addr, found))

    unknown = []
    for addr, (chain, imp) in reaching:
        name = rows[addr]["name"]
        status = rows[addr]["status"]
        why = KNOWN_REACHES.get(addr)
        tag = "known" if why else "NEW"
        print(f"[{tag}] {addr} {name} ({status}): {' -> '.join(chain)} -> {imp}")
        if why:
            print(f"        {why}")
        else:
            unknown.append(addr)

    print()
    print(f"native functions checked: {sum(1 for r in rows.values() if r['status'] in NATIVE)}")
    print(f"reaching a yielding import: {len(reaching)} ({len(reaching) - len(unknown)} known, {len(unknown)} new)")
    print(f"with indirect call sites (not followed): {indirect}")

    if check and unknown:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
