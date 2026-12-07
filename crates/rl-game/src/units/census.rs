//! The recount of the units alive (P3-059).

use super::walk::rec;
use crate::ai::unit_events::state_changed_if_kind_1;
use crate::layout::sprites::UNIT_PAIR_WORDS;
use crate::layout::units::{HUMAN_UNITS_ALIVE, LIST_OWNER, OTHER_UNITS_ALIVE};
use crate::port::{Ctx, Mem, Regs, port};

/// Per clan counts of units alive (four words; presumably, *unverified*).
const CLAN_COUNT_A: u32 = 0x4e1928;
/// A word cleared next to [`CLAN_COUNT_A`] (role unknown).
const WORD_4E1930: u32 = 0x4e1930;
/// The per unit step `0x45442c` (not ported).
const UNIT_STEP: u32 = 0x45442c;

/// Guest `0x456db5`: recounts the units. Clears the alive counts and the 26 by 26 word table of
/// each of the four clans, then for every unit slot with a state other than 0: a state other than
/// 4 counts the unit in the table at `[owner][type]` (owners 200 and 4 excepted), tells the AI
/// ([`state_changed_if_kind_1`]), counts it as the list owner's or another's unless it is type
/// 0x11, and in the per clan count unless its owner is 200 or its type 5. Every such slot then runs
/// its step `0x45442c`.
#[port(0x456db5, abi = "", check = 0xa812_98d5, clobbers = "eax, eflags")]
pub fn recount(ctx: &mut Ctx) {
    // Four saved registers.
    ctx.with_stack(0x10, |ctx, _| {
        OTHER_UNITS_ALIVE.set(ctx, 0);
        HUMAN_UNITS_ALIVE.set(ctx, 0);
        for clan in 0..4u32 {
            for j in 0..0x1au32 {
                ctx.wr16(UNIT_PAIR_WORDS + clan * 0x34 + j * 2, 0);
            }
            ctx.wr16(CLAN_COUNT_A + clan * 2, 0);
        }
        ctx.wr16(WORD_4E1930, 0);
        // ECX carries the last counted unit's (owner, type) bytes into the step.
        let mut ecx = 0u32;
        for slot in 0..0x320u16 {
            let r = rec(ctx, slot);
            let state = ctx.rd8(r + 2);
            if state == 0 {
                continue;
            }
            if state != 4 {
                let kind = ctx.rd8(r + 1);
                let owner = ctx.rd8(r);
                ecx = (ecx & !0xffff) | (owner as u32) << 8 | kind as u32;
                if owner != 200 && owner != 4 {
                    let at = UNIT_PAIR_WORDS + owner as u32 * 0x34 + kind as u32 * 2;
                    ctx.wr16(at, ctx.rd16(at).wrapping_add(1));
                }
                ctx.direct(|ctx| state_changed_if_kind_1(ctx, 1, slot));
                if kind != 0x11 {
                    if owner == LIST_OWNER.get(ctx) {
                        HUMAN_UNITS_ALIVE.set(ctx, HUMAN_UNITS_ALIVE.get(ctx).wrapping_add(1));
                    } else {
                        OTHER_UNITS_ALIVE.set(ctx, OTHER_UNITS_ALIVE.get(ctx).wrapping_add(1));
                    }
                }
                if owner != 200 && kind != 5 {
                    let at = CLAN_COUNT_A + owner as u32 * 2;
                    ctx.wr16(at, ctx.rd16(at).wrapping_add(1));
                }
            }
            ctx.call(UNIT_STEP, Regs { eax: slot as u32, ecx, ..Regs::default() }, &[]);
        }
    });
}
