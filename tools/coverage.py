"""Per-file line coverage table from cargo llvm-cov JSON. Used by tools/coverage.sh."""
import json
import re
import sys

import os
json_path, *paths = sys.argv[1:]
lcov_path = os.path.join(os.path.dirname(json_path), "lcov.info")
data = json.load(open(json_path))["data"][0]
rows = []
for f in data["files"]:
    name = f["filename"]
    name = name.split("/crates/", 1)[-1]
    s = f["summary"]["lines"]
    rows.append((name, s["count"], s["count"] - s["covered"]))

def match(name):
    # A file, or a directory and everything under it (`rl-game/src/ai` must not match `ai_tests.rs`).
    return not paths or any(name == p.rstrip("/") or name.startswith(p.rstrip("/") + "/") for p in paths)

sel = sorted((r for r in rows if match(r[0])), key=lambda r: (-r[2], r[0]))
pct = lambda n, u: 100.0 * (n - u) / n if n else 100.0
print(f"{'file':<60} {'lines':>7} {'uncov':>7} {'%':>6}")
for name, n, u in sel:
    print(f"{name:<60} {n:>7} {u:>7} {pct(n, u):>6.1f}")
tn, tu = sum(r[1] for r in sel), sum(r[2] for r in sel)
print(f"{'filtered total (' + str(len(sel)) + ' files)':<60} {tn:>7} {tu:>7} {pct(tn, tu):>6.1f}")
t = data["totals"]["lines"]
wn, wu = t["count"], t["count"] - t["covered"]
print(f"{'workspace total':<60} {wn:>7} {wu:>7} {pct(wn, wu):>6.1f}")
# Without inline test code: lcov line data, dropping lines at or after the `#[cfg(test)]` that opens
# a trailing `mod x {` block (the convention: the test module ends the file).
def inline_test_start(path):
    try:
        lines = open(path).read().split("\n")
    except OSError:
        return None
    for i in range(len(lines) - 1):
        if lines[i] == "#[cfg(test)]" and re.match(r"mod \w+ \{", lines[i + 1]):
            return i + 1
    return None

if os.path.exists(lcov_path):
    n = u = tn = tu = 0
    start = None
    for ln in open(lcov_path):
        ln = ln.strip()
        if ln.startswith("SF:"):
            start = inline_test_start(ln[3:])
        elif ln.startswith("DA:"):
            line, hits = ln[3:].split(",")[:2]
            tn += 1
            tu += hits == "0"
            if start is None or int(line) < start:
                n += 1
                u += hits == "0"
    print(f"{'workspace, inline test modules dropped':<60} {n:>7} {u:>7} {pct(n, u):>6.1f}   (lcov: {tn} lines with them)")
