//! The campaigns in the one-player menu (P6-51): NOVA CAMPANHA and CONTINUAR CAMPANHA stand where the original
//! has a new game and its list of saved games, and below them JOGO PERSONALIZADO, a skirmish ([`crate::skirmish`],
//! P6-48), and GRAVAÇÕES, the recordings of the player's games (P6-46). The screens behind them (a name, the list, what to load) are the host's; it leaves what was chosen in them in [`crate::bridge::State::campaign`]. A host without campaigns
//! ([`crate::port::Backend::campaign_screens`]: a recording, a replay, a scripted run) has the original's menu.

use crate::layout::misc::SELECTION_BYTE;
use crate::layout::multiplayer::{PROVIDER_NAME_SLOT, PROVIDER_NAMES};
use crate::menu;
use crate::port::{Ctx, Mem};

/// The one-player menu, the only screen on which the host may ask for a [`Start`].
pub const SCREEN: u8 = 3;
/// Its entries, by what [`crate::port::Backend::campaign_chosen`] is told.
pub const NEW: u8 = 0;
pub const CONTINUE: u8 = 1;
pub const SKIRMISH: u8 = 2;
pub const RECORDINGS: u8 = 3;
/// Their texts. In the game's memory they are in its code page.
const TEXTS: [&str; 4] = ["NOVA CAMPANHA", "CONTINUAR CAMPANHA", "JOGO PERSONALIZADO", "GRAVAÇÕES"];
pub const ENTRIES: u16 = TEXTS.len() as u16;

/// What the player chose in the host's screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// The campaign from its first mission, with the page before it.
    New,
    /// The saved game that this slot stands for.
    Saved(u8),
}

/// The entries of the menu, as guest addresses of their texts; none: the original's. They are written where the
/// network menu keeps its own list, which it makes again each time it opens.
pub fn texts(ctx: &mut Ctx) -> Option<[u32; TEXTS.len()]> {
    if !ctx.campaign_screens() {
        return None;
    }
    let mut at = PROVIDER_NAMES;
    Some(TEXTS.map(|text| {
        let here = at;
        // Up to 0xff the code page has the characters of Unicode.
        let bytes: Vec<u8> = text.chars().map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?')).chain([0]).collect();
        ctx.wr_bytes(here, &bytes);
        at += PROVIDER_NAME_SLOT;
        here
    }))
}

/// The tick of a menu screen: does what was asked for, if anything was.
pub fn start(ctx: &mut Ctx) -> bool {
    let Some(start) = ctx.state_mut().campaign.take() else { return false };
    SELECTION_BYTE.set(ctx, 0);
    menu::start_campaign(ctx);
    match start {
        Start::New => menu::set_screen_afresh(ctx, 0, 0x11),
        Start::Saved(slot) => menu::load_from_menu(ctx, 0, slot),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::multiplayer::{LIST_COUNT, LIST_TEXTS};
    use crate::layout::objectives::DONE_TICKS;
    use crate::layout::units::LIST_OWNER;
    use crate::layout::{CAMPAIGN_MISSION, SCREEN_ID, TICK_COUNTER};
    use crate::port::Began;
    use crate::savegame;
    use crate::tick::screen_tests::Stage;

    fn open(s: &mut Stage) {
        let c = &mut s.ctx();
        let owner = LIST_OWNER.get(c);
        crate::screen::change::set_screen(c, owner, SCREEN);
    }

    fn list(s: &mut Stage) -> Vec<String> {
        let c = &mut s.ctx();
        (0..LIST_COUNT.get(c) as u32).map(|i| c.host_cstr(c.rd32(LIST_TEXTS + 4 * i))).collect()
    }

    #[test]
    fn a_host_with_campaigns_has_its_entries_in_the_menu() {
        let mut s = Stage::new("campaign-texts", 2);
        s.d.b.campaign_screens = true;
        open(&mut s);
        assert_eq!(list(&mut s), TEXTS);
        // Choosing one is told, and the game stays in the menu, its campaign as it was.
        CAMPAIGN_MISSION.set(&mut s.ctx(), 7);
        for entry in [CONTINUE, NEW, SKIRMISH, RECORDINGS] {
            let owner = LIST_OWNER.get(&s.ctx());
            menu::choose(&mut s.ctx(), owner, SCREEN, entry.into());
            assert_eq!(s.d.b.campaign_chosen.pop(), Some(entry));
        }
        let c = &s.ctx();
        assert_eq!((SCREEN_ID.get(c), CAMPAIGN_MISSION.get(c)), (SCREEN, 7));
    }

    #[test]
    fn a_host_without_campaigns_has_the_originals_menu() {
        let mut s = Stage::new("campaign-none", 2);
        s.ctx().wr8(PROVIDER_NAMES, 9);
        open(&mut s);
        assert_ne!(list(&mut s), TEXTS);
        assert_eq!(LIST_COUNT.get(&s.ctx()), 2);
        let owner = LIST_OWNER.get(&s.ctx());
        menu::choose(&mut s.ctx(), owner, SCREEN, 1);
        assert_eq!((SCREEN_ID.get(&s.ctx()), s.d.b.campaign_chosen.len()), (0xd, 0));
        assert_eq!(s.ctx().rd8(PROVIDER_NAMES), 9, "nothing is written");
    }

    #[test]
    fn what_was_chosen_starts_with_the_next_tick() {
        let mut s = Stage::new("campaign-start", 0xe);
        TICK_COUNTER.set(&mut s.ctx(), 100);
        CAMPAIGN_MISSION.set(&mut s.ctx(), 9);
        savegame::save_game(&mut s.ctx(), 4);
        SCREEN_ID.set(&mut s.ctx(), 2);
        open(&mut s);
        assert_eq!(s.tick(), SCREEN, "nothing was asked for");
        // A campaign's page before mission 1.
        CAMPAIGN_MISSION.set(&mut s.ctx(), 9);
        SELECTION_BYTE.set(&mut s.ctx(), 1);
        s.ctx().state_mut().campaign = Some(Start::New);
        assert_eq!(s.tick(), 0x11);
        assert_eq!((CAMPAIGN_MISSION.get(&s.ctx()), SELECTION_BYTE.get(&s.ctx())), (1, 0));
        assert_eq!(s.d.b.began, [], "it begins with the mission");
        // A saved game; one that is not there leaves the menu.
        for (slot, screen) in [(5, SCREEN), (4, 0x12)] {
            SCREEN_ID.set(&mut s.ctx(), 2);
            open(&mut s);
            DONE_TICKS.set(&mut s.ctx(), 9);
            s.ctx().state_mut().campaign = Some(Start::Saved(slot));
            assert_eq!(s.tick(), screen, "slot {slot}");
            assert_eq!(s.ctx().state().campaign, None);
        }
        let c = &s.ctx();
        assert_eq!((CAMPAIGN_MISSION.get(c), TICK_COUNTER.get(c), DONE_TICKS.get(c)), (9, 100, 0));
        assert_eq!(s.d.b.began, [Began::Loaded]);
    }
}
