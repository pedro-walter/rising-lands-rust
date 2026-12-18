#!/usr/bin/env python3
"""Checks on the unit tests (docs/UNIT_TESTS.md, "How to write the tests").

1. Every `#[test]` in crates/ must check something: its body (or a helper it calls, defined in the
   same file, followed two levels deep) contains an assertion (`assert*!`, `panic!`, `unreachable!`,
   `.unwrap_err()`, `.expect_err(`), or it is `#[should_panic]`. A test that only runs code for
   coverage fails this check. A test that truly checks only that the code does not panic says so
   with a `// no-assert: <reason>` comment in its body.
2. Raw writes to the game's own data (`wr8/wr16/wr32(0x48....`-`0x53....`, the exe's data range) on
   lines added since BASE (default `origin/master`) are reported as warnings: game state goes through
   the named accessors. Synthetic scratch memory elsewhere (0x40_0000 + ..., 0x60_0000 + ...) is fine.

Exit status 1 when check 1 fails. Usage: python3 -I tools/test_lint.py [--base REF]
"""
import argparse
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
ASSERT = re.compile(r'\b(?:debug_)?assert(?:_eq|_ne)?!|\bpanic!|\bunreachable!|\.unwrap_err\(\)|\.expect_err\(|no-assert:')
FN = re.compile(r'^\s*(?:pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?fn\s+(\w+)')
CALL = re.compile(r'\b(\w+)\s*(?:::<[^>]*>)?\(')
RAW = re.compile(r'\.wr(?:8|16|32)\(\s*(0x[0-9a-fA-F_]+)')
GAME_DATA = range(0x48_0000, 0x54_0000)


def functions(lines):
    """name -> (first line index, body text) for every fn in the file, by brace matching."""
    out = {}
    i = 0
    while i < len(lines):
        m = FN.match(lines[i])
        if not m:
            i += 1
            continue
        depth, started, j, body = 0, False, i, []
        while j < len(lines):
            code = re.sub(r'//.*', '', lines[j]) if 'no-assert:' not in lines[j] else lines[j]
            code = re.sub(r'"(?:\\.|[^"\\])*"', '""', code)
            body.append(code)
            depth += code.count('{') - code.count('}')
            if '{' in code:
                started = True
            if started and depth <= 0:
                break
            if not started and code.rstrip().endswith(';'):
                break
            j += 1
        out.setdefault(m.group(1), (i, '\n'.join(body)))
        i += 1
    return out


def checks(body, fns, depth=2, seen=None):
    if ASSERT.search(body):
        return True
    if depth == 0:
        return False
    seen = seen or set()
    for name in set(CALL.findall(body)):
        if name in fns and name not in seen:
            seen.add(name)
            if checks(fns[name][1], fns, depth - 1, seen):
                return True
    return False


def tests_without_assertions():
    bad = []
    for path in sorted((ROOT / 'crates').rglob('*.rs')):
        if 'target' in path.parts:
            continue
        lines = path.read_text(encoding='utf-8').split('\n')
        if '#[test]' not in '\n'.join(lines):
            continue
        fns = functions(lines)
        for i, line in enumerate(lines):
            if line.strip() != '#[test]':
                continue
            attrs = []
            for j in range(i + 1, min(i + 8, len(lines))):
                m = FN.match(lines[j])
                if m:
                    _, body = fns.get(m.group(1), (j, ''))
                    if not any('should_panic' in a for a in attrs) and not checks(body, fns):
                        bad.append(f'{path.relative_to(ROOT)}:{j + 1}: test `{m.group(1)}` asserts nothing')
                    break
                attrs.append(lines[j])
    return bad


def raw_writes_added(base):
    try:
        diff = subprocess.run(
            ['git', 'diff', '-U0', base, '--', 'crates'], cwd=ROOT, check=True, capture_output=True, text=True
        ).stdout
    except (subprocess.CalledProcessError, FileNotFoundError):
        return [f'(could not diff against {base}; raw-write check skipped)']
    out, path, line = [], None, 0
    for d in diff.split('\n'):
        if d.startswith('+++ '):
            path = d[6:] if d.startswith('+++ b/') else None
        elif d.startswith('@@'):
            line = int(re.search(r'\+(\d+)', d).group(1))
        elif d.startswith('+') and not d.startswith('+++'):
            m = RAW.search(d)
            if path and m and int(m.group(1).replace('_', ''), 16) in GAME_DATA:
                out.append(f'{path}:{line}: raw address write in new code: {d[1:].strip()}')
            line += 1
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--base', default='origin/master')
    args = ap.parse_args()
    bad = tests_without_assertions()
    for w in raw_writes_added(args.base):
        print(f'warning: {w}')
    for b in bad:
        print(f'error: {b}')
    if bad:
        print(f'{len(bad)} test(s) assert nothing (docs/UNIT_TESTS.md); add a check, or `// no-assert: <reason>`')
        return 1
    print('test lint: every test asserts')
    return 0


if __name__ == '__main__':
    sys.exit(main())
