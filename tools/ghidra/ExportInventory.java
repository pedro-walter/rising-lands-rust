// Exports the exact function inventory (bounds, call graph, indirect targets, data references,
// strings) as JSON. Argument: the output path. Run by tools/setup-re.sh; the result is derived from
// the game and must stay under local/ (never commit it).
//
// The output feeds tools/inventory.py, which adds the register ABI (capstone) and the coverage audit.
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.*;
import ghidra.program.model.data.*;
import ghidra.program.model.lang.OperandType;
import ghidra.program.model.lang.Register;
import ghidra.program.model.listing.*;
import ghidra.program.model.mem.*;
import ghidra.program.model.pcode.*;
import ghidra.program.model.scalar.Scalar;
import ghidra.program.model.symbol.*;
import java.io.*;
import java.util.*;

public class ExportInventory extends GhidraScript {
    // Anything below this is code; above it, data.
    private static final long IMAGE_MIN = 0x400000L;
    private static final long IMAGE_MAX = 0x600000L;

    private Listing listing;
    private Memory memory;
    private FunctionManager functions;
    private ReferenceManager refs;

    @Override
    public void run() throws Exception {
        if (getScriptArgs().length != 1) throw new IllegalArgumentException("usage: ExportInventory.java <out.json>");
        String out = getScriptArgs()[0];
        listing = currentProgram.getListing();
        memory = currentProgram.getMemory();
        functions = currentProgram.getFunctionManager();
        refs = currentProgram.getReferenceManager();

        List<Map<String, Object>> funcs = new ArrayList<>();
        for (Function f : functions.getFunctions(true)) {
            monitor.checkCancelled();
            try {
                funcs.add(exportFunction(f));
            } catch (Exception e) {
                Map<String, Object> m = new LinkedHashMap<>();
                m.put("addr", hex(f.getEntryPoint().getOffset()));
                m.put("name", f.getName());
                m.put("error", e.toString());
                funcs.add(m);
            }
        }

        Map<String, Object> root = new LinkedHashMap<>();
        root.put("program", currentProgram.getName());
        root.put("language", currentProgram.getLanguageID().getIdAsString());
        root.put("image_base", hex(currentProgram.getImageBase().getOffset()));
        List<Map<String, Object>> blocks = new ArrayList<>();
        for (MemoryBlock b : memory.getBlocks()) {
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("name", b.getName());
            m.put("start", hex(b.getStart().getOffset()));
            m.put("end", hex(b.getEnd().getOffset() + 1));
            m.put("initialized", b.isInitialized());
            m.put("execute", b.isExecute());
            m.put("write", b.isWrite());
            blocks.add(m);
        }
        root.put("blocks", blocks);
        MemoryBlock text = textBlock();
        if (text != null) {
            Map<String, Object> t = new LinkedHashMap<>();
            t.put("start", hex(text.getStart().getOffset()));
            t.put("end", hex(text.getEnd().getOffset() + 1));
            root.put("text", t);
        }
        root.put("functions", funcs);
        root.put("gaps", exportGaps(funcs));
        root.put("pointer_tables", exportPointerTables());

        try (Writer w = new OutputStreamWriter(new FileOutputStream(out), "UTF-8")) {
            writeJson(w, root);
        }
        println("ExportInventory: " + funcs.size() + " functions -> " + out);
    }

    // ------------------------------------------------------------------ functions

    private Map<String, Object> exportFunction(Function f) throws Exception {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("addr", hex(f.getEntryPoint().getOffset()));
        m.put("name", f.getName());
        if (f.isThunk()) {
            m.put("thunk", true);
            Function target = f.getThunkedFunction(true);
            if (target != null) m.put("thunk_target", target.getName());
        }
        if (f.isExternal()) m.put("external", true);
        List<List<String>> ranges = new ArrayList<>();
        for (AddressRange r : f.getBody().getAddressRanges()) {
            ranges.add(List.of(hex(r.getMinAddress().getOffset()), hex(r.getMaxAddress().getOffset() + 1)));
        }
        m.put("ranges", ranges);

        Set<String> callees = new TreeSet<>();
        for (Function c : f.getCalledFunctions(monitor)) callees.add(hex(c.getEntryPoint().getOffset()));
        m.put("callees", callees);
        Set<String> callers = new TreeSet<>();
        for (Function c : f.getCallingFunctions(monitor)) callers.add(hex(c.getEntryPoint().getOffset()));
        m.put("callers", callers);

        List<Map<String, Object>> calls = new ArrayList<>();
        List<Map<String, Object>> indirect = new ArrayList<>();
        List<Map<String, Object>> jumps = new ArrayList<>();
        Set<String> imports = new TreeSet<>();
        Set<String> strings = new LinkedHashSet<>();
        Map<String, int[]> reads = new TreeMap<>();
        Map<String, int[]> writes = new TreeMap<>();
        boolean fp = false;

        InstructionIterator it = listing.getInstructions(f.getBody(), true);
        while (it.hasNext()) {
            Instruction ins = it.next();
            monitor.checkCancelled();
            String mnemonic = ins.getMnemonicString();
            if (isX87(mnemonic)) fp = true;

            FlowType flow = ins.getFlowType();
            if (flow.isCall()) {
                Map<String, Object> call = new LinkedHashMap<>();
                call.put("site", hex(ins.getAddress().getOffset()));
                Set<String> targets = new TreeSet<>();
                boolean external = false;
                for (Reference r : refs.getReferencesFrom(ins.getAddress())) {
                    if (!r.getReferenceType().isCall()) continue;
                    Address to = r.getToAddress();
                    if (to == null) continue;
                    if (to.isExternalAddress()) {
                        external = true;
                        Symbol s = currentProgram.getSymbolTable().getPrimarySymbol(to);
                        if (s != null) imports.add(importName(s.getName(true)));
                    } else if (functions.getFunctionContaining(to) != null) {
                        targets.add(hex(to.getOffset()));
                    }
                }
                if (flow.isComputed()) {
                    Map<String, Object> ind = indirectTargets(ins);
                    ind.put("site", hex(ins.getAddress().getOffset()));
                    List<String> resolved = new ArrayList<>(targets);
                    if (!resolved.isEmpty()) ind.put("resolved", resolved);
                    indirect.add(ind);
                    for (Object o : (List<?>) ind.get("targets")) targets.add((String) o);
                } else if (ins.getFlows() != null) {
                    for (Address a : ins.getFlows()) {
                        if (a.isExternalAddress()) {
                            external = true;
                            Symbol s = currentProgram.getSymbolTable().getPrimarySymbol(a);
                            if (s != null) imports.add(importName(s.getName(true)));
                        } else {
                            targets.add(hex(a.getOffset()));
                        }
                    }
                }
                if (!targets.isEmpty()) {
                    call.put("targets", new ArrayList<>(targets));
                    calls.add(call);
                }
            }

            // A computed jump through a pointer table is a switch: record its cases so a port can
            // write the match without re-deriving the table.
            if (flow.isJump() && flow.isComputed()) {
                Map<String, Object> j = indirectTargets(ins);
                j.put("site", hex(ins.getAddress().getOffset()));
                if (!((List<?>) j.get("targets")).isEmpty()) jumps.add(j);
            }

            for (Reference r : ins.getReferencesFrom()) {
                Address to = r.getToAddress();
                if (to == null || !memory.contains(to)) continue;
                Data d = dataAt(to);
                if (d != null && d.hasStringValue()) {
                    Object v = d.getValue();
                    if (v != null) {
                        String s = v.toString();
                        if (!s.isEmpty()) strings.add(s.length() > 200 ? s.substring(0, 200) : s);
                    }
                }
            }

            addGlobalRefs(ins, reads, writes);

            for (PcodeOp op : ins.getPcode()) {
                int opc = op.getOpcode();
                if (opc != PcodeOp.LOAD && opc != PcodeOp.STORE) continue;
                Varnode off = op.getInput(1);
                Long base = addressOf(off);
                if (base == null || base < IMAGE_MIN || base >= IMAGE_MAX) continue;
                if (f.getBody().contains(toAddr(base))) continue;   // own code, not a global
                int size = opc == PcodeOp.LOAD ? op.getOutput().getSize() : op.getInput(2).getSize();
                Map<String, int[]> map = opc == PcodeOp.LOAD ? reads : writes;
                String key = hex(base);
                int[] cur = map.get(key);
                if (cur == null) map.put(key, new int[] { size });
                else cur[0] = Math.max(cur[0], size);
            }
        }

        m.put("calls", calls);
        m.put("indirect", indirect);
        m.put("jumps", jumps);
        m.put("imports", imports);
        m.put("strings", strings);
        m.put("globals_r", globalMap(reads));
        m.put("globals_w", globalMap(writes));
        m.put("fp", fp);
        m.put("decompile_failed", decompileFailed(f));
        return m;
    }

    /**
     * Data operands that point into writable memory. Ghidra's references carry the exact address and
     * access direction even when the p-code has folded the address into a larger expression; the
     * operand's size bits give the access width.
     */
    private void addGlobalRefs(Instruction ins, Map<String, int[]> reads, Map<String, int[]> writes) {
        for (int oi = 0; oi < ins.getNumOperands(); oi++) {
            int type = ins.getOperandType(oi);
            // Dynamic operands do not carry the size bits in Ghidra; their printed form does.
            String rep = ins.getDefaultOperandRepresentation(oi).toLowerCase(Locale.ROOT);
            int size = rep.contains("tbyte ptr") ? 10
                    : rep.contains("qword ptr") ? 8
                    : rep.contains("dword ptr") ? 4
                    : rep.contains("word ptr") ? 2
                    : rep.contains("byte ptr") ? 1 : 4;
            for (Reference r : ins.getOperandReferences(oi)) {
                Address to = r.getToAddress();
                if (to == null || to.isExternalAddress() || !memory.contains(to)) continue;
                MemoryBlock block = memory.getBlock(to);
                if (block == null || block.isExecute() || !block.isWrite()) continue;
                RefType t = r.getReferenceType();
                boolean write = t.isWrite();
                boolean read = t.isRead() || (!write && t.isData());
                if (!read && !write) continue;
                Map<String, int[]> map = write ? writes : reads;
                String key = hex(to.getOffset());
                int[] cur = map.get(key);
                if (cur == null) map.put(key, new int[] { size });
                else cur[0] = Math.max(cur[0], size);
                if (write && read) {
                    cur = reads.get(key);
                    if (cur == null) reads.put(key, new int[] { size });
                    else cur[0] = Math.max(cur[0], size);
                }
            }
            if (!OperandType.isDynamic(type)) continue;
            // An indexed access such as `[eax + 0x4e2eaa]` has no Address reference, only a scalar
            // displacement. It is still a reference to that global array, with the access direction
            // given by the operand itself.
            for (Object o : ins.getOpObjects(oi)) {
                long v = -1;
                if (o instanceof Address a) v = a.getOffset();
                else if (o instanceof Scalar sc) v = sc.getUnsignedValue();
                if (v < IMAGE_MIN || v >= IMAGE_MAX) continue;
                Address to = toAddr(v);
                if (!memory.contains(to)) continue;
                MemoryBlock block = memory.getBlock(to);
                if (block == null || block.isExecute() || !block.isWrite()) continue;
                RefType direction = ins.getOperandRefType(oi);
                boolean write = direction.isWrite();
                boolean read = direction.isRead() || direction.isData() || !write;
                Map<String, int[]> map = write ? writes : reads;
                String key = hex(v);
                int[] cur = map.get(key);
                if (cur == null) map.put(key, new int[] { size });
                else cur[0] = Math.max(cur[0], size);
                if (write && read) {
                    cur = reads.get(key);
                    if (cur == null) reads.put(key, new int[] { size });
                    else cur[0] = Math.max(cur[0], size);
                }
            }
        }
    }

    private List<Map<String, Object>> globalMap(Map<String, int[]> map) {
        List<Map<String, Object>> out = new ArrayList<>();
        for (Map.Entry<String, int[]> e : map.entrySet()) {
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("addr", e.getKey());
            m.put("size", e.getValue()[0]);
            out.add(m);
        }
        return out;
    }

    /** Targets of a computed call: references Ghidra resolved, plus pointer-table entries. */
    private Map<String, Object> indirectTargets(Instruction ins) {
        Map<String, Object> m = new LinkedHashMap<>();
        Set<String> targets = new TreeSet<>();
        Set<String> unknown = new TreeSet<>();
        for (Reference r : refs.getReferencesFrom(ins.getAddress())) {
            Address to = r.getToAddress();
            if (to == null || to.isExternalAddress()) continue;
            if (functions.getFunctionContaining(to) != null) targets.add(hex(to.getOffset()));
        }
        // call dword ptr [table + index*4] / call dword ptr [slot]
        Address table = tableBase(ins);
        boolean indexed = false;
        for (Object o : ins.getOpObjects(0)) {
            if (o instanceof Register r && !r.getName().equalsIgnoreCase("CS") && !r.getName().equalsIgnoreCase("DS")
                    && !r.getName().equalsIgnoreCase("ES") && !r.getName().equalsIgnoreCase("FS")
                    && !r.getName().equalsIgnoreCase("GS") && !r.getName().equalsIgnoreCase("SS"))
                indexed = true;
        }
        if (table != null) {
            int entries = indexed ? 256 : 1;
            for (int i = 0; i < entries; i++) {
                long a = table.getOffset() + i * 4L;
                long v;
                try {
                    v = memory.getInt(toAddr(a)) & 0xffffffffL;
                } catch (Exception e) {
                    break;
                }
                if (v == 0) {
                    if (indexed) unknown.add(hex(a));
                    continue;
                }
                if (functions.getFunctionContaining(toAddr(v)) != null) targets.add(hex(v));
                else if (!indexed) break;
            }
            if (indexed) m.put("table", hex(table.getOffset()));
        }
        m.put("targets", new ArrayList<>(targets));
        if (!unknown.isEmpty()) m.put("unresolved_slots", new ArrayList<>(unknown));
        List<String> referenced = new ArrayList<>();
        for (Reference r : ins.getReferencesFrom()) {
            if (r.getToAddress() != null) referenced.add(hex(r.getToAddress().getOffset()));
        }
        if (!referenced.isEmpty()) m.put("refs", referenced);
        return m;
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

    private static String importName(String name) {
        int i = name.lastIndexOf("::");
        return i < 0 ? name : name.substring(i + 2);
    }

    private boolean decompileFailed(Function f) {
        // The export script (ExportDecomp) records this; here we only flag functions with no
        // instructions at all, which the decompiler cannot handle either.
        return !listing.getInstructions(f.getBody(), true).hasNext();
    }

    private static boolean isX87(String m) {
        String[] prefixes = { "fld", "fst", "fild", "fist", "fadd", "fsub", "fmul", "fdiv", "fcom", "fucom",
            "fchs", "fabs", "fsqrt", "fscale", "frndint", "fprem", "fxch", "fnstsw", "fnstcw", "fldcw",
            "fwait", "finit", "fdecstp", "fincstp", "ffree", "ftst", "fxam", "f2xm1", "fyl2x", "fsin",
            "fcos", "fptan", "fpatan", "fcmov", "fbstp", "fbld", "fnstenv", "fldenv", "fsave", "frstor" };
        String s = m.toLowerCase(Locale.ROOT);
        for (String p : prefixes) if (s.startsWith(p)) return true;
        return false;
    }

    // ------------------------------------------------------------------ coverage audit

    private List<Map<String, Object>> exportGaps(List<Map<String, Object>> funcs) {
        MemoryBlock text = textBlock();
        if (text == null) return List.of();
        long start = text.getStart().getOffset();
        long end = text.getEnd().getOffset() + 1;
        AddressSet covered = new AddressSet();
        for (Map<String, Object> f : funcs) {
            Object ranges = f.get("ranges");
            if (!(ranges instanceof List<?> l)) continue;
            for (Object o : l) {
                List<?> r = (List<?>) o;
                covered.add(toAddr(parse((String) r.get(0))), toAddr(parse((String) r.get(1)) - 1));
            }
        }
        AddressSet gapSet = new AddressSet(toAddr(start), toAddr(end - 1)).subtract(covered);

        List<Map<String, Object>> out = new ArrayList<>();
        for (AddressRange r : gapSet.getAddressRanges()) {
            Map<String, Object> g = new LinkedHashMap<>();
            long a = r.getMinAddress().getOffset();
            long b = r.getMaxAddress().getOffset() + 1;
            g.put("start", hex(a));
            g.put("end", hex(b));
            g.put("size", b - a);
            Data d = dataAt(r.getMinAddress());
            if (d != null) {
                g.put("data", d.getDataType().getName() + " " + d.getLength());
            }
            List<String> from = new ArrayList<>();
            for (Reference ref : refs.getReferencesTo(r.getMinAddress())) {
                Address f = ref.getFromAddress();
                if (f != null && functions.getFunctionContaining(f) != null)
                    from.add(hex(f.getOffset()) + ":" + ref.getReferenceType().getName());
            }
            if (!from.isEmpty()) g.put("refs_to_start", from);
            // References from code into the gap: switch targets and pointer-table entries.
            List<Map<String, Object>> inRefs = new ArrayList<>();
            for (Address addr = r.getMinAddress(); addr.compareTo(r.getMaxAddress()) <= 0; addr = addr.add(1)) {
                for (Reference ref : refs.getReferencesTo(addr)) {
                    Address f = ref.getFromAddress();
                    if (f == null || functions.getFunctionContaining(f) == null) continue;
                    Map<String, Object> m = new LinkedHashMap<>();
                    m.put("from", hex(f.getOffset()));
                    m.put("to", hex(addr.getOffset()));
                    m.put("type", ref.getReferenceType().getName());
                    inRefs.add(m);
                }
            }
            if (!inRefs.isEmpty()) {
                g.put("refs", inRefs);
                g.put("refs_inside", inRefs.size());
            }
            // Instruction runs already disassembled inside the gap (without a function around them).
            List<List<String>> runs = new ArrayList<>();
            long runStart = -1, prevEnd = -1;
            for (Instruction ins : listing.getInstructions(new AddressSet(r.getMinAddress(), r.getMaxAddress()), true)) {
                long ia = ins.getAddress().getOffset();
                if (runStart < 0 || ia != prevEnd) {
                    if (runStart >= 0) runs.add(List.of(hex(runStart), hex(prevEnd)));
                    runStart = ia;
                }
                prevEnd = ia + ins.getLength();
            }
            if (runStart >= 0) runs.add(List.of(hex(runStart), hex(prevEnd)));
            if (!runs.isEmpty()) g.put("insn_runs", runs);
            out.add(g);
        }
        return out;
    }

    // ------------------------------------------------------------------ pointer tables

    /**
     * Arrays of 4-byte pointers into .text that the program image already contains. Tables filled at
     * start-up stay zero here; the indirect call sites list those slots as unresolved.
     */
    private List<Map<String, Object>> exportPointerTables() {
        MemoryBlock text = textBlock();
        if (text == null) return List.of();
        long textStart = text.getStart().getOffset();
        long textEnd = text.getEnd().getOffset() + 1;
        List<Map<String, Object>> out = new ArrayList<>();
        for (MemoryBlock block : memory.getBlocks()) {
            if (block.isExecute() || !block.isInitialized() || !block.isWrite()) continue;
            long start = block.getStart().getOffset();
            long end = block.getEnd().getOffset() + 1;
            long runStart = -1;
            List<String> targets = new ArrayList<>();
            for (long a = start; a + 4 <= end; a += 4) {
                long v;
                try {
                    v = memory.getInt(toAddr(a)) & 0xffffffffL;
                } catch (Exception e) {
                    v = 0;
                }
                boolean pointer = v >= textStart && v < textEnd && functions.getFunctionContaining(toAddr(v)) != null;
                if (pointer) {
                    if (runStart < 0) runStart = a;
                    targets.add(hex(v));
                } else if (runStart >= 0) {
                    if (targets.size() >= 3) {
                        Map<String, Object> t = new LinkedHashMap<>();
                        t.put("start", hex(runStart));
                        t.put("count", targets.size());
                        t.put("targets", targets);
                        out.add(t);
                    }
                    runStart = -1;
                    targets = new ArrayList<>();
                }
            }
            if (runStart >= 0 && targets.size() >= 3) {
                Map<String, Object> t = new LinkedHashMap<>();
                t.put("start", hex(runStart));
                t.put("count", targets.size());
                t.put("targets", targets);
                out.add(t);
            }
        }
        return out;
    }

    // ------------------------------------------------------------------ helpers

    /** The executable block holding the game code. */
    private MemoryBlock textBlock() {
        MemoryBlock best = null;
        for (MemoryBlock b : memory.getBlocks()) {
            if (!b.isExecute() || !b.isInitialized()) continue;
            if (best == null || b.getSize() > best.getSize()) best = b;
        }
        return best;
    }

    private Data dataAt(Address a) {
        try {
            return listing.getDataContaining(a);
        } catch (Exception e) {
            return null;
        }
    }

    /** The constant address an address expression is based on, if any. */
    private Long addressOf(Varnode v) {
        if (v == null) return null;
        if (v.isAddress()) return v.getAddress().getOffset();
        if (v.isConstant()) {
            long val = v.getOffset();
            return val >= IMAGE_MIN && val < IMAGE_MAX ? val : null;
        }
        PcodeOp def = v.getDef();
        if (def == null) return null;
        switch (def.getOpcode()) {
            case PcodeOp.INT_ADD, PcodeOp.INT_SUB, PcodeOp.INT_MULT, PcodeOp.PTRSUB, PcodeOp.PTRADD,
                    PcodeOp.CAST, PcodeOp.INT_ZEXT, PcodeOp.INT_SEXT -> {
                for (int i = 0; i < def.getNumInputs(); i++) {
                    Long b = addressOf(def.getInput(i));
                    if (b != null) return b;
                }
                return null;
            }
            default -> {
                return null;
            }
        }
    }

    private static long parse(String hex) {
        return Long.parseLong(hex.startsWith("0x") ? hex.substring(2) : hex, 16);
    }

    private static String hex(long v) {
        return String.format("0x%x", v);
    }

    // ------------------------------------------------------------------ minimal JSON writer

    @SuppressWarnings("unchecked")
    private static void writeJson(Writer w, Object o) throws IOException {
        if (o == null) {
            w.write("null");
        } else if (o instanceof String s) {
            w.write('"');
            for (int i = 0; i < s.length(); i++) {
                char c = s.charAt(i);
                switch (c) {
                    case '"' -> w.write("\\\"");
                    case '\\' -> w.write("\\\\");
                    case '\n' -> w.write("\\n");
                    case '\r' -> w.write("\\r");
                    case '\t' -> w.write("\\t");
                    default -> {
                        if (c < 0x20) w.write(String.format("\\u%04x", (int) c));
                        else w.write(c);
                    }
                }
            }
            w.write('"');
        } else if (o instanceof Boolean || o instanceof Number) {
            w.write(o.toString());
        } else if (o instanceof Map<?, ?> m) {
            w.write('{');
            boolean first = true;
            for (Map.Entry<?, ?> e : m.entrySet()) {
                if (!first) w.write(',');
                first = false;
                writeJson(w, e.getKey().toString());
                w.write(':');
                writeJson(w, e.getValue());
            }
            w.write('}');
        } else if (o instanceof Iterable<?> it) {
            w.write('[');
            boolean first = true;
            for (Object e : it) {
                if (!first) w.write(',');
                first = false;
                writeJson(w, e);
            }
            w.write(']');
        } else {
            writeJson(w, o.toString());
        }
    }
}
