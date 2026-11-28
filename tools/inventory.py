#!/usr/bin/env python3
"""Seed / refresh inventory/functions.csv from a Ghidra C export of RISING.EXE.

    python3 -I tools/inventory.py local/decomp.c [docs dir] --keep=inventory/functions.csv > local/functions.csv.new

The export comes from tools/ghidra/ExportDecomp.java, run by tools/setup-re.sh (local only, never committed).
This is the v0 inventory: callees are direct `FUN_xxxxxxxx(` calls only, so indirect calls
(function-pointer tables, window procedures, the AI script interpreter) are missing.
Batch P2-02 replaces it with an exact Ghidra JSON export. When refreshing, the columns
status, batch, name, rust and notes of an existing CSV are kept (pass it with --keep).
"""
import collections, csv, glob, os, re, sys

CRT_START = 0x48d3c8   # Watcom start-up `entry`; everything from here on is the C runtime
THUNKS = 0x4938fe      # import thunks (jmp [IAT])
TEXT_END = 0x494000

def main():
    args = [a for a in sys.argv[1:] if not a.startswith('--')]
    keep = {}
    for a in sys.argv[1:]:
        if a.startswith('--keep='):
            for row in csv.DictReader(open(a[7:])):
                keep[row['addr']] = row
    src = open(args[0], encoding='latin-1').read()
    docs = ''
    if len(args) > 1:
        for p in sorted(glob.glob(os.path.join(args[1], '**', '*.md'), recursive=True)):
            docs += open(p, encoding='utf-8').read() + '\n'
    parts = re.split(r'^// ==== (\S+) @ ([0-9a-f]+) ====$', src, flags=re.M)
    funcs = []
    for i in range(1, len(parts), 3):
        name, addr, body = parts[i], int(parts[i + 1], 16), parts[i + 2]
        calls = sorted(set(int(x, 16) for x in re.findall(r'\bFUN_([0-9a-f]{8})\s*\(', body)) - {addr})
        imps = re.findall(r'\b(DirectDraw\w*|DirectSound\w*|DirectPlay\w*|mciSend\w*|timeGetTime|'
                          r'PeekMessage\w*|GetMessage\w*|CreateFile\w*|ReadFile|WriteFile|SetFilePointer|'
                          r'CloseHandle|GetPrivateProfile\w*|GetAsyncKeyState|GetCursorPos|ShowCursor|'
                          r'GetDriveType\w*|GetVolumeInformation\w*|GetOpenFileName\w*)\s*\(', body)
        funcs.append(dict(addr=addr, gname=name, calls=calls, imps=sorted(set(imps)),
                          lines=body.count('\n'), failed='decompile failed' in body,
                          fp=bool(re.search(r'\b(float|double|float10|longdouble)\b', body))))
    funcs.sort(key=lambda f: f['addr'])
    by = {f['addr']: f for f in funcs}
    for j, f in enumerate(funcs):
        f['size'] = (funcs[j + 1]['addr'] if j + 1 < len(funcs) else TEXT_END) - f['addr']
    callers = collections.defaultdict(set)
    for f in funcs:
        for c in f['calls']:
            callers[c].add(f['addr'])
    known = {}
    for m in re.finditer(r'FUN_00([0-9a-f]{6})`?\)?([^\n]{0,100})', docs):
        known.setdefault(int(m.group(1), 16), m.group(2).strip(' `:,.()-|'))
    sys.setrecursionlimit(20000)
    memo = {}
    def level(a, stack=frozenset()):
        if a in memo:
            return memo[a]
        if a in stack or a not in by:
            return 0
        cs = by[a]['calls']
        d = 0 if not cs else 1 + max(level(c, stack | {a}) for c in cs)
        memo[a] = d
        return d
    w = csv.writer(sys.stdout, lineterminator='\n')
    w.writerow(['addr', 'region', 'size', 'lines', 'level', 'n_callers', 'callees', 'fp', 'imports',
                'status', 'batch', 'name', 'rust', 'notes'])
    for f in funcs:
        a = f['addr']
        key = f'0x{a:06x}'
        region = 'thunk' if a >= THUNKS else 'crt' if a >= CRT_START else 'game'
        k = keep.get(key, {})
        note = k.get('notes') or known.get(a, '')
        if f['failed'] and not note.startswith('DECOMPILE FAILED'):
            note = ('DECOMPILE FAILED; ' + note).strip('; ')
        status = k.get('status') or ('n/a' if region == 'thunk' else 'todo')
        w.writerow([key, region, f['size'], f['lines'], level(a), len(callers[a]),
                    ' '.join(f'0x{c:06x}' for c in f['calls']), int(f['fp']), ' '.join(f['imps']),
                    status, k.get('batch', ''), k.get('name', '' if f['gname'].startswith('FUN_') else f['gname']),
                    k.get('rust', ''), note])

if __name__ == '__main__':
    main()
