//! Field accessors of the unit table and the unit stats, and the unit reset and focus helpers.
//! The `_reg` functions return what the original leaves in EAX (the table pointer's upper bytes
//! above the loaded field).

use crate::groups::clear_inline as group_clear;
use crate::layout::map::{VIEW_H, VIEW_W};
use crate::layout::units::*;
use crate::layout::units::{UNITS_PTR, Unit, UnitStats, unit};
use crate::port::{Ctx, Mem, port};
use crate::units::ops::group_record_inline;

/// Unit `id` (the 16-bit id; the original zero-extends AX).
fn rec(ctx: &Ctx, id: u16) -> Unit {
    unit(ctx, id as u32)
}

/// The stats record of unit type `kind` ([`UnitStats`]).
fn stats(kind: u8) -> UnitStats {
    UnitStats::at(kind as u32)
}

/// Guest `0x440df0`: the tile of unit `id` ([`Unit::tile`]) in AX; the upper half of EAX is that
/// of the table pointer.
#[port(0x440df0, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn tile_reg(ctx: &mut Ctx, id: u16) -> u32 {
    (UNITS_PTR.get(ctx) & 0xffff_0000) | rec(ctx, id).tile(ctx) as u32
}

/// Guest `0x440e11`: the action state of unit `id` ([`Unit::state`]) in AL, the rest of EAX being
/// the table pointer. Rust callers use [`state`].
#[port(0x440e11, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn state_reg(ctx: &mut Ctx, id: u16) -> u32 {
    (UNITS_PTR.get(ctx) & !0xff) | rec(ctx, id).state(ctx) as u32
}

/// The action state of unit `id` ([`state_reg`]).
pub fn state(ctx: &mut Ctx, id: u16) -> u8 {
    state_reg(ctx, id) as u8
}

/// Guest `0x440e31`: the byte at +0x94 of unit `id` ([`Unit::byte_94`]) in AL, the rest of EAX
/// being the table pointer (no caller uses it).
#[port(0x440e31, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn byte_94_reg(ctx: &mut Ctx, id: u16) -> u32 {
    (UNITS_PTR.get(ctx) & !0xff) | rec(ctx, id).byte_94(ctx) as u32
}

/// Guest `0x44106c`: stores 1 or 2 to the words at `a` and `b` depending on the type of unit
/// `id`: 2 for types 3, 0xb-0x10 and 0x19, 1 for the other types up to 0x18, nothing above.
#[port(0x44106c, abi = "eax=id:u16, edx=a:u32, ebx=b:u32", check = 0x2920_2b4b, clobbers = "eax, eflags")]
pub fn type_class_out(ctx: &mut Ctx, id: u16, a: u32, b: u32) {
    let v = match rec(ctx, id).kind(ctx) {
        0..=2 | 4..=0xa | 0x11..=0x18 => 1,
        3 | 0xb..=0x10 | 0x19 => 2,
        _ => return,
    };
    ctx.wr16(a, v);
    ctx.wr16(b, v);
}

/// Guest `0x4410b7`: the first word of the stats of unit type `kind`.
#[port(0x4410b7, abi = "eax=kind:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn stat_word_0(ctx: &mut Ctx, kind: u8) -> u16 {
    stats(kind).recruit_time(ctx)
}

/// Guest `0x4410d2`: stores words 1, 3 and 2 of the stats of unit type `kind` (offsets +2, +6,
/// +4) to `a`, `b` and `c`, each read after the previous store.
#[port(
    0x4410d2,
    abi = "eax=kind:u8, edx=a:u32, ebx=b:u32, ecx=c:u32",
    check = 0x2fe4_e24e,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn stat_words_out(ctx: &mut Ctx, kind: u8, a: u32, b: u32, c: u32) {
    let s = stats(kind);
    let v = s.cost_potato(ctx);
    ctx.wr16(a, v);
    let v = s.cost_rock(ctx);
    ctx.wr16(b, v);
    let v = s.cost_piece(ctx);
    ctx.wr16(c, v);
}

/// [`stat_words_out`] as clan `clan` pays: with fix C48 its research makes some types cheaper.
pub fn price_out(ctx: &mut Ctx, clan: u8, kind: u8, a: u32, b: u32, c: u32) {
    stat_words_out(ctx, kind, a, b, c);
    for at in [a, b, c] {
        let full = ctx.rd16(at);
        let price = crate::research::bonus::price(ctx, clan, kind, full);
        if price != full {
            ctx.wr16(at, price);
        }
    }
}

/// Guest `0x441108`: the word at +8 of the stats of the type of unit `id`.
#[port(0x441108, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn stat_word_4(ctx: &mut Ctx, id: u16) -> u16 {
    let kind = rec(ctx, id).kind(ctx);
    stats(kind).max_health(ctx)
}

/// Guest `0x44113e`: the second tile copy of unit `id` ([`Unit::next_tile`]) in AX; the upper half
/// of EAX is that of the table pointer.
#[port(0x44113e, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn tile_7c_reg(ctx: &mut Ctx, id: u16) -> u32 {
    (UNITS_PTR.get(ctx) & 0xffff_0000) | rec(ctx, id).next_tile(ctx) as u32
}

/// Guest `0x44115f`: sets the action state of unit `id` to `state`, unless it is 0 or 4. If that
/// unit is the selected one, the selection is cleared ([`SELECTED_UNIT`] to 0xffff, its flags
/// and value to 0).
#[port(0x44115f, abi = "eax=id:u16, edx=state:u8", check = 0x5199_4675, clobbers = "eax, edx, eflags")]
pub fn set_state(ctx: &mut Ctx, id: u16, state: u8) {
    let u = rec(ctx, id);
    let old = u.state(ctx);
    if old == 0 || old == 4 {
        return;
    }
    u.set_state(ctx, state);
    if id == SELECTED_UNIT.get(ctx) {
        SELECTION_FLAG_A.set(ctx, 0);
        SELECTION_FLAG_B.set(ctx, 0);
        SELECTION_VALUE.set(ctx, 0);
        SELECTED_UNIT.set(ctx, 0xffff);
    }
}

/// Guest `0x441775`: the address of the third word of the stats of unit type `kind` (+0xc).
#[port(0x441775, abi = "eax=kind:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn stats_field_addr(_ctx: &mut Ctx, kind: u8) -> u32 {
    stats(kind).name()
}

/// Guest `0x441fff`: whether the state of unit `id` is not 0 (EAX is 0 or 1).
#[port(0x441fff, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn in_use(ctx: &mut Ctx, id: u16) -> u8 {
    (rec(ctx, id).state(ctx) != 0) as u8
}

/// Guest `0x442045`: the owner of unit `id` ([`Unit::owner`]) in AL, the rest of EAX being the
/// table pointer. Rust callers use [`owner`].
#[port(0x442045, abi = "eax=id:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn owner_reg(ctx: &mut Ctx, id: u16) -> u32 {
    (UNITS_PTR.get(ctx) & !0xff) | rec(ctx, id).owner(ctx) as u32
}

/// The owner of unit `id` ([`owner_reg`]).
pub fn owner(ctx: &mut Ctx, id: u16) -> u8 {
    owner_reg(ctx, id) as u8
}

/// Guest `0x4420a6`: whether the word at +0x9a of unit `id` differs from the stats word at +8 of
/// its type. AL is that, AH the high byte of the unit's word, the rest of EAX 0.
#[port(0x4420a6, abi = "eax=id:u16 -> eax", check = 0x289e_ca9b, clobbers = "eflags")]
pub fn word_9a_differs(ctx: &mut Ctx, id: u16) -> u32 {
    let u = rec(ctx, id);
    let want = stats(u.kind(ctx)).max_health(ctx);
    let have = u.health(ctx);
    (have as u32 & 0xff00) | (want != have) as u32
}

/// Guest `0x44228e`: entry `[a][b]` of the 26 by 26 byte table at [`KIND_PAIR_FLAGS`]
/// (neither index is range-checked).
#[port(0x44228e, abi = "eax=a:u8, edx=b:u8 -> eax", check = 0x1758_9085, clobbers = "edx, eflags")]
pub fn kind_pair_flag(ctx: &mut Ctx, a: u8, b: u8) -> u8 {
    let index = (a as u32 * 13).wrapping_mul(2).wrapping_add(b as u32);
    ctx.rd8(KIND_PAIR_FLAGS.wrapping_add(index))
}

/// Guest `0x441659`: empties the member lists of every group record (4 clans x 26 types, via
/// [`GROUP_TABLE`]), then, for each of the 800 unit slots in use (state not 0), clears the word
/// at +0x9a, the state and the byte at +0xaf and empties the list embedded at +0xa. The list
/// code ([`crate::groups::clear`]) is inline, as in the original.
#[port(0x441659, check = 0x476a_a541, clobbers = "eax, eflags")]
pub fn reset_groups_and_units(ctx: &mut Ctx) {
    for clan in 0..4u32 {
        for kind in 0..26u32 {
            let list = group_record_inline(ctx, clan as u8, kind as u8);
            group_clear(ctx, list);
        }
    }
    for slot in 0..0x320u32 {
        let u = unit(ctx, slot);
        if u.state(ctx) == 0 {
            continue;
        }
        u.set_health(ctx, 0);
        u.set_state(ctx, 0);
        u.set_rank_value(ctx, 0);
        group_clear(ctx, u.load());
    }
}

/// Guest `0x442139`: finds the first unit in use (state not 0 or 4) of owner `owner` whose byte
/// at +0xbc is `filter`, and stores its tile column and row to the words at `x` and `y`. With no
/// such unit the words are changed to the centre of a view-sized rectangle starting at them.
#[port(
    0x442139,
    abi = "eax=owner:u8, edx=x:u32, ebx=y:u32, ecx=filter:u8",
    check = 0xcc52_62d6,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn focus_point(ctx: &mut Ctx, owner: u8, x: u32, y: u32, filter: u8) {
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (0xffffu16, 0xffffu16, 0u16, 0u16);
    let mut slot = 0u32;
    while slot < 0x320 {
        let u = unit(ctx, slot);
        let state = u.state(ctx);
        if state != 0 && state != 4 && u.filter_byte(ctx) == filter && u.owner(ctx) == owner {
            let tile = u.tile(ctx);
            let (col, row) = (tile % 0x100, tile / 0x100);
            if min_x > col {
                min_x = col;
            }
            if row < min_y {
                min_y = row;
            }
            if max_x < col {
                max_x = col;
            }
            if row > max_y {
                max_y = row;
            }
            break;
        }
        slot += 1;
    }
    if slot == 0x320 {
        min_y = ctx.rd16(y);
        min_x = ctx.rd16(x);
        max_x = (VIEW_W.get(ctx)).wrapping_add(min_x).wrapping_sub(1);
        max_y = min_y.wrapping_add(VIEW_H.get(ctx)).wrapping_sub(1);
    }
    let half = |lo: u16, hi: u16| {
        let d = hi as i32 - lo as i32;
        ((d - (d >> 31)) >> 1).wrapping_add(lo as i32) as u16
    };
    ctx.wr16(x, half(min_x, max_x));
    ctx.wr16(y, half(min_y, max_y));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH};
    use crate::port::testing::FlatBackend;

    fn setup() -> FlatBackend {
        FlatBackend::default()
    }

    #[test]
    fn register_forms_put_the_table_pointer_above_the_field() {
        let mut b = setup();
        let mut ctx = b.ctx();
        let u = unit(&ctx, 3);
        u.set_tile(&mut ctx, 0x0a05);
        u.set_next_tile(&mut ctx, 0x0b06);
        u.set_byte_94(&mut ctx, 9);
        u.set_state(&mut ctx, 7);
        u.set_owner(&mut ctx, 2);
        let table = UNITS_PTR.get(&ctx);
        assert_ne!(table & 0xffff, 0);
        assert_eq!(tile_reg(&mut ctx, 3), table & 0xffff_0000 | 0x0a05);
        assert_eq!(tile_7c_reg(&mut ctx, 3), table & 0xffff_0000 | 0x0b06);
        assert_eq!(byte_94_reg(&mut ctx, 3), table & !0xff | 9);
        assert_eq!((state(&mut ctx, 3), owner(&mut ctx, 3), in_use(&mut ctx, 3)), (7, 2, 1));
        assert_eq!(state_reg(&mut ctx, 3), table & !0xff | 7);
    }

    #[test]
    fn word_9a_compares_with_the_type_stats() {
        let mut b = setup();
        let mut ctx = b.ctx();
        let u = unit(&ctx, 1);
        u.set_kind(&mut ctx, 2);
        UnitStats::at(2).set_max_health(&mut ctx, 0x1234);
        u.set_health(&mut ctx, 0x1234);
        assert_eq!(word_9a_differs(&mut ctx, 1), 0x1200);
        u.set_health(&mut ctx, 0x1235);
        assert_eq!(word_9a_differs(&mut ctx, 1), 0x1201);
        assert_eq!(stats_field_addr(&mut ctx, 2), UnitStats::at(2).name());
    }

    #[test]
    fn set_state_clears_the_selection_of_that_unit() {
        let mut b = setup();
        let mut ctx = b.ctx();
        let u = unit(&ctx, 5);
        u.set_state(&mut ctx, 7);
        SELECTED_UNIT.set(&mut ctx, 5);
        SELECTION_VALUE.set(&mut ctx, 99);
        set_state(&mut ctx, 5, 9);
        assert_eq!((u.state(&ctx), SELECTED_UNIT.get(&ctx), SELECTION_VALUE.get(&ctx)), (9, 0xffff, 0));
        u.set_state(&mut ctx, 4);
        set_state(&mut ctx, 5, 9);
        assert_eq!(u.state(&ctx), 4);
    }

    #[test]
    fn focus_point_takes_the_first_match_or_the_view_centre() {
        let mut b = setup();
        let mut ctx = b.ctx();
        VIEW_W.set(&mut ctx, 10);
        VIEW_H.set(&mut ctx, 6);
        ctx.wr16(0x0100_8000, 20);
        ctx.wr16(0x0100_8004, 30);
        focus_point(&mut ctx, 1, 0x0100_8000, 0x0100_8004, 3);
        assert_eq!((ctx.rd16(0x0100_8000), ctx.rd16(0x0100_8004)), (20 + 4, 30 + 2));
        let u = unit(&ctx, 7);
        u.set_state(&mut ctx, 7);
        u.set_owner(&mut ctx, 1);
        u.set_filter_byte(&mut ctx, 3);
        u.set_tile(&mut ctx, 0x2c41);
        focus_point(&mut ctx, 1, 0x0100_8000, 0x0100_8004, 3);
        assert_eq!((ctx.rd16(0x0100_8000), ctx.rd16(0x0100_8004)), (0x41, 0x2c));
    }

    #[test]
    fn stats_and_type_class_outputs() {
        let mut b = setup();
        let mut ctx = b.ctx();
        let s = UnitStats::at(3);
        s.set_recruit_time(&mut ctx, 10);
        s.set_cost_potato(&mut ctx, 11);
        s.set_cost_piece(&mut ctx, 12);
        s.set_cost_rock(&mut ctx, 13);
        s.set_max_health(&mut ctx, 14);
        assert_eq!(stat_word_0(&mut ctx, 3), 10);
        stat_words_out(&mut ctx, 3, 0x0100_8000, 0x0100_8010, 0x0100_8020);
        assert_eq!((ctx.rd16(0x0100_8000), ctx.rd16(0x0100_8010), ctx.rd16(0x0100_8020)), (11, 13, 12));
        unit(&ctx, 4).set_kind(&mut ctx, 3);
        assert_eq!(stat_word_4(&mut ctx, 4), 14);
        type_class_out(&mut ctx, 4, 0x0100_8000, 0x0100_8010);
        assert_eq!((ctx.rd16(0x0100_8000), ctx.rd16(0x0100_8010)), (2, 2));
        unit(&ctx, 4).set_kind(&mut ctx, 0x1a);
        ctx.wr16(0x0100_8000, 77);
        type_class_out(&mut ctx, 4, 0x0100_8000, 0x0100_8010);
        assert_eq!(ctx.rd16(0x0100_8000), 77);
        ctx.wr8(KIND_PAIR_FLAGS + 26 * 2 + 3, 1);
        assert_eq!(kind_pair_flag(&mut ctx, 2, 3), 1);
    }

    #[test]
    fn reset_empties_units_and_group_lists() {
        let mut b = setup();
        let mut ctx = b.ctx();
        GROUP_TABLE.set(&mut ctx, 0x0100_9000);
        for clan in 0..4u32 {
            ctx.wr32(0x0100_9000 + clan * 4, 0x0101_0000 + clan * 0x1000);
        }
        ctx.wr16(0x0101_1000 + 0x68 * 2, 5);
        let u = unit(&ctx, 2);
        u.set_state(&mut ctx, 7);
        u.set_health(&mut ctx, 3);
        u.set_load_len(&mut ctx, 4);
        reset_groups_and_units(&mut ctx);
        assert_eq!((ctx.rd16(0x0101_1000 + 0x68 * 2), u.state(&ctx), u.health(&ctx), u.load_len(&ctx)), (0, 0, 0, 0));
    }

    #[test]
    fn centre_view_clamps_to_the_map() {
        use crate::layout::TICK_COUNTER;
        use crate::layout::video::{FOCUS_TICK, FOCUS_TILE};
        let mut b = setup();
        let mut ctx = b.ctx();
        VIEW_W.set(&mut ctx, 10);
        VIEW_H.set(&mut ctx, 8);
        MAP_WIDTH.set(&mut ctx, 64);
        MAP_HEIGHT.set(&mut ctx, 64);
        TICK_COUNTER.set(&mut ctx, 1000);
        FOCUS_TICK.set(&mut ctx, 500);
        let (x, y) = (0x0100_8000, 0x0100_8002);
        FOCUS_TILE.set(&mut ctx, 0x2020);
        crate::video::centre_view(&mut ctx, x, y);
        assert_eq!((ctx.rd16(x), ctx.rd16(y)), (0x20 - 5, 0x20 - 4));
        FOCUS_TILE.set(&mut ctx, 0x3f3f);
        crate::video::centre_view(&mut ctx, x, y);
        assert_eq!((ctx.rd16(x), ctx.rd16(y)), (54, 56));
        FOCUS_TILE.set(&mut ctx, 0x0001);
        crate::video::centre_view(&mut ctx, x, y);
        assert_eq!((ctx.rd16(x), ctx.rd16(y)), (0, 0));
        FOCUS_TICK.set(&mut ctx, 1);
        TICK_COUNTER.set(&mut ctx, 1002);
        FOCUS_TILE.set(&mut ctx, 0x2020);
        crate::video::centre_view(&mut ctx, x, y);
        assert_eq!((ctx.rd16(x), ctx.rd16(y)), (0, 0));
    }
}
