//! Fix C55 (`docs/FIXES.md`, `batches/P6-78.md`): in a network game under `fixed` a player's commands are sent ahead.
//!
//! A *turn* is one pass of the game screen, counted alike by every peer. Each player has one record a turn; what he orders
//! in turn t goes out at once and is run in turn t + N by every peer, his own too. A peer waits only for the records of
//! the turn it is about to run. The original sends each record in its turn and waits for those before it
//! ([`super::commands::await_records`]).
//!
//! The game is the same whatever N each peer uses, as a record says which turn it is for. N is the host's choice: its
//! record of turn t carries the N that holds on every peer from turn t + 1.

use super::commands::SESSION_COPY;
use super::{GATE_WORD, clan_of_net_id, copy_session, session};
use crate::layout::misc::SELECTION_BYTE;
use crate::layout::multiplayer::{
    DPLAY_OBJECT, LOCAL_PLAYER_ID, RECORD_RECEIVED, REMOTE_COUNT, REMOTE_HANDLES, REMOTE_IDS,
};
use crate::layout::players::CONTROLLER_HUMAN;
use crate::layout::sprites::RECORD_PTRS;
use crate::layout::units::LIST_OWNER;
use crate::port::{Ctx, Mem};
use crate::rules::Fix;
use crate::{players, screen};
use std::collections::VecDeque;
use std::time::Duration;

/// The most turns that commands are sent ahead.
pub const MOST: u8 = 30;
/// How long one look for a message waits.
const WAIT: Duration = Duration::from_millis(5);
/// The start of a message with records. With its size (10 bytes and 13 a record) it is neither the original's record (16
/// bytes) nor the lobby's message (72).
const MARK: [u8; 4] = *b"RLA2";
const HEAD: usize = 10;
/// In place of N, from a player who is not the host.
const NOT_HOST: u8 = 0xff;
/// The menu that Escape opens, on the player's machine alone.
const MENU: u16 = 0xd;

/// What a player orders in a turn: the command and its four words, and the gate he clicked.
pub type Order = [u16; 6];
const BLANK: Order = [0; 6];
/// The bytes of an [`Order`] in a message, with its age behind it.
const ORDER_SIZE: usize = 13;

/// A player's record for a turn, and N if he is the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    order: Order,
    /// How many turns before its own the order was given (fix C57).
    age: u8,
    delay: Option<u8>,
}

/// One peer's view of the exchange.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ahead {
    /// A network game is being played this way ([`Ahead::begin`]).
    on: bool,
    /// The turn that is run next.
    turn: u32,
    /// The turn that our next record is for.
    next: u32,
    /// N, as it holds in [`Ahead::turn`].
    delay: u8,
    /// The host: the N it asks for.
    wanted: Option<u8>,
    /// Orders that have not been sent, with the turn they were given in: there was no record for them yet.
    waiting: VecDeque<(Order, u32)>,
    /// The records of each clan, from that of [`Ahead::turn`] on.
    records: [VecDeque<Entry>; 4],
    /// The players who have left (their handle), until their records are run.
    left: [Option<u32>; 4],
    /// The turn in which the order of each clan that is run now was given (fix C57).
    clicked: [u32; 4],
    /// This turn's orders have not been put into the record blocks yet.
    open: bool,
    /// The session is over: what came before is still run, nothing more will come.
    lost: bool,
    /// Our orders given and run so far, for the figures of the log.
    pub given: u32,
    pub run: u32,
}

impl Ahead {
    /// A network game starts: `delay` turns ahead, changed only by the host.
    pub fn begin(&mut self, host: bool, delay: u8) {
        let delay = delay.min(MOST);
        *self = Ahead { on: true, delay, wanted: host.then_some(delay), ..Ahead::default() };
    }

    /// The network game is over: nothing of it is left.
    pub fn end(&mut self) {
        *self = Ahead::default();
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Whether the session is lost, and only what came before is still played.
    pub fn is_lost(&self) -> bool {
        self.lost
    }

    /// N now.
    pub fn delay(&self) -> u8 {
        self.delay
    }

    /// The host asks for another N, which holds after the next record it sends is run.
    pub fn ask(&mut self, delay: u8) {
        if let Some(w) = &mut self.wanted {
            *w = delay.min(MOST);
        }
    }

    /// How many turns past the one now run a peer can be, before it needs a record that is not sent yet.
    pub fn sent_ahead(&self) -> u32 {
        self.next.saturating_sub(self.turn)
    }

    /// A turn begins: the computer clans and the player give their orders.
    pub fn open(&mut self) {
        self.open = true;
    }

    /// The turn in which the order of `clan` that is run now was given.
    pub(super) fn clicked(&self, clan: u8) -> u32 {
        self.clicked.get(clan as usize).copied().unwrap_or(self.turn)
    }

    /// The first turn whose player can have seen what is made now.
    pub(super) fn next_click(&self) -> u32 {
        self.turn + self.open as u32
    }

    /// Takes the order of this turn and answers the message to send, if any: a record for every turn up to N from now
    /// that has none yet. Blank ones go first, so that an order is not run before its turn. They are put with `clan`'s
    /// own as well.
    fn give(&mut self, clan: u8, order: Order) -> Option<Vec<u8>> {
        if order != BLANK {
            self.waiting.push_back((order, self.turn));
            self.given += 1;
        }
        let first = self.next;
        let count = (self.turn + self.delay as u32 + 1).saturating_sub(first) as usize;
        if count == 0 {
            return None;
        }
        let blanks = count - self.waiting.len().min(count);
        let mut m = MARK.to_vec();
        m.extend([self.wanted.unwrap_or(NOT_HOST), count as u8]);
        m.extend(first.to_le_bytes());
        for (i, turn) in (0..count).zip(first..) {
            let (order, given) = if i < blanks { None } else { self.waiting.pop_front() }.unwrap_or((BLANK, turn));
            let age = (turn - given).min(0xff) as u8;
            self.records[clan as usize].push_back(Entry { order, age, delay: self.wanted });
            order.iter().for_each(|w| m.extend(w.to_le_bytes()));
            m.push(age);
        }
        self.next += count as u32;
        Some(m)
    }

    /// Takes a message from the player of `clan`. One that is no such message, or is for turns gone by, changes nothing.
    fn take(&mut self, clan: u8, message: &[u8]) {
        let Some((first, delay, orders)) = read(message) else { return };
        let records = &mut self.records[clan as usize];
        for (turn, (order, age)) in (first..).zip(orders) {
            if turn == self.turn + records.len() as u32 {
                records.push_back(Entry { order, age, delay });
            }
        }
    }

    /// Whether every one of `clans` has a record for this turn, or has left.
    fn ready(&self, clans: &[u8]) -> bool {
        clans.iter().all(|&c| !self.records[c as usize].is_empty() || self.left[c as usize].is_some())
    }

    /// Whether nothing is left to be played after the session was lost: some player's record for this turn never came, or
    /// nobody else is in the game.
    fn over(&self, clans: &[u8]) -> bool {
        self.lost && (clans.len() < 2 || clans.iter().any(|&c| self.records[c as usize].is_empty()))
    }

    /// Ends the turn: the order of each of `clans`, `None` for one who has left and has no more records.
    fn turn_over(&mut self, own: u8, clans: &[u8]) -> Vec<(u8, Option<Order>)> {
        let turn = self.turn;
        self.turn += 1;
        self.open = false;
        let mut orders = Vec::new();
        for &clan in clans {
            let entry = self.records[clan as usize].pop_front();
            if let Some(delay) = entry.and_then(|e| e.delay) {
                self.delay = delay;
            }
            if clan == own && entry.is_some_and(|e| e.order != BLANK) {
                self.run += 1;
            }
            self.clicked[clan as usize] = turn.saturating_sub(entry.map_or(0, |e| e.age as u32));
            orders.push((clan, entry.map(|e| e.order)));
        }
        orders
    }
}

/// An order and its age, as in a message.
type Aged = (Order, u8);

/// The first turn, N and the orders of a message with their ages.
fn read(m: &[u8]) -> Option<(u32, Option<u8>, Vec<Aged>)> {
    let (head, orders) = m.split_at_checked(HEAD)?;
    if head[..4] != MARK || orders.len() != head[5] as usize * ORDER_SIZE {
        return None;
    }
    let first = u32::from_le_bytes(head[6..10].try_into().ok()?);
    let delay = Some(head[4]).filter(|d| *d != NOT_HOST).map(|d| d.min(MOST));
    let order = |b: &[u8; ORDER_SIZE]| {
        (std::array::from_fn(|i| u16::from_le_bytes([b[i * 2], b[i * 2 + 1]])), b[ORDER_SIZE - 1])
    };
    Some((first, delay, orders.as_chunks().0.iter().map(order).collect()))
}

/// Whether this is a network game whose commands are sent ahead.
pub fn on(ctx: &Ctx) -> bool {
    ctx.rules().has(Fix::C55) && ctx.state().ahead.on && SELECTION_BYTE.get(ctx) != 0
}

/// The words of a clan's record block that make an [`Order`].
fn places(ctx: &Ctx, clan: u8) -> [u32; 6] {
    let block = ctx.rd32(RECORD_PTRS + clan as u32 * 4);
    [0, 2, 4, 6, 8, GATE_WORD].map(|at| block + at)
}

fn put_order(ctx: &mut Ctx, clan: u8, order: Order) {
    for (at, word) in places(ctx, clan).into_iter().zip(order) {
        ctx.wr16(at, word);
    }
}

/// The exchange of a turn: sends what the player ordered in it, waits for this turn's records of every player and puts them
/// into the record blocks, to be run. When the session is lost the turns whose records had come are still run, as the one
/// who left has run them; then this is false, and the screen has left the game (as with fix C15 in
/// [`super::commands::await_records`]).
pub fn exchange(ctx: &mut Ctx) -> bool {
    let own = LIST_OWNER.get(ctx);
    let object = DPLAY_OBJECT.get(ctx);
    if object == 0 {
        return true;
    }
    let humans: Vec<u8> =
        (0..4u8).filter(|&c| players::controller_reg(ctx, c as u32) as u8 == CONTROLLER_HUMAN).collect();
    let mut menu = false;
    if humans.contains(&own) {
        let mut order = places(ctx, own).map(|at| ctx.rd16(at));
        menu = order[0] == MENU;
        if menu {
            order[..5].fill(0);
        }
        if let Some(m) = ctx.state_mut().ahead.give(own, order) {
            let local = LOCAL_PLAYER_ID.get(ctx);
            ctx.host().dplay.send(object, local, 0, super::SEND_GUARANTEED, &m);
        }
    }
    loop {
        let ready = ctx.state().ahead.ready(&humans);
        let wait = if ready { Duration::ZERO } else { WAIT };
        let message = ctx.host().dplay.next_message(wait);
        match message {
            Some(m) if m.is_session_lost() => ctx.state_mut().ahead.lost = true,
            Some(m) => match m.left() {
                Some(handle) => {
                    if let Some(clan) = clan_of(ctx, handle) {
                        ctx.state_mut().ahead.left[clan as usize] = Some(handle);
                    }
                }
                None => {
                    if let Some(clan) = clan_of(ctx, m.from).filter(|c| *c != own) {
                        ctx.state_mut().ahead.take(clan, &m.data);
                    }
                }
            },
            None if ctx.state().ahead.over(&humans) => {
                ctx.state_mut().ahead.end();
                screen::change::set_screen(ctx, own, 2);
                return false;
            }
            None if ready => break,
            None => {}
        }
    }
    for (clan, order) in ctx.state_mut().ahead.turn_over(own, &humans) {
        put_order(ctx, clan, order.unwrap_or(BLANK));
        if order.is_none() {
            leave(ctx, clan);
        }
    }
    let turn = ctx.state().ahead.turn;
    super::newborn::forget_old(ctx, turn);
    if menu {
        screen::change::set_screen(ctx, own, 0x10);
    }
    true
}

/// The clan played by the player with this handle.
fn clan_of(ctx: &mut Ctx, handle: u32) -> Option<u8> {
    let count = REMOTE_COUNT.get(ctx).min(REMOTE_HANDLES.len);
    let i = (0..count).find(|&i| REMOTE_HANDLES.get(ctx, i) == handle)?;
    let id = REMOTE_IDS.get(ctx, i);
    Some(clan_of_net_id(ctx, id) as u8).filter(|c| *c < 4)
}

/// The player of `clan` has left and his last record is run: what the original does when word of it comes, here in the
/// same turn on every peer.
fn leave(ctx: &mut Ctx, clan: u8) {
    if let Some(handle) = ctx.state_mut().ahead.left[clan as usize].take() {
        let count = REMOTE_COUNT.get(ctx);
        session::remove_remote(ctx, handle, count);
    }
    copy_session(ctx, SESSION_COPY);
    players::init_record(ctx, clan, 0);
    RECORD_RECEIVED.set(ctx, clan as u32, 0);
}

#[cfg(test)]
#[path = "ahead_state_tests.rs"]
mod state_tests;
