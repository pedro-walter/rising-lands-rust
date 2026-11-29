#!/usr/bin/env python3
"""Derives the register ABI of every function and audits the .text coverage.

    python3 tools/abi.py --decomp local/decomp.json --exe "$RL_INSTALL/RISING.EXE" \
        --out local/abi.json [--coverage inventory/coverage.csv]

`local/decomp.json` comes from tools/ghidra/ExportInventory.java. This script disassembles each
function with capstone, builds its control-flow graph and answers two questions:

* which registers are read before the function writes them (the inputs), following Watcom's calling
  convention: the caller-saved registers eax, ecx and edx are clobbered by every call, the others are
  preserved;
* which registers a caller reads after calling it (the outputs), excluding registers restored by a
  push/pop pair, plus the bytes the function pops with `ret N` (its stack arguments) and whether it
  leaves a value in st(0).

It also classifies every byte range of .text that is not inside a function (padding, jump/pointer
table, data, or code that recovery missed) and writes that table to `inventory/coverage.csv`.

The `abi` format is `<inputs> -> <outputs>[; ret N]`: comma-separated registers in argument order
(eax, edx, ebx, ecx, esi, edi, ebp), then `stack:N` for N bytes of stack arguments, `-` for no output,
and the bytes popped by `ret N` when it is not a plain `ret`. `st0` is the x87 return register.
"""
import argparse
import json
import struct
import sys
from collections import defaultdict, deque

try:
    from capstone import Cs, CS_ARCH_X86, CS_MODE_32, CS_GRP_CALL, CS_GRP_JUMP, CS_GRP_RET, CS_GRP_IRET, \
        CS_GRP_INT, CS_AC_READ, CS_AC_WRITE
    from capstone.x86 import X86_OP_REG, X86_OP_MEM
except ImportError:  # pragma: no cover - setup error
    sys.exit('abi.py: capstone is required (python3 -m pip install --user capstone)')

# Watcom argument registers, in the order a prototype would name them.
ARG_ORDER = ('eax', 'edx', 'ebx', 'ecx', 'esi', 'edi', 'ebp')
BIT = {name: 1 << i for i, name in enumerate(ARG_ORDER)}
ALL = (1 << len(ARG_ORDER)) - 1
CALLER_SAVED_REGS = ('eax', 'ecx', 'edx')
CALLER_SAVED = BIT['eax'] | BIT['ecx'] | BIT['edx']
OUTPUT_REGS = ('eax', 'edx', 'ecx', 'st0')


def mask(names):
    m = 0
    for n in names:
        m |= BIT[n]
    return m


def reg_names(m):
    return [n for n in ARG_ORDER if m & BIT[n]]


def output_bit(name):
    """Bit of an output register: the seven argument registers, with st0 above them."""
    return BIT[name] if name in BIT else 1 << len(ARG_ORDER)

SUB = {
    'eax': {'eax', 'ax', 'al', 'ah'},
    'ebx': {'ebx', 'bx', 'bl', 'bh'},
    'ecx': {'ecx', 'cx', 'cl', 'ch'},
    'edx': {'edx', 'dx', 'dl', 'dh'},
    'esi': {'esi', 'si'},
    'edi': {'edi', 'di'},
    'ebp': {'ebp', 'bp'},
}
PARENT = {r: p for p, rs in SUB.items() for r in rs}

ZEROING = frozenset(('xor', 'sub', 'sbb', 'pxor', 'xorps', 'xorpd'))
X87_PUSH = frozenset(('fld', 'fild', 'fldz', 'fld1', 'fldpi', 'fldl2e', 'fldl2t', 'fldlg2',
                      'fldln2', 'fbld'))
X87_POP = frozenset(('fstp', 'fistp', 'fbstp', 'faddp', 'fmulp', 'fsubp', 'fsubrp', 'fdivp',
                     'fdivrp'))
PAD = frozenset((0x00, 0x90, 0xcc))
CS = Cs(CS_ARCH_X86, CS_MODE_32)


class Image:
    """A PE image, read by virtual address."""

    def __init__(self, path):
        self.data = open(path, 'rb').read()
        d = self.data
        pe = struct.unpack_from('<I', d, 0x3c)[0]
        if d[pe:pe + 4] != b'PE\0\0':
            raise SystemExit(f'{path}: not a PE image')
        nsec = struct.unpack_from('<H', d, pe + 6)[0]
        opt = pe + 24
        self.base = struct.unpack_from('<I', d, opt + 28)[0]
        opt_size = struct.unpack_from('<H', d, pe + 20)[0]
        self.sections = []
        for i in range(nsec):
            o = opt + opt_size + i * 40
            vsize, va, rsize, raw = struct.unpack_from('<IIII', d, o + 8)
            self.sections.append((self.base + va, vsize, raw, rsize))

    def read(self, va, n):
        for start, vsize, raw, rsize in self.sections:
            if start <= va < start + max(vsize, rsize):
                off = raw + va - start
                return self.data[off:off + n]
        return b''

    def u32(self, va):
        b = self.read(va, 4)
        return struct.unpack('<I', b)[0] if len(b) == 4 else None


def canon(md, rid):
    """The 32-bit register a capstone register id belongs to, if it is tracked."""
    name = md.reg_name(rid)
    return PARENT.get(name)


class Insn:
    __slots__ = ('addr', 'size', 'mnem', 'uses', 'defs', 'succ_kind', 'target', 'retn', 'x87',
                 'pushpop')

    def __init__(self, ins, md):
        self.addr = ins.address
        self.size = ins.size
        self.mnem = ins.mnemonic
        uses, defs = set(), set()
        zeroing = (self.mnem in ZEROING and len(ins.operands) == 2
                   and ins.operands[0].type == X86_OP_REG and ins.operands[1].type == X86_OP_REG
                   and ins.operands[0].reg == ins.operands[1].reg)
        for op in ins.operands:
            if op.type == X86_OP_REG:
                r = canon(md, op.reg)
                if r is None:
                    continue
                if op.access & CS_AC_READ:
                    uses.add(r)
                if op.access & CS_AC_WRITE:
                    defs.add(r)
            elif op.type == X86_OP_MEM:
                for rid in (op.mem.base, op.mem.index):
                    if rid:
                        r = canon(md, rid)
                        if r:
                            uses.add(r)
        ir, iw = ins.regs_access()
        for rid in ir:
            r = canon(md, rid)
            if r:
                uses.add(r)
        for rid in iw:
            r = canon(md, rid)
            if r:
                defs.add(r)
        if zeroing:
            uses.discard(canon(md, ins.operands[0].reg))
        uses.discard('esp')
        defs.discard('esp')

        self.target = None
        self.retn = 0
        if ins.group(CS_GRP_RET) or ins.group(CS_GRP_IRET):
            self.succ_kind = 'ret'
            if ins.operands and ins.operands[0].type == 2:  # X86_OP_IMM
                self.retn = ins.operands[0].imm & 0xffff
        elif ins.group(CS_GRP_JUMP):
            self.succ_kind = 'jmp' if self.mnem == 'jmp' else 'jcc'
            for op in ins.operands:
                if op.type == 2:
                    self.target = op.imm & 0xffffffff
        elif ins.group(CS_GRP_CALL):
            self.succ_kind = 'call'
            defs.update(CALLER_SAVED_REGS)
            for op in ins.operands:
                if op.type == 2:
                    self.target = op.imm & 0xffffffff
        elif ins.group(CS_GRP_INT) or self.mnem in ('hlt', 'ud2'):
            self.succ_kind = 'stop'
        else:
            self.succ_kind = 'next'
        self.pushpop = None
        if self.mnem in ('push', 'pop') and len(ins.operands) == 1 \
                and ins.operands[0].type == X86_OP_REG:
            self.pushpop = PARENT.get(md.reg_name(ins.operands[0].reg))
        self.uses = mask(uses)
        self.defs = mask(defs)
        self.x87 = self._x87_delta()

    def _x87_delta(self):
        m = self.mnem
        if m in X87_PUSH:
            return 1
        if m in ('fcompp', 'fucompp'):
            return -2
        if m in X87_POP:
            return -1
        return 0


class Body(list):
    """Instructions of one function, plus the registers its prologue/epilogue preserves."""
    preserved = 0


def disassemble(md, img, ranges):
    """Linear sweep over the function body, skipping bytes capstone cannot decode."""
    out = Body()
    for start, end in ranges:
        blob = img.read(start, end - start)
        off = 0
        while off < len(blob):
            got = None
            for ins in md.disasm(blob[off:], start + off):
                if ins.address + ins.size > end:
                    break
                got = ins
                break
            if got is None:
                off += 1
                continue
            out.append(Insn(got, md))
            off += got.size
    out.sort(key=lambda i: i.addr)
    # `push esi` at the top of a function and `pop esi` before the ret is a save/restore, not a use
    # of the caller's value: a callee-saved register is not an argument. Any later real read of the
    # register (before it is written) still makes it an input.
    popped = {i.pushpop for i in out if i.mnem == 'pop' and i.pushpop}
    out.preserved = mask(popped)
    for i in out:
        if i.mnem == 'push' and i.pushpop in popped:
            i.uses &= ~BIT[i.pushpop]
    return out


def analyze(insns):
    """Inputs, stack bytes and call sites of one function.

    Inputs use a forward "definitely written" dataflow: a register read where it is not defined on
    every path in is an argument. Call sites carry the registers the caller reads after the call,
    which are the callee's outputs (the caller side is computed here, attributed in the caller loop).
    """
    n = len(insns)
    if n == 0:
        return None
    index = {ins.addr: i for i, ins in enumerate(insns)}
    succ = []
    for i, ins in enumerate(insns):
        nxt = i + 1 if i + 1 < n and insns[i + 1].addr == ins.addr + ins.size else None
        if ins.succ_kind == 'ret' or ins.succ_kind == 'stop':
            succ.append(())
        elif ins.succ_kind == 'jmp':
            succ.append((index[ins.target],) if ins.target in index else ())
        elif ins.succ_kind == 'jcc':
            s = []
            if ins.target in index:
                s.append(index[ins.target])
            if nxt is not None:
                s.append(nxt)
            succ.append(tuple(s))
        else:  # call or fallthrough
            succ.append((nxt,) if nxt is not None else ())

    # Only code reachable from the entry takes part in the dataflow; a switch body that the
    # dispatcher can reach is reachable, but stale bytes left in a merged body are not.
    reach = [False] * n
    stack = [0]
    while stack:
        i = stack.pop()
        if reach[i]:
            continue
        reach[i] = True
        stack.extend(succ[i])
    # Only code reachable from the entry takes part in the dataflow; a switch body that the
    # dispatcher can reach is reachable, but stale bytes left in a merged body are not.
    reach = bytearray(n)
    todo = [0]
    while todo:
        i = todo.pop()
        if reach[i]:
            continue
        reach[i] = 1
        todo.extend(succ[i])
    preds = [[] for _ in range(n)]
    for i, ss in enumerate(succ):
        if not reach[i]:
            continue
        for j in ss:
            preds[j].append(i)

    # Forward "definitely written": a register read where it is not defined on every path in is an
    # input. Values only shrink, so a worklist over the successors converges.
    inside = [ALL] * n
    inside[0] = 0
    out = [inside[i] | insns[i].defs for i in range(n)]
    work = deque([0])
    queued = bytearray(n)
    queued[0] = 1
    while work:
        i = work.popleft()
        queued[i] = 0
        o = out[i]
        for j in succ[i]:
            v = ALL
            for p in preds[j]:
                v &= out[p]
            if v != inside[j]:
                inside[j] = v
                out[j] = v | insns[j].defs
                if not queued[j]:
                    queued[j] = 1
                    work.append(j)

    inputs = 0
    retn = 0
    for i, ins in enumerate(insns):
        if reach[i]:
            inputs |= ins.uses & (ALL ^ inside[i])
        retn = max(retn, ins.retn)

    # Backward "used before written": the registers a caller reads after this function returns.
    ubw = [0] * n
    work = deque(range(n))
    queued = bytearray(b'\x01') * n
    while work:
        i = work.popleft()
        queued[i] = 0
        v = insns[i].uses
        if succ[i]:
            inter = ALL
            for j in succ[i]:
                inter &= ubw[j]
            v |= inter & (ALL ^ insns[i].defs)
        if v != ubw[i]:
            ubw[i] = v
            for p in preds[i]:
                if not queued[p]:
                    queued[p] = 1
                    work.append(p)

    calls = []
    for i, ins in enumerate(insns):
        if ins.succ_kind == 'call':
            calls.append((ins.addr, ins.target, ubw[succ[i][0]] if succ[i] else 0))

    return dict(inputs=inputs, retn=retn, calls=calls, insns=n,
                preserved=getattr(insns, 'preserved', 0))


def x87_returns(insns):
    """True when a `ret` can be reached with a value left in st(0)."""
    depth = 0
    for ins in insns:
        depth = max(0, depth + ins.x87)
        if ins.succ_kind == 'ret' and depth > 0:
            return True
    return False


def abi_string(inputs, stack, outputs, retn):
    regs = [r for r in ARG_ORDER if r in inputs]
    if stack:
        regs.append(f'stack:{stack}')
    outs = [r for r in OUTPUT_REGS if r in outputs]
    s = ','.join(regs) + ' -> ' + (','.join(outs) or '-')
    if retn:
        s += f'; ret {retn}'
    return s


# ---------------------------------------------------------------------------- coverage audit

def classify_gap(img, gap, text):
    a, b = int(gap['start'], 16), int(gap['end'], 16)
    blob = img.read(a, b - a)
    lo, hi = 0, len(blob)
    while lo < hi and blob[lo] in PAD:
        lo += 1
    while hi > lo and blob[hi - 1] in PAD:
        hi -= 1
    core = blob[lo:hi]
    if not core:
        return 'padding', 'all 00/90/cc'
    # A run of 4-byte pointers into .text: a jump table, at any alignment (the compiler does not
    # align the table itself, only the code around it).
    best = (0, 0)   # (dwords, pointers) of the longest run
    for align in range(4):
        run = ptrs = 0
        for off in range(align, hi - 3, 4):
            v = struct.unpack_from('<I', blob, off)[0]
            if text[0] <= v < text[1] or v == 0:
                run += 1
                if v:
                    ptrs += 1
            else:
                if ptrs > best[1]:
                    best = (run, ptrs)
                run = ptrs = 0
        if ptrs > best[1]:
            best = (run, ptrs)
    if best[1] >= 2:
        kind = 'jump_table' if gap.get('refs') else 'pointer_table'
        return kind, f'{best[1]} pointers'
    printable = sum(1 for c in core if 0x20 <= c < 0x7f)
    if printable >= 0.9 * len(core):
        return 'string', 'printable text'
    # A lone `ret` left between two functions is alignment filler, not a function.
    ins = list(CS.disasm(core, a + lo))
    if ins and all(i.mnemonic in ('ret', 'retf', 'nop', 'int3', 'hlt') for i in ins) \
            and sum(i.size for i in ins) >= len(core) - 1:
        return 'padding', 'return filler'
    runs = gap.get('insn_runs') or []
    covered = sum(int(e, 16) - int(s, 16) for s, e in runs)
    if runs and covered >= 0.9 * len(core) and ins and ins[-1].mnemonic in ('ret', 'retf', 'jmp'):
        return 'code', f'{len(runs)} instruction runs, {covered} bytes'
    return 'data', 'non-padding data, no code-pointer run'


def coverage(img, decomp, text):
    rows = []
    for gap in decomp['gaps']:
        kind, detail = classify_gap(img, gap, text)
        rows.append(dict(start=gap['start'], end=gap['end'], size=gap['size'], kind=kind,
                         detail=detail, refs=len(gap.get('refs') or [])))
    return rows


def write_coverage(path, rows):
    import csv
    with open(path, 'w', newline='') as f:
        w = csv.writer(f, lineterminator='\n')
        w.writerow(['start', 'end', 'size', 'kind', 'refs_from_code', 'detail'])
        for r in rows:
            w.writerow([r['start'], r['end'], r['size'], r['kind'], r['refs'], r['detail']])


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument('--decomp', required=True, help='local/decomp.json from ExportInventory.java')
    ap.add_argument('--exe', required=True, help='the RISING.EXE the export was made from')
    ap.add_argument('--out', required=True, help='where to write the ABI JSON (local/abi.json)')
    ap.add_argument('--coverage', help='write the coverage audit to this CSV')
    a = ap.parse_args()

    img = Image(a.exe)
    decomp = json.load(open(a.decomp))
    text = (int(decomp['text']['start'], 16), int(decomp['text']['end'], 16))
    md = Cs(CS_ARCH_X86, CS_MODE_32)
    md.detail = True

    info = {}
    site_reads = {}
    for f in decomp['functions']:
        if f.get('external') or f.get('thunk') or 'ranges' not in f:
            continue
        ranges = [(int(s, 16), int(e, 16)) for s, e in f['ranges']]
        insns = disassemble(md, img, ranges)
        r = analyze(insns)
        if r is None:
            continue
        info[f['addr']] = r
        for site, _target, reads in r['calls']:
            site_reads[site] = reads
        info[f['addr']]['x87'] = x87_returns(insns)

    # Outputs: what callers read after the call. Indirect sites count for every target the export
    # resolved (jump tables and constant function-pointer slots).
    outputs = defaultdict(int)
    for f in decomp['functions']:
        for call in f.get('calls', []):
            reads = site_reads.get(int(call['site'], 16), 0)
            for t in call.get('targets', []):
                outputs[t] |= reads & CALLER_SAVED
    for f in decomp['functions']:
        r = info.get(f['addr'])
        if r is None:
            continue
        if r['x87']:
            outputs[f['addr']] |= 1 << len(ARG_ORDER)

    abis = {}
    for f in decomp['functions']:
        r = info.get(f['addr'])
        if r is None:
            continue
        stack = r['retn']
        ins = reg_names(r['inputs'])
        # A push/pop pair restores the caller's register: it is preserved, not an output, even when
        # the caller reads it after the call.
        live_outputs = outputs.get(f['addr'], 0) & ~r['preserved']
        outs = [x for x in OUTPUT_REGS if live_outputs & output_bit(x)]
        abis[f['addr']] = dict(
            inputs=ins, outputs=outs, stack=stack, retn=r['retn'],
            abi=abi_string(ins, stack, outs, r['retn']), insns=r['insns'])

    rows = coverage(img, decomp, text)
    with open(a.out, 'w') as fh:
        json.dump(dict(functions=abis, coverage=rows), fh, indent=0, sort_keys=True)
        fh.write('\n')
    if a.coverage:
        write_coverage(a.coverage, rows)

    kinds = defaultdict(int)
    for r in rows:
        kinds[r['kind']] += r['size']
    print(f'abi: {len(abis)} functions -> {a.out}')
    print('coverage: ' + ', '.join(f'{k} {v} B' for k, v in sorted(kinds.items())))
    bad = [r for r in rows if r['kind'] == 'code']
    if bad:
        print(f'coverage: {len(bad)} code ranges not inside a function: '
              + ', '.join(r['start'] for r in bad[:10]) + (' ...' if len(bad) > 10 else ''))
    return 0


if __name__ == '__main__':
    sys.exit(main())
