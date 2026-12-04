//! `rl-tool capture` and `rl-tool difftest` (`rl_game::difftest`, `rl_hybrid::capture`).
//!
//! Capture replays the scenarios' recordings (`scenarios/*.rec`) with the game binary
//! (`rising-lands`, next to this one or `RL_GAME_BIN`) headless with every port off and
//! `RL_CAPTURE` set, and checks each run's state hashes against the recording's (not with
//! `--no-check`). Up to `-j` runs go at once. With `--shards K` (default: `-j` when there are
//! more than 64 targets, else 1) the targets are split into K interleaved sets, each captured by
//! its own run of every scenario: a hooked call costs time in proportion to the number of entry
//! hooks (Unicorn walks the whole list), so K shards cut that cost per run by K² (`docs/HYBRID.md`
//! §5). Each run's fixtures are cached in `local/capture/<scenario>/` (`<scenario>@<k>of<K>/`
//! with shards); a run is repeated only when its targets or `-n` change (or with `--force`). The
//! cached runs are then merged into `<out>/<addr>/<n>.bin`, up to `n` per function, spread evenly
//! over the scenarios' fixtures.

use crate::Res;
use rl_game::difftest::{Fixture, Options, run};
use rl_game::port::{PORTS, Port};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

fn hex_addr(s: &str) -> Option<u32> {
    u32::from_str_radix(s.strip_prefix("0x").unwrap_or(s), 16).ok()
}

/// Every `game` function of `inventory/functions.csv`.
fn game_functions(inventory: &Path) -> Res<Vec<u32>> {
    let text = std::fs::read_to_string(inventory).map_err(|e| format!("{}: {e}", inventory.display()))?;
    Ok(text
        .lines()
        .skip(1)
        .filter_map(|l| {
            let mut f = l.split(',');
            let a = hex_addr(f.next()?)?;
            (f.next()? == "game").then_some(a)
        })
        .collect())
}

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

/// Up to `n` of `items`, evenly spread.
fn spread<T: Clone>(items: &[T], n: usize) -> Vec<T> {
    if items.len() <= n {
        return items.to_vec();
    }
    (0..n).map(|i| items[i * items.len() / n].clone()).collect()
}

pub struct CaptureArgs {
    pub scenario: String,
    /// Where the scenarios' recordings are (`scenarios/`).
    pub scenarios: PathBuf,
    pub n: usize,
    pub force: bool,
    pub out: PathBuf,
    pub cache: PathBuf,
    pub inventory: PathBuf,
    pub targets: Vec<u32>,
    /// Game runs at once.
    pub jobs: usize,
    /// Target sets (`None`: `jobs` above 64 targets, else 1).
    pub shards: Option<usize>,
    /// Check each run's state hashes against the recording's (costs the hashing, ~20-40%).
    pub check: bool,
}

/// One game run: a scenario and the targets of one shard.
struct Unit {
    scenario: String,
    dir: PathBuf,
    targets: Vec<u32>,
}

pub fn cmd_capture(a: &CaptureArgs) -> Res {
    let targets = if a.targets.is_empty() { game_functions(&a.inventory)? } else { a.targets.clone() };
    let which = if a.scenario == "all" { Vec::new() } else { vec![a.scenario.clone()] };
    let scenarios = crate::replay::pick(&a.scenarios, "rec", &which)?;
    let k = a.shards.unwrap_or(if targets.len() > 64 { a.jobs } else { 1 }).clamp(1, targets.len().max(1));
    let mut units = Vec::new();
    for s in &scenarios {
        for i in 0..k {
            let dir = if k == 1 { a.cache.join(s) } else { a.cache.join(format!("{s}@{}of{k}", i + 1)) };
            let targets = targets.iter().skip(i).step_by(k).copied().collect();
            units.push(Unit { scenario: s.clone(), dir, targets });
        }
    }
    let game = game_bin()?;
    let res = crate::replay::par_map(&units, a.jobs, |u| capture_run(a, &game, u).map_err(|e| e.to_string()));
    for (u, r) in units.iter().zip(res) {
        r.map_err(|e| format!("scenario {}: {e}", u.scenario))?;
    }
    // Merge.
    let mut total = 0;
    for t in &targets {
        let mut all: Vec<PathBuf> = Vec::new();
        for u in &units {
            all.extend(fixture_files(&u.dir.join("fixtures"), *t));
        }
        let d = a.out.join(format!("{t:#x}"));
        for old in fixture_files(&a.out, *t) {
            std::fs::remove_file(old)?;
        }
        if all.is_empty() {
            continue;
        }
        std::fs::create_dir_all(&d)?;
        for (i, p) in spread(&all, a.n).iter().enumerate() {
            std::fs::copy(p, d.join(format!("{i}.bin")))?;
            total += 1;
        }
        println!("{t:#x}: {} fixtures", all.len().min(a.n));
    }
    println!("{total} fixtures in {}", a.out.display());
    Ok(())
}

/// Runs the game for one unit unless its cached run is current.
fn capture_run(a: &CaptureArgs, game: &Path, u: &Unit) -> Res {
    let (s, dir) = (&u.scenario, &u.dir);
    let list: String = u.targets.iter().map(|t| format!("{t:#x}\n")).collect();
    let stamp = format!("n={}\n{list}", a.n);
    let stamp_file = dir.join("stamp.txt");
    if !a.force && std::fs::read_to_string(&stamp_file).is_ok_and(|t| t == stamp) {
        eprintln!("capture: {s} cached ({})", dir.display());
        return Ok(());
    }
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    std::fs::create_dir_all(dir.join("user"))?;
    let tfile = dir.join("targets.txt");
    std::fs::write(&tfile, &list)?;
    eprintln!("capture: replaying {s} ({} functions, {})", u.targets.len(), dir.display());
    {
        let log = std::fs::File::create(dir.join("game.log"))?;
        let mut cmd = Command::new(game);
        if a.check {
            cmd.env("RL_HASHES", dir.join("run.hashes"));
        } else {
            cmd.env_remove("RL_HASHES");
        }
        let st = cmd
            .env("RL_HEADLESS", "1")
            .env("RL_NATIVE", "none")
            .env("RL_TICKS", "1000000")
            .env("RL_REPLAY", a.scenarios.join(format!("{s}.rec")))
            .env_remove("RL_SCRIPT")
            .env("RL_USERDIR", dir.join("user"))
            .env("RL_CAPTURE", format!("@{}", tfile.display()))
            .env("RL_CAPTURE_N", a.n.to_string())
            .env("RL_CAPTURE_DIR", dir.join("fixtures"))
            .stderr(log)
            .status()?;
        if !st.success() {
            return Err(format!("game run failed ({st}), see {}", dir.join("game.log").display()).into());
        }
    }
    // Capture must not change the session: check it against the recording's state hashes.
    if a.check {
        let want = crate::replay::read_hashes(&a.scenarios.join(format!("{s}.hashes")))?;
        let got = crate::replay::read_hashes(&dir.join("run.hashes"))?;
        if let Some(f) = crate::replay::first_divergence(&want, &got) {
            eprintln!(
                "capture: WARNING {s} diverged from {s}.hashes at frame {f}: the fixtures are real calls, but not of the recorded session"
            );
        }
    }
    std::fs::write(&stamp_file, &stamp)?;
    eprintln!("capture: {s} done ({})", dir.display());
    Ok(())
}

/// The port named by `s`: an address or a suffix of its Rust path.
fn find_port(s: &str) -> Option<&'static Port> {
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
}

/// Returns whether every fixture passed.
pub fn cmd_difftest(a: &DifftestArgs) -> Res<bool> {
    let mut ports: Vec<&'static Port> = Vec::new();
    if a.ports.is_empty() {
        ports.extend(PORTS.iter());
        ports.sort_by_key(|p| p.addr);
    }
    for s in &a.ports {
        ports.push(find_port(s).ok_or_else(|| format!("no port matches `{s}`"))?);
    }
    let mut ok = true;
    let mut summary: BTreeMap<u32, String> = BTreeMap::new();
    for p in ports {
        let files = fixture_files(&a.dir, p.addr);
        if files.is_empty() {
            summary.insert(p.addr, format!("{:#x} {}: no fixtures in {}", p.addr, p.name, a.dir.display()));
            if !a.ports.is_empty() {
                ok = false;
            }
            continue;
        }
        let (mut pass, mut shown) = (0, 0);
        for f in &files {
            let fx = Fixture::from_bytes(&std::fs::read(f)?).map_err(|e| format!("{}: {e}", f.display()))?;
            if fx.addr != p.addr {
                return Err(format!("{}: fixture of {:#x}", f.display(), fx.addr).into());
            }
            let r = run(p, &fx, &a.opts);
            if r.passed() {
                pass += 1;
            } else if a.verbose || shown < 3 {
                shown += 1;
                println!("{r}\n  ({})", f.display());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_picks_evenly() {
        assert_eq!(spread(&[1, 2, 3], 5), [1, 2, 3]);
        assert_eq!(spread(&(0..10).collect::<Vec<_>>(), 5), [0, 2, 4, 6, 8]);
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

    /// A fixture of the RNG written to disk, then difftested through the command.
    #[test]
    fn difftest_reads_fixture_directories() {
        let dir = std::env::temp_dir().join(format!("rl-tool-difftest-{}", std::process::id()));
        let d = dir.join("0x4704dc");
        std::fs::create_dir_all(&d).unwrap();
        let entry = rl_game::port::Regs { esp: 0x0f0f_f000, eflags: 0x202, ..Default::default() };
        let mut exit = entry;
        exit.eax = 0x41a7;
        exit.esp += 4;
        let fx = Fixture {
            addr: 0x4704dc,
            call: 0,
            entry,
            exit,
            exit_eip: 0x401234,
            fpu: None,
            reads: vec![(0x497164, vec![1, 0, 0, 0]), (0x0f0f_f000, 0x401234u32.to_le_bytes().to_vec())],
            writes: vec![(0x497164, vec![0xa7, 0x41, 0, 0])],
            host: vec![],
        };
        std::fs::write(d.join("0.bin"), fx.to_bytes()).unwrap();
        let args = |p: &str| DifftestArgs {
            dir: dir.clone(),
            opts: Options::default(),
            verbose: false,
            ports: vec![p.into()],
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
    fn hex_and_inventory_parsing() {
        assert_eq!(hex_addr("0x4704dc"), Some(0x4704dc));
        assert_eq!(hex_addr("4704DC"), Some(0x4704dc));
        assert_eq!(hex_addr("zz"), None);
        let dir = std::env::temp_dir().join(format!("rl-tool-difftest-inv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let csv = dir.join("functions.csv");
        std::fs::write(&csv, "addr,region\n0x401000,game\n0x402000,crt\nzz,game\n0x403000,game\n0x404000\n").unwrap();
        assert_eq!(game_functions(&csv).unwrap(), [0x401000, 0x403000]);
        assert!(game_functions(&dir.join("missing.csv")).is_err());
        for (n, f) in [(2, "2.bin"), (10, "10.bin"), (0, "0.bin"), (0, "x.bin"), (0, "3.txt")] {
            let _ = n;
            std::fs::create_dir_all(dir.join("0x401000")).unwrap();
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
        let a =
            DifftestArgs { dir: dir.clone(), opts: Options::default(), verbose: true, ports: vec!["0x4704dc".into()] };
        assert!(cmd_difftest(&a).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
