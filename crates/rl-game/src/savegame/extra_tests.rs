//! Tests of [`super`]: the block by itself, then behind whole saved games ([`game_disk`]).

use super::*;
use crate::layout::economy::Storage;
use crate::port::testing::FlatBackend;
use crate::rules::{Profile, Rules};
use crate::savefile::file_tests::{Disk, put_str};
use crate::savegame::tests::{game_disk, parts, play_on};
use crate::savegame::{load_game, load_map_file, load_mission_map, save_game, snapshot};

fn queue(building: u16, units: &[u8]) -> TestQueue {
    TestQueue { building, units: units.to_vec() }
}

fn some() -> Extra {
    Extra { test: vec![queue(0x102, &[5, 6, 7]), queue(7, &[])] }
}

/// The form is the one of the notes: an old file has to load for ever.
#[test]
fn the_block_has_this_form() {
    let b = some().to_bytes();
    assert_eq!(checksum(&[b"1234", b"56789"]), 0xcbf4_3926, "the check value of CRC-32");
    assert_eq!(b[..16], *b"RL+DATA\x1a\x01\0\0\0\x17\0\0\0");
    assert_eq!(b[16..20], checksum(&[&b[..16]]).to_le_bytes());
    assert_eq!(b[20..28], *b"TEST\x0b\0\0\0");
    assert_eq!(b[28..32], checksum(&[&b[20..28], &b[32..]]).to_le_bytes());
    assert_eq!(b[32..], [2, 1, 3, 0, 5, 6, 7, 7, 0, 0, 0]);
}

#[test]
fn what_is_written_is_read_again() {
    for e in [Extra::default(), some(), Extra { test: vec![queue(999, &[9; 700])] }] {
        let mut b = e.to_bytes();
        assert_eq!(Extra::from_bytes(&b), Ok((e.clone(), vec![])));
        b.extend(b"something behind it");
        assert_eq!(Extra::from_bytes(&b), Ok((e, vec![])));
    }
}

#[test]
fn a_cut_or_damaged_block_is_no_block() {
    let good = some().to_bytes();
    for n in 0..good.len() {
        assert_eq!(Extra::from_bytes(&good[..n]), Err(LeftOut::Damaged), "cut at {n}");
        for bit in 0..8 {
            let mut b = good.clone();
            b[n] ^= 1 << bit;
            assert_eq!(Extra::from_bytes(&b), Err(LeftOut::Damaged), "byte {n}, bit {bit}");
        }
    }
}

/// A block of these sections, whole.
fn block(version: u32, sections: &[(&Tag, &[u8])]) -> Vec<u8> {
    let body: Vec<u8> = sections.iter().flat_map(|(tag, data)| section(**tag, data)).collect();
    [&head(version, body.len() as u32)[..], &body].concat()
}

#[test]
fn an_unknown_section_is_passed_over_and_a_wrong_one_is_damage() {
    let test: (&Tag, &[u8]) = (b"TEST", &[4, 0, 1, 0, 5]);
    let want = Extra { test: vec![queue(4, &[5])] };
    let b = block(1, &[(b"NEW1", b"whatever"), test, (b"NEW2", b"")]);
    assert_eq!(Extra::from_bytes(&b), Ok((want, vec![*b"NEW1", *b"NEW2"])));
    // Whole, but not what a TEST section has; and two of them.
    assert_eq!(Extra::from_bytes(&block(1, &[(b"TEST", &[4, 0, 2, 0, 5])])), Err(LeftOut::Damaged));
    assert_eq!(Extra::from_bytes(&block(1, &[test, test])), Err(LeftOut::Damaged));
    // A later form is not guessed at.
    assert_eq!(Extra::from_bytes(&block(2, &[test])), Err(LeftOut::Later(2)));
}

const PROFILES: [Profile; 2] = [Profile::Original, Profile::Fixed];

/// Without data of ours a save is the one of before, also after a game that had some; with it, it is the same file with
/// the block behind it. The host's own saves (checkpoints and autosaves) as well.
#[test]
fn the_block_stands_behind_the_originals_data_and_only_if_needed() {
    for profile in PROFILES {
        let mut d = game_disk(&format!("extra-save-{}", profile.name()));
        d.b.rules = Rules::from(profile);
        play_on(&mut d.b.ctx());
        let original: usize = 0x24 + parts(&mut d.b.ctx()).iter().map(|p| p.1.len()).sum::<usize>();
        let host = |b: &mut FlatBackend| {
            b.captured = Some(Vec::new());
            snapshot(&mut b.ctx());
            b.captured.take().unwrap()
        };
        // Without the name, whose number goes up with every save.
        let file = |d: &Disk| d.get("SAVE1.SAV")[0x24..].to_vec();
        save_game(&mut d.b.ctx(), 1);
        let (plain, plain_host) = (file(&d), host(&mut d.b));
        assert_eq!((plain.len() + 0x24, plain_host.len()), (original, original));
        // Longer than a piece of the writer.
        let long = Extra { test: vec![queue(3, &[6; 600])] };
        for extra in [some(), long] {
            d.b.ctx().state_mut().extra = extra.clone();
            save_game(&mut d.b.ctx(), 1);
            assert!(file(&d) == [&plain[..], &extra.to_bytes()].concat(), "{profile:?}");
            assert!(host(&mut d.b) == [&plain_host[..], &extra.to_bytes()].concat(), "{profile:?}");
        }
        d.b.ctx().state_mut().extra = Extra::default();
        save_game(&mut d.b.ctx(), 1);
        assert!(file(&d) == plain && host(&mut d.b) == plain_host);
    }
}

/// The loader is the original's: whatever is behind its data, the game is the same.
#[test]
fn a_game_loads_whatever_stands_behind_it() {
    for profile in PROFILES {
        let mut d = game_disk(&format!("extra-load-{}", profile.name()));
        d.b.rules = Rules::from(profile);
        play_on(&mut d.b.ctx());
        save_game(&mut d.b.ctx(), 1);
        let plain = d.get("SAVE1.SAV");
        let block = some().to_bytes();
        let mut bad = block.clone();
        bad[33] ^= 0x40;
        let unknown = super::tests::block(1, &[(b"NEW1", b"whatever")]);
        let none = Extra::default;
        let cases: [(&[u8], Extra, Vec<LeftOut>); 8] = [
            (&[], none(), vec![]),
            (&block, some(), vec![]),
            (&[&block[..], &[7; 5000]].concat(), some(), vec![]),
            (&block[..block.len() - 1], none(), vec![LeftOut::Damaged]),
            (&bad, none(), vec![LeftOut::Damaged]),
            (&unknown, none(), vec![LeftOut::Unknown(*b"NEW1")]),
            (&super::tests::block(9, &[]), none(), vec![LeftOut::Later(9)]),
            (&[0xaa; 9000], none(), vec![]),
        ];
        let mut want = None;
        for (i, (behind, extra, left_out)) in cases.into_iter().enumerate() {
            d.put("SAVE1.SAV", &[&plain[..], behind].concat());
            // The game before had something else.
            d.b.ctx().state_mut().extra = Extra { test: vec![queue(1, &[1])] };
            d.b.left_out.clear();
            let c = &mut d.b.ctx();
            (0..4).for_each(|clan| Storage::at(clan).set_capacity(c, 100));
            load_game(c, 1);
            assert_eq!(c.state().extra, extra, "{profile:?}, case {i}");
            // In no part of the game is a difference to the load of the plain file.
            let got = parts(c);
            assert!(*want.get_or_insert_with(|| got.clone()) == got, "{profile:?}, case {i}");
            assert_eq!(d.b.left_out, left_out, "{profile:?}, case {i}");
        }
    }
}

/// The names of the slots come from the files' heads.
#[test]
fn the_slot_list_does_not_see_the_block() {
    let mut d = game_disk("extra-names");
    let c = &mut d.b.ctx();
    play_on(c);
    let names = |c: &mut Ctx| {
        crate::savegame::read_slot_names(c);
        c.host_bytes(crate::layout::misc::SLOT_NAMES, 0x140)
    };
    save_game(c, 4);
    let want = names(c);
    c.state_mut().extra = some();
    // The scan of this save sees the name of the one before; written over it, it has the same one again or the next.
    save_game(c, 4);
    let file = d.get("SAVE4.SAV");
    let c = &mut d.b.ctx();
    let got = names(c);
    assert_eq!(got[4 * 0x20..5 * 0x20], file[4..0x24]);
    let others = |n: &[u8]| [&n[..4 * 0x20], &n[5 * 0x20..]].concat();
    assert_eq!(others(&got), others(&want));
}

/// A mission that starts (again), a map by its name and a save that is not there: nothing is left of the game before.
#[test]
fn a_new_board_has_nothing_of_ours() {
    let mut d = game_disk("extra-clear");
    let c = &mut d.b.ctx();
    play_on(c);
    let starts: [fn(&mut Ctx); 3] = [
        |c| load_mission_map(c),
        |c| {
            put_str(c, 0x6f_2000, "NET\\X.NET");
            load_map_file(c, 0x6f_2000);
        },
        |c| load_game(c, 9),
    ];
    for (i, start) in starts.into_iter().enumerate() {
        c.state_mut().extra = some();
        start(c);
        assert!(c.state().extra.is_empty(), "{i}");
    }
}
