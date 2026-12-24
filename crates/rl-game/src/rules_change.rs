//! A change of rules in a campaign under way (P6-59). It counts from the next load of a saved game or the
//! next start of a mission, never in the mission on the screen. The host knows the campaign's rules and
//! those each saved game was made under ([`crate::port::Backend::rules_ahead`]); a run without a campaign
//! (a recording, a replay, a network game) has no such answer, and nothing here does anything.
//!
//! Ported code asks for the rules afresh each time, so they may change between any two of its calls. What a
//! saved game made under the old rules needs is in `batches/P6-53.md`.

use crate::ai::waves;
use crate::port::Ctx;
use crate::rules::{Fix, Profile, Rules};
use crate::savegame;

/// Loads the saved game in `slot`, which exists, for the game to go on by the campaign's rules.
///
/// If it was made under others, it is loaded as `fixed` loads, so that the change does not lose the monsters'
/// orders past the fourth (C36) and the thieves' luck (C28); and when fix C40 goes off with the change, the waves
/// are made ready for the original's count. Under the rules it was made under it is loaded as it always was.
pub fn load_game(ctx: &mut Ctx, slot: u8) {
    let Some(ahead) = ctx.rules_ahead(Some(slot)) else { return savegame::load_game(ctx, slot) };
    if ahead.made == ahead.next {
        ctx.set_rules(ahead.next);
        return savegame::load_game(ctx, slot);
    }
    ctx.set_rules(Rules::from(Profile::Fixed));
    savegame::load_game(ctx, slot);
    ctx.set_rules(ahead.next);
    if ahead.made.has(Fix::C40) && !ahead.next.has(Fix::C40) {
        waves::leave_c40(ctx);
    }
}

/// Before the map of a campaign's mission is read (fixes C22, C29 and C35 act while it is).
pub fn before_mission(ctx: &mut Ctx) {
    if let Some(ahead) = ctx.rules_ahead(None) {
        ctx.set_rules(ahead.next);
    }
}
