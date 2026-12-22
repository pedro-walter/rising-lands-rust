//! `rl-tool digest` (P6-13): names the subsystem and the field where two states differ
//! (`rl_game::digest`, `rl_hybrid::digest`), and lists who owns the hashed state.

use crate::replay::{Frame, Global, Opts, annotate, first_divergence, pick, read_hashes, replay_with, what_differs};
use crate::{Res, replay};
use rl_game::digest::{Owner, table::FIELDS};
use rl_hybrid::digest::{Comparison, Dump, compare, header};
use std::path::{Path, PathBuf};

/// The game of the frozen build (`docs/ORACLE.md`).
const BASE: &str = "local/oracle-archive/p6-base/rising-lands";

pub fn cmd(a: &[String]) -> Res<bool> {
    let globals = replay::parse_globals(&std::fs::read_to_string("inventory/globals.csv").unwrap_or_default());
    match a.first().map(String::as_str) {
        Some("--diff") if a.len() == 3 => return diff(a[1].as_ref(), a[2].as_ref(), &globals),
        Some("--cover") if a.len() > 1 => return cover(&a[1..], &globals),
        _ => {}
    }
    let mut o = Opts::new("scenarios".into(), "local/digest".into(), 1);
    let (mut base, mut frames, mut which) = (std::env::var_os("RL_BASE_BIN").map(PathBuf::from), false, Vec::new());
    let mut i = 0;
    while i < a.len() {
        match a[i].as_str() {
            "--base" => base = Some(crate::opt_value(a, &mut i)?.into()),
            "--frames" => frames = true,
            "--scenarios" => o.scenarios = crate::opt_value(a, &mut i)?.into(),
            "--work" => o.work = crate::opt_value(a, &mut i)?.into(),
            f if f.starts_with('-') => return Err(format!("unknown option `{f}`").into()),
            n => which.push(n.to_string()),
        }
        i += 1;
    }
    if which.is_empty() {
        return Err("digest: name a scenario, or all".into());
    }
    let mut same = true;
    for n in pick(&o.scenarios, "rec", &which)? {
        same &= scenario(&o, &n, None, &base.clone().unwrap_or_else(|| BASE.into()), frames, &globals)?;
    }
    Ok(same)
}

/// Replays the recording `rec` of `n` with the game `bin` (`None`: this build's), under `tag`.
fn run(o: &Opts, n: &str, rec: &Path, bin: Option<&Path>, tag: &str, env: &[(&str, String)]) -> Res<Vec<Frame>> {
    let env: Vec<(String, String)> = env.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    replay_with(bin, o, n, rec, tag, &env).map_err(|e| format!("{n}: {e}").into())
}

/// The recording `text`, ending at frame `end`.
fn cut(text: &str, end: u64) -> String {
    let line = |l: &str| if l.starts_with("end ") { format!("end {end}\n") } else { format!("{l}\n") };
    text.lines().map(line).collect()
}

/// One scenario with the games `now` (`None`: this build's) and `base`. Returns whether they agree.
fn scenario(o: &Opts, n: &str, now: Option<&Path>, base: &Path, frames: bool, globals: &[Global]) -> Res<bool> {
    let dir = std::path::absolute(o.work.join(n))?;
    let file = |f: &str| dir.join(f).display().to_string();
    let need_base = || match base.is_file() {
        true => Ok(()),
        false => Err(format!("no game to compare with at {}: --base or RL_BASE_BIN", base.display())),
    };
    let rec = o.scenarios.join(format!("{n}.rec"));
    let at = if frames {
        need_base()?;
        run(o, n, &rec, now, "now", &[("RL_DIGEST", file("now.digest"))])?;
        run(o, n, &rec, Some(base), "base", &[("RL_DIGEST", file("base.digest"))])?;
        let read = |f| Digests::read(&dir.join(f)).map_err(|e| format!("{e} (is the game older than P6-13?)"));
        let (a, b) = (read("base.digest")?, read("now.digest")?);
        match a.first_difference(&b) {
            None => {
                println!("{n}: {} frames, every digest identical", a.frames.len());
                return Ok(true);
            }
            Some((f, what)) => {
                println!("{n}: frame {f}: {what}");
                f
            }
        }
    } else {
        let want = o.scenarios.join(format!("{n}.hashes"));
        let got = run(o, n, &rec, now, "now", &[("RL_EXPECT_HASHES", want.display().to_string())])?;
        let want = read_hashes(&want)?;
        match first_divergence(&want, &got) {
            None => {
                println!("{n}: {} frames identical to {n}.hashes", got.len());
                return Ok(true);
            }
            Some(f) => {
                println!("{n}: DIVERGES from {n}.hashes at frame {f} ({})", what_differs(&want, &got, f));
                f
            }
        }
    };
    need_base()?;
    let short = dir.join("cut.rec");
    std::fs::write(&short, cut(&std::fs::read_to_string(&rec)?, at))?;
    let mut dumps = Vec::new();
    for (bin, tag) in [(Some(base), "base"), (now, "now")] {
        let p = dir.join(format!("{tag}.bin"));
        let _ = std::fs::remove_file(&p);
        run(o, n, &short, bin, tag, &[("RL_STATE_DUMP", format!("{at}:{}", p.display()))])?;
        dumps.push(p);
    }
    println!("{n}: frame {at}, {} -> this build ({})", base.display(), dir.display());
    diff(&dumps[0], &dumps[1], globals)?;
    Ok(false)
}

/// A digest file.
struct Digests {
    frames: Vec<Vec<String>>,
}

impl Digests {
    fn read(p: &Path) -> Res<Digests> {
        let t = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
        Digests::parse(&t).map_err(|e| format!("{}: {e}", p.display()).into())
    }

    fn parse(t: &str) -> Result<Digests, String> {
        let mut lines = t.lines();
        if lines.next() != Some(&header()) {
            return Err("not a digest file of this build's subsystems".into());
        }
        let frames: Vec<Vec<String>> = lines.map(|l| l.split(' ').map(String::from).collect()).collect();
        match frames.iter().position(|f| f.len() != Owner::ALL.len()) {
            Some(i) => Err(format!("frame {}: bad line", i + 1)),
            None => Ok(Digests { frames }),
        }
    }

    /// The first frame that differs, and the owners that do. What holds addresses is left out: the two
    /// games may keep their state in different places.
    fn first_difference(&self, other: &Digests) -> Option<(u64, String)> {
        let free = |d: &Digests| -> Vec<Vec<String>> {
            let keep = |f: &Vec<String>| {
                f.iter().zip(Owner::ALL).filter(|x| x.1.is_address_free()).map(|x| x.0.clone()).collect()
            };
            d.frames.iter().map(keep).collect()
        };
        let f = first_divergence(&free(self), &free(other))?;
        let what = match (self.frames.get(f as usize - 1), other.frames.get(f as usize - 1)) {
            (Some(a), Some(b)) => {
                let v: Vec<&str> =
                    Owner::ALL.iter().filter(|o| a[**o as usize] != b[**o as usize]).map(|o| o.name()).collect();
                format!("{} differ", v.join(", "))
            }
            _ => format!("one run ended ({} and {} frames)", self.frames.len(), other.frames.len()),
        };
        Some((f, what))
    }
}

/// `--diff`: two dumps, or two digest files.
fn diff(a: &Path, b: &Path, globals: &[Global]) -> Res<bool> {
    let read = |p: &Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    let (x, y) = (read(a)?, read(b)?);
    if !x.starts_with(b"RLSD1") {
        let d = Digests::read(a)?.first_difference(&Digests::read(b)?);
        println!("{}", d.as_ref().map_or("identical".into(), |(f, what)| format!("frame {f}: {what}")));
        return Ok(d.is_none());
    }
    let c = compare(&Dump::parse(&x)?, &Dump::parse(&y)?);
    print!("{}", describe(&c, x == y, globals));
    Ok(x == y)
}

/// A comparison as text, the owners first.
fn describe(c: &Comparison, equal: bool, globals: &[Global]) -> String {
    if c.fields.is_empty() && c.rest.is_empty() && !c.moved {
        let what = if equal { "identical" } else { "only addresses and what they lead to differ: no digest does" };
        return format!("  {what}\n");
    }
    let mut out = String::new();
    if !c.fields.is_empty() {
        let names: Vec<&str> = c.owners().iter().map(|o| o.name()).collect();
        out += &format!("  differ: {}\n", names.join(", "));
    }
    let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
    for d in &c.fields {
        let (a, b) = (hex(&d.bytes[0]), hex(&d.bytes[1]));
        out += &format!("  {}: {} bytes, first at {}: {a} -> {b}\n", d.field, d.count, d.place);
    }
    for &(lo, hi) in c.rest.iter().take(40) {
        out += &format!("  no field: {lo:#x} +{} {}\n", hi - lo, annotate(globals, lo, lo));
    }
    if c.moved {
        out += "  the heap blocks lie at other addresses: those of no field are not compared\n";
    }
    if c.rest.len() > 40 {
        out += &format!("  no field: {} more ranges\n", c.rest.len() - 40);
    }
    out
}

/// `--cover`: for each dump, the bytes of each owner and those of nobody. Fails if a field reaches
/// outside the hashed state.
fn cover(dumps: &[String], globals: &[Global]) -> Res<bool> {
    let mut ok = true;
    for p in dumps {
        let d = Dump::parse(&std::fs::read(p).map_err(|e| format!("{p}: {e}"))?)?;
        let m = d.memory();
        let len = |r: &[(u32, u32)]| r.iter().map(|(a, b)| (b - a) as u64).sum::<u64>();
        let total = len(d.ranges());
        println!("== {p}: {total} bytes hashed, {} heap blocks", d.heap().len());
        let share = |n: u64| format!("{n:>9} {:5.2}%", n as f64 * 100.0 / total as f64);
        for o in Owner::ALL {
            let mine: Vec<_> = FIELDS.iter().filter(|f| f.owner == o).collect();
            let claims: Vec<(u32, u32)> = mine.iter().flat_map(|f| m.claims(f)).collect();
            let kind = if o.is_subsystem() { "" } else { " (no subsystem)" };
            println!("{:>12} {} in {} fields{kind}", o.name(), share(len(&claims)), mine.len());
        }
        let rest = m.rest(d.ranges());
        println!("{:>12} {} in {} ranges", "no field", share(len(&rest)), rest.len());
        // The ends of blocks: the heap rounds sizes up to 16.
        let (mut ends, mut ends_set) = (Vec::new(), 0);
        for &(lo, hi) in &rest {
            let mut b = vec![0; (hi - lo) as usize];
            rl_mem::Mem::rd_bytes(&d, lo, &mut b);
            let set = b.iter().filter(|b| **b != 0).count();
            if hi - lo < 16 && d.heap().binary_search_by_key(&hi, |r| r.1).is_ok() {
                ends.push((lo, hi));
                ends_set += set;
                continue;
            }
            println!("  {lo:#x}..{hi:#x} +{:<6} {set} not 0, {}", hi - lo, annotate(globals, lo, lo));
        }
        println!("  ends of {} heap blocks +{:<6} {ends_set} not 0", ends.len(), len(&ends));
        for f in FIELDS {
            for (what, v) in [("no stand-in", m.unresolved(f)), ("unlisted address?", m.suspects(f))] {
                if let Some((at, p)) = v.first() {
                    println!("  {what}: {} {} = {p:#x} ({} in all)", f.name, f.locate(*at), v.len());
                }
            }
            for (lo, hi) in m.claims(f) {
                if !d.ranges().iter().any(|r| r.0 <= lo && hi <= r.1) {
                    println!("  OUTSIDE the hashed state: {} {lo:#x}..{hi:#x}", f.name);
                    ok = false;
                }
            }
        }
    }
    Ok(ok)
}

#[cfg(test)]
#[path = "digest_tests.rs"]
pub(crate) mod tests;
