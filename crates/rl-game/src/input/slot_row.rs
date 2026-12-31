//! The slot row at the bottom of the screen: what the selected building or unit can make.

use super::*;
use crate::buildings::queue::ADD;
use crate::economy::stock;
use crate::groups::{self, List};
use crate::hud;
use crate::layout::misc::{CAST_SECTION, STEAL_KIND};
use crate::layout::sprites::DEFAULT_TABLE_DIRTY;
use crate::sections;
use crate::units::ops;

/// Zone 0xb. Slots 0 to 3 are the entries, 8 and 9 the scroll caps, 0xff no slot.
pub(super) fn handle(ctx: &mut Ctx, input: &mut Input) {
    let clan = input.clan;
    let (x, y) = (SCROLL_X.get(ctx), SCROLL_Y.get(ctx));
    let slot = small::button_at(ctx, x, y) as u16;
    let building = buildings::selected(ctx, clan);
    let (list, lead) = if building != 0xffff {
        let kind = buildings::kind_value(ctx, building);
        (buildings::table_addr(ctx, kind, clan), building)
    } else if lists::len_reg(ctx, clan) as u16 == 1 {
        let unit = lists::first_slot_reg(ctx, clan) as u16;
        (ops::group_record_of(ctx, unit), unit)
    } else {
        return;
    };
    if list.address(ctx) == 0 {
        return;
    }
    match slot {
        0..=3 => entry(ctx, input, list, slot, lead),
        8 | 9 => {
            DEFAULT_TABLE_DIRTY.set(ctx, 1);
            if clicked(ctx) {
                small::scroll_offset(ctx, list, if slot == 8 { 0xffff } else { 1 });
            }
        }
        _ => {}
    }
    if slot != 0xff && pressed(ctx) {
        SLOT_HIGHLIGHT.set(ctx, slot);
        DEFAULT_TABLE_DIRTY.set(ctx, 1);
    }
}

/// Entry `slot` of the row of `list`, whose first one is the list's word +4; `lead` is the unit
/// of a unit's row.
fn entry(ctx: &mut Ctx, input: &mut Input, list: List, slot: u16, lead: u16) {
    let clan = input.clan;
    let index = list.word_4(ctx).wrapping_add(slot);
    let kind = groups::kind_at(ctx, list, index) as u8;
    if !matches!(kind, 2 | 3 | 4 | 6 | 7) {
        return;
    }
    let index = list.word_4(ctx).wrapping_add(slot);
    let value = groups::value_at(ctx, list, index) as u8;
    input.value = 0xffff;
    input.gradual = false;
    match kind {
        // Something for a thief to steal.
        2 => {
            input.preview = util::dword_table_get(ctx, value as u16 + 0x28);
            set_counters(ctx, [0; 4]);
            if clicked(ctx) {
                STEAL_KIND.set(ctx, value);
                CURSOR_MODE.set(ctx, 0xb);
            }
        }
        // A building.
        3 => {
            input.preview = buildings::type_field_13_addr(ctx, value);
            let [a, b, c] = cost_locals(input);
            buildings::type_fields(ctx, value, a, b, c);
            show_costs(ctx, input, 0);
            if clicked(ctx) && can_pay(ctx, input) {
                if value == 0x14 {
                    order(ctx, clan, 0xf, 0, 0, 0, 0);
                } else {
                    CURSOR_MODE.set(ctx, 3);
                    PLACING_KIND.set(ctx, value);
                }
            }
        }
        4 => {
            input.preview = sections::name_addr(ctx, value);
            set_counters(ctx, [0; 4]);
            let building = buildings::selected(ctx, clan);
            if building == 0xffff {
                spell(ctx, input, value, lead);
            } else {
                section(ctx, input, value, building);
            }
        }
        // A unit.
        6 => {
            input.preview = records::stats_field_addr(ctx, value);
            let [a, b, c] = cost_locals(input);
            records::price_out(ctx, clan, value, a, b, c);
            show_costs(ctx, input, 0);
            if hud::queue_row::waiting(ctx, clan, value).is_some() {
                // Fix C56: also what the clan cannot pay yet waits its turn.
                if clicked(ctx) {
                    order(ctx, clan, ADD, lead, value as u16, 0, 0);
                }
            } else if clicked(ctx) && can_pay(ctx, input) {
                order(ctx, clan, 0x11, value as u16, 0, 0, 0);
            }
        }
        _ => {
            input.preview = util::dword_table_get(ctx, 0x61);
            if clicked(ctx) {
                PLACING_KIND.set(ctx, value);
                CURSOR_MODE.set(ctx, 0xa);
            }
        }
    }
}

/// A section in the row of `building`: something to research, or a spell a kind 0x14 casts.
fn section(ctx: &mut Ctx, input: &Input, value: u8, building: u16) {
    if buildings::kind_value(ctx, building) != 0x14 {
        let [a, b, c] = cost_locals(input);
        sections::costs(ctx, value, a, b, c);
        show_costs(ctx, input, 0);
        if clicked(ctx) && can_pay(ctx, input) {
            order(ctx, input.clan, 0x23, value as u16, 0, 0, 0);
        }
    } else if buildings::field_104_is_3(ctx, building) as u8 != 0 && clicked(ctx) {
        CAST_SECTION.set(ctx, value);
        POINTER_EXTRA.set(ctx, 8);
        CURSOR_MODE.set(ctx, 0xd);
        let tile = buildings::area::occupied_centre(ctx, building) as u16;
        map::centre_view(ctx, tile);
    }
}

/// A spell in the row of unit `lead`. The original shows the costs of no section here (it never
/// sets them), so the first three counters are what the stack happens to hold.
fn spell(ctx: &mut Ctx, input: &Input, value: u8, lead: u16) {
    let mana = sections::mana_reg(ctx, value) as u8;
    show_costs(ctx, input, mana as u16);
    if clicked(ctx) {
        let left = ops::byte_da(ctx, lead) as u8;
        if left >= sections::mana_reg(ctx, value) as u8 {
            CAST_SECTION.set(ctx, value);
            CURSOR_MODE.set(ctx, 5);
        }
    }
}

/// The addresses of the three costs: food, stone, metal.
fn cost_locals(input: &Input) -> [u32; 3] {
    [COST_A, COST_B, COST_C].map(|o| input.frame + o)
}

fn costs(ctx: &Ctx, input: &Input) -> [u16; 3] {
    cost_locals(input).map(|a| ctx.rd16(a))
}

fn show_costs(ctx: &mut Ctx, input: &Input, mana: u16) {
    let [a, b, c] = costs(ctx, input);
    set_counters(ctx, [a, b, c, mana]);
}

fn set_counters(ctx: &mut Ctx, values: [u16; 4]) {
    for (i, v) in (0..).zip(values) {
        PANEL_COUNTERS.set(ctx, i, v);
    }
}

fn can_pay(ctx: &mut Ctx, input: &Input) -> bool {
    let [a, b, c] = costs(ctx, input);
    stock::can_afford(ctx, a, b, c, input.clan)
}
