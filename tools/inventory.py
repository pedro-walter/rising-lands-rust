#!/usr/bin/env python3
"""Build inventory/functions.csv from the exact Ghidra export.

    python3 -I tools/inventory.py local/decomp.json local/abi.json local/decomp.c docs/re \
        --keep=inventory/functions.csv > local/functions.csv.new

`decomp.json` comes from tools/ghidra/ExportInventory.java (bounds, call graph, indirect call sites
with resolved targets, data references, strings) and `abi.json` from tools/abi.py (register ABI,
coverage audit). `decomp.c` is only used for the decompiled line count and the decompile failures.

Columns kept from an existing CSV (pass it with --keep): status, batch, name, rust, notes. Everything
else is regenerated, so the file is a faithful copy of the export. See inventory/README.md for the
column meanings.
"""
import collections
import csv
import glob
import os
import re
import sys

CRT_START = 0x48d3c8   # Watcom start-up `entry`; everything from here on is the C runtime
TEXT_END = 0x493c00

# docs/re notes that name a function are the only evidence we have for a subsystem; tag those and
# leave everything else empty (a P3 agent refines it when it ports the function).
SUBSYSTEM_DOCS = {
    'AI.md': 'ai',
    'THIEF.md': 'economy',
    'OBJECTIVES.md': 'objectives',
}

COLUMNS = ['addr', 'region', 'size', 'ranges', 'lines', 'level', 'n_callers', 'callees', 'indirect',
           'fp', 'imports', 'abi', 'globals_r', 'globals_w', 'subsystem',
           'status', 'batch', 'name', 'rust', 'notes']


def parse_decomp_c(path):
    """Per-address decompiled line count and whether the decompiler failed."""
    out = {}
    if not path or not os.path.exists(path):
        return out
    src = open(path, encoding='latin-1').read()
    parts = re.split(r'^// ==== (\S+) @ ([0-9a-fA-F]+) ====$', src, flags=re.M)
    for i in range(1, len(parts), 3):
        name, addr, body = parts[i], int(parts[i + 1], 16), parts[i + 2]
        out[f'0x{addr:x}'] = dict(lines=body.count('\n'), failed='decompile failed' in body,
                                  name=name)
    return out


def doc_subsystems(docs):
    """Function addresses mentioned in each docs/re note, mapped to that note's subsystem."""
    found = {}
    if not docs:
        return found
    for path in sorted(glob.glob(os.path.join(docs, '**', '*.md'), recursive=True)):
        sub = SUBSYSTEM_DOCS.get(os.path.basename(path))
        if not sub:
            continue
        text = open(path, encoding='utf-8').read()
        for m in re.finditer(r'(?:FUN_|0x00?)([0-9a-f]{6,8})\b', text):
            v = int(m.group(1), 16)
            if 0x400000 <= v < TEXT_END:
                found.setdefault(f'0x{v:x}', sub)
    return found


def load_abi(path):
    if not path or not os.path.exists(path):
        return {}
    import json
    return json.load(open(path)).get('functions', {})


def fmt_globals(refs):
    return ' '.join(f'{r["addr"]}:{r["size"]}' for r in refs or [])


def fmt_indirect(ind, jumps, tables):
    parts = []
    for i in ind or []:
        site = i['site']
        targets = i.get('targets') or []
        if targets:
            parts.append(f'{site}=' + ','.join(targets))
        else:
            parts.append(f'{site}=?')
    for j in jumps or []:
        targets = j.get('targets') or []
        parts.append(f'{j["site"]}>' + (','.join(targets) if targets else '?'))
    for start, targets in tables:
        parts.append(f'{start}=' + ','.join(targets))
    return ';'.join(parts)


def main():
    args = [a for a in sys.argv[1:] if not a.startswith('--')]
    if len(args) < 2:
        sys.exit(__doc__.strip().splitlines()[2].strip())
    decomp_path, abi_path = args[0], args[1]
    decomp_c = args[2] if len(args) > 2 else None
    docs = args[3] if len(args) > 3 else None
    keep = {}
    for a in sys.argv[1:]:
        if a.startswith('--keep='):
            for row in csv.DictReader(open(a[7:])):
                keep[row['addr']] = row

    import json
    decomp = json.load(open(decomp_path))
    abi = load_abi(abi_path)
    c_blocks = parse_decomp_c(decomp_c)
    doc_sub = doc_subsystems(docs)

    funcs = [f for f in decomp['functions'] if 'ranges' in f]
    by_addr = {f['addr']: f for f in funcs}

    # Constant function-pointer tables: the function that reads the table dispatches to every target
    # in it, so those targets are callees of the dispatcher even though the call is indirect.
    readers = collections.defaultdict(list)
    for f in funcs:
        for g in f.get('globals_r', []):
            readers[int(g['addr'], 16)].append(f['addr'])
    table_edges = collections.defaultdict(set)
    table_note = collections.defaultdict(list)
    for t in decomp.get('pointer_tables', []):
        start = int(t['start'], 16)
        dispatchers = set()
        for a in range(start, start + 4 * t['count'], 4):
            dispatchers.update(readers.get(a, ()))
        for addr in dispatchers:
            table_edges[addr].update(t['targets'])
            table_note[addr].append((t['start'], t['targets']))

    callees = {}
    for f in funcs:
        c = set(f.get('callees') or [])
        for i in f.get('indirect') or []:
            c.update(i.get('targets') or [])
        c.update(table_edges.get(f['addr'], ()))
        c.discard(f['addr'])
        callees[f['addr']] = c

    callers = collections.defaultdict(set)
    for a, cs in callees.items():
        for c in cs:
            callers[c].add(a)

    # Call-graph height: 0 for a function that calls no game function.
    memo = {}

    def level(a, stack=frozenset()):
        if a in memo:
            return memo[a]
        if a in stack or a not in by_addr:
            return 0
        cs = [c for c in callees.get(a, ()) if c in by_addr]
        d = 0 if not cs else 1 + max(level(c, stack | {a}) for c in cs)
        memo[a] = d
        return d

    sys.setrecursionlimit(20000)
    w = csv.writer(sys.stdout, lineterminator='\n')
    w.writerow(COLUMNS)
    for f in sorted(funcs, key=lambda f: int(f['addr'], 16)):
        addr = f['addr']
        a = int(addr, 16)
        ranges = f['ranges']
        size = sum(int(e, 16) - int(s, 16) for s, e in ranges)
        region = 'thunk' if f.get('thunk') else 'crt' if a >= CRT_START else 'game'
        c = c_blocks.get(addr, {})
        k = keep.get(addr, {})
        info = abi.get(addr, {})
        note = k.get('notes') or ''
        if c.get('failed') and not note.startswith('DECOMPILE FAILED'):
            note = ('DECOMPILE FAILED; ' + note).strip('; ')
        kept_status = k.get('status') or ''
        status = ('n/a' if region == 'thunk' and kept_status in ('', 'todo')
                  else kept_status or ('n/a' if region == 'thunk' else 'todo'))
        name = k.get('name') or ('' if f['name'].startswith('FUN_') else f['name'])
        w.writerow([
            addr, region, size,
            ' '.join(f'{s}-{e}' for s, e in ranges),
            c.get('lines', 0), level(addr), len(callers[addr]),
            ' '.join(sorted(callees[addr])),
            fmt_indirect(f.get('indirect'), f.get('jumps'), table_note.get(addr, [])),
            int(bool(f.get('fp') or 'st0' in info.get('outputs', []))),
            ' '.join(f.get('imports') or []),
            info.get('abi', ''),
            fmt_globals(f.get('globals_r')),
            fmt_globals(f.get('globals_w')),
            doc_sub.get(addr, 'crt' if region == 'crt' else ''),
            status, k.get('batch', ''), name, k.get('rust', ''), note,
        ])


if __name__ == '__main__':
    main()
