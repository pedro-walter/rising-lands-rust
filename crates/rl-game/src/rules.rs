//! Rules profiles (`docs/FIXES.md`). `original` must stay bit-identical to the executable;
//! rule fixes are switched on only in `fixed`, and every multiplayer peer must use the same
//! profile. Difftests and lockstep replay always run with `original`.

/// The rule fixes that ported code can test with [`Rules::has`], by their id in `docs/FIXES.md`.
/// Only candidates of kind `rule` there belong here, and only once the project owner has agreed
/// to one; add the id here when a batch implements it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Fix {
    /// A computer clan only takes up a research area that exists and is not finished
    /// ([`crate::ai::planner::init_clans`]).
    C22,
    /// A computer clan's task that was served leaves the line it waited in
    /// ([`crate::ai::economy::reclaim_tasks`], [`crate::ai::economy::economy_step`]).
    C23,
    /// A computer clan that cannot pay for one unit type looks at the next of its list
    /// ([`crate::ai::control::pick_unit_to_train`]).
    C24,
    /// Among targets of equal value a computer clan puts the weaker first
    /// ([`crate::ai::planner::zone_add_target`]).
    C25,
}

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

    /// The name [`Profile::parse`] reads, which multiplayer peers compare too.
    pub fn name(self) -> &'static str {
        match self {
            Profile::Original => "original",
            Profile::Fixed => "fixed",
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
        match fix {
            Fix::C22 | Fix::C23 | Fix::C24 | Fix::C25 => self.profile == Profile::Fixed,
        }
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
        for p in [Profile::Original, Profile::Fixed] {
            assert_eq!(Profile::parse(p.name()), Some(p));
        }
    }

    #[test]
    fn the_fixes_are_on_in_the_fixed_profile_only() {
        for fix in [Fix::C22, Fix::C23, Fix::C24, Fix::C25] {
            assert!(!Rules::default().has(fix), "{fix:?}");
            assert!(Rules { profile: Profile::Fixed }.has(fix), "{fix:?}");
        }
    }
}
