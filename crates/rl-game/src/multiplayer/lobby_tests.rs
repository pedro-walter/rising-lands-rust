//! The lobby's messages, hosting, joining and the cursor list.

use super::fake_net::Fake;
use super::screen::*;
use crate::layout::multiplayer::*;
use crate::layout::players::{PLAYERS_PTR, player};
use crate::layout::units::LIST_OWNER;
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};
use rl_host::dplay::{Event, SessionInfo};

const LOBBY_MESSAGE: u32 = 0x4e3acc;
const MESSAGE_IDS: u32 = 0x4e3aec;
const MESSAGE_END: u32 = 0x4e3b0c;
const LOBBY_ID_TABLE: u32 = 0x4e3aac;
const HOST_PREFIX: u32 = 0x494ae5;
const TITLE_TEXT: u32 = 0x4e03a0;
const SESSION_TABLE: u32 = 0x4e3280;
const CURSOR_SESSION: u32 = 0x4e5911;

fn game(net: &Fake) -> FlatBackend {
    let mut b = FlatBackend::default();
    b.dplay = net.objects();
    let mut ctx = b.ctx();
    DPLAY_OBJECT.set(&mut ctx, 1);
    PLAYERS_PTR.set(&mut ctx, 0x61_0000);
    b
}

fn text(c: &mut Ctx, at: u32, s: &str) {
    for (i, b) in (0..).zip(s.bytes().chain([0])) {
        c.wr8(at + i, b);
    }
}

fn string(c: &mut Ctx, at: u32) -> String {
    let bytes: Vec<u8> = (0..).map(|i| c.rd8(at + i)).take_while(|&b| b != 0).collect();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn mode_six_sends_the_lobby_ids_to_everyone() {
    let net = Fake::default();
    let mut b = game(&net);
    let mut c = b.ctx();
    LOBBY_COUNT.set(&mut c, 3);
    for i in 0..4 {
        c.wr32(LOBBY_ID_TABLE + i * 4, 0x100 + i);
        c.wr32(MESSAGE_IDS + i * 4, 0xffff_ffff);
    }
    c.wr32(MESSAGE_END, 0xffff_ffff);
    text(&mut c, LOBBY_MESSAGE, "Host");
    sync_lobby(&mut c, 6, 0);
    let ids = [0, 1, 2, 3].map(|i| c.rd32(MESSAGE_IDS + i * 4));
    assert_eq!((ids, c.rd32(MESSAGE_END)), ([0x100, 0x101, 0x102, 0], 0));
    let sent = net.0.borrow().sent.clone();
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].0, sent[0].1.len()), (0, 0x48));
    assert_eq!(&sent[0].1[..5], b"Host\0");
    assert_eq!(sent[0].1[0x20..0x24], 0x100u32.to_le_bytes());
}

#[test]
fn mode_seven_keeps_a_message_of_the_lobbys_size() {
    let net = Fake::default();
    let mut b = game(&net);
    let mut c = b.ctx();
    REMOTE_COUNT.set(&mut c, 1);
    REMOTE_IDS.set(&mut c, 0, 5);
    REMOTE_HANDLES.set(&mut c, 0, 0x50);
    let data = |n: usize, v: u8| Some(Event::Data { from: 0x50, to: 0, data: vec![v; n] });
    net.0.borrow_mut().events = [data(0x44, 1), None, data(0x48, 2), None].into();
    text(&mut c, LOBBY_MESSAGE, "old");
    sync_lobby(&mut c, 7, 0);
    assert_eq!(string(&mut c, LOBBY_MESSAGE), "old");
    sync_lobby(&mut c, 7, 0);
    assert_eq!((c.rd8(LOBBY_MESSAGE), c.rd8(LOBBY_MESSAGE + 0x47), c.rd8(LOBBY_MESSAGE + 0x48)), (2, 2, 0));
    // Nothing arrives: the message stays. No other mode touches it either.
    sync_lobby(&mut c, 7, 0);
    sync_lobby(&mut c, 5, 0);
    assert_eq!(c.rd8(LOBBY_MESSAGE), 2);
    assert!(net.0.borrow().sent.is_empty());
}

#[test]
fn hosting_makes_the_player_clan_zero_and_greets_with_its_name() {
    let net = Fake::default();
    let mut b = game(&net);
    let mut c = b.ctx();
    text(&mut c, TITLE_TEXT, "Title");
    text(&mut c, HOST_PREFIX, "Host: ");
    LIST_CURSOR.set(&mut c, 2);
    text(&mut c, CURSOR_NAMES + 0x200, "Ann");
    LIST_OWNER.set(&mut c, 3);
    for clan in 0..4 {
        player(&c, clan).set_controller(&mut c, 2);
    }
    // Neither the session nor the player can be made.
    assert_eq!(host_game(&mut c), 0);
    net.0.borrow_mut().host = true;
    assert_eq!(host_game(&mut c), 0);
    assert_eq!(LIST_OWNER.get(&c), 3);
    net.0.borrow_mut().player = true;
    assert_eq!(host_game(&mut c), 1);
    assert_eq!(LIST_OWNER.get(&c), 0);
    assert_eq!([0, 1, 2, 3].map(|k| player(&c, k).controller(&c)), [1, 0, 0, 0]);
    assert_eq!(string(&mut c, LOBBY_MESSAGE), "Host: Ann");
}

#[test]
fn joining_takes_the_session_of_the_cursor() {
    let net = Fake::default();
    let mut b = game(&net);
    let mut c = b.ctx();
    let session = |n: u8| SessionInfo { guid: [n; 16], name: format!("s{n}"), ..Default::default() };
    net.0.borrow_mut().sessions = vec![session(1), session(2)];
    for i in 0..4 {
        c.wr32(SESSION_GUIDS + i * 4, 0x0101_0101);
        c.wr32(SESSION_GUIDS + 0x10 + i * 4, 0x0202_0202);
    }
    text(&mut c, TITLE_TEXT, "me");
    text(&mut c, SESSION_TABLE + 0x1a8, "second");
    // The index is the top byte of the dword at the cursor's place: 1.
    LIST_CURSOR.set(&mut c, 2);
    c.wr32(CURSOR_SESSION + 2, 0x0100_0000);
    assert_eq!(join_game(&mut c), 0);
    assert_eq!(net.0.borrow().joined, ["s2"]);
    net.0.borrow_mut().join = true;
    assert_eq!(join_game(&mut c), 0, "no player");
    net.0.borrow_mut().player = true;
    assert_eq!(join_game(&mut c), 1);
    assert_eq!(string(&mut c, SESSION_BLOCK), "second");
}

#[test]
fn the_saves_of_network_games_are_listed_and_sorted() {
    let dir = std::env::temp_dir().join(format!("rl-lobby-saves-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("net")).unwrap();
    for name in ["b.net", "c.net", "a.net", "skip.sav"] {
        std::fs::write(dir.join("net").join(name), b"x").unwrap();
    }
    let mut b = FlatBackend::default().with_files(&dir);
    let mut c = b.ctx();
    text(&mut c, GAME_DIR, "C:");
    text(&mut c, 0x494a3c, "\\net\\*.net");
    LIST_LIMIT.set(&mut c, 9);
    scan_saves_and_sessions(&mut c, 6);
    assert_eq!(LIST_LIMIT.get(&c), 3);
    let names: Vec<String> = (0..3).map(|i| string(&mut c, CURSOR_NAMES + i * 0x100)).collect();
    assert_eq!(names, ["a.net", "b.net", "c.net"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_list_is_sorted_and_its_order_follows() {
    let mut b = FlatBackend::default();
    let mut c = b.ctx();
    for (i, name) in (0..).zip(["delta", "alpha", "charlie", "bravo", "aaa"]) {
        text(&mut c, CURSOR_NAMES + i * 0x100, name);
        c.wr8(CURSOR_ORDER + i, 10 + i as u8);
    }
    // The fifth entry is past the limit and stays.
    LIST_LIMIT.set(&mut c, 4);
    scan_saves_and_sessions(&mut c, 0);
    let names: Vec<String> = (0..5).map(|i| string(&mut c, CURSOR_NAMES + i * 0x100)).collect();
    assert_eq!(names, ["alpha", "bravo", "charlie", "delta", "aaa"]);
    assert_eq!((0..5).map(|i| c.rd8(CURSOR_ORDER + i)).collect::<Vec<_>>(), [11, 13, 12, 10, 14]);
}
