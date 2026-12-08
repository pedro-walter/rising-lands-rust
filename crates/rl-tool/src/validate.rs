//! `rl-tool validate`: the three checks of a batch at once, on one pool of threads.
//!
//! The difftest of every port, `replay all` and `replay --native none --twice` are one queue of
//! work items: every game run, longest scenario first, then every difftest fixture, which fill
//! the cores while the last game runs finish. The output is each check's own, in a fixed order,
//! then the wall time each check took (until its last item finished) and whether it passed.
//!
//! The runs of one scenario share `<work>/<scenario>/`, under their own tags: `all` (every port
//! on) and `none-run0`, `none-run1` (every port off), so `user-all/esp_trace.txt` and
//! `user-none-run0/esp_trace.txt` are the pair `tools/esp_trace_diff.py` compares with
//! `--esp-trace`, which turns the trace on for those two runs only (the environment's
//! `RL_ESP_TRACE` is ignored: it adds a code hook per unported function, ~20% on a `none` run).

use crate::Res;
use crate::difftest::{Budget, DifftestArgs, FixtureResult, Plan, difftest_fixture};
use crate::replay::{Opts, check_run, par_map_costly_first, pick, replay_run, scenario_cost};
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
    /// `RL_ESP_TRACE=1` for the runs `all` and `none-run0` (the environment's is ignored).
    pub esp_trace: bool,
}

/// The checks, in output order.
const CHECKS: [&str; 3] = ["difftest", "replay --native all", "replay --native none --twice"];

enum Item<'a> {
    /// Check 1 or 2: a scenario, the `RL_NATIVE` selection, the run's tag.
    Run(usize, &'a str, &'static str, &'static str),
    Fixture(&'static Port, &'a Path, u64),
}

/// A game run's scenario, selection, tag and hashes.
type RunResult<'a> = (&'a str, &'a str, &'a str, Result<Vec<u64>, String>);

enum Outcome {
    Run(Result<Vec<u64>, String>),
    Fixture(FixtureResult),
}

/// Returns whether every check passed.
pub fn cmd_validate(a: &ValidateArgs) -> Res<bool> {
    let o = &a.opts;
    let names = if a.run_replay || a.run_twice { pick(&o.scenarios, "rec", &a.which)? } else { Vec::new() };
    let plan = if a.run_difftest { Some(Plan::new(&a.difftest)?) } else { None };
    let mut items: Vec<Item> = Vec::new();
    for n in &names {
        if a.run_replay {
            items.push(Item::Run(1, n, "all", "all"));
        }
        if a.run_twice {
            items.push(Item::Run(2, n, "none", "none-run0"));
            items.push(Item::Run(2, n, "none", "none-run1"));
        }
    }
    if let Some(p) = &plan {
        items.extend(p.items().into_iter().map(|(p, f, size)| Item::Fixture(p, f, size)));
    }
    let budget = Budget::new();
    let start = Instant::now();
    // Game runs first, longest first; fixtures after them, largest first.
    let cost = |it: &Item| match it {
        // In tenths of a `none` run: every port on about 1.4 times as long (a stop and restart
        // of the emulator per port call), a `none` run with the ESP trace about 1.2 times.
        Item::Run(_, n, native, tag) => {
            let k = match (*native, a.esp_trace && *tag == "none-run0") {
                ("all", _) => 14,
                (_, true) => 12,
                _ => 10,
            };
            (1 << 62) + scenario_cost(o, n) * k
        }
        Item::Fixture(_, _, size) => *size,
    };
    let results = par_map_costly_first(&items, o.jobs, cost, |it| {
        let r = match it {
            Item::Run(_, n, native, tag) => {
                let rec = o.scenarios.join(format!("{n}.rec"));
                // The trace costs a hook per port: only the pair the ESP check compares gets it.
                let esp = a.esp_trace && *tag != "none-run1";
                let env = [("RL_ESP_TRACE".to_string(), if esp { "1" } else { "0" }.to_string())];
                Outcome::Run(replay_run(o, n, &rec, native, tag, &env).map_err(|e| format!("{n}: {e}")))
            }
            Item::Fixture(p, f, size) => {
                Outcome::Fixture(budget.with(*size, || difftest_fixture(p, f, &a.difftest.opts)))
            }
        };
        (r, start.elapsed())
    });
    let mut wall = [Duration::ZERO; 3];
    let mut fixtures = Vec::new();
    let mut runs: [Vec<RunResult>; 3] = Default::default();
    for (it, (r, t)) in items.iter().zip(results) {
        match (it, r) {
            (Item::Run(k, n, native, tag), Outcome::Run(g)) => {
                wall[*k] = wall[*k].max(t);
                runs[*k].push((n, native, tag, g));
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
        for (n, native, tag, g) in &runs[k] {
            match g {
                Ok(g) => {
                    if !check_run(o, n, tag, native, g) {
                        ok = ok.map(|_| false);
                    }
                }
                Err(e) => {
                    println!("{n} [{tag}, native {native}]: run failed: {e}");
                    ok = Err(e.clone());
                }
            }
        }
        state[k] = Some(ok);
    }
    println!("== summary ({} threads, {:.0} s)", o.jobs, start.elapsed().as_secs_f64());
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
