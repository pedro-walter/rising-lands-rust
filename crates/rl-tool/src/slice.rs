//! `rl-tool slice`: what a porting agent reads about one function. The inventory row (ABI,
//! callers, callees, globals, notes), Ghidra's C from `local/decomp.c` and the disassembly from
//! `local/disasm.txt` (both written by `tools/setup-re.sh`), with addresses replaced by the names
//! in `inventory/functions.csv` and `inventory/globals.csv`. Compact on purpose: every line costs
//! the reader tokens.

use std::{collections::HashMap, fmt::Write as _, fs, path::PathBuf};

use crate::Res;

pub struct SliceArgs {
    pub targets: Vec<String>,
    /// Print the call sites in each caller instead of the function itself.
    pub callers: bool,
    pub asm_only: bool,
    /// Keep Ghidra's variable declarations and blank lines.
    pub full: bool,
    pub local: PathBuf,
    pub functions: PathBuf,
    pub globals: PathBuf,
}

/// One CSV record. Quoted fields may hold commas and doubled quotes; our CSVs have no newlines
/// inside fields.
pub fn csv_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match (quoted, c) {
            (true, '"') if it.peek() == Some(&'"') => {
                cur.push('"');
                it.next();
            }
            (true, '"') => quoted = false,
            (false, '"') => quoted = true,
            (false, ',') => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

/// The rows of a CSV file as maps from column name to value.
pub fn csv_rows(text: &str) -> Vec<HashMap<String, String>> {
    let mut lines = text.lines();
    let head = lines.next().map(csv_fields).unwrap_or_default();
    lines
        .filter(|l| !l.is_empty())
        .map(|l| head.iter().cloned().zip(csv_fields(l).into_iter().chain(std::iter::repeat(String::new()))).collect())
        .collect()
}

fn hex(s: &str) -> Option<u32> {
    let s = s.trim();
    u32::from_str_radix(s.strip_prefix("0x").unwrap_or(s), 16).ok()
}

/// Ghidra's own names, which the CSV carries over while nobody has named a function
/// (`tools/ghidra/ImportNames.java` skips the same ones).
pub fn generated_name(n: &str) -> bool {
    let base = n.split('_').next().unwrap_or("");
    n.is_empty() || n == "entry" || matches!(base, "FUN" | "thunk" | "caseD" | "switchD" | "LAB" | "DAT")
}

#[derive(Clone, Debug, Default)]
pub struct Func {
    pub addr: u32,
    pub row: HashMap<String, String>,
    pub ranges: Vec<(u32, u32)>,
    pub deps: Vec<u32>,
}

impl Func {
    fn get(&self, k: &str) -> &str {
        self.row.get(k).map(String::as_str).unwrap_or("")
    }

    /// Our name, if the function has one.
    pub fn name(&self) -> Option<&str> {
        let n = self.get("name");
        (!generated_name(n)).then_some(n)
    }
}

pub struct Global {
    pub addr: u32,
    pub size: Option<u32>,
    pub name: String,
}

/// The inventory with lookups by address, plus the callers of every function.
pub struct Inventory {
    pub funcs: Vec<Func>,
    by_addr: HashMap<u32, usize>,
    callers: HashMap<u32, Vec<u32>>,
    globals: Vec<Global>,
}

impl Inventory {
    pub fn parse(functions: &str, globals: &str) -> Inventory {
        let mut funcs = Vec::new();
        for row in csv_rows(functions) {
            let Some(addr) = row.get("addr").and_then(|a| hex(a)) else { continue };
            let ranges = row["ranges"]
                .split_whitespace()
                .filter_map(|r| {
                    let (a, b) = r.split_once('-')?;
                    Some((hex(a)?, hex(b)?))
                })
                .collect();
            let mut deps: Vec<u32> = row["callees"].split_whitespace().filter_map(hex).collect();
            for item in row.get("indirect").map(String::as_str).unwrap_or("").split_whitespace() {
                let targets = item.rsplit('=').next().unwrap_or("");
                deps.extend(targets.split('|').filter_map(hex));
            }
            funcs.push(Func { addr, row, ranges, deps });
        }
        let by_addr = funcs.iter().enumerate().map(|(i, f)| (f.addr, i)).collect();
        let mut callers: HashMap<u32, Vec<u32>> = HashMap::new();
        for f in &funcs {
            for d in &f.deps {
                let v = callers.entry(*d).or_default();
                if !v.contains(&f.addr) {
                    v.push(f.addr);
                }
            }
        }
        let mut globals: Vec<Global> = csv_rows(globals)
            .into_iter()
            .filter_map(|r| {
                let name = r.get("name")?.trim().to_string();
                (!name.is_empty()).then_some(())?;
                Some(Global { addr: hex(r.get("addr")?)?, size: r.get("size").and_then(|s| hex(s)), name })
            })
            .collect();
        globals.sort_by_key(|g| g.addr);
        Inventory { funcs, by_addr, callers, globals }
    }

    pub fn func(&self, addr: u32) -> Option<&Func> {
        self.by_addr.get(&addr).map(|&i| &self.funcs[i])
    }

    /// A function by entry address, by an address inside its body, or by name.
    pub fn find(&self, s: &str) -> Option<&Func> {
        if let Some(a) = s.strip_prefix("0x").and_then(hex) {
            return self
                .func(a)
                .or_else(|| self.funcs.iter().find(|f| f.ranges.iter().any(|&(lo, hi)| (lo..hi).contains(&a))));
        }
        self.funcs.iter().find(|f| f.name() == Some(s))
    }

    pub fn callers(&self, addr: u32) -> &[u32] {
        self.callers.get(&addr).map(Vec::as_slice).unwrap_or(&[])
    }

    /// The name for address `a`: a named function's entry, a named global, or an offset into a
    /// global of known size.
    pub fn symbol(&self, a: u32) -> Option<String> {
        if let Some(n) = self.func(a).and_then(Func::name) {
            return Some(n.to_string());
        }
        let i = self.globals.partition_point(|g| g.addr <= a);
        let g = self.globals.get(i.checked_sub(1)?)?;
        match a - g.addr {
            0 => Some(g.name.clone()),
            off if g.size.is_some_and(|s| off < s) => Some(format!("{}+{off:#x}", g.name)),
            _ => None,
        }
    }

    /// `0x... name` for a list.
    fn label(&self, a: u32) -> String {
        match self.symbol(a) {
            Some(n) => format!("{a:#x} {n}"),
            None => format!("{a:#x}"),
        }
    }

    /// Replaces Ghidra's `FUN_00xxxxxx` / `DAT_00xxxxxx` and hex literals that are known addresses.
    pub fn rename(&self, line: &str) -> String {
        let b = line.as_bytes();
        let mut out = String::with_capacity(line.len());
        let mut i = 0;
        while i < b.len() {
            let word_start = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
            if word_start {
                // `FUN_0046792c`, `DAT_004e2ea8`, `_DAT_...`, `PTR_DAT_...`: the last 8 hex digits.
                let id_end = i + b[i..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == b'_').count();
                let id = &line[i..id_end];
                if let Some(pos) = id.rfind('_')
                    && matches!(id[..pos].trim_start_matches('_'), "FUN" | "DAT")
                    && id.len() - pos == 9
                    && let Some(a) = hex(&id[pos + 1..])
                {
                    match self.symbol(a) {
                        Some(n) => out.push_str(&n),
                        None => out.push_str(id),
                    }
                    i = id_end;
                    continue;
                }
                if id.starts_with("0x") || id.starts_with("0X") {
                    let digits = id[2..].bytes().take_while(u8::is_ascii_hexdigit).count();
                    if digits == id.len() - 2 && digits > 0 {
                        let a = hex(id).unwrap_or(0);
                        match self.symbol(a) {
                            Some(n) => out.push_str(&n),
                            None if digits > 6 && id[2..].starts_with("00") => {
                                let _ = write!(out, "{a:#x}");
                            }
                            None => out.push_str(id),
                        }
                        i = id_end;
                        continue;
                    }
                }
                if id_end > i {
                    out.push_str(id);
                    i = id_end;
                    continue;
                }
            }
            let ch = line[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }
}

/// `local/decomp.c` split by function entry.
pub fn parse_decomp(text: &str) -> HashMap<u32, String> {
    let mut out = HashMap::new();
    let mut cur: Option<(u32, String)> = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("// ==== ") {
            if let Some((a, body)) = cur.take() {
                out.insert(a, body);
            }
            let addr = rest.rsplit(" @ ").next().and_then(|t| hex(t.trim_end_matches(" ====")));
            cur = addr.map(|a| (a, String::new()));
            continue;
        }
        if let Some((_, body)) = cur.as_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    if let Some((a, body)) = cur {
        out.insert(a, body);
    }
    out
}

/// Drops blank lines and the variable declarations Ghidra puts between `{` and the first blank
/// line, and the plate comment before the signature.
pub fn compact_c(c: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut in_decls = false;
    let mut seen_sig = false;
    for line in c.lines() {
        let t = line.trim();
        if !seen_sig {
            if t.is_empty() || t.starts_with("/*") || t.starts_with('*') {
                continue;
            }
            seen_sig = true;
        }
        if t == "{" && out.len() <= 2 && !in_decls {
            in_decls = true;
            out.push(line);
            continue;
        }
        if in_decls {
            if t.is_empty() {
                in_decls = false;
            }
            continue;
        }
        if !t.is_empty() {
            out.push(line);
        }
    }
    out
}

/// `local/disasm.txt`: address and instruction, sorted by address.
pub fn parse_listing(text: &str) -> Vec<(u32, &str)> {
    let mut v: Vec<(u32, &str)> =
        text.lines().filter_map(|l| l.split_once(' ').and_then(|(a, ins)| Some((hex(a)?, ins)))).collect();
    v.sort_by_key(|x| x.0);
    v
}

/// One instruction, shortened: lower case, no ` ptr`, no spaces around `+`/`*` in operands.
fn compact_asm(inv: &Inventory, ins: &str) -> String {
    let s = ins.to_ascii_lowercase().replace(" ptr ", " ").replace(" + ", "+").replace(" - ", "-");
    let s = match s.split_once(' ') {
        Some((m, ops)) => format!("{m} {}", ops.replace(',', ", ")),
        None => s,
    };
    inv.rename(&s)
}

fn asm_lines(inv: &Inventory, f: &Func, listing: &[(u32, &str)]) -> Vec<String> {
    let mut out = Vec::new();
    for &(lo, hi) in &f.ranges {
        let i = listing.partition_point(|x| x.0 < lo);
        let n = out.len();
        for &(a, ins) in listing[i..].iter().take_while(|x| x.0 < hi) {
            out.push(format!("{a:06x} {}", compact_asm(inv, ins)));
        }
        if out.len() == n {
            out.push(format!("{lo:06x}-{hi:06x} (not in the listing)"));
        }
    }
    out
}

fn header(inv: &Inventory, f: &Func, check: &Check) -> String {
    let mut s = String::new();
    let g = |k| f.get(k);
    let _ = writeln!(
        s,
        "## {:#x} {} [{} {}{}{}]",
        f.addr,
        f.name().unwrap_or("-"),
        g("region"),
        g("status"),
        if g("batch").is_empty() { String::new() } else { format!(" {}", g("batch")) },
        if g("subsystem").is_empty() { String::new() } else { format!(" {}", g("subsystem")) },
    );
    let abi = if g("abi").is_empty() { "?" } else { g("abi") };
    let _ = write!(s, "abi `{abi}` pop {} clobbers {}", or_dash(g("pop")), or_dash(g("clobbers")));
    if !g("abi_notes").is_empty() {
        let _ = write!(s, " ({})", g("abi_notes"));
    }
    let _ = write!(s, "; size {} lines {} level {} fp {}", g("size"), g("lines"), g("level"), g("fp"));
    match check(f.addr) {
        Some(c) => {
            let _ = writeln!(s, "; check {:#06x}_{:04x}", c >> 16, c & 0xffff);
        }
        None => s.push('\n'),
    }
    if !g("rust").is_empty() {
        let _ = writeln!(s, "rust: {}", g("rust"));
    }
    let list = |v: &[u32]| v.iter().map(|&a| inv.label(a)).collect::<Vec<_>>().join(", ");
    if !f.deps.is_empty() {
        let _ = writeln!(s, "calls: {}", list(&f.deps));
    }
    if !g("imports").is_empty() {
        let _ = writeln!(s, "imports: {}", g("imports"));
    }
    if g("indirect").contains("=?") {
        let _ = writeln!(s, "indirect: {}", g("indirect"));
    }
    let callers = inv.callers(f.addr);
    let _ = writeln!(s, "callers ({}): {}", callers.len(), list(&callers[..callers.len().min(12)]));
    for (k, label) in [("globals_r", "reads"), ("globals_w", "writes")] {
        let v: Vec<u32> = g(k).split_whitespace().filter_map(hex).collect();
        if !v.is_empty() {
            let _ = writeln!(s, "{label}: {}", list(&v));
        }
    }
    if !g("notes").is_empty() {
        let _ = writeln!(s, "notes: {}", g("notes"));
    }
    s
}

fn or_dash(s: &str) -> &str {
    if s.is_empty() { "-" } else { s }
}

/// The ways Ghidra's C may name `f` (its export name, our imported name).
fn c_names(f: &Func) -> Vec<String> {
    let mut v = vec![format!("FUN_{:08x}", f.addr)];
    if let Some(n) = f.name() {
        v.push(n.to_string());
    }
    v
}

/// The `#[port]` `check` value of a function (`rl_game::port::guard` of its first bytes in the exe).
pub type Check<'a> = dyn Fn(u32) -> Option<u32> + 'a;

pub fn render(
    a: &SliceArgs,
    inv: &Inventory,
    decomp: &HashMap<u32, String>,
    listing: &[(u32, &str)],
    check: &Check,
) -> Res<String> {
    let mut out = String::new();
    for t in &a.targets {
        let f = inv.find(t).ok_or_else(|| format!("{t}: no such function in the inventory"))?;
        out.push_str(&header(inv, f, check));
        if a.callers {
            let names = c_names(f);
            let call = format!("{:#x}", f.addr);
            for &c in inv.callers(f.addr) {
                let Some(cf) = inv.func(c) else { continue };
                let _ = writeln!(out, "-- caller {}", inv.label(c));
                match decomp.get(&c) {
                    Some(text) if !a.asm_only => {
                        let lines = compact_c(text);
                        // Each call line with two lines before it and one after.
                        let mut show = vec![false; lines.len()];
                        for (h, l) in lines.iter().enumerate() {
                            if names.iter().any(|n| contains_word(l, n)) {
                                show[h.saturating_sub(2)..(h + 2).min(lines.len())].fill(true);
                            }
                        }
                        let mut last = None;
                        for (i, l) in lines.iter().enumerate().filter(|(i, _)| show[*i]) {
                            if last.is_some_and(|p| i > p + 1) {
                                out.push_str("  ...\n");
                            }
                            let _ = writeln!(out, "{}", inv.rename(l));
                            last = Some(i);
                        }
                        if last.is_none() {
                            out.push_str("  (no call in Ghidra's C; indirect or tail jump)\n");
                        }
                    }
                    _ => {
                        for l in asm_lines(inv, cf, listing) {
                            if l.contains(&call) || f.name().is_some_and(|n| contains_word(&l, n)) {
                                let _ = writeln!(out, "{l}");
                            }
                        }
                    }
                }
            }
            continue;
        }
        if !a.asm_only {
            out.push_str("-- c\n");
            match decomp.get(&f.addr) {
                Some(text) if a.full => text.lines().for_each(|l| {
                    let _ = writeln!(out, "{}", inv.rename(l));
                }),
                Some(text) => compact_c(text).into_iter().for_each(|l| {
                    let _ = writeln!(out, "{}", inv.rename(l));
                }),
                None => out.push_str("(not in local/decomp.c)\n"),
            }
        }
        out.push_str("-- asm\n");
        if listing.is_empty() {
            out.push_str("(no local/disasm.txt: rerun tools/setup-re.sh)\n");
        } else {
            for l in asm_lines(inv, f, listing) {
                let _ = writeln!(out, "{l}");
            }
        }
    }
    Ok(out)
}

fn contains_word(hay: &str, w: &str) -> bool {
    hay.match_indices(w).any(|(i, _)| {
        let before = hay[..i].chars().next_back();
        let after = hay[i + w.len()..].chars().next();
        let id = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        !id(before) && !id(after)
    })
}

fn read(p: &std::path::Path) -> Res<String> {
    fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()).into())
}

pub fn cmd_slice(a: &SliceArgs) -> Res {
    let inv = Inventory::parse(&read(&a.functions)?, &read(&a.globals)?);
    let decomp = if a.asm_only && !a.callers {
        HashMap::new()
    } else {
        parse_decomp(&read(&a.local.join("decomp.c")).map_err(|e| format!("{e} (run tools/setup-re.sh)"))?)
    };
    let listing_text = fs::read_to_string(a.local.join("disasm.txt")).unwrap_or_default();
    let listing = parse_listing(&listing_text);
    // With RL_INSTALL set, the header gives the `check` value for `#[port]`.
    let exe = std::env::var_os("RL_INSTALL").and_then(|d| {
        let dir = fs::read_dir(d).ok()?;
        let p = dir
            .flatten()
            .map(|e| e.path())
            .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("rising.exe")))?;
        rl_mem::Flat::from_exe(&p).ok()
    });
    let check = |addr: u32| {
        use rl_mem::Mem;
        let m = exe.as_ref()?;
        let mut b = [0; rl_game::port::GUARD_LEN];
        m.rd_bytes(addr, &mut b);
        Some(rl_game::port::guard(&b))
    };
    print!("{}", render(a, &inv, &decomp, &listing, &check)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FUNCS: &str = "\
addr,region,size,ranges,lines,level,n_callers,callees,indirect,fp,imports,abi,pop,clobbers,abi_notes,globals_r,globals_w,subsystem,status,batch,name,rust,notes
0x401000,game,16,0x401000-0x401010,9,1,0,0x402000,0x401008:ptr=0x500000=0x403000|?,0,,eax,0,,,0x500000,,,todo,,FUN_00401000,,\"a, quoted \"\"note\"\"\"
0x402000,game,4,0x402000-0x402004,3,0,1,,,0,,eax -> eax,0,,,0x500004,0x500004,economy,ported,P2-07,stock_get,economy::get,
0x403000,game,4,0x403000-0x403004,3,0,1,,,0,,-,0,,,,,,todo,,,,
";
    const GLOBALS: &str = "addr,size,name,type,notes,source,refs\n0x500000,8,stock,u16[4],,x,\n0x500100,,flag,u8,,x,\n";
    const DECOMP: &str = "\
// ==== FUN_00401000 @ 00401000 ====
/* a plate comment */

void FUN_00401000(void)

{
  uint in_EAX;
  int iVar1;

  iVar1 = FUN_00402000(DAT_00500004);

  *(short *)0x500100 = 1;
  return;
}

// ==== stock_get @ 00402000 ====

int stock_get(void)
{
  return DAT_00500004;
}
";
    const LISTING: &str = "401000 PUSH EBX\n401001 MOV EAX,dword ptr [0x00500004]\n401006 CALL 0x00402000\n\
                           40100b MOV word ptr [EAX*0x2 + 0x500000],DX\n402000 MOV AX,word ptr [0x00500004]\n402003 RET\n";

    fn args(t: &[&str]) -> SliceArgs {
        SliceArgs {
            targets: t.iter().map(|s| s.to_string()).collect(),
            callers: false,
            asm_only: false,
            full: false,
            local: PathBuf::new(),
            functions: PathBuf::new(),
            globals: PathBuf::new(),
        }
    }

    #[test]
    fn csv_quotes_and_commas() {
        assert_eq!(csv_fields("a,\"b, c\",\"d \"\"e\"\"\",,"), ["a", "b, c", "d \"e\"", "", ""]);
    }

    #[test]
    fn symbols_cover_functions_globals_and_offsets() {
        let inv = Inventory::parse(FUNCS, GLOBALS);
        assert_eq!(inv.symbol(0x402000).as_deref(), Some("stock_get"));
        assert_eq!(inv.symbol(0x401000), None, "Ghidra names are not ours");
        assert_eq!(inv.symbol(0x500004).as_deref(), Some("stock+0x4"));
        assert_eq!(inv.symbol(0x500100).as_deref(), Some("flag"));
        assert_eq!(inv.symbol(0x500101), None, "unknown size: exact address only");
        assert_eq!(inv.callers(0x403000), [0x401000], "resolved indirect targets count as calls");
        assert_eq!(inv.find("stock_get").map(|f| f.addr), Some(0x402000));
        assert_eq!(inv.find("0x402002").map(|f| f.addr), Some(0x402000));
        assert_eq!(
            inv.rename("x = FUN_00402000(_DAT_00500000) + 0x00500100 + 0x41a7 + 0x0049a0c8;"),
            "x = stock_get(stock) + flag + 0x41a7 + 0x49a0c8;"
        );
    }

    #[test]
    fn slice_is_compact_and_named() {
        let inv = Inventory::parse(FUNCS, GLOBALS);
        let decomp = parse_decomp(DECOMP);
        let listing = parse_listing(LISTING);
        let out = render(&args(&["0x401000"]), &inv, &decomp, &listing, &|_| None).unwrap();
        assert!(out.contains("calls: 0x402000 stock_get, 0x403000\n"), "{out}");
        assert!(out.contains("notes: a, quoted \"note\"\n"), "{out}");
        assert!(out.contains("  iVar1 = stock_get(stock+0x4);\n"), "{out}");
        assert!(out.contains("  *(short *)flag = 1;\n"), "{out}");
        assert!(!out.contains("uint in_EAX"), "declarations dropped: {out}");
        assert!(!out.contains("plate comment"), "{out}");
        assert!(!out.contains("\n\n"), "no blank lines: {out}");
        assert!(out.contains("401001 mov eax, dword [stock+0x4]\n"), "{out}");
        assert!(out.contains("401006 call stock_get\n"), "{out}");
        assert!(out.contains("40100b mov word [eax*0x2+stock], dx\n"), "{out}");
        assert!(!out.contains("402003"), "only the function's own ranges: {out}");

        let mut a = args(&["stock_get"]);
        a.callers = true;
        let out = render(&a, &inv, &decomp, &listing, &|a| Some(a)).unwrap();
        assert!(out.contains("; check 0x0040_2000\n"), "{out}");
        assert!(out.contains("callers (1): 0x401000\n"), "{out}");
        assert!(out.contains("-- caller 0x401000\n"), "{out}");
        assert!(out.contains("  iVar1 = stock_get(stock+0x4);\n"), "{out}");
        assert!(!out.contains("-- asm"), "{out}");

        let mut a = args(&["0x402000"]);
        a.asm_only = true;
        let out = render(&a, &inv, &decomp, &listing, &|_| None).unwrap();
        assert!(!out.contains("-- c"), "{out}");
        assert!(out.contains("rust: economy::get\n"), "{out}");
    }

    #[test]
    fn slice_variants_and_files() {
        let inv = Inventory::parse(FUNCS, GLOBALS);
        let decomp = parse_decomp(DECOMP);
        let listing = parse_listing(LISTING);
        let mut a = args(&["0x401000"]);
        a.full = true;
        let out = render(&a, &inv, &decomp, &listing, &|_| None).unwrap();
        assert!(out.contains("uint in_EAX"), "{out}");
        let out = render(&args(&["0x403000"]), &inv, &decomp, &listing, &|_| None).unwrap();
        assert!(out.contains("(not in local/decomp.c)"), "{out}");
        let out = render(&args(&["0x401000"]), &inv, &decomp, &[], &|_| None).unwrap();
        assert!(out.contains("(no local/disasm.txt"), "{out}");
        assert!(render(&args(&["nope_fn"]), &inv, &decomp, &listing, &|_| None).is_err());
        // Callers of a function whose caller has no call in Ghidra's C, and the asm-only form.
        let mut a = args(&["0x403000"]);
        a.callers = true;
        let out = render(&a, &inv, &decomp, &listing, &|_| None).unwrap();
        assert!(out.contains("callers (1): 0x401000"), "{out}");
        a.asm_only = true;
        let out = render(&a, &inv, &decomp, &listing, &|_| None).unwrap();
        assert!(out.contains("-- caller 0x401000"), "{out}");
        let out = render(&a, &inv, &HashMap::new(), &listing, &|_| None).unwrap();
        assert!(out.contains("-- caller 0x401000"), "{out}");
        assert!(contains_word("a stock_get(b)", "stock_get") && !contains_word("xstock_get", "stock_get"));

        let d = std::env::temp_dir().join(format!("rl-tool-slice-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("f.csv"), FUNCS).unwrap();
        std::fs::write(d.join("g.csv"), GLOBALS).unwrap();
        let mut a = args(&["stock_get"]);
        a.functions = d.join("f.csv");
        a.globals = d.join("g.csv");
        a.local = d.clone();
        assert!(cmd_slice(&a).unwrap_err().to_string().contains("setup-re.sh"));
        a.asm_only = true;
        cmd_slice(&a).unwrap();
        std::fs::write(d.join("decomp.c"), DECOMP).unwrap();
        std::fs::write(d.join("disasm.txt"), LISTING).unwrap();
        a.asm_only = false;
        cmd_slice(&a).unwrap();
        a.callers = true;
        cmd_slice(&a).unwrap();
        a.functions = d.join("missing.csv");
        assert!(cmd_slice(&a).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }
}
