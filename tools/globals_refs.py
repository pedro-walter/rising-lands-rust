#!/usr/bin/env python3
"""Seed the `refs` column of inventory/globals.csv from inventory/functions.csv.

    python3 -I tools/globals_refs.py [inventory/functions.csv] [inventory/globals.csv]

`refs` is `<readers>r/<writers>w`: how many functions read and write the global (or any address
inside it when its size is known). It is a pointer to the full list, which is the `globals_r` and
`globals_w` columns of functions.csv; re-run this after a batch names new globals.
"""
import csv
import sys

FUNCS = sys.argv[1] if len(sys.argv) > 1 else 'inventory/functions.csv'
GLOBALS = sys.argv[2] if len(sys.argv) > 2 else 'inventory/globals.csv'


def refs(field):
    out = []
    for token in (field or '').split():
        addr, _, size = token.partition(':')
        out.append((int(addr, 16), int(size or 0)))
    return out


def main():
    readers, writers = [], []
    for row in csv.DictReader(open(FUNCS)):
        readers.append(refs(row['globals_r']))
        writers.append(refs(row['globals_w']))
    rows = list(csv.DictReader(open(GLOBALS)))
    fields = list(rows[0].keys()) if rows else ['addr', 'size', 'name', 'type', 'notes', 'source']
    if 'refs' not in fields:
        fields.append('refs')
    for row in rows:
        start = int(row['addr'], 16)
        size = int(row['size'], 16) if row.get('size') else 1
        end = start + max(size, 1)
        r = sum(1 for fr in readers if any(start <= a < end for a, _ in fr))
        w = sum(1 for fw in writers if any(start <= a < end for a, _ in fw))
        row['refs'] = f'{r}r/{w}w'
    w = csv.DictWriter(sys.stdout, fieldnames=fields, lineterminator='\n')
    w.writeheader()
    w.writerows(rows)


if __name__ == '__main__':
    main()
