// Recovers game code that Ghidra left outside every function.
//
// A gap in the coverage of .text is either padding, data (jump/pointer tables and the like) or code
// that Ghidra disassembled without making a function. This script runs the aggressive instruction
// finder (off by default) to disassemble unreferenced code, then makes a function for every code entry
// it can find: a disassembled block start, a call/jump/pointer target, a jump-table case or the start
// of a gap. Code reached by a jump from an existing function (a switch case) is added to that
// function's body instead, so a case does not become a function of its own.
//
// Run after analysis, before ExportInventory. The result is derived from the game: local only.
import ghidra.app.cmd.disassemble.DisassembleCommand;
import ghidra.app.plugin.core.analysis.AutoAnalysisManager;
import ghidra.app.script.GhidraScript;
import ghidra.app.services.Analyzer;
import ghidra.program.model.address.*;
import ghidra.program.model.lang.OperandType;
import ghidra.program.model.lang.Register;
import ghidra.program.model.listing.*;
import ghidra.program.model.mem.*;
import ghidra.program.model.scalar.Scalar;
import ghidra.program.model.symbol.*;
import ghidra.util.classfinder.ClassSearcher;
import ghidra.util.task.TaskMonitor;
import java.util.*;

public class RecoverFunctions extends GhidraScript {
    private Listing listing;
    private FunctionManager functions;
    private ReferenceManager refs;
    private Memory memory;
    private Address textStart, textEnd;
    private final Set<Long> recovered = new TreeSet<>();
    /** First bytes of common function prologues: push reg, mov, lea, sub esp, call, jmp, xor. */
    private static final Set<Integer> PROLOGUE = Set.of(0x30, 0x50, 0x51, 0x52, 0x53, 0x55, 0x56, 0x57, 0x66, 0x68,
            0x6a, 0x83, 0x81, 0x8b, 0x8d, 0xa1, 0xb8, 0xb9, 0xba, 0xbb, 0xbe, 0xbf, 0xe8, 0xe9, 0xeb,
            0x31, 0x33, 0x2b, 0x03, 0x69, 0x6b, 0xc1, 0xd1, 0xf7);

    @Override
    public void run() throws Exception {
        listing = currentProgram.getListing();
        functions = currentProgram.getFunctionManager();
        refs = currentProgram.getReferenceManager();
        memory = currentProgram.getMemory();
        MemoryBlock text = null;
        for (MemoryBlock b : memory.getBlocks())
            if (b.isExecute() && b.isInitialized() && (text == null || b.getSize() > text.getSize())) text = b;
        if (text == null) throw new IllegalStateException("no executable block");
        textStart = text.getStart();
        textEnd = text.getEnd();

        runAggressiveFinder();
        for (int round = 0; round < 64; round++) {
            int n = recoverRound();
            println("round " + round + ": " + n + " entries");
            if (n == 0) break;
        }
        mergePreviousFallthroughGaps();
        mergeFallthroughGaps();
        discardDataFunctions();
        println("RecoverFunctions: " + recovered.size() + " code entries, "
                + functions.getFunctionCount() + " functions");
    }

    /** Disassembles code that no reference reaches (the analyzer is disabled by default). */
    private void runAggressiveFinder() {
        AutoAnalysisManager mgr = AutoAnalysisManager.getAnalysisManager(currentProgram);
        for (Class<? extends Analyzer> c : ClassSearcher.getClasses(Analyzer.class)) {
            if (!c.getSimpleName().equals("AggressiveInstructionFinderAnalyzer")) continue;
            try {
                Analyzer a = c.getDeclaredConstructor().newInstance();
                mgr.scheduleOneTimeAnalysis(a, new AddressSet(memory));
                mgr.startAnalysis(TaskMonitor.DUMMY);
            } catch (Exception e) {
                println("aggressive finder failed: " + e);
            }
        }
    }

    private int recoverRound() {
        Map<Long, Long> tableTargets = jumpTableTargets();
        Set<Long> transitions = new HashSet<>();
        Set<Long> clearEntries = new HashSet<>();
        Map<Long, Long> transitionEnds = new HashMap<>();
        List<Long> entries = new ArrayList<>();
        for (AddressRange gap : gaps().getAddressRanges()) {
            long a = gap.getMinAddress().getOffset(), b = gap.getMaxAddress().getOffset() + 1;
            Set<Long> cand = new TreeSet<>();
            long prevEnd = -1;
            for (Instruction ins : listing.getInstructions(new AddressSet(gap.getMinAddress(), gap.getMaxAddress()), true)) {
                long ia = ins.getAddress().getOffset();
                if (ia != prevEnd) cand.add(ia);   // start of a disassembled block
                prevEnd = ia + ins.getLength();
                String m = ins.getMnemonicString();
                if (m.startsWith("RET") || m.equals("JMP")) cand.add(prevEnd);
            }
            for (Map.Entry<Long, Long> e : tableTargets.entrySet())
                if (e.getKey() >= a && e.getKey() < b) cand.add(e.getKey());
            // Code that starts right after a run of alignment bytes: the run kept the gap alive, so
            // the code itself was never a candidate. Only trust common prologue bytes, so strings
            // and other data after a zero fill are not mistaken for code.
            boolean inPad = false;
            for (long x = a; x < b; x++) {
                int by;
                try {
                    by = memory.getByte(toAddr(x)) & 0xff;
                } catch (Exception e) {
                    break;
                }
                boolean pad = by == 0x00 || by == 0x90 || by == 0xcc;
                if (pad) inPad = true;
                else {
                    if (inPad && PROLOGUE.contains(by)) {
                        cand.add(x);
                        transitions.add(x);
                        transitionEnds.put(x, b);
                    }
                    inPad = false;
                }
            }
            for (long x = a; x < b; x++) {
                for (Reference r : refs.getReferencesTo(toAddr(x))) {
                    Address from = r.getFromAddress();
                    if (from != null && functions.getFunctionContaining(from) != null) cand.add(x);
                }
            }
            cand.add(a);
            clearEntries.add(a);
            transitionEnds.put(a, b);
            entries.addAll(cand);
        }
        Collections.sort(entries);
        int n = 0;
        for (long e : entries) {
            Address entry = toAddr(e);
            if (functions.getFunctionContaining(entry) != null) continue;
            boolean transition = transitions.contains(e);
            if (clearEntries.contains(e)
                    && mostlyText(entry, toAddr(transitionEnds.get(e) - 1))) continue;
            if (transition) {
                Address end = toAddr(transitionEnds.get(e) - 1);
                if (mostlyText(entry, end)) continue;
                // Ghidra may have decoded the alignment bytes into instructions that overlap the
                // real entry and its body. Nothing in a gap belongs to a function, so clear the
                // whole tail and let the decoder follow the real instruction stream.
                listing.clearCodeUnits(entry, end, false);
            }
            if (listing.getInstructionAt(entry) == null) {
                if (listing.getInstructionContaining(entry) != null && !clearEntries.contains(e))
                    continue;   // mid-instruction, not at the start of a gap
                AddressSet restricted = clearEntries.contains(e)
                        ? new AddressSet(entry, toAddr(transitionEnds.get(e) - 1))
                        : new AddressSet(textStart, textEnd);
                DisassembleCommand cmd = new DisassembleCommand(entry, restricted, true);
                cmd.applyTo(currentProgram, monitor);
                if (listing.getInstructionAt(entry) == null && clearEntries.contains(e)) {
                    // An overlapping instruction later in the gap can block the first decode too
                    // (the import thunks are six bytes apart). Retry from a clean gap only then.
                    listing.clearCodeUnits(entry, toAddr(transitionEnds.get(e) - 1), false);
                    cmd = new DisassembleCommand(entry, restricted, true);
                    cmd.applyTo(currentProgram, monitor);
                }
            }
            if (!plausibleEntry(entry, transition)) continue;
            Function parent = parentFunction(e, tableTargets);
            Function tmp;
            try {
                tmp = createFunction(entry, null);
            } catch (Exception ex) {
                println("createFunction " + entry + " failed: " + ex);
                continue;
            }
            if (tmp == null) continue;
            recovered.add(e);
            n++;
            if (parent == null) continue;
            // A switch case belongs to the function that dispatches to it: move its body there and
            // drop any function a previous round made of the same case.
            AddressSet body = new AddressSet(tmp.getBody());
            for (Function other : new ArrayList<>(recoveredFunctions(body))) removeFunction(other);
            try {
                AddressSet merged = new AddressSet(parent.getBody());
                merged.add(body);
                parent.setBody(merged);
                removeFunction(tmp);
            } catch (Exception ex) {
                println("could not merge " + entry + " into " + parent.getName() + ": " + ex.getMessage());
            }
        }
        return n;
    }

    /**
     * A gap that Ghidra already decoded, that ends exactly where a function starts and whose last
     * instruction falls through, is the head of that function: an alternate entry, usually a switch
     * case whose table entry the analyzer could not resolve. Add it to the function's body.
     */
    /**
     * If the function before a gap falls through, the gap is its continuation even when the
     * continuation ends in a jump or a return. Ghidra sometimes stops the body before that last
     * instruction; extend it instead of inventing a tiny function for the tail.
     */
    private void mergePreviousFallthroughGaps() {
        int merged = 0;
        for (AddressRange gap : gaps().getAddressRanges()) {
            long a = gap.getMinAddress().getOffset();
            if (a == textStart.getOffset()) continue;
            Function prev = functions.getFunctionContaining(toAddr(a - 1));
            if (prev == null) continue;
            Instruction before = listing.getInstructionAt(toAddr(a - 1));
            if (before == null || before.getMaxAddress().getOffset() != a - 1) continue;
            FlowType priorFlow = before.getFlowType();
            if (priorFlow.isTerminal() || priorFlow.isJump()) continue;
            Address start = gap.getMinAddress();
            try {
                while (start.compareTo(gap.getMaxAddress()) <= 0) {
                    int by = memory.getByte(start) & 0xff;
                    if (by != 0x00 && by != 0x90 && by != 0xcc) break;
                    start = start.add(1);
                }
            } catch (Exception e) {
                continue;
            }
            if (start.equals(gap.getMaxAddress().add(1)) || mostlyText(start, gap.getMaxAddress()))
                continue;
            boolean contiguous = true;
            for (Address p = start; p.compareTo(gap.getMaxAddress()) <= 0; ) {
                Instruction ins = listing.getInstructionAt(p);
                if (ins == null) {
                    contiguous = false;
                    break;
                }
                p = ins.getMaxAddress().add(1);
            }
            if (!contiguous) continue;
            AddressSet body = new AddressSet(prev.getBody());
            body.add(new AddressSet(start, gap.getMaxAddress()));
            try {
                prev.setBody(body);
                merged++;
            } catch (Exception e) {
                println("could not extend previous " + prev.getName() + ": " + e.getMessage());
            }
        }
        println("mergePreviousFallthroughGaps: " + merged);
    }

    /**
     * The aggressive finder also decodes pointer tables and strings. A recovered, unreferenced
     * "function" whose entry is a run of code pointers or printable text is data: remove it again
     * and leave the bytes to the coverage classifier. Functions that were already in the analyzed
     * program are never touched.
     */
    private void discardDataFunctions() {
        int discarded = 0;
        for (Long e : new ArrayList<>(recovered)) {
            Function f = functions.getFunctionAt(toAddr(e));
            if (f == null || !f.getCallingFunctions(monitor).isEmpty()) continue;
            AddressSetView body = f.getBody();
            Address start = f.getEntryPoint();
            boolean data = mostlyText(start, body.getMaxAddress());
            if (!data) {
                int pointers = 0, run = 0;
                for (int i = 0; i < 16; i++) {
                    Address p = start.add(4L * i);
                    if (p.compareTo(body.getMaxAddress()) < 0) break;
                    long v;
                    try {
                        v = memory.getInt(p) & 0xffffffffL;
                    } catch (Exception ex) {
                        break;
                    }
                    if (v == 0 || (v >= textStart.getOffset() && v <= textEnd.getOffset())) {
                        run++;
                        if (v != 0) pointers++;
                    } else break;
                }
                data = run >= 2 && pointers >= 2;
            }
            if (!data) continue;
            List<AddressRange> ranges = new ArrayList<>();
            for (AddressRange r : body.getAddressRanges()) ranges.add(r);
            removeFunction(f);
            for (AddressRange r : ranges)
                listing.clearCodeUnits(r.getMinAddress(), r.getMaxAddress(), false);
            recovered.remove(e);
            discarded++;
        }
        println("discardDataFunctions: " + discarded);
    }

    /** True when the bytes look like an ASCII string rather than code (75% printable). */
    private boolean mostlyText(Address start, Address end) {
        int n = 0, printable = 0;
        try {
            for (Address p = start; p.compareTo(end) <= 0 && n < 16; p = p.add(1)) {
                int b = memory.getByte(p) & 0xff;
                if (b >= 0x20 && b < 0x7f) printable++;
                n++;
            }
        } catch (Exception e) {
            return false;
        }
        return n >= 4 && printable * 4 >= n * 3;
    }

    private void mergeFallthroughGaps() {
        int merged = 0;
        for (AddressRange gap : gaps().getAddressRanges()) {
            long b = gap.getMaxAddress().getOffset() + 1;
            Function next = functions.getFunctionAt(toAddr(b));
            if (next == null) continue;
            Address start = gap.getMinAddress();
            try {
                while (start.compareTo(gap.getMaxAddress()) <= 0) {
                    int by = memory.getByte(start) & 0xff;
                    if (by != 0x00 && by != 0x90 && by != 0xcc) break;
                    start = start.add(1);
                }
            } catch (Exception e) {
                continue;
            }
            if (start.equals(toAddr(b)) || mostlyText(start, gap.getMaxAddress())) continue;
            Instruction last = null;
            boolean contiguous = true;
            for (Address p = start; p.compareTo(gap.getMaxAddress()) <= 0; ) {
                Instruction ins = listing.getInstructionAt(p);
                if (ins == null) {
                    contiguous = false;
                    break;
                }
                last = ins;
                p = ins.getMaxAddress().add(1);
            }
            if (!contiguous || last == null) continue;
            if (!last.getMaxAddress().add(1).equals(toAddr(b))) continue;
            FlowType ft = last.getFlowType();
            if (ft.isTerminal() || ft.isJump()) continue;
            AddressSet body = new AddressSet(next.getBody());
            body.add(new AddressSet(start, gap.getMaxAddress()));
            try {
                next.setBody(body);
                merged++;
            } catch (Exception e) {
                println("could not extend " + next.getName() + ": " + e.getMessage());
            }
        }
        println("mergeFallthroughGaps: " + merged);
    }

    /**
     * Padding and jump-table bytes disassemble as `nop`, `ret` or `int3` runs; they are not code entry
     * points even though Ghidra will make a one-byte function out of them.
     */
    private boolean plausibleEntry(Address entry, boolean transition) {
        int b;
        try {
            b = memory.getByte(entry) & 0xff;
        } catch (Exception e) {
            return false;
        }
        if (b == 0x00 || b == 0x90 || b == 0xcc) return false;
        Instruction ins = listing.getInstructionAt(entry);
        if (ins == null) return false;
        String m = ins.getMnemonicString().toUpperCase(Locale.ROOT);
        if (m.equals("RET") || m.equals("RETN") || m.equals("RETF") || m.equals("INT3")
                || m.equals("NOP") || m.equals("HLT") || m.equals("UD2")) return false;
        // `add [eax],al`, `xor [eax],al`: a read-modify-write on memory is data (an ASCII digit
        // decodes like this), never a function prologue.
        if (transition && OperandType.isDynamic(ins.getOperandType(0))
                && (m.equals("ADD") || m.equals("ADC") || m.equals("SUB") || m.equals("SBB")
                    || m.equals("XOR") || m.equals("OR") || m.equals("AND") || m.equals("INC")
                    || m.equals("DEC") || m.equals("ROL") || m.equals("ROR") || m.equals("SHL")
                    || m.equals("SHR") || m.equals("SAR") || m.equals("NOT") || m.equals("NEG")))
            return false;
        // Watcom pads code with `lea eax,[eax]` and `mov eax,eax`; both are multi-byte NOPs.
        if (m.equals("LEA") && ins.getNumOperands() == 2) {
            Object[] src = ins.getOpObjects(1);
            if (src.length == 1 && src[0] instanceof Register) return false;
        }
        if (m.equals("MOV") && ins.getNumOperands() == 2
                && OperandType.isRegister(ins.getOperandType(1))) {
            Object[] dst = ins.getOpObjects(0), src = ins.getOpObjects(1);
            if (dst.length == 1 && src.length == 1 && dst[0] instanceof Register ra
                    && src[0] instanceof Register rb && ra.equals(rb)) return false;
        }
        return true;
    }

    private List<Function> recoveredFunctions(AddressSetView body) {        List<Function> out = new ArrayList<>();
        for (Long e : recovered) {
            Function f = functions.getFunctionAt(toAddr(e));
            if (f != null && body.contains(f.getEntryPoint())) out.add(f);
        }
        return out;
    }

    private AddressSet gaps() {
        AddressSet covered = new AddressSet();
        for (Function f : functions.getFunctions(true)) {
            AddressSetView body = f.getBody();
            if (body != null) covered.add(body);
        }
        return new AddressSet(textStart, textEnd).subtract(covered);
    }

    /** The function that owns this code: a jump-table dispatcher, or a function that jumps here. */
    private Function parentFunction(long entry, Map<Long, Long> tableTargets) {
        Long site = tableTargets.get(entry);
        if (site != null) {
            Function f = functions.getFunctionContaining(toAddr(site));
            if (f != null) return f;
        }
        for (Reference r : refs.getReferencesTo(toAddr(entry))) {
            RefType t = r.getReferenceType();
            if (t.isCall() || !(t.isJump() || t.isComputed())) continue;
            Function f = functions.getFunctionContaining(r.getFromAddress());
            if (f != null) return f;
        }
        return null;
    }

    /**
     * Case targets of `jmp [table + reg*4]` dispatches, mapped to the dispatch site. Ghidra resolves
     * some of them; the rest are the entries of the pointer table at the operand's base address, up to
     * the first value outside .text.
     */
    private Map<Long, Long> jumpTableTargets() {
        Map<Long, Long> out = new TreeMap<>();
        for (Function f : functions.getFunctions(true)) {
            for (Instruction ins : listing.getInstructions(f.getBody(), true)) {
                FlowType flow = ins.getFlowType();
                if (!flow.isJump() || !flow.isComputed()) continue;
                Address base = tableBase(ins);
                boolean indexed = false;
                for (Object o : ins.getOpObjects(0))
                    if (o instanceof Register reg && !isSegment(reg)) indexed = true;
                if (base == null || !indexed) continue;
                for (int i = 0; i < 512; i++) {
                    long v;
                    try {
                        v = memory.getInt(toAddr(base.getOffset() + i * 4L)) & 0xffffffffL;
                    } catch (Exception e) {
                        break;
                    }
                    if (v < textStart.getOffset() || v > textEnd.getOffset()) break;
                    out.putIfAbsent(v, ins.getAddress().getOffset());
                }
            }
        }
        return out;
    }

    /** The base of a `[table + index*4]` operand; Ghidra gives it as an address or as a scalar. */
    private Address tableBase(Instruction ins) {
        for (Object o : ins.getOpObjects(0)) {
            long v = -1;
            if (o instanceof Address a) v = a.getOffset();
            else if (o instanceof Scalar s) v = s.getUnsignedValue();
            if (v >= 0x400000 && v < 0x600000) return toAddr(v);
        }
        return null;
    }

    private static boolean isSegment(Register r) {
        String n = r.getName().toUpperCase(Locale.ROOT);
        return n.equals("CS") || n.equals("DS") || n.equals("ES") || n.equals("FS") || n.equals("GS") || n.equals("SS");
    }
}
