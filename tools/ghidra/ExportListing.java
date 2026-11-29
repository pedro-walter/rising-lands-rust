// Exports the disassembly of every executable block, one instruction per line, for `rl-tool slice`
// (batch P2-07):
//
//   ExportListing.java <out.txt>
//
// Each line is `<hex address> <instruction>` as Ghidra prints it, without symbols (the slice puts our
// names in). The slice picks a function's lines from the `ranges` column of inventory/functions.csv.
// The output is derived from the game: keep it under local/ and never commit it.
import ghidra.app.script.GhidraScript;
import ghidra.program.model.listing.*;
import ghidra.program.model.mem.*;
import java.io.*;

public class ExportListing extends GhidraScript {
    @Override
    public void run() throws Exception {
        String[] args = getScriptArgs();
        if (args.length != 1) throw new IllegalArgumentException("usage: ExportListing.java <out.txt>");
        Listing listing = currentProgram.getListing();
        int n = 0;
        try (PrintWriter w = new PrintWriter(new BufferedWriter(new FileWriter(args[0])))) {
            for (MemoryBlock b : currentProgram.getMemory().getBlocks()) {
                if (!b.isExecute()) continue;
                for (Instruction ins : listing.getInstructions(new ghidra.program.model.address.AddressSet(b.getStart(), b.getEnd()), true)) {
                    monitor.checkCancelled();
                    w.printf("%06x %s%n", ins.getAddress().getOffset(), ins.toString());
                    n++;
                }
            }
            if (w.checkError()) throw new IOException("could not write " + args[0]);
        }
        println("ExportListing: " + n + " instructions");
    }
}
