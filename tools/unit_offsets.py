#!/usr/bin/env python3
"""Finds raw offsets into the unit records, their member lists and the unit type stats (P6-20).

The records are read and written through the fields named in `crates/rl-game/src/layout/units.rs`, so
that the table can move out of the original's memory (P6-33): the compiler does not notice an offset
added to a plain address. This check does. In every function it follows the plain addresses of unit
records (`UNITS_PTR.get(..)`, `unit(..).addr`, `UnitStats::BASE`, a function that returns one, a
parameter that is given one somewhere) and reports each offset added to one.

It works on names, not on types, so it can miss an address that takes another way (through a stack
slot, say). What it reports and must stay is in ALLOWED, with the reason.

    tools/unit_offsets.py            # exit 1 when there is an offset that is not allowed
    tools/unit_offsets.py --count    # a count per file, tests apart, nothing allowed
    tools/unit_offsets.py --src DIR  # another tree's crates/rl-game/src
"""
import argparse
import collections
import pathlib
import re
import sys

SRC = pathlib.Path(__file__).resolve().parent.parent / "crates/rl-game/src"

# (file, function): (how many, why)
ALLOWED = {
    ("ai/unit_events.rs", "rule_value"): (1, "the offset is data of the game: a reaction rule names the field it reads"),
    ("ai/saveload_tests.rs", "scribble"): (2, "fills any block of memory, whatever it holds"),
}

HANDLE = r"(?:Unit|MemberList|UnitStats)"
CALL = re.compile(r"(?<![\w.])((?:\w+::)*\w+)\(")
FN = re.compile(r"^([ ]*)(?:pub(?:\([^)]*\))? )?(?:const )?fn (\w+)(?:<[^>]*>)?\(", re.M)


def blank(text):
    """The text without comments, strings and character literals, of the same length and lines."""
    rx = re.compile(r'//[^\n]*|/\*.*?\*/|b?r#".*?"#|b?"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])\'', re.S)
    return rx.sub(lambda m: re.sub(r"[^\n]", " ", m[0]), text)


def closing(s, i):
    """The index of the bracket that closes the one at `i`."""
    depth = 0
    for j in range(i, len(s)):
        depth += s[j] in "([{"
        depth -= s[j] in ")]}"
        if depth == 0:
            return j
    return len(s) - 1


def split(s):
    """The parts of `s` between its top-level commas."""
    out, depth, at = [], 0, 0
    for i, c in enumerate(s):
        depth += c in "([{"
        depth -= c in ")]}"
        if c == "," and depth == 0:
            out.append(s[at:i].strip())
            at = i + 1
    return [p for p in out + [s[at:].strip()] if p]


class Fields:
    """The struct fields of a file: records' handles, plain dwords, and those that hold a record's address."""

    def __init__(self, handles, plain, raw):
        self.handles, self.plain, self.raw = handles, plain, raw


class Fn:
    def __init__(self, path, name, params, ret, body, line, test):
        self.path, self.name, self.ret, self.body, self.line, self.test = path, name, ret, body, line, test
        self.params = [p.split(":", 1) for p in split(params) if ":" in p]
        self.params = [(a.replace("mut ", "").strip(), b.strip()) for a, b in self.params]
        # The ports of `groups.rs` work on a member list, also the ones that only get a building's today.
        self.raw_params = {"list"} if path == "groups.rs" else set()


def functions(path, text):
    code = blank(text)
    tests = code.find("#[cfg(test)]\nmod tests {")
    in_test_file = re.search(r"(^|/)(tests|test_\w+|\w+_tests)\.rs$", path) is not None
    for m in FN.finditer(code):
        p = m.end() - 1
        q = closing(code, p)
        brace = re.compile(r"[{;]").search(code, q)
        if not brace or brace[0] == ";":
            continue
        end = closing(code, brace.start())
        ret = code[q + 1 : brace.start()].replace("->", "").strip()
        test = in_test_file or (tests >= 0 and m.start() > tests)
        yield Fn(path, m[2], code[p + 1 : q], ret, code[brace.start() : end + 1], brace.start(), test), code


def analyse(src):
    fns, codes = [], {}
    for p in sorted(src.rglob("*.rs")):
        rel = p.relative_to(src).as_posix()
        if rel.startswith("layout/"):
            continue
        for f, code in functions(rel, p.read_text()):
            fns.append(f)
            codes[rel] = code
    by_name = collections.defaultdict(list)
    for f in fns:
        by_name[f.name].append(f)

    def callees(f, path):
        """The functions a call by `path` from `f` may mean: its own file's, else that module's."""
        parts = path.split("::")
        # The C library gets blocks (a whole record to load or save), not fields.
        found = [g for g in by_name.get(parts[-1], []) if not g.path.startswith("crt/")]
        if len(parts) == 1:
            own = [g for g in found if g.path == f.path]
            if own or len(found) == 1:
                return own or found
            use = re.search(rf"(\w+)::(?:{parts[0]}\b|\{{[^}}]*\b{parts[0]}\b)", uses[f.path])
            if use is None:
                # `use super::*` in a file of tests.
                parent = re.sub(r"(/tests|_tests)\.rs$", ".rs", f.path)
                return [g for g in found if g.path == parent]
            parts = [use[1], parts[0]]
        mod = parts[-2]
        near = [g for g in found if re.search(rf"(^|/){mod}(\.rs$|/)", g.path)]
        return near if near else (found if len(found) == 1 else [])

    uses = {p: " ".join(re.findall(r"\buse [^;]*;", c)) for p, c in codes.items()}
    fields = {}
    for p, c in codes.items():
        structs = re.findall(r"\bstruct \w+(?:<[^>]*>)? \{([^}]*)\}", c)
        typed = [re.sub(r"^pub(\([^)]*\))? ", "", a.strip()).split(": ") for b in structs for a in b.split(",") if ": " in a]
        fields[p] = Fields({a for a, t in typed if re.fullmatch(HANDLE, t)}, {a for a, t in typed if t == "u32"}, set())
    returns_raw, hits = set(), {}
    while True:
        before = (len(returns_raw), sum(len(f.raw_params) for f in fns), sum(map(len, hits.values())), sum(len(x.raw) for x in fields.values()))
        for f in fns:
            hits[id(f)] = scan(f, callees, returns_raw, fields[f.path])
        if before == (len(returns_raw), sum(len(f.raw_params) for f in fns), sum(map(len, hits.values())), sum(len(x.raw) for x in fields.values())):
            break
    out = []
    for f in fns:
        for at in sorted(hits[id(f)]):
            code = codes[f.path]
            line = code.count("\n", 0, f.line + at) + 1
            out.append((f.path, line, f.name, f.test))
    return out


def scan(f, callees, returns_raw, fields):
    s = f.body
    handles = {n for n, t in f.params if re.fullmatch(HANDLE, t)}
    raw = set(f.raw_params)
    closures = set()

    def kind(e):
        """`h` for an expression that is a record's handle, `r` for one that is its plain address."""
        e = e.strip().rstrip(";").strip()
        if e in handles:
            return "h"
        if e in raw:
            return "r"
        m = re.match(r"(?:self|\w)\.(\w+)(?=$|\.(?:addr|load|offset|wrapping_add)\b| \+)", e)
        if m and m[1] in fields.handles | fields.raw:
            return tail("h" if m[1] in fields.handles else "r", e[m.end() :])
        m = re.match(r"(?:\w+::)*UNITS_PTR\.get\(", e)
        if m:
            return tail("r", e[closing(e, m.end() - 1) + 1 :])
        m = re.match(r"(?:\w+::)*UnitStats::BASE\b", e)
        if m:
            return tail("r", e[m.end() :])
        m = re.match(rf"(?:\w+::)*{HANDLE}::(?:from_addr|at)\(", e)
        if m:
            return tail("h", e[closing(e, m.end() - 1) + 1 :])
        m = CALL.match(e)
        if m:
            rest = e[closing(e, m.end() - 1) + 1 :]
            if m[1] in closures:
                return tail("r", rest)
            if m[1].split("::")[-1] == "unit" and "ctx" in e[m.end() : m.end() + 8]:
                return tail("h", rest)
            for g in callees(f, m[1]):
                if re.fullmatch(HANDLE, g.ret):
                    return tail("h", rest)
                if id(g) in returns_raw:
                    return tail("r", rest)
            return None
        m = re.match(r"[\w]+(?:\.\w+)*?(?=\.(?:addr|load|wrapping_add)\b| \+)", e)
        if m and m[0] in handles | raw:
            return tail("h" if m[0] in handles else "r", e[m.end() :])
        return None

    def tail(k, rest):
        """What `rest` makes of a handle or an address: the same record, or something else."""
        while rest:
            if k == "h" and (m := re.match(r"\.offset\(", rest)):
                rest = rest[closing(rest, m.end() - 1) + 1 :]
            elif k == "h" and rest.startswith(".load()"):
                rest = rest[7:]
            elif k == "h" and re.fullmatch(r"\.addr", rest) or k == "h" and re.match(r"\.addr(?=\.wrap| \+)", rest):
                k, rest = "r", rest[5:]
            elif k == "r" and (m := re.match(r"\.wrapping_add\(", rest)):
                rest = rest[closing(rest, m.end() - 1) + 1 :]
            elif k == "r" and re.match(r" \+ ", rest):
                return "r"
            else:
                return None
        return k

    # The names this function gives to records and addresses, in the order of the text.
    for _ in range(2):
        for m in re.finditer(r"\blet (?:mut )?(\w+)(?:: ([\w:]+))? = ", s):
            e = s[m.end() : end_of(s, m.end())]
            c = re.match(r"(?:move )?\|[^|]*\|(?: -> \w+)? ?(.*)", e, re.S)
            if c:
                k = kind(c[1])
                if k == "r":
                    closures.add(m[1])
                continue
            k = "h" if m[2] and re.fullmatch(HANDLE, m[2]) else kind(e)
            (handles if k == "h" else raw if k == "r" else set()).add(m[1])
    # A name that is a handle in one place and something else in another is judged by its use.
    raw -= handles
    if f.ret == "u32" and f.name not in ("get",):
        last = s[1:-1].strip().split(";")[-1].strip()
        if kind(last) == "r":
            returns_raw.add(id(f))

    # The fields of a struct it makes.
    for m in re.finditer(r"\b(\w+)(?:: ([^,{}|]+))?(?=[,}]| \})", s):
        if m[1] in fields.plain and kind(m[2] or m[1]) == "r":
            fields.raw.add(m[1])

    # The arguments it gives to others.
    for m in CALL.finditer(s):
        for g in callees(f, m[1]):
            for a, (n, t) in zip(split(s[m.end() : closing(s, m.end() - 1)]), g.params):
                if t == "u32" and kind(a) == "r":
                    g.raw_params.add(n)

    # An offset added to an address: each access counts once, at the start of its address.
    hits = set()
    names = "|".join(sorted(map(re.escape, raw | closures), key=len, reverse=True))
    starts = [r"(?:\w+::)*UNITS_PTR\.get\(", r"(?:\w+::)*UnitStats::BASE\b", r"\w+(?:\.load\(\))?\.addr\b"]
    starts += [rf"(?:\w+::)*(?:unit|{HANDLE}::(?:from_addr|at))\("]
    if fields.handles:
        starts.append(rf"(?:self|\w)\.(?:{'|'.join(fields.handles)})(?:\.load\(\))?\.addr\b")
    if fields.raw:
        starts.append(rf"(?:self|\w)\.(?:{'|'.join(fields.raw)})\b(?!\()")
    calls = {m[1] for m in CALL.finditer(s) if any(id(g) in returns_raw or re.fullmatch(HANDLE, g.ret) for g in callees(f, m[1]))}
    starts += [re.escape(c) + r"\(" for c in calls]
    if names:
        starts.append(rf"(?:{names})\b(?!\()" + (r"|(?:" + "|".join(closures) + r")\(" if closures else ""))
    for m in re.finditer(r"(?<![\w.:])(?:" + "|".join(starts) + ")", s):
        i = m.end()
        if m[0].endswith("("):
            i = closing(s, i - 1) + 1
        head = s[m.start() : i]
        while n := re.match(r"\.offset\(|\.load\(", s[i:]):
            i = closing(s, i + n.end() - 1) + 1
        if s.startswith(".addr", i) and not re.match(r"\w", s[i + 5 : i + 6]):
            i += 5
        if kind(s[m.start() : i]) != "r":
            continue
        # A record's own place in the table is no offset into it.
        first = True
        while n := re.match(r"\s*\.wrapping_add\(| \+ ", s[i:]):
            if n[0].endswith("("):
                j = closing(s, i + n.end() - 1)
                term, i = s[i + n.end() : j], j + 1
            else:
                j = i + n.end()
                t = re.compile(r"(?:[\w.:]+(?:\([^()]*\))?|\([^()]*\))(?: as \w+)?(?: \* (?:[\w:]+|\([^()]*\)))*").match(s, j)
                term, i = (t[0], t.end()) if t else (s[j : j + 20], j + 1)
            place = re.search(r"STRIDE|0x114|0x32\b|\* 69|^off$|^rec$", term) is not None
            if not (first and place and not re.search(r"STRIDE \+|\+ (0x)?[0-9a-f]+$", term)) or "count" in head:
                hits.add(m.start())
            elif "UNITS_PTR" in head or "BASE" in head:
                hits.add(m.start())
            first = False
    # The other way round: an address added to an offset.
    if raw:
        for m in re.finditer(rf"(?:\.wrapping_add\(| \+ )(?:{'|'.join(sorted(map(re.escape, raw), key=len, reverse=True))})\b(?![(.])", s):
            hits.add(m.start())
    return hits


def end_of(s, i):
    """The end of the statement that starts at `i`."""
    depth = 0
    for j in range(i, len(s)):
        depth += s[j] in "([{"
        depth -= s[j] in ")]}"
        if depth < 0 or (depth == 0 and s[j] == ";"):
            return j
    return len(s)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--count", action="store_true")
    ap.add_argument("--src", type=pathlib.Path, default=SRC)
    args = ap.parse_args()
    found = analyse(args.src)
    if args.count:
        per = collections.Counter((p, t) for p, _, _, t in found)
        for (p, t), n in sorted(per.items()):
            print(f"{n:5}  {p}{'  (tests)' if t else ''}")
        tests = sum(1 for f in found if f[3])
        print(f"{len(found):5}  in all: {len(found) - tests} in the code, {tests} in tests")
        return 0
    per = collections.defaultdict(list)
    for path, line, name, _ in found:
        per[path, name].append(line)
    bad = 0
    for key, lines in sorted(per.items()):
        if len(lines) > ALLOWED.get(key, (0, ""))[0]:
            bad += 1
            print(f"{key[0]}:{','.join(map(str, lines))}: {key[1]}: raw offset into a unit record; use a field of layout/units.rs")
    for key, (n, _) in sorted(ALLOWED.items()):
        if len(per.get(key, [])) < n:
            bad += 1
            print(f"{key[0]}: {key[1]}: ALLOWED says {n}, {len(per.get(key, []))} found; lower it in {pathlib.Path(__file__).name}")
    if not bad:
        print(f"no raw offset into a unit record outside layout/ ({sum(n for n, _ in ALLOWED.values())} allowed)")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
