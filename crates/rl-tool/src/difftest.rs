//! `rl-tool capture` and `rl-tool difftest` (`rl_game::difftest`, `rl_hybrid::capture`).
//!
//! Capture runs the game binary (`rising-lands`, next to this one or `RL_GAME_BIN`) headless
//! with every port off, once per scenario, with `RL_CAPTURE` set. Each run's fixtures are cached
//! in `local/capture/<scenario>/`; a run is repeated only when the targets or `-n` change (or
//! with `--force`). The cached runs are then merged into `<out>/<addr>/<n>.bin`, up to `n` per
//! function, spread evenly over the scenarios' fixtures.

use crate::Res;
use rl_game::difftest::{Fixture, Options, run};
use rl_game::port::{PORTS, Port};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A scripted headless session. Scripts use `rl-platform`'s syntax (`<tick>t:<action>`); the
/// menus are those of the reference (PT-BR) release. P2-06 replaces these with recorded
/// scenarios under `scenarios/`.
pub struct Scenario {
    pub name: &'static str,
    pub args: &'static [&'static str],
    pub ticks: u32,
    pub script: &'static str,
}

const NEW_GAME: &str = "150t:move:400,296;155t:click:400,296;200t:move:400,296;205t:click:400,296";

pub const SCENARIOS: &[Scenario] = &[
    // Boot, main menu, single player, new game, the mission 1 briefing.
    Scenario { name: "menus", args: &["--skip-intro"], ticks: 400, script: NEW_GAME },
    // Mission 1: start it, select a worker and send it somewhere, let it run.
    Scenario {
        name: "m01-start",
        args: &["--skip-intro"],
        ticks: 3000,
        script: concat!(
            "150t:move:400,296;155t:click:400,296;200t:move:400,296;205t:click:400,296;",
            "300t:move:318,528;305t:click:318,528;",
            "900t:move:338,330;905t:click:338,330;950t:rclick:520,420;",
            "1500t:move:176,330;1505t:click:176,330;1550t:rclick:200,200"
        ),
    },
];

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

fn game_bin() -> Res<PathBuf> {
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
    pub n: usize,
    pub force: bool,
    pub out: PathBuf,
    pub cache: PathBuf,
    pub inventory: PathBuf,
    pub targets: Vec<u32>,
}

pub fn cmd_capture(a: &CaptureArgs) -> Res {
    let targets = if a.targets.is_empty() { game_functions(&a.inventory)? } else { a.targets.clone() };
    let scenarios: Vec<&Scenario> = if a.scenario == "all" {
        SCENARIOS.iter().collect()
    } else {
        let s = SCENARIOS.iter().find(|s| s.name == a.scenario);
        vec![s.ok_or_else(|| {
            let names: Vec<&str> = SCENARIOS.iter().map(|s| s.name).collect();
            format!("unknown scenario `{}` (have: all, {})", a.scenario, names.join(", "))
        })?]
    };
    let list: String = targets.iter().map(|t| format!("{t:#x}\n")).collect();
    let stamp = format!("n={}\n{list}", a.n);
    for s in &scenarios {
        let dir = a.cache.join(s.name);
        let stamp_file = dir.join("stamp.txt");
        if !a.force && std::fs::read_to_string(&stamp_file).is_ok_and(|t| t == stamp) {
            eprintln!("capture: {} cached ({})", s.name, dir.display());
            continue;
        }
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
        std::fs::create_dir_all(dir.join("user"))?;
        let tfile = dir.join("targets.txt");
        std::fs::write(&tfile, &list)?;
        eprintln!("capture: running {} ({} ticks, {} functions)", s.name, s.ticks, targets.len());
        let st = Command::new(game_bin()?)
            .args(s.args)
            .env("RL_HEADLESS", "1")
            .env("RL_NATIVE", "none")
            .env("RL_TICKS", s.ticks.to_string())
            .env("RL_SCRIPT", s.script)
            .env("RL_USERDIR", dir.join("user"))
            .env("RL_CAPTURE", format!("@{}", tfile.display()))
            .env("RL_CAPTURE_N", a.n.to_string())
            .env("RL_CAPTURE_DIR", dir.join("fixtures"))
            .status()?;
        if !st.success() {
            return Err(format!("scenario {} failed ({st})", s.name).into());
        }
        std::fs::write(&stamp_file, &stamp)?;
    }
    // Merge.
    let mut total = 0;
    for t in &targets {
        let mut all: Vec<PathBuf> = Vec::new();
        for s in &scenarios {
            all.extend(fixture_files(&a.cache.join(s.name).join("fixtures"), *t));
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

    #[test]
    fn scenario_scripts_parse() {
        for s in SCENARIOS {
            let steps = rl_platform::parse_script(s.script, 30.0);
            assert!(steps.len() >= 4 && steps.iter().all(|x| x.tick < s.ticks as u64), "{}", s.name);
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
}
