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

    #[test]
    fn the_sections_are_46_bytes_apart_from_the_vision_record() {
        assert_eq!(IniSection::at(0).addr, 0x497170);
        assert_eq!(IniSection::at(4).addr, 0x497170 + 4 * 0x2e);
    }
}
