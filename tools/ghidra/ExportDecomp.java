// Exports all function decompilations to a single C file. Arguments: the output path and, optionally,
// a file of extra function entries (one hex address per line, from tools/inventory.py) to create first
// (in memory only: run with -readOnly). The output is derived from the game: keep it under local/ and
// never commit it.
import ghidra.app.script.GhidraScript;
import ghidra.app.decompiler.*;
import ghidra.program.model.address.*;
import ghidra.program.model.listing.*;
import java.io.*;
import java.nio.file.*;

public class ExportDecomp extends GhidraScript {
    @Override
    public void run() throws Exception {
        String[] args = getScriptArgs();
        if (args.length < 1) throw new IllegalArgumentException("usage: ExportDecomp.java <out.c> [extra.txt]");
        String out = args[0];
        FunctionManager fm = currentProgram.getFunctionManager();
        if (args.length > 1) {
            for (String line : Files.readAllLines(Paths.get(args[1]))) {
                line = line.trim();
                if (line.isEmpty()) continue;
                Address a = toAddr(Long.decode(line));
                if (fm.getFunctionAt(a) != null) continue;
                if (currentProgram.getListing().getInstructionAt(a) == null) disassemble(a);
                Function old = fm.getFunctionContaining(a);
                if (old != null) old.setBody(old.getBody().subtract(new AddressSet(a, old.getBody().getMaxAddress())));
                if (createFunction(a, null) == null) println("could not create a function at " + a);
            }
        }
        DecompInterface di = new DecompInterface();
        di.openProgram(currentProgram);
        try (PrintWriter w = new PrintWriter(new FileWriter(out))) {
            for (Function f : fm.getFunctions(true)) {
                monitor.checkCancelled();
                DecompileResults r = di.decompileFunction(f, 60, monitor);
                w.println("// ==== " + f.getName() + " @ " + f.getEntryPoint() + " ====");
                if (r.decompileCompleted()) w.println(r.getDecompiledFunction().getC());
                else w.println("// decompile failed: " + r.getErrorMessage());
            }
            if (w.checkError()) throw new IOException("could not write " + out);
        } finally {
            di.dispose();
        }
    }
}
