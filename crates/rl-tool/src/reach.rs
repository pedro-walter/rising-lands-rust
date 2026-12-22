//! `rl-tool validate --reach SPEC,..` (P6-18, `docs/REACH.md`): the short check while iterating.
//! `tools/reach.py` picks the scenarios that reach the named or changed functions; this runs them
//! once each, with the difftest of the ports among them. A selection the map cannot bound runs the
//! whole `validate`. Never the gate of a merge.

use crate::validate::{ValidateArgs, cmd_validate};
use crate::{Res, parse_validate};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What `reach.py select` printed.
#[derive(Debug, Default, PartialEq)]
struct Selection {
    all: bool,
    scenarios: Vec<String>,
    ports: Vec<String>,
}

fn parse_selection(text: &str) -> Res<Selection> {
    let mut s = Selection::default();
    for line in text.lines() {
        match line.split_once(' ') {
            None if line == "all" => s.all = true,
            Some(("scenario", n)) => s.scenarios.push(n.into()),
            Some(("port", a)) => s.ports.push(a.into()),
            _ => return Err(format!("tools/reach.py: unexpected line `{line}`").into()),
        }
    }
    // Nothing selected must never pass as a check of nothing.
    if !s.all && s.scenarios.is_empty() {
        return Err("tools/reach.py selected nothing".into());
    }
    Ok(s)
}

/// Takes `--reach` and `--map` out of the arguments of `validate`.
fn split(a: &[String]) -> Res<(Vec<String>, Option<String>, Vec<String>)> {
    let (mut specs, mut map, mut rest) = (Vec::new(), None, Vec::new());
    let mut it = a.iter();
    while let Some(x) = it.next() {
        match x.as_str() {
            "--reach" => specs.push(it.next().ok_or("--reach needs a value")?.clone()),
            "--map" => map = Some(it.next().ok_or("--map needs a value")?.clone()),
            _ => rest.push(x.clone()),
        }
    }
    Ok((specs, map, rest))
}

/// The fixtures of the main checkout: a worktree has no `local/` of its own.
fn main_fixtures() -> Option<PathBuf> {
    let out = Command::new("git").args(["rev-parse", "--path-format=absolute", "--git-common-dir"]).output().ok()?;
    let git = PathBuf::from(String::from_utf8(out.stdout).ok()?.trim());
    Some(git.parent()?.join("local/fixtures"))
}

/// Narrows `v` to the selection. A full selection leaves it the whole check.
fn narrow(v: &mut ValidateArgs, s: &Selection) {
    if s.all {
        return;
    }
    v.which = s.scenarios.clone();
    v.run_twice = false;
    let dir: &Path = &v.difftest.dir;
    v.difftest.ports = s.ports.iter().filter(|p| dir.join(p).is_dir()).cloned().collect();
    // No port means every port to the difftest: leave it out instead.
    v.run_difftest &= !v.difftest.ports.is_empty();
}

pub fn cmd(a: &[String]) -> Res<bool> {
    let (specs, map, rest) = split(a)?;
    let mut v = parse_validate(&rest)?;
    if !v.which.is_empty() || !v.difftest.ports.is_empty() {
        return Err("--reach picks the scenarios and ports itself: drop the names and --ports".into());
    }
    if !v.difftest.dir.is_dir()
        && !rest.iter().any(|x| x == "--dir")
        && let Some(d) = main_fixtures()
    {
        v.difftest.dir = d;
    }
    let mut c = Command::new("python3");
    c.args(["-I", "tools/reach.py", "--scenarios"]).arg(std::fs::canonicalize(&v.opts.scenarios)?);
    if let Some(m) = &map {
        c.args(["--map", m]);
    }
    let out = c.arg("select").args(&specs).stderr(Stdio::inherit()).output()?;
    if !out.status.success() {
        return Err(format!("tools/reach.py failed ({})", out.status).into());
    }
    let s = parse_selection(&String::from_utf8(out.stdout)?)?;
    narrow(&mut v, &s);
    let ok = cmd_validate(&v)?;
    if !s.all {
        println!(
            "SHORT CHECK ({} scenarios, one replay each): not the gate. A merge needs the full `rl-tool validate all` \
             (tools/rlq.sh run validate all).",
            s.scenarios.len()
        );
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn selections_are_read_and_an_empty_one_is_refused() {
        let s = parse_selection("port 0x40fd95\nscenario menus\n").unwrap();
        assert_eq!((s.all, s.scenarios, s.ports), (false, args(&["menus"]), args(&["0x40fd95"])));
        assert!(parse_selection("all\n").unwrap().all);
        assert!(parse_selection("port 0x40fd95\n").is_err());
        assert!(parse_selection("scenari menus\n").is_err());
    }

    #[test]
    fn reach_arguments_are_taken_out() {
        let (specs, map, rest) = split(&args(&["-v", "--reach", "a,b", "--map", "m", "--reach", "c"])).unwrap();
        assert_eq!((specs, map, rest), (args(&["a,b", "c"]), Some("m".into()), args(&["-v"])));
        assert!(split(&args(&["--reach"])).is_err());
    }

    #[test]
    fn a_selection_narrows_the_check_and_a_full_one_does_not() {
        let dir = std::env::temp_dir().join(format!("rl-reach-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("0x40fd95")).unwrap();
        let mut v = parse_validate(&args(&["--dir", dir.to_str().unwrap()])).unwrap();
        let mut s = Selection { all: true, ..Default::default() };
        narrow(&mut v, &s);
        assert!(v.run_twice && v.which.is_empty() && v.difftest.ports.is_empty() && v.run_difftest);
        s = Selection { all: false, scenarios: args(&["menus"]), ports: args(&["0x40fd95", "0x1"]) };
        narrow(&mut v, &s);
        assert_eq!((v.which.clone(), v.difftest.ports.clone()), (args(&["menus"]), args(&["0x40fd95"])));
        assert!(v.run_difftest && !v.run_twice);
        s.ports = args(&["0x1"]);
        narrow(&mut v, &s);
        assert!(!v.run_difftest, "no fixtures must not become the difftest of every port");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
