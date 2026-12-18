//! The 46-byte records of `RISING.INI` sections, loaded by `0x474785` (`sections::load_ini`). Record
//! `k` is the section at `0x497170 + 46 * k` (the first is `[VISION]`, its name at +0x10).
//! Field names are the INI keys the loader reads for each offset. `docs/re/FORMATS.md`.

use rl_mem::view;

view! {
    /// One INI section record of 46 bytes, five of them. Names are inferred from the keys.
    pub IniSection @ 0x497170, stride 0x2e, count 5 {
        /// `RAYON`.
        radius: u16 @ 0x0,
        /// `DUREE`.
        duration: u16 @ 0x2,
        /// `APPRENTISSAGE`.
        learning: u16 @ 0x4,
        /// `COUTROCHE`.
        cost_roche: u16 @ 0x6,
        /// `COUTPATATE`.
        cost_patate: u16 @ 0x8,
        /// `COUTPIECE`.
        cost_piece: u16 @ 0xa,
        /// `COUTMANA`, a byte.
        mana: u8 @ 0xc,
        /// `PORTEE`, stored squared by the loader.
        range_sq: u16 @ 0xe,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    #[test]
    fn section_records_have_five_strided_slots() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let s = IniSection::at(4);
        assert_eq!(s.addr, 0x497170 + 4 * 0x2e);
        s.set_radius(&mut ctx, 0x1234);
        s.set_duration(&mut ctx, 2);
        s.set_learning(&mut ctx, 3);
        s.set_cost_roche(&mut ctx, 4);
        s.set_cost_patate(&mut ctx, 5);
        s.set_cost_piece(&mut ctx, 6);
        s.set_mana(&mut ctx, 7);
        s.set_range_sq(&mut ctx, 8);
        assert_eq!((s.radius(&ctx), s.duration(&ctx), s.learning(&ctx), s.cost_roche(&ctx)), (0x1234, 2, 3, 4));
        assert_eq!((s.cost_patate(&ctx), s.cost_piece(&ctx), s.mana(&ctx), s.range_sq(&ctx)), (5, 6, 7, 8));
    }
}
