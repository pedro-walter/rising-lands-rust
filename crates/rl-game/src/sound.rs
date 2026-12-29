//! Sound: the channel records and their stack ([`Channel`], [`CHANNEL_TOP`]), the volume sent
//! to each DirectSound buffer, two stacks of (key, entry) pairs, the IMA ADPCM decoders, small
//! `IDirectSoundBuffer` wrappers and the Win16 file and `GlobalAlloc` wrappers the sound loader
//! uses.
//!
//! The DirectSound calls go to the host ([`rl_host::dsound`]); each leaves below the frame what the
//! original's call pushes ([`Ctx::push_residue`]).

use crate::layout::buildings::{Building, in_old_tables};
use crate::layout::sound::*;
use crate::layout::units::Unit;
use crate::port::{ByAddress, Ctx, FromReg, IntoReg, Mem, Regs, port};
use crate::units::table::in_old_table;
use rl_host::dsound::{Format, NewBuffer};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod play_tests;

/// `Release` of a DirectSound object: the references left.
fn release_object(ctx: &mut Ctx, object: u32) -> u32 {
    ctx.push_residue(&[object]);
    let mut host = ctx.host();
    let heap = &mut *host.heap;
    host.dsound.release(heap, object)
}

/// `SetVolume` of `buffer`.
fn set_volume(ctx: &mut Ctx, buffer: u32, volume: u32) -> u32 {
    ctx.push_residue(&[buffer, volume]);
    ctx.host().dsound.set_volume(buffer, volume)
}

/// `SetCurrentPosition` of `buffer` to its start.
fn rewind(ctx: &mut Ctx, buffer: u32) -> u32 {
    ctx.push_residue(&[buffer, 0]);
    ctx.host().dsound.set_current_position(buffer, 0)
}

/// `CreateSoundBuffer` with `desc`, which the original's frame holds at `at`: the result; the
/// buffer is written at `out`.
fn create_sound_buffer(ctx: &mut Ctx, ds: u32, at: u32, out: u32, desc: &NewBuffer) -> u32 {
    ctx.push_residue(&[ds, at, out, 0]);
    let mut host = ctx.host();
    let heap = &mut *host.heap;
    let (r, buffer) = host.dsound.create_sound_buffer(heap, ds, desc);
    drop(host);
    ctx.host_wr_bytes(out, &buffer.to_le_bytes());
    r
}

/// Locks `n` bytes at the start of `buffer` (the result is not checked), runs `f` on their address
/// and unlocks them. The original's two locals, the address and the size, are at `local`.
fn with_locked(ctx: &mut Ctx, buffer: u32, n: u32, local: u32, f: impl FnOnce(&mut Ctx, u32)) {
    let size = local.wrapping_add(4);
    ctx.push_residue(&[buffer, 0, n, local, size, 0, 0, 0]);
    let (_, parts) = ctx.host().dsound.lock(buffer, 0, n, 0);
    if let Some([(p, bytes), _]) = parts {
        ctx.host_wr_bytes(local, &p.to_le_bytes());
        ctx.host_wr_bytes(size, &bytes.to_le_bytes());
    }
    let to = ctx.rd32(local);
    f(ctx, to);
    let (p, bytes) = (ctx.rd32(local), ctx.rd32(size));
    ctx.push_residue(&[buffer, p, bytes, 0, 0]);
    ctx.host().dsound.unlock(buffer, [(p, bytes), (0, 0)]);
}

/// Copies channel record `src` over `dst`, a dword at a time from the start (`rep movsd`).
fn copy_channel(ctx: &mut Ctx, src: u32, dst: u32) {
    for k in 0..Channel::STRIDE / 4 {
        let v = ctx.rd32(src.wrapping_add(k * 4));
        ctx.wr32(dst.wrapping_add(k * 4), v);
    }
}

/// Channel `i`'s address as the original computes it (`i * 44`, wrapping).
fn channel(i: i32) -> Channel {
    Channel::at(i as u32)
}

/// The `used` byte of channel `i`.
fn used_addr(i: i32) -> u32 {
    channel(i).used_addr()
}

/// Guest `0x489dac`: the `SetVolume` value of channel `ch`: its volume (forced to 0x100 first
/// when its sound's word at `+4` is 0x100) times its scale byte (0 counts as 0x100) times the
/// master volume, shifted down 20 bits, looked up in [`VOLUME_DB`].
#[port(0x489dac, abi = "eax=ch:u32 -> eax", check = 0x3433_c568, clobbers = "eflags")]
pub fn volume_db(ctx: &mut Ctx, ch: u32) -> u32 {
    volume_db_inline(ctx, ch)
}

/// The code of [`volume_db`], for the callers that make it inline (no call).
fn volume_db_inline(ctx: &mut Ctx, ch: u32) -> u32 {
    let ch = Channel::from_addr(ch);
    let mut scale = ctx.rd8(ch.scale(ctx).wrapping_add(0xd)) as u32;
    if scale == 0 {
        scale = 0x100;
    }
    if ctx.rd16(ch.sound(ctx).wrapping_add(4)) == 0x100 {
        ch.set_volume(ctx, 0x100);
    }
    let v = ch.volume(ctx).wrapping_mul(scale).wrapping_mul(MASTER_VOLUME.get(ctx));
    let i = (v as i32) >> 20;
    ctx.rd32(VOLUME_DB.wrapping_add((i as u32).wrapping_mul(4)))
}

/// Where the index of a sound's channel is kept (-1: none), by whose it is. Ports take this; in the original's
/// registers and in [`Channel::index_ptr`] it is an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexPlace {
    /// [`Building::sound`].
    Building(Building),
    /// [`Unit::sound`].
    Unit(Unit),
    /// A dword at this address: a sound that has no building or unit.
    At(u32),
}

/// Whether an index is in the old places of the buildings, the clans' lists and the units, but is none of theirs.
fn odd(ctx: &Ctx, a: u32) -> bool {
    in_old_tables(a, 4) || in_old_table(ctx, a, 4)
}

impl IndexPlace {
    /// The place whose address the original has in a register or in a channel.
    pub fn from_address(ctx: &Ctx, addr: u32) -> IndexPlace {
        match (Building::with_sound_at(addr), Unit::with_sound_at(ctx, addr)) {
            (Some(b), _) => IndexPlace::Building(b),
            (_, Some(u)) => IndexPlace::Unit(u),
            _ => IndexPlace::At(addr),
        }
    }

    /// Where the original has it: for its registers, its stack and [`Channel::index_ptr`].
    pub fn address(self, ctx: &Ctx) -> u32 {
        match self {
            IndexPlace::Building(b) => b.sound_address(),
            IndexPlace::Unit(u) => u.sound_address(ctx),
            IndexPlace::At(a) => a,
        }
    }

    pub fn get(self, ctx: &Ctx) -> u32 {
        match self {
            IndexPlace::Building(b) => b.sound(ctx),
            IndexPlace::Unit(u) => u.sound(ctx),
            IndexPlace::At(a) if odd(ctx, a) => ByAddress(ctx).rd32(a),
            IndexPlace::At(a) => ctx.rd32(a),
        }
    }

    pub fn set(self, ctx: &mut Ctx, index: u32) {
        match self {
            IndexPlace::Building(b) => b.set_sound(ctx, index),
            IndexPlace::Unit(u) => u.set_sound(ctx, index),
            IndexPlace::At(a) if odd(ctx, a) => ByAddress(ctx).wr32(a, index),
            IndexPlace::At(a) => ctx.wr32(a, index),
        }
    }
}

impl FromReg for IndexPlace {
    fn from_reg(v: u32) -> IndexPlace {
        Building::with_sound_at(v).map_or(IndexPlace::At(v), IndexPlace::Building)
    }

    fn from_call(ctx: &Ctx, v: u32) -> IndexPlace {
        IndexPlace::from_address(ctx, v)
    }
}

impl IntoReg for IndexPlace {
    fn into_call(self, ctx: &Ctx) -> u32 {
        self.address(ctx)
    }
}

/// Where channel `ch` keeps its index.
fn index_place(ctx: &Ctx, ch: Channel) -> IndexPlace {
    IndexPlace::from_address(ctx, ch.index_ptr(ctx))
}

/// Guest `0x48a517`: when a volume changed ([`VOLUMES_DIRTY`] or [`MASTER_DIRTY`]), sends
/// `SetVolume` to each fixed channel in use whose index is not -1 and whose buffer exists, if
/// its own volume changed or the master did; then to the music channel when it plays and the
/// master changed. Clears both flags. The volume lookup ([`volume_db`]) is inline, as in the
/// original.
#[port(0x48a517, abi = "", check = 0x03b3_642c, clobbers = "eax, eflags")]
pub fn update_volumes(ctx: &mut Ctx) {
    if VOLUMES_DIRTY.get(ctx) != 0 || MASTER_DIRTY.get(ctx) != 0 {
        for i in 0..FIXED_CHANNELS {
            let ch = Channel::at(i);
            if ch.used(ctx) == 0 || index_place(ctx, ch).get(ctx) == u32::MAX {
                continue;
            }
            let holder = ch.holder(ctx);
            if holder == 0 || ctx.rd32(holder) == 0 {
                continue;
            }
            if ch.volume_dirty(ctx) != 1 && MASTER_DIRTY.get(ctx) == 0 {
                continue;
            }
            let v = volume_db_inline(ctx, ch.addr);
            let buf = ctx.rd32(ch.holder(ctx));
            set_volume(ctx, buf, v);
            ch.set_volume_dirty(ctx, 0);
        }
        if MUSIC_ON.get(ctx) != 0 && MASTER_DIRTY.get(ctx) != 0 {
            let v = volume_db_inline(ctx, MUSIC_CHANNEL.addr);
            let buf = ctx.rd32(MUSIC_CHANNEL.holder(ctx));
            set_volume(ctx, buf, v);
        }
        VOLUMES_DIRTY.set(ctx, 0);
    }
    MASTER_DIRTY.set(ctx, 0);
}

/// Pops the top pair of the stack at `base` (top index `top`) into `p`: `p` takes the pair, the
/// entry (`+0x20`) points back at `p`, the old top is cleared. When `p` is the top pair itself
/// it is only popped. 0 when the stack is empty, else 1.
fn pop_pair(ctx: &mut Ctx, base: u32, top: rl_mem::Global<i32>, p: u32) -> u32 {
    let t = top.get(ctx);
    if t < 0 {
        return 0;
    }
    let off = (t as u32) << 3;
    if p == base.wrapping_add(off) {
        top.set(ctx, top.get(ctx).wrapping_sub(1));
        return 1;
    }
    let key = ctx.rd32(base.wrapping_add(off));
    ctx.wr32(p, key);
    let t = top.get(ctx) as u32;
    let entry = ctx.rd32(base.wrapping_add(4).wrapping_add(t.wrapping_mul(8)));
    ctx.wr32(p.wrapping_add(4), entry);
    ctx.wr32(entry.wrapping_add(0x20), p);
    let t = top.get(ctx) as u32;
    ctx.wr32(base.wrapping_add(t.wrapping_mul(8)), 0);
    let t2 = top.get(ctx);
    ctx.wr32(base.wrapping_add(4).wrapping_add(t.wrapping_mul(8)), 0);
    top.set(ctx, t2.wrapping_sub(1));
    1
}

/// The pair of the stack at `base` (top `top`) whose entry holds `a` and `b` at `+0` and
/// `+4`, searched from the bottom: its offset from `base`, or `None`.
fn find_pair(ctx: &Ctx, base: u32, top: rl_mem::Global<i32>, a: u32, b: u32) -> Option<u32> {
    let end = top.get(ctx).wrapping_shl(3);
    let mut off: i32 = 0;
    while off <= end {
        let e = ctx.rd32(base.wrapping_add(4).wrapping_add(off as u32));
        if ctx.rd32(e) == a && ctx.rd32(e.wrapping_add(4)) == b {
            return Some(off as u32);
        }
        off += 8;
    }
    None
}

/// Guest `0x48abdc`: [`pop_pair`] on [`PAIRS_A`].
#[port(0x48abdc, abi = "eax=p:u32 -> eax", check = 0x5c99_e89e, clobbers = "eflags")]
pub fn pop_pair_a(ctx: &mut Ctx, p: u32) -> u32 {
    pop_pair(ctx, PAIRS_A, PAIRS_A_TOP, p)
}

/// Guest `0x48acd3`: the pair of [`PAIRS_A`] whose entry holds `a`, `b` (its address), or 0.
#[port(0x48acd3, abi = "eax=a:u32, edx=b:u32 -> eax", check = 0x930d_543d, clobbers = "edx, eflags")]
pub fn find_pair_a(ctx: &mut Ctx, a: u32, b: u32) -> u32 {
    find_pair(ctx, PAIRS_A, PAIRS_A_TOP, a, b).map_or(0, |off| PAIRS_A.wrapping_add(off))
}

/// Guest `0x48ad0c`: moves the pair `entry` belongs to (its `+0x20`) into `p` and clears the
/// old one.
#[port(0x48ad0c, abi = "eax=p:u32, edx=entry:u32", check = 0x9437_66cd, clobbers = "edx, eflags")]
pub fn take_pair(ctx: &mut Ctx, p: u32, entry: u32) {
    let q = ctx.rd32(entry.wrapping_add(0x20));
    let key = ctx.rd32(q);
    ctx.wr32(p, key);
    ctx.wr32(p.wrapping_add(4), entry);
    ctx.wr32(q, 0);
    ctx.wr32(q.wrapping_add(4), 0);
}

/// Guest `0x48ad2a`: whether [`PAIRS_A`] holds ten pairs or more.
#[port(0x48ad2a, abi = "-> eax", check = 0xd813_fc8d, clobbers = "eflags")]
pub fn pairs_a_full(ctx: &mut Ctx) -> u32 {
    (PAIRS_A_TOP.get(ctx) >= 9) as u32
}

/// Guest `0x48ad3c`: [`pop_pair`] on [`PAIRS_B`].
#[port(0x48ad3c, abi = "eax=p:u32 -> eax", check = 0xfac3_a262, clobbers = "eflags")]
pub fn pop_pair_b(ctx: &mut Ctx, p: u32) -> u32 {
    pop_pair(ctx, PAIRS_B, PAIRS_B_TOP, p)
}

/// Guest `0x48aeb3`: the entry of the [`PAIRS_B`] pair that holds `a`, `b`, or 0.
#[port(0x48aeb3, abi = "eax=a:u32, edx=b:u32 -> eax", check = 0x930d_543d, clobbers = "edx, eflags")]
pub fn find_pair_b(ctx: &mut Ctx, a: u32, b: u32) -> u32 {
    find_pair(ctx, PAIRS_B, PAIRS_B_TOP, a, b).map_or(0, |off| ctx.rd32(PAIRS_B.wrapping_add(4).wrapping_add(off)))
}

/// Guest `0x48aee7`: whether [`PAIRS_B`] holds ten pairs or more.
#[port(0x48aee7, abi = "-> eax", check = 0x0859_7e49, clobbers = "eflags")]
pub fn pairs_b_full(ctx: &mut Ctx) -> u32 {
    (PAIRS_B_TOP.get(ctx) >= 9) as u32
}

/// Guest `0x48aef8`: pushes a channel record: the new [`CHANNEL_TOP`], or -1 when it is
/// [`CHANNEL_TOP_MAX`] already.
#[port(0x48aef8, abi = "-> eax", check = 0xae16_5500, clobbers = "eflags")]
pub fn push_channel(ctx: &mut Ctx) -> u32 {
    let t = CHANNEL_TOP.get(ctx);
    if t == CHANNEL_TOP_MAX {
        return u32::MAX;
    }
    CHANNEL_TOP.set(ctx, t.wrapping_add(1));
    t.wrapping_add(1) as u32
}

/// Guest `0x48af1b`: removes channel record `ch` (setting its index to -1 first when `clear`
/// is not 0): the top record moves into its place and keeps the index `ch` had, and the top is
/// popped. 0 when no stacked record is left, else 1.
#[port(0x48af1b, abi = "eax=ch:u32, edx=clear:u32 -> eax", check = 0xe6a4_67de, clobbers = "edx, eflags")]
pub fn drop_channel(ctx: &mut Ctx, ch: u32, clear: u32) -> u32 {
    let rec = Channel::from_addr(ch);
    let ip = index_place(ctx, rec);
    let index = ip.get(ctx);
    if CHANNEL_TOP.get(ctx) == CHANNEL_TOP_EMPTY {
        return 0;
    }
    if clear != 0 {
        ip.set(ctx, u32::MAX);
    }
    let t = CHANNEL_TOP.get(ctx);
    let top = channel(t).addr;
    if top == ch {
        ctx.wr8(used_addr(t), 0);
        let t = CHANNEL_TOP.get(ctx);
        CHANNEL_TOP.set(ctx, t.wrapping_sub(1));
        return 1;
    }
    copy_channel(ctx, top, ch);
    let ip = index_place(ctx, rec);
    ip.set(ctx, index);
    let t = CHANNEL_TOP.get(ctx);
    ctx.wr8(used_addr(t), 0);
    let t = CHANNEL_TOP.get(ctx);
    CHANNEL_TOP.set(ctx, t.wrapping_sub(1));
    1
}

/// Guest `0x48afd0`: pops [`CHANNEL_TOP`] unless no stacked record is left.
#[port(0x48afd0, abi = "", check = 0xae16_5500, clobbers = "eflags")]
pub fn pop_channel(ctx: &mut Ctx) {
    let t = CHANNEL_TOP.get(ctx);
    if t != CHANNEL_TOP_EMPTY {
        CHANNEL_TOP.set(ctx, t.wrapping_sub(1));
    }
}

/// Guest `0x48afe9`: [`CHANNEL_TOP`].
#[port(0x48afe9, abi = "-> eax", check = 0x5c15_3634, clobbers = "eflags")]
pub fn channel_top(ctx: &mut Ctx) -> u32 {
    CHANNEL_TOP.get(ctx) as u32
}

/// Guest `0x48b11d`: frees channel `i`. The top record: cleared and popped (returns 0).
/// Otherwise, unless no stacked record is left, the top record moves into `i` (keeping the index
/// `i` had) and is popped; returns 1.
#[port(0x48b11d, abi = "eax=i:i32 -> eax", check = 0x3d9a_1c59, clobbers = "eflags")]
pub fn free_channel(ctx: &mut Ctx, i: i32) -> u32 {
    let t = CHANNEL_TOP.get(ctx);
    let popped = t.wrapping_sub(1);
    if i == t {
        // The original stores the low byte of `i ^ top`, which is 0.
        CHANNEL_TOP.set(ctx, popped);
        ctx.wr8(used_addr(i), (i ^ t) as u8);
        return 0;
    }
    let rec = channel(i);
    let index = index_place(ctx, rec).get(ctx);
    let t = CHANNEL_TOP.get(ctx);
    if t == CHANNEL_TOP_EMPTY {
        return 1;
    }
    let top = channel(t).addr;
    if top == rec.addr {
        CHANNEL_TOP.set(ctx, popped);
        ctx.wr8(used_addr(t), 0);
        return 1;
    }
    copy_channel(ctx, top, rec.addr);
    let ip = index_place(ctx, rec);
    ip.set(ctx, index);
    let t = CHANNEL_TOP.get(ctx);
    let t2 = CHANNEL_TOP.get(ctx);
    CHANNEL_TOP.set(ctx, t2.wrapping_sub(1));
    ctx.wr8(used_addr(t), 0);
    1
}

/// Guest `0x48b1e9`: moves channel record `src` into the first free fixed channel (which takes
/// its own number as index, links its buffer holder back and is marked used), then fills `src`
/// from the top record as [`drop_channel`] does. 0 when no fixed channel is free or no stacked
/// record is left, else 1.
#[port(0x48b1e9, abi = "eax=src:i32 -> eax", check = 0x409a_2112, clobbers = "eflags")]
pub fn move_to_free(ctx: &mut Ctx, src: i32) -> u32 {
    let Some(k) = (0..FIXED_CHANNELS as i32).find(|&k| ctx.rd8(used_addr(k)) == 0) else { return 0 };
    let rec = channel(src);
    let dst = channel(k);
    copy_channel(ctx, rec.addr, dst.addr);
    let ip = index_place(ctx, dst);
    ip.set(ctx, k as u32);
    let holder = dst.holder(ctx);
    ctx.wr32(holder.wrapping_add(4), dst.addr);
    dst.set_used(ctx, 1);
    let index = index_place(ctx, rec).get(ctx);
    let t = CHANNEL_TOP.get(ctx);
    if t == CHANNEL_TOP_EMPTY {
        return 0;
    }
    let top = channel(t).addr;
    if top == rec.addr {
        ctx.wr8(used_addr(t), 0);
        CHANNEL_TOP.set(ctx, t.wrapping_sub(1));
        return 1;
    }
    copy_channel(ctx, top, rec.addr);
    let ip = index_place(ctx, rec);
    ip.set(ctx, index);
    let t = CHANNEL_TOP.get(ctx);
    let t2 = CHANNEL_TOP.get(ctx);
    ctx.wr8(used_addr(t), 0);
    CHANNEL_TOP.set(ctx, t2.wrapping_sub(1));
    1
}

/// Guest `0x48b390`: the 12-byte entry of `table` (`+4` the count as a word, `+0xc` the
/// entries) whose first dword is `key`, or 0.
#[port(0x48b390, abi = "eax=key:u32, edx=table:u32 -> eax", check = 0x13f9_3d92, clobbers = "edx, eflags")]
pub fn find_entry(ctx: &mut Ctx, key: u32, table: u32) -> u32 {
    let mut e = ctx.rd32(table.wrapping_add(0xc));
    let mut n: u32 = 0;
    while (n as u16) < ctx.rd16(table.wrapping_add(4)) {
        if ctx.rd32(e) == key {
            return e;
        }
        e = e.wrapping_add(0xc);
        n = n.wrapping_add(1);
    }
    0
}

/// Guest `0x48b3b3`: advances [`VARIANT_COUNTER`] and picks one of the `n` (word at `a+6`)
/// 16-byte variants at `b+0xc` + `a+8`: the counter masked by `n - 1` (so `n` should be a power
/// of two), or the first when `n` is below 2.
#[port(0x48b3b3, abi = "eax=a:u32, edx=b:u32 -> eax", check = 0x9169_c4c8, clobbers = "edx, eflags")]
pub fn pick_variant(ctx: &mut Ctx, a: u32, b: u32) -> u32 {
    VARIANT_COUNTER.set(ctx, VARIANT_COUNTER.get(ctx).wrapping_add(1));
    let m = (ctx.rd16(a.wrapping_add(6)) as u32).wrapping_sub(1);
    if m as i32 > 0 {
        let c = VARIANT_COUNTER.get(ctx);
        let base = ctx.rd32(b.wrapping_add(0xc)).wrapping_add(ctx.rd32(a.wrapping_add(8)));
        ((m & c) << 4).wrapping_add(base)
    } else {
        ctx.rd32(b.wrapping_add(0xc)).wrapping_add(ctx.rd32(a.wrapping_add(8)))
    }
}

/// Guest `0x48b794`: releases the COM object `*pp` (if any) and clears `*pp`.
#[port(0x48b794, abi = "eax=pp:u32", check = 0xd2b3_5bbd, clobbers = "eax, eflags")]
pub fn release(ctx: &mut Ctx, pp: u32) {
    let obj = ctx.rd32(pp);
    if obj != 0 {
        release_object(ctx, obj);
        ctx.wr32(pp, 0);
    }
}

/// The step of ADPCM index `i` ([`ADPCM_STEP`], read as the original does).
fn step(ctx: &Ctx, i: i32) -> i32 {
    (ctx.rd32(ADPCM_STEP.wrapping_sub(2).wrapping_add((i as u32).wrapping_mul(2))) as i32) >> 16
}

/// The next ADPCM index after nibble `nib` from index `i`, kept in 0..=0x58.
fn next_index(ctx: &Ctx, i: i32, nib: u32) -> i32 {
    let d = (ctx.rd32(ADPCM_INDEX.wrapping_sub(2).wrapping_add(nib * 2)) as i32) >> 16;
    d.wrapping_add(i).clamp(0, 0x58)
}

/// The next sample after nibble `nib` (IMA ADPCM), saturated to 16 bits.
fn next_sample(ctx: &Ctx, sample: i32, i: i32, nib: u32) -> i32 {
    let s = step(ctx, i);
    let mut d = s >> 3;
    if nib & 4 != 0 {
        d = d.wrapping_add(s);
    }
    if nib & 2 != 0 {
        d = d.wrapping_add(s >> 1);
    }
    if nib & 1 != 0 {
        d = d.wrapping_add(s >> 2);
    }
    if nib & 8 != 0 {
        d = d.wrapping_neg();
    }
    let v = d.wrapping_add(sample);
    if v as i16 as i32 == v {
        v
    } else if v >= -0x8000 {
        0x7fff
    } else {
        -0x8000
    }
}

/// A block header: the first sample and the index (its third byte).
fn header(ctx: &Ctx, src: u32) -> (i32, i32) {
    let h = ctx.rd32(src);
    (h as u16 as i16 as i32, ((h >> 16) & 0xff) as i32)
}

/// Guest `0x48b8c9`: decodes `len` bytes of mono IMA ADPCM at `src` in blocks of `block` bytes
/// (a 4-byte header, then two samples per byte, low nibble first) into 16-bit samples at `dst`.
/// Stops when less than 4 bytes are left. Returns the bytes written, or 0 when a header's index
/// is above 0x58.
#[port(
    0x48b8c9,
    abi = "eax=src:u32, edx=len:u32, ebx=dst:u32, ecx=block:u32 -> eax",
    pop = 12,
    check = 0x2e98_e5ed,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn decode_adpcm_mono(ctx: &mut Ctx, src: u32, len: u32, dst: u32, block: u32) -> u32 {
    let (mut src, mut out, mut left) = (src, dst, len);
    while left >= 4 {
        let take = if left >= block { block } else { left };
        left = left.wrapping_sub(take);
        let mut count = take.wrapping_sub(4);
        let (mut sample, mut index) = header(ctx, src);
        src = src.wrapping_add(4);
        if index > 0x58 {
            return 0;
        }
        loop {
            ctx.wr16(out, sample as u16);
            out = out.wrapping_add(2);
            count = count.wrapping_sub(1);
            if count == u32::MAX {
                break;
            }
            let b = ctx.rd8(src) as u32;
            src = src.wrapping_add(1);
            let lo = b & 0xf;
            let s1 = next_sample(ctx, sample, index, lo);
            index = next_index(ctx, index, lo);
            ctx.wr16(out, s1 as u16);
            out = out.wrapping_add(2);
            let hi = b >> 4;
            sample = next_sample(ctx, s1, index, hi);
            index = next_index(ctx, index, hi);
        }
    }
    out.wrapping_sub(dst)
}

/// Guest `0x48ba96`: decodes `len` bytes of stereo IMA ADPCM at `src` in blocks of `block` bytes
/// (a header per side, then a dword of eight nibbles per side in turn) into left/right 16-bit
/// pairs at `dst`. Runs until exactly `len` is used up. Returns the bytes written, or 0 when a
/// header's index is above 0x58.
#[port(
    0x48ba96,
    abi = "eax=src:u32, edx=len:u32, ebx=dst:u32, ecx=block:u32 -> eax",
    pop = 12,
    check = 0x9a04_df64,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn decode_adpcm_stereo(ctx: &mut Ctx, src: u32, len: u32, dst: u32, block: u32) -> u32 {
    let (mut src, mut out, mut left) = (src, dst, len);
    let pair = |l: i32, r: i32| ((r as u16 as u32) << 16) | l as u16 as u32;
    while left != 0 {
        left = left.wrapping_sub(block);
        let mut count = block.wrapping_sub(8);
        let (mut sl, mut il) = header(ctx, src);
        src = src.wrapping_add(4);
        if il > 0x58 {
            return 0;
        }
        let (mut sr, mut ir) = header(ctx, src);
        src = src.wrapping_add(4);
        if ir > 0x58 {
            return 0;
        }
        ctx.wr32(out, pair(sl, sr));
        out = out.wrapping_add(4);
        while count != 0 {
            count = count.wrapping_sub(8);
            let mut wl = ctx.rd32(src);
            src = src.wrapping_add(4);
            let mut wr = ctx.rd32(src);
            src = src.wrapping_add(4);
            for _ in 0..8 {
                let nl = wl & 0xf;
                sl = next_sample(ctx, sl, il, nl);
                il = next_index(ctx, il, nl);
                let nr = wr & 0xf;
                sr = next_sample(ctx, sr, ir, nr);
                ir = next_index(ctx, ir, nr);
                ctx.wr32(out, pair(sl, sr));
                out = out.wrapping_add(4);
                wl >>= 4;
                wr >>= 4;
            }
        }
    }
    out.wrapping_sub(dst)
}

/// Guest `0x48be56`: releases [`DIRECT_SOUND`]; 1 (and the pointer cleared) when `Release`
/// returned 0, else 0 (also when there is none).
#[port(0x48be56, abi = "-> eax", check = 0x3b3c_6d06, clobbers = "eflags")]
pub fn release_direct_sound(ctx: &mut Ctx) -> u32 {
    let ds = DIRECT_SOUND.get(ctx);
    if ds == 0 || release_object(ctx, ds) != 0 {
        return 0;
    }
    DIRECT_SOUND.set(ctx, 0);
    1
}

/// `GetStatus` of `buf` into a local 0x10 bytes below the port's entry ESP (where the original
/// keeps it).
fn status(ctx: &mut Ctx, buf: u32) -> u32 {
    status_in(ctx, buf, 0x10)
}

/// [`status`] for a caller whose own frame is `frame` bytes (the local is that far below the
/// entry ESP).
fn status_in(ctx: &mut Ctx, buf: u32, frame: u32) -> u32 {
    ctx.with_stack(frame, |ctx, local| {
        ctx.push_residue(&[buf, local]);
        let (_, status) = ctx.host().dsound.get_status(buf);
        ctx.host_wr_bytes(local, &status.to_le_bytes());
        ctx.rd8(local) as u32
    })
}

/// Guest `0x48be90`: whether buffer `buf` plays (`DSBSTATUS_PLAYING`); 0 for none.
#[port(0x48be90, abi = "eax=buf:u32 -> eax", check = 0x0dab_6e83, clobbers = "eflags")]
pub fn is_playing(ctx: &mut Ctx, buf: u32) -> u32 {
    if buf == 0 {
        return 0;
    }
    (status(ctx, buf) & 1 != 0) as u32
}

/// Guest `0x48beb9`: 1 when buffer `buf` neither plays nor loops (or there is none), else 0.
#[port(0x48beb9, abi = "eax=buf:u32 -> eax", check = 0x0dab_6e83, clobbers = "eflags")]
pub fn is_stopped(ctx: &mut Ctx, buf: u32) -> u32 {
    if buf == 0 {
        return 1;
    }
    (status(ctx, buf) & 5 == 0) as u32
}

/// Guest `0x48bf74`: stops buffer `buf` when it plays or loops. 0 when `Stop` failed, else 1.
#[port(0x48bf74, abi = "eax=buf:u32 -> eax", check = 0xf6a2_4ff2, clobbers = "eflags")]
pub fn stop(ctx: &mut Ctx, buf: u32) -> u32 {
    if buf == 0 || status(ctx, buf) & 5 == 0 {
        return 1;
    }
    ctx.push_residue(&[buf]);
    (ctx.host().dsound.stop(buf) == 0) as u32
}

/// Guest `0x48bfb9`: a duplicate of buffer `src` (`DuplicateSoundBuffer`), rewound to 0; 0 when
/// there is no DirectSound, no `src` or the call failed.
#[port(0x48bfb9, abi = "eax=src:u32 -> eax", check = 0xf7a2_5185, clobbers = "eflags")]
pub fn duplicate(ctx: &mut Ctx, src: u32) -> u32 {
    let ds = DIRECT_SOUND.get(ctx);
    if ds == 0 || src == 0 {
        return 0;
    }
    ctx.with_stack(0x10, |ctx, local| {
        ctx.push_residue(&[ds, src, local]);
        let mut host = ctx.host();
        let heap = &mut *host.heap;
        let (r, made) = host.dsound.duplicate_sound_buffer(heap, ds, src);
        drop(host);
        if r != 0 {
            return 0;
        }
        ctx.host_wr_bytes(local, &made.to_le_bytes());
        let dup = ctx.rd32(local);
        if dup == 0 {
            return 0;
        }
        rewind(ctx, dup);
        ctx.rd32(local)
    })
}

/// Guest `0x48c1a8`: copies `n` bytes from `src` into buffer `buf` (`Lock` at 0, copy into the
/// first part, `Unlock`). Nothing when there is no buffer; the result of `Lock` is not checked.
#[port(0x48c1a8, abi = "eax=buf:u32, edx=src:u32, ebx=n:u32", check = 0xdb9f_396a, clobbers = "eax, edx, ebx, eflags")]
pub fn fill_buffer(ctx: &mut Ctx, buf: u32, src: u32, n: u32) {
    if buf == 0 {
        return;
    }
    // Four saved registers, then the two locals: the pointer and the byte count of part 1.
    ctx.with_stack(0x18, |ctx, ptr| {
        with_locked(ctx, buf, n, ptr, |ctx, dst| {
            let mut data = vec![0u8; n as usize];
            ctx.rd_bytes(src, &mut data);
            ctx.wr_bytes(dst, &data);
        });
    });
}

/// Guest `0x48c017`: `_lopen(path, mode)`.
#[port(0x48c017, abi = "eax=path:u32, edx=mode:u32 -> eax", check = 0xe499_e497, clobbers = "edx, eflags")]
pub fn lopen(ctx: &mut Ctx, path: u32, mode: u32) -> u32 {
    let p = ctx.host_cstr(path);
    ctx.host().win32.lopen(&p, mode)
}

/// Guest `0x48c026`: `_lclose(file)`; 1 unless it failed.
#[port(0x48c026, abi = "eax=file:u32 -> eax", check = 0x5ca3_9bdb, clobbers = "eflags")]
pub fn lclose(ctx: &mut Ctx, file: u32) -> u32 {
    (ctx.host().win32.lclose(file) != rl_host::win32::INVALID) as u32
}

/// Guest `0x48c03e`: `_hread(file, buf, n)`: the bytes read, or -1.
#[port(0x48c03e, abi = "eax=file:u32, edx=buf:u32, ebx=n:u32 -> eax", check = 0xaa35_f009, clobbers = "edx, eflags")]
pub fn hread(ctx: &mut Ctx, file: u32, buf: u32, n: u32) -> u32 {
    let (r, data) = ctx.host().win32.hread(file, n);
    ctx.host_wr_bytes(buf, &data);
    r
}

/// Guest `0x48c05e`: `_llseek(file, offset, origin)`: the new position, or -1.
#[port(
    0x48c05e,
    abi = "eax=file:u32, edx=offset:u32, ebx=origin:u32 -> eax",
    check = 0x9a35_d6d9,
    clobbers = "edx, eflags"
)]
pub fn llseek(ctx: &mut Ctx, file: u32, offset: u32, origin: u32) -> u32 {
    ctx.host().win32.llseek(file, offset, origin)
}

/// Guest `0x48c204`: `GlobalAlloc(0, size)`, counted in [`GLOBAL_BLOCKS`] (even when it failed,
/// which shows `text` in a message box captioned [`ALLOC_CAPTION`]).
#[port(0x48c204, abi = "eax=size:u32, edx=text:u32 -> eax", check = 0x626e_0470, clobbers = "edx, eflags")]
pub fn alloc_global(ctx: &mut Ctx, size: u32, text: u32) -> u32 {
    let mut host = ctx.host();
    let heap = &mut *host.heap;
    let m = host.win32.global_alloc(heap, 0, size);
    drop(host);
    if m != 0 {
        ctx.host_wr_bytes(m, &vec![0; rl_host::heap::Heap::block_size(size) as usize]);
    } else {
        let _owner = MAIN_WINDOW.get(ctx);
        let (text, caption) = (ctx.host_cstr(text), ctx.host_cstr(ALLOC_CAPTION));
        ctx.host().win32.message_box(&text, &caption, 0);
    }
    GLOBAL_BLOCKS.set(ctx, GLOBAL_BLOCKS.get(ctx).wrapping_add(1));
    m
}

/// Sends the MCI command string at `command` and answers its error code (0: success).
fn mci(ctx: &mut Ctx, command: u32) -> u32 {
    let command = ctx.host_cstr(command);
    ctx.host().win32.mci_send_string(&command, 0).0
}

/// Sends the MCI command string at `command` with a reply buffer of `size` bytes at `reply`, and
/// answers its error code. The reply string (when the command gives one) is written at `reply`.
fn mci_reply(ctx: &mut Ctx, command: u32, reply: u32, size: u32) -> u32 {
    let command = ctx.host_cstr(command);
    let (r, bytes) = ctx.host().win32.mci_send_string(&command, size);
    if !bytes.is_empty() {
        ctx.host_wr_bytes(reply, &bytes);
    }
    r
}

/// Guest `0x4679d0`: when the CD device is open, the clock time (ms) at which `track` will have
/// played through: the time format is set to milliseconds, the track's length asked for, the
/// format set back to `tmsf`, and the length added to `timeGetTime`. 0 when the device is not
/// open or any command fails.
#[port(0x4679d0, abi = "eax=track:u32 -> eax", check = 0x3d7d_f1ae, clobbers = "eflags")]
pub fn cd_play_end(ctx: &mut Ctx, track: u32) -> u32 {
    if CD_OPEN.get(ctx) == 0 {
        return 0;
    }
    // The frame: 0x50 bytes of locals below three saved registers; the command at +0, the
    // reply at +0x28.
    ctx.with_stack(0x5c, |ctx, esp| {
        let (command, reply) = (esp, esp + 0x28);
        if mci(ctx, MCI_FORMAT_MS) != 0 {
            return 0;
        }
        ctx.call(0x48cfbb, crate::port::Regs::default(), &[command, MCI_TRACK_LENGTH, track]);
        if mci_reply(ctx, command, reply, 0x28) != 0 || mci(ctx, MCI_FORMAT_TMSF) != 0 {
            return 0;
        }
        let length = crate::crt::string::atoi(ctx, reply);
        ctx.host().win32.time_get_time().wrapping_add(length)
    })
}

/// Guest `0x467af6`: opens the CD device unless it is open: the `open` command for drive
/// [`CD_DRIVE`], the number of tracks (stored in [`CD_TRACK_COUNT`]) and the `tmsf` time format.
/// When all three worked, [`CD_OPEN`] is set and [`CD_PLAYING`] cleared. The original's AL
/// (whether it opened the device) is read by no caller.
#[port(0x467af6, abi = "", check = 0xa5cb_5a0b, clobbers = "eax, eflags")]
pub fn cd_open(ctx: &mut Ctx) {
    if CD_OPEN.get(ctx) != 0 {
        return;
    }
    // The frame: 0x50 bytes of locals below two saved registers; the command, then the reply,
    // at +0.
    ctx.with_stack(0x58, |ctx, buf| {
        let drive = CD_DRIVE.get(ctx) as i8 as i32 as u32;
        ctx.call(0x48cfbb, crate::port::Regs::default(), &[buf, MCI_OPEN, drive]);
        if mci(ctx, buf) != 0 || mci_reply(ctx, MCI_TRACK_COUNT, buf, 0xc) != 0 || mci(ctx, MCI_OPEN_FORMAT_TMSF) != 0 {
            return;
        }
        let count = crate::crt::string::atoi(ctx, buf);
        CD_OPEN.set(ctx, 1);
        CD_TRACK_COUNT.set(ctx, count);
        CD_PLAYING.set(ctx, 0);
    });
}

/// Stops the CD track when one plays: clears the playing flag and [`CD_TRACK`], sends the `stop`
/// command and answers whether it succeeded. Nothing happens (false) when the device is not open
/// or nothing plays.
fn stop_track(ctx: &mut Ctx) -> bool {
    if CD_OPEN.get(ctx) == 0 || CD_PLAYING.get(ctx) == 0 {
        return false;
    }
    CD_PLAYING.set(ctx, 0);
    CD_TRACK.set(ctx, 0);
    mci(ctx, MCI_STOP) == 0
}

/// Starts CD track `track`: the end time is stored in [`CD_TRACK`], then the `play from` command
/// is sent; on success the track number and `repeat` are kept and the playing flag set. The
/// answer is what `0x467a8c` leaves in EAX: 1 on success, else the error code (0 when the device
/// is not open) with its low byte cleared.
fn start_track(ctx: &mut Ctx, track: u32, repeat: u8) -> u32 {
    let end = cd_play_end(ctx, track);
    CD_TRACK.set(ctx, end);
    ctx.with_stack(0x5c, |ctx, command| {
        ctx.call(0x48cfbb, crate::port::Regs::default(), &[command, MCI_PLAY, track]);
        let r = mci(ctx, command);
        if r != 0 {
            return r & !0xff;
        }
        CD_TRACK_NUMBER.set(ctx, track);
        CD_REPEAT.set(ctx, repeat);
        CD_PLAYING.set(ctx, 1);
        1
    })
}

/// Guest `0x467a8c`: plays CD track `track` ([`start_track`]), asking for it to be repeated when
/// `repeat` is non-zero. The answer in EAX is 1 on success; nothing happens when the device is
/// not open.
#[port(
    0x467a8c,
    frame = 0x5c,
    abi = "eax=track:u32, edx=repeat:u8 -> eax",
    check = 0x96f9_1416,
    clobbers = "edx, eflags"
)]
pub fn cd_play(ctx: &mut Ctx, track: u32, repeat: u8) -> u32 {
    if CD_OPEN.get(ctx) == 0 {
        return track & !0xff;
    }
    start_track(ctx, track, repeat)
}

/// Guest `0x467bf0`: when the CD track has played through (the clock is past [`CD_TRACK`]): stops
/// it ([`stop_track`]) and, when [`CD_REPEAT`] is set and the device is open, starts the track
/// again.
#[port(0x467bf0, abi = "", check = 0x8b8f_b599, clobbers = "eax, eflags")]
pub fn cd_update(ctx: &mut Ctx) {
    if CD_OPEN.get(ctx) == 0 || CD_PLAYING.get(ctx) == 0 {
        return;
    }
    let end = CD_TRACK.get(ctx);
    if ctx.host().win32.time_get_time() < end {
        return;
    }
    stop_track(ctx);
    if CD_REPEAT.get(ctx) != 0 && CD_OPEN.get(ctx) != 0 {
        let track = CD_TRACK_NUMBER.get(ctx);
        start_track(ctx, track, 1);
    }
}

/// Guest `0x467a4d`: stops the CD track ([`stop_track`]); the original answers whether it did, in
/// AL, and no caller reads it.
#[port(0x467a4d, abi = "", check = 0xc421_84db, clobbers = "eax, eflags")]
pub fn cd_stop(ctx: &mut Ctx) {
    stop_track(ctx);
}

/// Guest `0x467b85`: stops the CD track and, when that worked, closes the CD device and clears
/// [`CD_OPEN`] if the close worked. Nothing happens when the device is not open or no track plays.
#[port(0x467b85, abi = "", check = 0x5dd9_a5ca, clobbers = "eax, eflags")]
pub fn cd_close(ctx: &mut Ctx) {
    if stop_track(ctx) && mci(ctx, MCI_CLOSE) == 0 {
        CD_OPEN.set(ctx, 0);
    }
}

/// The music channel's handle slot (`sound_music_channel + 0x2c`), freed by `0x489f76`, and the
/// text its failure message shows (not yet named).
const MUSIC_HANDLE_SLOT: u32 = 0x0052_1fc0;
const MUSIC_HANDLE_TEXT: u32 = 0x0049_535c;
/// The word at `0x521f8c` cleared after the free (not yet named). `sound_music_on` is [`MUSIC_ON`].
const MUSIC_WORD_521F8C: u32 = 0x0052_1f8c;

/// Guest `0x489f76`: frees the music channel's handle slot, then clears `sound_music_on` and
/// `0x521f8c`.
#[port(0x489f76, frame = 0x4, abi = "", check = 0xa65b_1e31, clobbers = "eax, eflags")]
pub fn free_music_handle(ctx: &mut Ctx) {
    crate::crt::io::free_global(ctx, MUSIC_HANDLE_SLOT, MUSIC_HANDLE_TEXT);
    MUSIC_ON.set(ctx, 0);
    ctx.wr32(MUSIC_WORD_521F8C, 0);
}

/// Stops (when it plays) and releases the buffer held at `rec` (its first dword), then clears the
/// record's second dword.
fn stop_and_release(ctx: &mut Ctx, rec: u32, saved: u32) {
    // The original's frame: its saved registers.
    ctx.with_stack(saved, |ctx, _| stop_and_release_in(ctx, rec));
}

fn stop_and_release_in(ctx: &mut Ctx, rec: u32) {
    let buf = ctx.rd32(rec);
    if is_playing(ctx, buf) != 0 {
        let buf = ctx.rd32(rec);
        stop(ctx, buf);
    }
    release(ctx, rec);
    ctx.wr32(rec.wrapping_add(4), 0);
}

/// Guest `0x48ac53`: stops and releases the buffer of the record `rec` ([`stop_and_release`]).
#[port(0x48ac53, abi = "eax=rec:u32", check = 0x01f4_e95e, clobbers = "eax, eflags")]
pub fn stop_release(ctx: &mut Ctx, rec: u32) {
    stop_and_release(ctx, rec, 4);
}

/// Guest `0x48adb3`: [`stop_and_release`] on the record `rec`, then takes it off the
/// [`PAIRS_B`] stack ([`pop_pair`]).
#[port(0x48adb3, abi = "eax=rec:u32", check = 0x722e_e452, clobbers = "eax, eflags")]
pub fn stop_release_pop_b(ctx: &mut Ctx, rec: u32) {
    stop_and_release(ctx, rec, 16);
    pop_pair(ctx, PAIRS_B, PAIRS_B_TOP, rec);
}

/// Guest `0x48ae5f`: pushes a pair on [`PAIRS_B`] for a duplicate of buffer `src` ([`duplicate`])
/// with `value` in its second dword; the address of the pair, or 0 when ten pairs are there
/// already or the duplicate failed (the top is raised before the duplicate is made, and stays).
#[port(0x48ae5f, abi = "eax=src:u32, edx=value:u32 -> eax", check = 0x595b_3b25, clobbers = "edx, eflags")]
pub fn push_pair_b(ctx: &mut Ctx, src: u32, value: u32) -> u32 {
    let top = PAIRS_B_TOP.get(ctx);
    if top >= 9 {
        return 0;
    }
    let top = top.wrapping_add(1);
    PAIRS_B_TOP.set(ctx, top);
    let dup = ctx.with_stack(0xc, |ctx, _| duplicate(ctx, src));
    let at = PAIRS_B.wrapping_add((top as u32) << 3);
    ctx.wr32(at, dup);
    if dup == 0 {
        return 0;
    }
    ctx.wr32(at.wrapping_add(4), value);
    at
}

/// Text shown by the allocation of the music holder (`0x48c204`).
const MUSIC_ALLOC_TEXT: u32 = 0x49533c;

/// Guest `0x489f39`: allocates the 8-byte holder of the music channel ([`MUSIC_CHANNEL`] +0x20
/// and +0x2c), points its second dword back at the channel, clears [`MUSIC_ON`] and sets the
/// dword before it. Returns the holder.
#[port(0x489f39, frame = 0x8, abi = "-> eax", check = 0xd26f_040a, clobbers = "eflags")]
pub fn init_music(ctx: &mut Ctx) -> u32 {
    let holder = alloc_global(ctx, 8, MUSIC_ALLOC_TEXT);
    let m = MUSIC_CHANNEL.addr;
    ctx.wr32(m.wrapping_add(0x2c), holder);
    ctx.wr32(m.wrapping_add(0x20), holder);
    ctx.wr32(holder.wrapping_add(4), m);
    let holder = ctx.rd32(m.wrapping_add(0x2c));
    MUSIC_ON.set(ctx, 0);
    ctx.wr32(m.wrapping_sub(8), 1);
    holder
}

/// Guest `0x48a0f4`: sets up the channel record `rec` for the sound `key` of `table`: looks the
/// entry up ([`find_entry`]; 0 when there is none, which also leaves `rec` as it is but for its
/// entry field), then stores the key, table, the variant ([`pick_variant`]), `volume`, the sound
/// word `+4` (`alt` unless it is 0x100) and a zero at +0x14. Returns 1, or 0 for no entry.
#[port(
    0x48a0f4,
    frame = 0x8,
    abi = "eax=rec:u32, edx=key:u32, ebx=table:u32, ecx=volume:u32 -> eax",
    pop = 4,
    check = 0xb448_ddd6,
    clobbers = "edx, eflags"
)]
pub fn set_entry(ctx: &mut Ctx, rec: u32, key: u32, table: u32, volume: u32) -> u32 {
    // The stack argument is read only when the sound's word is not 0x100.
    let sp = ctx.sp();
    let entry = find_entry(ctx, key, table);
    ctx.wr32(rec.wrapping_add(0x18), entry);
    if entry == 0 {
        return 0;
    }
    ctx.wr32(rec, key);
    ctx.wr32(rec.wrapping_add(4), table);
    let e = ctx.rd32(rec.wrapping_add(0x18));
    let variant = pick_variant(ctx, e, table);
    ctx.wr32(rec.wrapping_add(0x1c), variant);
    ctx.wr32(rec.wrapping_add(0xc), volume);
    let e = ctx.rd32(rec.wrapping_add(0x18));
    let w = ctx.rd16(e.wrapping_add(4)) as u32;
    ctx.wr32(rec.wrapping_add(0x10), if w == 0x100 { w } else { ctx.rd32(sp.wrapping_add(4)) });
    ctx.wr32(rec.wrapping_add(0x14), 0);
    1
}

/// Text shown by the allocation of a sound file's data (`0x48c204`) and when freeing it.
const SOUND_ALLOC_TEXT: u32 = 0x4953aa;
const SOUND_FREE_TEXT: u32 = 0x4953d6;
/// Where [`load_file`] builds the path of the file.
const SOUND_PATH: u32 = 0x5221c0;
/// The text appended to the name given to [`load_file`].
const SOUND_PATH_SUFFIX: u32 = 0x4953a5;
/// The magic of a sound file's header (`ABCD`).
const SOUND_MAGIC: u32 = 0x4443_4241;

/// Copies the NUL-terminated string at `src` to `dst`, with its NUL.
fn copy_cstr(ctx: &mut Ctx, mut src: u32, mut dst: u32) {
    loop {
        let b = ctx.rd8(src);
        ctx.wr8(dst, b);
        if b == 0 {
            break;
        }
        src = src.wrapping_add(1);
        dst = dst.wrapping_add(1);
    }
}

/// Guest `0x48b496`: loads the sound file `name` (with [`SOUND_PATH_SUFFIX`] appended, built at
/// [`SOUND_PATH`]): a 16-byte header (the magic, the data size, a dword for `rec + 0x18` and a
/// word for `rec + 4`), then the data into a block of `GlobalAlloc`. Returns the block, or 0
/// when the file does not open, has a wrong header, the block cannot be had or the read is
/// short (the block is freed then).
#[port(0x48b496, frame = 0x2c, abi = "eax=name:u32, edx=rec:u32 -> eax", check = 0xb3cb_c5b2, clobbers = "edx, eflags")]
pub fn load_file(ctx: &mut Ctx, name: u32, rec: u32) -> u32 {
    copy_cstr(ctx, name, SOUND_PATH);
    let mut end = SOUND_PATH;
    while ctx.rd8(end) != 0 {
        end = end.wrapping_add(1);
    }
    copy_cstr(ctx, SOUND_PATH_SUFFIX, end);
    let file = lopen(ctx, SOUND_PATH, 0);
    if file == u32::MAX {
        return 0;
    }
    // The header at the bottom, then the block pointer and the size.
    ctx.with_stack(0x2c, |ctx, esp| {
        hread(ctx, file, esp, 0x10);
        let ok = ctx.rd32(esp) == SOUND_MAGIC;
        if ok {
            let size = ctx.rd32(esp.wrapping_add(4));
            ctx.wr32(esp.wrapping_add(0x14), size);
            let w = ctx.rd32(esp.wrapping_add(0xc)) as u16;
            ctx.wr16(rec.wrapping_add(4), w);
            let d = ctx.rd32(esp.wrapping_add(8));
            ctx.wr32(rec.wrapping_add(0x18), d);
        } else {
            ctx.wr32(esp.wrapping_add(0x14), 0);
        }
        if !ok {
            lclose(ctx, file);
            return 0;
        }
        let size = ctx.rd32(esp.wrapping_add(0x14));
        let block = alloc_global(ctx, size, SOUND_ALLOC_TEXT);
        ctx.wr32(esp.wrapping_add(0x10), block);
        if block == 0 {
            lclose(ctx, file);
            return 0;
        }
        let size = ctx.rd32(esp.wrapping_add(0x14));
        if hread(ctx, file, block, size) != size {
            lclose(ctx, file);
            crate::crt::io::free_global(ctx, esp.wrapping_add(0x10), SOUND_FREE_TEXT);
            return 0;
        }
        lclose(ctx, file);
        ctx.rd32(esp.wrapping_add(0x10))
    })
}

/// The text `0x48b5a6` appends to the name of a sound bank.
const BANK_SUFFIX: u32 = 0x4953a0;
/// The texts shown when the blocks of a bank cannot be freed.
const BANK_HEADER_TEXT: u32 = 0x495405;
const BANK_DATA_TEXT: u32 = 0x495418;
/// The text shown when the scratch block cannot be had.
const SCRATCH_TEXT: u32 = 0x4954b0;
/// The size of the scratch block.
const SCRATCH_SIZE: u32 = 0x27100;

/// Guest `0x48b5a6`: opens the sound bank `rec` (state at +0) called `name`: the header is loaded
/// ([`load_file`]) into +0xc, then the file is opened again from the path that was built (the
/// name and [`BANK_SUFFIX`]) with its handle at +8 and the in-memory data at +0x10 and +0x14
/// cleared. 0 for an open bank, and when the header or the file cannot be had (the header
/// block is freed in the second case); else 1.
#[port(0x48b5a6, frame = 0x10, abi = "eax=name:u32, edx=rec:u32 -> eax", check = 0xa371_a6d9, clobbers = "edx, eflags")]
pub fn open_bank(ctx: &mut Ctx, name: u32, rec: u32) -> u32 {
    if ctx.rd32(rec) == 1 {
        return 0;
    }
    let header = load_file(ctx, name, rec);
    ctx.wr32(rec.wrapping_add(0xc), header);
    if header == 0 {
        return 0;
    }
    copy_cstr(ctx, name, SOUND_PATH);
    let mut end = SOUND_PATH;
    while ctx.rd8(end) != 0 {
        end = end.wrapping_add(1);
    }
    copy_cstr(ctx, BANK_SUFFIX, end);
    let file = lopen(ctx, SOUND_PATH, 0);
    ctx.wr32(rec.wrapping_add(8), file);
    if file == u32::MAX {
        crate::crt::io::free_global(ctx, rec.wrapping_add(0xc), BANK_HEADER_TEXT);
        return 0;
    }
    ctx.wr32(rec.wrapping_add(0x14), 0);
    ctx.wr32(rec.wrapping_add(0x10), 0);
    ctx.wr32(rec, 1);
    1
}

/// Guest `0x48b687`: closes the open sound bank `rec`: frees its in-memory data when it has any
/// (+0x10 is 1), then its header, and closes the file. Nothing for a bank that is not open.
#[port(0x48b687, frame = 0xc, abi = "eax=rec:u32", check = 0xd2b3_5bbd, clobbers = "eax, eflags")]
pub fn close_bank(ctx: &mut Ctx, rec: u32) {
    if ctx.rd32(rec) == 0 {
        return;
    }
    if ctx.rd32(rec.wrapping_add(0x10)) == 1 {
        crate::crt::io::free_global(ctx, rec.wrapping_add(0x14), BANK_DATA_TEXT);
        ctx.wr32(rec.wrapping_add(0x14), 0);
        ctx.wr32(rec.wrapping_add(0x10), 0);
    }
    crate::crt::io::free_global(ctx, rec.wrapping_add(0xc), BANK_HEADER_TEXT);
    let file = ctx.rd32(rec.wrapping_add(8));
    lclose(ctx, file);
    ctx.wr32(rec, 0);
}

/// Guest `0x48b7b1`: a secondary buffer for PCM of `channels` channels, `rate` Hz and `bits`
/// bits, `bytes` long (`CreateSoundBuffer`, flags 0xe0). The buffer, or what the call left in
/// its output slot when it failed; 0 without DirectSound.
#[port(
    0x48b7b1,
    abi = "eax=channels:u32, edx=rate:u32, ebx=bits:u32, ecx=bytes:u32 -> eax",
    check = 0x8688_0bce,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn create_buffer(ctx: &mut Ctx, channels: u32, rate: u32, bits: u32, bytes: u32) -> u32 {
    let ds = DIRECT_SOUND.get(ctx);
    if ds == 0 {
        return 0;
    }
    // Three saved registers and the 0x28 bytes of locals: the description, the format, the
    // output slot.
    ctx.with_stack(0x34, |ctx, d| {
        let align = ((channels.wrapping_mul(bits)) as i32 >> 3) as u16;
        ctx.wr16(d.wrapping_add(0x16), channels as u16);
        ctx.wr16(d.wrapping_add(0x20), align);
        ctx.wr32(d.wrapping_add(0x18), rate);
        ctx.wr32(d.wrapping_add(0x1c), rate.wrapping_mul(align as u32));
        ctx.wr16(d.wrapping_add(0x22), bits as u16);
        ctx.wr16(d.wrapping_add(0x14), 1);
        crate::crt::string::memset(ctx, d, 0, 0x14);
        ctx.wr32(d, 0x14);
        ctx.wr32(d.wrapping_add(4), 0xe0);
        ctx.wr32(d.wrapping_add(8), bytes);
        ctx.wr32(d.wrapping_add(0x10), d.wrapping_add(0x14));
        let out = d.wrapping_add(0x24);
        let format = Format { channels: channels as u16, rate, bits: bits as u16 };
        create_sound_buffer(ctx, ds, d, out, &NewBuffer { flags: 0xe0, bytes, format: Some(format) });
        ctx.rd32(out)
    })
}

/// Guest `0x48bd14`: sets the format of the primary buffer: one is created (`CreateSoundBuffer`,
/// primary flag) and given the format of `channels` channels, `rate` Hz, `align` bytes per
/// sample frame and `bits` bits (`SetFormat`), then released. 1 when all worked, else 0.
#[port(
    0x48bd14,
    abi = "eax=channels:u16, edx=rate:u16, ebx=align:u16, ecx=bits:u16 -> eax",
    check = 0xb829_2e59,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn set_primary_format(ctx: &mut Ctx, channels: u16, rate: u16, align: u16, bits: u16) -> u32 {
    let ds = DIRECT_SOUND.get(ctx);
    if ds == 0 {
        return 0;
    }
    // Two saved registers, the 0x28 bytes of locals and the pushed channel count (at `sp`, the
    // locals at `d`).
    ctx.with_stack(0x34, |ctx, sp| {
        let d = sp.wrapping_add(4);
        let out = d.wrapping_add(0x24);
        ctx.wr32(out, 0);
        let fmt = d.wrapping_add(0x14);
        crate::crt::string::memset(ctx, fmt, 0, 0x10);
        ctx.wr16(d.wrapping_add(0x16), channels);
        ctx.wr16(fmt, 1);
        ctx.wr32(d.wrapping_add(0x18), rate as u32);
        let avg = (rate as u32).wrapping_mul(align as u32);
        ctx.wr32(d.wrapping_add(0x1c), avg);
        ctx.wr16(d.wrapping_add(0x20), align);
        ctx.wr16(d.wrapping_add(0x22), bits);
        crate::crt::string::memset(ctx, d, 0, 0x14);
        ctx.wr32(d, 0x14);
        ctx.wr32(d.wrapping_add(4), 1);
        ctx.wr32(d.wrapping_add(8), 0);
        ctx.wr32(d.wrapping_add(0x10), 0);
        if create_sound_buffer(ctx, ds, d, out, &NewBuffer { flags: 1, ..NewBuffer::default() }) != 0 {
            return 0;
        }
        let buf = ctx.rd32(out);
        if buf == 0 {
            return 0;
        }
        ctx.push_residue(&[buf, fmt]);
        if ctx.host().dsound.set_format(buf, &Format { channels, rate: rate as u32, bits }) != 0 {
            return 0;
        }
        release_object(ctx, buf);
        1
    })
}

/// Guest `0x48bef4`: starts the buffer of channel `rec` unless it plays already: rewound, at the
/// volume of [`volume_db`], looping when the channel's word at +0xc is 1. 1 when it plays
/// then, 0 when there is no buffer or a call failed.
#[port(0x48bef4, frame = 0x18, abi = "eax=rec:u32 -> eax", check = 0x0c62_7af7, clobbers = "eflags")]
pub fn play_channel(ctx: &mut Ctx, rec: u32) -> u32 {
    let holder = ctx.rd32(rec.wrapping_add(0x20));
    let looping = ctx.rd32(rec.wrapping_add(0xc));
    let buf = ctx.rd32(holder);
    let volume = volume_db(ctx, rec);
    if buf == 0 {
        return 0;
    }
    if status_in(ctx, buf, 0x18) & 1 != 0 {
        return 1;
    }
    if rewind(ctx, buf) != 0 || set_volume(ctx, buf, volume) != 0 {
        return 0;
    }
    let flags = (looping == 1) as u32;
    ctx.push_residue(&[buf, 0, 0, flags]);
    (ctx.host().dsound.play(buf, flags) == 0) as u32
}

/// Guest `0x48c070`: reads `n` bytes of `file` into the start of buffer `buf` (`Lock`,
/// [`hread`], `Unlock`). Nothing without a buffer.
#[port(0x48c070, abi = "eax=buf:u32, edx=file:u32, ebx=n:u32", check = 0xeff2_2fab, clobbers = "eax, edx, ebx, eflags")]
pub fn read_into_buffer(ctx: &mut Ctx, buf: u32, file: u32, n: u32) {
    if buf == 0 {
        return;
    }
    // Three saved registers, then the two locals: the pointer and the byte count of part 1.
    ctx.with_stack(0x14, |ctx, ptr| {
        with_locked(ctx, buf, n, ptr, |ctx, dst| {
            hread(ctx, file, dst, n);
        });
    });
}

/// Guest `0x48c0bc`: decodes `n` bytes of IMA ADPCM at `src`, in blocks of `block` bytes, into
/// the start of buffer `buf` (`Lock`, [`decode_adpcm_mono`] for one channel or
/// [`decode_adpcm_stereo`], `Unlock`). Nothing without a buffer.
#[port(
    0x48c0bc,
    abi = "eax=buf:u32, edx=src:u32, ebx=n:u32, ecx=block:u32, stack0=channels:u32",
    check = 0x07d6_0889,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn decode_into_buffer(ctx: &mut Ctx, buf: u32, src: u32, n: u32, block: u32, channels: u32) {
    if buf == 0 {
        return;
    }
    // Three saved registers, then the two locals; the decoders' three stack words and return
    // address go below.
    ctx.with_stack(0x14, |ctx, ptr| {
        with_locked(ctx, buf, n, ptr, |ctx, dst| {
            if channels == 1 {
                ctx.with_stack(0x10, |ctx, _| decode_adpcm_mono(ctx, src, n, dst, block));
            } else {
                ctx.with_stack(0x10, |ctx, _| decode_adpcm_stereo(ctx, src, n, dst, block));
            }
        });
    });
}

/// Guest `0x48c137`: `_llseek(file, offset, 0)`.
#[port(
    0x48c137,
    frame = 0x4,
    abi = "eax=file:u32, edx=offset:u32 -> eax",
    check = 0x654d_4d56,
    clobbers = "edx, eflags"
)]
pub fn seek_start(ctx: &mut Ctx, file: u32, offset: u32) -> u32 {
    llseek(ctx, file, offset, 0)
}

/// Guest `0x48c141`: reads `n` bytes of `file` into the scratch block ([`SCRATCH_BLOCK`]);
/// the block when all were read, else 0 (also without the block).
#[port(0x48c141, frame = 0x8, abi = "eax=file:u32, edx=n:u32 -> eax", check = 0x19d2_4e59, clobbers = "edx, eflags")]
pub fn read_scratch(ctx: &mut Ctx, file: u32, n: u32) -> u32 {
    let block = SCRATCH_BLOCK.get(ctx);
    if block == 0 {
        return 0;
    }
    if hread(ctx, file, block, n) != n {
        return 0;
    }
    SCRATCH_BLOCK.get(ctx)
}

/// Guest `0x48c16c`: allocates the scratch block ([`SCRATCH_BLOCK`], [`SCRATCH_SIZE`] bytes).
/// 1 when it was had, else 0.
#[port(0x48c16c, frame = 0x4, abi = "-> eax", check = 0x9869_3d88, clobbers = "eflags")]
pub fn alloc_scratch(ctx: &mut Ctx) -> u32 {
    let block = alloc_global(ctx, SCRATCH_SIZE, SCRATCH_TEXT);
    SCRATCH_BLOCK.set(ctx, block);
    (block != 0) as u32
}

/// Guest `0x48c51d`: the C library's `rand`: the seed in the per-thread record advances by
/// `seed * 0x41c64e6d + 0x3039` and 15 bits of it (from bit 16) come back. 0 without the record.
#[port(0x48c51d, frame = 0x4, abi = "-> eax", check = 0x2e0b_92a9, clobbers = "esi, edi, eflags")]
pub fn crt_rand(ctx: &mut Ctx) -> u32 {
    let p = crate::crt::stdio::err_record_field(ctx);
    if p == 0 {
        return 0;
    }
    let seed = ctx.rd32(p).wrapping_mul(0x41c6_4e6d).wrapping_add(0x3039);
    ctx.wr32(p, seed);
    (seed >> 16) & 0x7fff
}

/// Guest `0x489e35`: lets go of the buffer holder of channel `rec` (its `+0x20`; nothing when it
/// has none). The buffer is stopped. A channel whose `+0x24` is 1 releases the holder and pops
/// it off the [`PAIRS_B`] stack, leaving none. Any other releases the buffer and looks for a
/// pair of [`PAIRS_B`] with the channel's two key dwords: when there is one it takes the
/// holder's place (the holder moves into it, which points back at the holder) and its own old
/// holder is popped, and the pair's `+0x24` is cleared; when there is none the holder is
/// popped off [`PAIRS_A`].
#[port(0x489e35, abi = "eax=rec:u32", check = 0x2d86_3c89, clobbers = "eax, eflags")]
pub fn release_holder(ctx: &mut Ctx, rec: u32) {
    // Four saved registers and the return address of each call.
    ctx.with_stack(0x10, |ctx, _| release_holder_in(ctx, rec));
}

fn release_holder_in(ctx: &mut Ctx, rec: u32) {
    let holder = ctx.rd32(rec.wrapping_add(0x20));
    if holder == 0 {
        return;
    }
    let buf = ctx.rd32(holder);
    if is_stopped(ctx, buf) == 0 {
        let buf = ctx.rd32(holder);
        stop(ctx, buf);
    }
    if ctx.rd32(rec.wrapping_add(0x24)) == 1 {
        stop_release_pop_b(ctx, holder);
        ctx.wr32(rec.wrapping_add(0x20), 0);
        return;
    }
    stop_release(ctx, holder);
    let (a, b) = (ctx.rd32(rec), ctx.rd32(rec.wrapping_add(4)));
    let pair = find_pair_b(ctx, a, b);
    if pair == 0 {
        pop_pair_a(ctx, holder);
        return;
    }
    let old = ctx.rd32(pair.wrapping_add(0x20));
    take_pair(ctx, holder, pair);
    ctx.wr32(pair.wrapping_add(0x20), holder);
    pop_pair_b(ctx, old);
    ctx.wr32(pair.wrapping_add(0x24), 0);
}

/// What every release path does with channel record `rec` once its buffer has stopped: lets go of
/// its holder when it is in use (+8 is 1), then, unless its index slot already holds -1 or it is
/// not in use, takes it off the channel stack ([`drop_channel`], +8 is 2) or marks it free (index
/// -1, +8 and the holder cleared).
fn release_stopped_channel(ctx: &mut Ctx, rec: u32) {
    if ctx.rd8(rec.wrapping_add(8)) == 1 {
        release_holder(ctx, rec);
    }
    let slot = IndexPlace::from_address(ctx, ctx.rd32(rec.wrapping_add(0x28)));
    if slot.get(ctx) == u32::MAX {
        return;
    }
    match ctx.rd8(rec.wrapping_add(8)) {
        0 => {}
        2 => {
            drop_channel(ctx, rec, 1);
        }
        _ => {
            slot.set(ctx, u32::MAX);
            ctx.wr8(rec.wrapping_add(8), 0);
            ctx.wr32(rec.wrapping_add(0x20), 0);
        }
    }
}

/// The music buffer's handle (a pointer to the pointer) and the slot that holds its channel.
const MUSIC_BUFFER_PP: u32 = 0x0052_1fc0;
const MUSIC_RELEASE_PP: u32 = 0x0052_1fb4;
const MUSIC_INDEX_PP: u32 = 0x0052_1fbc;

fn release_stopped_inner(ctx: &mut Ctx) {
    for base in [PAIRS_B, PAIRS_A] {
        for i in 0..10u32 {
            let at = base.wrapping_add(i * 8);
            let key = ctx.rd32(at);
            if key == 0 {
                continue;
            }
            let rec = ctx.rd32(at.wrapping_add(4));
            if ctx.rd8(rec.wrapping_add(8)) != 1 {
                continue;
            }
            if is_stopped(ctx, key) == 0 {
                continue;
            }
            let rec = ctx.rd32(at.wrapping_add(4));
            release_stopped_channel(ctx, rec);
        }
    }
    if MUSIC_ON.get(ctx) != 0 {
        let pp = ctx.rd32(MUSIC_BUFFER_PP);
        let buf = ctx.rd32(pp);
        if is_stopped(ctx, buf) != 0 && MUSIC_ON.get(ctx) != 0 {
            MUSIC_ON.set(ctx, 0);
            let pp = ctx.rd32(MUSIC_RELEASE_PP);
            let buf = ctx.rd32(pp);
            stop(ctx, buf);
            let pp = ctx.rd32(MUSIC_RELEASE_PP);
            release(ctx, pp);
            let index = IndexPlace::from_address(ctx, ctx.rd32(MUSIC_INDEX_PP));
            index.set(ctx, u32::MAX);
        }
    }
}

/// Guest `0x489f96`: frees what has stopped playing: each pair of [`PAIRS_B`] and then of
/// [`PAIRS_A`] whose channel is in use (+8 is 1) and whose buffer is stopped releases its channel
/// ([`release_stopped_channel`]); then the music, when it plays and its buffer has stopped, is
/// stopped and released and its channel index set to -1.
#[port(0x489f96, abi = "", check = 0x71be_9090, clobbers = "eax, eflags")]
pub fn release_stopped(ctx: &mut Ctx) {
    // Three saved registers and the return address of each call.
    ctx.with_stack(0xc, |ctx, _| release_stopped_inner(ctx));
}

/// Guest `0x48a14a`: sets the volume of the channel whose index is in the dword at `index_at`
/// (nothing for -1, or for a free channel). A channel whose sound has `0x100` at +4 keeps its
/// volume (stored all the same). Volume 0 releases the channel ([`release_stopped_channel`]); any
/// other marks the volume dirty when the channel is in use as 1.
#[port(0x48a14a, abi = "eax=index_at:IndexPlace, edx=volume:u32", check = 0xf7fe_84c6, clobbers = "eax, edx, eflags")]
pub fn set_channel_volume(ctx: &mut Ctx, index_at: IndexPlace, volume: u32) {
    // Two saved registers and the return address of each call.
    ctx.with_stack(0xc, |ctx, _| {
        let index = index_at.get(ctx);
        if index == u32::MAX {
            return;
        }
        let rec = channel(index as i32).addr;
        if ctx.rd8(rec.wrapping_add(8)) == 0 {
            return;
        }
        ctx.wr32(rec.wrapping_add(0x10), volume);
        let index = index_at.get(ctx);
        let rec = channel(index as i32).addr;
        let sound = ctx.rd32(rec.wrapping_add(0x18));
        if ctx.rd16(sound.wrapping_add(4)) == 0x100 {
            return;
        }
        if volume == 0 {
            release_stopped_channel(ctx, rec);
        } else if ctx.rd8(rec.wrapping_add(8)) == 1 {
            VOLUMES_DIRTY.set(ctx, 1);
            ctx.wr32(rec.wrapping_add(0x14), 1);
        }
    });
}

/// Guest `0x48a438`: releases the channel whose index is in the dword at `index_at` (nothing
/// for -1): [`release_stopped_channel`].
#[port(0x48a438, abi = "eax=index_at:IndexPlace", check = 0xe98a_18a2, clobbers = "eax, eflags")]
pub fn release_channel_at(ctx: &mut Ctx, index_at: IndexPlace) {
    // Two saved registers and the return address of each call.
    ctx.with_stack(0x8, |ctx, _| {
        let index = index_at.get(ctx);
        if index == u32::MAX {
            return;
        }
        let rec = channel(index as i32).addr;
        release_stopped_channel(ctx, rec);
    });
}

/// Guest `0x48a4a8`: releases every channel of the first fifty records that is in use. Leaves the
/// caller's EBX, ECX and EDX where the original saved them (the code after it reads that stack
/// residue as uninitialised locals), hence the inputs.
#[port(0x48a4a8, abi = "ebx=ebx:u32, ecx=ecx:u32, edx=edx:u32", check = 0x3217_bf75, clobbers = "eax, eflags")]
pub fn release_all_channels(ctx: &mut Ctx, ebx: u32, ecx: u32, edx: u32) {
    let sp = ctx.sp();
    ctx.wr32(sp.wrapping_sub(4), ebx);
    ctx.wr32(sp.wrapping_sub(8), ecx);
    ctx.wr32(sp.wrapping_sub(12), edx);
    // Three saved registers and the return address of each call.
    ctx.with_stack(0x10, |ctx, _| {
        for i in 0..50u32 {
            let rec = channel(i as i32).addr;
            if ctx.rd8(rec.wrapping_add(8)) != 0 {
                release_stopped_channel(ctx, rec);
            }
        }
    });
}

/// Fix C34: a word of [`EXTRA_INDEXES`] with no channel, set to -1, for a sound that
/// plays beside the one of its building; `None` while all of them play. The channel is released like
/// any other: at its end, or with all channels (the menu, and so a save or a load).
pub fn free_extra_index(ctx: &mut Ctx) -> Option<IndexPlace> {
    let playing = |at: u32| {
        let index = ctx.rd32(at);
        let ch = Channel::at(index);
        index < Channel::COUNT && ch.used(ctx) != 0 && ch.index_ptr(ctx) == at
    };
    let at = (0..EXTRA_INDEXES.len).map(|i| EXTRA_INDEXES.at(i)).find(|&at| !playing(at))?;
    ctx.wr32(at, u32::MAX);
    Some(IndexPlace::At(at))
}

/// [`set_entry`], called through `Ctx::call` for its stack argument.
const SET_ENTRY: u32 = 0x48a0f4;

/// Guest `0x48a218`: starts the sound `key` of `table` on the channel whose index lives at
/// `index_at`, with `volume` (`ecx` is passed on to [`set_entry`], which stores it). Returns 1,
/// or 0 when no channel could be had or the sound has no entry.
///
/// * No channel yet (index -1): takes one off the channel stack, sets it up and keeps it (+0x28 the
///   index pointer, +8 = 2).
/// * A channel and volume 0 (for a sound whose word +4 is not 0x100): releases it.
/// * The channel already plays the same key and table: only its volume changes
///   ([`set_channel_volume`]).
/// * Another sound: a channel in use as 1 is released and a new one stacked (0 when none is left);
///   the new sound is then set up on the channel.
#[port(
    0x48a218,
    abi = "eax=key:u32, edx=table:u32, ebx=index_at:IndexPlace, ecx=ecx:u32, stack0=volume:u32 -> eax",
    check = 0x04d6_03d0,
    clobbers = "edx, ebx, eflags"
)]
pub fn start_channel(ctx: &mut Ctx, key: u32, table: u32, index_at: IndexPlace, ecx: u32, volume: u32) -> u32 {
    // Three saved registers, two dwords of locals and the return address of each call.
    ctx.with_stack(0x14, |ctx, _| {
        let entry = |ctx: &mut Ctx, rec: u32| {
            let regs = Regs { eax: rec, edx: key, ebx: table, ecx, ..Regs::default() };
            ctx.call(SET_ENTRY, regs, &[volume]).eax
        };
        let index = index_at.get(ctx);
        if index == u32::MAX {
            let top = push_channel(ctx);
            if top == u32::MAX {
                return 0;
            }
            let rec = channel(top as i32).addr;
            if entry(ctx, rec) == 0 {
                pop_channel(ctx);
                return 0;
            }
            index_at.set(ctx, top);
            ctx.wr32(rec.wrapping_add(0x28), index_at.address(ctx));
            ctx.wr8(rec.wrapping_add(8), 2);
            ctx.wr32(rec.wrapping_add(0x14), 0);
            CHANNEL_STARTED.set(ctx, 1);
            return 1;
        }
        if volume == 0 {
            let rec = channel(index as i32).addr;
            let sound = ctx.rd32(rec.wrapping_add(0x18));
            if ctx.rd16(sound.wrapping_add(4)) != 0x100 {
                release_stopped_channel(ctx, rec);
                return 1;
            }
        }
        let rec = channel(index_at.get(ctx) as i32).addr;
        if key == ctx.rd32(rec) && table == ctx.rd32(rec.wrapping_add(4)) {
            set_channel_volume(ctx, index_at, volume);
            return 1;
        }
        let rec = channel(index_at.get(ctx) as i32).addr;
        if ctx.rd8(rec.wrapping_add(8)) == 1 {
            release_stopped_channel(ctx, rec);
            let top = push_channel(ctx);
            index_at.set(ctx, top);
            if top == u32::MAX {
                return 0;
            }
            CHANNEL_STARTED.set(ctx, 1);
        }
        let rec = channel(index_at.get(ctx) as i32).addr;
        entry(ctx, rec);
        let rec = channel(index_at.get(ctx) as i32).addr;
        ctx.wr32(rec.wrapping_add(0x28), index_at.address(ctx));
        let rec = channel(index_at.get(ctx) as i32).addr;
        ctx.wr8(rec.wrapping_add(8), 2);
        1
    })
}

/// Guest `0x48aac0`: a jump to [`release_channel_at`] (entered without a return address of
/// its own).
#[port(0x48aac0, abi = "eax=index_at:IndexPlace", check = 0xa6f0_1484, clobbers = "eax, eflags")]
pub fn release_channel_at_jump(ctx: &mut Ctx, index_at: IndexPlace) {
    __port_entry_release_channel_at(ctx, index_at);
}

/// Guest `0x48aaca`: a jump to [`start_waiting_channels`].
#[port(0x48aaca, abi = "", check = 0x9510_057a, clobbers = "eax, eflags")]
pub fn start_waiting_channels_jump(ctx: &mut Ctx) {
    __port_entry_start_waiting_channels(ctx);
}

/// Guest `0x48aac5`: a jump to [`release_all_channels`] (the saved registers it leaves on the
/// stack come from its caller, hence the inputs).
#[port(0x48aac5, abi = "ebx=ebx:u32, ecx=ecx:u32, edx=edx:u32", check = 0xdf1e_9a03, clobbers = "eax, eflags")]
pub fn release_all_channels_jump(ctx: &mut Ctx, ebx: u32, ecx: u32, edx: u32) {
    __port_entry_release_all_channels(ctx, ebx, ecx, edx);
}

/// Guest `0x48aacf`: a jump to [`set_channel_volume`].
#[port(0x48aacf, abi = "eax=index_at:IndexPlace, edx=volume:u32", check = 0x3a17_5894, clobbers = "eax, edx, eflags")]
pub fn set_channel_volume_jump(ctx: &mut Ctx, index_at: IndexPlace, volume: u32) {
    __port_entry_set_channel_volume(ctx, index_at, volume);
}

/// Guest `0x48aad4`: loads the sound `rec` (+0 offset, +4 bytes, +8 channels, +9 bits, +0xa rate,
/// +0xc kind, +0xe block size) from the sound file `file` (+8 the file, +0x10 the mode: 0 a file,
/// 1 held in memory at +0x14) into a new DirectSound buffer. Kind 0 is raw data; kind 4 is IMA
/// ADPCM, decoded into a buffer four times the bytes. Returns the buffer, or 0 (no buffer, or an
/// unknown kind).
#[port(0x48aad4, abi = "eax=rec:u32, edx=file:u32 -> eax", check = 0x48ab_bde9, clobbers = "edx, eflags")]
pub fn load_entry(ctx: &mut Ctx, rec: u32, file: u32) -> u32 {
    // Five saved registers and the return address of each call.
    ctx.with_stack(0x14, |ctx, _| {
        let at = |off: u32| rec.wrapping_add(off);
        let handle = ctx.rd32(file.wrapping_add(8));
        let in_memory = ctx.rd32(file.wrapping_add(0x10)) == 1;
        if ctx.rd32(file.wrapping_add(0x10)) == 0 {
            llseek(ctx, handle, 0, 0);
        }
        let bytes = ctx.rd32(at(4));
        let channels = ctx.rd8(at(8)) as u32;
        let bits = ctx.rd8(at(9)) as u32;
        let rate = ctx.rd16(at(0xa)) as u32;
        match ctx.rd8(at(0xc)) {
            0 => {
                let buf = create_buffer(ctx, channels, rate, bits, bytes);
                if buf == 0 {
                    return 0;
                }
                if in_memory {
                    let src = ctx.rd32(file.wrapping_add(0x14)).wrapping_add(ctx.rd32(rec));
                    fill_buffer(ctx, buf, src, ctx.rd32(at(4)));
                } else {
                    seek_start(ctx, handle, ctx.rd32(rec));
                    read_into_buffer(ctx, buf, handle, ctx.rd32(at(4)));
                }
                buf
            }
            4 => {
                let buf = create_buffer(ctx, channels, rate, bits, bytes << 2);
                if buf == 0 {
                    return 0;
                }
                let src = if in_memory {
                    ctx.rd32(file.wrapping_add(0x14)).wrapping_add(ctx.rd32(rec))
                } else {
                    seek_start(ctx, handle, ctx.rd32(rec));
                    read_scratch(ctx, handle, ctx.rd32(at(4)))
                };
                let (n, block) = (ctx.rd32(at(4)), ctx.rd16(at(0xe)) as u32);
                let channels = ctx.rd8(at(8)) as u32;
                // The channel count is pushed.
                decode_into_buffer(ctx, buf, src, n, block, channels);
                buf
            }
            _ => 0,
        }
    })
}

/// Guest `0x48bdf7`: creates the DirectSound object unless there is one (returning 0 then, and on a
/// failure), sets its cooperative level to 2 (priority) for window `hwnd` and the primary buffer
/// to 22050 Hz, 16 bits, 2 channels ([`set_primary_format`]). Returns 1.
#[port(0x48bdf7, abi = "eax=hwnd:u32 -> eax", check = 0x62f6_f8fd, clobbers = "eflags")]
pub fn init_direct_sound(ctx: &mut Ctx, hwnd: u32) -> u32 {
    // Four saved registers and the return address of each call.
    ctx.with_stack(0xc, |ctx, _| {
        if DIRECT_SOUND.get(ctx) != 0 {
            return 0;
        }
        DIRECT_SOUND_STATE.set(ctx, 0);
        ctx.push_residue(&[0, DIRECT_SOUND.addr, 0]);
        let mut host = ctx.host();
        let heap = &mut *host.heap;
        let (_, made) = host.dsound.create(heap);
        drop(host);
        ctx.host_wr_bytes(DIRECT_SOUND.addr, &made.to_le_bytes());
        let ds = DIRECT_SOUND.get(ctx);
        if ds == 0 {
            return 0;
        }
        ctx.push_residue(&[ds, hwnd, 2]);
        ctx.host().dsound.set_cooperative_level(ds, hwnd, 2);
        ctx.with_stack(4, |ctx, _| set_primary_format(ctx, 2, 0x5622, 4, 0x10));
        1
    })
}

/// Guest `0x48aa04`: when the sound system is up (the byte at `0x521fc4`), frees the music handle,
/// closes the three banks, frees the scratch block and releases DirectSound, then clears the byte.
#[port(0x48aa04, abi = "", check = 0x0eda_e4f3, clobbers = "eax, eflags")]
pub fn shut_down(ctx: &mut Ctx) {
    // One saved register and the return address of each call.
    ctx.with_stack(0x4, |ctx, _| {
        if SOUND_READY.get(ctx) == 0 {
            return;
        }
        free_music_handle(ctx);
        close_bank(ctx, BANK_C);
        close_bank(ctx, BANK_B);
        close_bank(ctx, BANK_A);
        crate::crt::io::free_slot_52222c(ctx);
        release_direct_sound(ctx);
        SOUND_READY.set(ctx, 0);
    });
}

/// Guest `0x48ac78`: stacks a (key, entry) pair on [`PAIRS_A`] for the sound record `rec`: the
/// entry is loaded from the file at `rec + 4` with the record at `rec + 0x1c`. Returns the address
/// of the pair, or 0 when the stack is full (top 9 or more) or the sound cannot be loaded (the
/// top still moved up).
#[port(0x48ac78, abi = "eax=rec:u32 -> eax", check = 0x62f6_f8fd, clobbers = "eflags")]
pub fn push_pair_a(ctx: &mut Ctx, rec: u32) -> u32 {
    let top = PAIRS_A_TOP.get(ctx);
    let index = if top < 9 {
        PAIRS_A_TOP.set(ctx, top + 1);
        top + 1
    } else {
        -1
    };
    if index == -1 {
        return 0;
    }
    let file = ctx.rd32(rec.wrapping_add(4));
    let info = ctx.rd32(rec.wrapping_add(0x1c));
    ctx.host().dsound.loading(file, rec);
    // Four saved registers and the return address of the call.
    let entry = ctx.with_stack(0x10, |ctx, _| load_entry(ctx, info, file));
    let at = PAIRS_A.wrapping_add((index as u32) << 3);
    ctx.wr32(at, entry);
    if entry == 0 {
        return 0;
    }
    ctx.wr32(at.wrapping_add(4), rec);
    at
}

/// Guest `0x48aa79`: starts the sound `key` through [`start_channel`] on the channel index at
/// `index_at`, in the bank that `id` names (0x41, 0x42 or 0x50; any other id does nothing).
/// Leaves ECX masked to a byte when it started one.
#[port(
    0x48aa79,
    abi = "eax=id:u32, edx=key:u32, ebx=index_at:IndexPlace, ecx=ecx:u32, stack0=volume:u32 -> ecx",
    check = 0x02ab_3800,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn start_in_bank(ctx: &mut Ctx, id: u32, key: u32, index_at: IndexPlace, ecx: u32, volume: u32) -> u32 {
    let bank = match id {
        0x41 => BANK_A,
        0x42 => BANK_B,
        0x50 => BANK_C,
        _ => return ecx,
    };
    // The saved ESI, the pushed volume and the return address of the call.
    ctx.with_stack(4, |ctx, _| start_channel(ctx, key, bank, index_at, ecx & 0xff, volume));
    ecx & 0xff
}

/// Guest `0x48a7f9`: starts the sounds that wait on the channel stack, from the top channel down
/// to the first fixed one (index 0x13 and below stay). Releases the stopped channels
/// ([`release_stopped`]) and sends the changed volumes ([`update_volumes`]) first. A channel whose
/// sound has the word 0x100 at +4 is the music: when none plays it is copied to [`MUSIC_CHANNEL`],
/// its entry loaded into the holder, played, and the channel freed. Another channel with no
/// matching pair on the first stack ([`find_pair_a`]) takes a pair of it (+0x24 = 0) when that
/// stack has room; one with a pair takes one of the second stack (+0x24 = 1), or ends the pass
/// when both stacks are full. A channel that got its pair is played ([`play_channel`]) and moved to
/// a fixed channel, setting [`CHANNEL_STARTED`]. A channel without a pair to take, or that fails
/// to play, only makes the pass report failure (the register the original returns it in is not
/// read by its caller).
#[port(0x48a7f9, abi = "", check = 0x30bb_2417, clobbers = "eax, eflags")]
pub fn start_waiting_channels(ctx: &mut Ctx) {
    release_stopped(ctx);
    update_volumes(ctx);
    // Six saved registers and a local word.
    ctx.with_stack(0x1c, |ctx, frame| {
        let mut i = channel_top(ctx) as i32;
        while i > 0x13 {
            let rec = channel(i).addr;
            let sound = ctx.rd32(rec.wrapping_add(0x18));
            let found = find_pair_a(ctx, ctx.rd32(rec), ctx.rd32(rec.wrapping_add(4)));
            let music = ctx.rd16(sound.wrapping_add(4)) == 0x100;
            ctx.wr8(frame, music as u8);
            let mut play = false;
            if music {
                if MUSIC_ON.get(ctx) == 0 {
                    let m = MUSIC_CHANNEL.addr;
                    ctx.wr32(m.wrapping_add(0xc), 0);
                    ctx.wr32(m.wrapping_add(0x18), sound);
                    let v = ctx.rd32(rec.wrapping_add(4));
                    ctx.wr32(m.wrapping_add(4), v);
                    ctx.wr32(m.wrapping_add(0x10), 0x100);
                    let v = ctx.rd32(rec.wrapping_add(0x28));
                    ctx.wr32(m.wrapping_add(0x28), v);
                    let v = ctx.rd32(rec);
                    ctx.wr32(m, v);
                    let v = ctx.rd32(rec.wrapping_add(0x1c));
                    ctx.wr32(m.wrapping_add(0x1c), v);
                    ctx.wr32(m.wrapping_add(0x14), 1);
                    let file = ctx.rd32(m.wrapping_add(4));
                    ctx.host().dsound.loading(file, 0);
                    let entry = load_entry(ctx, v, file);
                    let holder = ctx.rd32(m.wrapping_add(0x20));
                    ctx.wr32(holder, entry);
                    play_channel(ctx, m);
                    free_channel(ctx, i);
                    MUSIC_ON.set(ctx, 1);
                }
            } else if found == 0 {
                if pairs_a_full(ctx) == 0 {
                    let pair = push_pair_a(ctx, rec);
                    ctx.wr32(rec.wrapping_add(0x20), pair);
                    if pair != 0 {
                        ctx.wr32(rec.wrapping_add(0x24), 0);
                        play = true;
                    }
                }
            } else if pairs_b_full(ctx) == 0 {
                let src = ctx.rd32(found);
                let pair = push_pair_b(ctx, src, rec);
                ctx.wr32(rec.wrapping_add(0x20), pair);
                if pair != 0 {
                    ctx.wr32(rec.wrapping_add(0x24), 1);
                    play = true;
                }
            } else if pairs_a_full(ctx) != 0 {
                return;
            }
            if play {
                play_channel(ctx, rec);
                move_to_free(ctx, i);
                CHANNEL_STARTED.set(ctx, 1);
            }
            i -= 1;
        }
    });
}

/// The `sprintf` of the C runtime, called through the guest for its variable arguments.
const SPRINTF: u32 = 0x48cfbb;

/// Guest `0x48a89f`: starts the sound system once: the DirectSound object, the scratch block, the
/// game directory's path (with a backslash added when it has none) at [`SOUND_DIR`], three sound
/// banks opened from it ([`BANK_A`], [`BANK_B`], [`BANK_C`]), the music holder, and every channel
/// record cleared (not in use, no holder, no index, no pending volume). Returns 0xc01 when it did
/// it; 0 on a failure; the caller's EAX with its low byte cleared when it had been done before.
/// EBX and EDI are left to the callees' residue, which no caller reads.
#[port(0x48a89f, abi = "eax=eax:u32 -> eax", check = 0x995e_ba8a, clobbers = "ebx, edi, eflags")]
pub fn init_sound(ctx: &mut Ctx, eax: u32) -> u32 {
    // Three saved registers, the 0x100-byte name buffer (above the lowest word) and the return
    // address of each call.
    ctx.with_stack(0x10c, |ctx, base| {
        let name = base.wrapping_add(4);
        if SOUND_READY.get(ctx) != 0 {
            return eax & !0xff;
        }
        let hwnd = MAIN_WINDOW.get(ctx);
        if init_direct_sound(ctx, hwnd) == 0 || alloc_scratch(ctx) == 0 {
            return 0;
        }
        let cwd = crate::crt::io::getcwd(ctx, 0, 0x3e8);
        let mut end = cwd;
        while ctx.rd8(end) != 0 {
            end = end.wrapping_add(1);
        }
        let (fmt, tail) =
            if ctx.rd8(end.wrapping_sub(1)) == 0x5c { (0x495382, 0x49537c) } else { (0x49538d, 0x495387) };
        ctx.call(SPRINTF, Regs::default(), &[SOUND_DIR, fmt, cwd, tail]);
        crate::crt::heap::free(ctx, cwd);
        ctx.wr32(BANK_A, 0);
        ctx.wr32(BANK_B, 0);
        ctx.wr32(BANK_C, 0);
        for (suffix, bank) in [(0x495399, BANK_A), (0x49539b, BANK_B), (0x49539d, BANK_C)] {
            ctx.call(SPRINTF, Regs::default(), &[name, 0x495393, SOUND_DIR, suffix]);
            if open_bank(ctx, name, bank) == 0 {
                return 0;
            }
        }
        if init_music(ctx) == 0 {
            return 0;
        }
        for i in 0..70 {
            let rec = channel(i).addr;
            ctx.wr8(rec.wrapping_add(8), 0);
            ctx.wr32(rec.wrapping_add(0x20), 0);
            ctx.wr32(rec.wrapping_add(0x28), 0);
            ctx.wr32(rec.wrapping_add(0x14), 0);
        }
        SOUND_READY.set(ctx, 1);
        0xc01
    })
}
