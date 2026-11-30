use super::*;
use crate::layout::players::PLAYERS_PTR;
use crate::port::testing::FlatBackend;

const PLAYERS: u32 = 0x40_6000;

fn clans(ctx: &mut Ctx, humans: &[(u32, u32)]) {
    PLAYERS_PTR.set(ctx, PLAYERS);
    for &(clan, id) in humans {
        let p = player(ctx, clan);
        p.set_controller(ctx, CONTROLLER_HUMAN);
        p.set_net_id(ctx, id);
    }
}

#[test]
fn clans_are_found_by_player_id() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    clans(&mut ctx, &[(1, 0x77), (3, 0x99)]);
    assert_eq!(clan_of_net_id(&mut ctx, 0x77), 1);
    assert_eq!(clan_of_net_id(&mut ctx, 0x99), 3);
    assert_eq!(clan_of_net_id(&mut ctx, 0x1234), 0x12ff);
}

#[test]
fn the_first_free_human_is_not_in_the_lobby_list() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    clans(&mut ctx, &[(0, 0x10), (2, 0x20)]);
    assert_eq!(first_free_human(&mut ctx), 0, "an empty list leaves clan 0 free");
    LOBBY_COUNT.set(&mut ctx, 1);
    LOBBY_IDS.set(&mut ctx, 0, 0x10);
    assert_eq!(first_free_human(&mut ctx), 2);
    LOBBY_IDS.set(&mut ctx, 0, 0x20);
    assert_eq!(first_free_human(&mut ctx), 0);
    LOBBY_COUNT.set(&mut ctx, 2);
    LOBBY_IDS.set(&mut ctx, 1, 0x10);
    assert_eq!(first_free_human(&mut ctx), 0xff);
}

#[test]
fn remote_players_are_looked_up_by_id_and_handle() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    assert_eq!(no_error(&mut ctx), 0);
    assert_eq!(copy_session(&mut ctx, 0x40_8000), NO_SESSION);
    REMOTE_COUNT.set(&mut ctx, 2);
    REMOTE_IDS.set(&mut ctx, 0, 5);
    REMOTE_IDS.set(&mut ctx, 1, 6);
    REMOTE_HANDLES.set(&mut ctx, 0, 50);
    REMOTE_HANDLES.set(&mut ctx, 1, 60);
    LOCAL_PLAYER_ID.set(&mut ctx, 60);
    assert_eq!(local_remote_id(&mut ctx), 6);
    LOCAL_PLAYER_ID.set(&mut ctx, 61);
    assert_eq!(local_remote_id(&mut ctx), 0);
    ctx.wr32(SESSION_BLOCK, 0xdead_beef);
    ctx.wr32(SESSION_BLOCK + 0x6a * 4 - 4, 7);
    assert_eq!(copy_session(&mut ctx, 0x40_8000), 0);
    assert_eq!((ctx.rd32(0x40_8000), ctx.rd32(0x40_8000 + 0x6a * 4 - 4)), (0xdead_beef, 7));
}

#[test]
fn the_cursor_stays_inside_its_limit() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    LIST_LIMIT.set(&mut ctx, 3);
    for want in [1, 2, 2] {
        move_cursor(&mut ctx, 1);
        assert_eq!(LIST_CURSOR.get(&ctx), want);
    }
    for want in [1, 0, 0] {
        move_cursor(&mut ctx, 0xff);
        assert_eq!(LIST_CURSOR.get(&ctx), want);
    }
    move_cursor(&mut ctx, 7);
    assert_eq!(LIST_CURSOR.get(&ctx), 0);
}
