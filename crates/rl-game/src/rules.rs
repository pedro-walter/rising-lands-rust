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
    /// ([`crate::ai::planner::init_clans`]), and none goes on to religion before mission 7
    /// ([`crate::research::lab_tick`]).
    C22,
    /// A computer clan's task that was served leaves the line it waited in
    /// ([`crate::ai::economy::reclaim_tasks`], [`crate::ai::economy::economy_step`],
    /// [`crate::ai::town::abort_waits`]).
    C23,
    /// A computer clan that cannot pay for one unit type looks at the next of its list
    /// ([`crate::ai::control::pick_unit_to_train`]).
    C24,
    /// Among targets of equal value a computer clan puts the weaker first
    /// ([`crate::ai::planner::zone_add_target`]).
    C25,
    /// Goods that find no room near by go to the nearest tile of the map that has some
    /// ([`crate::map::tiles::add_marker`]).
    C26,
    /// A computer clan passes over a group of buildings in which nothing may be attacked
    /// ([`crate::ai::building_steps::pick_target_building`]).
    C27,
    /// A saved game gives each clan the thefts it had left ([`crate::savegame::load_game`]).
    C28,
    /// A wave timer moved to a free place keeps its levels and its interval
    /// ([`crate::ai::saveload::load_monster_timers`]).
    C29,
    /// A building site does not reach over the edge of the 256 by 256 tiles
    /// ([`crate::ai::ghosts::site_is_free`]).
    C30,
    /// The units of a wave appear on tiles of the map only ([`crate::ai::waves::find_spawn_tile`]).
    C31,
    /// The unit after an empty entry of a building's list is sent out too
    /// ([`crate::buildings::training::send_group_unit`]).
    C32,
    /// A store that is given up leaves its stone next to its food
    /// ([`crate::buildings::status::take_marker_share`]).
    C33,
    /// The player hears it when a building of his is left, also while the building makes a sound
    /// ([`crate::buildings::events::remove_building`]).
    C34,
    /// Every unit of a map file starts on no list ([`crate::savefile::read_units_resetting`]).
    C35,
    /// The monsters' orders that a saved game does not hold are made again after a load
    /// ([`crate::ai::waves::load_save`]).
    C36,
    /// The goods of a store that is given up come out of the stock of the clan that gives it up
    /// ([`crate::buildings::lifecycle::count_out`]).
    C37,
    /// A delivery to a clan whose stock is over what its stores hold leaves that stock as it is, and
    /// only the goods delivered go on the ground ([`crate::buildings::deposit::deliver`]).
    C38,
    /// What a dying unit carries finds a place on the whole map ([`crate::units::walk::kill`]).
    C39,
    /// Only the living monsters count towards the 50 at which no new wave comes
    /// ([`crate::ai::waves::spawn_wave`]). No other fix depends on it.
    C40,
    /// A computer clan's script does not take a building that is gone for one it has
    /// ([`crate::ai::building_steps::has_building`]).
    C41,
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
            Fix::C22
            | Fix::C23
            | Fix::C24
            | Fix::C25
            | Fix::C26
            | Fix::C27
            | Fix::C28
            | Fix::C29
            | Fix::C30
            | Fix::C31
            | Fix::C32
            | Fix::C33
            | Fix::C34
            | Fix::C35
            | Fix::C36
            | Fix::C37
            | Fix::C38
            | Fix::C39
            | Fix::C40
            | Fix::C41 => self.profile == Profile::Fixed,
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
        let from_c26 = [Fix::C26, Fix::C27, Fix::C28, Fix::C29, Fix::C30, Fix::C31];
        let from_c32 = [Fix::C32, Fix::C33, Fix::C34, Fix::C35, Fix::C36, Fix::C37, Fix::C38, Fix::C39];
        let first = [Fix::C22, Fix::C23, Fix::C24, Fix::C25, Fix::C40, Fix::C41];
        for fix in first.into_iter().chain(from_c26).chain(from_c32) {
            assert!(!Rules::default().has(fix), "{fix:?}");
            assert!(Rules { profile: Profile::Fixed }.has(fix), "{fix:?}");
        }
    }
}
