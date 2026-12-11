//! `rl-tool difftest --synthetic N`: difftests functions no scenario runs, on calls made up by a
//! generator per function ([`generate`]). Each call is run by the original on an emulated machine
//! (`rl_hybrid::synthetic`), which gives a fixture, and the fixture is then run by the port, with
//! the same comparison as a recorded call's.
//!
//! The calls depend on the seed, the address and the call's number only, so a run can be repeated
//! (and a failing call found again: `--only K`). With `local/disasm.txt` the report also says how
//! much of the function the calls ran: its instructions never run, and its conditional jumps that
//! always went the same way.

use crate::Res;
use rl_game::difftest::{Options, run};
use rl_game::port::Port;
use rl_hybrid::synthetic::{NoFixture, Runner};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

mod generate;

pub struct SyntheticArgs {
    pub calls: u64,
    pub seed: u64,
    /// This call only.
    pub only: Option<u64>,
    pub install: PathBuf,
    pub disc: PathBuf,
    /// `local/` (the disassembly).
    pub local: PathBuf,
    pub inventory: PathBuf,
}

/// What became of one function's calls.
#[derive(Default)]
struct Outcome {
    passed: u64,
    /// The first reports of failed calls, and how many failed.
    failed: u64,
    reports: Vec<String>,
    /// Calls the original does not return from, by why, with the first one's number.
    none: BTreeMap<String, (u64, u64)>,
    /// How much of the function ran, in words.
    coverage: String,
}

/// Returns whether every port passed (and has calls).
pub fn cmd_synthetic(a: &SyntheticArgs, ports: &[String], opts: &Options, jobs: usize) -> Res<bool> {
    let mut which: Vec<&'static Port> = Vec::new();
    for s in ports {
        match s.as_str() {
            "all" => which.extend(
                generate::ADDRESSES
                    .iter()
                    .map(|x| rl_game::port::find(*x).ok_or(format!("{x:#x} is not ported")))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            s => which.push(crate::difftest::find_port(s).ok_or_else(|| format!("no port matches `{s}`"))?),
        }
    }
    if which.is_empty() {
        return Err("--synthetic needs at least one address or name, or `all`".into());
    }
    let opts = &Options { all_host_calls: true, ..opts.clone() };
    let listing = std::fs::read_to_string(a.local.join("disasm.txt")).unwrap_or_default();
    let inventory = std::fs::read_to_string(&a.inventory).unwrap_or_default();
    let inventory = crate::slice::Inventory::parse(&inventory, "");
    let results = crate::replay::par_map(&which, jobs, |p| {
        let ranges = inventory.funcs.iter().find(|f| f.addr == p.addr).map_or(&[][..], |f| &f.ranges);
        one(a, p, opts, &instructions(&listing, ranges))
    });
    let mut ok = true;
    for (p, r) in which.iter().zip(results) {
        let o = r?;
        for r in &o.reports {
            println!("{r}");
        }
        let state = if o.failed == 0 && o.passed > 0 { "pass" } else { "FAIL" };
        ok &= state == "pass";
        let none: String = o.none.iter().map(|(why, (n, at))| format!("; {n} {why} (first: call {at})")).collect();
        println!("{:#x} {}: {}/{} {state}{none}{}", p.addr, p.name, o.passed, o.passed + o.failed, o.coverage);
    }
    Ok(ok)
}

fn one(a: &SyntheticArgs, p: &'static Port, opts: &Options, code: &[(u32, bool)]) -> Result<Outcome, String> {
    let userdir = std::env::temp_dir().join(format!("rl-synthetic-{}-{:x}", std::process::id(), p.addr));
    std::fs::create_dir_all(&userdir).map_err(|e| e.to_string())?;
    let r = calls(a, p, opts, code, &userdir);
    let _ = std::fs::remove_dir_all(&userdir);
    r
}

fn calls(
    a: &SyntheticArgs,
    p: &'static Port,
    opts: &Options,
    code: &[(u32, bool)],
    userdir: &Path,
) -> Result<Outcome, String> {
    let mut runner = Runner::new(&a.install.join("RISING.EXE"), &a.install, &a.disc, userdir, !code.is_empty())?;
    let mut o = Outcome::default();
    for i in a.only.map_or(0..a.calls, |k| k..k + 1) {
        let call = generate::generate(p.addr, a.seed, i, runner.control_word())
            .ok_or_else(|| format!("{:#x}: no generator of synthetic calls (rl-tool, synthetic::generate)", p.addr))?;
        match runner.record(p.addr, &call) {
            Ok(mut fx) => {
                fx.call = i;
                let r = run(p, &fx, opts);
                if r.passed() {
                    o.passed += 1;
                } else {
                    o.failed += 1;
                    if o.reports.len() < 3 {
                        o.reports.push(format!("{r}\n  entry {:x?}\n  x87 {:x?}", fx.entry, fx.fpu.map(|f| f[0])));
                    }
                }
            }
            Err(e) => {
                let why = match e {
                    NoFixture::Fault(e, at) => format!("fault in the original ({e} at {at:#x})"),
                    NoFixture::Hang(at) => format!("hang in the original ({at:#x})"),
                };
                o.none.entry(why).or_insert((0, i)).0 += 1;
            }
        }
    }
    o.coverage = coverage(code, &runner.steps.borrow());
    Ok(o)
}

/// The instructions of the disassembly listing inside `ranges`, with whether each is a
/// conditional jump.
fn instructions(listing: &str, ranges: &[(u32, u32)]) -> Vec<(u32, bool)> {
    listing
        .lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            let a = u32::from_str_radix(w.next()?, 16).ok()?;
            let op = w.next()?;
            let inside = ranges.iter().any(|(from, to)| (*from..*to).contains(&a));
            inside.then(|| (a, op.starts_with('J') && op != "JMP"))
        })
        .collect()
}

/// What of `code` is in `steps` (pairs of instructions run one after the other), in words.
fn coverage(code: &[(u32, bool)], steps: &BTreeSet<(u32, u32)>) -> String {
    if code.is_empty() {
        return String::new();
    }
    let ran: BTreeSet<u32> = steps.iter().map(|s| s.1).collect();
    let list = |v: Vec<u32>| v.iter().map(|a| format!(" {a:x}")).collect::<String>();
    let never: Vec<u32> = code.iter().map(|c| c.0).filter(|a| !ran.contains(a)).collect();
    let one_way = code.iter().filter(|c| c.1 && steps.range((c.0, 0)..=(c.0, u32::MAX)).count() == 1);
    let one_way: Vec<u32> = one_way.map(|c| c.0).collect();
    let mut s = format!("; {} of {} instructions run", code.len() - never.len(), code.len());
    if !never.is_empty() {
        s += &format!("\n    never run:{}", list(never));
    }
    if !one_way.is_empty() {
        s += &format!("\n    jumps that went one way only:{}", list(one_way));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_names_what_did_not_run() {
        let listing =
            "401000 TEST EAX,EAX\n401002 JZ 0x401005\n401004 NOP\n401005 JMP 0x401007\n401007 RET\n402000 NOP\n";
        let code = instructions(listing, &[(0x401000, 0x401008)]);
        assert_eq!(
            code,
            [(0x401000, false), (0x401002, true), (0x401004, false), (0x401005, false), (0x401007, false)]
        );
        let steps = BTreeSet::from([(0, 0x401000), (0x401000, 0x401002), (0x401002, 0x401005), (0x401005, 0x401007)]);
        assert_eq!(
            coverage(&code, &steps),
            "; 4 of 5 instructions run\n    never run: 401004\n    jumps that went one way only: 401002"
        );
        let mut all = steps;
        all.extend([(0x401002, 0x401004), (0x401004, 0x401005)]);
        assert_eq!(coverage(&code, &all), "; 5 of 5 instructions run");
        assert_eq!(coverage(&[], &all), "");
    }
}
