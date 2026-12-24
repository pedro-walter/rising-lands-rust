//! The rules of the campaign being played, for the game's next load or mission (P6-59): the host's answer to
//! [`rl_game::rules_change`]. Whoever keeps the campaign sets [`crate::core::Core::campaign_rules`].

use crate::campaign::fingerprint;
use crate::core::Core;
use rl_game::layout::misc::SLOT_FILE_PTRS;
use rl_game::port::{Mem, RulesAhead};
use rl_game::rules::Rules;

/// What the rules of a campaign are, and those of its saved games.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CampaignRules {
    /// Chosen for the campaign: they count from the next load or mission.
    pub chosen: Rules,
    /// The rules each saved game was made under, by its [`fingerprint`]: so a copy of the file in another
    /// place, or a slot written over by another build, is not taken for something else.
    pub saves: Vec<(u64, Rules)>,
    /// The rules a saved game that is not in the list is taken to be made under; none: those chosen.
    pub others: Option<Rules>,
}

impl CampaignRules {
    fn made(&self, save: &[u8]) -> Rules {
        let print = fingerprint(save);
        let known = self.saves.iter().rev().find(|s| s.0 == print).map(|s| s.1);
        known.or(self.others).unwrap_or(self.chosen)
    }
}

/// The rules of the mission that starts, or of the saved game in `slot`. None without a campaign, and where the rules
/// may not change ([`Core::fixed_rules`]).
pub fn ahead(core: &Core, slot: Option<u8>) -> Option<RulesAhead> {
    let rules = core.campaign_rules.as_ref()?;
    if core.fixed_rules() {
        return None;
    }
    let made = slot.map(|slot| {
        let name = core.rd32(SLOT_FILE_PTRS + u32::from(slot) * 4);
        let path: String = (name..).map(|a| char::from(core.rd8(a))).take(260).take_while(|&c| c != '\0').collect();
        let save = core.vfs.resolve(&path).and_then(|p| std::fs::read(p).ok());
        save.map_or(rules.chosen, |s| rules.made(&s))
    });
    Some(RulesAhead { made: made.unwrap_or(rules.chosen), next: rules.chosen })
}

#[cfg(test)]
#[path = "rules_ahead_tests.rs"]
mod tests;
