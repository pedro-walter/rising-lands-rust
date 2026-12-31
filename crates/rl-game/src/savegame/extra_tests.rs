//! Tests of [`super`]: the block by itself, then behind whole saved games ([`game_disk`]).

use super::*;
use crate::layout::economy::Storage;
use crate::port::testing::FlatBackend;
use crate::rules::{Profile, Rules};
use crate::savefile::file_tests::{Disk, put_str};
use crate::savegame::tests::{game_disk, parts, play_on};
use crate::savegame::{load_game, load_map_file, load_mission_map, save_game, snapshot};

fn point(building: u16) -> Rally {
    Rally { building, clan: 1, target: Target::Tile(0x506) }
}

/// So many points that they are longer than a piece of the writer.
fn many() -> Extra {
    Extra { rally: (0..700).map(point).collect(), ..Extra::default() }
}

fn some() -> Extra {
    let inside = Rally { building: 0x102, clan: 3, target: Target::Building { id: 9, tile: 0x708 } };
    Extra { rally: vec![point(7), inside], ..Extra::default() }
}

fn queue(clan: u8, kind: u8, units: &[u8], last: Option<u8>, repeat: bool) -> Queue {
    Queue { clan, kind, units: units.to_vec(), last, repeat }
}

fn queues() -> Extra {
    let queues = vec![
        queue(0, 1, &[2, 0, 8], None, false),
        queue(0, 0x10, &[], Some(10), true),
        queue(3, 1, &[1], Some(2), true),
    ];
    Extra { queues, ..some() }
}

fn young() -> Extra {
    let born = [(1, 0, 7), (1, 0x31f, 0x1_0203), (3, 0, 9)].map(|(what, id, turn)| Born { what, id, turn });
    Extra { born: born.to_vec(), ..some() }
}

/// The form is the one of the notes: an old file has to load for ever.
#[test]
fn the_block_has_this_form() {
    let b = some().to_bytes();
    assert_eq!(checksum(&[b"1234", b"56789"]), 0xcbf4_3926, "the check value of CRC-32");
    assert_eq!(b[..16], *b"RL+DATA\x1a\x01\0\0\0\x1c\0\0\0");
    assert_eq!(b[16..20], checksum(&[&b[..16]]).to_le_bytes());
    assert_eq!(b[20..28], *b"RALY\x10\0\0\0");
    assert_eq!(b[28..32], checksum(&[&b[20..28], &b[32..]]).to_le_bytes());
    assert_eq!(b[32..], [7, 0, 1, 0, 6, 5, 0, 0, 2, 1, 3, 1, 9, 0, 8, 7]);
}

#[test]
fn what_is_written_is_read_again() {
    for e in [Extra::default(), some(), many(), queues(), young()] {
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
    let test: (&Tag, &[u8]) = (b"RALY", &[4, 0, 1, 0, 6, 5, 0, 0]);
    let want = Extra { rally: vec![point(4)], ..Extra::default() };
    let b = block(1, &[(b"NEW1", b"whatever"), test, (b"NEW2", b"")]);
    assert_eq!(Extra::from_bytes(&b), Ok((want, vec![*b"NEW1", *b"NEW2"])));
    // Whole, but not what such a section has: cut, an unknown target, a building or clan that cannot be, a tile with
    // something behind it, the same building twice. And two of them.
    let wrong: [&[u8]; 7] = [
        &[4, 0, 1, 0, 6, 5, 0],
        &[4, 0, 1, 2, 6, 5, 0, 0],
        &[0xe8, 3, 1, 0, 6, 5, 0, 0],
        &[4, 0, 1, 1, 0xe8, 3, 0, 0],
        &[4, 0, 4, 0, 6, 5, 0, 0],
        &[4, 0, 1, 0, 6, 5, 1, 0],
        &[4, 0, 1, 0, 6, 5, 0, 0, 4, 0, 1, 0, 6, 5, 0, 0],
    ];
    for data in wrong {
        assert_eq!(Extra::from_bytes(&block(1, &[(b"RALY", data)])), Err(LeftOut::Damaged), "{data:?}");
    }
    assert_eq!(Extra::from_bytes(&block(1, &[test, test])), Err(LeftOut::Damaged));
    // A later form is not guessed at.
    assert_eq!(Extra::from_bytes(&block(2, &[test])), Err(LeftOut::Later(2)));
}

#[test]
fn the_queues_have_this_form_and_no_other() {
    let b = queues().to_bytes();
    let at = 32 + 16;
    assert_eq!(b[at..at + 8], *b"PROD\x13\0\0\0");
    assert_eq!(b[at + 12..], [0, 1, 0, 0xff, 3, 2, 0, 8, 0, 0x10, 1, 10, 0, 3, 1, 1, 2, 1, 1]);
    let full = [&[0, 1, 0, 0xff, 20][..], &[2; 20]].concat();
    let longer = [&[0, 1, 0, 0xff, 21][..], &[2; 21]].concat();
    assert!(Extra::from_bytes(&block(1, &[(b"PROD", &full)])).is_ok());
    // Cut (twice), too long, a clan or type that cannot be, a unit not made there (twice), an odd switch, nothing in
    // it, the same queue twice, not in order.
    let wrong: [&[u8]; 11] = [
        &[0, 1, 0, 0xff],
        &[0, 1, 0, 0xff, 2, 2],
        &longer,
        &[4, 1, 0, 0xff, 1, 2],
        &[0, 5, 0, 0xff, 1, 0xb],
        &[0, 1, 0, 0xff, 1, 5],
        &[0, 1, 0, 5, 1, 1],
        &[0, 1, 2, 0xff, 1, 1],
        &[0, 1, 0, 0xff, 0],
        &[0, 1, 1, 0xff, 0, 0, 1, 1, 0xff, 0],
        &[1, 1, 1, 0xff, 0, 0, 1, 1, 0xff, 0],
    ];
    for data in wrong {
        assert_eq!(Extra::from_bytes(&block(1, &[(b"PROD", data)])), Err(LeftOut::Damaged), "{data:?}");
    }
}

#[test]
fn the_young_are_in_order_and_whole() {
    let form = |data: &[u8]| Extra::from_bytes(&block(1, &[(b"BORN", data)]));
    let one = [1, 0, 0x34, 2, 5, 0, 0, 0];
    let born = vec![Born { what: 1, id: 0x234, turn: 5 }];
    assert_eq!(form(&one), Ok((Extra { born, ..Extra::default() }, vec![])));
    let twice = [one, one].concat();
    let padded = [1, 1, 0x34, 2, 5, 0, 0, 0];
    for wrong in [&one[..7], &twice, &padded] {
        assert_eq!(form(wrong), Err(LeftOut::Damaged), "{wrong:?}");
    }
}

/// A saved game brings the queues back, and one from before there were any has none.
#[test]
fn queues_come_back_with_a_saved_game() {
    let mut d = game_disk("extra-queues");
    d.b.rules = Rules::from(Profile::Fixed);
    let c = &mut d.b.ctx();
    play_on(c);
    c.state_mut().extra = some();
    save_game(c, 1);
    c.state_mut().extra = queues();
    save_game(c, 2);
    c.state_mut().extra = young();
    save_game(c, 3);
    for (slot, want) in [(1, some()), (2, queues()), (1, some()), (3, some())] {
        (0..4).for_each(|clan| Storage::at(clan).set_capacity(c, 100));
        load_game(c, slot);
        assert_eq!(c.state().extra, want, "{slot}");
    }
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
        for extra in [some(), many()] {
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
            d.b.ctx().state_mut().extra = Extra { rally: vec![point(1)], ..Extra::default() };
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

/// P6-80: the point of a building that nobody is in is saved, outlives the load and the steps after it, and counts
/// when the clan is back.
#[test]
fn the_point_of_an_empty_building_comes_back() {
    use crate::buildings::rally;
    use crate::layout::buildings::Building;
    use crate::layout::players::player;
    let mut d = game_disk("extra-empty");
    d.b.rules = Rules::from(Profile::Fixed);
    let c = &mut d.b.ctx();
    play_on(c);
    player(1).set_controller(c, 1);
    let b = Building::at(7);
    b.set_kind(c, 1);
    b.set_state(c, 5);
    b.set_owner(c, 200);
    c.state_mut().extra = Extra { rally: vec![point(7)], ..Extra::default() };
    save_game(c, 1);
    c.state_mut().extra = Extra::default();
    b.set_owner(c, 2);
    (0..4).for_each(|clan| Storage::at(clan).set_capacity(c, 100));
    load_game(c, 1);
    for _ in 0..3 {
        rally::step(c);
    }
    assert_eq!((b.owner(c), rally::of(c, 7), c.state().extra.rally.clone()), (200, None, vec![point(7)]));
    b.set_owner(c, 1);
    rally::step(c);
    assert_eq!(rally::of(c, 7), Some(point(7)));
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
