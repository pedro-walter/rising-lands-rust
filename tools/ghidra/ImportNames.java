// Pushes our names into the Ghidra program, so that the exported decompilation and every later
// `rl-tool slice` read with them (batch P2-07).
//
//   ImportNames.java <functions.csv> <globals.csv>
//
// functions.csv: each row with a `name` (other than Ghidra's own FUN_/thunk_/caseD_ style names)
// renames the function at `addr`, and `notes` becomes its plate comment. globals.csv: each named row
// gets a primary label at `addr` and `notes` as an end-of-line comment; a row whose `type` is a plain
// integer (u8 u16 u32 i8 i16 i32) with a matching `size` also gets that data type.
//
// setup-re.sh runs it in the read-only export session, after ExportInventory has created the missed
// entries, so nothing is saved to the project. Run it from the Script Manager to see the names in
// the GUI (then the project is changed; `setup-re.sh --reanalyze` starts over).
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.*;
import ghidra.program.model.data.*;
import ghidra.program.model.listing.*;
import ghidra.program.model.symbol.*;
import java.nio.file.*;
import java.util.*;

public class ImportNames extends GhidraScript {
    /** One CSV record (RFC 4180 quoting, no newlines inside fields: our CSVs have none). */
    static List<String> fields(String line) {
        List<String> out = new ArrayList<>();
        StringBuilder b = new StringBuilder();
        boolean q = false;
        for (int i = 0; i < line.length(); i++) {
            char c = line.charAt(i);
            if (q) {
                if (c == '"' && i + 1 < line.length() && line.charAt(i + 1) == '"') {
                    b.append('"');
                    i++;
                } else if (c == '"') q = false;
                else b.append(c);
            } else if (c == '"') q = true;
            else if (c == ',') {
                out.add(b.toString());
                b.setLength(0);
            } else b.append(c);
        }
        out.add(b.toString());
        return out;
    }

    static List<Map<String, String>> read(String path) throws Exception {
        List<String> lines = Files.readAllLines(Paths.get(path));
        List<String> head = fields(lines.get(0));
        List<Map<String, String>> rows = new ArrayList<>();
        for (String l : lines.subList(1, lines.size())) {
            if (l.isEmpty()) continue;
            List<String> f = fields(l);
            Map<String, String> m = new HashMap<>();
            for (int i = 0; i < head.size(); i++) m.put(head.get(i), i < f.size() ? f.get(i) : "");
            rows.add(m);
        }
        return rows;
    }

    /** Ghidra's own names, which the CSV carries over when nobody has named the function yet. */
    static boolean generated(String name) {
        return name.isEmpty() || name.matches("(FUN|thunk_FUN|caseD|switchD|LAB|DAT|entry)(_.*)?");
    }

    static DataType intType(String t) {
        switch (t.trim()) {
            case "u8": return ByteDataType.dataType;
            case "i8": return SignedByteDataType.dataType;
            case "u16": return WordDataType.dataType;
            case "i16": return SignedWordDataType.dataType;
            case "u32": return DWordDataType.dataType;
            case "i32": return SignedDWordDataType.dataType;
            default: return null;
        }
    }

    @Override
    public void run() throws Exception {
        String[] args = getScriptArgs();
        if (args.length != 2) throw new IllegalArgumentException("usage: ImportNames.java <functions.csv> <globals.csv>");
        FunctionManager fm = currentProgram.getFunctionManager();
        SymbolTable st = currentProgram.getSymbolTable();
        Listing listing = currentProgram.getListing();
        int fn = 0, gl = 0, typed = 0;
        for (Map<String, String> r : read(args[0])) {
            String name = r.getOrDefault("name", "");
            if (generated(name)) continue;
            Function f = fm.getFunctionAt(toAddr(Long.decode(r.get("addr"))));
            if (f == null) {
                println("ImportNames: no function at " + r.get("addr") + " for " + name);
                continue;
            }
            if (f.isThunk()) continue; // named after its target already
            f.setName(name, SourceType.USER_DEFINED);
            String notes = r.getOrDefault("notes", "");
            if (!notes.isEmpty()) f.setComment(notes);
            fn++;
        }
        for (Map<String, String> r : read(args[1])) {
            String name = r.getOrDefault("name", "");
            if (name.isEmpty()) continue;
            Address a = toAddr(Long.decode(r.get("addr")));
            Symbol s = st.createLabel(a, name, SourceType.USER_DEFINED);
            s.setPrimary();
            String notes = r.getOrDefault("notes", "");
            if (!notes.isEmpty()) listing.setComment(a, CodeUnit.EOL_COMMENT, notes);
            gl++;
            DataType t = intType(r.getOrDefault("type", ""));
            String size = r.getOrDefault("size", "");
            if (t != null && !size.isEmpty() && Long.decode(size) == t.getLength()) {
                try {
                    listing.clearCodeUnits(a, a.add(t.getLength() - 1), false);
                    listing.createData(a, t);
                    typed++;
                } catch (Exception e) {
                    println("ImportNames: could not type " + name + ": " + e.getMessage());
                }
            }
        }
        println("ImportNames: " + fn + " functions, " + gl + " globals, " + typed + " typed");
    }
}
