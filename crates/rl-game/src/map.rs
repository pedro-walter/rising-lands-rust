//! Map view state, terrain tables and sprite positioning helpers.

use crate::layout::map::{
    MAP_ENTRY_COUNT, MapEntry, RECORD_FIELD, SAVED_VIEW_RECT, VIEW_LIMIT_0, VIEW_LIMIT_1, VIEW_RECT, map_entry,
};
use crate::port::{Ctx, Mem, port};

/// Guest `0x40f49b`: an empty hook used by the map setup code.
#[port(0x40f49b, abi = "", check = 0xad79_26cc, clobbers = "eflags")]
pub fn noop(_ctx: &mut Ctx) {}

/// Guest `0x40f49c`: initialises two view coordinates from the two limits, less one. EAX retains
/// the upper bits produced by its two 32-bit decrements.
#[port(0x40f49c, abi = "eax -> eax", check = 0xc57c_da75, clobbers = "eflags")]
pub fn init_view(ctx: &mut Ctx, mut eax: u32) -> u32 {
    eax = (eax & 0xffff_0000) | VIEW_LIMIT_1.get(ctx) as u32;
    eax = eax.wrapping_sub(1);
    VIEW_RECT.set_coord_1(ctx, eax as u16);
    eax = (eax & 0xffff_0000) | VIEW_LIMIT_0.get(ctx) as u32;
    eax = eax.wrapping_sub(1);
    VIEW_RECT.set_coord_3(ctx, eax as u16);
    eax
}

/// Guest `0x40f4b7`: saves the four current view coordinates in their original order.
#[port(0x40f4b7, abi = "", check = 0xb5ba_e07a, clobbers = "eax, eflags")]
pub fn save_view(ctx: &mut Ctx) {
    SAVED_VIEW_RECT.set_coord_0(ctx, VIEW_RECT.coord_2(ctx));
    SAVED_VIEW_RECT.set_coord_1(ctx, VIEW_RECT.coord_3(ctx));
    SAVED_VIEW_RECT.set_coord_2(ctx, VIEW_RECT.coord_0(ctx));
    SAVED_VIEW_RECT.set_coord_3(ctx, VIEW_RECT.coord_1(ctx));
}

/// Guest `0x40f4e8`: restores the four view coordinates saved by [`save_view`].
#[port(0x40f4e8, abi = "", check = 0x7f98_7a9e, clobbers = "eax, eflags")]
pub fn restore_view(ctx: &mut Ctx) {
    VIEW_RECT.set_coord_2(ctx, SAVED_VIEW_RECT.coord_0(ctx));
    VIEW_RECT.set_coord_3(ctx, SAVED_VIEW_RECT.coord_1(ctx));
    VIEW_RECT.set_coord_0(ctx, SAVED_VIEW_RECT.coord_2(ctx));
    VIEW_RECT.set_coord_1(ctx, SAVED_VIEW_RECT.coord_3(ctx));
}

/// Guest `0x40f519`: sets all four current view coordinates from the four argument registers.
#[port(
    0x40f519,
    abi = "eax=coord_2:u16, edx=coord_0:u16, ebx=coord_3:u16, ecx=coord_1:u16",
    check = 0x7f3b_d0a6,
    clobbers = "eflags"
)]
pub fn set_view(ctx: &mut Ctx, coord_2: u16, coord_0: u16, coord_3: u16, coord_1: u16) {
    VIEW_RECT.set_coord_2(ctx, coord_2);
    VIEW_RECT.set_coord_3(ctx, coord_3);
    VIEW_RECT.set_coord_0(ctx, coord_0);
    VIEW_RECT.set_coord_1(ctx, coord_1);
}

/// Guest `0x40fa38`: clears the word and two bytes of every entry in the map table. The counter
/// and loop index are 16-bit.
#[port(0x40fa38, abi = "", check = 0xe250_6d29, clobbers = "eax, eflags")]
pub fn clear_entries(ctx: &mut Ctx) {
    let mut index = 0u16;
    while index < MAP_ENTRY_COUNT.get(ctx) {
        let entry: MapEntry = map_entry(ctx, index as u32);
        entry.set_value(ctx, 0);
        entry.set_byte_2(ctx, 0);
        index = index.wrapping_add(1);
        entry.set_byte_3(ctx, 0);
    }
}

/// Guest `0x410fcc`: subtracts the type-specific sprite anchor from the two 16-bit coordinates
/// pointed to by EDX and EBX. Types outside `0..=0x19` leave both coordinates alone.
#[port(0x410fcc, abi = "eax=kind:u8, edx=x:u32, ebx=y:u32", check = 0xb824_9c9e, clobbers = "eax, eflags")]
pub fn subtract_sprite_offset(ctx: &mut Ctx, kind: u8, x: u32, y: u32) {
    let offset = match kind {
        0x00 => (0x28, 0x16),
        0x01 => (0x17, 0x09),
        0x02 => (0x20, 0x10),
        0x03 | 0x19 => (0x2d, 0x38),
        0x04 => (0x28, 0x20),
        0x05 => (0x0b, 0x0b),
        0x06 => (0x10, 0x14),
        0x07 => (0x1a, 0x1a),
        0x08 => (0x20, 0x1e),
        0x09 => (0x13, 0x0e),
        0x0a => (0x18, 0x0c),
        0x0b => (0x29, 0x34),
        0x0c => (0x34, 0x30),
        0x0d => (0x37, 0x38),
        0x0e => (0x2a, 0x2d),
        0x0f => (0x31, 0x42),
        0x10 => (0x4e, 0x36),
        0x11 => (0x4f, 0xd4),
        0x12 => (0x24, 0x30),
        0x13 => (0x10, 0x10),
        0x14 => (0x2e, 0x36),
        0x15 => (0x17, 0x0f),
        0x16 => (0x36, 0x36),
        0x17 => (0x16, 0x10),
        0x18 => (0x20, 0x20),
        _ => return,
    };
    ctx.wr16(x, ctx.rd16(x).wrapping_sub(offset.0));
    ctx.wr16(y, ctx.rd16(y).wrapping_sub(offset.1));
}

/// Guest `0x418590`: copies the dword at `record + 4` to the auxiliary record global.
#[port(0x418590, abi = "eax=record:u32", check = 0xfe03_d0ca, clobbers = "eax, eflags")]
pub fn set_record_field(ctx: &mut Ctx, record: u32) {
    RECORD_FIELD.set(ctx, ctx.rd32(record.wrapping_add(4)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::map::MAP_ENTRIES_PTR;
    use crate::port::testing::FlatBackend;

    #[test]
    fn view_init_takes_limits_less_one_and_keeps_the_high_word() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        VIEW_LIMIT_1.set(&mut ctx, 100);
        VIEW_LIMIT_0.set(&mut ctx, 50);
        assert_eq!(init_view(&mut ctx, 0xabcd_0000), 0xabcd_0031);
        assert_eq!(VIEW_RECT.coord_1(&ctx), 0x63);
        assert_eq!(VIEW_RECT.coord_3(&ctx), 0x31);
    }

    #[test]
    fn set_save_and_restore_round_trip_the_view() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        set_view(&mut ctx, 1, 2, 3, 4);
        assert_eq!(
            (VIEW_RECT.coord_2(&ctx), VIEW_RECT.coord_0(&ctx), VIEW_RECT.coord_3(&ctx), VIEW_RECT.coord_1(&ctx)),
            (1, 2, 3, 4)
        );
        save_view(&mut ctx);
        set_view(&mut ctx, 9, 9, 9, 9);
        restore_view(&mut ctx);
        assert_eq!(
            (VIEW_RECT.coord_2(&ctx), VIEW_RECT.coord_0(&ctx), VIEW_RECT.coord_3(&ctx), VIEW_RECT.coord_1(&ctx)),
            (1, 2, 3, 4)
        );
    }

    #[test]
    fn clear_entries_zeroes_the_counted_entries_only() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        MAP_ENTRIES_PTR.set(&mut ctx, 0x62_0000);
        MAP_ENTRY_COUNT.set(&mut ctx, 3);
        for i in 0..4 {
            ctx.wr32(0x62_0000 + i * 4, 0xdead_beef);
        }
        clear_entries(&mut ctx);
        for i in 0..3 {
            assert_eq!(ctx.rd32(0x62_0000 + i * 4), 0);
        }
        assert_eq!(ctx.rd32(0x62_000c), 0xdead_beef);
    }

    #[test]
    fn sprite_offsets_apply_per_kind_and_unknown_kinds_are_left_alone() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        ctx.wr16(0x63_0000, 100);
        ctx.wr16(0x63_0002, 200);
        subtract_sprite_offset(&mut ctx, 0x00, 0x63_0000, 0x63_0002);
        assert_eq!((ctx.rd16(0x63_0000), ctx.rd16(0x63_0002)), (60, 178));
        subtract_sprite_offset(&mut ctx, 0x1e, 0x63_0000, 0x63_0002);
        assert_eq!((ctx.rd16(0x63_0000), ctx.rd16(0x63_0002)), (60, 178));
        // The 0x03 and 0x19 cases share an offset.
        subtract_sprite_offset(&mut ctx, 0x19, 0x63_0000, 0x63_0002);
        assert_eq!((ctx.rd16(0x63_0000), ctx.rd16(0x63_0002)), (60 - 0x2d, 178 - 0x38));
    }

    #[test]
    fn record_field_copies_the_dword_after_the_record_start() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        ctx.wr32(0x64_0004, 0x1234_5678);
        set_record_field(&mut ctx, 0x64_0000);
        assert_eq!(RECORD_FIELD.get(&ctx), 0x1234_5678);
        noop(&mut ctx);
    }

    #[test]
    fn sprite_offsets_are_subtracted_per_type() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let offsets: [(u8, u16, u16); 27] = [
            (0x00, 0x28, 0x16),
            (0x01, 0x17, 0x09),
            (0x02, 0x20, 0x10),
            (0x03, 0x2d, 0x38),
            (0x04, 0x28, 0x20),
            (0x05, 0x0b, 0x0b),
            (0x06, 0x10, 0x14),
            (0x07, 0x1a, 0x1a),
            (0x08, 0x20, 0x1e),
            (0x09, 0x13, 0x0e),
            (0x0a, 0x18, 0x0c),
            (0x0b, 0x29, 0x34),
            (0x0c, 0x34, 0x30),
            (0x0d, 0x37, 0x38),
            (0x0e, 0x2a, 0x2d),
            (0x0f, 0x31, 0x42),
            (0x10, 0x4e, 0x36),
            (0x11, 0x4f, 0xd4),
            (0x12, 0x24, 0x30),
            (0x13, 0x10, 0x10),
            (0x14, 0x2e, 0x36),
            (0x15, 0x17, 0x0f),
            (0x16, 0x36, 0x36),
            (0x17, 0x16, 0x10),
            (0x18, 0x20, 0x20),
            (0x19, 0x2d, 0x38),
            (0x1a, 0, 0),
        ];
        for (kind, dx, dy) in offsets {
            ctx.wr16(0x60_0000, 0x0300);
            ctx.wr16(0x60_0004, 0x0400);
            subtract_sprite_offset(&mut ctx, kind, 0x60_0000, 0x60_0004);
            assert_eq!(ctx.rd16(0x60_0000), 0x0300 - dx, "x for kind {kind:#x}");
            assert_eq!(ctx.rd16(0x60_0004), 0x0400 - dy, "y for kind {kind:#x}");
        }
    }
}
