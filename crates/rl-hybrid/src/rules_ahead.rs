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
    /// The number of rivals each saved game of mission 9 was made with, in the same way (P6-64).
    pub rivals: Vec<(u64, u8)>,
    /// The rules a saved game that is not in the list is taken to be made under; none: those chosen.
    pub others: Option<Rules>,
    /// A saved game goes on by the rules it was made under, whatever is chosen: a skirmish (P6-48).
    pub keep: bool,
}

/// The last entry of `list` for the saved game with this fingerprint.
fn entry<T: Copy>(list: &[(u64, T)], print: u64) -> Option<T> {
    list.iter().rev().find(|s| s.0 == print).map(|s| s.1)
}

impl CampaignRules {
    /// The rules the saved game was made under, and its number of rivals.
    fn made(&self, save: &[u8]) -> (Rules, Option<u8>) {
        let print = fingerprint(save);
        (entry(&self.saves, print).or(self.others).unwrap_or(self.chosen), entry(&self.rivals, print))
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
        save.map(|s| rules.made(&s))
    });
    let (made, rivals) = made.flatten().unwrap_or((rules.chosen, None));
    Some(RulesAhead { made, next: if rules.keep { made } else { rules.chosen }, rivals })
}

/// The content of the game's file `path`, as the game finds it.
pub fn file(core: &Core, path: &str) -> Option<Vec<u8>> {
    std::fs::read(core.vfs.resolve(path)?).ok()
}

#[cfg(test)]
#[path = "rules_ahead_tests.rs"]
mod tests;
