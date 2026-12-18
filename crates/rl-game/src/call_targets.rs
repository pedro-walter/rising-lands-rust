//! P5-03: every guest address a port calls is a port, so that no guest code can run.
//!
//! Reads the crate's own sources and `inventory/functions.csv` (both committed). Each
//! [`Ctx::call`](crate::port::Ctx::call) (and `Resumable::call`) whose target is written in the
//! source, as a literal or a `const`, must be an installed port whose inventory row is `ported` or
//! `verified`. A target read from guest memory (a pointer) cannot be checked here: every such call
//! is listed in [`POINTER_FED`] with what stores the pointer, and a new one fails until it is
//! listed. The replays are the evidence for those: the machine stops on a call of no port.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Calls whose target is read from guest memory: (file under `src/`, the argument as written,
/// what stores the pointer). The targets the scenarios reach are ports.
const POINTER_FED: &[(&str, &str, &str)] = &[
    ("ai/planner.rs", "handler", "the squad kind's handler, from the exe's handler table"),
    ("ai/tasks.rs", "cmd", "the AI task's command routine, from the exe's command table"),
    ("crt/console.rs", "f", "a C runtime hook (console lock, unlock, find), set by the runtime's start-up"),
    ("crt/console.rs", "hook", "the console getch/putch hook of the C runtime"),
    ("crt/heap.rs", "f", "the heap lock and unlock hooks of the C runtime"),
    ("crt/io.rs", "f", "a C runtime hook (file table lock, console find and close, errno record, fd allocator)"),
    ("crt/io.rs", "release", "the console close hook of the C runtime"),
    ("crt/io.rs", "find", "the console find hook of the C runtime"),
    ("crt/io.rs", "hook", "the console write hook of the C runtime"),
    ("crt/matherr.rs", "f", "the math error handler of the C runtime"),
    ("crt/printf.rs", "putc", "the put routine a printf entry stores in its record"),
    ("crt/printf.rs", "f", "the float formatting hook of the C runtime"),
    ("crt/scanf.rs", "f", "the get/unget routines a scanf entry stores in its record; the strtod hook"),
    ("crt/startup.rs", "win_main", "`WinMain`, from the start-up's pointer"),
    ("crt/startup.rs", "f", "the C runtime's init and exit routine tables"),
    ("crt/stdio.rs", "addr", "`call1`: a C runtime hook or routine passed to it"),
    ("crt/stdio.rs", "f", "the errno record routine of the C runtime"),
    ("crt/stdio.rs", "rec", "the errno record routine of the C runtime"),
    ("crt/stdio.rs", "find", "the console find hook of the C runtime"),
    ("crt/stdio.rs", "hook", "the console read and write hooks of the C runtime"),
    ("multiplayer/dplay_calls.rs", "*target", "the `EnumSessions`/`EnumPlayers` callback the game passed"),
    ("port.rs", "addr", "`Resumable::call` passing its own target on to `Ctx::call`"),
    ("port.rs", "proc", "the window procedure of the window class the game registered"),
    ("text.rs", "proc", "a `GetProcAddress` result (the host never returns a guest address)"),
    ("text.rs", "f", "the glyph width and draw routines, from the exe's tables per script"),
];

/// Literal targets that are guest code on purpose: (address, why).
const GUEST_ON_PURPOSE: &[(u32, &str)] =
    &[(0x492c4e, "`int 6` of `fdiv` forms 1 and 3, where the original faults; no caller passes them")];

fn src_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// `src` with comments, string and char literals blanked (their bytes become spaces, newlines kept).
fn code_only(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = b.to_vec();
    let blank = |out: &mut Vec<u8>, from: usize, to: usize| {
        for c in &mut out[from..to] {
            if *c != b'\n' {
                *c = b' ';
            }
        }
    };
    let mut i = 0;
    while i < b.len() {
        if b[i..].starts_with(b"//") {
            let end = b[i..].iter().position(|&c| c == b'\n').map_or(b.len(), |n| i + n);
            blank(&mut out, i, end);
            i = end;
        } else if b[i..].starts_with(b"/*") {
            let (mut depth, mut j) = (0, i);
            while j < b.len() {
                if b[j..].starts_with(b"/*") {
                    depth += 1;
                    j += 2;
                } else if b[j..].starts_with(b"*/") {
                    depth -= 1;
                    j += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    j += 1;
                }
            }
            blank(&mut out, i, j);
            i = j;
        } else if b[i] == b'r' && (b.get(i + 1) == Some(&b'"') || b.get(i + 1) == Some(&b'#')) && !ident(b, i) {
            // A raw string: r"..", r#".."#.
            let hashes = b[i + 1..].iter().take_while(|&&c| c == b'#').count();
            if b.get(i + 1 + hashes) != Some(&b'"') {
                i += 1;
                continue;
            }
            let close: Vec<u8> = std::iter::once(b'"').chain(std::iter::repeat_n(b'#', hashes)).collect();
            let start = i + 2 + hashes;
            let end = (start..b.len()).find(|&j| b[j..].starts_with(&close)).unwrap() + close.len();
            blank(&mut out, i, end);
            i = end;
        } else if b[i] == b'"' {
            let mut j = i + 1;
            while b[j] != b'"' {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            blank(&mut out, i, j + 1);
            i = j + 1;
        } else if b[i] == b'\'' {
            // A char literal ('x', '\n', '\''), else a lifetime.
            let len = if b.get(i + 1) == Some(&b'\\') {
                (i + 2..b.len()).find(|&j| b[j] == b'\'').map(|j| j + 1 - i)
            } else {
                let c = std::str::from_utf8(&b[i + 1..]).ok().and_then(|s| s.chars().next());
                c.filter(|c| b.get(i + 1 + c.len_utf8()) == Some(&b'\'')).map(|c| c.len_utf8() + 2)
            };
            match len {
                Some(n) => {
                    blank(&mut out, i, i + n);
                    i += n;
                }
                None => i += 1,
            }
        } else {
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

/// Whether the byte before `i` continues an identifier (so `b[i]` is not the start of a token).
fn ident(b: &[u8], i: usize) -> bool {
    i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')
}

/// `code` without the items under `#[cfg(test)]` (or `#[cfg(any(test, ..))]`).
fn without_tests(code: &str) -> String {
    let b = code.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while let Some(n) = code[i..].find("#[cfg(") {
        let at = i + n;
        let attr_end = at + code[at..].find(']').unwrap() + 1;
        let attr = &code[at..attr_end];
        out.push_str(&code[i..at]);
        if !(attr.starts_with("#[cfg(test)") || attr.starts_with("#[cfg(any(test")) {
            out.push_str(attr);
            i = attr_end;
            continue;
        }
        // Skip the item: to its `;`, or through the braces it opens first.
        let mut j = attr_end;
        while j < b.len() && b[j] != b'{' && b[j] != b';' {
            j += 1;
        }
        if j < b.len() && b[j] == b'{' {
            let mut depth = 0;
            loop {
                match b[j] {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
        }
        i = (j + 1).min(b.len());
    }
    out.push_str(&code[i..]);
    out
}

/// The first argument of each call: `.call(ARG, ..` and the `call1(ctx, ARG, ..)` helper of
/// `crt/stdio.rs`.
fn call_args(code: &str) -> Vec<String> {
    let mut args = Vec::new();
    for pat in [".call(", "call1(ctx,"] {
        let mut from = 0;
        while let Some(n) = code[from..].find(pat) {
            let start = from + n + pat.len();
            from = start;
            if pat == "call1(ctx," && ident(code.as_bytes(), start - pat.len()) {
                continue;
            }
            let mut depth = 0;
            let end = code[start..]
                .char_indices()
                .find(|&(_, c)| {
                    match c {
                        '(' | '[' | '{' => depth += 1,
                        ')' | ']' | '}' if depth > 0 => depth -= 1,
                        ',' | ')' if depth == 0 => return true,
                        _ => {}
                    }
                    false
                })
                .map_or(code.len(), |(k, _)| start + k);
            args.push(code[start..end].split_whitespace().collect::<Vec<_>>().join(" "));
        }
    }
    args
}

fn hex(s: &str) -> Option<u32> {
    u32::from_str_radix(&s.strip_prefix("0x")?.replace('_', ""), 16).ok()
}

/// `const NAME: u32 = 0x..;` across the sources: every value each name has.
fn consts(code: &BTreeMap<String, String>) -> BTreeMap<String, BTreeSet<u32>> {
    let mut out: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    for c in code.values() {
        for part in c.split("const ").skip(1) {
            let Some((name, rest)) = part.split_once(": u32 = ") else { continue };
            let Some(value) = rest.split(';').next().and_then(|v| hex(v.trim())) else { continue };
            if name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
                out.entry(name.to_string()).or_default().insert(value);
            }
        }
    }
    out
}

/// `inventory/functions.csv`: address -> status.
fn inventory() -> BTreeMap<u32, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../inventory/functions.csv");
    let text = std::fs::read_to_string(path).unwrap();
    let mut rows = Vec::new();
    let (mut row, mut field, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut field)),
            '\n' if !quoted => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            '\r' if !quoted => {}
            _ => field.push(c),
        }
    }
    let header = &rows[0];
    let col = |name: &str| header.iter().position(|h| h == name).unwrap();
    let (addr, status) = (col("addr"), col("status"));
    rows[1..].iter().filter_map(|r| Some((hex(r.get(addr)?)?, r.get(status)?.clone()))).collect()
}

#[test]
fn every_call_target_written_in_the_source_is_a_port() {
    let mut files = Vec::new();
    sources(&src_dir(), &mut files);
    let code: BTreeMap<String, String> = files
        .iter()
        .map(|p| {
            let rel = p.strip_prefix(src_dir()).unwrap().to_string_lossy().replace('\\', "/");
            (rel, without_tests(&code_only(&std::fs::read_to_string(p).unwrap())))
        })
        .filter(|(rel, _)| !rel.ends_with("tests.rs") && !rel.ends_with("_tests.rs") && rel != "call_targets.rs")
        .collect();
    let consts = consts(&code);
    let inventory = inventory();
    let mut problems = Vec::new();
    let mut targets = BTreeSet::new();
    let mut fed = BTreeSet::new();
    for (file, c) in &code {
        for arg in call_args(c) {
            let values = if let Some(v) = hex(&arg) {
                BTreeSet::from([v])
            } else if let Some(v) = consts.get(&arg) {
                v.clone()
            } else if arg.starts_with('"') || arg.trim().is_empty() {
                continue; // a COM method by name (blanked string), not a guest address
            } else {
                fed.insert((file.clone(), arg.clone()));
                continue;
            };
            for v in values {
                targets.insert(v);
                if GUEST_ON_PURPOSE.iter().any(|g| g.0 == v) {
                    continue;
                }
                let port = crate::port::find(v);
                let status = inventory.get(&v).map_or("no row", |s| s.as_str());
                if port.is_none() || !matches!(status, "ported" | "verified") {
                    problems
                        .push(format!("{file}: call to {v:#x} ({arg}): port {}, inventory {status}", port.is_some()));
                }
            }
        }
    }
    let listed: BTreeSet<(String, String)> = POINTER_FED.iter().map(|p| (p.0.to_string(), p.1.to_string())).collect();
    for f in fed.difference(&listed) {
        problems.push(format!("{}: call through `{}` is not in POINTER_FED", f.0, f.1));
    }
    for f in listed.difference(&fed) {
        problems.push(format!("POINTER_FED lists {} `{}`, which no longer calls", f.0, f.1));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(targets.len() >= 15, "the parser found too few targets: {targets:x?}");
}

#[test]
fn the_parser_sees_through_comments_strings_and_tests() {
    let src = "fn a(ctx: &mut Ctx) {\n    // ctx.call(0x1, ..)\n    let s = \"ctx.call(0x2, \";\n    let c = '{';\n    ctx.call(0x3, Regs::default(), &[]);\n    ctx.call(f(x, y), r, &[]);\n}\n#[cfg(test)]\nmod tests {\n    fn b() { ctx.call(0x4, r, &[]); }\n}\nfn c() { call1(ctx, SET, 1); }\n";
    let args = call_args(&without_tests(&code_only(src)));
    assert_eq!(args, ["0x3", "f(x, y)", "SET"]);
}

#[cfg(test)]
mod parser_tests {
    use super::*;

    #[test]
    fn code_only_blanks_nested_comments_raw_strings_and_char_literals() {
        let src = "a /* x /* y */ z */ b\nlet s = r\"raw \\\"q\\\"\";\nlet t = r##\"x\"#y\"##;\nfn r#type() {}\nlet c = '\\''; let d = 'x'; let l: &'a u8;\n";
        let c = code_only(src);
        assert!(c.starts_with("a ") && c.contains(" b\n"), "{c:?}");
        assert!(!c.contains('x') || c.contains("fn r#"));
        assert!(c.contains("fn r#type"), "raw string keeps the code after r##");
    }

    #[test]
    fn without_tests_keeps_other_cfg_items() {
        let src = "#[cfg(unix)]\nfn kept() {}\n#[cfg(test)]\nmod t { fn x() {} }\nfn last() {}";
        let out = without_tests(src);
        assert!(out.contains("fn kept()") && out.contains("fn last()"));
        assert!(!out.contains("mod t"));
    }

    #[test]
    fn call_args_reads_nested_and_empty_arguments() {
        let src =
            "fn f() { ctx.call(  , r, &[]); ctx.call(a[1, 2], r, &[]); call1(ctx, 0x5, 1); xcall1(ctx, 0x6, 1); }";
        let args = call_args(&code_only(src));
        assert_eq!(args, ["", "a[1, 2]", "0x5"]);
    }

    #[test]
    fn consts_and_inventory_parse_the_tables() {
        let mut code = BTreeMap::new();
        code.insert(
            "a.rs".to_string(),
            "const FOO: u32 = 0x10; const bar: u32 = 0x20; const FOO: u32 = 0x30;".to_string(),
        );
        let c = consts(&code);
        assert_eq!(c["FOO"], BTreeSet::from([0x10, 0x30]));
        assert!(!c.contains_key("bar"));
        let inv = inventory();
        assert!(!inv.is_empty());
    }
}
