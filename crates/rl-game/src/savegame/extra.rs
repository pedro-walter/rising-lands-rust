//! Our own data behind a saved game (P6-41, `docs/re/FORMATS.md`): what a game has that the original does not know
//! ([`Extra`]), and the block of tagged sections that carries it. It stands behind the original's data, which the
//! original's loader reads by size and never past; and only if there is something to say, so that any other save is
//! the original's to the byte.
//!
//! The same block goes wherever this state goes: into a saved game, over the network, into a recording and into the
//! state's hash. It is the same for equal states.
//!
//! A new section: a field of [`Extra`] and a line in [`SECTIONS`].

use crate::layout::misc::SLOT_FILE_PTRS;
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
    /// Of the tests only, until P6-49 has a section to put in its place: no code of the game writes or reads it.
    pub test: Vec<TestQueue>,
}

/// A line of [`Extra::test`], of the form that a production queue would have.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestQueue {
    pub building: u16,
    pub units: Vec<u8>,
}

/// How a part of [`Extra`] becomes a section and comes back.
struct Section {
    tag: Tag,
    /// Nothing: the section is left out.
    write: fn(&Extra) -> Vec<u8>,
    /// None: this is no content of such a section.
    read: fn(&mut Extra, &[u8]) -> Option<()>,
}

const SECTIONS: [Section; 1] = [Section { tag: *b"TEST", write: write_test, read: read_test }];

fn write_test(e: &Extra) -> Vec<u8> {
    let mut out = Vec::new();
    for q in &e.test {
        out.extend(q.building.to_le_bytes());
        out.extend((q.units.len() as u16).to_le_bytes());
        out.extend(&q.units);
    }
    out
}

fn read_test(e: &mut Extra, mut data: &[u8]) -> Option<()> {
    while !data.is_empty() {
        let (&[a, b, c, d], rest) = data.split_first_chunk()?;
        let (units, rest) = rest.split_at_checked(u16::from_le_bytes([c, d]).into())?;
        e.test.push(TestQueue { building: u16::from_le_bytes([a, b]), units: units.to_vec() });
        data = rest;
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
    if ctx.state().extra.is_empty() {
        return;
    }
    let block = ctx.state().extra.to_bytes();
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
