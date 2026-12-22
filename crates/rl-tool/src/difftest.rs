//! `rl-tool difftest` (`rl_game::difftest`): fixtures, recorded calls of the original's functions,
//! through the ports. The fixtures were captured in the emulator (git tag `emu-final`).

use crate::Res;
use rl_game::difftest::{Fixture, Options, run};
use rl_game::port::{PORTS, Port};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(crate) fn game_bin() -> Res<PathBuf> {
    if let Some(p) = std::env::var_os("RL_GAME_BIN") {
        return Ok(p.into());
    }
    let me = std::env::current_exe()?;
    let p = me.with_file_name(format!("rising-lands{}", std::env::consts::EXE_SUFFIX));
    if !p.exists() {
        return Err(
            format!("{} not found: build it (cargo build -p rising-lands) or set RL_GAME_BIN", p.display()).into()
        );
    }
    Ok(p)
}

/// Fixture files of `dir/<addr>`, in index order.
fn fixture_files(dir: &Path, addr: u32) -> Vec<PathBuf> {
    let d = dir.join(format!("{addr:#x}"));
    let mut v: Vec<(u64, PathBuf)> = std::fs::read_dir(d)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let p = e.ok()?.path();
            let n = p.file_name()?.to_str()?.strip_suffix(".bin")?.parse().ok()?;
            Some((n, p))
        })
        .collect();
    v.sort();
    v.into_iter().map(|x| x.1).collect()
}

/// The port named by `s`: an address or a suffix of its Rust path.
pub(crate) fn find_port(s: &str) -> Option<&'static Port> {
    if let Some(a) = s.strip_prefix("0x").and_then(|h| u32::from_str_radix(h, 16).ok()) {
        return rl_game::port::find(a);
    }
    PORTS.iter().find(|p| p.name == s || p.name.strip_suffix(s).is_some_and(|r| r.ends_with("::")))
}

pub struct DifftestArgs {
    pub dir: PathBuf,
    pub opts: Options,
    pub verbose: bool,
    /// Addresses or names; empty: every port.
    pub ports: Vec<String>,
    /// Threads; each runs one fixture at a time.
    pub jobs: usize,
}

/// One fixture's outcome: `Ok(None)` passed, `Ok(Some(report))` failed.
pub(crate) type FixtureResult = Result<Option<rl_game::difftest::Report>, String>;

/// Limits how many big fixtures are held at once. A fixture takes about three times its file
/// size in memory while it runs (the file, its runs, the replay's pages); the largest are over
/// 600 MB, so sixteen threads on the largest first could need tens of gigabytes. Fixtures of
/// [`Budget::BIG`] bytes or more take their size from the budget and wait for room.
pub(crate) struct Budget {
    free: std::sync::Mutex<u64>,
    room: std::sync::Condvar,
}

impl Budget {
    const BIG: u64 = 32 << 20;
    /// File bytes of big fixtures held at once (about 6 GB of memory).
    const TOTAL: u64 = 2 << 30;

    pub(crate) fn new() -> Budget {
        Budget { free: std::sync::Mutex::new(Self::TOTAL), room: std::sync::Condvar::new() }
    }

    /// Runs `f` once `size` fits in the budget (a fixture larger than the budget waits for all
    /// of it).
    pub(crate) fn with<R>(&self, size: u64, f: impl FnOnce() -> R) -> R {
        if size < Self::BIG {
            return f();
        }
        let take = size.min(Self::TOTAL);
        {
            let mut free = self.free.lock().expect("budget poisoned");
            while *free < take {
                free = self.room.wait(free).expect("budget poisoned");
            }
            *free -= take;
        }
        let r = f();
        *self.free.lock().expect("budget poisoned") += take;
        self.room.notify_all();
        r
    }
}

/// Reads `f` and runs it through `p`.
pub(crate) fn difftest_fixture(p: &Port, f: &Path, opts: &Options) -> FixtureResult {
    let bytes = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
    let fx = Fixture::from_bytes(&bytes).map_err(|e| format!("{}: {e}", f.display()))?;
    drop(bytes);
    if fx.addr != p.addr {
        return Err(format!("{}: fixture of {:#x}", f.display(), fx.addr));
    }
    let r = run(p, &fx, opts);
    Ok((!r.passed()).then_some(r))
}

/// The ports a difftest runs and their fixtures.
pub(crate) struct Plan {
    ports: Vec<&'static Port>,
    files: Vec<Vec<PathBuf>>,
}

impl Plan {
    pub(crate) fn new(a: &DifftestArgs) -> Res<Plan> {
        let mut ports: Vec<&'static Port> = Vec::new();
        if a.ports.is_empty() {
            ports.extend(PORTS.iter());
            ports.sort_by_key(|p| p.addr);
        }
        for s in &a.ports {
            ports.push(find_port(s).ok_or_else(|| format!("no port matches `{s}`"))?);
        }
        let files = ports.iter().map(|p| fixture_files(&a.dir, p.addr)).collect();
        Ok(Plan { ports, files })
    }

    /// Every (port, fixture) in order, with the fixture's size (its cost).
    pub(crate) fn items(&self) -> Vec<(&'static Port, &Path, u64)> {
        let mut v = Vec::new();
        for (p, fs) in self.ports.iter().zip(&self.files) {
            for f in fs {
                v.push((*p, f.as_path(), std::fs::metadata(f).map_or(0, |m| m.len())));
            }
        }
        v
    }

    /// Prints the failures and the summary from the results of [`Plan::items`], in their order.
    /// Returns whether every fixture passed.
    pub(crate) fn report(&self, a: &DifftestArgs, results: impl IntoIterator<Item = FixtureResult>) -> Res<bool> {
        let mut results = results.into_iter();
        let mut ok = true;
        let mut summary: BTreeMap<u32, String> = BTreeMap::new();
        for (p, files) in self.ports.iter().zip(&self.files) {
            if files.is_empty() {
                summary.insert(p.addr, format!("{:#x} {}: no fixtures in {}", p.addr, p.name, a.dir.display()));
                if !a.ports.is_empty() {
                    ok = false;
                }
                continue;
            }
            let (mut pass, mut shown) = (0, 0);
            for f in files {
                match results.next().ok_or("missing difftest result")?? {
                    None => pass += 1,
                    Some(r) if a.verbose || shown < 3 => {
                        shown += 1;
                        println!("{r}\n  ({})", f.display());
                    }
                    Some(_) => {}
                }
            }
            if pass != files.len() {
                ok = false;
            }
            let state = if pass == files.len() { "pass" } else { "FAIL" };
            summary.insert(p.addr, format!("{:#x} {}: {pass}/{} {state}", p.addr, p.name, files.len()));
        }
        for s in summary.values() {
            println!("{s}");
        }
        Ok(ok)
    }
}

/// Returns whether every fixture passed. The fixtures run on `jobs` threads, largest file first
/// (within a [`Budget`]); the output is the same as one thread's, in port and fixture order.
pub fn cmd_difftest(a: &DifftestArgs) -> Res<bool> {
    let plan = Plan::new(a)?;
    let items = plan.items();
    let budget = Budget::new();
    let results = crate::replay::par_map_costly_first(
        &items,
        a.jobs,
        |it| it.2,
        |&(p, f, size)| budget.with(size, || difftest_fixture(p, f, &a.opts)),
    );
    plan.report(a, results)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Big fixtures share the budget, and one larger than all of it still runs.
    #[test]
    fn budget_holds_big_fixtures_back() {
        let b = Budget::new();
        assert_eq!(b.with(10, || 1), 1);
        assert_eq!(b.with(Budget::TOTAL * 3, || 2), 2);
        let peak = std::sync::atomic::AtomicU64::new(0);
        let held = std::sync::atomic::AtomicU64::new(0);
        let size = Budget::TOTAL / 3;
        crate::replay::par_map(&[0; 12], 6, |_| {
            b.with(size, || {
                use std::sync::atomic::Ordering::SeqCst;
                let h = held.fetch_add(size, SeqCst) + size;
                peak.fetch_max(h, SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(5));
                held.fetch_sub(size, SeqCst);
            })
        });
        assert!(peak.into_inner() <= Budget::TOTAL);
        assert_eq!(*b.free.lock().unwrap(), Budget::TOTAL);
    }

    #[test]
    fn ports_are_found_by_address_and_name() {
        assert_eq!(find_port("0x4704dc").unwrap().name, "rl_game::rng::rand_with_flags");
        assert_eq!(find_port("rng::rand_with_flags").unwrap().addr, 0x4704dc);
        assert!(find_port("and_with_flags").is_none());
        for a in [0x46c11a, 0x41a08c, 0x442025] {
            assert!(rl_game::port::find(a).is_some(), "{a:#x} linked into rl-tool");
        }
    }

    /// A passing fixture of `rng::rand_with_flags` (0x4704dc).
    pub(crate) fn rng_fixture() -> Fixture {
        let entry = rl_game::port::Regs { esp: 0x0f0f_f000, eflags: 0x202, ..Default::default() };
        let mut exit = entry;
        exit.eax = 0x41a7;
        exit.esp += 4;
        Fixture {
            addr: 0x4704dc,
            call: 0,
            entry,
            exit,
            exit_eip: 0x401234,
            fpu: None,
            reads: vec![(0x497164, vec![1, 0, 0, 0]), (0x0f0f_f000, 0x401234u32.to_le_bytes().to_vec())],
            writes: vec![(0x497164, vec![0xa7, 0x41, 0, 0])],
            host: vec![],
        }
    }

    /// A fixture of the RNG written to disk, then difftested through the command.
    #[test]
    fn difftest_reads_fixture_directories() {
        let dir = std::env::temp_dir().join(format!("rl-tool-difftest-{}", std::process::id()));
        let d = dir.join("0x4704dc");
        std::fs::create_dir_all(&d).unwrap();
        let fx = rng_fixture();
        std::fs::write(d.join("0.bin"), fx.to_bytes()).unwrap();
        let args = |p: &str| DifftestArgs {
            dir: dir.clone(),
            opts: Options::default(),
            verbose: false,
            ports: vec![p.into()],
            jobs: 2,
        };
        assert!(cmd_difftest(&args("0x4704dc")).unwrap());
        let mut bad = fx;
        bad.exit.eax = 1;
        std::fs::write(d.join("1.bin"), bad.to_bytes()).unwrap();
        assert!(!cmd_difftest(&args("rng::rand_with_flags")).unwrap());
        assert!(!cmd_difftest(&args("0x46c11a")).unwrap(), "no fixtures is a failure when asked for");
        assert!(cmd_difftest(&args("nothing")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fixture_files_are_in_index_order() {
        let dir = std::env::temp_dir().join(format!("rl-tool-difftest-order-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("0x401000")).unwrap();
        for f in ["2.bin", "10.bin", "0.bin", "x.bin", "3.txt"] {
            std::fs::write(dir.join("0x401000").join(f), "").unwrap();
        }
        let names: Vec<String> = fixture_files(&dir, 0x401000)
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap().to_string())
            .collect();
        assert_eq!(names, ["0.bin", "2.bin", "10.bin"]);
        assert!(fixture_files(&dir, 0x999).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn difftest_rejects_bad_fixtures() {
        let dir = std::env::temp_dir().join(format!("rl-tool-difftest-bad-{}", std::process::id()));
        let d = dir.join("0x4704dc");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("0.bin"), b"garbage").unwrap();
        let a = DifftestArgs {
            dir: dir.clone(),
            opts: Options::default(),
            verbose: true,
            ports: vec!["0x4704dc".into()],
            jobs: 2,
        };
        assert!(cmd_difftest(&a).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
