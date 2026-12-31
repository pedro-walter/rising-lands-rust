use super::*;
use crate::frontend::Frontend;
use crate::look::tests::{draw, holds, looks, made};
use crate::options::Prefs;
use rl_game::layout::misc::SELECTION_BYTE;
use rl_game::layout::players::PLAYERS_PTR;
use rl_hybrid::core::{rd32, wr_bytes};
use rl_hybrid::dplay::{Event, Network, Objects, SessionInfo};
use rl_hybrid::testing::{Idle, com_core};
use rl_platform::{Input, InputTracker, MouseButton, Window};
use std::cell::RefCell;
use std::rc::Rc;

/// The ids of the players of clans 0 to 2: this copy plays clan 1.
const IDS: [u32; 3] = [11, 12, 13];
const OWN: u32 = IDS[1];

#[derive(Clone, Default)]
struct Line3(Rc<RefCell<State>>);

#[derive(Default)]
struct State {
    away: bool,
    events: VecDeque<Event>,
    sent: Vec<Vec<u8>>,
}

impl Network for Line3 {
    fn sessions(&self) -> Vec<SessionInfo> {
        Vec::new()
    }
    fn players(&self) -> Vec<(u32, String, bool)> {
        let all = IDS.map(|id| (id, "player.RISING".to_string(), id == OWN));
        if self.0.borrow().away { Vec::new() } else { all.into() }
    }
    fn next_event(&self) -> Option<Event> {
        self.0.borrow_mut().events.pop_front()
    }
    fn send_chat(&self, text: &[u8]) {
        self.0.borrow_mut().sent.push(text.to_vec());
    }
}

impl Line3 {
    fn sent(&self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.0.borrow_mut().sent)
    }

    fn arrives(&self, core: &mut Core, from: u32, text: &[u8]) {
        self.0.borrow_mut().events.push_back(Event::Chat { from, text: text.to_vec() });
        core.com.dplay.pump();
    }
}

/// A copy in a network game of three, on the game's screen.
fn playing() -> (Core, Line3) {
    let mut c = com_core();
    let net = Line3::default();
    c.com.dplay = Objects::new(net.clone());
    c.netsync.enabled = true;
    c.player_features = true;
    SELECTION_BYTE.set(&mut c, 1);
    SCREEN_ID.set(&mut c, GAME);
    VIEW_H.set(&mut c, 17);
    let table = c.alloc(5 * 0x14);
    c.with_memory(|c| {
        PLAYERS_PTR.set(c, table);
        for (clan, id) in IDS.into_iter().enumerate() {
            players::change_in_memory(c, clan as u32, |p| (p.net_id, p.controller) = (id, CONTROLLER_HUMAN));
        }
        players::change_in_memory(c, 3, |p| (p.net_id, p.controller) = (0, 0));
    });
    (c, net)
}

fn texts(c: &Chat, now: Instant) -> Vec<String> {
    let say = |l: &Line| l.who.as_ref().map_or(l.text.clone(), |(n, clan)| format!("{n}/{clan}: {}", l.text));
    c.shown(now).map(say).collect()
}

/// A chat whose hint has gone, and the time then.
fn started(core: &mut Core) -> (Chat, Instant) {
    let t = Instant::now();
    let mut chat = Chat::default();
    chat.tick(core, t);
    (chat, t + SHOWN)
}

/// The window's side of a copy: what is pressed goes through the front end to the game.
struct Rig {
    fe: Frontend,
    m: Idle,
    net: Line3,
    win: Window,
    tr: InputTracker,
}

impl Rig {
    fn new() -> Rig {
        let (core, net) = playing();
        let fe = Frontend::new(Default::default(), Prefs::default());
        let mut r = Rig { fe, m: Idle::new(core), net, win: Window::default(), tr: InputTracker::default() };
        r.tick();
        r
    }

    fn tick(&mut self) -> Input {
        let input = self.tr.finish_tick();
        self.fe.filter(&mut self.m, &input, &mut self.win)
    }

    /// Presses `key`, which types `text`, and lets it go in the next tick; what the game got of both.
    fn press(&mut self, key: Key, text: &str) -> [Input; 2] {
        self.tr.push_key(key, true, false);
        self.tr.push_text(text);
        let down = self.tick();
        self.tr.push_key(key, false, false);
        [down, self.tick()]
    }

    fn write(&mut self, text: &str) {
        self.tr.push_text(text);
        assert_eq!(self.tick().text, "");
    }
}

fn silent(inputs: &[Input]) {
    for i in inputs {
        let keys: Vec<usize> = (0..256).filter(|&k| i.keys[k]).collect();
        assert_eq!((keys, i.key_events.len(), i.text.as_str()), (vec![], 0, ""));
    }
}

#[test]
fn what_is_typed_goes_to_the_others_and_not_to_the_game() {
    let mut r = Rig::new();
    silent(&r.press(KEY, "t"));
    // Every key that means something to the game or to the front end, and the letters they type.
    let shortcuts = [
        (Key::E, "e"),
        (Key::X, "x"),
        // A rally point is chosen by it (P6-85).
        (Key::R, "r"),
        (Key::Digit1, "1"),
        (Key::Space, " "),
        (Key::LShift, ""),
        (Key::LCtrl, ""),
        (Key::LAlt, ""),
        (Key::Delete, ""),
        (Key::Left, ""),
        (Key::F1, ""),
        (Key::F3, ""),
        (Key::F10, ""),
        (Key::F11, ""),
        (Key::Backquote, "'"),
        (Key::NumpadSubtract, "-"),
        (Key::T, "t"),
    ];
    for (key, text) in shortcuts {
        silent(&r.press(key, text));
    }
    assert!(!r.fe.choosing() && r.m.core.speed == 1.0, "no options, no other speed");
    assert_eq!(r.net.sent(), Vec::<Vec<u8>>::new(), "not before Enter");
    silent(&r.press(Key::Enter, "\r"));
    assert_eq!(r.net.sent(), [b"exr1 '-t"]);
    // The keys are the game's again, Enter too.
    let [down, up] = r.press(Key::Enter, "");
    assert!(down.keys[0x0d] && down.key_events.len() == 1 && up.key_events.len() == 1);
    assert_eq!(r.press(Key::E, "e")[0].text, "e");
    assert_eq!(r.net.sent(), Vec::<Vec<u8>>::new());
}

#[test]
fn a_key_that_opens_or_closes_the_line_stays_hidden_until_it_is_let_go() {
    let mut r = Rig::new();
    let hold = |r: &mut Rig, key, text: &str| {
        for i in 0..5 {
            r.tr.push_key(key, true, i > 0);
            r.tr.push_text(text);
            silent(&[r.tick()]);
        }
        r.tr.push_key(key, false, false);
        silent(&[r.tick()]);
    };
    // Held, the key that opens types nothing.
    hold(&mut r, KEY, "t");
    r.write("a");
    hold(&mut r, Key::Enter, "\r");
    assert_eq!(r.net.sent(), [b"a"]);
    r.press(KEY, "t");
    r.write("b");
    // Escape is no way to the game's menu then.
    hold(&mut r, Key::Escape, "\u{1b}");
    assert_eq!(r.net.sent(), Vec::<Vec<u8>>::new());
    assert!(r.press(Key::Escape, "")[0].keys[0x1b]);
}

#[test]
fn the_mouse_and_a_key_from_before_are_the_games() {
    let mut r = Rig::new();
    r.tr.push_key(Key::LShift, true, false);
    assert_eq!(r.tick().key_events.len(), 1);
    r.press(KEY, "T");
    r.tr.push_mouse_move(300, 200);
    r.tr.push_mouse_button(MouseButton::Left, true, 300, 200, Duration::ZERO, false);
    let i = r.tick();
    assert!(i.mouse_moved && i.mouse_buttons[0] && i.keys[1] && i.mouse_events.len() == 1);
    // The game learns that it is up.
    r.tr.push_key(Key::LShift, false, false);
    let i = r.tick();
    assert!(!i.keys[0x10] && i.key_events.len() == 1 && !i.key_events[0].down);
}

#[test]
fn the_line_opens_only_in_a_network_game_of_a_player_on_its_screen() {
    let opens = |change: fn(&mut Core, &Line3)| {
        let mut r = Rig::new();
        let net = r.net.clone();
        change(&mut r.m.core, &net);
        r.tick();
        let [down, _] = r.press(KEY, "t");
        let open = down.text.is_empty();
        assert_eq!(open, !down.keys[usize::from(b'T')], "the game gets the key, or the line opens");
        open
    };
    assert!(opens(|_, _| ()));
    assert!(!opens(|c, _| c.player_features = false));
    assert!(!opens(|c, _| c.netsync.enabled = false));
    assert!(!opens(|c, _| SELECTION_BYTE.set(c, 0)));
    assert!(!opens(|c, _| SCREEN_ID.set(c, GAME_MENU)));
    assert!(!opens(|c, _| SCREEN_ID.set(c, 6)));
    assert!(!opens(|_, net| net.0.borrow_mut().away = true));
    // With Ctrl or Alt it is another key.
    let mut r = Rig::new();
    r.tr.push_key(Key::LCtrl, true, false);
    assert!(r.press(KEY, "")[0].keys[usize::from(b'T')]);
}

#[test]
fn the_line_closes_with_the_games_screen_and_what_was_said_goes_with_the_game() {
    let (mut core, net) = playing();
    let (mut chat, t) = started(&mut core);
    net.arrives(&mut core, IDS[0], b"ola");
    chat.tick(&mut core, t);
    assert!(chat.open(&core));
    SCREEN_ID.set(&mut core, GAME_MENU);
    chat.tick(&mut core, t);
    assert!(!chat.typing() && chat.visible(t), "the menu of the game shows the lines still");
    SCREEN_ID.set(&mut core, 0x17);
    chat.tick(&mut core, t);
    assert!(!chat.visible(t), "nothing over a screen of its own");
    SCREEN_ID.set(&mut core, GAME);
    chat.tick(&mut core, t);
    assert_eq!(texts(&chat, t), ["Jogador 1/0: ola"]);
    // The session is over; a new one begins without the old one's lines, with the hint again.
    net.arrives(&mut core, IDS[0], b"tarde demais");
    net.0.borrow_mut().away = true;
    chat.tick(&mut core, t);
    assert!(!chat.visible(t) && !chat.open(&core));
    net.0.borrow_mut().away = false;
    chat.tick(&mut core, t);
    assert_eq!(texts(&chat, t), [HINT]);
}

#[test]
fn a_message_shows_for_a_while_and_again_while_the_line_is_open() {
    let (mut core, net) = playing();
    let t0 = Instant::now();
    let mut chat = Chat::default();
    chat.tick(&mut core, t0);
    assert_eq!(texts(&chat, t0), [HINT], "how to write, once");
    net.arrives(&mut core, IDS[2], b"dou 2 pedras");
    chat.tick(&mut core, t0 + Duration::from_secs(1));
    let late = t0 + SHOWN;
    assert_eq!(texts(&chat, late), ["Jogador 3/2: dou 2 pedras"]);
    assert!(!chat.visible(late + Duration::from_secs(1)));
    let late = t0 + Duration::from_secs(600);
    assert!(chat.open(&core));
    assert_eq!(texts(&chat, late).len(), 2);
    // The last few alone are kept.
    for i in 0..KEPT {
        chat.add(None, i.to_string(), late);
    }
    assert_eq!(texts(&chat, late), ["0", "1", "2", "3", "4", "5"]);
}

#[test]
fn what_arrives_is_reduced_to_letters_of_the_font() {
    assert_eq!(readable(b"  a\0\n\r\x1b[31mb\x7f\x81\x8d\x8f\x90\x9d\xa0\xadc \t"), "a[31mbc");
    assert_eq!(
        readable("Você não crê: ação, à força? §ü".chars().map(|c| cp1252(c).unwrap()).collect::<Vec<_>>().as_slice()),
        "Você não crê: ação, à força? §ü"
    );
    // All bytes there are: each is a letter the code page has, and comes back as itself.
    let all: String = (0..=255u8)
        .flat_map(|b| readable(&[b'|', b, b'|']).chars().collect::<Vec<_>>())
        .filter(|&c| c != '|')
        .collect();
    // 224 from the space on, less the delete, five without a letter, the euro and two Zs, two blanks and the bar itself.
    assert_eq!(all.chars().count(), 224 - 1 - 5 - 3 - 2 - 1);
    assert!(all.chars().all(|c| !c.is_control() && cp1252(c).and_then(from_cp1252) == Some(c)));
    assert_eq!(readable(&[b'w'; 5000]).len(), LETTERS);
    assert_eq!(readable(b" \x01\x02 "), "");
    // What a console or a format would read is text like any other.
    assert_eq!(readable(b"{} %s %n $(ls) poke 0"), "{} %s %n $(ls) poke 0");
}

#[test]
fn who_wrote_it_is_a_clan_of_the_game_and_never_this_player() {
    let (mut core, net) = playing();
    let (mut chat, t) = started(&mut core);
    // 0 is the id of a clan without a player, 99 nobody's, and nobody else speaks for this one.
    for from in [0, 99, OWN] {
        net.arrives(&mut core, from, b"mentira");
    }
    net.arrives(&mut core, IDS[0], b"\x02\x03");
    net.arrives(&mut core, IDS[0], b"Voc\xea: sim");
    chat.tick(&mut core, t);
    assert_eq!(texts(&chat, t), ["Jogador 1/0: Você: sim"]);
    // One who has left the game writes no more.
    core.with_memory(|c| players::change_in_memory(c, 0, |p| p.controller = 0));
    net.arrives(&mut core, IDS[0], b"ainda aqui");
    chat.tick(&mut core, t);
    assert_eq!(texts(&chat, t).len(), 1);
}

#[test]
fn nobody_floods_the_game() {
    let (mut core, net) = playing();
    let (mut chat, t) = started(&mut core);
    let mut heard = 0;
    for ms in 0..10_000 {
        let now = t + Duration::from_millis(ms);
        net.arrives(&mut core, IDS[0], b"spam");
        let before = chat.lines.len();
        chat.lines.clear();
        chat.tick(&mut core, now);
        heard += chat.lines.len();
        assert!(before <= 1);
    }
    assert_eq!(heard, 8 + 4, "eight at once, then one every two seconds");
    // Another player is still heard.
    net.arrives(&mut core, IDS[2], b"oi");
    chat.tick(&mut core, t + Duration::from_secs(10));
    assert!(texts(&chat, t + Duration::from_secs(10)).contains(&"Jogador 3/2: oi".to_string()));
    // A run that shows no chat keeps few of them.
    for _ in 0..1000 {
        net.arrives(&mut core, IDS[0], b"spam");
    }
    assert!(core.com.dplay.chat.len() <= 32);
    core.player_features = false;
    chat.tick(&mut core, t);
    assert!(core.com.dplay.chat.is_empty());
}

#[test]
fn a_message_too_many_waits_in_the_line() {
    let (mut core, net) = playing();
    let (mut chat, t) = started(&mut core);
    let look = made();
    let say = |chat: &mut Chat, core: &mut Core, now| {
        if !chat.typing() {
            assert!(chat.open(core));
            chat.typed("sim", &look, 800, false, false);
        }
        chat.key(core, Key::Enter, true, now);
        !chat.typing()
    };
    assert!((0..4).all(|_| say(&mut chat, &mut core, t)));
    assert!(!say(&mut chat, &mut core, t), "it stays there");
    assert_eq!(net.sent().len(), 4);
    assert!(say(&mut chat, &mut core, t + Duration::from_secs(2)));
    assert_eq!(net.sent(), [b"sim"]);
    assert_eq!(texts(&chat, t).last().unwrap(), "Você/1: sim");
    // An empty line sends nothing and costs nothing; a held Enter is no second one.
    chat.open(&core);
    chat.typed("  ", &look, 800, false, false);
    chat.key(&mut core, Key::Enter, false, t);
    assert!(chat.typing());
    chat.key(&mut core, Key::Enter, true, t);
    assert!(!chat.typing() && net.sent().is_empty());
}

#[test]
fn the_line_takes_accents_and_no_more_than_it_shows() {
    let (mut core, net) = playing();
    let (mut chat, t) = started(&mut core);
    for look in looks() {
        for w in [640, 800] {
            chat.open(&core);
            chat.typed("Não\u{1b}\n 中 aço!x", &look, w, false, false);
            chat.key(&mut core, Key::Backspace, false, t);
            assert_eq!(chat.field.as_ref().unwrap().text, "Não  aço!");
            for c in ["W", "i"] {
                chat.typed(&c.repeat(300), &look, w, false, false);
                let text = &chat.field.as_ref().unwrap().text;
                assert!(text.chars().count() <= LETTERS && look.width(text, Face::Entry) <= field_text(w));
            }
            chat.key(&mut core, Key::Escape, true, t);
        }
    }
    chat.open(&core);
    chat.typed("Não", &made(), 800, false, false);
    chat.key(&mut core, Key::NumpadEnter, true, t);
    assert_eq!(net.sent(), [b"N\xe3o"], "a byte a letter");
}

#[test]
fn it_is_drawn_beside_the_barter_screen_and_above_the_messages() {
    let (mut core, _) = playing();
    let (mut chat, t) = started(&mut core);
    // The longest there can be, from everybody.
    for i in 0..KEPT {
        chat.add(Some((format!("{PLAYER} 3"), 2)), "W".repeat(LETTERS), t + Duration::from_millis(i as u64));
    }
    chat.open(&core);
    for look in looks() {
        // Two lines of a production queue's row (P6-87) lift it.
        for (w, h, tiles, row) in [(800, 600, 17, 0), (640, 480, 13, 0), (800, 600, 17, 64), (640, 480, 13, 64)] {
            VIEW_H.set(&mut core, tiles);
            core.queue_row = row;
            let rgba = draw(&look, w, h, |pen| chat.draw(pen, &core, t));
            let top = messages_top(&core);
            assert_eq!(top, i32::from(tiles) * 32 - 48 - i32::from(row));
            let drawn: Vec<(i32, i32)> =
                (0..w * h).filter(|i| rgba[i * 4 + 3] != 0).map(|i| ((i % w) as i32, (i / w) as i32)).collect();
            assert!(!drawn.is_empty());
            // Clear of the barter screen (0 to 279), of the messages, and of our notices at the top.
            let ends =
                |f: fn(&(i32, i32)) -> i32| (drawn.iter().map(f).min().unwrap(), drawn.iter().map(f).max().unwrap());
            let (xs, ys) = (ends(|p| p.0), ends(|p| p.1));
            assert!(xs.0 >= 284 && ys.0 > 60 && ys.1 < top, "{w}: {xs:?} {ys:?}");
        }
    }
}

#[test]
fn a_name_has_the_colour_of_its_clan() {
    let (mut core, _) = playing();
    let (mut chat, t) = started(&mut core);
    wr_bytes(&mut core, TINT_COLOURS, &[1, 2, 3, 4]);
    assert_eq!(clan_colour(&core, 2), lit([255; 3]), "no palette yet");
    assert_eq!((lit([80, 0, 0]), lit([0; 3])), ([255, 64, 64], [64; 3]));
    chat.add(Some((SELF.into(), 0)), "a".into(), t);
    let look = made();
    let rgba = draw(&look, 800, 600, |pen| chat.draw(pen, &core, t));
    let name = look.width("Você: ", Face::Entry);
    let (who, said) = (Rect::new(LEFT, 0, name, 600), Rect::new(LEFT + name, 0, 400, 600));
    // The made-up letters are not quite white; tinted with white, they have no colour.
    let (tinted, plain) = ([250, 250, 250, 255], [250, 250, 240, 255]);
    assert!(holds(&rgba, 800, who, tinted) && !holds(&rgba, 800, who, plain));
    assert!(holds(&rgba, 800, said, plain) && !holds(&rgba, 800, said, tinted));
}

#[test]
fn it_leaves_the_games_memory_alone() {
    let mut r = Rig::new();
    let mem = |c: &Core| c.ram.iter().map(|m| rd_bytes(c, m.base(), m.len() as usize)).collect::<Vec<_>>();
    let before = mem(&r.m.core);
    let msgs = r.m.core.msgs.len();
    r.press(KEY, "t");
    r.write("ola");
    r.press(Key::Enter, "");
    let net = r.net.clone();
    net.arrives(&mut r.m.core, IDS[0], b"ola");
    r.tick();
    assert!(r.fe.overlay(&r.m, 800, 600).is_some());
    assert!(mem(&r.m.core) == before);
    assert_eq!((r.m.core.msgs.len(), r.m.core.com.dplay.queue.len(), r.m.core.com.dplay.sync.len()), (msgs, 0, 0));
    assert_eq!(rd32(&r.m.core, SCREEN_ID.addr) as u8, GAME);
}
