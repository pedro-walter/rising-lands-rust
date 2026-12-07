//! The per-tick step of a building, by type (P3-049): the types that make something advance a
//! progress counter (+0x8c) towards a target (100 times the first stat word of what is being
//! made) and finish it, and the types that hand over to their own step.

use crate::buildings::roster::{count_group_kind_9, rebuild_group_list};
use crate::buildings::{self, Building, corner_tile, crew, rise, traffic, training};
use crate::groups;
use crate::layout::buildings::{BUILDING_TABLE_4DD6E8, TYPE_18_COUNTS};
use crate::layout::map::MAP_WIDTH;
use crate::port::{Ctx, Mem, port};
use crate::units::{self, lifecycle, records, state};
use crate::{misc, rng, sections};

/// The two factors the progress gain is scaled by: the second one for type 0xe, the first for
/// the others (doubles in the data segment).
const SCALE_OTHER: u32 = 0x49443a;
const SCALE_TYPE_E: u32 = 0x494432;

fn rd_f64(ctx: &mut Ctx, addr: u32) -> f64 {
    let lo = ctx.rd32(addr) as u64;
    let hi = ctx.rd32(addr + 4) as u64;
    f64::from_bits(lo | hi << 32)
}

/// `fistp` of an already truncated value: the integer, or the "indefinite" value 0x80000000 when
/// it does not fit.
fn to_i32_bits(t: f64) -> u32 {
    if t.is_nan() || t >= 2147483648.0 || t < -2147483648.0 { 0x8000_0000 } else { t as i32 as u32 }
}

/// Adds the progress gain of building `id` (record `b`) to its progress: the number of `kind 1,
/// value 9` entries of its list divided by its extent, scaled, cut to a word, plus 100.
fn add_progress(ctx: &mut Ctx, id: u16, b: u32) {
    let count = (count_group_kind_9(ctx, id) & 0xffff) as f64;
    let extent = buildings::extent(ctx, id) as f64;
    let kind = buildings::kind_value(ctx, id);
    let scale = rd_f64(ctx, if kind == 0xe { SCALE_TYPE_E } else { SCALE_OTHER });
    let gain = to_i32_bits((count / extent * scale).trunc()) & 0xffff;
    let p = ctx.rd32(b + 0x8c);
    ctx.wr32(b + 0x8c, p.wrapping_add(gain + 100));
}

/// Whether building `b` is busy with a progress counter: false when the counter is 0 or the
/// busy flag (+0x74) is clear; else it gains [`add_progress`] while below its target `target`
/// (100 times the stat word of the job tag at +0x7b) and the answer is true.
fn advance(ctx: &mut Ctx, id: u16, b: u32, word: fn(&mut Ctx, u8) -> u16) -> bool {
    if ctx.rd32(b + 0x8c) == 0 || ctx.rd8(b + 0x74) == 0 {
        return false;
    }
    let w = word(ctx, ctx.rd8(b + 0x7b)) as u32;
    if w * 100 > ctx.rd32(b + 0x8c) {
        add_progress(ctx, id, b);
    }
    true
}

/// The job fields reset at the end of a job; a building that is not under construction (state
/// 3) goes to state 5.
fn clear_job(ctx: &mut Ctx, b: u32) {
    ctx.wr16(b + 0x78, 0xffff);
    ctx.wr8(b + 0x7b, 0xff);
    ctx.wr16(b + 0x7c, 0);
    ctx.wr16(b + 0x7e, 0);
    ctx.wr16(b + 0x86, 0xffff);
    if ctx.rd8(b + 8) != 0x14 {
        ctx.wr16(b + 0x80, 0);
        ctx.wr16(b + 0x82, 0);
    }
    ctx.wr8(b + 0x74, 0);
    ctx.wr32(b + 0x8c, 0);
    if ctx.rd8(b + 5) != 3 {
        ctx.wr8(b + 5, 5);
    }
}

/// Guest `0x4259e6`: one tick of building `id`, by its type (+8):
/// * 1, 2, 0xf, 0x10 and 0x14: [`advance`] with the unit stat word of the job; when it is
///   running, finishes it ([`traffic::finish_training`], side 4) once the target is reached
///   (the step is the same for all five). Type 0xd does the same with side 0xe.
/// * 5: the same advance, then (target reached) the building is made busy with its corner tile
///   computed and its flags at +0x74 and +0x75 set; once busy, and with level 7 (+0x76) and the
///   flag at +0x75, the crew step ([`crew::step`]) runs.
/// * 6: while busy, the same advance with the learning value of section +0x7b; at the target the
///   grid cell of the section is set, the groups of the clan and its group list are rebuilt and
///   the job is cleared.
/// * 8 (busy): the rise step ([`rise::rise_step`], with `edi` as given) while the word at +0x7e
///   is below 0x80 (signed), else the task step.
/// * 0xe (busy): the training step. 0x12 (busy): at the target, a unit is made at a random
///   tile column, placed, entered into the building, the job is cleared, and when the clan's
///   type 18 count has not been passed, entry 6 of the clan's list is removed.
/// Other types do nothing.
#[port(0x4259e6, abi = "eax=id:u16, edi=edi:u32", check = 0x46ac_1f3c, clobbers = "eax, eflags")]
pub fn tick_step(ctx: &mut Ctx, id: u16, edi: u32) {
    // Six saved registers and 0x9c bytes of locals.
    ctx.with_stack(0xb4, |ctx, _| {
        ctx.direct(|ctx| {
            let b = Building::at(id as u32).addr;
            let busy = |ctx: &mut Ctx| ctx.rd8(b + 0x74) != 0;
            match ctx.rd8(b + 8) {
                1 | 2 | 0xf | 0x10 | 0x14 => {
                    if advance(ctx, id, b, records::stat_word_0) {
                        traffic::finish_training(ctx, id, 4);
                    }
                }
                0xd => {
                    if advance(ctx, id, b, records::stat_word_0) {
                        traffic::finish_training(ctx, id, 0xe);
                    }
                }
                5 => {
                    if advance(ctx, id, b, records::stat_word_0) {
                        let w = records::stat_word_0(ctx, ctx.rd8(b + 0x7b)) as u32;
                        if w * 100 <= ctx.rd32(b + 0x8c) {
                            corner_tile(ctx, id, w, id as u32);
                            ctx.wr8(b + 0x75, 1);
                            ctx.wr8(b + 0x74, 1);
                        }
                    }
                    if busy(ctx) {
                        let level = ctx.rd8(b + 0x76);
                        if level == 7 && ctx.rd8(b + 0x75) != 0 {
                            crew::step(ctx, id, level as u16);
                        }
                    }
                }
                6 => {
                    if busy(ctx) {
                        sections::learning(ctx, ctx.rd8(b + 0x7b));
                        if advance(ctx, id, b, sections::learning) {
                            let w = sections::learning(ctx, ctx.rd8(b + 0x7b)) as u32;
                            if w * 100 <= ctx.rd32(b + 0x8c) {
                                let owner = ctx.rd8(b + 4);
                                misc::grid_a_set(ctx, owner, ctx.rd8(b + 0x7b) as u16);
                                misc::groups_from_grid(ctx, owner);
                                let kind = ctx.rd8(b + 8);
                                rebuild_group_list(ctx, owner, kind);
                                clear_job(ctx, b);
                            }
                        }
                    }
                }
                8 => {
                    if busy(ctx) {
                        if (ctx.rd16(b + 0x7e) as i16) < 0x80 {
                            rise::rise_step(ctx, id, edi);
                        } else {
                            traffic::task_step(ctx, id);
                        }
                    }
                }
                0xe => {
                    if busy(ctx) {
                        training::train_step(ctx, id);
                    }
                }
                0x12 if busy(ctx) && advance(ctx, id, b, records::stat_word_0) => {
                    let w = records::stat_word_0(ctx, ctx.rd8(b + 0x7b)) as u32;
                    if w * 100 > ctx.rd32(b + 0x8c) {
                        return;
                    }
                    let r = rng::rand(ctx);
                    let col = r % MAP_WIDTH.get(ctx) as u32;
                    let owner = ctx.rd8(b + 4);
                    let slot = units::init::spawn(ctx, col, 1, 0x10, owner) as u16;
                    lifecycle::place_on_map(ctx, slot);
                    units::ops::enter_building(ctx, slot, id);
                    clear_job(ctx, b);
                    let owner = ctx.rd8(b + 4);
                    let count = TYPE_18_COUNTS.get(ctx, owner as u32) as i32;
                    let pair = state::pair_word(ctx, owner, 0x10) as i32 + 1;
                    if count > pair {
                        return;
                    }
                    let list = BUILDING_TABLE_4DD6E8 + owner as u32 * 0x8f0 + 0x750;
                    groups::reset(ctx, list, 1);
                    groups::remove(ctx, list, 6, 0x10);
                }
                _ => {}
            }
        })
    });
}
