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
pub(crate) const SCALE_OTHER: u32 = 0x49443a;
pub(crate) const SCALE_TYPE_E: u32 = 0x494432;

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
fn add_progress(ctx: &mut Ctx, id: u16, b: Building) {
    let count = (count_group_kind_9(ctx, id) & 0xffff) as f64;
    let extent = buildings::extent(ctx, id) as f64;
    let kind = buildings::kind_value(ctx, id);
    let scale = rd_f64(ctx, if kind == 0xe { SCALE_TYPE_E } else { SCALE_OTHER });
    let gain = to_i32_bits((count / extent * scale).trunc()) & 0xffff;
    let p = b.training_progress(ctx);
    b.set_training_progress(ctx, p.wrapping_add(gain + 100));
}

/// Whether building `b` is busy with a progress counter: false when the counter is 0 or the
/// busy flag (+0x74) is clear; else it gains [`add_progress`] while below its target `target`
/// (100 times the stat word of the job tag at +0x7b) and the answer is true.
fn advance(ctx: &mut Ctx, id: u16, b: Building, word: fn(&mut Ctx, u8) -> u16) -> bool {
    if b.training_progress(ctx) == 0 || b.training_active(ctx) == 0 {
        return false;
    }
    let w = word(ctx, b.tag(ctx)) as u32;
    if w * 100 > b.training_progress(ctx) {
        add_progress(ctx, id, b);
    }
    true
}

/// The job fields reset at the end of a job; a building that is not under construction (state
/// 3) goes to state 5.
fn clear_job(ctx: &mut Ctx, b: Building) {
    b.set_link(ctx, 0xffff);
    b.set_tag(ctx, 0xff);
    b.set_field_7c(ctx, 0);
    b.set_field_7e(ctx, 0);
    b.set_target(ctx, 0xffff);
    if b.kind(ctx) != 0x14 {
        b.set_field_80(ctx, 0);
        b.set_field_82(ctx, 0);
    }
    b.set_training_active(ctx, 0);
    b.set_training_progress(ctx, 0);
    if b.state(ctx) != 3 {
        b.set_state(ctx, 5);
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
        let b = Building::at(id as u32);
        let busy = |ctx: &mut Ctx| b.training_active(ctx) != 0;
        match b.kind(ctx) {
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
                    let w = records::stat_word_0(ctx, b.tag(ctx)) as u32;
                    if w * 100 <= b.training_progress(ctx) {
                        corner_tile(ctx, id, w, id as u32);
                        b.set_level_rising(ctx, 1);
                        b.set_training_active(ctx, 1);
                    }
                }
                if busy(ctx) {
                    let level = b.level(ctx);
                    if level == 7 && b.level_rising(ctx) != 0 {
                        crew::step(ctx, id, level as u16);
                    }
                }
            }
            6 => {
                if busy(ctx) {
                    sections::learning(ctx, b.tag(ctx));
                    if advance(ctx, id, b, sections::learning) {
                        let w = sections::learning(ctx, b.tag(ctx)) as u32;
                        if w * 100 <= b.training_progress(ctx) {
                            let owner = b.owner(ctx);
                            misc::grid_a_set(ctx, owner, b.tag(ctx) as u16);
                            misc::groups_from_grid(ctx, owner);
                            let kind = b.kind(ctx);
                            rebuild_group_list(ctx, owner, kind);
                            clear_job(ctx, b);
                        }
                    }
                }
            }
            8 => {
                if busy(ctx) {
                    if (b.field_7e(ctx) as i16) < 0x80 {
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
                let w = records::stat_word_0(ctx, b.tag(ctx)) as u32;
                if w * 100 > b.training_progress(ctx) {
                    return;
                }
                let r = rng::rand(ctx);
                let col = r % MAP_WIDTH.get(ctx) as u32;
                let owner = b.owner(ctx);
                let slot = units::init::spawn(ctx, col, 1, 0x10, owner) as u16;
                lifecycle::place_on_map(ctx, slot);
                units::ops::enter_building(ctx, slot, id);
                clear_job(ctx, b);
                let owner = b.owner(ctx);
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
    });
}
