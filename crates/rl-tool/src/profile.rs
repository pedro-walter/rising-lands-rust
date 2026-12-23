//! The rules profile of a scenario (P6-14). A recording of the `fixed` profile says `rules fixed`
//! in its header, its script `rules fixed` too; `rl-tool` runs it with `RL_RULES=fixed`, and the
//! game refuses a replay under the other profile. Such a baseline shows that behaviour has not
//! changed, not that it is the original's.

use crate::Res;
use crate::replay::Opts;
use std::path::Path;

/// `original`, `fixed` or `fixed-no-c40` (`fixed` without fix C40, P6-40), as a script's `rules`
/// line says.
pub(crate) fn is_fixed_name(name: &str) -> Res<bool> {
    match name {
        "original" => Ok(false),
        "fixed" | NO_C40 => Ok(true),
        _ => Err(format!("bad rules `{name}` (want `original`, `fixed` or `{NO_C40}`)").into()),
    }
}

const NO_C40: &str = "fixed-no-c40";

/// Whether the recording `rec` was made under the `fixed` rules.
pub(crate) fn is_fixed(rec: &Path) -> bool {
    fixed_rules(rec).is_some()
}

/// The `fixed` rules the recording `rec` was made under, by name.
fn fixed_rules(rec: &Path) -> Option<&'static str> {
    let t = std::fs::read_to_string(rec).ok()?;
    t.lines().find_map(|l| match l.trim().strip_prefix("rules ")? {
        "fixed" => Some("fixed"),
        NO_C40 => Some(NO_C40),
        _ => None,
    })
}

/// The environment of a run of the `fixed` recording `rec` (`fixed` if it says nothing yet).
pub(crate) fn fixed_env(rec: &Path) -> (String, String) {
    ("RL_RULES".into(), fixed_rules(rec).unwrap_or("fixed").into())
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
        std::fs::write(d.join("n.rec"), "rl-record 1\nrules fixed-no-c40\nend 0\n").unwrap();
        assert!(is_fixed_name("fixed-no-c40").unwrap() && is_fixed(&d.join("n.rec")));
        assert_eq!(fixed_env(&d.join("n.rec")).1, "fixed-no-c40");
        assert_eq!(fixed_env(&d.join("f.rec")).1, "fixed");
        assert!(label(&o, "f").contains("not as the original") && label(&o, "o").is_empty());
        std::fs::remove_dir_all(d).unwrap();
    }
}
