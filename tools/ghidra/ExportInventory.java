// Exports Ghidra's view of every function as JSON for tools/inventory.py (batch P2-02).
//
//   ExportInventory.java <out.json> [extra-entries.txt]
//
// The optional second argument lists extra function entries (one hex address per line) that
// tools/inventory.py found and Ghidra's analysis did not; they are created in memory only (run the
// script with -readOnly) so that they are decompiled and exported like the others.
//
// Per function: entry, name, body address ranges, decompiled line count and whether decompiling
// failed, and every reference from an instruction in the body: target, Ghidra's reference type,
// the import name for references to EXTERNAL addresses, and whether the target is a defined string.
// Nothing here is filtered: tools/inventory.py decides what is a callee, a data reference or junk,
// and checks it against its own disassembly. The output is derived from the game: keep it under
// local/ and never commit it.
import ghidra.app.decompiler.*;
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.*;
import ghidra.program.model.listing.*;
import ghidra.program.model.symbol.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;

public class ExportInventory extends GhidraScript {
    private static String hex(long v) {
        return String.format("\"0x%06x\"", v);
    }

    private static String str(String s) {
        StringBuilder b = new StringBuilder("\"");
        for (char c : s.toCharArray()) {
            if (c == '"' || c == '\\') b.append('\\').append(c);
            else if (c < 0x20 || c > 0x7e) b.append(String.format("\\u%04x", (int) c));
            else b.append(c);
        }
        return b.append('"').toString();
    }

    @Override
    public void run() throws Exception {
        String[] args = getScriptArgs();
        if (args.length < 1) throw new IllegalArgumentException("usage: ExportInventory.java <out.json> [extra.txt]");
        FunctionManager fm = currentProgram.getFunctionManager();
        Listing listing = currentProgram.getListing();
        ReferenceManager rm = currentProgram.getReferenceManager();
        int created = 0;
        Set<Address> made = new HashSet<>();
        if (args.length > 1) {
            for (String line : Files.readAllLines(Paths.get(args[1]))) {
                line = line.trim();
                if (line.isEmpty()) continue;
                Address a = toAddr(Long.decode(line));
                if (fm.getFunctionAt(a) != null) continue;
                if (listing.getInstructionAt(a) == null) disassemble(a);
                Function old = fm.getFunctionContaining(a);
                if (old != null) {
                    // A missed entry inside another function's body: give the bytes to the new one.
                    old.setBody(old.getBody().subtract(new AddressSet(a, old.getBody().getMaxAddress())));
                }
                if (createFunction(a, null) != null) {
                    created++;
                    made.add(a);
                }
                else println("could not create a function at " + a);
            }
        }
        DecompInterface di = new DecompInterface();
        di.openProgram(currentProgram);
        try (PrintWriter w = new PrintWriter(new BufferedWriter(new FileWriter(args[0])))) {
            w.println("{\"created\": " + created + ", \"functions\": [");
            boolean first = true;
            for (Function f : fm.getFunctions(true)) {
                monitor.checkCancelled();
                if (f.isExternal()) continue;
                w.print(first ? "" : ",\n");
                first = false;
                w.print("{\"entry\": " + hex(f.getEntryPoint().getOffset()) + ", \"name\": " + str(f.getName())
                        + ", \"thunk\": " + f.isThunk() + ", \"created\": " + made.contains(f.getEntryPoint())
                        + ", \"ranges\": [");
                boolean fr = true;
                for (AddressRange r : f.getBody()) {
                    w.print((fr ? "" : ", ") + "[" + hex(r.getMinAddress().getOffset()) + ", "
                            + hex(r.getMaxAddress().getOffset() + 1) + "]");
                    fr = false;
                }
                DecompileResults res = di.decompileFunction(f, 60, monitor);
                boolean ok = res.decompileCompleted();
                int lines = ok ? res.getDecompiledFunction().getC().split("\n", -1).length - 1 : 0;
                w.print("], \"lines\": " + lines + ", \"failed\": " + !ok + ", \"refs\": [");
                boolean frf = true;
                for (Instruction ins : listing.getInstructions(f.getBody(), true)) {
                    for (Reference ref : rm.getReferencesFrom(ins.getAddress())) {
                        Address to = ref.getToAddress();
                        String ext = "";
                        if (to.isExternalAddress()) {
                            Symbol s = currentProgram.getSymbolTable().getPrimarySymbol(to);
                            ext = s == null ? "?" : s.getName();
                        } else if (!to.isMemoryAddress()) continue;
                        Data d = to.isMemoryAddress() ? listing.getDataAt(to) : null;
                        boolean string = d != null && d.hasStringValue();
                        w.print((frf ? "" : ", ") + "[" + hex(ins.getAddress().getOffset()) + ", "
                                + (to.isExternalAddress() ? "null" : hex(to.getOffset())) + ", "
                                + str(ref.getReferenceType().getName()) + ", " + str(ext) + ", " + string + "]");
                        frf = false;
                    }
                }
                w.print("]}");
            }
            w.println("\n]}");
            if (w.checkError()) throw new IOException("could not write " + args[0]);
        } finally {
            di.dispose();
        }
        println("ExportInventory: created " + created + " functions");
    }
}
