//! The barter screen's entry points: starting a barter between two clans, the overlay drawn by a
//! clan's barter state and the clicks on the screen's zones (P3-035).

use super::{exchange, flow, network, screen};
use crate::layout::TICK_COUNTER;
use crate::layout::map::{SCROLL_Y, VIEW_H, VIEW_LIMIT_0};
use crate::layout::players::CONTROLLER_AI;
use crate::layout::trade::*;
use crate::layout::video::{RECT_H, RECT_Y, VIEW_OFFSET_BYTE};
use crate::messages;
use crate::misc::{slots, util};
use crate::players;
use crate::port::{Ctx, Mem, port};
use crate::sprites::{self, runs};
use crate::units;

/// Clears the unit and stock counts of the offer and want of `clan`.
fn clear_lists(ctx: &mut Ctx, clan: u8) {
    for i in 0..UNIT_TYPES {
        ctx.wr16(OFFER_UNITS + super::unit_row(clan) + i * 2, 0);
        ctx.wr16(WANT_UNITS + super::unit_row(clan) + i * 2, 0);
    }
    for i in 0..STOCK_KINDS {
        ctx.wr16(OFFER_STOCK + clan as u32 * STOCK_ROW + i * 2, 0);
        ctx.wr16(WANT_STOCK + clan as u32 * STOCK_ROW + i * 2, 0);
    }
}

/// Guest `0x463317`: starts a barter between clans `a` and `b`: both clans' offers and wants are
/// emptied, their panels set to the unit rows, their open flags cleared and their given flags
/// reset ([`flow::reset_given`]). When `a` is an AI the barter is set up as the AI's: both
/// [`FLAG_4E2E7C`] bytes are 2, both sides 1 and both open, the AI picks its items and message
/// 0x25d is pushed; else message 0x25e. The two clans then point at each other (`a` self-only,
/// `b` not) and the overlay slots are laid out.
#[port(0x463317, frame = 0xc, abi = "eax=a:u8, edx=b:u8", check = 0xe2a7_c263, clobbers = "eax, edx, eflags")]
pub fn start(ctx: &mut Ctx, a: u8, b: u8) {
    clear_lists(ctx, a);
    clear_lists(ctx, b);
    OPEN.set(ctx, a as u32, 0);
    PANEL_STATE.set(ctx, a as u32, 1);
    OPEN.set(ctx, b as u32, 0);
    PANEL_STATE.set(ctx, b as u32, 1);
    flow::reset_given(ctx, a);
    flow::reset_given(ctx, b);
    let message = if players::controller(ctx, a) == CONTROLLER_AI {
        FLAG_4E2E7C.set(ctx, a as u32, 2);
        FLAG_4E2E7C.set(ctx, b as u32, 2);
        SIDE.set(ctx, a as u32, 1);
        OPEN.set(ctx, a as u32, 1);
        SIDE.set(ctx, b as u32, 1);
        OPEN.set(ctx, b as u32, 1);
        exchange::ai_pick_items(ctx, a as u32, b as u32);
        0x25d
    } else {
        0x25e
    };
    // Fix C53: every peer runs this; each of the two hears whose trader it is.
    if network::on(ctx) {
        network::tell_start(ctx, a, b);
    } else {
        messages::push(ctx, 0x21, message);
    }
    SELF_ONLY.set(ctx, a as u32, 1);
    PARTNER.set(ctx, a as u32, b);
    SELF_ONLY.set(ctx, b as u32, 0);
    PARTNER.set(ctx, b as u32, a);
    slots::layout_slots(ctx, 1);
}

/// Guest `0x46677d`: draws what the barter state ([`FLAG_4E2E7C`]) of `clan` calls for: 0 nothing;
/// 1 and 2 the overlay bar at the bottom of the view (a shaded box and a sprite that cycles with
/// the tick counter, shifted by the view offset when the first view limit is 0x320); 3 the screen
/// ([`screen::draw_screen`]); 4 the partner portrait ([`screen::draw_partner_portrait`]).
#[port(0x46677d, frame = 0xc, abi = "eax=clan:u8", check = 0xb929_3ec3, clobbers = "eax, eflags")]
pub fn draw(ctx: &mut Ctx, clan: u8) {
    match FLAG_4E2E7C.get(ctx, clan as u32) {
        1 | 2 => {
            slots::layout_slots(ctx, 1);
            let vh = VIEW_H.get(ctx);
            let top = vh.wrapping_sub(1).wrapping_shl(5).wrapping_sub(0xf);
            let tick = |ctx: &Ctx| (TICK_COUNTER.get(ctx) as u16 & 0x1f).wrapping_add(0x2f1d);
            if VIEW_LIMIT_0.get(ctx) == 0x320 {
                let s = (VIEW_OFFSET_BYTE.get(ctx) as i8 as i16 as u16) << 5;
                let (x, y) = (s.wrapping_add(0x2d), top.wrapping_sub(s));
                runs::shade_a(ctx, x, y, tick(ctx), 0);
                let s = (VIEW_OFFSET_BYTE.get(ctx) as i8 as i16 as u16) << 5;
                let (x, y) = (s.wrapping_add(0x2d), top.wrapping_sub(s));
                sprites::draw_clipped(ctx, x, y, tick(ctx).wrapping_sub(0x20), 0);
            } else {
                runs::shade_a(ctx, 0x2d, top, tick(ctx), 0);
                sprites::draw_clipped(ctx, 0x2d, top, tick(ctx).wrapping_sub(0x20), 0);
            }
        }
        3 => screen::draw_screen(ctx, clan),
        4 => screen::draw_partner_portrait(ctx, clan),
        _ => {}
    }
}

/// The index of the first item shown in a row after pressing its scroll-down arrow: the count of
/// items `clan` shows (a given flag set and a unit type outside 0x10 to 0x18), less 3, when that
/// is above `first`, then `first` plus one; else `first`.
fn scrolled_down(ctx: &mut Ctx, clan: u8, first: u16) -> u16 {
    let mut shown = 0u16;
    for i in 0..UNIT_TYPES as u8 {
        if ctx.rd8(GIVEN_FLAGS + clan as u32 * UNIT_TYPES + i as u32) != 0
            && units::kinds::class_outside_10_18(ctx, i) != 0
        {
            shown += 1;
        }
    }
    if shown as i32 - 3 > first as i32 { first + 1 } else { first }
}

/// Guest `0x4670a8`: the clicks of the barter screen for `clan`. The two clans of the screen are
/// `clan` and its partner (the other way round when `clan` is self-only): the side of the first
/// follows whether the pointer is below the middle of the rectangle; its own row takes the click
/// when the side is 0, else the partner's row, when the clan is open and has a partner. The ten
/// zones are registered and, when the click flag is set, the zone slot (0xc to 0x15) under the
/// pointer acts: 0xc and 0xd switch the panel of the first clan to units and stock (hiding its
/// arrows), 0xe starts an order-record reset and a layout, 0xf to 0x12 scroll the rows, 0x13 and
/// 0x14 switch the partner's panel, and 0x15 opens the clan, then copies the offers to the second
/// clan's lists and raises the barter flags of both when the ratio is 100 or more. The slots 0xc
/// to 0x15 are cleared at the end.
#[port(0x4670a8, frame = 0x30, abi = "eax=clan:u8", check = 0x1f99_ed1f, clobbers = "eax, eflags")]
pub fn click(ctx: &mut Ctx, clan: u8) {
    let (c, partner) = (clan as u32, PARTNER.get(ctx, clan as u32));
    let (first, second) = if SELF_ONLY.get(ctx, c) == 1 { (clan, partner) } else { (partner, clan) };
    let f = first as u32;
    // Fix C53: between two players nothing is picked before both are there, and an offer stands until the lists change.
    let waits = network::waiting(ctx, clan);
    let between = network::between_players(ctx, clan).is_some();
    let half = (RECT_H.get(ctx) / 2) as i32 + RECT_Y.get(ctx) as i32;
    SIDE.set(ctx, f, (SCROLL_Y.get(ctx) as i32 > half) as u8);
    if waits {
    } else if SIDE.get(ctx, f) == 0 {
        match PANEL_STATE.get(ctx, f) {
            1 => flow::click_own(ctx, first, 0x31),
            2 => screen::click_stock(ctx, first, 0x31),
            _ => {}
        }
    } else if between || OPEN.get(ctx, f) == 0 {
        let p = PARTNER.get(ctx, f);
        if p != 0xff {
            match PANEL_STATE.get(ctx, p as u32) {
                1 => flow::click_partner(ctx, first, 0xda),
                2 => screen::click_partner_stock(ctx, first, 0xda),
                _ => {}
            }
        }
    }
    screen::register_zone_slots(ctx);
    let at = util::slot_at_scroll(ctx, 0);
    if crate::layout::trade::CLICK_FLAG.get(ctx) != 0 {
        match (at as u16).wrapping_sub(0xc) {
            zone if waits && zone != 2 => {}
            // Fix C53: every peer changes the page, and agrees, in the same step.
            zone @ (0 | 1) if network::on(ctx) => network::order(ctx, first, network::PAGE, 0, zone + 1),
            zone @ (7 | 8) if network::on(ctx) => network::order(ctx, first, network::PAGE, 1, zone - 6),
            9 if network::on(ctx) => network::order_agree(ctx, first),
            0 => {
                ctx.wr16(PANEL_STATE.at(f), 1);
                ctx.wr8(ARROW_OWN_UP, 0);
                ctx.wr8(ARROW_OWN_DOWN, 0);
            }
            1 => {
                ctx.wr16(PANEL_STATE.at(f), 2);
                ctx.wr8(ARROW_OWN_UP, 0);
                ctx.wr8(ARROW_OWN_DOWN, 0);
            }
            2 => {
                network::order(ctx, first, network::CLOSE, 0, 0);
                CLICK_RESET_BYTE.set(ctx, 0);
                slots::layout_slots(ctx, 1);
            }
            3 => {
                if ctx.rd8(ARROW_OWN_UP) != 0 {
                    ctx.wr8(ARROW_OWN_UP + 1, 1);
                    let v = FIRST_SHOWN_OWN.get(ctx).saturating_sub(1);
                    FIRST_SHOWN_OWN.set(ctx, v);
                }
            }
            4 => {
                if ctx.rd8(ARROW_OWN_DOWN) != 0 {
                    ctx.wr8(ARROW_OWN_DOWN + 1, 1);
                    let v = scrolled_down(ctx, first, FIRST_SHOWN_OWN.get(ctx));
                    FIRST_SHOWN_OWN.set(ctx, v);
                }
            }
            5 => {
                if ctx.rd8(ARROW_PARTNER_UP) != 0 {
                    ctx.wr8(ARROW_PARTNER_UP + 1, 1);
                    let v = FIRST_SHOWN_PARTNER.get(ctx).saturating_sub(1);
                    FIRST_SHOWN_PARTNER.set(ctx, v);
                }
            }
            6 => {
                if ctx.rd8(ARROW_PARTNER_DOWN) != 0 {
                    ctx.wr8(ARROW_PARTNER_DOWN + 1, 1);
                    let v = scrolled_down(ctx, second, FIRST_SHOWN_PARTNER.get(ctx));
                    FIRST_SHOWN_PARTNER.set(ctx, v);
                }
            }
            7 | 8 => {
                let p = PARTNER.get(ctx, f) as u32;
                ctx.wr8(ARROW_PARTNER_UP, 0);
                ctx.wr8(ARROW_PARTNER_DOWN, 0);
                ctx.wr16(PANEL_STATE.at(p), if at as u16 == 0x13 { 1 } else { 2 });
            }
            9 if agree(ctx, first) => slots::layout_slots(ctx, 1),
            _ => {}
        }
    }
    for slot in 0xc..0x16u16 {
        util::set_slot(ctx, slot, 0, 0, 0, 0);
    }
}

/// The click that opens the barter of `first` (its wants stand from then on), or agrees to it when its ratio is 100 or
/// more: true then, and both clans wait for the goods.
pub(super) fn agree(ctx: &mut Ctx, first: u8) -> bool {
    let f = first as u32;
    if OPEN.get(ctx, f) == 0 {
        OPEN.set(ctx, f, 1);
        return false;
    }
    if RATIO.get(ctx, f) < 0x64 {
        return false;
    }
    for i in 0..0xd0 {
        let v = ctx.rd8(OFFER_UNITS + i);
        ctx.wr8(WANT_UNITS + 0xd0 + i, v);
    }
    for i in 0..0xd0 {
        let v = ctx.rd8(WANT_UNITS + i);
        ctx.wr8(WANT_UNITS + 0x1a0 + i, v);
    }
    if RATIO.get(ctx, f) < 0x64 {
        return false;
    }
    FLAG_4E2E7C.set(ctx, f, 4);
    let p = PARTNER.get(ctx, f) as u32;
    FLAG_4E2E7C.set(ctx, p, 4);
    true
}

/// Guest `0x467557`: the barter click state machine of `clan`. The clan acted on is `clan` itself
/// when its self-only flag is 1, else its partner. Its [`FLAG_4E2E7C`] byte decides: 1 and 2 wait
/// for a click on zone 0x1a, which raises the flag of that clan and of `clan` to 3, sets
/// [`CLICK_RESET_BYTE`] and lays the slots out ([`slots::layout_slots`]); 3 hands over to the
/// screen's clicks ([`click`]); anything else does nothing.
#[port(0x467557, frame = 0xc, abi = "eax=clan:u8", check = 0x5809_a877, clobbers = "eax, eflags")]
pub fn click_state(ctx: &mut Ctx, clan: u8) {
    let acted = if SELF_ONLY.get(ctx, clan as u32) == 1 { clan } else { PARTNER.get(ctx, clan as u32) };
    // Fix C53: between two players each has a screen of his own.
    let whose = if network::between_players(ctx, clan).is_some() { clan } else { acted };
    match FLAG_4E2E7C.get(ctx, whose as u32) {
        1 | 2 => {
            if crate::layout::trade::CLICK_FLAG.get(ctx) != 0 && util::slot_at_scroll(ctx, 0) as u16 == 0x1a {
                // Fix C53: every peer opens it, in the same step.
                if network::on(ctx) {
                    CLICK_RESET_BYTE.set(ctx, 1);
                    network::order(ctx, acted, network::OPEN_SCREEN, 0, 0);
                    return;
                }
                FLAG_4E2E7C.set(ctx, acted as u32, 3);
                CLICK_RESET_BYTE.set(ctx, 1);
                FLAG_4E2E7C.set(ctx, clan as u32, 3);
                slots::layout_slots(ctx, 1);
            }
        }
        3 => click(ctx, clan),
        _ => {}
    }
}
