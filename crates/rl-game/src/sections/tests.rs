//! Tests of [`super`]: the sections of an INI made here.

use super::*;
use crate::ai::saveload_tests::bytes_at;
use crate::port::testing::FlatBackend;
use crate::savefile::file_tests::{Disk, put_str};

/// The five sections with their names, and the keys the loader asks for.
fn sections(ctx: &mut Ctx) {
    let texts = [
        (RISING_INI, "RISING.INI"),
        (SECTION_DIVERS_PETITE, "DIVERS"),
        (KEY_NOVA_PETITE, "DEGAT_NOVA_PETITE"),
        (SECTION_DIVERS_GRANDE, "DIVERS"),
        (KEY_NOVA_GRANDE, "DEGAT_NOVA_GRANDE"),
        (KEY_RAYON, "RAYON"),
        (KEY_DUREE, "DUREE"),
        (KEY_PORTEE, "PORTEE"),
        (KEY_APPRENTISSAGE, "APPRENTISSAGE"),
        (KEY_COUTMANA, "COUTMANA"),
        (KEY_COUTPATATE, "COUTPATATE"),
        (KEY_COUTROCHE, "COUTROCHE"),
        (KEY_COUTPIECE, "COUTPIECE"),
        (KEY_EMPTY, ""),
    ];
    for (at, s) in texts {
        put_str(ctx, at, s);
    }
    for k in 0..IniSection::COUNT {
        let name = name_addr(ctx, k as u8);
        put_str(ctx, name, &format!("SPELL{k}"));
    }
}

/// Everything about section `k`: radius, duration, squared range, learning, mana, and the costs
/// (patate, roche, piece).
fn all(ctx: &mut Ctx, k: u8) -> [u32; 8] {
    const OUT: u32 = 0x60_0000;
    costs(ctx, k, OUT, OUT + 2, OUT + 4);
    let [patate, roche, piece] = [0, 2, 4].map(|o| ctx.rd16(OUT + o) as u32);
    [
        radius(ctx, k) as u32,
        duration(ctx, k) as u32,
        range_sq(ctx, k) as u32,
        learning(ctx, k) as u32,
        mana_reg(ctx, k) & 0xff,
        patate,
        roche,
        piece,
    ]
}

#[test]
fn the_ini_gives_the_values_of_each_section() {
    let mut d = Disk::new("sections", FlatBackend::default());
    let mut ini = "[DIVERS]\r\nDEGAT_NOVA_PETITE=11\r\nDEGAT_NOVA_GRANDE=300\r\n".to_string();
    for k in 0..5 {
        ini += &format!(
            "[SPELL{k}]\r\nRAYON={k}1\r\nDUREE={k}2\r\nPORTEE={k}3\r\nAPPRENTISSAGE={k}4\r\nCOUTMANA={k}5\r\n\
             COUTPATATE={k}6\r\nCOUTROCHE={k}7\r\nCOUTPIECE={k}8\r\n"
        );
    }
    d.put("RISING.INI", ini.as_bytes());
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    sections(c);
    load_ini(c);
    for k in 0..5 {
        let v = |unit| k as u32 * 10 + unit;
        assert_eq!(all(c, k), [v(1), v(2), v(3) * v(3), v(4), v(5), v(6), v(7), v(8)], "section {k}");
        let name = name_addr(c, k);
        assert_eq!(c.host_cstr(name), format!("SPELL{k}"), "the name stays");
    }
    // Words, though the names of the globals are those of their low bytes.
    assert_eq!((c.rd16(DAMAGE_WEAPON_1D.addr), c.rd16(DAMAGE_WEAPON_1E.addr)), (11, 300));
}

#[test]
fn what_the_ini_does_not_give_stays() {
    let mut d = Disk::new("no-sections", FlatBackend::default());
    d.put("RISING.INI", b"[SPELL2]\r\nRAYON=9\r\n");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    sections(c);
    let s = IniSection::at(2);
    s.set_radius(c, 1);
    s.set_duration(c, 2);
    s.set_learning(c, 3);
    s.set_cost_roche(c, 4);
    s.set_cost_patate(c, 5);
    s.set_cost_piece(c, 6);
    s.set_mana(c, 7);
    // The range is stored squared, so loading twice would square it twice.
    s.set_range_sq(c, 300);
    load_ini(c);
    assert_eq!(all(c, 2), [9, 2, 300 * 300 % 0x1_0000, 3, 7, 5, 4, 6]);
    assert_eq!((c.rd16(DAMAGE_WEAPON_1D.addr), c.rd16(DAMAGE_WEAPON_1E.addr)), (0x32, 0x5a), "the defaults");
}

#[test]
fn the_mana_is_a_byte_read_and_a_word_written() {
    let mut d = Disk::new("mana", FlatBackend::default());
    d.put("RISING.INI", b"[SPELL1]\r\nCOUTMANA=513\r\n");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    sections(c);
    let s = IniSection::at(1);
    load_ini(c);
    assert_eq!(bytes_at(c, s.addr + 0xc, 2), [1, 2]);
    s.set_mana(c, 0x33);
    // Above the byte is what the original left of 23 times the number.
    let twelfth = c.with_memory(|c| c.rd8(IniSection::at(12).addr + 0xc)) as u32;
    assert_eq!([1, 12].map(|k| mana_reg(c, k)), [0x33, 0x100 | twelfth]);
}

/// The original does not check the number: sections 6 to 13 are in the grudge events, which a struct owns.
#[test]
fn a_section_past_the_table_reads_the_grudge_events() {
    use crate::layout::players::GrudgeEvent;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    // Section 7 is at 0x4972b2, ten bytes into event 2.
    let e = GrudgeEvent::at(2);
    e.set_counter(&mut ctx, 0x0506_0708);
    e.set_threshold(&mut ctx, 0x0102_0304);
    assert_eq!((radius(&mut ctx, 7), duration(&mut ctx, 7), learning(&mut ctx, 7)), (0x0506, 0x0304, 0x0102));
}
