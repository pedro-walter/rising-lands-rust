//! The ledger of retired fixtures, `inventory/retired_fixtures.csv`: recorded calls that cannot check a
//! port any more, why, and the unit test that does it instead (P6-16). It is part of the program, so that a
//! difftest on another machine leaves out the same ones.

use crate::Res;
use std::collections::{BTreeMap, BTreeSet};

const LEDGER: &str = include_str!("../../../inventory/retired_fixtures.csv");

/// Which of a function's fixtures are retired.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Calls {
    All,
    /// The numbers of the files.
    Some(BTreeSet<u64>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub calls: Calls,
    pub reason: String,
    /// The unit test that replaces them.
    pub test: String,
}

/// The retired fixtures by function address.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ledger(BTreeMap<u32, Entry>);

impl Ledger {
    /// The project's.
    pub(crate) fn load() -> Res<Ledger> {
        Ledger::parse(LEDGER)
    }

    pub(crate) fn parse(text: &str) -> Res<Ledger> {
        let mut rows = text.lines().filter(|l| !l.is_empty() && !l.starts_with('#'));
        if rows.next() != Some("addr,calls,reason,test") {
            return Err("retired fixtures: the columns are not addr,calls,reason,test".into());
        }
        let mut all = BTreeMap::new();
        for l in rows {
            let (addr, entry) = parse_row(l).ok_or_else(|| format!("retired fixtures: a wrong line: {l}"))?;
            if all.insert(addr, entry).is_some() {
                return Err(format!("retired fixtures: {addr:#x} is there twice").into());
            }
        }
        Ok(Ledger(all))
    }

    /// Whether file `n` of the function at `addr` is retired.
    pub(crate) fn has(&self, addr: u32, n: u64) -> bool {
        self.0.get(&addr).is_some_and(|e| match &e.calls {
            Calls::All => true,
            Calls::Some(v) => v.contains(&n),
        })
    }

    /// Whether every fixture of the function at `addr` is retired.
    pub(crate) fn has_all(&self, addr: u32) -> bool {
        self.0.get(&addr).is_some_and(|e| e.calls == Calls::All)
    }
}

/// `addr,calls,reason,test`; the reason may have commas in it.
fn parse_row(l: &str) -> Option<(u32, Entry)> {
    let (addr, l) = l.split_once(',')?;
    let (calls, l) = l.split_once(',')?;
    let (reason, test) = l.rsplit_once(',')?;
    let addr = u32::from_str_radix(addr.strip_prefix("0x")?, 16).ok()?;
    let calls = match calls {
        "all" => Calls::All,
        v => Calls::Some(v.split(' ').map(|n| n.parse().ok()).collect::<Option<_>>()?),
    };
    let (reason, test) = (reason.trim(), test.trim());
    (!reason.is_empty() && test.contains("::"))
        .then(|| (addr, Entry { calls, reason: reason.into(), test: test.into() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Whether a source file under `dir` has a test function called `name`.
    fn has_test(dir: &Path, name: &str) -> bool {
        std::fs::read_dir(dir).unwrap().any(|e| {
            let p = e.unwrap().path();
            if p.is_dir() {
                return has_test(&p, name);
            }
            let is_it = |s: String| {
                let mut above = "";
                s.lines().map(str::trim).any(|l| {
                    let hit = above == "#[test]" && l.starts_with(&format!("fn {name}("));
                    above = l;
                    hit
                })
            };
            p.extension().is_some_and(|x| x == "rs") && std::fs::read_to_string(p).is_ok_and(is_it)
        })
    }

    fn test_exists(path: &str) -> bool {
        let (krate, name) = (path.split("::").next().unwrap(), path.rsplit("::").next().unwrap());
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(krate.replace('_', "-")).join("src");
        src.is_dir() && has_test(&src, name)
    }

    #[test]
    fn the_projects_ledger_names_tests_that_exist() {
        for (addr, e) in Ledger::load().unwrap().0 {
            assert!(test_exists(&e.test), "{addr:#x}: no test {}", e.test);
        }
        assert!(test_exists("rl_tool::retired::tests::the_projects_ledger_names_tests_that_exist"));
        assert!(!test_exists("rl_tool::retired::tests::test_exists"), "not a test");
        assert!(!test_exists("rl_nothing::x"));
    }

    #[test]
    fn a_ledger_says_which_calls_are_retired() {
        let head = "# why\naddr,calls,reason,test\n";
        let l = Ledger::parse(&format!("{head}0x401000,all,\"no, address\",a::b\n0x401010,0 12,no address,a::c\n"))
            .unwrap();
        assert!(l.has(0x401000, 5) && l.has_all(0x401000));
        assert!(l.has(0x401010, 12) && !l.has(0x401010, 1) && !l.has_all(0x401010));
        assert!(!l.has(0x401020, 0));
        for bad in [
            "0x401000,all,,a::b",
            "0x401000,all,why,",
            "0x401000,all,why,name",
            "0x401000,,why,a::b",
            "0x401000,1;2,why,a::b",
            "401000,all,why,a::b",
            "0x401000,all",
            "0x401000,all,why,a::b\n0x401000,1,why,a::b",
        ] {
            assert!(Ledger::parse(&format!("{head}{bad}\n")).is_err(), "{bad}");
        }
        assert!(Ledger::parse("").is_err());
    }
}
