//! The list of the state's fields ([`FIELDS`]), by owner. Together they claim the exe's writable
//! sections and the heap blocks found from them; `rl-tool digest --cover` shows what is left out.
//! Lengths come from the code that allocates, saves or indexes each table; "to" a neighbour where only
//! the next known address bounds it. The groups after [`Owner::Waves`] are owned by no batch of part C.

use super::{Field, Owner, Place};
use crate::layout::ai::{AiClan, AiClanC, AiEcon, Squad, Task};
use crate::layout::buildings::{BUILDING_COUNTS, BUILDING_TYPE_ENABLED, Building};
use crate::layout::economy::{StockEntry, Storage};
use crate::layout::map::{
    FILL_MAP_PTR, FOG_COUNTS, FOG_MAPS, Footprint, MAP_ENTRIES_PTR, MapEntry, PLANE_PTRS, TERRAIN_IMAGE_VALUE,
    TILE_AUX_PTR, TILE_CLASS_PTR, TILE_FLAGS_PTR, TILE_IMAGE_FLAGS_PTR, TILE_IMAGES_PTR, TILE_OCCUPANT_PTR,
};
use crate::layout::messages::Message;
use crate::layout::objectives::{Objective, Zone, ZoneB};
use crate::layout::players::{ClanEntry, ClanFlag, ClanState, GrudgeEvent, PLAYERS_PTR, Player, SAVED_PLAYERS_PTR};
use crate::layout::projectiles::{PROJECTILE_COUNT, PROJECTILES_PTR, Projectile};
use crate::layout::research::{ResearchItem, ResearchState};
use crate::layout::sections::IniSection;
use crate::layout::sound::Channel;
use crate::layout::sprites::{CLAN_TYPE_BYTES, RECORD_PTRS, REMAP_A, TINT_TABLES};
use crate::layout::units::{GROUP_TABLE, UNIT_BLOCKS_PTR, UNITS_PTR, Unit, UnitStats};
use crate::layout::waves::{MonsterOrder, WaveTimer};
use Owner::*;
use Place::*;

/// `count` records of `stride` bytes at `addr`.
const fn at(owner: Owner, name: &'static str, addr: u32, stride: u32, count: u32) -> Field {
    Field::new(owner, name, At(addr), stride, count)
}

/// The bytes from `addr` up to `end`, `stride` to a record.
const fn to(owner: Owner, name: &'static str, addr: u32, end: u32, stride: u32) -> Field {
    assert!((end - addr).is_multiple_of(stride), "whole records");
    at(owner, name, addr, stride, (end - addr) / stride)
}

/// Records in the heap block that the dword at `ptr` points to.
const fn block(owner: Owner, name: &'static str, ptr: u32, stride: u32, count: u32) -> Field {
    Field::new(owner, name, Block(ptr), stride, count)
}

/// Bytes of a tile plane of one byte a tile.
const TILES: u32 = 0x10000;

pub const FIELDS: &[Field] = &[
    at(Rng, "rng.seed", 0x497164, 4, 1),
    //
    block(Projectiles, "projectiles.records", PROJECTILES_PTR.addr, Projectile::STRIDE, PROJECTILE_COUNT)
        .parts(Projectile::FIELDS),
    //
    at(Messages, "messages.queue", Message::BASE, Message::STRIDE, Message::COUNT).parts(Message::FIELDS),
    to(Messages, "messages.indexes", 0x507d54, 0x507d5a, 1),
    //
    block(Minimap, "minimap.shown", 0x507d5c, 1, 0x4000),
    block(Minimap, "minimap.layer b", 0x507d60, 1, 0x4000),
    block(Minimap, "minimap.layer c", 0x507d64, 1, 0x4000),
    to(Minimap, "minimap.position", 0x507d68, 0x507d70, 2),
    at(Minimap, "minimap.size", 0x496fe0, 2, 2),
    //
    at(Research, "research.states", ResearchState::BASE, ResearchState::STRIDE, 4).parts(ResearchState::FIELDS),
    at(Research, "research.saved states", ResearchState::BASE + 0x40, ResearchState::STRIDE, 4)
        .parts(ResearchState::FIELDS),
    at(Research, "research.lab workers", 0x508174, 2, 4),
    at(Research, "research.items", 0x50817c, ResearchItem::STRIDE, 4 * 30).parts(ResearchItem::FIELDS),
    at(Research, "research.discoveries", 0x50871c, 1, 4),
    //
    at(Sound, "sound.channels", Channel::BASE, Channel::STRIDE, Channel::COUNT)
        .refs(&[0x4, 0x18, 0x1c, 0x20, 0x28])
        .parts(Channel::FIELDS),
    to(Sound, "sound.flags", 0x521f84, 0x521f94, 4),
    to(Sound, "sound.music", 0x521f94, 0x521fc0, 0x2c).refs(&[0x4, 0x18, 0x1c, 0x20, 0x28]).parts(Channel::FIELDS),
    block(Sound, "sound.music holder", 0x521fc0, 8, 1).refs(&[0, 4]),
    to(Sound, "sound.ready", 0x521fc4, 0x521fc8, 4),
    at(Sound, "sound.bank a", 0x521fc8, 4, 3),
    block(Sound, "sound.bank a sounds", 0x521fd4, 1, 0),
    at(Sound, "sound.bank a data", 0x521fd8, 0xc, 1).refs(&[4]),
    at(Sound, "sound.bank b", 0x521fe4, 4, 3),
    block(Sound, "sound.bank b sounds", 0x521ff0, 1, 0),
    at(Sound, "sound.bank b data", 0x521ff4, 0xc, 1).refs(&[4]),
    at(Sound, "sound.bank c", 0x522000, 4, 3),
    block(Sound, "sound.bank c sounds", 0x52200c, 1, 0),
    at(Sound, "sound.bank c data", 0x522010, 0xc, 1).refs(&[4]),
    to(Sound, "sound.bank folder", 0x52201c, 0x52211c, 1),
    at(Sound, "sound.pairs", 0x52211c, 8, 20).refs(&[0, 4]),
    at(Sound, "sound.variant counter", 0x5221bc, 4, 1),
    to(Sound, "sound.file path", 0x5221c0, 0x522224, 1),
    at(Sound, "sound.directsound", 0x522224, 8, 1).refs(&[4]),
    block(Sound, "sound.scratch", 0x52222c, 1, 0x27100),
    at(Sound, "sound.blocks held", 0x522230, 4, 1),
    at(Sound, "sound.extra indexes", 0x5223d8, 4, 4),
    to(Sound, "sound.volumes", 0x498f14, 0x498f6c, 4),
    to(Sound, "sound.cd", 0x4e2f28, 0x4e2f34, 4),
    at(Sound, "sound.cd track", 0x496fdc, 4, 1),
    //
    at(Economy, "economy.stock", StockEntry::BASE, StockEntry::STRIDE, StockEntry::COUNT).parts(StockEntry::FIELDS),
    at(Economy, "economy.storage", Storage::BASE, Storage::STRIDE, Storage::COUNT).parts(Storage::FIELDS),
    //
    block(Players, "players.records", PLAYERS_PTR.addr, Player::STRIDE, 5).parts(Player::FIELDS),
    block(Players, "players.saved records", SAVED_PLAYERS_PTR.addr, Player::STRIDE, 5).parts(Player::FIELDS),
    at(Players, "players.new game, local clan", 0x508040, 1, 4),
    at(Players, "players.hostile acts", 0x508044, 0x14, 5),
    at(Players, "players.pair flags", 0x5080b0, 0x10, 4),
    at(Players, "players.thefts left", 0x4e19bc, 1, 4),
    at(Players, "players.grudge events", GrudgeEvent::BASE, GrudgeEvent::STRIDE, GrudgeEvent::COUNT)
        .parts(GrudgeEvent::FIELDS),
    at(Players, "players.unit type bonuses", ClanEntry::BASE, ClanEntry::STRIDE, 4 * 26).parts(ClanEntry::FIELDS),
    at(Players, "players.building type bonuses", ClanFlag::BASE, ClanFlag::STRIDE, 4 * 22).parts(ClanFlag::FIELDS),
    //
    at(Objectives, "objectives.mission", 0x496fe4, 1, 1),
    at(Objectives, "objectives.slots", Objective::BASE, Objective::STRIDE, Objective::COUNT).parts(Objective::FIELDS),
    to(Objectives, "objectives.victory, rivals", 0x4e1d84, 0x4e1d88, 1),
    at(Objectives, "objectives.done", 0x4e1d88, 1, 12),
    at(Objectives, "objectives.done ticks", 0x4e061c, 4, 1),
    at(Objectives, "objectives.met", 0x4e05a0, 1, 1),
    at(Objectives, "objectives.zones", Zone::BASE, Zone::STRIDE, Zone::COUNT).parts(Zone::FIELDS),
    at(Objectives, "objectives.zones b", ZoneB::BASE, ZoneB::STRIDE, ZoneB::COUNT).parts(ZoneB::FIELDS),
    at(Objectives, "objectives.zones b counter", 0x50d99c, 4, 1),
    at(Objectives, "objectives.ini sections", IniSection::BASE, IniSection::STRIDE, 5).parts(IniSection::FIELDS),
    //
    at(Map, "map.size", 0x497168, 2, 2),
    block(Map, "map.tile images", TILE_IMAGES_PTR.addr, 2, TILES),
    block(Map, "map.tile classes", TILE_CLASS_PTR.addr, 1, TILES),
    block(Map, "map.tile flags", TILE_FLAGS_PTR.addr, 1, TILES),
    block(Map, "map.tile aux", TILE_AUX_PTR.addr, 1, TILES),
    block(Map, "map.tile occupants", TILE_OCCUPANT_PTR.addr, 2, TILES),
    block(Map, "map.image flags", TILE_IMAGE_FLAGS_PTR.addr, 1, 0x2be),
    Field::new(Map, "map.planes", Blocks { at: PLANE_PTRS.addr, n: 4 }, 1, TILES),
    Field::new(Map, "map.fog", Blocks { at: FOG_MAPS.addr, n: 4 }, 1, TILES),
    Field::new(Map, "map.fog counts", Blocks { at: FOG_COUNTS.addr, n: 4 }, 1, TILES),
    at(Map, "map.image values", TERRAIN_IMAGE_VALUE.addr, 1, 0x2be),
    at(Map, "map.footprints", Footprint::BASE, Footprint::STRIDE, Footprint::COUNT).parts(Footprint::FIELDS),
    block(Map, "map.fill", FILL_MAP_PTR.addr, 1, TILES),
    at(Map, "map.spread row", 0x4973e8, 2, 1),
    to(Map, "map.fill queue", 0x4e0732, 0x4e0f32, 2),
    at(Map, "map.region identity, ones", 0x4e1570, 0x100, 2),
    //
    at(Lists, "lists.unit lists", 0x508728, 2, 4 * 0x100),
    Field::new(Lists, "lists.groups", Rows { ptr: GROUP_TABLE.addr, n: 4 }, 0x68, 26),
    at(Lists, "lists.group grid", 0x508f30, 5, 8),
    //
    block(Units, "units.records", UNITS_PTR.addr, Unit::STRIDE, 800).parts(Unit::FIELDS),
    Field::new(Units, "units.routes", Rows { ptr: UNIT_BLOCKS_PTR.addr, n: 0x320 }, 2, 0x100),
    Field::new(Units, "units.damage by type", Rows { ptr: CLAN_TYPE_BYTES.addr, n: 0x1b }, 1, 0x1b),
    at(Units, "units.captain bonus", 0x4965ac, 2, 1),
    at(Units, "units.stats", UnitStats::BASE, UnitStats::STRIDE, UnitStats::COUNT).parts(UnitStats::FIELDS),
    at(Units, "units.damage 1d, 1e", 0x49716c, 2, 2),
    at(Units, "units.route done", 0x496302, 1, 1),
    at(Units, "units.selected", 0x496304, 2, 1),
    at(Units, "units.alarm sound", 0x496ac8, 4, 1),
    at(Units, "units.route flags", 0x4e0f34, 1, 4),
    at(Units, "units.selected route", 0x4e0f3c, 4, 1).refs(&[0]),
    to(Units, "units.route search", 0x4e0f40, 0x4e0f50, 2),
    at(Units, "units.route targets", 0x4e0f50, 4, 1).refs(&[0]),
    to(Units, "units.route lists", 0x4e0f54, 0x4e156c, 2),
    to(Units, "units.command flag, own occupant", 0x4e1770, 0x4e1774, 1),
    to(Units, "units.alive by clan", 0x4e1928, 0x4e1934, 2),
    at(Units, "units.types enabled", 0x4e1934, 26, 4),
    at(Units, "units.rank copy", 0x4e19c4, 10, 4),
    at(Units, "units.ranks", 0x4e19ec, 10, 4),
    at(Units, "units.clan records", 0x4e1a14, 8, 4),
    at(Units, "units.make way", 0x4e1a34, 2, 2),
    at(Units, "units.alive", 0x4e1a38, 2, 2),
    at(Units, "units.type and clan words", 0x4e1a3c, 8, 26),
    //
    at(Buildings, "buildings.records", Building::BASE, Building::STRIDE, Building::COUNT).parts(Building::FIELDS),
    at(Buildings, "buildings.counts", BUILDING_COUNTS.addr, 22, 4),
    at(Buildings, "buildings.lists by clan", 0x4dd6e8, 0x8f0, 4),
    at(Buildings, "buildings.alive by clan", 0x4dfaa8, 4, 4),
    to(Buildings, "buildings.refund clan", 0x4dfab8, 0x4dfad4, 1),
    at(Buildings, "buildings.types enabled", BUILDING_TYPE_ENABLED.addr, 22, 4),
    to(Buildings, "buildings.clan figures", 0x4dfb48, 0x4dfba0, 1),
    at(Buildings, "buildings.last by clan", 0x495be0, 2, 4),
    to(Buildings, "buildings.ini values", 0x495be8, 0x495bf8, 1),
    to(Buildings, "buildings.turret values", 0x495bfa, 0x495c04, 2),
    to(Buildings, "buildings.types", 0x495d8c, 0x496204, 0x34),
    //
    to(Trade, "trade.panel zones", 0x496d6c, 0x496f7c, 4),
    to(Trade, "trade.window, pick", 0x496f7c, 0x496f88, 1),
    to(Trade, "trade.sides, partners", 0x496f88, 0x496f94, 1),
    to(Trade, "trade.prices and drops", 0x496f94, 0x496fd0, 1),
    to(Trade, "trade.panel states", 0x496fd0, 0x496fdc, 1),
    to(Trade, "trade.window state", 0x4e28f0, 0x4e2918, 1),
    at(Trade, "trade.market states", 0x4e2918, 4, 4),
    to(Trade, "trade.clan state", 0x4e2928, 0x4e296c, 1),
    at(Trade, "trade.slots", 0x4e296c, 20, 4),
    to(Trade, "trade.offers", 0x4e29bc, 0x4e2ea8, 1),
    //
    to(Ai, "ai.rng seed", 0x498db4, 0x498db8, 4),
    at(Ai, "ai.sites", 0x50b18c, 2, 1),
    at(Ai, "ai.site tiles", 0x50b18e, 2, 750),
    at(Ai, "ai.site masks", 0x50b76c, 4, 750),
    at(Ai, "ai.site owners", 0x50c324, 1, 750),
    at(Ai, "ai.word rows", 0x511ffc, 200, 4),
    at(Ai, "ai.tasks", Task::BASE, Task::STRIDE, 100).parts(Task::FIELDS),
    at(Ai, "ai.task lists", 0x5148a0, 0x10, 6).refs(&[0xc]),
    to(Ai, "ai.script counts", 0x514900, 0x514910, 4),
    at(Ai, "ai.script nodes", 0x514910, 0x14, 0x4b4),
    at(Ai, "ai.script entries", 0x51a720, 2, 0x40),
    at(Ai, "ai.clan states", ClanState::BASE, ClanState::STRIDE, ClanState::COUNT).parts(ClanState::FIELDS),
    at(Ai, "ai.clan states tail", 0x51a9cc, 1, 20),
    at(Ai, "ai.squads", Squad::BASE, Squad::STRIDE, Squad::COUNT).parts(Squad::FIELDS),
    at(Ai, "ai.squad next free", 0x51b660, 4, 1),
    at(Ai, "ai.squad heads", 0x51b664, 24 * 4, 5),
    at(Ai, "ai.squad walk", 0x51b844, 8, 1).refs(&[0]),
    at(Ai, "ai.clans", AiClan::BASE, AiClan::STRIDE, AiClan::COUNT).parts(AiClan::FIELDS),
    at(Ai, "ai.economy", AiEcon::BASE, AiEcon::STRIDE, AiEcon::COUNT).parts(AiEcon::FIELDS),
    at(Ai, "ai.radii, weights", 0x51bcdc, 4, 8),
    at(Ai, "ai.zones", 0x51bcfc, 0x1144, 5).parts(AiClanC::FIELDS),
    to(Ai, "ai.planner values", 0x521350, 0x521368, 4),
    //
    to(Waves, "waves.ini values", 0x50a9bc, 0x50a9cc, 4),
    to(Waves, "waves.started, timers", 0x50a9cc, 0x50a9d0, 1),
    at(Waves, "waves.timers", WaveTimer::BASE, WaveTimer::STRIDE, WaveTimer::COUNT).parts(WaveTimer::FIELDS),
    at(Waves, "waves.orders", 0x50ae80, 4, 1),
    at(Waves, "waves.order queue", MonsterOrder::BASE, MonsterOrder::STRIDE, MonsterOrder::COUNT)
        .parts(MonsterOrder::FIELDS),
    at(Waves, "waves.units by level", 0x50af84, 26, 16),
    at(Waves, "waves.level sizes", 0x50b124, 1, 16),
    to(Waves, "waves.lost squads", 0x50b134, 0x50b178, 4),
    to(Waves, "waves.order total, gathered", 0x50b178, 0x50b18c, 4),
    at(Waves, "waves.ambush cursor", 0x5223d4, 4, 1),
    // ---- owned by no subsystem of part C ----
    at(Session, "session.tick, passes, animation tick", 0x508f7c, 4, 3),
    at(Session, "session.screen", 0x4e2f78, 1, 1),
    at(Session, "session.step counter", 0x496d40, 4, 1),
    at(Session, "session.timer divisor", 0x4973ea, 2, 1),
    at(Session, "session.periodic flag", 0x509952, 1, 1),
    //
    to(Interface, "interface.arrow, cast, key step", 0x496204, 0x49620e, 1),
    to(Interface, "interface.fps text", 0x496394, 0x496398, 1),
    to(Interface, "interface.number text", 0x4963b4, 0x4963b8, 1),
    at(Interface, "interface.panel unit", 0x4963c0, 2, 1),
    to(Interface, "interface.group row, gauge", 0x496ac2, 0x496ac8, 2),
    at(Interface, "interface.focus tile", 0x496acc, 4, 1),
    to(Interface, "interface.slot row mode", 0x496d48, 0x496d4c, 1),
    to(Interface, "interface.draw every, gauge", 0x497284, 0x497286, 1),
    to(Interface, "interface.pointer, view limits", 0x49a010, 0x49a038, 2),
    block(Interface, "interface.text box backing", 0x49a03c, 1, 0x1770),
    to(Interface, "interface.text box", 0x49a040, 0x49a050, 2),
    to(Interface, "interface.pointer shown, flags", 0x49a054, 0x49a05c, 1),
    at(Interface, "interface.shake", 0x4dfb44, 1, 1),
    to(Interface, "interface.cursor mode, site grid", 0x4e05a1, 0x4e061c, 1),
    to(Interface, "interface.lead slot", 0x4e0628, 0x4e062e, 2),
    at(Interface, "interface.selection byte", 0x4e0730, 1, 1),
    block(Interface, "interface.lobby title backing", 0x4e1774, 1, 0x1748),
    block(Interface, "interface.lobby panel backing", 0x4e1778, 1, 0x4600),
    block(Interface, "interface.lobby strip backing", 0x4e177c, 1, 0x55f),
    to(Interface, "interface.panel on, frame rate", 0x4e17ac, 0x4e17bc, 1),
    to(Interface, "interface.selection box", 0x4e19b0, 0x4e19b6, 2),
    at(Interface, "interface.focus tick", 0x4e19c0, 4, 1),
    to(Interface, "interface.shake table", 0x4e1c18, 0x4e1d1a, 1),
    at(Interface, "interface.slot row", 0x4e2410, 6, 10),
    at(Interface, "interface.menu list count", 0x4e2f40, 4, 1),
    at(Interface, "interface.menu list", 0x4e2f44, 4, 10).refs(&[0]),
    at(Interface, "interface.menu list title", 0x4e2f6c, 8, 1).refs(&[4]),
    to(Interface, "interface.menu list fonts", 0x4e2f74, 0x4e2f78, 1),
    to(Interface, "interface.wide menus, kept scroll", 0x4e2f79, 0x4e2f7c, 1),
    at(Interface, "interface.view", 0x508720, 2, 4),
    to(Interface, "interface.rows, view offset", 0x508f8d, 0x508f94, 1),
    to(Interface, "interface.scroll, buttons", 0x5099a8, 0x5099b4, 1),
    to(Interface, "interface.click zones", 0x5099b4, 0x50a9b4, 0x10),
    to(Interface, "interface.click zone range", 0x50a9b4, 0x50a9ba, 2),
    to(Interface, "interface.scroll text", 0x50d9a4, 0x511824, 1),
    at(Interface, "interface.scroll text end", 0x511824, 4, 1),
    to(Interface, "interface.scroll text lines", 0x511828, 0x511ff8, 4).refs(&[0]),
    to(Interface, "interface.scroll text position", 0x511ff8, 0x511ffc, 1),
    //
    to(Network, "network.player names", 0x4e03a0, 0x4e05a0, 0x100),
    Field::new(Network, "network.command records", Blocks { at: RECORD_PTRS, n: 4 }, 1, 0x10),
    block(Network, "network.incoming record", RECORD_PTRS + 0x10, 1, 0),
    to(Network, "network.record sizes, received", 0x4e246c, 0x4e24b0, 4),
    to(Network, "network.lobby", 0x4e2f7c, 0x4e5934, 1),
    at(Network, "network.directplay", 0x507db4, 4, 1).refs(&[0]),
    to(Network, "network.session", 0x507db8, 0x508040, 4),
    //
    at(Graphics, "graphics.film", 0x4e1780, 6, 1).refs(&[0]),
    to(Graphics, "graphics.surfaces", 0x4e1788, 0x4e17a0, 4).refs(&[0]),
    to(Graphics, "graphics.screen stride, locks", 0x4e17a0, 0x4e17ac, 4),
    at(Graphics, "graphics.movie sounds", 0x496cd0, 4, 2),
    at(Graphics, "graphics.movie", 0x4e1b0c, 0x10c, 1).refs(&[4]),
    at(Graphics, "graphics.points", 0x4e1da0, 6, 120),
    at(Graphics, "graphics.point drift", 0x496d2c, 6, 1),
    block(Graphics, "graphics.palette copy", 0x49a038, 1, 0x400),
    block(Graphics, "graphics.shaded tiles", MAP_ENTRIES_PTR.addr, MapEntry::STRIDE, 0x100).parts(MapEntry::FIELDS),
    block(Graphics, "graphics.palette", 0x4e24b0, 1, 0x300),
    Field::new(Graphics, "graphics.colour maps", Blocks { at: REMAP_A.addr, n: 5 }, 1, 0x100),
    Field::new(Graphics, "graphics.tint maps", Blocks { at: TINT_TABLES, n: 5 }, 1, 0x100),
    to(Graphics, "graphics.tint colours, ranges", 0x4e24dc, 0x4e27e4, 1),
    Field::new(Graphics, "graphics.sprites", Pictures(0x508f5c), 1, 0),
    Field::new(Graphics, "graphics.pictures b", Pictures(0x508f64), 1, 0),
    Field::new(Graphics, "graphics.pictures c", Pictures(0x508f68), 1, 0),
    at(Graphics, "graphics.sprite table, screen", 0x508f6c, 4, 2).refs(&[0]),
    //
    to(Text, "text.script", 0x4e1d94, 0x4e1d9c, 4),
    block(Text, "text.double byte font", 0x4e1d9c, 1, 0),
    at(Text, "text.line count", 0x4973ec, 2, 1),
    Field::new(Text, "text.lines", Rows { ptr: 0x5099a4, n: 300 }, 1, 0x100),
    //
    to(Files, "files.open dialog name, title", 0x496498, 0x4965ac, 1),
    to(Files, "files.open dialog", 0x4e17d0, 0x4e1920, 1),
    at(Files, "files.save names", 0x496fe8, 0x20, 10),
    to(Files, "files.unpack window", 0x4973ee, 0x4983ee, 1),
    at(Files, "files.open file", 0x4e1d1c, 4, 1).refs(&[0]),
    to(Files, "files.paths", 0x508f94, 0x509694, 0x100),
    //
    to(Shell, "shell.window, error text", 0x4e27e4, 0x4e28f0, 4),
    at(Shell, "shell.probe block", 0x4e2f34, 4, 1).refs(&[0]),
    at(Shell, "shell.allocated", 0x4e2f38, 4, 2),
    //
    to(Runtime, "runtime.c library data", 0x499040, 0x4990bc, 1),
    to(Runtime, "runtime.c library data b", 0x4990c0, 0x499800, 1),
    to(Runtime, "runtime.c library variables", 0x522234, 0x5223d4, 1),
    block(Runtime, "runtime.c library heap", 0x4990bc, 1, 0),
    to(Runtime, "runtime.imports", 0x523000, 0x523e00, 4),
    //
    to(Constants, "constants.strings", 0x494000, 0x495be0, 1),
    at(Constants, "constants.terrain markers", 0x495bf8, 1, 2),
    to(Constants, "constants.building sequences", 0x495c04, 0x495d8c, 1),
    to(Constants, "constants.steps", 0x49620e, 0x496302, 1),
    to(Constants, "constants.facings", 0x496308, 0x496394, 4),
    to(Constants, "constants.number formats", 0x496398, 0x4963b4, 1),
    to(Constants, "constants.number text", 0x4963b8, 0x4963c0, 1),
    to(Constants, "constants.dialog filter", 0x4963c4, 0x496498, 4),
    to(Constants, "constants.unit offsets", 0x496ad0, 0x496cd0, 4),
    to(Constants, "constants.glyph functions", 0x496cd8, 0x496d2c, 4),
    to(Constants, "constants.small a", 0x496d32, 0x496d40, 1),
    at(Constants, "constants.small b", 0x496d44, 4, 1),
    to(Constants, "constants.section 5", 0x497256, 0x497284, 0x2e),
    at(Constants, "constants.tints", 0x496d4c, 1, 32),
    to(Constants, "constants.save files, rivals", 0x497128, 0x497164, 4),
    to(Constants, "constants.ai tables", 0x4983f0, 0x498db4, 4),
    to(Constants, "constants.ai handlers", 0x498db8, 0x498f14, 4),
    to(Constants, "constants.adpcm tables", 0x498f6c, 0x499040, 4),
    to(Constants, "constants.resources", 0x52d000, 0x52d600, 1),
];
