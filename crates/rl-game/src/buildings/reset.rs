//! Resetting the building tables for a new game (P3-016).

use crate::buildings::roster;
use crate::groups::{self, List};
use crate::layout::buildings::{
    BUILDING_COUNTS, Building, CLAN_LIST_KINDS, ClanList, PAID_WORDS, RESET_4DFB48, TYPE_18_COUNTS, UNAFFORDED_A,
    UNAFFORDED_B,
};
use crate::layout::economy::Storage;
use crate::port::{Ctx, port};

/// Guest `0x418e95`: empties the building tables. All 88 building counts are zeroed. Each of the
/// 1000 records is set to its unused state: ids and links `0xffff`, owner and type `0xff`, the
/// progress word at +0x84 to 200, the two bytes at +0x8a and +0x8b and the byte at +0x90 to one,
/// everything else (state, training fields, the four bytes at +0x110) to zero. The 22 group lists
/// of each clan are cleared; each clan gets no storages of capacity 100, fill level 0, and its
/// per-clan bytes and word ([`RESET_4DFB48`], [`TYPE_18_COUNTS`], [`UNAFFORDED_A`],
/// [`UNAFFORDED_B`], [`PAID_WORDS`]) are zeroed. Ends by reading the INI ([`roster::load_ini`]).
#[port(0x418e95, frame = 0x14, abi = "", check = 0xd9ba_46ed, clobbers = "eax, eflags")]
pub fn reset_all(ctx: &mut Ctx) {
    for i in 0..4 * 22 {
        BUILDING_COUNTS.set(ctx, i, 0);
    }
    for id in 0..Building::COUNT {
        let a = Building::at(id);
        a.set_state(ctx, 0);
        a.set_progress(ctx, 0);
        a.set_link(ctx, 0xffff);
        a.set_target(ctx, 0xffff);
        a.set_target2(ctx, 0xffff);
        a.set_alternate_progress(ctx, 0);
        a.set_field_90(ctx, 1);
        a.set_slot_flag(ctx, 0xff);
        a.set_training_active(ctx, 0);
        a.set_level_rising(ctx, 0);
        a.set_level(ctx, 0);
        a.set_tag(ctx, 0xff);
        a.set_field_82(ctx, 0);
        a.set_field_7c(ctx, 0);
        a.set_queue(ctx, 0);
        a.set_field_80(ctx, 0);
        a.set_field_7e(ctx, 0);
        a.set_word_c4(ctx, 0);
        a.set_word_c6(ctx, 0);
        a.set_word_c2(ctx, 0);
        a.set_field_84(ctx, 200);
        a.set_word_c8(ctx, 0xffff);
        a.set_tile(ctx, 0xffff);
        a.set_field_104(ctx, 0);
        a.set_field_8a(ctx, 1);
        a.set_field_8b(ctx, 1);
        a.set_sound(ctx, 0xffff_ffff);
        a.set_owner(ctx, 0xff);
        a.set_kind(ctx, 0xff);
        a.set_training_progress(ctx, 0);
        a.set_amount(ctx, 0);
        for k in 0..4 {
            a.set_watch(ctx, k, 0);
        }
    }
    for clan in 0..4u32 {
        for kind in 0..CLAN_LIST_KINDS as u8 {
            groups::clear(ctx, List::Clan(ClanList::of(clan as u8, kind)));
        }
        let s = Storage::at(clan);
        s.set_count(ctx, 0);
        s.set_capacity(ctx, 100);
        s.set_fill(ctx, 0);
        RESET_4DFB48.set(ctx, clan, 0);
        TYPE_18_COUNTS.set(ctx, clan, 0);
        UNAFFORDED_A.set(ctx, clan, 0);
        UNAFFORDED_B.set(ctx, clan, 0);
        PAID_WORDS.set(ctx, clan, 0);
    }
    roster::load_ini(ctx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::buildings::BuildingRecord;
    use crate::port::testing::FlatBackend;

    #[test]
    fn reset_all_puts_every_table_in_its_unused_state() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        // Dirty what the reset touches.
        for i in 0..4 * 22 {
            BUILDING_COUNTS.set(&mut ctx, i, 9);
        }
        for id in [0, 1, Building::COUNT - 1] {
            ctx.state_mut().buildings.records[id as usize] = BuildingRecord::from_bytes(&[0x5a; 0x114]);
        }
        let list = ClanList::of(1, 1);
        list.set_len(&mut ctx, 7);
        list.set_values(&mut ctx, 0, 7);
        list.set_kinds(&mut ctx, 0, 7);
        for clan in 0..4 {
            let s = Storage::at(clan);
            s.set_count(&mut ctx, 3);
            s.set_capacity(&mut ctx, 5);
            s.set_fill(&mut ctx, 6);
            RESET_4DFB48.set(&mut ctx, clan, 1);
            TYPE_18_COUNTS.set(&mut ctx, clan, 2);
            UNAFFORDED_A.set(&mut ctx, clan, 3);
            UNAFFORDED_B.set(&mut ctx, clan, 4);
            PAID_WORDS.set(&mut ctx, clan, 5);
        }

        reset_all(&mut ctx);

        assert!((0..4 * 22).all(|i| BUILDING_COUNTS.get(&ctx, i) == 0));
        for id in [0, 1, Building::COUNT - 1] {
            let a = Building::at(id);
            assert_eq!([a.slot_flag(&ctx), a.owner(&ctx), a.kind(&ctx), a.tag(&ctx)], [0xff; 4], "building {id}");
            assert_eq!([a.tile(&ctx), a.link(&ctx), a.target(&ctx), a.word_c8(&ctx)], [0xffff; 4]);
            assert_eq!(a.field_84(&ctx), 200);
            assert_eq!([a.field_8a(&ctx), a.field_8b(&ctx), a.field_90(&ctx)], [1; 3]);
            assert_eq!(a.sound(&ctx), 0xffff_ffff);
            assert_eq!([a.training_progress(&ctx), a.amount(&ctx)], [0; 2]);
            assert_eq!([0, 1, 2, 3].map(|c| a.watch(&ctx, c)), [0; 4]);
            assert_eq!([a.progress(&ctx), a.field_7e(&ctx), a.word_c2(&ctx)], [0; 3]);
        }
        assert_eq!([list.len(&ctx), list.values(&ctx, 0), list.kinds(&ctx, 0) as u16], [0; 3]);
        for clan in 0..4 {
            let s = Storage::at(clan);
            assert_eq!((s.count(&ctx), s.capacity(&ctx), s.fill(&ctx)), (0, 100, 0));
            assert_eq!(
                [
                    RESET_4DFB48.get(&ctx, clan),
                    TYPE_18_COUNTS.get(&ctx, clan),
                    UNAFFORDED_A.get(&ctx, clan),
                    UNAFFORDED_B.get(&ctx, clan)
                ],
                [0; 4]
            );
            assert_eq!(PAID_WORDS.get(&ctx, clan), 0);
        }
    }
}
