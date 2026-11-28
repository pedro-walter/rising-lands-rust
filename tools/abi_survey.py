#!/usr/bin/env python3
"""Static survey of register and stack conventions in RISING.EXE (batch P2-01, docs/HYBRID.md §3).

    python3 tools/abi_survey.py "$RL_INSTALL/RISING.EXE" inventory/functions.csv [--sample=30] [--all]

Needs `capstone` (pip install capstone). Prints aggregate counts and one line of facts per sampled
function (no disassembly). Every function in the inventory is decoded by recursive descent inside
[addr, addr+size), following direct branches; code reached only through jump tables or other
indirect jumps is missed, so per-function sets are lower bounds on what the code does and the
"written without a save" counts are upper bounds on real violations (a register may be saved by
a push/pop pair outside the prologue, which is reported separately).

Conventions used:
  saved      GP registers pushed at the entry before the first other instruction.
  pushed     registers pushed somewhere else in the function (a possible local save).
  clobbers   registers other than EAX/ESP written by the function and in neither set.
  inputs     registers read before written on the straight line from the entry.
  rets       the distinct `ret`/`ret N` immediates reachable from the entry.
  out?       registers a caller reads right after a direct call to the function before writing
             them (straight line, up to 8 instructions, one direct jmp followed). For a register
             the callee clobbers, this marks a candidate extra output.
"""
import collections, csv, random, struct, sys

try:
    import capstone
    from capstone import x86_const as X
except ImportError:
    sys.exit("abi_survey.py needs capstone: pip install capstone")

GP = ['eax', 'ebx', 'ecx', 'edx', 'esi', 'edi', 'ebp', 'esp']
NORM = {}
for r in GP:
    NORM[r] = r
for r16, r32 in [('ax', 'eax'), ('bx', 'ebx'), ('cx', 'ecx'), ('dx', 'edx'), ('si', 'esi'), ('di', 'edi'),
                 ('bp', 'ebp'), ('sp', 'esp')]:
    NORM[r16] = r32
for r8, r32 in [('al', 'eax'), ('ah', 'eax'), ('bl', 'ebx'), ('bh', 'ebx'), ('cl', 'ecx'), ('ch', 'ecx'),
                ('dl', 'edx'), ('dh', 'edx')]:
    NORM[r8] = r32
FORCED = [0x401729, 0x43b30b, 0x459454, 0x492525, 0x4704dc]  # cited in the review of PR #4
FLAG_TEST = (X.X86_EFLAGS_TEST_CF | X.X86_EFLAGS_TEST_ZF | X.X86_EFLAGS_TEST_SF | X.X86_EFLAGS_TEST_OF
             | X.X86_EFLAGS_TEST_PF | X.X86_EFLAGS_TEST_AF)
FLAG_SET = 0
for name in dir(X):
    if name.startswith(('X86_EFLAGS_MODIFY_', 'X86_EFLAGS_RESET_', 'X86_EFLAGS_SET_', 'X86_EFLAGS_UNDEFINED_')):
        FLAG_SET |= getattr(X, name)


def load_pe(path):
    d = open(path, 'rb').read()
    pe = struct.unpack_from('<I', d, 0x3c)[0]
    nsec, = struct.unpack_from('<H', d, pe + 6)
    opt, = struct.unpack_from('<H', d, pe + 20)
    base, = struct.unpack_from('<I', d, pe + 24 + 28)
    secs = []
    for i in range(nsec):
        o = pe + 24 + opt + 40 * i
        vs, va, rs, rp = struct.unpack_from('<IIII', d, o + 8)
        secs.append((base + va, max(vs, rs), d[rp:rp + rs]))

    def read(va, n):
        for a, size, raw in secs:
            if a <= va < a + size:
                b = raw[va - a:va - a + n]
                return b + b'\0' * (n - len(b))
        return b''
    return read


class Survey:
    def __init__(self, exe, inventory):
        self.read = load_pe(exe)
        self.md = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_32)
        self.md.detail = True
        self.funcs = {}
        for row in csv.DictReader(open(inventory)):
            self.funcs[int(row['addr'], 16)] = (row['region'], int(row['size'] or 0))
        self.cache = {}

    def insn(self, a):
        if a not in self.cache:
            got = next(self.md.disasm(self.read(a, 16), a, 1), None)
            self.cache[a] = got
        return self.cache[a]

    @staticmethod
    def regs(i):
        r, w = i.regs_access()
        names = lambda xs: {NORM[i.reg_name(x)] for x in xs if i.reg_name(x) in NORM}
        return names(r), names(w)

    @staticmethod
    def target(i):
        if len(i.operands) == 1 and i.operands[0].type == X.X86_OP_IMM:
            return i.operands[0].imm & 0xffffffff
        return None

    def decode(self, f):
        """Recursive descent in [f, f+size). Returns reachable instructions by address."""
        size = self.funcs[f][1] or 1
        seen, todo, ind = {}, [f], 0
        while todo:
            a = todo.pop()
            while a not in seen and f <= a < f + size:
                i = self.insn(a)
                if i is None:
                    break
                seen[a] = i
                m = i.mnemonic
                if m in ('ret', 'retf', 'hlt'):
                    break
                if m == 'jmp':
                    t = self.target(i)
                    if t is None:
                        ind += 1
                    elif f <= t < f + size:
                        todo.append(t)
                    break
                if m.startswith('j') or m.startswith('loop'):
                    t = self.target(i)
                    if t is not None:
                        todo.append(t)
                a += i.size
        return seen, ind

    def facts(self, f):
        ins, ind = self.decode(f)
        saved, a = [], f
        while a in ins and ins[a].mnemonic == 'push' and ins[a].op_str in GP:
            saved.append(ins[a].op_str)
            a += ins[a].size
        pushed, written, rets, calls = set(), set(), set(), []
        for a, i in sorted(ins.items()):
            if i.mnemonic == 'push' and i.op_str in GP:
                pushed.add(i.op_str)
            if i.mnemonic in ('ret', 'retf'):
                rets.add(i.operands[0].imm if i.operands else 0)
            if i.mnemonic == 'call':
                calls.append((a, self.target(i)))
                continue  # the call itself only writes ESP
            if i.mnemonic in ('push', 'pushal', 'pushfd', 'pusha'):
                continue
            written |= self.regs(i)[1]
        # Registers read before written on the straight line from the entry (inputs).
        inputs, w, a = set(), set(saved), f
        while a in ins:
            r, wr = self.regs(ins[a])
            if ins[a].mnemonic == 'push' and ins[a].op_str in saved:
                r = set()
            if ins[a].mnemonic == 'xor' and ins[a].op_str.split(', ')[0] == ins[a].op_str.split(', ')[-1]:
                r = set()
            inputs |= (r - w) - {'esp'}
            w |= wr
            if ins[a].mnemonic.startswith(('j', 'ret', 'call', 'loop')):
                break
            a += ins[a].size
        clob = written - set(saved) - pushed - {'eax', 'esp'}
        local = (written & pushed) - set(saved) - {'eax', 'esp'}
        return dict(inputs=inputs, saved=saved, local=local, clob=clob, rets=rets, calls=calls, ind=ind, n=len(ins))

    def after_call(self, a):
        """Straight line after the call at `a`: GP registers read before written, and whether flags
        are tested before any instruction sets them."""
        i = self.insn(a)
        pc, seen_w, reads, flag_use, jumps = a + i.size, set(), set(), None, 0
        for _ in range(8):
            j = self.insn(pc)
            if j is None:
                break
            r, w = self.regs(j)
            if j.mnemonic == 'xor' and len(j.operands) == 2 and j.op_str.split(', ')[0] == j.op_str.split(', ')[-1]:
                r = set()  # xor r, r does not depend on r
            reads |= (r - seen_w) - {'esp'}
            seen_w |= w
            if flag_use is None:
                if j.eflags & FLAG_TEST:
                    flag_use = j.mnemonic
                elif j.eflags & FLAG_SET:
                    flag_use = ''
            if j.mnemonic in ('ret', 'call') or (j.mnemonic.startswith('j') and j.mnemonic != 'jmp'):
                break
            if j.mnemonic == 'jmp':
                t = self.target(j)
                if t is None or jumps:
                    break
                jumps, pc = 1, t
                continue
            pc += j.size
        self.after_call_sets_flags = flag_use == ''
        return reads, flag_use or None


def main():
    args = [a for a in sys.argv[1:] if not a.startswith('--')]
    opts = dict(a[2:].split('=', 1) if '=' in a else (a[2:], '1') for a in sys.argv[1:] if a.startswith('--'))
    s = Survey(args[0], args[1])
    game = sorted(f for f, (reg, _) in s.funcs.items() if reg == 'game')
    facts = {f: s.facts(f) for f in sorted(s.funcs)}
    # Callers' reads after each direct call, per callee.
    reads_by_callee, flag_sites, sites = collections.defaultdict(collections.Counter), [], 0
    flags_set_first = 0
    for f in game:
        for a, t in facts[f]['calls']:
            sites += 1
            reads, flag = s.after_call(a)
            if t in facts:
                reads_by_callee[t].update(reads)
            if flag:
                flag_sites.append((a, t, flag))
            elif flag is None and s.after_call_sets_flags:
                flags_set_first += 1

    print(f"functions: {len(s.funcs)} in the inventory, {len(game)} game; direct call sites in game code: {sites}")
    print(f"game functions with an indirect jmp (decoding incomplete): {sum(1 for f in game if facts[f]['ind'])}")
    retn = collections.Counter()
    multi = []
    for f in game:
        r = facts[f]['rets']
        for n in r:
            retn[n] += 1
        if len(r) > 1:
            multi.append(f)
    print(f"ret immediates (functions): {dict(sorted(retn.items()))}; functions with more than one: "
          f"{len(multi)} {' '.join(hex(f) for f in multi[:12])}")
    for r in ['ebx', 'ecx', 'edx', 'esi', 'edi', 'ebp']:
        c = [f for f in game if r in facts[f]['clob']]
        lo = [f for f in game if r in facts[f]['local']]
        outs = [f for f in sorted(facts) if r in facts[f]['clob'] and reads_by_callee[f][r]]  # any region
        notin = [f for f in c if r not in facts[f]['inputs']]
        print(f"{r}: written with no save {len(c)} (not seen as an input: {len(notin)} "
              f"{' '.join(hex(f) for f in notin[:8])}), only a non-prologue push {len(lo)}; "
              f"callees (any region) that write it unsaved and are read right after a call {len(outs)} {' '.join(hex(f) for f in outs[:10])}")
    print(f"call sites whose straight-line successor tests flags before setting them: {len(flag_sites)} "
          f"(sets them first: {flags_set_first}; neither within the window: {sites - len(flag_sites) - flags_set_first})")
    for a, t, m in flag_sites[:20]:
        print(f"  site {a:#x} -> {t:#x}: {m}" if t else f"  site {a:#x} (indirect): {m}")

    if 'all' in opts:
        sample = game
    else:
        rest = [f for f in game if f not in FORCED]
        sample = sorted(FORCED + random.Random(2026).sample(rest, int(opts.get('sample', 30)) - len(FORCED)))
    print("\naddr      size  inputs       saved            clobbers         local     rets      out?")
    for f in sample:
        x = facts[f]
        rd = ','.join(sorted(r for r in ('ebx', 'ecx', 'edx', 'esi', 'edi') if reads_by_callee[f][r])) or '-'
        inp = ','.join(r for r in GP if r in x['inputs']) or '-'
        print(f"{f:#x} {s.funcs[f][1]:5} {inp:12} {','.join(x['saved']) or '-':16} {','.join(sorted(x['clob'])) or '-':16} "
              f"{','.join(sorted(x['local'])) or '-':9} {','.join(map(str, sorted(x['rets']))) or '-':9} {rd}"
              + ("  (indirect jmp)" if x['ind'] else ''))


if __name__ == '__main__':
    main()
