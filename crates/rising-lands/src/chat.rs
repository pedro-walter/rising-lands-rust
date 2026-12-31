//! The chat of a network game (P6-84): a line to type in over the game, and what the players wrote, for a while. It is
//! the host's alone: nothing of it is in the game's memory, its commands, its hashes, a save or a recording. The
//! messages have a frame of their own ([`rl_hybrid::chat`]).
//!
//! What another player wrote is not trusted: [`readable`] leaves the letters of the game's font, [`Chat::hear`] the
//! number of messages that a player could have typed, and who wrote it is known by the connection it came on.

use crate::look::{Face, Ink, Look, Pen, Rect};
use crate::{cp1252, from_cp1252};
use rl_game::layout::SCREEN_ID;
use rl_game::layout::map::VIEW_H;
use rl_game::layout::players::CONTROLLER_HUMAN;
use rl_game::layout::sprites::TINT_COLOURS;
use rl_game::layout::video::VIEW_OFFSET_BYTE;
use rl_game::players;
use rl_hybrid::chat::{LETTERS, RECEIVER, Rate, SENDER};
use rl_hybrid::core::{Core, rd_bytes};
use rl_platform::Key;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Opens the line to type in.
pub const KEY: Key = Key::T;
const HINT: &str = "Tecla T: escrever aos outros jogadores";
/// In the empty line.
const HELP: &str = "Enter envia, Esc cancela";
/// Who wrote a line: the player himself, or another one, by the number of his clan.
const SELF: &str = "Você";
const PLAYER: &str = "Jogador";

/// How long a line shows, and how many are kept to show again while the player types.
const SHOWN: Duration = Duration::from_secs(12);
const KEPT: usize = 6;
/// The most rows of all the lines together.
const ROWS: usize = 8;

/// To the right of the barter screen (P6-71), where that opens, up to the frame's edge.
const LEFT: i32 = 290;
const RIGHT_MARGIN: i32 = 8;
/// The height of the line to type in, and what is on each side of its text.
const FIELD_H: i32 = 28;
const FIELD_PAD: i32 = 14;
/// The panel's shadow falls so far below it.
const SHADOW: i32 = 16;
/// How far above the end of the map the game's own messages begin (`rl_game::messages::draw_current`).
const MESSAGES: i32 = 48;

/// The screens the lines show on: the game and its menu.
const GAME: u8 = 0x12;
const GAME_MENU: u8 = 0x10;

/// The text of a message as it may be shown: the letters of the game's font alone.
pub fn readable(bytes: &[u8]) -> String {
    let text: String = bytes.iter().take(LETTERS).filter_map(|&b| from_cp1252(b)).filter(|&c| in_font(c)).collect();
    text.trim().into()
}

/// Whether the game's font has a letter for `c`. It has the same box for these three as for the codes without one.
fn in_font(c: char) -> bool {
    !c.is_control() && !matches!(c, '€' | 'Ž' | 'ž' | '\u{a0}' | '\u{ad}') && cp1252(c).is_some()
}

struct Line {
    /// Who wrote it, and in which clan; none for the hint.
    who: Option<(String, u8)>,
    text: String,
    at: Instant,
}

struct Field {
    text: String,
    /// The key that opened it is still down: what it types is not meant.
    opening: bool,
}

pub struct Chat {
    lines: VecDeque<Line>,
    field: Option<Field>,
    /// A network game is played, in a player's run.
    playing: bool,
    /// Its own screen shows.
    in_view: bool,
    /// The hint of this game was shown.
    told: bool,
    mine: Rate,
    /// By clan.
    theirs: [Rate; 4],
}

impl Default for Chat {
    fn default() -> Chat {
        Chat {
            lines: VecDeque::new(),
            field: None,
            playing: false,
            in_view: false,
            told: false,
            mine: Rate::new(SENDER, Instant::now()),
            theirs: [Rate::new(RECEIVER, Instant::now()); 4],
        }
    }
}

impl Chat {
    /// Every tick: takes what the others wrote, and closes the line when its game is no longer on the screen.
    pub fn tick(&mut self, core: &mut Core, now: Instant) {
        let on = core.player_features && rl_hybrid::netsync::network_game(core);
        if !on {
            core.com.dplay.chat.clear();
            if self.playing {
                // What was said is of that game; the rate goes on, so that nobody gets a new one by coming again.
                (self.lines, self.field, self.told) = (VecDeque::new(), None, false);
                (self.playing, self.in_view) = (false, false);
            }
            return;
        }
        self.playing = true;
        let screen = SCREEN_ID.get(core);
        self.in_view = matches!(screen, GAME | GAME_MENU);
        if screen != GAME {
            self.field = None;
        } else if !std::mem::replace(&mut self.told, true) {
            self.add(None, HINT.into(), now);
        }
        while let Some((from, text)) = core.com.dplay.chat.pop_front() {
            // Nobody else speaks for this player, and who plays no clan is not in the game.
            let clan = own_id(core).filter(|&own| own != from).and_then(|_| clan_of(core, from));
            if let Some((clan, text)) = clan.and_then(|clan| Some((clan, self.hear(clan, &text, now)?))) {
                let name = format!("{PLAYER} {}", clan + 1);
                note(core, &name, &text);
                self.add(Some((name, clan)), text, now);
            }
        }
    }

    /// The text of a message to show; none if there is nothing to read in it or its sender writes too much.
    fn hear(&mut self, clan: u8, text: &[u8], now: Instant) -> Option<String> {
        self.theirs[usize::from(clan)].take(now).then(|| readable(text)).filter(|t| !t.is_empty())
    }

    fn add(&mut self, who: Option<(String, u8)>, text: String, now: Instant) {
        if self.lines.len() == KEPT {
            self.lines.pop_front();
        }
        self.lines.push_back(Line { who, text, at: now });
    }

    /// The line to type in is open: the keys are its own.
    pub fn typing(&self) -> bool {
        self.field.is_some()
    }

    /// Opens it, if the game is on the screen.
    pub fn open(&mut self, core: &Core) -> bool {
        let can = self.playing && SCREEN_ID.get(core) == GAME;
        if can {
            self.field = Some(Field { text: String::new(), opening: true });
        }
        can
    }

    /// What was typed in this tick, in a frame `w` wide: as much of it as the line can show. `held`: the key that
    /// opened it is down; `again`: it has repeated.
    pub fn typed(&mut self, text: &str, look: &Look, w: usize, held: bool, again: bool) {
        let Some(f) = self.field.as_mut() else { return };
        f.opening &= held;
        if f.opening && again {
            return;
        }
        for c in text.chars().filter(|&c| in_font(c)) {
            f.text.push(c);
            if f.text.chars().count() > LETTERS || look.width(&f.text, Face::Entry) > field_text(w) {
                f.text.pop();
                break;
            }
        }
    }

    /// A key pressed while it is open; `press`: not a repeat.
    pub fn key(&mut self, core: &mut Core, key: Key, press: bool, now: Instant) {
        let Some(f) = self.field.as_mut() else { return };
        match key {
            Key::Backspace => {
                f.text.pop();
            }
            Key::Escape => self.field = None,
            Key::Enter | Key::NumpadEnter if press => {
                let bytes: Vec<u8> = f.text.trim().chars().filter_map(cp1252).collect();
                let text = readable(&bytes);
                // Too many at once: it stays there, to be sent a moment later.
                if !text.is_empty() && !self.mine.take(now) {
                    return;
                }
                self.field = None;
                if !text.is_empty() {
                    core.com.dplay.net.send_chat(&bytes);
                    let clan = own_id(core).and_then(|id| clan_of(core, id)).unwrap_or(0);
                    note(core, SELF, &text);
                    self.add(Some((SELF.into(), clan)), text, now);
                }
            }
            _ => {}
        }
    }

    /// The lines that show now.
    fn shown(&self, now: Instant) -> impl DoubleEndedIterator<Item = &Line> {
        let all = self.field.is_some();
        self.lines.iter().filter(move |l| self.in_view && (all || now.saturating_duration_since(l.at) < SHOWN))
    }

    /// Whether there is anything to draw.
    pub fn visible(&self, now: Instant) -> bool {
        self.field.is_some() || self.shown(now).next().is_some()
    }

    /// Draws the line to type in above the game's own messages, and what was written above it, the newest last.
    pub fn draw(&self, pen: &mut Pen, core: &Core, now: Instant) {
        let (left, wide) = place(pen.w);
        let field = Rect::new(left, messages_top(core) - FIELD_H - SHADOW, wide, FIELD_H);
        if let Some(f) = &self.field {
            pen.panel(field);
            pen.carve(Rect::new(field.x + 5, field.y + 4, field.w - 10, field.h - 8));
            let (x, y) = (field.x + FIELD_PAD, field.y + 6);
            if f.text.is_empty() {
                let after = pen.look.width("_ ", Face::Entry);
                pen.text(x + after, y, HELP, Face::Note, Ink::Dim);
            }
            pen.text(x, y, &format!("{}_", f.text), Face::Entry, Ink::Plain);
        }
        let line = pen.look.line(Face::Entry) + 2;
        let mut y = field.y - 4;
        let mut rows = ROWS;
        for l in self.shown(now).rev() {
            let who = l.who.as_ref().map(|(name, clan)| (format!("{name}: "), *clan));
            let indent = who.as_ref().map_or(0, |(name, _)| pen.look.width(name, Face::Entry));
            let texts = pen.look.wrap(&l.text, Face::Entry, wide - indent);
            if texts.len() > rows {
                break;
            }
            rows -= texts.len();
            y -= line * texts.len() as i32;
            if let Some((name, clan)) = who {
                pen.text(left, y, &name, Face::Entry, Ink::Tint(clan_colour(core, clan)));
            }
            for (i, t) in texts.iter().enumerate() {
                pen.text(left + indent, y + line * i as i32, t, Face::Entry, Ink::Plain);
            }
        }
    }
}

/// In a pair of the test harness (`RL_MP_TRACE`): a line of the log for each message, for it to look at.
fn note(core: &Core, who: &str, text: &str) {
    if core.mp_trace.is_some() {
        eprintln!("[chat] {who}: {text}");
    }
}

/// The left end and the width of the chat in a frame `w` wide.
fn place(w: usize) -> (i32, i32) {
    (LEFT, (w as i32 - LEFT - RIGHT_MARGIN).max(100))
}

/// How wide the text in the line to type in may be, with the mark after it.
fn field_text(w: usize) -> i32 {
    place(w).1 - 2 * FIELD_PAD - 8
}

/// Where the game's messages begin: the map may have a border around it, and the row of a production queue below.
fn messages_top(core: &Core) -> i32 {
    let border = i32::from(VIEW_OFFSET_BYTE.get(core) as i8);
    (i32::from(VIEW_H.get(core)) - border) * 32 - MESSAGES - i32::from(core.queue_row)
}

/// The id of the player of this copy.
fn own_id(core: &Core) -> Option<u32> {
    core.com.dplay.net.players().iter().find(|p| p.2).map(|p| p.0)
}

/// The clan that player `id` plays in this game.
fn clan_of(core: &mut Core, id: u32) -> Option<u8> {
    let plays = |c: &Core, clan| {
        let p = players::in_memory(c, clan);
        p.controller == CONTROLLER_HUMAN && p.net_id == id
    };
    core.with_memory(|c| (0..4u8).find(|&clan| plays(c, clan.into())))
}

/// The colour the game gives a clan, light enough to be read.
fn clan_colour(core: &Core, clan: u8) -> [u8; 3] {
    let index = rd_bytes(core, TINT_COLOURS + u32::from(clan & 3), 1)[0] as usize;
    let palette = core.com.ddraw.screen().and_then(|(_, p)| p);
    let c = palette.map_or([255; 3], |p| [p[index * 4], p[index * 4 + 1], p[index * 4 + 2]]);
    lit(c)
}

/// `c` as bright as it can be, and a little paler.
fn lit(c: [u8; 3]) -> [u8; 3] {
    let most = u32::from(c.into_iter().max().unwrap_or(0).max(1));
    c.map(|v| (u32::from(v) * 255 / most * 3 / 4 + 64).min(255) as u8)
}

#[cfg(test)]
#[path = "chat_tests.rs"]
mod tests;
