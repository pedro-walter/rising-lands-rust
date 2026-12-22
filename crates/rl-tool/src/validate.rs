//! `rl-tool validate`: the checks of a batch at once, on one pool of threads.
//!
//! The difftest of every port and `replay all`, twice, are one queue of work items: every game
//! run, longest scenario first, then every difftest fixture, which fill the cores while the last
//! game runs finish. The output is each check's own, in a fixed order, then the wall time each
//! check took (until its last item finished) and whether it passed.
//!
//! The runs of one scenario share `<work>/<scenario>/`, under their own tags `run0` and `run1`.
//! Every game run stops at its first frame whose hash differs from the scenario's
//! (`RL_EXPECT_HASHES`), and what it played is compared with the scenario's audio hashes
//! (`audio.rs`). `--ports A,B,..` is the quick check while porting: the difftest of those
//! ports only, then one run a scenario, and nothing new starts once one check has failed.

use crate::Res;
use crate::audio;
use crate::difftest::{Budget, DifftestArgs, FixtureResult, Plan, difftest_fixture};
use crate::replay::{
    Frame, Opts, check_run, first_divergence, par_map_costly_first, pick, read_hashes, replay_run, scenario_cost,
};
use rl_game::port::Port;
use std::path::Path;
use std::time::{Duration, Instant};

pub struct ValidateArgs {
    pub opts: Opts,
    pub difftest: DifftestArgs,
    /// Scenarios; empty: all.
    pub which: Vec<String>,
    pub run_difftest: bool,
    pub run_replay: bool,
    pub run_twice: bool,
}

/// The checks, in output order.
const CHECKS: [&str; 3] = ["difftest", "replay", "replay, again"];

enum Item<'a> {
    /// Check 1 or 2: a scenario and the run's tag.
    Run(usize, &'a str, &'static str),
    Fixture(&'static Port, &'a Path, u64),
}

/// A game run's scenario, tag and hashes.
type RunResult<'a> = (&'a str, &'a str, Result<Vec<Frame>, String>);

enum Outcome {
    Run(Result<Vec<Frame>, String>),
    Fixture(FixtureResult),
    /// Not started: an earlier item failed (`--ports`).
    Skipped,
}

/// Returns whether every check passed.
pub fn cmd_validate(a: &ValidateArgs) -> Res<bool> {
    let o = &a.opts;
    let quick = !a.difftest.ports.is_empty();
    let names = if a.run_replay || a.run_twice { pick(&o.scenarios, "rec", &a.which)? } else { Vec::new() };
    let plan = if a.run_difftest { Some(Plan::new(&a.difftest)?) } else { None };
    let mut items: Vec<Item> = Vec::new();
    for n in &names {
        if a.run_replay {
            items.push(Item::Run(1, n, "run0"));
        }
        if a.run_twice && !quick {
            items.push(Item::Run(2, n, "run1"));
        }
    }
    if let Some(p) = &plan {
        items.extend(p.items().into_iter().map(|(p, f, size)| Item::Fixture(p, f, size)));
    }
    let budget = Budget::new();
    let start = Instant::now();
    // Game runs first, longest first; fixtures after them, largest first. With `--ports` the few
    // fixtures go first: they fail fastest.
    let (run_base, fixture_base) = if quick { (0, 1 << 62) } else { (1 << 62, 0) };
    let cost = |it: &Item| match it {
        Item::Run(_, n, _) => run_base + scenario_cost(o, n),
        Item::Fixture(_, _, size) => fixture_base + *size,
    };
    let failed = std::sync::atomic::AtomicBool::new(false);
    let results = par_map_costly_first(&items, o.jobs, cost, |it| {
        if quick && failed.load(std::sync::atomic::Ordering::Relaxed) {
            return (Outcome::Skipped, start.elapsed());
        }
        let r = match it {
            Item::Run(_, n, tag) => {
                let rec = o.scenarios.join(format!("{n}.rec"));
                let want = o.scenarios.join(format!("{n}.hashes"));
                let env = [("RL_EXPECT_HASHES".to_string(), want.display().to_string()), audio::env(o, n, tag)];
                let r = replay_run(o, n, &rec, tag, &env).map_err(|e| format!("{n}: {e}"));
                let bad = match &r {
                    Ok(g) => read_hashes(&want).is_ok_and(|w| first_divergence(&w, g).is_some()),
                    Err(_) => true,
                } || audio::compare(o, n, tag).is_err();
                if bad {
                    failed.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                Outcome::Run(r)
            }
            Item::Fixture(p, f, size) => {
                let r = budget.with(*size, || difftest_fixture(p, f, &a.difftest.opts));
                if !matches!(r, Ok(None)) {
                    failed.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                Outcome::Fixture(r)
            }
        };
        (r, start.elapsed())
    });
    let mut wall = [Duration::ZERO; 3];
    let mut fixtures = Vec::new();
    let mut runs: [Vec<RunResult>; 3] = Default::default();
    let mut skipped = 0;
    for (it, (r, t)) in items.iter().zip(results) {
        match (it, r) {
            (Item::Run(k, n, tag), Outcome::Skipped) => {
                skipped += 1;
                runs[*k].push((n, tag, Err("skipped: an earlier check failed".into())));
            }
            (Item::Fixture(..), Outcome::Skipped) => {
                skipped += 1;
                fixtures.push(Err("skipped: an earlier check failed".into()));
            }
            (Item::Run(k, n, tag), Outcome::Run(g)) => {
                wall[*k] = wall[*k].max(t);
                runs[*k].push((n, tag, g));
            }
            (Item::Fixture(..), Outcome::Fixture(f)) => {
                wall[0] = wall[0].max(t);
                fixtures.push(f);
            }
            _ => unreachable!("an item's outcome is of its kind"),
        }
    }
    let mut state: [Option<Result<bool, String>>; 3] = Default::default();
    if let Some(p) = &plan {
        println!("== {}", CHECKS[0]);
        state[0] = Some(p.report(&a.difftest, fixtures).map_err(|e| e.to_string()));
    }
    for k in 1..3 {
        if runs[k].is_empty() {
            continue;
        }
        println!("== {}", CHECKS[k]);
        let mut ok = Ok(true);
        for (n, tag, g) in &runs[k] {
            match g {
                Ok(g) => {
                    // Both lines are printed, so no short-circuit.
                    if !(check_run(o, n, tag, g) & audio::check(o, n, tag)) {
                        ok = ok.map(|_| false);
                    }
                }
                Err(e) => {
                    println!("{n} [{tag}]: run failed: {e}");
                    ok = Err(e.clone());
                }
            }
        }
        state[k] = Some(ok);
    }
    println!("== summary ({} threads, {:.0} s)", o.jobs, start.elapsed().as_secs_f64());
    if skipped > 0 {
        println!("{skipped} items not run: a check had already failed (--ports stops at the first failure)");
    }
    let mut all = true;
    for k in 0..3 {
        let Some(s) = &state[k] else { continue };
        let verdict = match s {
            Ok(true) => "pass".to_string(),
            Ok(false) => "FAIL".to_string(),
            Err(e) => format!("ERROR: {e}"),
        };
        all &= matches!(s, Ok(true));
        println!("{:>6.0} s  {}: {verdict}", wall[k].as_secs_f64(), CHECKS[k]);
    }
    Ok(all)
}

#[cfg(test)]
#[path = "validate_tests.rs"]
pub(crate) mod tests;
