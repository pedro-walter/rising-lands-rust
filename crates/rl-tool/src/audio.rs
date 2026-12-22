//! The committed audio hashes (P6-11): `scenarios/<name>.audio` is what `RL_AUDIO_HASH` writes
//! for the replay of `<name>.rec`, a `<hash> <peak>` line per tick. `validate` and `replay` have
//! every game run write its own and compare the two, line by line. A scenario without the file
//! fails: a sound nobody compares would pass whatever it was.

use crate::replay::{Opts, first_divergence};
use std::path::PathBuf;

/// Where run `tag` of scenario `n` writes its audio hashes.
fn run_file(o: &Opts, n: &str, tag: &str) -> PathBuf {
    o.work.join(n).join(format!("{tag}.audio"))
}

/// The environment of that run. What an earlier run left there is removed first, so that a game
/// that writes nothing is not compared with it.
pub(crate) fn env(o: &Opts, n: &str, tag: &str) -> (String, String) {
    let out = run_file(o, n, tag);
    let _ = std::fs::remove_file(&out);
    ("RL_AUDIO_HASH".into(), out.display().to_string())
}

/// The number of ticks if run `tag` sounded as `n.audio` says, else what is wrong.
pub(crate) fn compare(o: &Opts, n: &str, tag: &str) -> Result<usize, String> {
    let read = |p: PathBuf| std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()));
    let want = read(o.scenarios.join(format!("{n}.audio")))?;
    let got = read(run_file(o, n, tag))?;
    let (want, got): (Vec<&str>, Vec<&str>) = (want.lines().collect(), got.lines().collect());
    match first_divergence(&want, &got) {
        None => Ok(got.len()),
        Some(t) => {
            let differ = want.iter().zip(&got).filter(|(a, b)| a != b).count();
            Err(format!(
                "DIVERGES from {n}.audio at tick {t} ({differ} ticks differ; {} ticks, {n}.audio has {})",
                got.len(),
                want.len()
            ))
        }
    }
}

/// Prints [`compare`]'s answer; returns whether the run matched. The queue expects the line of a
/// match (`tools/rlq/rlq.py`).
pub(crate) fn check(o: &Opts, n: &str, tag: &str) -> bool {
    match compare(o, n, tag) {
        Ok(ticks) => println!("{n} [{tag}]: audio {ticks} ticks identical to {n}.audio"),
        Err(e) => {
            println!("{n} [{tag}]: audio {e}");
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_is_compared_with_the_committed_sound() {
        let d = std::env::temp_dir().join(format!("rl-tool-audio-{}", std::process::id()));
        std::fs::create_dir_all(d.join("work/s")).unwrap();
        let o = Opts::new(d.clone(), d.join("work"), 1);
        let run = run_file(&o, "s", "run0");
        std::fs::write(&run, "old\n").unwrap();
        let (k, v) = env(&o, "s", "run0");
        assert_eq!((k.as_str(), PathBuf::from(v)), ("RL_AUDIO_HASH", run.clone()));
        assert!(!run.exists(), "the file of an earlier run is removed");

        // Nothing committed, then nothing written.
        assert!(compare(&o, "s", "run0").unwrap_err().contains("s.audio"));
        std::fs::write(d.join("s.audio"), "0a 1\n0b 2\n0c 3\n").unwrap();
        assert!(compare(&o, "s", "run0").unwrap_err().contains("run0.audio"));
        assert!(!check(&o, "s", "run0"));

        std::fs::write(&run, "0a 1\n0b 2\n0c 3\n").unwrap();
        assert_eq!(compare(&o, "s", "run0"), Ok(3));
        assert!(check(&o, "s", "run0"));
        // One sample of one tick, a peak alone, and a run that ends early.
        for (got, tick) in [("0a 1\n0f 2\n0c 3\n", 2), ("0a 1\n0b 2\n0c 4\n", 3), ("0a 1\n0b 2\n", 3)] {
            std::fs::write(&run, got).unwrap();
            let e = compare(&o, "s", "run0").unwrap_err();
            assert!(e.contains(&format!("at tick {tick} ")), "{e}");
            assert!(!check(&o, "s", "run0"));
        }
        std::fs::remove_dir_all(d).unwrap();
    }
}
