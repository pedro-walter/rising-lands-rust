//! The texts of a skirmish (P6-48) where the campaign's do not fit: the pause menu, the page "objetivo", the end, the
//! name of a new save, and what is told of a clan that is beaten. Only for a host that wants our texts
//! ([`crate::port::Backend::own_texts`]): they are in the game's memory, and recordings have the campaign's.

use super::{PLAYER, playing, setup};
use crate::layout::multiplayer::{LIST_TEXTS, PROVIDER_NAME_SLOT, PROVIDER_NAMES};
use crate::layout::objectives::VICTORY_FLAG;
use crate::messages;
use crate::port::{Ctx, Mem};

/// Entries of the pause menu, by their places in its list.
const PAUSE: [(u32, &str); 3] = [(2, "OBJETIVO DO JOGO"), (3, "ABANDONAR O JOGO"), (4, "REINICIAR O JOGO")];
const VICTORY: &str = "Vitória";
const DEFEAT: &str = "Derrota";
/// The name of a save, before its number.
const SAVE_NAME: &str = "Jogo personalizado";
/// The page, in lines as long as its column has room for.
const PAGE: &str = "- Jogo personalizado -\r\n\r\nDestrua todas as construções dos\r\nclãs rivais.\r\n";
/// What it says besides when technologies are researched in play.
const PAGE_RESEARCH: &str = "\r\nEscolha ao lado a área de pesquisa.\r\n";
/// The game's own messages (`EVENTS.INI`): "o clã vermelho foi eliminado" and the two after it, for clans 1 to 3. The
/// one after them, for the player's clan, is ours (`rl_host::texts`).
const BEATEN: u16 = 409;
const LOST: u16 = 412;
/// The kind of message that such news have in the original.
const NEWS: u8 = 0xa;

/// `text` in the game's code page, which has the same letters as Latin-1, with its end.
fn bytes(text: &str) -> Vec<u8> {
    text.chars().map(|c| c as u8).chain([0]).collect()
}

/// Whether the texts are ours now.
fn ours(ctx: &mut Ctx) -> bool {
    playing(ctx) && ctx.own_texts()
}

/// The pause menu's list has been made: puts our entries in their places. They are written where the network menu
/// keeps its own list, as those of [`crate::campaign_menu`].
pub fn pause_menu(ctx: &mut Ctx) {
    if !ours(ctx) {
        return;
    }
    for (slot, (entry, text)) in (0..).zip(PAUSE) {
        let at = PROVIDER_NAMES + slot * PROVIDER_NAME_SLOT;
        ctx.wr_bytes(at, &bytes(text));
        ctx.wr32(LIST_TEXTS + 4 * entry, at);
    }
}

/// The text of the end screen, written to `buf`.
pub fn end(ctx: &mut Ctx, buf: u32) -> Option<u32> {
    if !ours(ctx) {
        return None;
    }
    let text = if VICTORY_FLAG.get(ctx) != 0 { VICTORY } else { DEFEAT };
    ctx.wr_bytes(buf, &bytes(text));
    Some(buf)
}

/// The text of the page "objetivo".
pub fn page(ctx: &mut Ctx) -> Option<Vec<u8>> {
    if !ours(ctx) {
        return None;
    }
    let research = setup(ctx).is_some_and(|s| !s.all_known);
    Some(bytes(&[PAGE, if research { PAGE_RESEARCH } else { "" }].concat()))
}

/// The name of a new save, without its number.
pub fn save_name(ctx: &mut Ctx) -> Option<Vec<u8>> {
    ours(ctx).then(|| bytes(SAVE_NAME))
}

/// Tells that the rival `clan` is out.
pub fn tell_beaten(ctx: &mut Ctx, clan: u8) {
    if ours(ctx) {
        messages::push(ctx, NEWS, BEATEN + u16::from(clan - PLAYER - 1));
    }
}

/// The skirmish has just ended: tells the player if it is lost.
pub fn tell_defeat(ctx: &mut Ctx) {
    if ours(ctx) && VICTORY_FLAG.get(ctx) == 0 {
        messages::push(ctx, NEWS, LOST);
    }
}
