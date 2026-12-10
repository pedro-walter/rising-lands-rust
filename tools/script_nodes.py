#!/usr/bin/env python3
"""Read the AI's script: RISING.RUL (the nodes) and RISING.SBL (the exe's symbol names).

    python3 -I tools/script_nodes.py RISING.EXE            # the functions the script calls
    python3 -I tools/script_nodes.py RISING.EXE --nodes    # every node, per command (do not commit it)

The script executor `0x47d314` calls a node's function at `0x47d4ea`. The exe holds no address of
these functions: `0x47e437` reads the node's function *name* from RISING.RUL and `0x48d6fe` looks it
up among the names and offsets of RISING.SBL. Both files are next to the exe (INSTALHD).
"""
import os, struct, sys

TEXT = 0x401000          # what RISING.SBL's offsets count from
CALL_SITE = 0x47d4ea     # the executor's call of a node's function


def read(exe, name):
    folder = os.path.dirname(os.path.abspath(exe))
    for f in os.listdir(folder):
        if f.lower() == name.lower():
            with open(os.path.join(folder, f), 'rb') as fh:
                return fh.read()
    sys.exit(f'{name} not found next to {exe}: without it the functions only the AI script calls look dead')


def cstr(d, o):
    return d[o:d.index(0, o)].decode('latin1')


def symbols(exe):
    """RISING.SBL: every byte inverted; pairs (offset, name offset) ended by an offset of -1."""
    d = bytes(b ^ 0xff for b in read(exe, 'RISING.SBL'))
    out, o = [], 0
    while struct.unpack_from('<i', d, o)[0] != -1:
        a, n = struct.unpack_from('<II', d, o)
        out.append((TEXT + a, cstr(d, n)))
        o += 8
    return out


def script(exe):
    """RISING.RUL: header, nodes of five dwords (from node 4 on), an entry node per command, strings."""
    d = read(exe, 'RISING.RUL')
    tag, _, _, count, entries = struct.unpack_from('<4sIIHH', d)
    if tag != b'RULE':
        sys.exit('RISING.RUL: bad header')
    nodes = [struct.unpack_from('<5I', d, 16 + 20 * i) for i in range(count)]
    entry = struct.unpack_from(f'<{entries}H', d, 16 + 20 * count)
    return nodes, entry, d[16 + 20 * count + 2 * entries:]


def step_name(node, strings):
    return cstr(strings, node[0] & 0x7fffffff) if node[0] & 0x80000000 else None


def steps(exe):
    """Function address -> (its name, the nodes that call it). As 0x48d6fe: the first symbol that
    contains the name followed by a space."""
    nodes, _, strings = script(exe)
    syms, out, found = symbols(exe), {}, {}
    for i, node in enumerate(nodes[4:], 4):
        name = step_name(node, strings)
        if name is None:
            continue
        if name not in found:
            found[name] = next((a for a, s in syms if name + ' ' in s), None)
            if found[name] is None:
                sys.exit(f'RISING.SBL has no symbol {name}')
        out.setdefault(found[name], (name, []))[1].append(i)
    return out


def print_nodes(exe):
    nodes, entry, strings = script(exe)
    at = {i: a for a, (_, ns) in steps(exe).items() for i in ns}
    for cmd, first in enumerate(entry):
        if not first:
            continue
        print(f'command {cmd:#x}')
        seen, todo = set(), [first]
        while todo:
            i = todo.pop()
            if i in seen or not 4 <= i < len(nodes):
                continue
            seen.add(i)
            todo += nodes[i][2:4]
        for i in sorted(seen):
            what, how, yes, no, const = nodes[i]
            name = step_name(nodes[i], strings)
            call = f'{at[i]:#x} {name}' if name else f'command {what:#x}'
            # an argument is the node's constant (slot 0) or one of the task's values
            args = [how >> 8 + 4 * k & 0xf for k in range(how >> 4 & 0xf)]
            text = ', '.join(f'v{a}' if a else f'{const:#x}' for a in args)
            out = f'v{how & 0xf} = ' if how & 0xf else ''
            ends = {1: 'done', 2: 'failed', 0: 'error', 3: 'error'}
            print(f'  {i:4} {out}{call}({text}) -> {ends.get(yes, yes)}, on -1 {ends.get(no, no)}')


if __name__ == '__main__':
    pos = [a for a in sys.argv[1:] if not a.startswith('--')]
    if len(pos) != 1:
        sys.exit(__doc__)
    if '--nodes' in sys.argv:
        print_nodes(pos[0])
    else:
        for a, (name, ns) in sorted(steps(pos[0]).items()):
            print(f'{a:#08x} {name} ({len(ns)} nodes)')
