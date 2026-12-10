#!/usr/bin/env python3
"""Build inventory/functions.csv, inventory/coverage.csv and the globals.csv `refs` column from
RISING.EXE and the Ghidra export (batch P2-02).

    python3 tools/inventory.py EXE local/decomp.json [--keep=inventory/functions.csv] [--docs=docs/re]
                               [--out=DIR] [--extra=local/extra-entries.txt] [--report=local/inventory.txt]

Needs capstone. tools/setup-re.sh runs it twice: the first run writes the function entries Ghidra
missed to --extra, Ghidra then creates and decompiles them, and the second run (no new entries)
writes the CSVs to --out (default: print a summary only). Everything here is derived from the
disassembly, not from Ghidra's bodies; the Ghidra export supplies the starting entries, the
decompiled line counts and a cross-check. Nothing derived from the game is written to --out
except addresses, sizes, register names and generic labels.

How it works (details in inventory/README.md):
* Relocations (.reloc) say exactly which dwords hold an absolute address. A dword in .text that is
  relocated and not inside a decoded instruction is a table entry; an instruction operand that is
  relocated is an address (a global, a jump table, or a function whose address is taken).
* Function bodies: recursive descent from each entry, following jumps and jump tables (`jmp
  [reg*4+T]` with T relocated, bounded by the preceding `cmp`/`ja`), stopping at `ret`, at a jump
  into another function's entry (a tail call) and after calls that never return.
* Coverage: every .text byte outside a body is classified (padding, jump table, pointer table,
  string, data, code). Unreferenced code that decodes to a complete routine becomes a new entry.
* Register ABI: abstract interpretation over each function's control flow (following jumps into
  other entries, summarising calls by the callee's result), solved to a fixed point over the call
  graph. Values are tracked as "the entry value of register R / stack argument N", "the value
  register R had after call site S", constants and stack addresses, so a push/pop save is a copy,
  not a use. inputs = entry values used; clobbers = registers that do not hold their entry value at
  some `ret`; outputs = clobbered registers whose post-call value some caller uses.
"""
import bisect, collections, csv, glob, importlib.util, json, os, re, struct, sys

try:
    import capstone
    from capstone import x86_const as X
except ImportError:
    sys.exit("inventory.py needs capstone: pip install capstone")

CRT_START = 0x48d3c8   # Watcom start-up `entry`; everything from here to the thunks is the C runtime
REGS = ('eax', 'edx', 'ebx', 'ecx', 'esi', 'edi', 'ebp')   # Watcom argument order first
NORM = {}
for _r in REGS + ('esp',):
    NORM[_r] = _r
    NORM[_r[1:]] = _r
for _a, _r in (('al', 'eax'), ('ah', 'eax'), ('bl', 'ebx'), ('bh', 'ebx'), ('cl', 'ecx'), ('ch', 'ecx'),
               ('dl', 'edx'), ('dh', 'edx')):
    NORM[_a] = _r
UNKNOWN = '?'
TRACE = int(os.environ.get('RL_INV_TRACE', '0'), 16)   # debugging: print the ABI walk of one function
STD_CLOBBER = frozenset(('eax', 'ecx', 'edx'))   # Win32 stdcall/COM and C convention


# ---------------------------------------------------------------------------------------- PE file

class PE:
    def __init__(self, path):
        d = open(path, 'rb').read()
        pe = struct.unpack_from('<I', d, 0x3c)[0]
        nsec, = struct.unpack_from('<H', d, pe + 6)
        opt, = struct.unpack_from('<H', d, pe + 20)
        self.base, = struct.unpack_from('<I', d, pe + 24 + 28)
        self.entry = self.base + struct.unpack_from('<I', d, pe + 24 + 16)[0]
        dirs = pe + 24 + 96
        self.secs = []
        for i in range(nsec):
            o = pe + 24 + opt + 40 * i
            name = d[o:o + 8].rstrip(b'\0').decode('latin-1')
            vs, va, rs, rp = struct.unpack_from('<IIII', d, o + 8)
            flags, = struct.unpack_from('<I', d, o + 36)
            self.secs.append((name, self.base + va, max(vs, rs), d[rp:rp + rs], flags))
        text = [s for s in self.secs if s[4] & 0x20000000]
        assert len(text) == 1, 'expected one executable section'
        self.text = (text[0][1], text[0][1] + len(text[0][3]))
        self.relocs = set()
        rva, size = struct.unpack_from('<II', d, dirs + 5 * 8)
        blob = self.read(self.base + rva, size)
        o = 0
        while o + 8 <= len(blob):
            page, bsize = struct.unpack_from('<II', blob, o)
            if bsize < 8:
                break
            for k in range(8, bsize, 2):
                e, = struct.unpack_from('<H', blob, o + k)
                if e >> 12 == 3:
                    self.relocs.add(self.base + page + (e & 0xfff))
            o += bsize
        self.iat = {}
        rva, size = struct.unpack_from('<II', d, dirs + 1 * 8)
        o = self.base + rva
        while True:
            oft, _, _, name, ft = struct.unpack('<IIIII', self.read(o, 20))
            if not name:
                break
            k = 0
            while True:
                hint, = struct.unpack('<I', self.read(self.base + (oft or ft) + 4 * k, 4))
                if not hint:
                    break
                if hint & 0x80000000:
                    fn = f'#{hint & 0xffff}'
                else:
                    fn = self.cstr(self.base + hint + 2)
                self.iat[self.base + ft + 4 * k] = fn
                k += 1
            o += 20

    def read(self, va, n):
        for _, a, size, raw, _ in self.secs:
            if a <= va < a + size:
                b = raw[va - a:va - a + n]
                return b + b'\0' * (n - len(b)) if va + n <= a + size else b
        return b''

    def dword(self, va):
        return struct.unpack('<I', self.read(va, 4))[0]

    def cstr(self, va):
        out = b''
        while True:
            c = self.read(va + len(out), 1)
            if not c or c == b'\0':
                return out.decode('latin-1')
            out += c

    def section(self, va):
        for name, a, size, _, _ in self.secs:
            if a <= va < a + size:
                return name
        return None

    def in_text(self, va):
        return self.text[0] <= va < self.text[1]


# ----------------------------------------------------------------------------------- disassembly

class Code:
    def __init__(self, pe):
        self.pe = pe
        self.md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_32)
        self.md.detail = True
        self.cache = {}

    def insn(self, a):
        i = self.cache.get(a, False)
        if i is False:
            i = next(self.md.disasm(self.pe.read(a, 16), a, 1), None) if self.pe.in_text(a) else None
            self.cache[a] = i
        return i

    @staticmethod
    def target(i):
        if len(i.operands) == 1 and i.operands[0].type == X.X86_OP_IMM:
            return i.operands[0].imm & 0xffffffff
        return None

    def mem_addr(self, i, op):
        """The relocated displacement of a memory operand (a global or table address), or None."""
        if op.type == X.X86_OP_MEM and i.disp_offset and (i.address + i.disp_offset) in self.pe.relocs:
            return op.mem.disp & 0xffffffff
        return None

    def imm_addr(self, i):
        """A relocated immediate (an address taken), or None."""
        if i.imm_offset and (i.address + i.imm_offset) in self.pe.relocs:
            for op in i.operands:
                if op.type == X.X86_OP_IMM:
                    return op.imm & 0xffffffff
        return None


def is_nop(i):
    """Watcom alignment fillers: nop, mov r,r, lea r,[r+0]."""
    m, ops = i.mnemonic, i.operands
    if m == 'nop':
        return True
    if m == 'mov' and len(ops) == 2 and all(o.type == X.X86_OP_REG for o in ops) and ops[0].reg == ops[1].reg:
        return True
    if m == 'lea' and ops[1].mem.base == ops[0].reg and not ops[1].mem.index and ops[1].mem.disp == 0:
        return True
    return False


def is_jcc(m):
    return (m.startswith('j') and m != 'jmp') or m.startswith('loop')


# ------------------------------------------------------------------------------ function bodies

class Func:
    __slots__ = ('entry', 'ins', 'calls', 'tails', 'tables', 'ijumps', 'icalls', 'falls', 'bad', 'rets',
                 'noret_calls', 'thunk', 'resolved')

    def __init__(self, entry):
        self.entry = entry
        self.ins = {}          # addr -> insn (the body)
        self.calls = {}        # site -> direct target
        self.tails = {}        # site -> other entry reached by jmp/jcc
        self.tables = {}       # jmp site -> (table addr, n entries, targets)
        self.ijumps = []       # unresolved indirect jmp sites
        self.icalls = []       # indirect call sites
        self.falls = None      # entry this body falls through into, if any
        self.bad = []          # undecodable addresses reached
        self.rets = 0
        self.noret_calls = 0
        self.thunk = None      # import name if the function is `jmp [IAT]`
        self.resolved = {}     # indirect site -> (how, targets)


class Inventory:
    def __init__(self, pe, entries):
        self.pe = pe
        self.code = Code(pe)
        self.entries = set(entries)
        self.noreturn = set()
        self.funcs = {}
        # `pop r` as first instruction: the callee takes its return address (the address of data that
        # follows the call) and returns to its caller's caller, so the call does not come back.
        self.eats_ra = set()
        # addresses that instructions name (a table ends where the next named address starts)
        self.code_refs = {pe.dword(r) for r in pe.relocs if pe.in_text(r)}

    def is_trap(self, e):
        """An int3, or a jmp to one (the first bytes of .text), is not a function."""
        i = self.code.insn(e)
        if i is not None and i.mnemonic == 'jmp' and self.code.target(i) is not None:
            i = self.code.insn(self.code.target(i))
        return i is not None and i.mnemonic == 'int3'

    def update_eats_ra(self):
        self.eats_ra = set()
        for e in self.entries:
            i = self.code.insn(e)
            if i is not None and i.mnemonic == 'pop' and i.operands[0].type == X.X86_OP_REG:
                self.eats_ra.add(e)

    def jump_table(self, f, i):
        """(table, n, targets) for `jmp [reg*4 + T]` or `mov r, [reg*4 + T]; jmp r`, else None."""
        op = i.operands[0] if i.operands else None
        site = i.address
        if op is not None and op.type == X.X86_OP_REG:
            # mov r, [T + idx*4] just before
            r = i.reg_name(op.reg)
            prev = self.prev_insn(f, site, 3)
            mem = None
            for p in prev:
                if p.mnemonic == 'mov' and len(p.operands) == 2 and p.operands[0].type == X.X86_OP_REG \
                        and p.reg_name(p.operands[0].reg) == r and p.operands[1].type == X.X86_OP_MEM:
                    mem = (p, p.operands[1])
                    break
            if mem is None:
                return None
            i, op = mem
        if op is None or op.type != X.X86_OP_MEM:
            return None
        t = self.code.mem_addr(i, op)
        if t is None or not self.pe.section(t):
            return None   # a table in .text (Watcom switches) or in data (a few CRT switches)
        if op.mem.index and op.mem.scale == 4:
            idx = i.reg_name(op.mem.index)
        elif op.mem.base and not op.mem.index:
            idx = None   # index already scaled into the base register: bounded by the relocations
        else:
            return None
        n = None
        for p in self.prev_insn(f, i.address, 6) if idx else ():
            if p.mnemonic == 'cmp' and len(p.operands) == 2 and p.operands[1].type == X.X86_OP_IMM \
                    and NORM.get(p.reg_name(p.operands[0].reg) if p.operands[0].type == X.X86_OP_REG else '') == NORM.get(idx):
                n = p.operands[1].imm + 1
                break
        if n is None:   # bound by the run of relocated dwords that point into .text
            n = 0
            while (t + 4 * n) in self.pe.relocs and self.pe.in_text(self.pe.dword(t + 4 * n)) and n < 1024 \
                    and (n == 0 or (t + 4 * n) not in self.code_refs):
                n += 1
        targets = [self.pe.dword(t + 4 * k) for k in range(n)]
        if not targets or not all((t + 4 * k) in self.pe.relocs and self.pe.in_text(x) for k, x in enumerate(targets)):
            return None
        return t, n, targets

    def prev_insn(self, f, a, n):
        """Up to n instructions of the body that end exactly where the next begins, going back from a."""
        out, cur = [], a
        addrs = sorted(x for x in f.ins if x < a)[-16:]
        by_end = {x + f.ins[x].size: x for x in addrs}
        while len(out) < n and cur in by_end:
            cur = by_end[cur]
            out.append(f.ins[cur])
        return out

    def body(self, entry):
        f = Func(entry)
        code = self.code
        todo = [entry]
        while todo:
            a = todo.pop()
            while True:
                if a in f.ins:
                    break
                if a != entry and a in self.entries:
                    f.falls = a
                    break
                i = code.insn(a)
                if i is None:
                    f.bad.append(a)
                    break
                f.ins[a] = i
                m = i.mnemonic
                if m in ('ret', 'retf', 'hlt', 'int3', 'ud2', 'iretd'):
                    f.rets += m in ('ret', 'retf')
                    break
                if m == 'jmp':
                    t = code.target(i)
                    if t is not None:
                        if t != entry and t in self.entries:
                            f.tails[a] = t
                            break
                        a = t
                        continue
                    if i.operands[0].type == X.X86_OP_MEM and code.mem_addr(i, i.operands[0]) in self.pe.iat \
                            and not i.operands[0].mem.index and not i.operands[0].mem.base:
                        if a == entry:
                            f.thunk = self.pe.iat[code.mem_addr(i, i.operands[0])]
                        f.ijumps.append(a)
                        break
                    jt = self.jump_table(f, i)
                    if jt:
                        f.tables[a] = jt
                        for x in jt[2]:
                            if x != entry and x in self.entries:
                                f.tails[(a, x)] = x   # a switch case that is another entry
                            else:
                                todo.append(x)
                    else:
                        f.ijumps.append(a)
                    break
                if is_jcc(m):
                    t = code.target(i)
                    if t is not None:
                        if t != entry and t in self.entries:
                            f.tails[a] = t
                        else:
                            todo.append(t)
                elif m == 'call':
                    t = code.target(i)
                    if t is None:
                        f.icalls.append(a)
                    else:
                        f.calls[a] = t
                        if t in self.noreturn or t in self.eats_ra:
                            f.noret_calls += 1
                            break
                a += i.size
        return f

    def build(self):
        """Bodies for all entries; direct call targets inside .text become entries too."""
        # An int3 is a trap byte, not a function (the first byte of .text is one)
        self.entries = {e for e in self.entries if not self.is_trap(e)}
        while True:
            self.update_eats_ra()
            self.funcs = {e: self.body(e) for e in sorted(self.entries)}
            new = {t for f in self.funcs.values() for t in f.calls.values()
                   if self.pe.in_text(t) and t not in self.entries}
            if not new:
                return
            self.entries |= new

    def owner_map(self):
        own = {}
        for e, f in self.funcs.items():
            for a, i in f.ins.items():
                for k in range(i.size):
                    own.setdefault(a + k, e)
        return own


# ------------------------------------------------------------------------------- coverage audit

PAD = {0x00, 0x90, 0xcc}


def classify_gaps(inv, own):
    """Every .text byte outside a body, as (start, end, kind, detail). Adds missed entries to inv."""
    pe, code = inv.pe, inv.code
    tables = {}
    for f in inv.funcs.values():
        for site, (t, n, _) in f.tables.items():
            tables[t] = max(tables.get(t, 0), n)
    table_bytes = {}
    for t, n in tables.items():
        for k in range(4 * n):
            table_bytes[t + k] = t
    entries_ptr = {pe.dword(r) for r in pe.relocs}   # every address stored somewhere as a pointer
    text_imm = set()
    text_data = set()   # .text addresses that code reads as data (byte index tables of switches)
    for f in inv.funcs.values():
        for x, i in f.ins.items():
            if i.mnemonic == 'call' and code.target(i) in inv.eats_ra:
                text_data.add(x + i.size)   # data whose address the callee takes
            if i.mnemonic not in ('jmp', 'call'):
                for op in i.operands:
                    t = code.mem_addr(i, op)
                    if t is not None and pe.in_text(t):
                        text_data.add(t)
                t = code.imm_addr(i)
                if t is not None and pe.in_text(t) and t not in inv.entries:
                    text_imm.add(t)   # code (a callback) or a constant list (mov edi, T; repne scasb)
    gaps, a, end = [], pe.text[0], pe.text[1]
    while a < end:
        if a in own:
            a += 1
            continue
        b = a
        while b < end and b not in own:
            b += 1
        gaps.append((a, b))
        a = b
    out, missed = [], []
    for g0, g1 in gaps:
        a = g0
        while a < g1:
            if a in own:   # taken by a body found earlier in this gap
                a += 1
                continue
            if a in table_bytes:
                b = a
                while b < g1 and table_bytes.get(b) == table_bytes[a]:
                    b += 1
                out.append((a, b, 'jump_table', f'{(b - a) // 4} entries, table 0x{table_bytes[a]:06x}'))
                a = b
                continue
            if a in pe.relocs:
                b = a
                while b < g1 and b in pe.relocs and b not in table_bytes:
                    b += 4
                vals = [pe.dword(x) for x in range(a, b, 4)]
                fn = sum(v in inv.entries for v in vals)
                kind = 'pointer_table' if fn == len(vals) else 'jump_table_unref' if all(v in own for v in vals) else 'pointers'
                out.append((a, b, kind, f'{len(vals)} relocated dwords, {fn} function entries'))
                a = b
                continue
            if a in text_data:
                b = a + 1
                while b < g1 and b not in pe.relocs and b not in table_bytes and b not in own:
                    b += 1
                out.append((a, b, 'data', 'read by code (byte table, constants)'))
                a = b
                continue
            byte = pe.read(a, 1)[0]
            if byte in PAD:
                b = a
                while b < g1 and pe.read(b, 1)[0] in PAD and b not in pe.relocs:
                    b += 1
                out.append((a, b, 'padding', 'bytes 00/90/cc'))
                a = b
                continue
            # string?
            b = a
            while b < g1 and 0x20 <= pe.read(b, 1)[0] < 0x7f:
                b += 1
            if b - a >= 4 and (b == g1 or pe.read(b, 1)[0] == 0):
                out.append((a, min(b + 1, g1), 'string', f'{b - a} chars'))
                a = min(b + 1, g1)
                continue
            i = code.insn(a)
            if i is not None and is_nop(i) and not any((a + k) in pe.relocs for k in range(i.size)):
                b = a
                while b < g1 and (j := code.insn(b)) is not None and is_nop(j) and b + j.size <= g1:
                    b += j.size
                out.append((a, b, 'padding', 'alignment no-ops'))
                a = b
                continue
            # code? decode linearly to a ret/jmp without crossing relocated table dwords
            b, ok = a, False
            while b < g1:
                i = code.insn(b)
                if i is None or any((b + k) in table_bytes for k in range(i.size)):
                    break
                b += i.size
                # ends in ret/jmp, or runs into code of a known body at one of its instructions
                if i.mnemonic in ('ret', 'jmp') or (b == g1 and b in own and b in inv.funcs.get(own[b], Func(0)).ins):
                    ok = True
                    break
            j = code.insn(a)
            if ok and j.mnemonic == 'jmp' and b == a + j.size and pe.read(code.target(j) or 0, 1) == b'\xcc':
                out.append((a, b, 'padding', 'jump to an int3 trap'))
                a = b
                continue
            if ok and b <= g1:
                # Only the first code of a gap becomes an entry in one round: its body then takes the
                # rest (switch cases, tables), so a case label is never made a function.
                # The new body takes the rest it reaches (switch cases, tables), so a case label
                # further on is never made a function of its own.
                missed.append(a)
                inv.entries.add(a)
                fb = inv.body(a)
                for x, ins in fb.ins.items():
                    for k in range(ins.size):
                        own.setdefault(x + k, a)
                for site, (t, n, _) in fb.tables.items():
                    for k in range(4 * n):
                        table_bytes.setdefault(t + k, t)
                out.append((a, b, 'code', 'address taken' if a in entries_ptr else 'unreferenced'))
                continue
            b = a + 1
            while b < g1 and b not in pe.relocs and not (pe.read(b, 1)[0] in PAD and pe.read(b - 1, 1)[0] in PAD):
                b += 1
            if a in text_imm:
                b = a + 1
                while b < g1 and b not in pe.relocs and b not in table_bytes and b not in own:
                    b += 1
                out.append((a, b, 'data', 'address taken by code, not code'))
                a = b
                continue
            out.append((a, b, 'unexplained', ''))
            a = b
    return out, missed


# ----------------------------------------------------------------------------------- register ABI

class Summary:
    __slots__ = ('inputs', 'clob', 'pop', 'noreturn', 'notes', 'passin', 'passout', 'uses_out')

    def __init__(self):
        self.inputs = frozenset()   # 'eax'.., 'stackN'
        self.clob = frozenset()     # registers not holding their entry value at some ret
        self.pop = 0
        self.noreturn = False
        self.notes = frozenset()
        self.passout = frozenset()  # (callee, callee reg, our reg): callee's value returned by us
        self.uses_out = frozenset()  # (callee, reg): post-call value used by us

    def key(self):
        return (self.inputs, self.clob, self.pop, self.noreturn, self.notes, self.passout, self.uses_out)


def sp_tag(t):
    return isinstance(t, tuple) and t[0] == 'p'


class State:
    __slots__ = ('regs', 'sp', 'slots', 'pend')

    def __init__(self, regs, sp, slots, pend=0):
        self.regs, self.sp, self.slots, self.pend = regs, sp, slots, pend

    def copy(self):
        return State(dict(self.regs), self.sp, dict(self.slots), self.pend)

    def slot(self, off):
        if off in self.slots:
            return self.slots[off]
        if off >= 4 and off % 4 == 0:
            return frozenset({('o', f'stack{(off - 4) // 4}')})
        return frozenset({UNKNOWN})

    def join(self, o):
        regs = {r: self.regs[r] | o.regs[r] for r in self.regs}
        if self.sp != o.sp:
            return State(regs, None, {}, self.pend)
        slots = {}
        for k in set(self.slots) | set(o.slots):
            slots[k] = self.slot(k) | o.slot(k)
        return State(regs, self.sp, slots, min(self.pend, o.pend))

    def same(self, o):
        return self.sp == o.sp and self.regs == o.regs and self.slots == o.slots


def cap(tags):
    """Keep tag sets small: many distinct constants or stack addresses collapse to unknown."""
    if len(tags) > 6:
        return frozenset(t for t in tags if not (isinstance(t, tuple) and t[0] in ('k', 'p'))) | {UNKNOWN}
    return tags


def caller_cleans(code, call, n):
    """True if the straight-line code after `call` removes n argument bytes (`add esp, n`) before
    touching the stack otherwise: the callee is cdecl and pops nothing."""
    if not n:
        return True
    a = call.address + call.size
    for _ in range(8):
        i = code.insn(a)
        if i is None or i.mnemonic in ('call', 'ret', 'jmp', 'push', 'pop') or is_jcc(i.mnemonic):
            return False
        if i.mnemonic == 'add' and i.op_str.startswith('esp, ') and i.operands[1].type == X.X86_OP_IMM:
            return i.operands[1].imm == n
        if 'esp' in i.op_str:
            return False
        a += i.size
    return False


def import_pops(inv):
    """Stack bytes each Win32 import pops, by majority over its call sites: the pushes in the
    call's basic block (stdcall), or 0 when the caller cleans up right after (cdecl).
    Keys: IAT address, and the entry of each `jmp [IAT]` thunk."""
    code, pe = inv.code, inv.pe
    thunk_iat = {}
    for e, f in inv.funcs.items():
        if f.thunk:
            i = code.insn(e)
            thunk_iat[e] = code.mem_addr(i, i.operands[0])
    votes = collections.defaultdict(collections.Counter)
    for f in inv.funcs.values():
        starts = {f.entry}
        for a, i in f.ins.items():
            if i.mnemonic in ('jmp', 'call', 'ret') or is_jcc(i.mnemonic):
                starts.add(a + i.size)
                t = code.target(i)
                if t is not None and i.mnemonic != 'call':
                    starts.add(t)
        for site in f.tables:
            starts |= set(f.tables[site][2])
        by_end = {a + i.size: a for a, i in f.ins.items()}
        for a, i in f.ins.items():
            if i.mnemonic != 'call':
                continue
            t = code.target(i)
            key = thunk_iat.get(t) if t is not None else None
            if t is None and i.operands[0].type == X.X86_OP_MEM and not i.operands[0].mem.base \
                    and not i.operands[0].mem.index:
                g = code.mem_addr(i, i.operands[0])
                key = g if g in pe.iat else None
            if key is None:
                continue
            n, cur = 0, a
            while cur not in starts and cur in by_end:
                cur = by_end[cur]
                p = f.ins[cur]
                if p.mnemonic == 'call':
                    break
                if p.mnemonic == 'push':
                    n += 4
                elif p.mnemonic == 'pop':
                    n -= 4
            if n > 0 and caller_cleans(code, i, n):
                n = 0
            votes[key][max(n, 0)] += 1
    out = {k: c.most_common(1)[0][0] for k, c in votes.items()}
    for t, g in thunk_iat.items():
        if g in out:
            out[t] = out[g]
    return out


class ABI:
    def __init__(self, inv):
        self.inv = inv
        self.code = inv.code
        self.pe = inv.pe
        self.sum = {e: Summary() for e in inv.funcs}
        self.table_of = {}   # site -> targets, for resolved indirect calls (set by caller)
        self.untracked_at = {}
        self.import_pop = import_pops(inv)

    def callee_sum(self, t):
        return self.sum.get(t)

    # One instruction. Returns successors [(addr, state)] or [] for an exit.
    def analyse(self, entry):
        code, pe = self.code, self.pe
        uses, uses_out, passout, notes = set(), set(), set(), set()
        clob, pops, rets = set(), set(), 0
        init = State({r: frozenset({('o', r)}) for r in REGS}, 0, {})
        states = {entry: init}
        work = [entry]
        visits = collections.Counter()

        untracked_at = []

        def untracked(at):
            notes.add('stack-untracked')
            untracked_at.append(at)

        def use(tags):
            for t in tags:
                if isinstance(t, tuple):
                    if t[0] == 'o':
                        uses.add(t[1])
                    elif t[0] == 'c':
                        uses_out.add((t[1], t[2]))

        def mem_slot(st, i, op):
            """Stack slot offset addressed by a memory operand, or None."""
            if op.type != X.X86_OP_MEM or op.mem.index:
                return None
            base = i.reg_name(op.mem.base) if op.mem.base else None
            if base == 'esp':
                return None if st.sp is None else st.sp + op.mem.disp
            if base in REGS:
                v = st.regs[base]
                if len(v) == 1:
                    t = next(iter(v))
                    if sp_tag(t):
                        return t[1] + op.mem.disp
            return None

        def read_operand(st, i, op):
            if op.type == X.X86_OP_REG:
                r = NORM.get(i.reg_name(op.reg))
                if r is None or r == 'esp':
                    return frozenset({UNKNOWN})
                v = st.regs[r]
                if i.reg_name(op.reg) != r:   # partial register
                    use(v)
                    return frozenset({UNKNOWN})
                return v
            if op.type == X.X86_OP_IMM:
                return frozenset({('k', op.imm & 0xffffffff)})
            if op.type == X.X86_OP_MEM:
                for rr in (op.mem.base, op.mem.index):
                    if rr:
                        n = NORM.get(i.reg_name(rr))
                        if n and n != 'esp':
                            # an address computed from a register is a use, except the stack frame
                            v = st.regs[n]
                            if not all(sp_tag(t) for t in v):
                                use(v)
                s = mem_slot(st, i, op)
                if s is not None and op.size == 4:
                    return st.slot(s)
                if s is not None:
                    use(st.slot(s))
                return frozenset({UNKNOWN})
            return frozenset({UNKNOWN})

        written = set()
        saved = set()   # registers pushed at the entry, before any other instruction
        a0 = entry
        while (i0 := code.insn(a0)) is not None and i0.mnemonic == 'push' and i0.op_str in REGS:
            saved.add(i0.op_str)
            a0 += i0.size

        def write_reg(st, r, v):
            st.regs[r] = cap(v)
            written.add(r)

        def push(st, v):
            if st.sp is not None:
                st.sp -= 4
                st.slots[st.sp] = v

        def pop(st):
            if st.sp is None:
                return frozenset({UNKNOWN})
            v = st.slot(st.sp)
            st.slots.pop(st.sp, None)
            st.sp += 4
            return v

        def drop_below(st):
            if st.sp is not None:
                for k in [k for k in st.slots if k < st.sp]:
                    del st.slots[k]

        def call_effect(st, i, targets, site):
            """Apply a call (direct, resolved indirect or unknown) to st. Returns False if no return."""
            sums = [self.sum[t] for t in targets if t in self.sum and not self.inv.funcs[t].thunk]
            imports = [t for t in targets if t not in self.sum or self.inv.funcs[t].thunk]
            if targets and all(s.noreturn for s in sums) and not imports and sums:
                for s in sums:
                    for x in s.inputs:
                        if x in REGS:
                            use(st.regs[x])
                return False
            ins_, clob_, pop_ = set(), set(), set()
            for s in sums:
                if s.noreturn:
                    continue
                ins_ |= s.inputs
                clob_ |= s.clob
                pop_.add(s.pop)
            if imports or not targets:
                clob_ |= STD_CLOBBER
                # stdcall: the callee pops what was pushed for it; cdecl callers clean up right after
                keys = [t[1] if isinstance(t, tuple) else t for t in imports]
                known = {self.import_pop[k] for k in keys if k in self.import_pop}
                if imports and len(known) == 1 and all(k in self.import_pop for k in keys):
                    n = known.pop()
                else:
                    n = st.pend if caller_cleans(code, i, st.pend) is False else 0
                pop_.add(n)
                for k in range(n // 4):
                    if st.sp is not None:
                        use(st.slot(st.sp + 4 * k))
                notes.add('unknown-callee' if not targets else 'import')
            for x in ins_:
                if x in REGS:
                    use(st.regs[x])
                elif x.startswith('stack') and st.sp is not None:
                    use(st.slot(st.sp + 4 * int(x[5:])))
            for r in clob_:
                if r in REGS:
                    st.regs[r] = frozenset({('c', t, r) for t in targets if t in self.sum} or {UNKNOWN}) \
                        if r != 'esp' else st.regs[r]
                    written.add(r)
            if len(pop_) != 1:
                untracked(i.address)
                st.sp = None
                st.slots = {}
            elif st.sp is not None:
                st.sp += pop_.pop()
            drop_below(st)
            return True

        while work:
            a = work.pop()
            visits[a] += 1
            if visits[a] > 200:   # no fixed point in reasonable time: give up on this path
                untracked(a)
                continue
            st = states[a].copy()
            if entry == TRACE:
                print(hex(a), st.sp, st.pend, code.insn(a).mnemonic, code.insn(a).op_str, file=sys.stderr)
            i = code.insn(a)
            if i is None:
                notes.add('bad-code')
                continue
            m = i.mnemonic
            succ = []
            ops = i.operands
            nxt = a + i.size
            r_read, r_write = i.regs_access()
            rd = {NORM[i.reg_name(x)] for x in r_read if i.reg_name(x) in NORM} - {'esp'}
            wr = {NORM[i.reg_name(x)] for x in r_write if i.reg_name(x) in NORM}
            special = True
            if m == 'push' and len(ops) == 1:
                v = read_operand(st, i, ops[0])
                push(st, v)
                if not entry <= a < a0:   # the register saves at the entry are not arguments
                    st.pend += 4
            elif m == 'pop' and len(ops) == 1 and ops[0].type == X.X86_OP_REG and NORM.get(i.reg_name(ops[0].reg)) == i.reg_name(ops[0].reg):
                r = i.reg_name(ops[0].reg)
                v = pop(st)
                st.pend = max(0, st.pend - 4)
                if r == 'esp':
                    st.sp = None
                else:
                    write_reg(st, r, v)
            elif m == 'pop' and len(ops) == 1 and (ops[0].size == 4 or ops[0].type == X.X86_OP_REG) and not (
                    ops[0].type == X.X86_OP_REG and NORM.get(i.reg_name(ops[0].reg))):
                # pop of a segment register or into memory
                if ops[0].type == X.X86_OP_MEM:
                    read_operand(st, i, ops[0])
                use(pop(st))
                st.pend = max(0, st.pend - 4)
            elif m in ('pushal', 'pushad'):
                sp0 = st.sp
                for r in ('eax', 'ecx', 'edx', 'ebx', 'esp', 'ebp', 'esi', 'edi'):
                    push(st, frozenset({('p', sp0)}) if r == 'esp' and sp0 is not None else
                         st.regs.get(r, frozenset({UNKNOWN})))
            elif m in ('popal', 'popad'):
                for r in ('edi', 'esi', 'ebp', 'esp', 'ebx', 'edx', 'ecx', 'eax'):
                    v = pop(st)
                    if r != 'esp':
                        write_reg(st, r, v)
            elif m == 'mov' and len(ops) == 2 and ops[0].type == X.X86_OP_REG and ops[0].size == 4:
                r = i.reg_name(ops[0].reg)
                if r == 'esp':
                    v = read_operand(st, i, ops[1])
                    t = next(iter(v)) if len(v) == 1 else None
                    st.sp = t[1] if t is not None and sp_tag(t) else None
                    if st.sp is None:
                        untracked(i.address)
                        st.slots = {}
                    drop_below(st)
                elif ops[1].type == X.X86_OP_REG and i.reg_name(ops[1].reg) == 'esp':
                    write_reg(st, r, frozenset({('p', st.sp)}) if st.sp is not None else frozenset({UNKNOWN}))
                else:
                    write_reg(st, r, read_operand(st, i, ops[1]))
            elif m == 'mov' and len(ops) == 2 and ops[0].type == X.X86_OP_MEM:
                s = mem_slot(st, i, ops[0])
                v = read_operand(st, i, ops[1])
                for rr in (ops[0].mem.base, ops[0].mem.index):
                    if rr:
                        n = NORM.get(i.reg_name(rr))
                        if n and n != 'esp' and not all(sp_tag(t) for t in st.regs[n]):
                            use(st.regs[n])
                if s is not None:
                    if ops[0].size == 4:
                        st.slots[s] = v
                    else:
                        use(v)
                        st.slots[s] = frozenset({UNKNOWN})
                else:
                    use(v)   # stored to memory: the value is consumed
            elif m == 'xchg' and len(ops) == 2 and all(o.type == X.X86_OP_REG and o.size == 4 for o in ops):
                r1, r2 = i.reg_name(ops[0].reg), i.reg_name(ops[1].reg)
                if 'esp' in (r1, r2):
                    special = False
                else:
                    st.regs[r1], st.regs[r2] = st.regs[r2], st.regs[r1]
                    written.update((r1, r2))
            elif m in ('xor', 'sub', 'sbb') and len(ops) == 2 and ops[0].type == X.X86_OP_REG and \
                    ops[1].type == X.X86_OP_REG and ops[0].reg == ops[1].reg and m != 'sbb':
                r = NORM[i.reg_name(ops[0].reg)]
                if i.reg_name(ops[0].reg) == r:
                    write_reg(st, r, frozenset({('k', 0)}))
                else:
                    write_reg(st, r, st.regs[r] | {UNKNOWN} if False else frozenset({UNKNOWN}))
            elif m == 'lea' and ops[0].type == X.X86_OP_REG and ops[0].size == 4:
                r = i.reg_name(ops[0].reg)
                mo = ops[1]
                base = i.reg_name(mo.mem.base) if mo.mem.base else None
                off = None
                if not mo.mem.index:
                    if base == 'esp' and st.sp is not None:
                        off = st.sp + mo.mem.disp
                    elif base in REGS and len(st.regs[base]) == 1 and sp_tag(next(iter(st.regs[base]))):
                        off = next(iter(st.regs[base]))[1] + mo.mem.disp
                if r == 'esp':
                    st.sp = off
                    if off is None:
                        untracked(i.address)
                        st.slots = {}
                    drop_below(st)
                elif off is not None:
                    write_reg(st, r, frozenset({('p', off)}))
                else:
                    read_operand(st, i, mo)
                    write_reg(st, r, frozenset({UNKNOWN}))
            elif m in ('add', 'sub') and len(ops) == 2 and ops[0].type == X.X86_OP_REG and i.reg_name(ops[0].reg) == 'esp':
                v = read_operand(st, i, ops[1])
                k = next(iter(v)) if len(v) == 1 else None
                if st.sp is not None and isinstance(k, tuple) and k[0] == 'k':
                    st.sp += (k[1] if m == 'add' else -k[1])
                    if m == 'add':
                        st.pend = max(0, st.pend - k[1])
                    st.sp = ((st.sp + 0x80000000) & 0xffffffff) - 0x80000000
                else:
                    untracked(i.address)
                    st.sp = None
                    st.slots = {}
                drop_below(st)
            elif m == 'leave':
                v = st.regs['ebp']
                t = next(iter(v)) if len(v) == 1 else None
                st.sp = t[1] if t is not None and sp_tag(t) else None
                if st.sp is None:
                    st.slots = {}
                drop_below(st)
                write_reg(st, 'ebp', pop(st))
            elif m == 'call' and code.target(i) in self.inv.eats_ra:
                # the callee pops our pushed address into a register and returns for us
                r = code.insn(code.target(i)).op_str
                if r in REGS:
                    st.regs[r] = frozenset({UNKNOWN})
                rets += 1
                pops.add(0)
                for r in REGS:
                    if st.regs[r] != frozenset({('o', r)}):
                        clob.add(r)
                continue
            elif m == 'call':
                t = code.target(i)
                if t is not None:
                    targets = [t]
                else:
                    targets = self.table_of.get(a, [])
                    if not targets and ops[0].type == X.X86_OP_MEM:
                        g = code.mem_addr(i, ops[0])
                        if g in pe.iat and not ops[0].mem.base and not ops[0].mem.index:
                            targets = [('imp', g)]
                    read_operand(st, i, ops[0])
                if call_effect(st, i, targets, a):
                    succ.append(nxt)
                st.pend = 0
            elif m in ('ret', 'retf'):
                rets += 1
                n = ops[0].imm if ops else 0
                pops.add(n)
                if st.sp is None:
                    # stack depth lost: assume the registers saved at the entry come back
                    untracked(i.address)
                    notes.add('abi-approx')
                    clob.update(r for r in REGS if st.regs[r] != frozenset({('o', r)})
                                and (r in written - saved or r == 'eax' and r in written))
                else:
                    if st.sp != 0:
                        notes.add(f'unbalanced-ret')
                    for r in REGS:
                        if st.regs[r] != frozenset({('o', r)}):
                            clob.add(r)
                            for t in st.regs[r]:
                                if isinstance(t, tuple) and t[0] == 'o' and t[1] != r:
                                    uses.add(t[1])
                                if isinstance(t, tuple) and t[0] == 'c':
                                    passout.add((t[1], t[2], r))
                continue
            else:
                special = False
            if not special:
                # generic: operands read are uses; written registers become unknown
                if m in ('hlt', 'int3', 'ud2', 'iretd'):
                    continue
                for op in ops:
                    if op.access & capstone.CS_AC_READ or op.type == X.X86_OP_MEM:
                        if op.type == X.X86_OP_MEM:
                            read_operand(st, i, op)
                            s = mem_slot(st, i, op)
                            if s is not None and op.access & capstone.CS_AC_READ:
                                use(st.slot(s))
                            if s is not None and op.access & capstone.CS_AC_WRITE:
                                st.slots[s] = frozenset({UNKNOWN})
                implicit = rd - {NORM.get(i.reg_name(o.reg)) for o in ops if o.type == X.X86_OP_REG
                                 and not o.access & capstone.CS_AC_READ}
                for r in rd:
                    if r in REGS:
                        use(st.regs[r])
                for r in wr:
                    if r == 'esp':
                        if m not in ('jmp',) and not is_jcc(m):
                            untracked(i.address)
                            st.sp = None
                            st.slots = {}
                    elif r in REGS:
                        cond = m.startswith('cmov') or m.startswith('set')
                        write_reg(st, r, (st.regs[r] | {UNKNOWN}) if cond else frozenset({UNKNOWN}))
                if m == 'jmp':
                    t = code.target(i)
                    f = self.inv.funcs.get(entry)
                    if t is not None:
                        succ.append(t)
                    else:
                        jt = None
                        for ff in self.owners.get(a, ()):
                            jt = self.inv.funcs[ff].tables.get(a) or jt
                        if jt:
                            succ.extend(sorted(set(jt[2])))
                        else:
                            # indirect jump out (import tail or unknown): treat like call + ret
                            targets = self.table_of.get(a, [])
                            g = code.mem_addr(i, ops[0]) if ops[0].type == X.X86_OP_MEM else None
                            if not targets:
                                notes.add('indirect-jmp' if g not in pe.iat else 'import')
                            if st.sp is not None:
                                st.sp += 4
                            ok = call_effect(st, i, [x for x in targets if not isinstance(x, tuple)], a)
                            if ok:
                                rets += 1
                                n = 0
                                if st.sp is not None:
                                    n = 0
                                    st.sp -= 4
                                for r in REGS:
                                    if st.regs[r] != frozenset({('o', r)}):
                                        clob.add(r)
                                        for t2 in st.regs[r]:
                                            if isinstance(t2, tuple) and t2[0] == 'c':
                                                passout.add((t2[1], t2[2], r))
                elif is_jcc(m):
                    t = code.target(i)
                    if t is not None:
                        succ.append(t)
                    succ.append(nxt)
                else:
                    succ.append(nxt)
            elif m not in ('call',):
                succ.append(nxt)
            if m == 'jmp' or is_jcc(m):
                st.pend = 0   # arguments for a call are pushed in the call's own basic block
            for s in succ:
                ns = st
                if s not in states:
                    states[s] = ns.copy()
                    work.append(s)
                else:
                    if states[s].sp != ns.sp and states[s].sp is not None and ns.sp is not None:
                        untracked(-s)   # two paths reach s with different stack depths
                    j = states[s].join(ns)
                    if not j.same(states[s]):
                        states[s] = j
                        work.append(s)
        out = Summary()
        out.inputs = frozenset(uses)
        out.clob = frozenset(clob)
        out.noreturn = rets == 0
        out.pop = max(pops) if pops else 0
        if len(pops) > 1:
            notes.add('several-ret-n')
        out.notes = frozenset(notes)
        out.passout = frozenset(passout)
        out.uses_out = frozenset(uses_out)
        self.untracked_at[entry] = untracked_at[:3]
        return out

    def deps(self, e):
        f = self.inv.funcs[e]
        out = set(f.calls.values()) | set(f.tails.values())
        for s in f.icalls + f.ijumps:
            out |= {t for t in self.table_of.get(s, []) if not isinstance(t, tuple)}
        return out

    def solve(self):
        self.owners = collections.defaultdict(list)
        for e, f in self.inv.funcs.items():
            for a in f.tables:
                self.owners[a].append(e)
        callers = collections.defaultdict(set)
        for e, f in self.inv.funcs.items():
            for t in f.calls.values():
                callers[t].add(e)
            for t in f.tails.values():
                callers[t].add(e)
            for s in f.icalls + f.ijumps:
                for t in self.table_of.get(s, []):
                    if not isinstance(t, tuple):
                        callers[t].add(e)
        # Callees first (post-order of the call graph), so most callers see final summaries.
        order, seen = [], set()
        for root in sorted(self.inv.funcs):
            stack = [(root, iter(sorted(self.deps(root))))]
            if root in seen:
                continue
            seen.add(root)
            while stack:
                node, it = stack[-1]
                nxt = next(it, None)
                if nxt is None:
                    stack.pop()
                    order.append(node)
                elif nxt not in seen and nxt in self.inv.funcs:
                    seen.add(nxt)
                    stack.append((nxt, iter(sorted(self.deps(nxt)))))
        work = collections.deque(order)
        queued = set(order)
        runs = collections.Counter()
        n = 0
        while work:
            e = work.popleft()
            queued.discard(e)
            if self.inv.funcs[e].thunk:
                s = Summary()
                s.clob = STD_CLOBBER
                s.notes = frozenset({'import'})
                self.sum[e] = s
                continue
            s = self.analyse(e)
            n += 1
            runs[e] += 1
            if s.key() != self.sum[e].key():
                self.sum[e] = s
                if runs[e] >= 25:   # no fixed point: keep the last result and say so
                    s.notes = s.notes | {'abi-approx'}
                    continue
                for c in callers[e]:
                    if c not in queued:
                        work.append(c)
                        queued.add(c)
        # outputs: post-call values used by a caller, directly or through its own outputs
        used = collections.defaultdict(set)
        for e, s in self.sum.items():
            for t, r in s.uses_out:
                used[t].add(r)
        changed = True
        while changed:
            changed = False
            for e, s in self.sum.items():
                for t, r, mine in s.passout:
                    if mine in used[e] and r not in used[t]:
                        used[t].add(r)
                        changed = True
        self.used = used
        return n


# ------------------------------------------------------------------------------------------ main

def parse_args(argv):
    pos = [a for a in argv if not a.startswith('--')]
    opt = dict(a[2:].split('=', 1) if '=' in a else (a[2:], '1') for a in argv if a.startswith('--'))
    return pos, opt


def hx(a):
    return f'0x{a:06x}'


def ranges_of(addrs_sizes):
    spans = sorted(addrs_sizes)
    out = []
    for a, n in spans:
        if out and a <= out[-1][1]:
            out[-1][1] = max(out[-1][1], a + n)
        else:
            out.append([a, a + n])
    return out


def main():
    pos, opt = parse_args(sys.argv[1:])
    if len(pos) != 2:
        sys.exit(__doc__)
    pe = PE(pos[0])
    gj = json.load(open(pos[1]))
    gfun = {int(f['entry'], 16): f for f in gj['functions'] if pe.in_text(int(f['entry'], 16))}
    report = []

    def say(*a):
        report.append(' '.join(str(x) for x in a))

    inv = Inventory(pe, gfun)
    merged_all = set()
    # Iterate: bodies, gaps -> missed entries, noreturn callees -> shorter bodies.
    for rnd in range(30):
        inv.build()
        own = inv.owner_map()
        gaps, missed = classify_gaps(inv, own)
        nr = inv.noreturn | no_return(inv)
        merged = mis_split(inv, set(gfun))
        changed = bool(missed) or nr != inv.noreturn or bool(merged)
        inv.entries -= merged
        merged_all |= merged
        inv.entries |= set(missed)
        inv.noreturn = nr
        say(f"round {rnd} missed {' '.join(hex(x) for x in missed[:6])}")
        say(f'round {rnd}: {len(inv.entries)} entries, {len(missed)} missed, {len(nr)} noreturn, '
            f'{len(merged)} merged')
        if not changed:
            break
    abi = ABI(inv)
    resolve_indirect(inv, abi, own)
    resolve_script(inv, abi, pos[0])
    say(f'abi: {abi.solve()} function analyses')
    extra = sorted(e for e in inv.entries if e not in gfun)
    if 'extra' in opt:
        with open(opt['extra'], 'w') as f:
            f.writelines(hx(e) + '\n' for e in extra)
    try:
        write_outputs(pe, inv, abi, gfun, gaps, own, extra, opt, say)
    finally:
        text = '\n'.join(report) + '\n'
        if 'report' in opt:
            open(opt['report'], 'w').write(text)
    sys.stdout.write(text if 'verbose' in opt else '\n'.join(report[-12:]) + '\n')


def mis_split(inv, ghidra):
    """Entries that are only the continuation of the function before them: reached by falling
    through, never called, never jumped to from another function and never stored as a pointer."""
    slots = {t + 4 * k for f in inv.funcs.values() for t, n, _ in f.tables.values() for k in range(n)}
    ptr = {inv.pe.dword(r) for r in inv.pe.relocs if r not in slots}
    called, jumped = set(), collections.defaultdict(set)
    for e, f in inv.funcs.items():
        called |= set(f.calls.values())
        for t in f.tails.values():
            jumped[t].add(e)
    out = set()
    for e, f in inv.funcs.items():
        # fall-through continuations, and switch cases that Ghidra made into functions
        cands = ([f.falls] if f.falls else []) + [t for k, t in f.tails.items() if isinstance(k, tuple)]
        for t in cands:
            if t not in called and t not in ptr and jumped[t] <= {e} and t not in out and e not in out:
                out.add(t)
    return out


def no_return(inv):
    """Functions from which no path reaches a ret (directly, by a tail jump or an indirect jump)."""
    returns = set()
    changed = True
    while changed:
        changed = False
        for e, f in inv.funcs.items():
            if e in returns:
                continue
            if f.rets or f.ijumps or f.thunk or f.bad or any(t in returns or t not in inv.funcs
                                                              for t in list(f.tails.values()) + [f.falls] if t):
                returns.add(e)
                changed = True
    return set(inv.funcs) - returns


def resolve_indirect(inv, abi, own):
    """Indirect call and jmp sites -> targets, from relocated function-pointer tables and stores."""
    pe, code = inv.pe, inv.code
    ptr_at = {}   # data address -> function stored there (initialised data)
    for r in pe.relocs:
        if not pe.in_text(r):
            v = pe.dword(r)
            if v in inv.entries:
                ptr_at[r] = v
    stores = collections.defaultdict(set)   # global -> functions stored there by code
    for f in inv.funcs.values():
        for a, i in f.ins.items():
            if i.mnemonic == 'mov' and len(i.operands) == 2 and i.operands[0].type == X.X86_OP_MEM:
                v = code.imm_addr(i)
                g = code.mem_addr(i, i.operands[0])
                if v in inv.entries and g is not None and not i.operands[0].mem.base and not i.operands[0].mem.index:
                    stores[g].add(v)
    inv.ptr_at, inv.ptr_stores = ptr_at, stores

    def table(t):
        out, k = [], 0
        while (t + 4 * k) in ptr_at:
            out.append(ptr_at[t + 4 * k])
            k += 1
        return out
    for f in inv.funcs.values():
        for s in f.icalls + f.ijumps:
            i = f.ins[s]
            op = i.operands[0]
            tg, how = [], '?'
            if op.type == X.X86_OP_MEM:
                g = code.mem_addr(i, op)
                if g in pe.iat and not op.mem.base and not op.mem.index:
                    continue
                if g is not None and not op.mem.base and not op.mem.index:
                    tg = sorted(set([ptr_at[g]] if g in ptr_at else []) | stores.get(g, set()))
                    how = f'ptr={hx(g)}'
                elif g is not None and op.mem.index and op.mem.scale == 4:
                    tg = table(g)
                    how = f'table={hx(g)}'
            elif op.type == X.X86_OP_REG:
                r = i.reg_name(op.reg)
                prev = inv.prev_insn(f, s, 4)
                for p in prev:
                    if p.mnemonic == 'mov' and len(p.operands) == 2 and p.operands[0].type == X.X86_OP_REG \
                            and p.reg_name(p.operands[0].reg) == r:
                        po = p.operands[1]
                        g = code.mem_addr(p, po) if po.type == X.X86_OP_MEM else None
                        if g is not None and po.mem.index and po.mem.scale == 4 and not po.mem.base:
                            tg, how = table(g), f'table={hx(g)}'
                        elif g is not None and not po.mem.index and not po.mem.base:
                            tg = sorted(set([ptr_at[g]] if g in ptr_at else []) | stores.get(g, set()))
                            how = f'ptr={hx(g)}'
                        break
                    if r in {NORM.get(p.reg_name(x)) for x in p.regs_access()[1]}:
                        break
            if tg:
                abi.table_of[s] = tg
            f_ind = getattr(f, 'resolved', None)
            if f_ind is None:
                f.resolved = f_ind = {}
            f_ind[s] = (how, tg)


def resolve_script(inv, abi, exe):
    """The functions the AI script calls: named in RISING.RUL, addressed by RISING.SBL, nowhere in the
    exe (P4-AUDIT: without this P2-02 took them and what they call for dead code)."""
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'script_nodes.py')
    spec = importlib.util.spec_from_file_location('script_nodes', path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    steps = sorted(mod.steps(exe))
    missing = [hx(t) for t in steps if t not in inv.funcs]
    if missing:
        sys.exit(f'AI script functions that are no inventory entry: {" ".join(missing)}')
    f = next(f for f in inv.funcs.values() if mod.CALL_SITE in f.ins)
    if not hasattr(f, 'resolved'):
        f.resolved = {}
    f.resolved[mod.CALL_SITE] = ('script', steps)
    abi.table_of[mod.CALL_SITE] = steps


def write_outputs(pe, inv, abi, gfun, gaps, own, extra, opt, say):
    keep = {}
    if 'keep' in opt and os.path.exists(opt['keep']):
        for row in csv.DictReader(open(opt['keep'])):
            keep[int(row['addr'], 16)] = row
    funcs = inv.funcs
    entries = sorted(funcs)
    thunks = {e for e, f in funcs.items() if f.thunk}
    # callers
    callers = collections.defaultdict(set)
    for e, f in funcs.items():
        for t in list(f.calls.values()) + list(f.tails.values()):
            callers[t].add(e)
        for s, (how, tg) in getattr(f, 'resolved', {}).items():
            for t in tg:
                callers[t].add(e)
    # reachability: from the program entry and every function whose address is stored somewhere
    ptr_vals = {pe.dword(r) for r in pe.relocs}
    roots = {e for e in entries if e in ptr_vals or e == pe.entry}
    reach, todo = set(), list(roots)
    while todo:
        e = todo.pop()
        if e in reach or e not in funcs:
            continue
        reach.add(e)
        f = funcs[e]
        todo += list(f.calls.values()) + list(f.tails.values()) + ([f.falls] if f.falls else [])
        for how, tg in f.resolved.values():
            todo += tg
    say(f'statically unreachable functions: {len(entries) - len(reach)} '
        f'({sum(1 for e in entries if e not in reach and e in gfun and not gfun[e].get('created'))} of them found by Ghidra\'s analysis)')
    called = {t for f in funcs.values() for t in f.calls.values()}
    for f in funcs.values():
        for how, tg in f.resolved.values():
            called |= set(tg)
    # region
    def region(e):
        if e in thunks:
            return 'thunk'
        return 'crt' if e >= CRT_START else 'game'
    # level over direct + resolved indirect game/crt callees
    deps = {}
    for e, f in funcs.items():
        d = {t for t in list(f.calls.values()) + list(f.tails.values()) if t in funcs and t not in thunks}
        for s, (how, tg) in getattr(f, 'resolved', {}).items():
            d |= {t for t in tg if t in funcs and t not in thunks}
        deps[e] = d - {e}
    level = {}
    sys.setrecursionlimit(100000)
    def lv(e, stack):
        if e in level:
            return level[e]
        if e in stack:
            return 0
        stack.add(e)
        v = 0 if not deps[e] else 1 + max(lv(c, stack) for c in deps[e])
        stack.discard(e)
        level[e] = v
        return v
    for e in entries:
        lv(e, set())
    # data references from relocated operands
    gr, gw = collections.defaultdict(set), collections.defaultdict(set)
    code = inv.code
    for e, f in funcs.items():
        for a, i in f.ins.items():
            for op in i.operands:
                g = code.mem_addr(i, op)
                if g is not None and not pe.in_text(g):
                    if op.access & capstone.CS_AC_WRITE:
                        gw[e].add(g)
                    if op.access & capstone.CS_AC_READ or i.mnemonic == 'lea':
                        gr[e].add(g)
            v = code.imm_addr(i)
            if v is not None and not pe.in_text(v):
                gr[e].add(v)   # address taken: listed with the reads
    # report: ghidra cross-check
    gonly = mine_only = 0
    diffs = []
    for e in entries:
        if e not in gfun:
            continue
        gb = set()
        for s0, s1 in gfun[e]['ranges']:
            gb |= set(range(int(s0, 16), int(s1, 16)))
        mb = set()
        for a, i in funcs[e].ins.items():
            mb |= set(range(a, a + i.size))
        if gb != mb:
            diffs.append((e, len(gb - mb), len(mb - gb)))
        gonly += len(gb - mb)
        mine_only += len(mb - gb)
    say(f'functions: {len(entries)} ({len(extra)} not in the Ghidra export); thunks {len(thunks)}')
    say(f'ghidra bodies differ for {len(diffs)} functions: {gonly} bytes only in Ghidra, {mine_only} only here')
    for e, x, y in sorted(diffs, key=lambda d: -(d[1] + d[2]))[:15]:
        say(f'  {hx(e)}: ghidra-only {x}, here-only {y}')
    # overlaps
    shared = 0
    seen = {}
    for e, f in funcs.items():
        for a, i in f.ins.items():
            for k in range(i.size):
                if a + k in seen and seen[a + k] != e:
                    shared += 1
                seen.setdefault(a + k, e)
    say(f'bytes in more than one body: {shared}')
    falls = [e for e in entries if funcs[e].falls]
    say(f'bodies that fall through into another entry: {len(falls)} {" ".join(hx(e) for e in falls[:20])}')
    kinds = collections.Counter()
    for g0, g1, k, d in gaps:
        kinds[k] += g1 - g0
    say(f'coverage gaps (bytes): {dict(kinds)}; text {pe.text[1] - pe.text[0]}, in bodies {len(own)}')
    for g0, g1, k, d in gaps:
        if k == 'unexplained':
            say(f'  unexplained {hx(g0)}-{hx(g1)}')
    notes_c = collections.Counter(n for e, s in abi.sum.items() for n in s.notes if region(e) != 'thunk')
    say(f'abi notes: {dict(notes_c)}')
    ind_c = collections.Counter()
    for f in funcs.values():
        for s, (how, tg) in getattr(f, 'resolved', {}).items():
            ind_c['resolved' if tg else 'unresolved'] += 1
    say(f'indirect call/jmp sites: {dict(ind_c)}')
    if 'out' not in opt:
        return
    out = opt['out']
    # --- functions.csv
    cols = ['addr', 'region', 'size', 'ranges', 'lines', 'level', 'n_callers', 'callees', 'indirect', 'fp',
            'imports', 'abi', 'pop', 'clobbers', 'abi_notes', 'globals_r', 'globals_w', 'subsystem',
            'status', 'batch', 'name', 'rust', 'notes']
    rows = []
    for e in entries:
        f = funcs[e]
        s = abi.sum[e]
        k = keep.get(e, {})
        reg = region(e)
        rng = ranges_of((a, i.size) for a, i in f.ins.items())
        size = sum(b - a for a, b in rng)
        fp = any(i.mnemonic.startswith('f') for i in f.ins.values())   # x87
        imps = set()
        for a, i in f.ins.items():
            if i.mnemonic in ('call', 'jmp') and i.operands:
                op = i.operands[0]
                t = code.target(i)
                if t in thunks:
                    imps.add(funcs[t].thunk)
                elif op.type == X.X86_OP_MEM and code.mem_addr(i, op) in pe.iat and a != e:
                    imps.add(pe.iat[code.mem_addr(i, op)])
        callees = sorted({t for t in list(f.calls.values()) + list(f.tails.values()) if t not in thunks and t != e})
        ind = []
        for site, (how, tg) in sorted(getattr(f, 'resolved', {}).items()):
            ind.append(f'{hx(site)}:{how}=' + ('|'.join(hx(t) for t in tg) if tg else '?'))
        if reg == 'thunk':
            abi_s, pop_s, clob_s, notes_s = '', '', '', ''
        else:
            ins_ = [r for r in REGS if r in s.inputs] + sorted((x for x in s.inputs if x.startswith('stack')),
                                                                key=lambda x: int(x[5:]))
            outs = [r for r in REGS if r in s.clob and r in abi.used[e]]
            if not callers[e] and 'eax' in s.clob:
                outs = ['eax']   # no known caller: assume the usual return register
            abi_s = ', '.join(ins_) + (' -> ' + ', '.join(outs) if outs else '')
            abi_s = abi_s.strip() or '-'
            pop_s = '' if s.noreturn else str(s.pop)
            clob_s = ' '.join(r for r in REGS if r in s.clob and r not in outs)
            nn = set(s.notes)
            if s.noreturn:
                nn.add('noreturn')
            if not callers[e]:
                nn.add('no-known-caller')
            notes_s = ' '.join(sorted(nn))
        gf = gfun.get(e)
        # Ghidra's C can follow a jump into the next function: cap at a generous bytes-per-line ratio
        lines = min(gf['lines'], size // 2 + 10) if gf else 0
        note = k.get('notes', '')
        if gf and gf['failed'] and 'DECOMPILE FAILED' not in note:
            note = ('DECOMPILE FAILED; ' + note).strip('; ')
        status = k.get('status') or ('n/a' if reg == 'thunk' else 'todo')
        if status == 'todo' and 'unbalanced-ret' in s.notes and e not in called and e not in ptr_vals:
            # a shared epilogue (pops another function's saved registers) reached only by jumps: it is
            # ported as part of every function that jumps to it
            status = 'retired'
            if 'fragment' not in note:
                note = ('fragment (P2-02: shared code reached only by jumps, part of its callers); ' + note).strip('; ')
        if e not in reach and reg != 'thunk' and status == 'todo':
            status = 'retired'
            if 'unreachable' not in note:
                note = ('unreachable (P2-02: no call, jump, stored address or AI script node reaches it); ' + note).strip('; ')
        name = k.get('name') or ('' if not gf or gf['name'].startswith(('FUN_', 'thunk_', 'switch'))
                                 else gf['name'])
        rows.append({
            'addr': hx(e), 'region': reg, 'size': size, 'ranges': ' '.join(f'{hx(a)}-{hx(b)}' for a, b in rng),
            'lines': lines, 'level': level[e], 'n_callers': len(callers[e]), 'callees': ' '.join(hx(t) for t in callees),
            'indirect': ' '.join(ind), 'fp': int(fp), 'imports': ' '.join(sorted(imps)),
            'abi': abi_s, 'pop': pop_s, 'clobbers': clob_s, 'abi_notes': notes_s,
            'globals_r': ' '.join(hx(g) for g in sorted(gr[e])), 'globals_w': ' '.join(hx(g) for g in sorted(gw[e])),
            'subsystem': k.get('subsystem', ''), 'status': status, 'batch': k.get('batch', ''), 'name': name,
            'rust': k.get('rust', ''), 'notes': note,
        })
    with open(os.path.join(out, 'functions.csv'), 'w', newline='') as fh:
        w = csv.DictWriter(fh, fieldnames=cols, lineterminator='\n')
        w.writeheader()
        w.writerows(rows)
    with open(os.path.join(out, 'coverage.csv'), 'w', newline='') as fh:
        w = csv.writer(fh, lineterminator='\n')
        w.writerow(['start', 'end', 'size', 'kind', 'detail'])
        for g0, g1, k, d in gaps:
            w.writerow([hx(g0), hx(g1), g1 - g0, k, d])
    # --- globals.csv refs
    gpath = os.path.join(out, 'globals.csv')
    if os.path.exists(gpath):
        grows = list(csv.DictReader(open(gpath)))
        fields = list(grows[0].keys()) if grows else []
        if 'refs' not in fields:
            fields.append('refs')
        for r in grows:
            try:
                a = int(r['addr'], 16)
                n = int(r['size'], 16) if r.get('size', '').startswith('0x') else int(r['size'] or 1)
            except ValueError:
                continue
            rd_ = sorted(e for e in entries if any(a <= g < a + max(n, 1) for g in gr[e]))
            wr_ = sorted(e for e in entries if any(a <= g < a + max(n, 1) for g in gw[e]))
            r['refs'] = f'r={len(rd_)} w={len(wr_)}'
        with open(gpath, 'w', newline='') as fh:
            w = csv.DictWriter(fh, fieldnames=fields, lineterminator='\n')
            w.writeheader()
            w.writerows(grows)


if __name__ == '__main__':
    main()
