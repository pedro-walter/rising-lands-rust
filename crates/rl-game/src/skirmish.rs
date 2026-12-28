//! Skirmish (P6-48): a one-player game on a map of the network game against computer clans. Not in the
//! original, which plays those maps in a network game only and has nothing on them for its computer clans:
//! no building sites, no waiting places and hardly a start stock (P6-47). [`furnish`] gives them these
//! ([`places`]), also in a network game with computer clans (C20).
//!
//! A skirmish is told by its mission number, [`MISSION`], which a saved game holds. What was chosen
//! ([`Setup`]) is kept in an objective slot that no mission uses ([`SETUP_SLOT`]), which it holds too.

use crate::layout::ai::{AI_RNG_SEED, SITE_COUNT, SITE_MASKS, SITE_OCCUPANTS, SITE_TILES};
use crate::layout::buildings::Building;
use crate::layout::economy::{FOOD, STONE};
use crate::layout::objectives::{OBJECTIVE_DONE, Objective, VICTORY_FLAG, Zone};
use crate::layout::players::{CONTROLLER_AI, CONTROLLER_NONE, ClanState};
use crate::layout::units::{HUMAN_UNITS_ALIVE, unit};
use crate::layout::waves::{WAVE_TIMER_COUNT, WaveTimer};
use crate::layout::{CAMPAIGN_MISSION, SCREEN_ID, TICK_COUNTER};
use crate::objectives::CLAN_COUNT_B;
use crate::port::{Ctx, Mem};
use crate::{ai, diplomacy, economy, map, misc, players, research, rng, savegame, units};

mod places;
pub mod texts;

/// The mission number of a skirmish. The campaign ends with 25, and the original gives 50 to the maps it
/// loads by name.
pub const MISSION: u8 = rl_host::campaign::SKIRMISH;
/// The screen after a skirmish, won or lost: the main menu.
pub const SCREEN_AFTER: u8 = 2;
/// The objective slot that holds the [`Setup`]: its value, and the stock in the first two of its zones. Its
/// kind is that of an unused slot.
const SETUP_SLOT: u32 = 9;
/// The player's clan. The rivals are the ones that follow.
const PLAYER: u8 = 0;

/// The start stock of the rivals, which is the difficulty.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    Easy,
    #[default]
    Normal,
    Hard,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Easy, Level::Normal, Level::Hard];

    pub fn name(self) -> &'static str {
        ["easy", "normal", "hard"][self as usize]
    }

    /// Food and stone, as measured with a player who does nothing (P6-48): the rivals come for him after some 40, 35
    /// and 20 minutes. With less than the first they build nothing to speak of, and more than the last changes
    /// nothing.
    pub fn stock(self) -> (u16, u16) {
        [(100, 60), (180, 120), (300, 200)][self as usize]
    }
}

/// What the player chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    /// The map, an index of [`maps`].
    pub map: u8,
    /// How many computer clans, 1 to 3.
    pub rivals: u8,
    /// The start stock of each of them, food and stone ([`Level::stock`]).
    pub stock: (u16, u16),
    /// Every clan knows all technologies from the start; else they are researched in play.
    pub all_known: bool,
    pub monsters: bool,
}

impl Setup {
    /// Reads `MAP [1-3] [easy|normal|hard|FOOD/STONE] [tech] [monsters]`, the words after the map in any order.
    pub fn parse(text: &str) -> Option<Setup> {
        let mut words = text.split_whitespace();
        let map = words.next()?;
        let map = maps().position(|m| m.eq_ignore_ascii_case(map))? as u8;
        let mut s = Setup { map, rivals: 3, stock: Level::default().stock(), all_known: false, monsters: false };
        for w in words {
            match w {
                "1" | "2" | "3" => s.rivals = w.as_bytes()[0] - b'0',
                "tech" => s.all_known = true,
                "monsters" => s.monsters = true,
                _ => {
                    s.stock = match w.split_once('/') {
                        Some((food, stone)) => (food.parse().ok()?, stone.parse().ok()?),
                        None => Level::ALL.into_iter().find(|l| l.name() == w)?.stock(),
                    }
                }
            }
        }
        Some(s)
    }

    /// Writes it to [`SETUP_SLOT`].
    fn keep(self, ctx: &mut Ctx) {
        let slot = Objective::at(SETUP_SLOT);
        let flags = (self.all_known as u16) << 5 | (self.monsters as u16) << 6;
        slot.set_value(ctx, self.map as u16 | (self.rivals as u16) << 3 | flags);
        slot.set_zones(ctx, 0, self.stock.0);
        slot.set_zones(ctx, 1, self.stock.1);
    }

    /// Reads what [`Setup::keep`] wrote.
    fn kept(ctx: &impl Mem) -> Option<Setup> {
        let slot = Objective::at(SETUP_SLOT);
        let w = slot.value(ctx);
        let s = Setup {
            map: (w & 7) as u8,
            rivals: (w >> 3 & 3) as u8,
            stock: (slot.zones(ctx, 0), slot.zones(ctx, 1)),
            all_known: w & 1 << 5 != 0,
            monsters: w & 1 << 6 != 0,
        };
        (s.rivals > 0 && (s.map as usize) < places::PLACES.len()).then_some(s)
    }
}

/// The names of the maps, as [`Setup::parse`] takes them.
pub fn maps() -> impl Iterator<Item = &'static str> {
    places::PLACES.iter().map(|(name, _)| *name)
}

/// Where the clans of a map may build and wait, by the clan that starts there. Tiles are (x, y).
struct Places {
    /// The size of a lot ([`forbidden`]) and its top left tile.
    sites: [&'static [(u8, u8, u8)]; 4],
    /// The top left tile of 3 by 3.
    waiting: [&'static [(u8, u8)]; 4],
    /// Where monsters come from.
    waves: &'static [(u8, u8)],
}

/// The building types that a lot of `size` is for, by their numbers (`docs/re/AI.md`).
fn kinds(size: u8) -> &'static [u8] {
    match size {
        0 => &[1, 3, 5, 6, 8],
        1 => &[7, 13, 14, 15, 16, 18, 20],
        2 => &[0, 4, 19, 21],
        3 => &[10, 11, 17],
        4 => &[2],
        _ => &[1, 3, 5, 6, 8, 7, 13, 14, 15, 16, 18, 20],
    }
}

/// The mask of a site: a bit for each type that may not stand there.
fn forbidden(size: u8) -> u32 {
    kinds(size).iter().fold(0x3f_ffff, |mask, kind| mask & !(1 << kind))
}

/// What the game under way is, as far as this module minds. It follows from what is in memory (the mission
/// number, the controllers), but is kept apart: the original's functions that ask for it do not read those.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Game {
    /// The campaign, or a network game without computer clans.
    #[default]
    Other,
    Skirmish,
    /// A network game with computer clans (C20).
    Network,
}

/// Whether the game under way is a skirmish.
pub fn playing(ctx: &Ctx) -> bool {
    ctx.state().network_map == Game::Skirmish
}

/// A saved game has been read: whether it is a skirmish.
pub fn loaded(ctx: &mut Ctx) {
    let skirmish = CAMPAIGN_MISSION.get(ctx) == MISSION;
    ctx.state_mut().network_map = if skirmish { Game::Skirmish } else { Game::Other };
}

/// Whether the computer clans play on a map of the network game: in a skirmish or in a network game (C20).
pub fn on_network_map(ctx: &Ctx) -> bool {
    ctx.state().network_map != Game::Other
}

/// Whether `clan` takes no part in the skirmish under way: an empty seat, or beaten.
pub fn is_out(ctx: &Ctx, clan: u8) -> bool {
    playing(ctx) && ClanState::at(clan as u32).eliminated(ctx) != 0
}

/// The skirmish under way, as it was chosen (also after a load).
pub fn setup(ctx: &Ctx) -> Option<Setup> {
    if playing(ctx) { Setup::kept(ctx) } else { None }
}

/// The map of the skirmish that guest memory holds, by its name; none in any other game.
pub fn map_in(m: &impl Mem) -> Option<&'static str> {
    let skirmish = CAMPAIGN_MISSION.get(m) == MISSION;
    Setup::kept(m).filter(|_| skirmish).and_then(|s| maps().nth(s.map as usize))
}

/// Starts a skirmish at the next tick, from any menu screen.
pub fn request(ctx: &mut Ctx, setup: Setup) {
    ctx.state_mut().skirmish = Some(setup);
    SCREEN_ID.set(ctx, 0);
}

/// Loads the map of the skirmish that was asked for ([`request`]), if one was.
pub fn load(ctx: &mut Ctx) -> bool {
    let Some(setup) = ctx.state().skirmish else { return false };
    players::init_new_game(ctx);
    for clan in setup.rivals + 1..4 {
        players::init_record(ctx, clan, CONTROLLER_NONE);
    }
    players::restore_diplomacy(ctx);
    forget_clans(ctx);
    units::ranking::forget_carried(ctx);
    // The generator of the computer clans stands still at these two (a run without a player starts so).
    if AI_RNG_SEED.get(ctx).is_multiple_of(0x7fff_ffff) {
        let seed = rng::rand(ctx) & 0xffff | 1;
        AI_RNG_SEED.set(ctx, seed);
    }
    ctx.state_mut().network_map = Game::Other;
    let name = format!("NET\\{}.NET\0", places::PLACES[setup.map as usize].0);
    ctx.with_stack(0x20, |ctx, path| {
        ctx.wr_bytes(path, name.as_bytes());
        savegame::load_map_file(ctx, path);
    });
    // Still there if the map did not open.
    ctx.state_mut().skirmish = None;
    // The maps' own first views are far from the starts.
    let home = (0..Building::COUNT).map(Building::at).find(|b| b.state(ctx) != 0 && b.owner(ctx) == PLAYER);
    if let Some(b) = home {
        let tile = b.tile(ctx);
        map::centre_view(ctx, tile);
    }
    true
}

/// Clears what the AI keeps of its clans from one mission to the next: a skirmish must neither go on
/// with the research plans of a campaign nor leave its own to one.
fn forget_clans(ctx: &mut Ctx) {
    ctx.wr_bytes(ClanState::BASE, &[0; (4 * ClanState::STRIDE) as usize]);
}

/// The main menu opens: what a skirmish leaves behind goes.
pub fn leave(ctx: &mut Ctx) {
    if playing(ctx) {
        forget_clans(ctx);
        CAMPAIGN_MISSION.set(ctx, 1);
        ctx.state_mut().network_map = Game::Other;
    }
}

/// The map file `path` has been read, and nothing made of it yet ([`savegame::load_map_file`]): sets a
/// skirmish up, and gives the computer clans what the map lacks for them, also in a network game (C20).
pub fn furnish(ctx: &mut Ctx, path: u32) {
    let setup = ctx.state_mut().skirmish.take();
    ctx.state_mut().network_map = Game::Other;
    if setup.is_none() && misc::selection(ctx) == 0 {
        return;
    }
    let mut rivals = 0u8;
    for clan in 0..4 {
        rivals |= ((players::controller(ctx, clan) == CONTROLLER_AI) as u8) << clan;
    }
    if rivals == 0 {
        return;
    }
    ctx.state_mut().network_map = if setup.is_some() { Game::Skirmish } else { Game::Network };
    let path = ctx.host_cstr(path);
    let file = path.rsplit('\\').next().unwrap_or(&path);
    let name = file.split('.').next().unwrap_or(file);
    let known = places::PLACES.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, p)| p);
    if let Some(p) = known {
        settle(ctx, p, rivals);
    }
    let (food, stone) = setup.map_or(Level::default().stock(), |s| s.stock);
    for clan in (0..4u16).filter(|c| rivals & 1 << c != 0) {
        economy::stock::set(ctx, FOOD as u8, food, clan);
        economy::stock::set(ctx, STONE as u8, stone, clan);
    }
    if let Some(s) = setup {
        set_up(ctx, s, known);
    }
}

/// Writes the building sites and the waiting places of the clans in `rivals`, in place of the map's (it
/// has none).
fn settle(ctx: &mut Ctx, p: &Places, rivals: u8) {
    let tile = |x: u8, y: u8| (y as u16) << 8 | x as u16;
    let of = |clan: &usize| rivals & 1 << clan != 0;
    let mut n = 0;
    for &(size, x, y) in (0..4).filter(of).flat_map(|c| p.sites[c]) {
        SITE_TILES.set(ctx, n, tile(x, y));
        SITE_MASKS.set(ctx, n, forbidden(size));
        SITE_OCCUPANTS.set(ctx, n, 0xff);
        n += 1;
    }
    SITE_COUNT.set(ctx, n as u16);
    for (i, &(x, y)) in (0..4).filter(of).flat_map(|c| p.waiting[c]).enumerate() {
        let z = Zone::at(i as u32);
        z.set_x1(ctx, x as u16);
        z.set_y1(ctx, y as u16);
        z.set_x2(ctx, x as u16 + 2);
        z.set_y2(ctx, y as u16 + 2);
        z.set_spare(ctx, 1);
    }
}

/// Seconds between two waves from each place monsters come from, and the groups they come in
/// (`MONSTRE.INI`: single soldiers, firekeepers, thieves, lizards, boars and footmen, and two pairs), as in the
/// middle of the campaign. The maps' own waves come every minute, of every group.
const WAVE_SECONDS: [u16; 4] = [480, 660, 840, 1020];
const WAVE_GROUPS: u16 = 0b11_0111_0111;

/// The rest of a skirmish: the empty seats, the monsters, the technologies and the objective.
fn set_up(ctx: &mut Ctx, setup: Setup, p: Option<&Places>) {
    for clan in setup.rivals + 1..4 {
        for i in 0..Building::COUNT {
            let b = Building::at(i);
            if b.state(ctx) != 0 && b.owner(ctx) == clan {
                b.set_state(ctx, 0);
                b.set_owner(ctx, 0xff);
            }
        }
        for i in 0..0x320 {
            let u = unit(ctx, i);
            if u.state(ctx) != 0 && u.owner(ctx) == clan {
                u.set_state(ctx, 0);
            }
        }
        ClanState::at(clan as u32).set_eliminated(ctx, 1);
    }
    let waves = p.filter(|_| setup.monsters).map_or(&[][..], |p| p.waves);
    WAVE_TIMER_COUNT.set(ctx, waves.len() as u16);
    for (i, (&(x, y), seconds)) in waves.iter().zip(WAVE_SECONDS).enumerate() {
        let w = WaveTimer::at(i as u32);
        w.set_tile(ctx, (y as u16) << 8 | x as u16);
        w.set_levels(ctx, WAVE_GROUPS);
        w.set_interval(ctx, seconds * 30);
        w.set_level(ctx, 0);
        w.set_last(ctx, 0);
    }
    if setup.all_known {
        research::unlock_all(ctx);
        research::copy_states(ctx);
    }
    CAMPAIGN_MISSION.set(ctx, MISSION);
    for i in 0..10 {
        Objective::at(i).set_kind(ctx, 0xff);
        OBJECTIVE_DONE.set(ctx, i, 0);
    }
    Objective::at(0).set_kind(ctx, 5);
    setup.keep(ctx);
}

/// Whether the skirmish is over, for the player's clan ([`crate::objectives::check`], once a tick after the
/// buildings were counted), with [`VICTORY_FLAG`] saying how. Won: every rival is out, allies too, or an
/// alliance with all of them would win at once. A rival is out when it has no building left; walls, gates
/// and crystals do not count, nor does what is still being built, as in the original's own count.
/// Lost: the original's rule for the player, no unit left; the player who still has units may build anew.
pub fn check(ctx: &mut Ctx) -> bool {
    let mut left = 0;
    for clan in 0..4u8 {
        if clan == PLAYER {
            continue;
        }
        let state = ClanState::at(clan as u32);
        if players::controller(ctx, clan) == CONTROLLER_AI && state.eliminated(ctx) == 0 {
            if CLAN_COUNT_B.get(ctx, clan as u32) != 0 {
                left += 1;
                continue;
            }
            beat(ctx, clan);
        }
        // Whoever is out is no target: the clans go for the one they like least.
        for other in 0..4 {
            if other != clan && diplomacy::attitude(ctx, other, clan) != 50 {
                diplomacy::set_attitude(ctx, other, clan, 50);
            }
        }
    }
    let lost = HUMAN_UNITS_ALIVE.get(ctx) == 0;
    let won = left == 0 && !lost;
    if won != (OBJECTIVE_DONE.get(ctx, 0) != 0) {
        OBJECTIVE_DONE.set(ctx, 0, won as u8);
    }
    if won || lost {
        VICTORY_FLAG.set(ctx, won as u8);
    }
    won || lost
}

/// Clan `clan` is out: its AI stops and the units it has left die.
fn beat(ctx: &mut Ctx, clan: u8) {
    eprintln!("[skirmish] clan {clan} is beaten at tick {}", TICK_COUNTER.get(ctx));
    for slot in 0..0x320u16 {
        if unit(ctx, slot as u32).owner(ctx) == clan && units::ops::is_active(ctx, slot) {
            units::walk::kill(ctx, slot);
        }
    }
    ai::squads::disband(ctx, clan as u32);
    ClanState::at(clan as u32).set_eliminated(ctx, 1);
    texts::tell_beaten(ctx, clan);
}

/// Plays mission `mission`, as far as this module sees.
#[cfg(test)]
pub(crate) fn pretend(ctx: &mut Ctx, mission: u8) {
    CAMPAIGN_MISSION.set(ctx, mission);
    loaded(ctx);
}

#[cfg(test)]
mod tests;
