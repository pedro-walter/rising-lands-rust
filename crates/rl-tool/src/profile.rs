//! The rules profile of a scenario (P6-14). A recording of the `fixed` profile says `rules fixed`
//! in its header, its script `rules fixed` too; `rl-tool` runs it with `RL_RULES=fixed`, and the
//! game refuses a replay under the other profile. Such a baseline shows that behaviour has not
//! changed, not that it is the original's.

use crate::Res;
use crate::replay::Opts;
use std::path::Path;

/// `original` or `fixed`, as a script's `rules` line says.
pub(crate) fn is_fixed_name(name: &str) -> Res<bool> {
    match name {
        "original" => Ok(false),
        "fixed" => Ok(true),
        _ => Err(format!("bad rules `{name}` (want `original` or `fixed`)").into()),
    }
}

/// Whether the recording `rec` was made under the `fixed` rules.
pub(crate) fn is_fixed(rec: &Path) -> bool {
    std::fs::read_to_string(rec).is_ok_and(|t| t.lines().any(|l| l.trim() == "rules fixed"))
}

/// The environment of a `fixed` run.
pub(crate) fn fixed_env() -> (String, String) {
    ("RL_RULES".into(), "fixed".into())
}

/// What a match of scenario `n` means, when it is not the usual.
pub(crate) fn label(o: &Opts, n: &str) -> &'static str {
    if is_fixed(&o.scenarios.join(format!("{n}.rec"))) { " (fixed rules: unchanged, not as the original)" } else { "" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_profile_is_read_from_the_script_and_the_recording() {
        assert!(is_fixed_name("fixed").unwrap() && !is_fixed_name("original").unwrap());
        assert!(is_fixed_name("Fixed").is_err());
        let d = std::env::temp_dir().join(format!("rl-tool-profile-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("f.rec"), "rl-record 1\nrules fixed\nend 0\n").unwrap();
        std::fs::write(d.join("o.rec"), "rl-record 1\nend 0\n").unwrap();
        assert!(is_fixed(&d.join("f.rec")) && !is_fixed(&d.join("o.rec")) && !is_fixed(&d.join("none.rec")));
        let o = Opts::new(d.clone(), d.join("work"), 1);
        assert!(label(&o, "f").contains("not as the original") && label(&o, "o").is_empty());
        std::fs::remove_dir_all(d).unwrap();
    }
}
