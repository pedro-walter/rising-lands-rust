#!/usr/bin/env python3
"""Cut the next porting batches from inventory/functions.csv.

    python3 -I tools/plan_batches.py status                 # progress summary
    python3 -I tools/plan_batches.py next [-n 3] [--budget 1200] [--any-order] [--write]

A function is *ready* when every game function it calls (directly or through a resolved
indirect site in the `indirect` column) is already ported (status
ported/verified), so its Rust version never has to call back into emulated code.
`--any-order` drops that rule (only valid once the guest-call bridge from P2-03 works, and only
for functions whose guest callees cannot reach a yielding import or callback: docs/HYBRID.md §2).
Ready functions are sorted by address (Watcom links one source file contiguously, so
neighbours usually belong together) and cut into batches of at most `--budget` decompiled
lines / 40 functions. A function over the budget gets a batch of its own.
`--write` stores the batch ids in the CSV and writes batches/P3-NNN.md stubs.
"""
import argparse, csv, glob, os, re

HERE = os.path.dirname(os.path.abspath(__file__))
CSV = os.path.join(HERE, '..', 'inventory', 'functions.csv')
BATCHES = os.path.join(HERE, '..', 'batches')
DONE = {'ported', 'verified', 'retired'}

def load():
    with open(CSV) as f:
        return list(csv.DictReader(f))

def save(rows):
    with open(CSV, 'w', newline='') as f:
        w = csv.DictWriter(f, fieldnames=list(rows[0].keys()), lineterminator='\n')
        w.writeheader()
        w.writerows(rows)

def status(rows):
    game = [r for r in rows if r['region'] == 'game']
    for label, sel in (('game', game), ('crt', [r for r in rows if r['region'] == 'crt'])):
        tot = sum(int(r['size']) for r in sel)
        by = {}
        for r in sel:
            by.setdefault(r['status'], [0, 0])
            by[r['status']][0] += 1
            by[r['status']][1] += int(r['size'])
        print(f'{label}: {len(sel)} functions, {tot} bytes')
        for s, (n, b) in sorted(by.items()):
            print(f'  {s:9} {n:5} functions {b:7} bytes {100 * b / max(tot, 1):5.1f}%')

def indirect_targets(r):
    """Resolved targets of the indirect call sites (`site:how=t1|t2`, `=?` when unresolved)."""
    out = []
    for item in r.get('indirect', '').split():
        targets = item.split('=')[-1]
        out += [t for t in targets.split('|') if t != '?']
    return out

def deps(r):
    return r['callees'].split() + indirect_targets(r)

def flags(r, by):
    """What the porting agent must know about a function's calls, for the batch table."""
    out = []
    for c in deps(r):
        d = by.get(c, {})
        if d.get('status') == 'retired' and 'fragment' in d.get('notes', ''):
            out.append(f'jumps into fragment {c} (port its code inline)')
        elif d.get('region') == 'crt' and d.get('status') not in DONE:
            out.append(f'calls CRT {c} (guest call)')
    if '=?' in r.get('indirect', ''):
        out.append('unresolved indirect call')
    return out

def next_batches(rows, n, budget, any_order, write):
    by = {r['addr']: r for r in rows}
    done = {a for a, r in by.items() if r['status'] in DONE}
    taken = {r['addr'] for r in rows if r['batch']}
    def ready(r):
        if r['region'] != 'game' or r['status'] != 'todo' or r['addr'] in taken:
            return False
        if any_order:
            return True
        return all(c in done or by.get(c, {}).get('region') != 'game' for c in deps(r))
    cand = sorted((r for r in rows if ready(r)), key=lambda r: int(r['addr'], 16))
    out, cur, lines = [], [], 0
    for r in cand:
        l = int(r['lines'])
        if cur and (lines + l > budget or len(cur) >= 40):
            out.append(cur); cur, lines = [], 0
        cur.append(r); lines += l
        if lines >= budget:
            out.append(cur); cur, lines = [], 0
    if cur:
        out.append(cur)
    out = out[:n]
    # ids come from the batch file's own name only, never from the directory path
    used = [int(m.group(1)) for p in glob.glob(os.path.join(BATCHES, 'P3-*.md'))
            for m in [re.fullmatch(r'P3-(\d+)\.md', os.path.basename(p))] if m]
    nxt = max(used, default=0) + 1
    for i, b in enumerate(out):
        bid = f'P3-{nxt + i:03d}'
        lines = sum(int(r['lines']) for r in b)
        print(f'{bid}: {len(b)} functions, {b[0]["addr"]}..{b[-1]["addr"]}, {lines} decomp lines')
        if write:
            for r in b:
                r['batch'] = bid
            with open(os.path.join(BATCHES, bid + '.md'), 'w') as f:
                f.write(f'# {bid}: {b[0]["addr"]}..{b[-1]["addr"]}\n\n')
                f.write('Phase 3 porting batch. Follow docs/PORTING_GUIDE.md; nothing else needs reading unless a\n'
                        'note below points to it.\n\n')
                f.write(f'* functions: {len(b)}, decompiled lines: {lines}\n')
                f.write('* status: open\n* claimed by:\n')
                f.write(f'* read: `cargo run -q -p rl-tool -- slice {" ".join(r["addr"] for r in b)}`\n\n')
                f.write('| addr | size | lines | callers | abi | pop | clobbers | fp | imports | notes |\n'
                        '|---|---|---|---|---|---|---|---|---|---|\n')
                for r in b:
                    abi_notes = r.get('abi_notes', '')
                    f.write(f'| `{r["addr"]}` | {r["size"]} | {r["lines"]} | {r["n_callers"]} | '
                            f'`{r.get("abi", "")}` | {r.get("pop", "")} | {r.get("clobbers", "")} | {r["fp"]} | '
                            f'{r["imports"]} | {"; ".join(x for x in [abi_notes, *flags(r, by), r["notes"]] if x).replace("|", "\\\\|")} |\n')
                f.write('\n## Result\n\n(filled in by the agent that finishes the batch: names given, globals found, '
                        'surprises, follow-ups)\n')
    if write:
        save(rows)

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('cmd', choices=['status', 'next'])
    ap.add_argument('-n', type=int, default=3)
    ap.add_argument('--budget', type=int, default=1200)
    ap.add_argument('--any-order', action='store_true')
    ap.add_argument('--write', action='store_true')
    a = ap.parse_args()
    rows = load()
    if a.cmd == 'status':
        status(rows)
    else:
        next_batches(rows, a.n, a.budget, a.any_order, a.write)

if __name__ == '__main__':
    main()
