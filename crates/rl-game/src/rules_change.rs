//! A change of rules in a campaign under way (P6-59). It counts from the next load of a saved game or the
//! next start of a mission, never in the mission on the screen. The host knows the campaign's rules and
//! those each saved game was made under ([`crate::port::Backend::rules_ahead`]); a run without a campaign
//! (a recording, a replay, a network game) has no such answer, and nothing here does anything.
//!
//! Ported code asks for the rules afresh each time, so they may change between any two of its calls. What a
//! saved game made under the old rules needs is in `batches/P6-53.md`.

use crate::ai::waves;
use crate::campaign;
use crate::layout::CAMPAIGN_MISSION;
use crate::layout::ai::{SITE_COUNT, SITE_MASKS, SITE_TILES};
use crate::layout::objectives::RIVALS_IN_ZONE;
use crate::layout::sound::CD_DRIVE;
use crate::port::{Ctx, RulesAhead};
use crate::rules::{Fix, Profile, Rules};
use crate::savegame;
use rl_host::campaign::{MOST_RIVALS, RIVALS_MISSION};

/// Loads the saved game in `slot`, which exists, for the game to go on by the campaign's rules.
///
/// If it was made under others, it is loaded as `fixed` loads, so that the change does not lose the monsters'
/// orders past the fourth (C36) and the thieves' luck (C28); and when fix C40 goes off with the change, the waves
/// are made ready for the original's count. Under the rules it was made under it is loaded as it always was.
///
/// The number of rivals that picks mission 9's map is not in the save. It is set back here, so that the mission
/// begun again has the same map (P6-64): the number noted beside the save, else that of the map in it. If neither
/// is known it stays as it is, as it always did.
pub fn load_game(ctx: &mut Ctx, slot: u8) {
    let Some(ahead) = ctx.rules_ahead(Some(slot)) else { return savegame::load_game(ctx, slot) };
    load_by(ctx, slot, ahead);
    if CAMPAIGN_MISSION.get(ctx) == RIVALS_MISSION
        && let Some(rivals) = ahead.rivals.or_else(|| rivals_of_map(ctx))
    {
        RIVALS_IN_ZONE.set(ctx, rivals);
    }
}

/// [`load_game`] with the rules the host has answered.
fn load_by(ctx: &mut Ctx, slot: u8, ahead: RulesAhead) {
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

/// The number of rivals whose map of mission 9 is the one being played, if exactly one is. The sites the map lays
/// out for the computer's buildings tell it: they are in the map file and in a save, the same bytes for each site,
/// and nothing in the game changes where they are and what they are for.
fn rivals_of_map(ctx: &mut Ctx) -> Option<u8> {
    let count = SITE_COUNT.get(ctx);
    let mut sites = count.to_le_bytes().to_vec();
    for i in 0..u32::from(count).min(SITE_TILES.len) {
        sites.extend(SITE_TILES.get(ctx, i).to_le_bytes());
        sites.extend(SITE_MASKS.get(ctx, i).to_le_bytes());
    }
    if count == 0 {
        return None;
    }
    let before = RIVALS_IN_ZONE.get(ctx);
    let maps = [0, 1, 2, 3].map(|rivals| {
        RIVALS_IN_ZONE.set(ctx, rivals);
        ctx.with_stack(0x100, |ctx, name| {
            campaign::map_name(ctx, RIVALS_MISSION, name);
            ctx.host_cstr(CD_DRIVE.addr) + &ctx.host_cstr(name)
        })
    });
    RIVALS_IN_ZONE.set(ctx, before);
    let mut found = (0..=MOST_RIVALS).zip(maps).filter_map(|(rivals, path)| {
        let map = ctx.game_file(&path)?;
        map.windows(sites.len()).any(|w| w == sites).then_some(rivals)
    });
    let first = found.next();
    first.filter(|_| found.next().is_none())
}

/// Before the map of a campaign's mission is read (fixes C22, C29 and C35 act while it is).
pub fn before_mission(ctx: &mut Ctx) {
    if let Some(ahead) = ctx.rules_ahead(None) {
        ctx.set_rules(ahead.next);
    }
}
