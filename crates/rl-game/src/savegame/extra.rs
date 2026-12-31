//! Our own data behind a saved game (P6-41, `docs/re/FORMATS.md`): what a game has that the original does not know
//! ([`Extra`]), and the block of tagged sections that carries it. It stands behind the original's data, which the
//! original's loader reads by size and never past; and only if there is something to say, so that any other save is
//! the original's to the byte.
//!
//! The same block goes wherever this state goes: into a saved game, over the network, into a recording and into the
//! state's hash. It is the same for equal states.
//!
//! A new section: a field of [`Extra`] and a line in [`SECTIONS`].

use crate::buildings::queue::Queue;
use crate::buildings::rally::{Rally, Target};
use crate::layout::buildings::Building;
use crate::layout::misc::SLOT_FILE_PTRS;
use crate::multiplayer::newborn::Born;
use crate::port::{Ctx, Mem};
use crate::savefile;

/// What the block begins with.
pub use rl_host::campaign::OWN_DATA as MAGIC;
/// The version of the block's form. A section that changes gets a new tag instead.
const VERSION: u32 = 1;
/// The magic, the version, the length of the sections and the checksum of these two.
const HEAD: usize = 20;
/// A section's tag, length and checksum.
const SECTION_HEAD: usize = 12;

pub type Tag = [u8; 4];

/// What a game has of ours. It has no place in the original's memory; a load or a new map clears it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extra {
    /// The rally points of the players' buildings (fix C54), in the order of the buildings.
    pub rally: Vec<Rally>,
    /// The production queues of the players (fix C56), in the order of the clans and building types.
    pub queues: Vec<Queue>,
    /// The units and buildings made in the last turns of a network game (fix C57), in the order of kinds and numbers.
    pub born: Vec<Born>,
}

/// How a part of [`Extra`] becomes a section and comes back.
struct Section {
    tag: Tag,
    /// Nothing: the section is left out.
    write: fn(&Extra) -> Vec<u8>,
    /// None: this is no content of such a section.
    read: fn(&mut Extra, &[u8]) -> Option<()>,
}

const SECTIONS: [Section; 3] = [
    Section { tag: *b"RALY", write: write_rally, read: read_rally },
    Section { tag: *b"PROD", write: write_queues, read: read_queues },
    Section { tag: *b"BORN", write: write_born, read: read_born },
];

/// Eight bytes for each point: the building, the clan, 0 for a tile or 1 for a building, the tile or the building,
/// and the tile that this building stands at (0 for a tile).
fn write_rally(e: &Extra) -> Vec<u8> {
    let mut out = Vec::new();
    for r in &e.rally {
        let (what, to, at) = match r.target {
            Target::Tile(tile) => (0, tile, 0),
            Target::Building { id, tile } => (1, id, tile),
        };
        out.extend(r.building.to_le_bytes());
        out.extend([r.clan, what]);
        out.extend(to.to_le_bytes());
        out.extend(at.to_le_bytes());
    }
    out
}

fn read_rally(e: &mut Extra, data: &[u8]) -> Option<()> {
    let (points, []) = data.as_chunks::<8>() else { return None };
    for &[a, b, clan, what, c, d, x, y] in points {
        let [building, to, at] = [[a, b], [c, d], [x, y]].map(u16::from_le_bytes);
        let known = |id: u16| u32::from(id) < Building::COUNT;
        let target = match what {
            0 if at == 0 => Target::Tile(to),
            1 if known(to) => Target::Building { id: to, tile: at },
            _ => return None,
        };
        if !known(building) || clan >= 4 || e.rally.last().is_some_and(|r| r.building >= building) {
            return None;
        }
        e.rally.push(Rally { building, clan, target });
    }
    Some(())
}

/// For each queue the clan, the type of building, whether it repeats, the last unit's type (0xff for none), the number
/// of units that wait and the type of each.
fn write_queues(e: &Extra) -> Vec<u8> {
    let mut out = Vec::new();
    for q in &e.queues {
        out.extend([q.clan, q.kind, q.repeat as u8, q.last.unwrap_or(0xff), q.units.len() as u8]);
        out.extend(&q.units);
    }
    out
}

fn read_queues(e: &mut Extra, mut data: &[u8]) -> Option<()> {
    while !data.is_empty() {
        let (&[clan, kind, repeat, last, n], rest) = data.split_first_chunk::<5>()?;
        let (units, rest) = rest.split_at_checked(n as usize)?;
        let last = Some(last).filter(|&u| u != 0xff);
        let q = Queue { clan, kind, units: units.to_vec(), last, repeat: repeat == 1 };
        let in_order = e.queues.last().is_none_or(|p| (p.clan, p.kind) < (clan, kind));
        if repeat > 1 || !in_order || !q.is_sound() {
            return None;
        }
        e.queues.push(q);
        data = rest;
    }
    Some(())
}

/// Eight bytes for each: what it is, nothing, its number and the turn.
fn write_born(e: &Extra) -> Vec<u8> {
    let mut out = Vec::new();
    for b in &e.born {
        out.extend([b.what, 0]);
        out.extend(b.id.to_le_bytes());
        out.extend(b.turn.to_le_bytes());
    }
    out
}

fn read_born(e: &mut Extra, data: &[u8]) -> Option<()> {
    let (all, []) = data.as_chunks::<8>() else { return None };
    for &[what, zero, a, b, t0, t1, t2, t3] in all {
        let born = Born { what, id: u16::from_le_bytes([a, b]), turn: u32::from_le_bytes([t0, t1, t2, t3]) };
        if zero != 0 || e.born.last().is_some_and(|l| (l.what, l.id) >= (what, born.id)) {
            return None;
        }
        e.born.push(born);
    }
    Some(())
}

/// Why a load leaves data out ([`crate::port::Backend::extra_left_out`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeftOut {
    /// All of it: the block is cut or damaged.
    Damaged,
    /// All of it: the block has the form of this later version.
    Later(u32),
    /// This section, which this build does not know. The next save does not have it: by then it would speak of a game
    /// that has gone on without it.
    Unknown(Tag),
}

impl Extra {
    pub fn is_empty(&self) -> bool {
        *self == Extra::default()
    }

    /// The block, also if it has no section.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![0; HEAD];
        for s in &SECTIONS {
            let data = (s.write)(self);
            if !data.is_empty() {
                out.extend(section(s.tag, &data));
            }
        }
        let len = (out.len() - HEAD) as u32;
        out[..HEAD].copy_from_slice(&head(VERSION, len));
        out
    }

    /// Reads a block, which may have something behind it, and says which sections it does not know.
    pub fn from_bytes(block: &[u8]) -> Result<(Extra, Vec<Tag>), LeftOut> {
        let u32_at = |b: &[u8], at: usize| b.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let read = || {
            let (version, len) = (u32_at(block, 8)?, u32_at(block, 12)?);
            if block.get(..HEAD)? != head(version, len) {
                return None;
            }
            if version != VERSION {
                return Some(Err(LeftOut::Later(version)));
            }
            let mut rest = block[HEAD..].get(..len as usize)?;
            let (mut extra, mut seen, mut unknown) = (Extra::default(), Vec::new(), Vec::new());
            while !rest.is_empty() {
                let (tag, len) = (*rest.first_chunk::<4>()?, u32_at(rest, 4)? as usize);
                let data = rest.get(SECTION_HEAD..)?.get(..len)?;
                if u32_at(rest, 8)? != checksum(&[&rest[..8], data]) || seen.contains(&tag) {
                    return None;
                }
                seen.push(tag);
                match SECTIONS.iter().find(|s| s.tag == tag) {
                    Some(s) => (s.read)(&mut extra, data)?,
                    None => unknown.push(tag),
                }
                rest = &rest[SECTION_HEAD + len..];
            }
            Some(Ok((extra, unknown)))
        };
        read().unwrap_or(Err(LeftOut::Damaged))
    }
}

fn head(version: u32, len: u32) -> [u8; HEAD] {
    let mut h = [0; HEAD];
    h[..8].copy_from_slice(&MAGIC);
    h[8..12].copy_from_slice(&version.to_le_bytes());
    h[12..16].copy_from_slice(&len.to_le_bytes());
    let sum = checksum(&[&h[..16]]);
    h[16..].copy_from_slice(&sum.to_le_bytes());
    h
}

/// A section with its head. The checksum is of the tag and the length as well.
fn section(tag: Tag, data: &[u8]) -> Vec<u8> {
    let mut out = tag.to_vec();
    out.extend((data.len() as u32).to_le_bytes());
    let sum = checksum(&[&out, data]);
    out.extend(sum.to_le_bytes());
    out.extend(data);
    out
}

/// CRC-32, as in zip and PNG files.
fn checksum(parts: &[&[u8]]) -> u32 {
    let all = parts.iter().copied().flatten();
    !all.fold(!0u32, |c, &b| (0..8).fold(c ^ u32::from(b), |c, _| c >> 1 ^ (0xedb8_8320 & (c & 1).wrapping_neg())))
}

/// Writes the block to the open file, behind all else; nothing if there is nothing to say.
pub(super) fn write(ctx: &mut Ctx) {
    const PIECE: usize = 0x100;
    // Who is young is of no use but to the orders on their way in a network game.
    let extra = Extra { born: Vec::new(), ..ctx.state().extra.clone() };
    if extra.is_empty() {
        return;
    }
    let block = extra.to_bytes();
    ctx.with_stack(PIECE as u32, |ctx, buf| {
        for piece in block.chunks(PIECE) {
            ctx.wr_bytes(buf, piece);
            savefile::write(ctx, buf, piece.len() as u32);
        }
    });
}

/// Nothing of the game before is left.
pub(super) fn clear(ctx: &mut Ctx) {
    ctx.state_mut().extra = Extra::default();
}

/// Takes the block of the saved game in `slot`, which has been loaded. The file is read apart from the game's own
/// reading of it, which would leave other bytes in the game's memory. Where the original's data ends is not asked:
/// they cannot hold [`MAGIC`] but by a chance of 1 in 2^42, and then the checksum would not fit.
pub(super) fn read(ctx: &mut Ctx, slot: u8) {
    let path = ctx.rd32(SLOT_FILE_PTRS + slot as u32 * 4);
    let path = ctx.host_cstr(path);
    let Some(file) = ctx.game_file(&path) else { return };
    let Some(at) = rl_host::campaign::own_data(&file) else { return };
    match Extra::from_bytes(&file[at..]) {
        Ok((extra, unknown)) => {
            ctx.state_mut().extra = extra;
            unknown.into_iter().for_each(|tag| ctx.extra_left_out(LeftOut::Unknown(tag)));
        }
        Err(why) => ctx.extra_left_out(why),
    }
}

#[cfg(test)]
#[path = "extra_tests.rs"]
mod tests;
