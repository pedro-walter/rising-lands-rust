#!/usr/bin/env python3
"""Which scenarios reach which function (P6-18, docs/REACH.md).

    tools/reach.py build                     make or refresh the map: instrumented build, one replay per scenario
    tools/reach.py select SPEC...            the scenarios a short check needs; SPEC: 0xADDR, function name,
                                             module::name, source file or folder, or `changed`
    tools/reach.py unreached [--list]        ported functions that no scenario reaches

`rl-tool validate --reach SPEC,..` runs `select` and then the checks. The map is local/reach/map.json.gz of the main
checkout. Only rl-game is instrumented (every #[port] is there): a change anywhere else selects every scenario.
"""
import argparse
import concurrent.futures
import csv
import difflib
import gzip
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
GAME = "crates/rl-game/src/"
# Other inputs of the game binary. rl-tool and rl-installer are not part of it.
OTHER = ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo", "vendor", "crates")
NOT_GAME = ("crates/rl-tool/", "crates/rl-installer/", GAME)
CPUS = {0, 1, 2, 3, 4, 5, 8, 9, 10, 11, 12, 13}
FN = re.compile(r"\bfn\s+([A-Za-z_]\w*)")
PORT = re.compile(r"\s*#\[(?:rl_port_macros::)?port\(\s*(0x[0-9a-fA-F_]+)?")


def say(msg):
    print(f"reach: {msg}", file=sys.stderr, flush=True)


def main_checkout():
    out = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "--path-format=absolute", "--git-common-dir"],
                         capture_output=True, text=True)
    return pathlib.Path(out.stdout.strip()).parent if out.returncode == 0 else ROOT


def default_map():
    return main_checkout() / "local" / "reach" / "map.json.gz"


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def is_test_file(rel):
    return rel.endswith(("/tests.rs", "_tests.rs")) or "/tests/" in rel


def game_sources(root):
    return {p.relative_to(root).as_posix(): p.read_text() for p in sorted((root / GAME).rglob("*.rs"))
            if not is_test_file(p.relative_to(root).as_posix())}


def other_inputs(root):
    found = {}
    for top in OTHER:
        t = root / top
        for p in [t] if t.is_file() else sorted(t.rglob("*")):
            rel = p.relative_to(root).as_posix()
            if p.is_file() and not rel.startswith(NOT_GAME) and not is_test_file(rel) and "/target/" not in rel:
                found[rel] = sha(p)
    return found


def recordings(folder):
    return {p.stem: sha(p) for p in sorted(folder.glob("*.rec"))}


def significant(text):
    """(line number, text) of every line that can change the game: no blank, comment or inline test module."""
    out, lines, i = [], text.split("\n"), 0
    while i < len(lines):
        s = lines[i].strip()
        if s == "#[cfg(test)]":
            j = i + 1
            while j < len(lines) and lines[j].lstrip().startswith("#["):
                j += 1
            if j < len(lines) and re.match(r"(pub(\(\w+\))?\s+)?mod\s+\w+\s*\{\s*$", lines[j]):
                end = j + 1
                while end < len(lines) and lines[end] != "}":
                    end += 1
                i = end + 1
                continue
        if s and not s.startswith("//"):
            out.append((i + 1, lines[i].rstrip()))
        i += 1
    return out


def ports(sources):
    """{address: (file, function name)} of every #[port] outside test code."""
    found = {}
    for rel, text in sources.items():
        lines = [t for _, t in significant(text)]
        for i, line in enumerate(lines):
            m = PORT.match(line)
            if not m:
                continue
            addr = m.group(1) or (re.match(r"\s*(0x[0-9a-fA-F_]+)", lines[i + 1]) or [None, None])[1]
            for later in lines[i:i + 30]:
                f = FN.search(later)
                if f and addr:
                    found[int(addr.replace("_", ""), 16)] = (rel, f.group(1))
                    break
    return found


def module_path(rel):
    parts = rel[len(GAME):-3].split("/")
    if parts[-1] in ("mod", "lib"):
        parts.pop()
    return "::".join(parts)


def inventory():
    with open(ROOT / "inventory" / "functions.csv", newline="") as f:
        return list(csv.DictReader(f))


# ---- build -----------------------------------------------------------------------------------------------------------

def llvm_tool(name):
    root = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True, check=True).stdout.strip()
    found = sorted(pathlib.Path(root, "lib", "rustlib").glob(f"*/bin/{name}"))
    if not found:
        sys.exit(f"reach: no {name}: rustup component add llvm-tools-preview")
    return str(found[0])


def quiet():
    """The rules of this shared machine: low priority, the agents' cores."""
    os.nice(19 - os.nice(0))
    if hasattr(os, "sched_setaffinity"):
        os.sched_setaffinity(0, (os.sched_getaffinity(0) & CPUS) or os.sched_getaffinity(0))
    if shutil.which("ionice"):
        subprocess.run(["ionice", "-c", "3", "-p", str(os.getpid())], check=False)


def extents(export, sources):
    """{(file, first line): [last line, name, reached]} of the `fn` items of an llvm-cov export."""
    found = {}
    lines = {rel: text.split("\n") for rel, text in sources.items()}
    for f in export["data"][0]["functions"]:
        name = f["filenames"][0].replace("\\", "/")
        at = name.find("/" + GAME)
        rel = name[at + 1:] if at >= 0 else None
        if rel not in lines:
            continue
        own = [r for r in f["regions"] if r[5] == 0]
        if not own:
            continue
        first, last = min(r[0] for r in own), max(r[2] for r in own)
        m = FN.search(lines[rel][first - 1])
        if not m:  # a closure (inside its `fn`), or code a macro made: not trusted
            continue
        e = found.setdefault((rel, first), [last, m.group(1), False])
        e[0], e[2] = max(e[0], last), e[2] or f["count"] > 0
    return found


def cmd_build(a):
    start = time.monotonic()
    quiet()
    scen = (ROOT / a.scenarios).resolve()
    before = (game_sources(ROOT), other_inputs(ROOT), recordings(scen))
    sources, others, recs = before
    if not recs:
        sys.exit(f"reach: no *.rec in {scen}")
    env = dict(os.environ, RL_HEADLESS="1")
    for k in ("RL_INSTALL", "RL_DISC"):
        if k not in env:
            sys.exit(f"reach: set {k}")
    jobs = ["-j", str(min(6, os.cpu_count() or 1))]
    say("building rl-tool, and the game with coverage counters in rl-game (target/reach)")
    subprocess.run(["cargo", "build", "--release", "--locked", "-p", "rl-tool", *jobs], cwd=ROOT, check=True)
    wrapped = dict(env, RUSTC_WORKSPACE_WRAPPER=str(ROOT / "tools" / "reach_rustc.sh"),
                   CARGO_TARGET_DIR=str(ROOT / "target" / "reach"))
    subprocess.run(["cargo", "build", "--release", "--locked", "-p", "rising-lands", *jobs],
                   cwd=ROOT, env=wrapped, check=True)
    tool = ROOT / os.environ.get("CARGO_TARGET_DIR", "target") / "release" / "rl-tool"
    game = ROOT / "target" / "reach" / "release" / "rising-lands"
    profdata, cov = llvm_tool("llvm-profdata"), llvm_tool("llvm-cov")

    with tempfile.TemporaryDirectory(prefix="rl-reach-") as tmp:
        tmp = pathlib.Path(tmp)

        def run(name):
            d = tmp / name
            d.mkdir()
            e = dict(env, RL_GAME_BIN=str(game), LLVM_PROFILE_FILE=str(d / "%p.profraw"))
            r = subprocess.run([str(tool), "replay", "--scenarios", str(scen), "--work", str(d / "work"), name],
                               cwd=ROOT, env=e, capture_output=True, text=True)
            if r.returncode != 0:
                raise RuntimeError(f"{name}: the replay did not match, no map written\n{r.stdout}{r.stderr}")
            raw = [str(p) for p in d.glob("*.profraw")]
            subprocess.run([profdata, "merge", "-sparse", *raw, "-o", str(d / "p")], check=True)
            out = subprocess.run([cov, "export", "--format=text", f"--instr-profile={d / 'p'}", str(game)],
                                 capture_output=True, check=True).stdout
            shutil.rmtree(d)
            say(f"{name} done")
            return extents(json.loads(out), sources)

        names = sorted(recs, key=lambda n: -(scen / f"{n}.hashes").stat().st_size
                       if (scen / f"{n}.hashes").exists() else 0)
        with concurrent.futures.ThreadPoolExecutor(max_workers=a.jobs) as pool:
            try:
                results = dict(zip(names, pool.map(run, names)))
            except RuntimeError as e:
                pool.shutdown(cancel_futures=True)
                sys.exit(f"reach: {e}")

    if (game_sources(ROOT), other_inputs(ROOT), recordings(scen)) != before:
        sys.exit("reach: sources or recordings changed during the build, no map written: run it again")
    order = sorted(recs)
    funcs = {}
    for i, n in enumerate(order):
        for (rel, first), (last, name, reached) in results[n].items():
            e = funcs.setdefault((rel, first), [last, name, 0])
            e[0] = max(e[0], last)
            e[2] |= int(reached) << i
    head = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "--short", "HEAD"], capture_output=True, text=True)
    data = {"version": 1, "commit": head.stdout.strip(), "made": time.strftime("%Y-%m-%d %H:%M"),
            "scenarios": [[n, recs[n]] for n in order], "sources": sources, "others": others,
            "funcs": [[rel, first, last, name, f"{mask:x}"] for (rel, first), (last, name, mask) in sorted(funcs.items())]}
    out = pathlib.Path(a.map)
    out.parent.mkdir(parents=True, exist_ok=True)
    part = out.with_suffix(f".{os.getpid()}.part")
    part.write_bytes(gzip.compress(json.dumps(data).encode(), mtime=0))
    part.replace(out)
    say(f"{out}: {len(funcs)} functions, {len(order)} scenarios, {out.stat().st_size // 1024} KB, "
        f"{time.monotonic() - start:.0f} s")


# ---- select ----------------------------------------------------------------------------------------------------------

class Map:
    def __init__(self, path):
        d = json.loads(gzip.decompress(pathlib.Path(path).read_bytes()))
        if d.get("version") != 1:
            raise ValueError("another version of the map")
        self.__dict__.update(d)
        self.names = [n for n, _ in d["scenarios"]]
        # {(file, name): [(first, last, mask)]}
        self.by_name, self.by_file = {}, {}
        for rel, first, last, name, mask in d["funcs"]:
            self.by_name.setdefault((rel, name), []).append((first, last, int(mask, 16)))
            self.by_file.setdefault(rel, []).append((first, last, name))

    def mask(self, key):
        m = 0
        for _, _, x in self.by_name[key]:
            m |= x
        return m


def changes(m, sources, others):
    """(changed functions, reasons the map cannot bound the change, changed files)."""
    funcs, unknown, files = set(), [], []
    for rel in sorted(set(others) | set(m.others)):
        if others.get(rel) != m.others.get(rel):
            files.append(rel)
            unknown.append(f"{rel} changed (only rl-game is mapped)")
    for rel in sorted(set(sources) | set(m.sources)):
        old, new = m.sources.get(rel), sources.get(rel)
        if old == new:
            continue
        if old is None or new is None:
            files.append(rel)
            unknown.append(f"{rel} is {'new' if old is None else 'gone'}")
            continue
        a, b = significant(old), significant(new)
        ops = difflib.SequenceMatcher(None, [t for _, t in a], [t for _, t in b], autojunk=False).get_opcodes()
        ops = [o for o in ops if o[0] != "equal"]
        if ops:
            files.append(rel)
        lines = old.split("\n")
        inside = m.by_file.get(rel, [])
        for _, i1, i2, _, _ in ops:
            # An insertion lies between two old lines; both must be in the function.
            lo, hi = (a[i1][0], a[i2 - 1][0]) if i2 > i1 else (
                a[i1 - 1][0] if i1 else 0, a[i1][0] if i1 < len(a) else len(lines) + 1)
            own = [(f, n) for f, l, n in inside if f <= lo and hi <= l]
            if not own:
                unknown.append(f"{rel}:{max(lo, 1)}: changed outside any mapped function")
            elif any(re.search(r"\bconst\s+(unsafe\s+)?fn\b", lines[f - 1]) for f, _ in own):
                unknown.append(f"{rel}:{lo}: a const fn changed (it may run at compile time)")
            else:
                funcs.update((rel, n) for _, n in own)
    return funcs, unknown, files


def resolve(spec, m, port_map, rows):
    """The map's functions a SPEC names, or a reason it names none."""
    keys = list(m.by_name)
    path = spec.rstrip("/")
    if "/" in path or path.endswith(".rs"):
        path = path.removeprefix("./")
        hit = [k for k in keys if k[0] == path or k[0].endswith("/" + path) or ("/" + path + "/") in ("/" + k[0])]
        return (hit, None) if hit else ([], f"{spec}: no mapped function in such a file")
    if re.fullmatch(r"0x[0-9a-fA-F]+", spec):
        addr = int(spec, 16)
        row = next((r for r in rows if int(r["addr"], 16) == addr), None)
        if addr in port_map:
            rel, name = port_map[addr]
            hit = [(rel, name)] if (rel, name) in m.by_name else []
        elif row and row["rust"]:
            hit = [k for k in keys if f"{module_path(k[0])}::{k[1]}" == row["rust"]]
        else:
            hit = []
        return (hit, None) if hit else ([], f"{spec}: unknown function (no port or mapped Rust code at this address)")
    for r in rows:
        if r["name"] == spec:
            return resolve(r["addr"], m, port_map, rows)
    hit = [k for k in keys if ("::" + f"{module_path(k[0])}::{k[1]}").endswith("::" + spec)]
    return (hit, None) if hit else ([], f"{spec}: unknown function")


def select(m, specs, sources, others, recs, rows):
    """(scenarios or None for everything, port addresses, messages)."""
    msgs, why_all = [], []
    changed, unknown, files = changes(m, sources, others)
    stale_scen = [n for n, h in sorted(recs.items()) if dict(m.scenarios).get(n) != h]
    head = f"map of {m.made}, commit {m.commit}"
    if files or stale_scen:
        msgs.append(f"{head}: STALE, {len(files)} game file(s) and {len(stale_scen)} scenario(s) differ "
                    "(refresh: tools/reach.py build)")
        if changed:
            msgs.append("changed functions, added to the selection: "
                        + ", ".join(sorted(f"{module_path(r)}::{n}" for r, n in changed)))
    else:
        msgs.append(f"{head}: up to date")
    why_all += unknown
    port_map = ports(sources)
    selected = set(changed)
    for s in specs:
        if s == "changed":
            continue
        hit, err = resolve(s, m, port_map, rows)
        selected.update(hit)
        if err:
            why_all.append(err)
    for k in sorted(selected):
        if not m.mask(k):
            why_all.append(f"{module_path(k[0])}::{k[1]}: no scenario reaches it, the replays cannot check it")
    if not selected and not why_all:
        why_all.append("nothing named and nothing changed")
    by_key = {v: a for a, v in port_map.items()}
    addrs = sorted(by_key[k] for k in selected if k in by_key)
    if why_all:
        for w in why_all[:8]:
            msgs.append(w)
        if len(why_all) > 8:
            msgs.append(f"... and {len(why_all) - 8} more reasons")
        msgs.append("running EVERYTHING")
        return None, addrs, msgs
    mask = 0
    for k in selected:
        mask |= m.mask(k)
    run = sorted({n for i, n in enumerate(m.names) if mask >> i & 1 and n in recs} | set(stale_scen))
    if stale_scen:
        msgs.append(f"not in the map or re-recorded, so always run: {', '.join(stale_scen)}")
    msgs.append(f"{len(run)} of {len(recs)} scenarios reach {len(selected)} function(s)")
    return run, addrs, msgs


def cmd_select(a):
    scen = (ROOT / a.scenarios).resolve()
    specs = [s for x in a.spec for s in x.split(",") if s]
    try:
        m = Map(a.map)
    except (OSError, ValueError, KeyError) as e:
        say(f"no usable map ({e}): make it with tools/reach.py build")
        say("running EVERYTHING")
        print("all")
        return
    run, addrs, msgs = select(m, specs, game_sources(ROOT), other_inputs(ROOT), recordings(scen), inventory())
    for msg in msgs:
        say(msg)
    for x in addrs:
        print(f"port {x:#x}")
    if run is None:
        print("all")
    else:
        for n in run:
            print(f"scenario {n}")


def unreached(m):
    """[(address, inventory name, module::fn or None)] of ported functions no scenario reaches."""
    port_map = ports(m.sources)
    out = []
    for r in inventory():
        addr = int(r["addr"], 16)
        if addr in port_map and (port_map[addr] not in m.by_name or not m.mask(port_map[addr])):
            rel, name = port_map[addr]
            out.append((addr, r["name"], f"{module_path(rel)}::{name}"))
    return out, len(port_map)


def cmd_unreached(a):
    out, total = unreached(Map(a.map))
    if a.list:
        for addr, name, rust in out:
            print(f"{addr:#x} {name} {rust}")
    print(f"{len(out)} of {total} ported functions are reached by no scenario")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--map", default=str(default_map()))
    ap.add_argument("--scenarios", default="scenarios")
    sub = ap.add_subparsers(dest="cmd", required=True)
    b = sub.add_parser("build")
    b.add_argument("-j", dest="jobs", type=int, default=4, help="game runs at once")
    s = sub.add_parser("select")
    s.add_argument("spec", nargs="+")
    u = sub.add_parser("unreached")
    u.add_argument("--list", action="store_true")
    a = ap.parse_args()
    {"build": cmd_build, "select": cmd_select, "unreached": cmd_unreached}[a.cmd](a)


if __name__ == "__main__":
    main()
