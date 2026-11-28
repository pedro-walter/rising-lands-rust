//! Rules profiles (`docs/FIXES.md`). `original` must stay bit-identical to the executable;
//! rule fixes are switched on only in `fixed`, and every multiplayer peer must use the same
//! profile. Difftests and lockstep replay always run with `original`.

/// The rule fixes that ported code can test with [`Rules::has`]. Only candidates of kind
/// `rule` in `docs/FIXES.md` belong here, and only once the project owner has agreed to one.
/// None is implemented yet; add the id here when a batch implements it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Fix {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Profile {
    /// Exactly what `RISING.EXE` computes.
    #[default]
    Original,
    /// The agreed rule fixes.
    Fixed,
}

impl Profile {
    pub fn parse(s: &str) -> Option<Profile> {
        match s {
            "original" => Some(Profile::Original),
            "fixed" => Some(Profile::Fixed),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub profile: Profile,
}

impl Rules {
    /// Whether `fix` is on in this profile. Never in `original`.
    pub fn has(&self, fix: Fix) -> bool {
        match fix {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_parse_and_default_to_original() {
        assert_eq!(Rules::default().profile, Profile::Original);
        assert_eq!(Profile::parse("fixed"), Some(Profile::Fixed));
        assert_eq!(Profile::parse("original"), Some(Profile::Original));
        assert_eq!(Profile::parse("other"), None);
    }
}
